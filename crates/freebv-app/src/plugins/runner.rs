//! Runs one viewer plugin on its own thread, so a slow plugin never holds
//! up a frame. The UI sends [`Msg`]s; after each batch the thread renders
//! the plugin's panels and overlay into [`Shared`] and asks for a repaint.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};

use freebv_core::Board;
use freebv_plugin_host::wit::{Draw, Event, Input, Registration, Selection, Widget};
use freebv_plugin_host::{Error, Grants, LogLine, NoteInfo, Request, ViewerPlugin, ViewerSetup};

/// Log lines kept for the Plugins window.
const LOG_LINES: usize = 50;

/// Something for the plugin to know or do.
pub enum Msg {
    /// A board was opened (with its format name), or closed (`None`).
    Board(Option<(Arc<Board>, String)>),
    Selection(Selection),
    Notes(Vec<NoteInfo>),
    Input(String, Input),
    Command(String),
    Grants(Grants),
}

/// What the UI reads each frame.
#[derive(Default)]
pub struct Shared {
    /// `None` while loading; then the plugin's registration or why it
    /// did not load.
    pub loaded: Option<Result<Registration, String>>,
    pub panels: HashMap<String, Vec<Widget>>,
    pub overlay: Vec<Draw>,
    pub requests: Vec<Request>,
    pub logs: Vec<LogLine>,
    pub faults: u32,
    pub disabled: bool,
    pub last_error: Option<String>,
}

/// A running viewer plugin.
pub struct Runner {
    tx: Sender<Msg>,
    shared: Arc<Mutex<Shared>>,
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Runner {
    /// Compiles and starts the plugin on a new thread.
    pub fn start(wasm: Vec<u8>, setup: ViewerSetup, repaint: egui::Context) -> Runner {
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let s = shared.clone();
        let name = format!("plugin-{}", setup.id);
        let spawned = std::thread::Builder::new()
            .name(name)
            .spawn(move || run(wasm, setup, rx, s, repaint));
        if let Err(e) = spawned {
            lock(&shared).loaded = Some(Err(format!("cannot start a thread: {e}")));
        }
        Runner { tx, shared }
    }

    pub fn send(&self, msg: Msg) {
        let _ = self.tx.send(msg);
    }

    pub fn shared(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }

    pub fn sender(&self) -> Sender<Msg> {
        self.tx.clone()
    }

    pub fn handle(&self) -> Arc<Mutex<Shared>> {
        self.shared.clone()
    }
}

fn note_error(shared: &Mutex<Shared>, p: &ViewerPlugin, e: Error) {
    let mut s = lock(shared);
    s.faults = p.faults();
    s.disabled = p.is_disabled();
    s.last_error = Some(e.to_string());
}

fn run(
    wasm: Vec<u8>,
    setup: ViewerSetup,
    rx: Receiver<Msg>,
    shared: Arc<Mutex<Shared>>,
    repaint: egui::Context,
) {
    let mut p = match ViewerPlugin::load(&wasm, setup) {
        Ok(p) => p,
        Err(e) => {
            lock(&shared).loaded = Some(Err(e.to_string()));
            repaint.request_repaint();
            return;
        }
    };
    drop(wasm);
    lock(&shared).loaded = Some(Ok(p.registration().clone()));
    render(&mut p, &shared);
    repaint.request_repaint();
    // Ends when the app drops the runner.
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        batch.extend(rx.try_iter());
        for m in batch {
            let r = match m {
                Msg::Board(Some((board, format))) => {
                    p.set_board(Some(&board));
                    p.event(&Event::BoardOpened(format))
                }
                Msg::Board(None) => {
                    p.set_board(None);
                    p.set_selection(None, None, Vec::new());
                    p.event(&Event::BoardClosed)
                }
                Msg::Selection(sel) => {
                    p.set_selection(sel.net.clone(), sel.pin.clone(), sel.parts.clone());
                    p.event(&Event::SelectionChanged(sel))
                }
                Msg::Notes(n) => {
                    p.set_notes(n);
                    Ok(())
                }
                Msg::Input(panel, input) => p.input(&panel, &input),
                Msg::Command(id) => p.command(&id),
                Msg::Grants(g) => {
                    p.set_grants(g);
                    Ok(())
                }
            };
            if let Err(e) = r {
                note_error(&shared, &p, e);
            }
        }
        render(&mut p, &shared);
        repaint.request_repaint();
    }
}

fn render(p: &mut ViewerPlugin, shared: &Mutex<Shared>) {
    let ids: Vec<String> = (p.registration().panels.iter())
        .map(|x| x.id.clone())
        .collect();
    let mut panels = HashMap::new();
    for id in ids {
        match p.panel(&id) {
            Ok(w) => {
                panels.insert(id, w);
            }
            Err(e) => note_error(shared, p, e),
        }
    }
    let overlay = p.overlay().unwrap_or_else(|e| {
        note_error(shared, p, e);
        Vec::new()
    });
    let requests = p.take_requests();
    let logs: Vec<LogLine> = {
        let all: Vec<&LogLine> = p.logs().collect();
        let skip = all.len().saturating_sub(LOG_LINES);
        all.into_iter().skip(skip).cloned().collect()
    };
    let mut s = lock(shared);
    if !panels.is_empty() || p.registration().panels.is_empty() {
        s.panels.extend(panels);
    }
    s.overlay = overlay;
    s.requests.extend(requests);
    s.logs = logs;
    s.faults = p.faults();
    s.disabled = p.is_disabled();
}
