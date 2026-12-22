//! Reading a streamed Messages API answer.
//!
//! [`Accumulator`] takes the server-sent events one line at a time, gives
//! back new answer text as it arrives and builds the same [`Response`] a
//! plain call would have returned. The app and FreeBV_SRV both use it, so
//! it does no I/O.

use serde_json::{json, Value};

use crate::{anthropic, AiError, Response, Usage};

/// Most content blocks in one answer; more means a broken stream.
const MAX_BLOCKS: usize = 1000;

/// Builds an answer from its stream.
#[derive(Debug, Default)]
pub struct Accumulator {
    /// The message so far, as a plain reply would hold it.
    message: Value,
    blocks: Vec<Value>,
    /// Tool input of the open block, still JSON text.
    input: String,
    /// Some answer text has been handed out.
    shown: bool,
    /// The event `message_stop` came.
    done: bool,
}

impl Accumulator {
    pub fn new() -> Accumulator {
        Accumulator::default()
    }

    /// Some answer text has been handed out, so starting over would show
    /// it twice.
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// The whole answer has arrived.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Takes one line of the stream (without its line end); returns new
    /// answer text, if the line held any. Every event names its type in
    /// its data, so only `data:` lines matter.
    pub fn line(&mut self, line: &str) -> Result<Option<String>, AiError> {
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(None);
        };
        let v: Value =
            serde_json::from_str(data.trim()).map_err(|e| AiError::Parse(e.to_string()))?;
        self.event(&v)
    }

    fn event(&mut self, v: &Value) -> Result<Option<String>, AiError> {
        match v["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.message = v["message"].clone();
                Ok(None)
            }
            "content_block_start" => {
                if self.blocks.len() >= MAX_BLOCKS {
                    return Err(AiError::Parse("too many content blocks".into()));
                }
                let b = v["content_block"].clone();
                // The parts of a finished answer are joined with an empty
                // line; do the same while it streams.
                let first = b["text"].as_str().unwrap_or_default().to_owned();
                let gap = b["type"] == "text" && self.shown;
                self.blocks.push(b);
                self.input.clear();
                Ok(self.show(if gap { format!("\n\n{first}") } else { first }))
            }
            "content_block_delta" => self.delta(&v["delta"]),
            "content_block_stop" => {
                self.close_input()?;
                Ok(None)
            }
            "message_delta" => {
                for k in ["stop_reason", "stop_details"] {
                    if let Some(x) = v["delta"].get(k) {
                        self.message[k] = x.clone();
                    }
                }
                // Counts are running totals; ones not named stay.
                if let Some(u) = v["usage"].as_object() {
                    for (k, n) in u.iter().filter(|(_, n)| !n.is_null()) {
                        self.message["usage"][k] = n.clone();
                    }
                }
                Ok(None)
            }
            "message_stop" => {
                self.done = true;
                Ok(None)
            }
            "error" => Err(error(&v["error"])),
            // Pings, and events added later.
            _ => Ok(None),
        }
    }

    fn show(&mut self, text: String) -> Option<String> {
        if text.is_empty() {
            return None;
        }
        self.shown = true;
        Some(text)
    }

    fn delta(&mut self, d: &Value) -> Result<Option<String>, AiError> {
        let Some(b) = self.blocks.last_mut() else {
            return Err(AiError::Parse("text outside a content block".into()));
        };
        let add = |b: &mut Value, k: &str| {
            let new = d[k].as_str().unwrap_or_default();
            let old = b[k].as_str().unwrap_or_default();
            b[k] = json!(format!("{old}{new}"));
        };
        match d["type"].as_str().unwrap_or_default() {
            "text_delta" => {
                add(b, "text");
                let t = d["text"].as_str().unwrap_or_default().to_owned();
                return Ok(self.show(t));
            }
            "thinking_delta" => add(b, "thinking"),
            "signature_delta" => add(b, "signature"),
            "input_json_delta" => self
                .input
                .push_str(d["partial_json"].as_str().unwrap_or_default()),
            _ => {}
        }
        Ok(None)
    }

    fn close_input(&mut self) -> Result<(), AiError> {
        let input = std::mem::take(&mut self.input);
        if let Some(b) = self.blocks.last_mut().filter(|_| !input.is_empty()) {
            b["input"] = serde_json::from_str(&input)
                .map_err(|e| AiError::Parse(format!("tool input: {e}")))?;
        }
        Ok(())
    }

    /// The finished answer; an error if the stream ended early.
    pub fn finish(mut self) -> Result<Response, AiError> {
        if !self.done {
            return Err(AiError::Network("the answer was cut off".into()));
        }
        self.message["content"] = Value::Array(std::mem::take(&mut self.blocks));
        anthropic::response(&self.message)
    }

    /// Tokens counted so far, for an answer that will not finish.
    pub fn usage(&self) -> Usage {
        anthropic::usage(&self.message["usage"])
    }
}

