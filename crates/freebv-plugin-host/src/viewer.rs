//! Viewer plugins (`freebv:plugin/viewer`): panels, commands, overlays.
//!
//! The app owns one [`ViewerPlugin`] per plugin, normally on a worker
//! thread so a slow plugin never drops frames. It hands the plugin the
//! board, selection and notes as data, calls in with events and input, and
//! collects what the plugin asked for as [`Request`]s to apply itself.

use std::collections::VecDeque;
use std::sync::Arc;

use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Store, StoreLimits, StoreLimitsBuilder};

use crate::bindings::exports::freebv::plugin::viewer_plugin::{Event, Registration};
use crate::bindings::freebv::plugin::host::{self, NavigateTo};
use crate::bindings::freebv::plugin::types::{self, Level, Selection};
use crate::bindings::freebv::plugin::ui::{self, Draw, Input, Widget};
use crate::bindings::{Viewer, ViewerPre};
use crate::engine::{compile, engine, Limits};
use crate::manifest::valid_id;
use crate::{Error, Grants, Permission, Storage};

/// Faults before a plugin is turned off.
pub const MAX_FAULTS: u32 = 3;
const MAX_LOG: usize = 200;
const MAX_LOG_LINE: usize = 1000;
const MAX_WIDGETS: usize = 5000;
const MAX_SHAPES: usize = 50_000;
const MAX_PANELS: usize = 16;
const MAX_COMMANDS: usize = 64;
const MAX_REQUESTS: usize = 256;
const MAX_HTTP_BODY: usize = 1 << 20;
/// Largest HTTP response handed back to a plugin.
pub const MAX_HTTP_RESPONSE: usize = 4 << 20;
const MAX_NOTE: usize = 16 << 10;

pub use host::{Header, HttpRequest, HttpResponse};

/// Sends HTTPS requests for plugins. The host has already checked the
/// scheme, host permission and sizes; the implementation must not follow
/// redirects, must time out, and must cut responses at `max_response`
/// bytes (or fail).
pub trait Net: Send + Sync {
    fn send(&self, request: &HttpRequest, max_response: usize) -> Result<HttpResponse, String>;
}

/// A note on the open board, as the plugin interface sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteInfo {
    /// `board`, `part:<name>`, `net:<name>` or `pin:<part>.<pin>`.
    pub target: String,
    pub text: String,
}

/// Something a plugin asked the app to do, already permission-checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Navigate(NavigateTo),
    Clipboard(String),
    AddNote(NoteInfo),
}

/// One line of a plugin's log.
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    pub level: Level,
    pub text: String,
}

/// What the app gives a plugin when loading it.
pub struct ViewerSetup {
    pub id: String,
    pub grants: Grants,
    /// For `file.plugin-dir`; `None` refuses storage calls.
    pub storage: Option<Storage>,
    /// For `net:<host>`; `None` refuses network calls.
    pub net: Option<Arc<dyn Net>>,
}

pub(crate) struct State {
    id: String,
    grants: Grants,
    limits: StoreLimits,
    board: Option<Arc<types::Board>>,
    selection: Selection,
    notes: Vec<NoteInfo>,
    storage: Option<Storage>,
    net: Option<Arc<dyn Net>>,
    requests: Vec<Request>,
    logs: VecDeque<LogLine>,
}

impl State {
    fn new(setup: ViewerSetup) -> State {
        State {
            id: setup.id,
            grants: setup.grants,
            limits: store_limits(Limits::UI.memory),
            board: None,
            selection: empty_selection(),
            notes: Vec::new(),
            storage: setup.storage,
            net: setup.net,
            requests: Vec::new(),
            logs: VecDeque::new(),
        }
    }

    fn push_log(&mut self, level: Level, mut text: String) {
        if text.len() > MAX_LOG_LINE {
            let mut end = MAX_LOG_LINE;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push('…');
        }
        if self.logs.len() >= MAX_LOG {
            self.logs.pop_front();
        }
        self.logs.push_back(LogLine { level, text });
    }

    fn request(&mut self, r: Request) -> Result<(), String> {
        if self.requests.len() >= MAX_REQUESTS {
            return Err("too many requests in one call".into());
        }
        self.requests.push(r);
        Ok(())
    }

    fn storage(&self) -> Result<&Storage, String> {
        self.grants.check(&Permission::FilePluginDir)?;
        self.storage
            .as_ref()
            .ok_or_else(|| "storage is not available".to_owned())
    }
}

fn empty_selection() -> Selection {
    Selection {
        net: None,
        pin: None,
        parts: Vec::new(),
    }
}

