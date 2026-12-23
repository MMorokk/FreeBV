//! The message history and the tool loop.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Model, Photo, Request, Response, ToolSpec};

/// Token counts, summed over calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, o: Usage) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }
}

/// A tool Claude asked to run.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// What running a tool gave.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub id: String,
    pub content: String,
    pub is_error: bool,
}

/// What to do after an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Claude has answered; `text` may be empty.
    Reply { text: String },
    /// Run these, [`Conversation::add_tool_outputs`], then send again.
    /// `text` is anything Claude said before the calls.
    Tools { text: String, calls: Vec<ToolCall> },
    /// Send again unchanged (the API paused a long turn).
    Continue,
    /// The model declined. The question was taken back out of the history,
    /// so the conversation can go on.
    Refused { category: Option<String> },
    /// The answer hit the length limit; `text` is what came.
    Truncated { text: String },
    /// Tool rounds for one question ran out.
    TooManyRounds { text: String },
}

/// A conversation: what was said, in API form, and the tool loop state.
#[derive(Debug, Clone, Default)]
pub struct Conversation {
    messages: Vec<Value>,
    /// Message count before the current question, to undo it on refusal.
    question_start: usize,
    rounds: u32,
    pub usage: Usage,
}

/// Tool rounds allowed for one question.
pub const MAX_ROUNDS: u32 = 16;

fn text_of(content: &[Value]) -> String {
    let parts: Vec<&str> = (content.iter())
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    parts.join("\n\n").trim().to_owned()
}

