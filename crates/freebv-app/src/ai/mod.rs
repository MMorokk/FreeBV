//! AI help: a panel where the user asks Claude about the open board.
//!
//! Off by default; nothing is sent until the user turns it on and adds
//! their own Anthropic API key. Claude reads the board only through the
//! tools in [`tools`] (the same plain-data view plugins get) and changes
//! the view only by queueing `Action`s. The model call runs on a worker
//! thread; tools run on the UI thread between calls.
//!
//! Server-shared AI (FreeBV_SRV, planned) will be another
//! [`freebv_ai::Provider`]; this panel then only needs a way to pick it.

mod setup;
mod tools;
mod ui;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use freebv_ai::anthropic::{Anthropic, ApiKey};
use freebv_ai::{AiError, Conversation, Model, Provider, Response, Step, ToolSpec};

use crate::ext::panels::{Panel, PanelCtx};
use crate::ext::AppEvent;

#[cfg(test)]
pub use setup::MemoryStore;
pub use setup::{config_path, AiConfig, KeyStore, Keychain};

pub const PANEL_ID: &str = "ai-help";

/// Kept stable for the whole conversation, so it stays cached.
const SYSTEM: &str = "\
You are the AI help inside FreeBV, an open source boardview viewer used by electronics \
repair technicians. You help them understand and diagnose faults on the circuit board that \
is open in FreeBV (laptops, phones, consoles, motherboards).

- Use the tools to look at the real board. Only name parts and nets the tools returned; if \
something is not on the board, say so. Never invent part names, net names, values or readings.
- A boardview has parts, pins, the net of each pin, and sometimes values and packages. It has \
no schematic logic. When you infer what a part or net does from its name, value or \
connections, say that it is an inference.
- When it helps, point at things with show_part or show_net.
- Give measurements as concrete steps: what to measure, where, in which meter mode, what a \
normal reading looks like and what an abnormal one would mean. Call typical values typical.
- Mention safety when it matters: mains voltage, charged capacitors, lithium batteries, and \
removing power before resistance or diode-mode checks.
- Be concise. Plain text with short paragraphs or numbered steps; no tables or headings. \
Answer in the language the user writes in.";

/// One line of the transcript as the user sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    User(String),
    Assistant(String),
    Tool(String),
    Notice(String),
    Error(String),
}

type Reply = Result<Response, AiError>;

/// Makes a provider for a key (replaced in tests).
pub type MakeProvider = fn(ApiKey) -> Arc<dyn Provider>;

fn anthropic(key: ApiKey) -> Arc<dyn Provider> {
    Arc::new(Anthropic::new(
        key,
        Box::new(setup::UreqTransport::default()),
    ))
}

pub struct AiHelp {
    config: AiConfig,
    config_path: Option<PathBuf>,
    store: Box<dyn KeyStore>,
    /// Loaded the first time the panel is used while on.
    key: Option<setup::KeyState>,
    make_provider: MakeProvider,
    tools: Vec<ToolSpec>,
    conv: Conversation,
    transcript: Vec<Entry>,
    input: String,
    key_input: String,
    show_settings: bool,
    pending: Option<Receiver<Reply>>,
    /// Said with the next question: the board changed mid-conversation.
    board_note: Option<String>,
}

impl AiHelp {
    pub fn new(config_path: Option<PathBuf>, store: Box<dyn KeyStore>) -> AiHelp {
        let config = (config_path.as_deref())
            .map(AiConfig::load)
            .unwrap_or_default();
        AiHelp {
            config,
            config_path,
            store,
            key: None,
            make_provider: anthropic,
            tools: tools::specs(),
            conv: Conversation::new(),
            transcript: Vec::new(),
            input: String::new(),
            key_input: String::new(),
            show_settings: false,
            pending: None,
            board_note: None,
        }
    }

    #[cfg(test)]
    pub fn with_provider(mut self, make: MakeProvider) -> AiHelp {
        self.make_provider = make;
        self
    }

    fn model(&self) -> &'static Model {
        Model::by_id(&self.config.model)
    }

    fn save_config(&mut self) {
        if let Some(p) = &self.config_path {
            if let Err(e) = self.config.save(p) {
                self.transcript
                    .push(Entry::Error(format!("Could not save AI settings: {e}")));
            }
        }
    }

    fn key_state(&mut self) -> &setup::KeyState {
        self.key
            .get_or_insert_with(|| setup::load_key(self.store.as_ref()))
    }

    fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Sends the conversation as it is now.
    fn send(&mut self, ctx: &egui::Context) {
        let Some((key, _)) = self.key_state().key.clone() else {
            self.transcript
                .push(Entry::Error(AiError::NoKey.to_string()));
            return;
        };
        let provider = (self.make_provider)(key);
        let req = self.conv.request(self.model(), SYSTEM, &self.tools);
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(provider.send(&req));
            ctx.request_repaint();
        });
        self.pending = Some(rx);
    }

    /// Starts a question.
    fn ask(&mut self, ctx: &egui::Context) {
        let q = self.input.trim().to_owned();
        if q.is_empty() || self.busy() {
            return;
        }
        self.input.clear();
        self.transcript.push(Entry::User(q.clone()));
        let text = match self.board_note.take() {
            Some(note) => format!("{note}\n\n{q}"),
            None => q,
        };
        self.conv.ask(&text);
        self.send(ctx);
    }

    fn stop(&mut self) {
        if self.pending.take().is_some() {
            self.transcript.push(Entry::Notice("Stopped.".into()));
        }
    }

    fn new_chat(&mut self) {
        self.pending = None;
        self.conv = Conversation::new();
        self.transcript.clear();
        self.board_note = None;
    }

    /// Takes a finished call, runs tools and sends again as needed.
    fn poll(&mut self, ctx: &egui::Context, cx: &mut PanelCtx<'_>) {
        let Some(rx) = &self.pending else { return };
        let reply = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(AiError::Network("stopped".into())),
        };
        self.pending = None;
        let resp = match reply {
            Ok(r) => r,
            Err(e) => {
                self.transcript.push(Entry::Error(e.to_string()));
                return;
            }
        };
        let say = |t: &mut Vec<Entry>, text: String| {
            if !text.is_empty() {
                t.push(Entry::Assistant(text));
            }
        };
        match self.conv.apply(resp) {
            Step::Reply { text } => say(&mut self.transcript, text),
            Step::Tools { text, calls } => {
                say(&mut self.transcript, text);
                let mut outs = Vec::new();
                for c in &calls {
                    self.transcript.push(Entry::Tool(tools::describe(c)));
                    outs.push(tools::run(cx.scene, cx.selection, c, cx.actions));
                }
                self.conv.add_tool_outputs(outs);
                self.send(ctx);
            }
            Step::Continue => self.send(ctx),
            Step::Refused { category } => {
                let why = category.map(|c| format!(" ({c})")).unwrap_or_default();
                self.transcript.push(Entry::Notice(format!(
                    "Claude declined to answer that{why}. Try asking another way."
                )));
            }
            Step::Truncated { text } => {
                say(&mut self.transcript, text);
                self.transcript.push(Entry::Notice(
                    "The answer was cut off. Ask a narrower question.".into(),
                ));
            }
            Step::TooManyRounds { text } => {
                say(&mut self.transcript, text);
                self.transcript.push(Entry::Notice(
                    "Stopped after too many board lookups for one question.".into(),
                ));
            }
        }
    }
}

