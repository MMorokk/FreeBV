//! AI help: a panel where the user asks Claude about the open board.
//!
//! Off by default; nothing is sent until the user turns it on and adds
//! their own Anthropic API key. Claude reads the board only through the
//! tools in [`tools`] (the same plain-data view plugins get) and changes
//! the view only by queueing `Action`s. The model call runs on a worker
//! thread; tools run on the UI thread between calls.
//!
//! Instead of an own key, the user can pick a FreeBV server that shares
//! AI help with its members ([`server`]); the panel then sends turns
//! there, and still runs every tool here.

mod community;
mod links;
mod marks;
mod photos;
mod server;
mod setup;
mod tools;
mod ui;
pub mod walk;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use freebv_ai::anthropic::{Anthropic, ApiKey};
use freebv_ai::{
    AiError, Conversation, Model, Provider, Response, Step, ToolCall, ToolOutput, ToolSpec, MODELS,
};

use crate::ext::overlay::Overlay;
use crate::ext::panels::{Panel, PanelCtx};
use crate::ext::AppEvent;
use marks::{Marks, SharedMarks};
use walk::Walkthrough;

pub use photos::PHOTO_TYPES;
pub use server::credits;
#[cfg(test)]
pub use setup::MemoryStore;
pub use setup::{config_path, AiConfig, KeyStore, Keychain};

pub const PANEL_ID: &str = "ai-help";

use freebv_ai::help::{COMMUNITY_NOTES, SYSTEM};

/// One line of the transcript as the user sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    User(String),
    /// A photo sent with the question that follows.
    Photo(photos::Thumb),
    Assistant(String),
    Tool(String),
    Notice(String),
    Error(String),
}