/// An `error` event: the same types as failed calls, inside a 200.
fn error(e: &Value) -> AiError {
    let msg = (e["message"].as_str())
        .unwrap_or("unknown error")
        .to_owned();
    match e["type"].as_str().unwrap_or_default() {
        "overloaded_error" => AiError::Overloaded(msg),
        "rate_limit_error" => AiError::RateLimited(msg),
        "invalid_request_error" | "request_too_large" => AiError::BadRequest(msg),
        "authentication_error" => AiError::BadKey(msg),
        "permission_error" | "billing_error" => AiError::Forbidden(msg),
        _ => AiError::Server(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(a: &mut Accumulator, events: &[Value]) -> Result<String, AiError> {
        let mut shown = String::new();
        for e in events {
            a.line(&format!("event: {}", e["type"].as_str().unwrap()))?;
            if let Some(t) = a.line(&format!("data: {e}"))? {
                shown.push_str(&t);
            }
            a.line("")?;
        }
        Ok(shown)
    }

    fn start() -> Value {
        json!({"type": "message_start", "message": {
            "model": "claude-sonnet-5-5", "content": [], "stop_reason": null,
            "usage": {"input_tokens": 25, "cache_read_input_tokens": 7, "output_tokens": 1}}})
    }

    fn block(i: usize, b: Value, deltas: &[Value]) -> Vec<Value> {
        let mut v = vec![json!({"type": "content_block_start", "index": i, "content_block": b})];
        v.extend(
            deltas
                .iter()
                .map(|d| json!({"type": "content_block_delta", "index": i, "delta": d})),
        );
        v.push(json!({"type": "content_block_stop", "index": i}));
        v
    }

    fn end(stop: &str) -> Vec<Value> {
        vec![
            json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 15}}),
            json!({"type": "message_stop"}),
        ]
    }

    #[test]
    fn builds_the_same_answer_as_a_plain_call() {
        let mut ev = vec![start(), json!({"type": "ping"})];
        ev.extend(block(
            0,
            json!({"type": "thinking", "thinking": "", "signature": ""}),
            &[
                json!({"type": "thinking_delta", "thinking": ""}),
                json!({"type": "signature_delta", "signature": "abc"}),
            ],
        ));
        ev.extend(block(
            1,
            json!({"type": "text", "text": ""}),
            &[
                json!({"type": "text_delta", "text": "Let me "}),
                json!({"type": "text_delta", "text": "look."}),
            ],
        ));
        ev.extend(block(
            2,
            json!({"type": "tool_use", "id": "t1", "name": "get_net", "input": {}}),
            &[
                json!({"type": "input_json_delta", "partial_json": ""}),
                json!({"type": "input_json_delta", "partial_json": "{\"name\": \"PP3"}),
                json!({"type": "input_json_delta", "partial_json": "V3\"}"}),
            ],
        ));
        ev.extend(block(
            3,
            json!({"type": "tool_use", "id": "t2", "name": "clear_marks", "input": {}}),
            &[],
        ));
        ev.push(json!({"type": "something_new", "x": 1}));
        ev.extend(end("tool_use"));
        let mut a = Accumulator::new();
        assert_eq!(feed(&mut a, &ev).unwrap(), "Let me look.");
        let r = a.finish().unwrap();
        assert_eq!(r.stop_reason, "tool_use");
        assert_eq!(r.model, "claude-sonnet-5-5");
        assert_eq!(
            r.content,
            vec![
                json!({"type": "thinking", "thinking": "", "signature": "abc"}),
                json!({"type": "text", "text": "Let me look."}),
                json!({"type": "tool_use", "id": "t1", "name": "get_net", "input": {"name": "PP3V3"}}),
                json!({"type": "tool_use", "id": "t2", "name": "clear_marks", "input": {}}),
            ]
        );
        assert_eq!(
            (r.usage.input, r.usage.output, r.usage.cache_read),
            (25, 15, 7)
        );
    }

    #[test]
    fn text_parts_are_set_apart_as_in_the_finished_answer() {
        let text = |t: &str| json!({"type": "text_delta", "text": t});
        let mut ev = vec![start()];
        ev.extend(block(
            0,
            json!({"type": "text", "text": ""}),
            &[text("One.")],
        ));
        ev.extend(block(
            1,
            json!({"type": "text", "text": ""}),
            &[text("Two.")],
        ));
        assert_eq!(feed(&mut Accumulator::new(), &ev).unwrap(), "One.\n\nTwo.");
    }

    #[test]
    fn another_model_taking_over_leaves_a_valid_turn() {
        let mut ev = vec![start()];
        ev.extend(block(
            0,
            json!({"type": "thinking", "thinking": "", "signature": "old"}),
            &[],
        ));
        ev.extend(block(
            1,
            json!({"type": "text", "text": ""}),
            &[json!({"type": "text_delta", "text": "A"})],
        ));
        ev.extend(block(
            2,
            json!({"type": "tool_use", "id": "gone", "name": "x", "input": {}}),
            &[],
        ));
        let fb = json!({"type": "fallback", "from": {"model": "claude-sonnet-5-5"},
            "to": {"model": "claude-sonnet-5"}});
        ev.extend(block(3, fb.clone(), &[]));
        ev.extend(block(
            4,
            json!({"type": "thinking", "thinking": "", "signature": "new"}),
            &[],
        ));
        ev.extend(end("end_turn"));
        let mut a = Accumulator::new();
        feed(&mut a, &ev).unwrap();
        let r = a.finish().unwrap();
        // What the first model thought and called is left out; its text and
        // the marker stay where they were.
        assert_eq!(
            r.content,
            vec![
                json!({"type": "text", "text": "A"}),
                fb,
                json!({"type": "thinking", "thinking": "", "signature": "new"}),
            ]
        );
        assert_eq!(r.model, "claude-sonnet-5");
    }

    #[test]
    fn broken_streams_are_errors() {
        let mut a = Accumulator::new();
        feed(&mut a, &[start()]).unwrap();
        assert_eq!(a.usage().input, 25);
        assert!(!a.shown() && !a.is_done());
        assert!(matches!(a.finish(), Err(AiError::Network(_))));
        let busy = json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}});
        assert_eq!(
            feed(&mut Accumulator::new(), &[start(), busy]),
            Err(AiError::Overloaded("Overloaded".into()))
        );
        assert!(Accumulator::new().line("data: {nope").is_err());
        let stray =
            json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": "x"}});
        assert!(feed(&mut Accumulator::new(), &[stray]).is_err());
    }
}