impl Panel for AiHelp {
    fn id(&self) -> &str {
        PANEL_ID
    }

    fn title(&self) -> &str {
        "AI help"
    }

    fn on_event(&mut self, event: &AppEvent) {
        let file_name = |path: &std::path::Path| {
            (path.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        match event {
            AppEvent::BoardOpened { path, .. } => {
                if !self.conv.is_empty() {
                    self.board_note = Some(format!(
                        "(The user has now opened another board: {}.)",
                        file_name(path)
                    ));
                }
            }
            // The board the conversation was about is gone: what was said
            // about it no longer matches the screen, and the board tools
            // have nothing to look at until another one opens.
            AppEvent::BoardClosed { path } => {
                self.board_note = (!self.conv.is_empty()).then(|| {
                    format!(
                        "(The user closed the board {}. No board is open now, so the \
                         board tools will find nothing until another one is opened.)",
                        file_name(path)
                    )
                });
                if !self.transcript.is_empty() {
                    self.transcript.push(Entry::Notice(format!(
                        "{} was closed. Open a board to ask about it.",
                        file_name(path)
                    )));
                }
            }
            _ => {}
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx, cx);
        self.draw(ui, &ctx);
    }
}

#[cfg(test)]
mod tests;

/// A panel with a scripted model, for screenshots.
#[cfg(test)]
pub mod demo {
    use super::*;
    use freebv_ai::Usage;
    use serde_json::json;

    struct Demo;

    impl Provider for Demo {
        fn name(&self) -> &str {
            "demo"
        }
        /// Answers by how far the conversation is; the tool calls are real.
        fn send(&self, req: &freebv_ai::Request) -> Result<Response, AiError> {
            let content = match req.messages.len() {
                1 => json!([
                    {"type": "text", "text": "I'll check what controls the 3.3 V rail on this board."},
                    {"type": "tool_use", "id": "a", "name": "get_net", "input": {"name": "/EN_3V3"}},
                    {"type": "tool_use", "id": "b", "name": "get_part", "input": {"name": "U7"}}
                ]),
                3 => json!([
                    {"type": "tool_use", "id": "c", "name": "show_net", "input": {"name": "/EN_3V3"}}
                ]),
                _ => json!([{"type": "text", "text": DEMO_ANSWER}]),
            };
            let stop = if req.messages.len() < 5 {
                "tool_use"
            } else {
                "end_turn"
            };
            Ok(Response {
                content: content.as_array().cloned().unwrap_or_default(),
                stop_reason: stop.into(),
                refusal_category: None,
                model: "demo".into(),
                usage: Usage {
                    input: 2400,
                    output: 380,
                    cache_read: 3100,
                    cache_write: 0,
                },
            })
        }
    }

    const DEMO_ANSWER: &str = "\
/EN_3V3 is the enable line of the 3.3 V supply. On this board it joins R22 pin 2, Q3 pin 1, \
U7 pin 6 and pin 31 of the J1 header. That U7 is the 3.3 V regulator is an inference from \
the net name; check its part number on the board.

1. With the board powered, measure /EN_3V3 at R22 pin 2 in DC volts. A few volts means the \
regulator is being told to turn on; near 0 V means something holds it off.
2. If it is low, remove power and measure R22 and Q3 in resistance mode, then look for a \
short to ground on /EN_3V3.
3. If it is high but +3V3 is missing, suspect U7 or a short on +3V3.

I have highlighted /EN_3V3 on the board.";

    fn demo(_: ApiKey) -> Arc<dyn Provider> {
        Arc::new(Demo)
    }

    /// AI help, off or on with a test key; asks `question` when given.
    pub fn panel(on: bool, question: Option<&str>) -> AiHelp {
        let store = MemoryStore::default();
        if on {
            let _ = store.set("sk-ant-api03-demo-not-a-real-key-7f3a");
        }
        let mut p = AiHelp::new(None, Box::new(store));
        p.make_provider = demo;
        p.config.enabled = on;
        if let Some(q) = question {
            p.input = q.into();
            p.ask(&egui::Context::default());
        }
        p
    }
}