fn store_limits(memory: usize) -> StoreLimits {
    StoreLimitsBuilder::new()
        .memory_size(memory)
        .table_elements(100_000)
        .instances(32)
        .tables(32)
        .memories(4)
        .trap_on_grow_failure(true)
        .build()
}

impl types::Host for State {}
impl ui::Host for State {}

/// The host part of a URL: `https://<host>[/...]`, lower case letters,
/// digits, dots and dashes only (no user info, port or escapes).
pub(crate) fn https_host(url: &str) -> Result<&str, String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "only https URLs are allowed".to_owned())?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    if !crate::valid_host(host) {
        return Err(format!("URL host {host:?} is not a plain host name"));
    }
    if url.len() > 4096 || url.chars().any(|c| c.is_control() || c == ' ') {
        return Err("bad URL".into());
    }
    Ok(host)
}

fn header_ok(h: &Header) -> bool {
    let name = h.name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && ![
            "host",
            "content-length",
            "transfer-encoding",
            "connection",
            "cookie",
        ]
        .contains(&name.as_str())
        && h.value.len() <= 8192
        && !h.value.chars().any(|c| c.is_control() && c != '\t')
}

impl host::Host for State {
    fn log(&mut self, level: Level, message: String) {
        self.push_log(level, message);
    }

    fn board_open(&mut self) -> bool {
        self.board.is_some()
    }

    fn read_board(&mut self) -> Result<types::Board, String> {
        self.grants.check(&Permission::BoardRead)?;
        self.board
            .as_deref()
            .cloned()
            .ok_or_else(|| "no board is open".to_owned())
    }

    fn read_selection(&mut self) -> Result<Selection, String> {
        self.grants.check(&Permission::BoardRead)?;
        Ok(self.selection.clone())
    }

    fn storage_get(&mut self, key: String) -> Result<Option<Vec<u8>>, String> {
        self.storage()?.get(&key)
    }

    fn storage_set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        self.storage()?.set(&key, &value)
    }

    fn storage_delete(&mut self, key: String) -> Result<(), String> {
        self.storage()?.delete(&key)
    }

    fn storage_keys(&mut self) -> Result<Vec<String>, String> {
        self.storage()?.keys()
    }

    fn clipboard_write(&mut self, text: String) -> Result<(), String> {
        self.grants.check(&Permission::ClipboardWrite)?;
        if text.len() > 1 << 20 {
            return Err("text is too long".into());
        }
        self.request(Request::Clipboard(text))
    }

    fn http(&mut self, request: HttpRequest) -> Result<HttpResponse, String> {
        let host = https_host(&request.url)?;
        self.grants.check(&Permission::Net(host.to_owned()))?;
        if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&request.method.as_str()) {
            return Err(format!("method {:?} is not allowed", request.method));
        }
        if request.body.len() > MAX_HTTP_BODY {
            return Err("request body is too big".into());
        }
        if request.headers.len() > 32 || !request.headers.iter().all(header_ok) {
            return Err("a request header is not allowed".into());
        }
        let net = self
            .net
            .clone()
            .ok_or_else(|| "network is not available".to_owned())?;
        let mut resp = net.send(&request, MAX_HTTP_RESPONSE)?;
        resp.body.truncate(MAX_HTTP_RESPONSE);
        Ok(resp)
    }

    fn navigate(&mut self, target: NavigateTo) -> Result<(), String> {
        self.grants.check(&Permission::ViewNavigate)?;
        self.request(Request::Navigate(target))
    }

    fn read_notes(&mut self) -> Result<Vec<host::Note>, String> {
        self.grants.check(&Permission::NotesRead)?;
        Ok((self.notes.iter())
            .map(|n| host::Note {
                target: n.target.clone(),
                text: n.text.clone(),
            })
            .collect())
    }

    fn add_note(&mut self, note: host::Note) -> Result<(), String> {
        self.grants.check(&Permission::NotesWrite)?;
        if self.board.is_none() {
            return Err("no board is open".into());
        }
        if note.text.trim().is_empty() || note.text.len() > MAX_NOTE || note.target.len() > 256 {
            return Err("note is empty or too long".into());
        }
        self.request(Request::AddNote(NoteInfo {
            target: note.target,
            text: note.text,
        }))
    }
}

/// A loaded viewer plugin.
pub struct ViewerPlugin {
    pre: ViewerPre<State>,
    store: Store<State>,
    inst: Option<Viewer>,
    registration: Registration,
    faults: u32,
    disabled: bool,
    last_fault: Option<String>,
}