impl Conversation {
    pub fn new() -> Conversation {
        Conversation::default()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    /// Adds the user's question.
    pub fn ask(&mut self, text: &str) {
        self.ask_with(text, &[]);
    }

    /// Adds the user's question about some photos (shown to the model
    /// before the text, as Anthropic advises).
    pub fn ask_with(&mut self, text: &str, photos: &[Photo]) {
        self.question_start = self.messages.len();
        self.rounds = 0;
        let mut blocks: Vec<Value> = photos.iter().map(Photo::block).collect();
        blocks.push(json!({"type": "text", "text": text}));
        self.push_user(blocks);
    }

    /// Photos in the history; each is sent again with every question.
    pub fn photos(&self) -> usize {
        (self.messages.iter())
            .filter_map(|m| m["content"].as_array())
            .flatten()
            .filter(|b| b["type"] == "image")
            .count()
    }

    /// Keeps what was shown of an answer the user stopped, so the next
    /// question can refer to it.
    pub fn interrupted(&mut self, text: &str) {
        let text = text.trim();
        let waiting = self.messages.last().is_some_and(|m| m["role"] == "user");
        if !text.is_empty() && waiting {
            self.messages.push(json!({
                "role": "assistant",
                "content": [{"type": "text", "text": text}],
            }));
        }
    }

    /// Adds blocks to a user turn: to the last message if it is already
    /// the user's (a question asked after a stopped request), else a new one.
    fn push_user(&mut self, mut blocks: Vec<Value>) {
        if let Some(last) = self.messages.last_mut() {
            if last["role"] == "user" {
                if let Some(c) = last["content"].as_array_mut() {
                    c.append(&mut blocks);
                    return;
                }
            }
        }
        self.messages
            .push(json!({"role": "user", "content": blocks}));
    }

    /// The next model call.
    pub fn request(&self, model: &'static Model, system: &str, tools: &[ToolSpec]) -> Request {
        Request {
            model,
            system: system.to_owned(),
            tools: tools.to_vec(),
            messages: self.messages.clone(),
        }
    }

    /// Takes an answer into the history and says what comes next.
    pub fn apply(&mut self, r: Response) -> Step {
        self.usage += r.usage;
        if r.stop_reason == "refusal" {
            // Take the question back out, so the history stays valid and
            // the user can rephrase.
            self.messages.truncate(self.question_start);
            self.drop_unanswered();
            return Step::Refused {
                category: r.refusal_category,
            };
        }
        let text = text_of(&r.content);
        let calls: Vec<ToolCall> = (r.content.iter())
            .filter(|b| b["type"] == "tool_use")
            .map(|b| ToolCall {
                id: b["id"].as_str().unwrap_or_default().to_owned(),
                name: b["name"].as_str().unwrap_or_default().to_owned(),
                input: b["input"].clone(),
            })
            .collect();
        if !r.content.is_empty() {
            self.messages
                .push(json!({"role": "assistant", "content": r.content}));
        }
        match r.stop_reason.as_str() {
            "pause_turn" => Step::Continue,
            "tool_use" if !calls.is_empty() => {
                self.rounds += 1;
                if self.rounds > MAX_ROUNDS {
                    self.close_calls(&calls, "Not run: too many tool calls for one question.");
                    return Step::TooManyRounds { text };
                }
                Step::Tools { text, calls }
            }
            "max_tokens" | "model_context_window_exceeded" => {
                self.close_calls(&calls, "Not run: the answer was cut off.");
                Step::Truncated { text }
            }
            _ => {
                self.close_calls(&calls, "Not run.");
                Step::Reply { text }
            }
        }
    }

    /// Takes questions with no answer off the end. One that failed or was
    /// stopped shares a message with the question asked after it; left
    /// behind, it could be declined again with every later question.
    /// Tool results stay: the calls before them need them.
    fn drop_unanswered(&mut self) {
        let Some(last) = self.messages.last_mut() else {
            return;
        };
        if last["role"] != "user" {
            return;
        }
        let Some(blocks) = last["content"].as_array_mut() else {
            return;
        };
        blocks.retain(|b| b["type"] == "tool_result");
        if blocks.is_empty() {
            self.messages.pop();
        }
    }

    /// Answers calls that will not run, so every tool use has a result.
    fn close_calls(&mut self, calls: &[ToolCall], why: &str) {
        if calls.is_empty() {
            return;
        }
        let outs = calls
            .iter()
            .map(|c| ToolOutput {
                id: c.id.clone(),
                content: why.to_owned(),
                is_error: true,
            })
            .collect();
        self.add_tool_outputs(outs);
    }

    /// Adds the results of the tools from the last [`Step::Tools`], all in
    /// one user turn.
    pub fn add_tool_outputs(&mut self, outs: Vec<ToolOutput>) {
        let blocks = outs
            .into_iter()
            .map(|o| {
                let mut b = json!({
                    "type": "tool_result",
                    "tool_use_id": o.id,
                    "content": o.content,
                });
                if o.is_error {
                    b["is_error"] = json!(true);
                }
                b
            })
            .collect();
        self.push_user(blocks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MODELS;

    fn resp(stop: &str, content: Value) -> Response {
        Response {
            content: content.as_array().unwrap().clone(),
            stop_reason: stop.into(),
            refusal_category: None,
            model: "m".into(),
            usage: Usage {
                input: 10,
                output: 5,
                ..Default::default()
            },
        }
    }

    #[test]
    fn tool_loop_keeps_history_valid() {
        let mut c = Conversation::new();
        c.ask("Why is PP3V3 shorted?");
        let r = c.request(&MODELS[0], "sys", &[]);
        assert_eq!(r.messages.len(), 1);
        let step = c.apply(resp(
            "tool_use",
            json!([
                {"type": "thinking", "thinking": "", "signature": "sig"},
                {"type": "text", "text": "Looking."},
                {"type": "tool_use", "id": "t1", "name": "get_net", "input": {"name": "PP3V3"}}
            ]),
        ));
        let Step::Tools { text, calls } = step else {
            panic!("{step:?}")
        };
        assert_eq!(text, "Looking.");
        assert_eq!(calls[0].name, "get_net");
        c.add_tool_outputs(vec![ToolOutput {
            id: "t1".into(),
            content: "{}".into(),
            is_error: false,
        }]);
        let step = c.apply(resp(
            "end_turn",
            json!([{"type": "text", "text": "Check C12."}]),
        ));
        assert_eq!(
            step,
            Step::Reply {
                text: "Check C12.".into()
            }
        );
        let m = c.messages();
        assert_eq!(m.len(), 4);
        // Thinking blocks go back unchanged.
        assert_eq!(m[1]["content"][0]["signature"], "sig");
        assert_eq!(m[2]["content"][0]["tool_use_id"], "t1");
        assert_eq!(c.usage.input, 20);
    }

    #[test]
    fn photos_come_first_and_leave_with_a_refused_question() {
        let mut c = Conversation::new();
        let p = Photo::jpeg("QUJD".into());
        c.ask_with("What is burnt?", &[p.clone(), p]);
        let b = &c.messages()[0]["content"];
        assert_eq!(b[0]["type"], "image");
        assert_eq!(b[1]["source"]["media_type"], "image/jpeg");
        assert_eq!(b[2]["text"], "What is burnt?");
        assert_eq!(c.photos(), 2);
        c.apply(resp("refusal", json!([])));
        assert_eq!(c.photos(), 0);
    }

    #[test]
    fn a_refusal_also_clears_a_question_that_failed_before_it() {
        let mut c = Conversation::new();
        c.ask("first");
        c.apply(resp("end_turn", json!([{"type": "text", "text": "ok"}])));
        // No answer came to this one, so the next question joins it.
        c.ask("failed");
        c.ask("again");
        assert_eq!(c.messages().len(), 3);
        c.apply(resp("refusal", json!([])));
        assert_eq!(c.messages().len(), 2);
        assert_eq!(c.messages()[1]["role"], "assistant");

        // Results of tool calls that were already made must stay.
        c.ask("look");
        c.apply(resp(
            "max_tokens",
            json!([{"type": "tool_use", "id": "t1", "name": "x", "input": {}}]),
        ));
        c.ask("and now?");
        c.apply(resp("refusal", json!([])));
        let last = c.messages().last().unwrap();
        assert_eq!(last["content"].as_array().unwrap().len(), 1);
        assert_eq!(last["content"][0]["type"], "tool_result");
    }

    #[test]
    fn a_full_context_window_is_a_cut_off_answer() {
        let mut c = Conversation::new();
        c.ask("q");
        let step = c.apply(resp(
            "model_context_window_exceeded",
            json!([{"type": "text", "text": "half"}]),
        ));
        assert_eq!(
            step,
            Step::Truncated {
                text: "half".into()
            }
        );
    }

    #[test]
    fn a_stopped_answer_stays_in_the_history() {
        let mut c = Conversation::new();
        c.ask("q");
        c.interrupted("  ");
        assert_eq!(c.messages().len(), 1);
        c.interrupted("U7 is ");
        c.interrupted("twice");
        assert_eq!(c.messages().len(), 2);
        assert_eq!(c.messages()[1]["content"][0]["text"], "U7 is");
        c.ask("go on");
        assert_eq!(c.messages().len(), 3);
    }

    #[test]
    fn refusal_takes_the_question_back() {
        let mut c = Conversation::new();
        c.ask("one");
        c.apply(resp("end_turn", json!([{"type": "text", "text": "ok"}])));
        c.ask("two");
        let mut r = resp("refusal", json!([]));
        r.refusal_category = Some("cyber".into());
        assert_eq!(
            c.apply(r),
            Step::Refused {
                category: Some("cyber".into())
            }
        );
        assert_eq!(c.messages().len(), 2);
    }

    #[test]
    fn cut_off_tool_calls_get_results() {
        let mut c = Conversation::new();
        c.ask("q");
        let step = c.apply(resp(
            "max_tokens",
            json!([{"type": "tool_use", "id": "t1", "name": "x", "input": {}}]),
        ));
        assert!(matches!(step, Step::Truncated { .. }));
        let last = c.messages().last().unwrap();
        assert_eq!(last["role"], "user");
        assert_eq!(last["content"][0]["is_error"], true);
        // A new question joins that user turn instead of making two.
        c.ask("again");
        assert_eq!(c.messages().len(), 3);
        assert_eq!(c.messages()[2]["content"][1]["text"], "again");
    }

    #[test]
    fn tool_rounds_are_capped() {
        let mut c = Conversation::new();
        c.ask("q");
        for i in 0..=MAX_ROUNDS {
            let step = c.apply(resp(
                "tool_use",
                json!([{"type": "tool_use", "id": format!("t{i}"), "name": "x", "input": {}}]),
            ));
            if i < MAX_ROUNDS {
                assert!(matches!(step, Step::Tools { .. }));
                c.add_tool_outputs(vec![ToolOutput {
                    id: format!("t{i}"),
                    content: "r".into(),
                    is_error: false,
                }]);
            } else {
                assert!(matches!(step, Step::TooManyRounds { .. }));
            }
        }
        assert_eq!(c.messages().last().unwrap()["role"], "user");
    }
}