/// What the worker thread sends while Claude answers.
enum Msg {
    /// More of the answer's text.
    Text(String),
    Done(Result<Response, AiError>),
    /// Results of the community notes searches, in order.
    Found(Vec<ToolOutput>),
}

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
    /// Dropping it makes the worker hang up at the next piece of text.
    pending: Option<Receiver<Msg>>,
    /// The answer being written, as far as it has come.
    live: String,
    /// A community notes search is running for these calls.
    waiting: Option<community::Waiting>,
    /// Servers whose notes Claude may search in this chat.
    sources: Vec<community::Source>,
    /// Photos to send with the next question.
    photos: photos::Tray,
    /// Said with the next question: the board changed mid-conversation.
    board_note: Option<String>,
    /// The board note sent with the last question.
    sent_note: Option<String>,
    /// What Claude drew on the board, shared with [`marks::MarksOverlay`].
    marks: SharedMarks,
    walk: Option<Walkthrough>,
    /// The board's part and net names, for links in answers.
    names: links::Names,
    /// Height of the question box last frame, to size the transcript.
    input_height: f32,
    /// Frame the panel was last drawn in, to focus the box on opening.
    last_frame: u64,
    /// Scroll the transcript to its end, at this offset, next frame.
    jump: Option<f32>,
    /// Server-shared AI: signed-in servers and the chosen one's status.
    remote: server::Remote,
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
            tools: tools::specs(false),
            conv: Conversation::new(),
            transcript: Vec::new(),
            input: String::new(),
            key_input: String::new(),
            show_settings: false,
            pending: None,
            live: String::new(),
            waiting: None,
            sources: Vec::new(),
            photos: Default::default(),
            board_note: None,
            sent_note: None,
            marks: Rc::new(RefCell::new(Marks::default())),
            walk: None,
            names: Default::default(),
            input_height: 90.0,
            last_frame: 0,
            jump: None,
            remote: Default::default(),
        }
    }

    /// Where the Servers window keeps `servers.json`, to offer servers
    /// that share AI help.
    pub fn with_servers(mut self, path: Option<PathBuf>) -> AiHelp {
        self.remote.path = path;
        self
    }

    /// A FreeBV server pays, not the user's own key.
    fn uses_server(&self) -> bool {
        !self.config.server.is_empty()
    }

    /// Questions can be sent: a key is set, or the chosen server offers
    /// AI to this user now.
    fn ready(&mut self) -> bool {
        if self.uses_server() {
            let a = self.config.server.clone();
            self.remote.status_of(&a).is_some_and(|s| s.available)
        } else {
            self.key_state().key.is_some()
        }
    }

    /// The overlay that paints this panel's marks; register it with the
    /// app's overlays next to the panel.
    pub fn overlay(&self) -> Box<dyn Overlay> {
        Box::new(marks::MarksOverlay(self.marks.clone()))
    }

    #[cfg(test)]
    pub fn with_provider(mut self, make: MakeProvider) -> AiHelp {
        self.make_provider = make;
        self
    }

    fn model(&self) -> &'static Model {
        if let Some(st) = self.remote.status_of(&self.config.server) {
            let offered = |id: &str| st.models.iter().any(|m| m.id == id);
            let pick = if offered(&self.config.model) {
                Some(self.config.model.as_str())
            } else {
                st.models.first().map(|m| m.id.as_str())
            };
            if let Some(m) = pick.and_then(|id| MODELS.iter().find(|m| m.id == id)) {
                return m;
            }
        }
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
        let provider = if self.uses_server() {
            match self.server_provider() {
                Ok(p) => p,
                Err(e) => {
                    self.transcript.push(Entry::Error(e));
                    return;
                }
            }
        } else {
            let Some((key, _)) = self.key_state().key.clone() else {
                self.transcript
                    .push(Entry::Error(AiError::NoKey.to_string()));
                return;
            };
            (self.make_provider)(key)
        };
        let req = self.conv.request(self.model(), SYSTEM, &self.tools);
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = provider.stream(&req, &mut |t| {
                let listening = tx.send(Msg::Text(t.to_owned())).is_ok();
                ctx.request_repaint();
                listening
            });
            let _ = tx.send(Msg::Done(r));
            ctx.request_repaint();
        });
        self.live.clear();
        self.pending = Some(rx);
    }

    fn server_provider(&mut self) -> Result<Arc<dyn Provider>, String> {
        let addr = self.config.server.clone();
        let s = (self.remote.server(&addr))
            .ok_or("Sign in to the AI server in Servers first.".to_owned())?;
        let client = s.client().map_err(|e| crate::servers_ui::describe(&e))?;
        let name = if s.name.is_empty() { s.address } else { s.name };
        let tools = self.tools.iter().map(|t| t.name.clone()).collect();
        Ok(Arc::new(server::ServerAi::new(
            client,
            name,
            tools,
            self.remote.status_of(&addr).is_some_and(|s| s.streaming),
            self.remote.left.clone(),
        )))
    }

    /// Settles which servers Claude may search, once per chat: changing
    /// the tools in the middle would cost the prompt cache.
    fn pick_sources(&mut self) {
        self.sources = if self.config.community_notes {
            let only = self.uses_server().then(|| self.config.server.clone());
            self.remote.note_sources(only.as_deref())
        } else {
            Vec::new()
        };
        self.tools = tools::specs(!self.sources.is_empty());
    }

    /// Searches community notes on a worker thread.
    fn search_notes(&mut self, ctx: &egui::Context, board: Option<PathBuf>, calls: Vec<ToolCall>) {
        let sources = self.sources.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found = (calls.iter())
                .map(|c| community::run(&sources, board.as_deref(), c))
                .collect();
            let _ = tx.send(Msg::Found(found));
            ctx.request_repaint();
        });
        self.pending = Some(rx);
    }

    /// Starts a question.
    fn ask(&mut self, ctx: &egui::Context) {
        let q = self.input.trim().to_owned();
        if q.is_empty() || self.busy() || self.photos.loading() {
            return;
        }
        self.input.clear();
        if self.conv.is_empty() {
            self.pick_sources();
        }
        let photos = self.photos.take(ctx);
        for (_, thumb) in &photos {
            self.transcript.push(Entry::Photo(thumb.clone()));
        }
        let photos: Vec<_> = photos.into_iter().map(|(p, _)| p).collect();
        self.transcript.push(Entry::User(q.clone()));
        self.sent_note = self.board_note.take();
        let text = match &self.sent_note {
            Some(note) => format!("{note}\n\n{q}"),
            None => q,
        };
        self.conv.ask_with(&text, &photos);
        self.send(ctx);
    }

    fn stop(&mut self) {
        if self.pending.take().is_some() {
            self.keep_partial();
            self.transcript.push(Entry::Notice("Stopped.".into()));
        }
    }

    /// An answer ended early: what was shown of it stays, for the user and
    /// for Claude.
    fn keep_partial(&mut self) {
        // Every tool call needs a result before the chat can go on.
        if let Some(w) = self.waiting.take() {
            self.conv.add_tool_outputs(w.finish(Vec::new()));
        }
        let text = std::mem::take(&mut self.live).trim().to_owned();
        self.conv.interrupted(&text);
        if !text.is_empty() {
            self.transcript.push(Entry::Assistant(text));
        }
    }

    /// How many more photos can go with the next question, and why no
    /// more when there is a limit to explain.
    fn photo_room(&self) -> (usize, &'static str) {
        let mut most = photos::MAX_PER_CHAT;
        if self.uses_server() {
            let allowed = (self.remote.status_of(&self.config.server)).map_or(0, |s| s.max_photos);
            if allowed == 0 {
                return (
                    0,
                    "This server doesn't take photos. Its admin can allow them, or use your own key.",
                );
            }
            most = most.min(allowed as usize);
        }
        let now = self.photos.len();
        let chat = most.saturating_sub(self.conv.photos() + now);
        let question = photos::MAX_PER_QUESTION.saturating_sub(now);
        if chat < question {
            (
                chat,
                "This chat has as many photos as fit. Start a new chat.",
            )
        } else {
            (question, "Up to 4 photos per question.")
        }
    }

    fn new_chat(&mut self) {
        self.pending = None;
        self.waiting = None;
        self.live.clear();
        self.photos = Default::default();
        self.conv = Conversation::new();
        self.transcript.clear();
        self.board_note = None;
        self.walk = None;
        self.marks.borrow_mut().clear();
    }

    /// Takes a finished call, runs tools and sends again as needed.
    fn poll(&mut self, ctx: &egui::Context, cx: &mut PanelCtx<'_>) {
        let Some(rx) = &self.pending else { return };
        let reply = loop {
            match rx.try_recv() {
                Ok(Msg::Text(t)) => self.live.push_str(&t),
                Ok(Msg::Done(r)) => break r,
                Ok(Msg::Found(found)) => {
                    self.pending = None;
                    if let Some(w) = self.waiting.take() {
                        self.conv.add_tool_outputs(w.finish(found));
                        self.send(ctx);
                    }
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => break Err(AiError::Network("stopped".into())),
            }
        };
        self.pending = None;
        let resp = match reply {
            Ok(r) => r,
            Err(e) => {
                self.keep_partial();
                self.transcript.push(Entry::Error(e.to_string()));
                if self.uses_server() {
                    // Credits or limits may have changed; show why.
                    let a = self.config.server.clone();
                    self.remote.load(ctx, &a, false);
                }
                return;
            }
        };
        // The finished answer replaces what was shown while it was written;
        // after a refusal none of it stays.
        self.live.clear();
        let say = |t: &mut Vec<Entry>, text: String| {
            if !text.is_empty() {
                t.push(Entry::Assistant(text));
            }
        };
        match self.conv.apply(resp) {
            Step::Reply { text } if text.is_empty() => {
                self.transcript
                    .push(Entry::Notice("Claude had nothing to add.".into()));
            }
            Step::Reply { text } => say(&mut self.transcript, text),
            Step::Tools { text, calls } => {
                say(&mut self.transcript, text);
                let mut outs = Vec::new();
                let mut searches = Vec::new();
                let mut marks = self.marks.borrow_mut();
                let mut tcx = tools::ToolCx {
                    scene: cx.scene,
                    selection: cx.selection,
                    actions: cx.actions,
                    marks: &mut marks,
                    walk: &mut self.walk,
                };
                for c in &calls {
                    self.transcript.push(Entry::Tool(tools::describe(c)));
                    if c.name == COMMUNITY_NOTES && !self.sources.is_empty() {
                        searches.push(c.clone());
                        outs.push(None);
                    } else {
                        outs.push(Some(tools::run(&mut tcx, c)));
                    }
                }
                drop(marks);
                let w = community::Waiting {
                    outs,
                    ids: searches.iter().map(|c| c.id.clone()).collect(),
                };
                if searches.is_empty() {
                    self.conv.add_tool_outputs(w.finish(Vec::new()));
                    self.send(ctx);
                } else {
                    self.waiting = Some(w);
                    self.search_notes(ctx, cx.scene.map(|s| s.path.clone()), searches);
                }
            }
            Step::Continue => self.send(ctx),
            Step::Refused { category } => {
                // The question went, and with it the news that the board
                // changed: say it with the next one.
                if self.board_note.is_none() && !self.conv.is_empty() {
                    self.board_note = self.sent_note.take();
                }
                let why = category.map(|c| format!(" ({c})")).unwrap_or_default();
                self.transcript.push(Entry::Notice(format!(
                    "Claude declined to answer that{why}. Try asking another way."
                )));
            }
            Step::Truncated { text } => {
                say(&mut self.transcript, text);
                self.transcript.push(Entry::Notice(
                    "The answer was cut off. Ask a narrower question, or start a new chat.".into(),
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

/// Adds AI help to the app: the panel, and the overlay for its marks.
pub fn install(panels: &mut crate::ext::Panels, overlays: &mut crate::ext::Overlays, p: AiHelp) {
    overlays.register(p.overlay());
    panels.register(Box::new(p));
}

impl AiHelp {
    /// A walkthrough names parts of one board; it ends with that board.
    fn end_walk_for_board(&mut self) {
        if self.walk.take().is_some() {
            self.transcript.push(Entry::Notice(
                "The walkthrough ended because the board changed.".into(),
            ));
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
                self.end_walk_for_board();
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
                self.end_walk_for_board();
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

    fn default_size(&self) -> Option<egui::Vec2> {
        Some(egui::vec2(400.0, 600.0))
    }

    fn take_files(&mut self, ctx: &egui::Context, files: &[PathBuf]) -> bool {
        if !self.config.enabled {
            return false;
        }
        let (room, why) = self.photo_room();
        self.photos.add_files(ctx, files, room, why);
        true
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>) {
        let ctx = ui.ctx().clone();
        self.remote.poll();
        self.photos.poll();
        self.poll(&ctx, cx);
        self.names.sync(cx.scene);
        self.draw(ui, &ctx, cx);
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
                    {"type": "tool_use", "id": "c", "name": "mark", "input": {"items": [
                        {"part": "U7", "label": "3.3 V regulator?", "tone": "focus"},
                        {"net": "/EN_3V3", "tone": "info"}
                    ]}},
                    {"type": "tool_use", "id": "d", "name": "start_walkthrough", "input": {
                        "title": "No 3.3 V",
                        "steps": [
                            {"text": "Board powered, meter on DC volts: measure /EN_3V3 at R22 pin 2.",
                             "part": "R22", "pin": "2", "expect": "a few volts (on)"},
                            {"text": "Power off. Diode mode from U7 pin 6 to ground.",
                             "part": "U7", "pin": "6", "expect": "about 0.4 to 0.7 V, not 0"},
                            {"text": "Look at U7 for heat or damage with power on.", "part": "U7"}
                        ]
                    }}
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
**/EN_3V3** is the enable line of the 3.3 V supply. It joins R22 pin 2, Q3 pin 1, U7 pin 6 \
and pin 31 of J1. That U7 is the 3.3 V regulator is an inference from the net name; check \
its part number on the board.

I marked U7 and /EN_3V3 on the board and started a three-step walkthrough below:

1. Is U7 being told to turn on?
2. Is its enable pin shorted?
3. Is U7 itself damaged?

Send me the results when you are done.";

    fn demo(_: ApiKey) -> Arc<dyn Provider> {
        Arc::new(Demo)
    }

    static PRESS: std::sync::Mutex<Option<(walk::Outcome, String)>> = std::sync::Mutex::new(None);

    /// Records the current walkthrough step on the next frame, as if the
    /// user typed `note` and pressed the button for `o`.
    pub fn press(o: walk::Outcome, note: &str) {
        *PRESS.lock().unwrap() = Some((o, note.to_owned()));
    }

    pub(super) fn take_press() -> Option<(walk::Outcome, String)> {
        PRESS.lock().unwrap().take()
    }

    /// AI help paid for by the server at `address`, signed in through
    /// `servers` (a `servers.json`), with its settings shown.
    pub fn server_panel(address: &str, servers: PathBuf) -> AiHelp {
        let mut p = AiHelp::new(None, Box::new(MemoryStore::default())).with_servers(Some(servers));
        p.config.enabled = true;
        p.remote.refresh_list();
        // The saved address is normalised (https://host:port).
        let host = address.trim_start_matches("https://");
        p.config.server = (p.remote.servers.iter())
            .find(|s| s.address.ends_with(host))
            .map(|s| s.address.clone())
            .unwrap_or_else(|| address.to_owned());
        p.show_settings = true;
        p
    }

    /// What Claude gets when it searches the notes of the servers in
    /// `servers.json`.
    pub fn search_notes(
        servers: &std::path::Path,
        board: &std::path::Path,
        text: &str,
    ) -> serde_json::Value {
        let mut r = server::Remote::default();
        r.path = Some(servers.to_owned());
        let call = ToolCall {
            id: "t".into(),
            name: COMMUNITY_NOTES.into(),
            input: serde_json::json!({"text": text}),
        };
        let out = community::run(&r.note_sources(None), Some(board), &call);
        serde_json::from_str(&out.content).unwrap_or_default()
    }

    /// Stops halfway through its answer and waits there.
    struct Half;

    impl Provider for Half {
        fn name(&self) -> &str {
            "demo"
        }
        fn send(&self, _: &freebv_ai::Request) -> Result<Response, AiError> {
            Err(AiError::Stopped)
        }
        fn stream(
            &self,
            _: &freebv_ai::Request,
            on_text: freebv_ai::OnText<'_>,
        ) -> Result<Response, AiError> {
            on_text(PHOTO_ANSWER);
            // Longer than the screenshot takes.
            std::thread::sleep(std::time::Duration::from_secs(20));
            Err(AiError::Stopped)
        }
    }

    const PHOTO_ANSWER: &str = "\
I can see a dark, lifted spot next to the larger chip in your photo. If the big chip is U7, \
the small part beside it could be R22, on /EN_3V3, but I can't read its marking.

Before replacing anything, check it with the power";

    /// A question with a photo, its answer still being written; another
    /// photo waits for the next one.
    pub fn photo_panel(question: &str, photo: image::DynamicImage) -> AiHelp {
        let store = MemoryStore::default();
        let _ = store.set("sk-ant-api03-demo-not-a-real-key-7f3a");
        let mut p = AiHelp::new(None, Box::new(store));
        p.make_provider = |_| Arc::new(Half);
        p.config.enabled = true;
        p.photos.put("burnt.jpg", photo.clone());
        p.input = question.into();
        p
    }

    impl AiHelp {
        /// Sends what is typed, then attaches `next`.
        pub fn demo_ask(&mut self, ctx: &egui::Context, next: image::DynamicImage) {
            self.ask(ctx);
            self.photos.put("other-side.jpg", next);
        }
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