fn linker() -> Result<Linker<State>, Error> {
    let mut l = Linker::new(engine());
    Viewer::add_to_linker::<State, HasSelf<State>>(&mut l, |s| s)
        .map_err(|e| Error::Load(format!("{e:#}")))?;
    Ok(l)
}

fn new_store(state: State) -> Store<State> {
    let mut store = Store::new(engine(), state);
    store.limiter(|s| &mut s.limits);
    store.epoch_deadline_trap();
    store
}

fn arm(store: &mut Store<State>, limits: Limits) {
    // Only fails when fuel is off, and the engine turns it on.
    let _ = store.set_fuel(limits.fuel);
    store.set_epoch_deadline(limits.ticks());
}

fn check_registration(r: &Registration, grants: &Grants) -> Result<(), Error> {
    let refuse = |m: String| Err(Error::Refused(m));
    if !r.panels.is_empty() && !grants.has(&Permission::UiPanel) {
        return refuse("plugin adds panels without ui.panel".into());
    }
    if !r.commands.is_empty() && !grants.has(&Permission::UiCommand) {
        return refuse("plugin adds commands without ui.command".into());
    }
    if r.overlay && !grants.has(&Permission::BoardAnnotate) {
        return refuse("plugin draws an overlay without board.annotate".into());
    }
    if r.panels.len() > MAX_PANELS || r.commands.len() > MAX_COMMANDS {
        return refuse("plugin adds too many panels or commands".into());
    }
    let panels = r.panels.iter().map(|p| (&p.id, &p.title));
    let commands = r.commands.iter().map(|c| (&c.id, &c.label));
    for list in [panels.collect::<Vec<_>>(), commands.collect()] {
        let mut ids: Vec<&str> = Vec::new();
        for (id, label) in list {
            if !valid_id(id) || ids.contains(&id.as_str()) {
                return refuse(format!(
                    "panel or command id {id:?} is not valid or repeats"
                ));
            }
            if label.trim().is_empty() || label.len() > 64 || label.chars().any(char::is_control) {
                return refuse(format!("label of {id:?} must be 1 to 64 characters"));
            }
            ids.push(id);
        }
    }
    Ok(())
}

impl ViewerPlugin {
    /// Compiles and starts a plugin, calls its `init` and checks what it
    /// registers against its grants.
    pub fn load(wasm: &[u8], setup: ViewerSetup) -> Result<ViewerPlugin, Error> {
        Self::from_component(&compile(wasm)?, setup)
    }

    pub fn from_component(c: &Component, setup: ViewerSetup) -> Result<ViewerPlugin, Error> {
        let pre = linker()?
            .instantiate_pre(c)
            .map_err(|e| Error::Load(format!("{e:#}")))?;
        let pre = ViewerPre::new(pre).map_err(|e| Error::Load(format!("{e:#}")))?;
        let grants = setup.grants.clone();
        let mut store = new_store(State::new(setup));
        arm(&mut store, Limits::UI);
        let inst = pre
            .instantiate(&mut store)
            .map_err(|e| Error::Load(format!("{e:#}")))?;
        let registration = inst
            .freebv_plugin_viewer_plugin()
            .call_init(&mut store)
            .map_err(|e| Error::Load(format!("init failed: {e:#}")))?;
        check_registration(&registration, &grants)?;
        Ok(ViewerPlugin {
            pre,
            store,
            inst: Some(inst),
            registration,
            faults: 0,
            disabled: false,
            last_fault: None,
        })
    }

    pub fn id(&self) -> &str {
        &self.store.data().id
    }

    /// What the plugin added when it loaded.
    pub fn registration(&self) -> &Registration {
        &self.registration
    }

    pub fn grants(&self) -> &Grants {
        &self.store.data().grants
    }

    /// Changes permissions; takes effect on the next call.
    pub fn set_grants(&mut self, grants: Grants) {
        self.store.data_mut().grants = grants;
    }

    pub fn faults(&self) -> u32 {
        self.faults
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub fn last_fault(&self) -> Option<&str> {
        self.last_fault.as_deref()
    }

    /// Hands the plugin a board (or none). Converted once here, not per call.
    pub fn set_board(&mut self, board: Option<&freebv_core::Board>) {
        self.store.data_mut().board = board.map(|b| Arc::new(crate::board::to_wit(b)));
    }

    pub fn set_selection(
        &mut self,
        net: Option<String>,
        pin: Option<(String, String)>,
        parts: Vec<String>,
    ) {
        self.store.data_mut().selection = Selection { net, pin, parts };
    }

    pub fn set_notes(&mut self, notes: Vec<NoteInfo>) {
        self.store.data_mut().notes = notes;
    }

    /// What the plugin asked for since the last call to this.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.store.data_mut().requests)
    }

    pub fn logs(&self) -> impl Iterator<Item = &LogLine> {
        self.store.data().logs.iter()
    }

    fn call<R>(
        &mut self,
        limits: Limits,
        f: impl FnOnce(&Viewer, &mut Store<State>) -> wasmtime::Result<R>,
    ) -> Result<R, Error> {
        if self.disabled {
            return Err(Error::Disabled);
        }
        if self.inst.is_none() {
            arm(&mut self.store, Limits::UI);
            let started = self.pre.instantiate(&mut self.store).and_then(|i| {
                i.freebv_plugin_viewer_plugin()
                    .call_init(&mut self.store)
                    .map(|_| i)
            });
            match started {
                Ok(i) => self.inst = Some(i),
                Err(e) => return Err(self.fault(e)),
            }
        }
        arm(&mut self.store, limits);
        let Some(inst) = &self.inst else {
            return Err(Error::Disabled);
        };
        match f(inst, &mut self.store) {
            Ok(r) => Ok(r),
            Err(e) => Err(self.fault(e)),
        }
    }

    /// Records a fault and starts the next call from a fresh instance in a
    /// fresh store, so nothing a broken instance left behind survives.
    fn fault(&mut self, e: wasmtime::Error) -> Error {
        let msg = match e.downcast_ref::<wasmtime::Trap>() {
            Some(wasmtime::Trap::OutOfFuel) => "ran out of its instruction budget".to_owned(),
            Some(wasmtime::Trap::Interrupt) => "took too long".to_owned(),
            _ => format!("{e:#}"),
        };
        self.faults += 1;
        self.inst = None;
        let old = std::mem::replace(
            &mut self.store,
            new_store(State::new(ViewerSetup {
                id: String::new(),
                grants: Grants::default(),
                storage: None,
                net: None,
            })),
        );
        let mut state = old.into_data();
        state.limits = store_limits(Limits::UI.memory);
        state.requests.clear();
        state.push_log(Level::Error, format!("fault: {msg}"));
        self.store = new_store(state);
        if self.faults >= MAX_FAULTS {
            self.disabled = true;
        }
        self.last_fault = Some(msg.clone());
        Error::Fault(msg)
    }

    pub fn event(&mut self, event: &Event) -> Result<(), Error> {
        self.call(Limits::UI, |i, s| {
            i.freebv_plugin_viewer_plugin().call_on_event(s, event)
        })
    }

    pub fn panel(&mut self, id: &str) -> Result<Vec<Widget>, Error> {
        let mut w = self.call(Limits::UI, |i, s| {
            i.freebv_plugin_viewer_plugin().call_panel(s, id)
        })?;
        w.truncate(MAX_WIDGETS);
        Ok(w)
    }

    pub fn input(&mut self, panel: &str, input: &Input) -> Result<(), Error> {
        self.call(Limits::COMMAND, |i, s| {
            i.freebv_plugin_viewer_plugin()
                .call_panel_input(s, panel, input)
        })
    }

    pub fn command(&mut self, id: &str) -> Result<(), Error> {
        self.call(Limits::COMMAND, |i, s| {
            i.freebv_plugin_viewer_plugin().call_run_command(s, id)
        })
    }

    /// The overlay shapes; empty unless the plugin registered an overlay
    /// and still holds `board.annotate`.
    pub fn overlay(&mut self) -> Result<Vec<Draw>, Error> {
        if !self.registration.overlay || !self.grants().has(&Permission::BoardAnnotate) {
            return Ok(Vec::new());
        }
        let mut d = self.call(Limits::UI, |i, s| {
            i.freebv_plugin_viewer_plugin().call_overlay(s)
        })?;
        d.truncate(MAX_SHAPES);
        Ok(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_hosts() {
        assert_eq!(
            https_host("https://api.example.com/x?y").unwrap(),
            "api.example.com"
        );
        assert_eq!(
            https_host("https://api.example.com").unwrap(),
            "api.example.com"
        );
        for bad in [
            "http://api.example.com/",
            "https://user@api.example.com/",
            "https://api.example.com:8443/",
            "https://API.example.com/",
            "https://api.example.com\\@evil.com/",
            "https://127.0.0.1/",
            "https:///x",
            "ftp://x.com",
        ] {
            assert!(https_host(bad).is_err(), "{bad}");
        }
    }
}
