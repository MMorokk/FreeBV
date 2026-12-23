//! Plugins in the app: loading, consent, running and wiring them to the
//! app's extension points (panels, commands, overlays, formats).
//!
//! The sandbox itself is `freebv-plugin-host`. Here a viewer plugin runs on
//! its own thread ([`runner`]); its panels and overlay register in
//! `ext::Panels` / `ext::Overlays` under `<plugin>/<id>`, its commands in
//! `ext::CommandRegistry`. A format plugin's formats join the registry used
//! to open boards ([`formats`]).
//!
//! Until signed packages arrive, plugins load only in developer mode, from
//! a local folder (`source = "dev:<folder>"` in the settings).

pub mod browse;
pub mod cli;
pub mod formats;
pub mod install;
mod net;
pub mod runner;
pub mod ui;
pub mod view;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use freebv_core::Board;
use freebv_plugin_host::wit::{NavigateTo, Selection};
use freebv_plugin_host::{
    FormatPlugin, Grants, Kind, Manifest, NoteInfo, Permission, Request, Storage, ViewerSetup,
};

use crate::ext::commands::CommandInfo;
use crate::ext::{AppEvent, CommandRegistry, Overlays, Panels};
use crate::settings::{PluginEntry, PluginSettings};

use runner::{Msg, Runner};

/// Settings `source` prefix of plugins loaded from a local folder.
pub const DEV_PREFIX: &str = "dev:";
/// Largest component file read.
const MAX_WASM: u64 = 64 << 20;

/// The app's extension points, borrowed together.
pub struct Ext<'a> {
    pub panels: &'a mut Panels,
    pub overlays: &'a mut Overlays,
    pub commands: &'a mut CommandRegistry,
}

/// How a plugin is running.
pub enum Running {
    Viewer(Runner),
    Format(Arc<FormatPlugin>),
}

/// An installed plugin the app knows about this session.
pub struct Loaded {
    pub manifest: Manifest,
    pub running: Option<Running>,
    /// Its panels, commands and overlay are registered.
    pub registered: bool,
    /// Why it is not running.
    pub error: Option<String>,
}

/// The install (consent) screen.
#[derive(Debug)]
pub struct Consent {
    pub manifest: Manifest,
    pub folder: PathBuf,
    /// Each permission and whether it is ticked.
    pub ticks: Vec<(Permission, bool)>,
    /// "Unsigned (developer mode)", later the signature status.
    pub signature: String,
    /// Who asked: "you", or a server's name.
    pub requested_by: String,
    /// Already installed: this replaces it.
    pub replaces: Option<String>,
}

/// Everything plugin-related the app keeps.
#[derive(Default)]
pub struct Plugins {
    /// Where plugins keep their own data, one folder each.
    pub data_dir: Option<PathBuf>,
    /// Where installed packages are unpacked, one folder each.
    pub pkg_dir: Option<PathBuf>,
    /// Registries as last fetched.
    pub catalog: Vec<install::Fetched>,
    /// Registry fetches and downloads in progress.
    pub tasks: Vec<install::Task>,
    /// The package on the install screen.
    pub pending: Option<install::PendingPackage>,
    /// Update state of registry plugins, from the last refresh.
    pub updates: BTreeMap<String, freebv_plugin_host::registry::UpdateState>,
    /// The registry URL being typed.
    pub new_registry: String,
    /// By plugin id: what is installed and loaded this session.
    pub loaded: BTreeMap<String, Loaded>,
    pub window: bool,
    pub consent: Option<Consent>,
    /// The last problem with loading a folder, shown in the window.
    pub notice: Option<String>,
    net: Option<Arc<net::UreqNet>>,
    board: Option<(Arc<Board>, String)>,
    selection: Option<Selection>,
    notes: Vec<NoteInfo>,
}

/// A plugin folder: its manifest and component.
pub fn read_folder(folder: &Path) -> Result<(Manifest, Vec<u8>), String> {
    let text = std::fs::read_to_string(folder.join("plugin.toml"))
        .map_err(|e| format!("cannot read plugin.toml in {}: {e}", folder.display()))?;
    let m = Manifest::parse(&text).map_err(|e| e.to_string())?;
    // A plain cargo build puts the file under target/; look there too.
    let candidates = [
        folder.join(&m.wasm),
        folder
            .join("target/wasm32-unknown-unknown/release")
            .join(&m.wasm),
    ];
    let path = candidates
        .iter()
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{} not found in {}", m.wasm, folder.display()))?;
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if len > MAX_WASM {
        return Err(format!("{} is larger than 64 MiB", m.wasm));
    }
    let wasm = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if let Some(want) = &m.sha256 {
        use sha2::Digest;
        let got: String = sha2::Sha256::digest(&wasm)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if &got != want {
            return Err(format!(
                "{} does not match the sha256 in plugin.toml",
                m.wasm
            ));
        }
    }
    Ok((m, wasm))
}

/// What the user granted, limited to what the manifest asks for now, so
/// a changed manifest never gains a permission by itself.
pub fn grants_for(m: &Manifest, entry: &PluginEntry) -> Grants {
    Grants::new(
        (m.permissions.iter())
            .filter(|p| entry.granted.contains(&p.to_string()))
            .cloned()
            .collect(),
    )
}

/// The folder of a developer-mode plugin.
pub fn dev_folder(entry: &PluginEntry) -> Option<PathBuf> {
    entry.source.strip_prefix(DEV_PREFIX).map(PathBuf::from)
}

fn selection_of(info: &crate::ext::SelectionInfo) -> Selection {
    Selection {
        net: info.net.clone(),
        pin: info.pin.clone(),
        parts: info.parts.clone(),
    }
}

impl Plugins {
    pub fn new(store_dir: Option<&Path>) -> Plugins {
        Plugins {
            data_dir: store_dir.map(|d| d.join("plugin-data")),
            pkg_dir: store_dir.map(|d| d.join("plugins")),
            ..Plugins::default()
        }
    }

    /// Starts every enabled plugin the settings list.
    pub fn start_all(&mut self, s: &PluginSettings, ctx: &egui::Context, ext: &mut Ext<'_>) {
        let ids: Vec<String> = s.installed.keys().cloned().collect();
        for id in ids {
            self.start(&id, s, ctx, ext);
        }
    }

    /// The board on screen, for plugins started while it is open.
    /// Without this they would see no board until the next one opens.
    pub fn catch_up(
        &mut self,
        board: &Board,
        format: &str,
        selection: &crate::ext::SelectionInfo,
        notes: Vec<NoteInfo>,
    ) {
        self.board = Some((Arc::new(board.clone()), format.to_owned()));
        self.selection = Some(selection_of(selection));
        self.notes = notes;
    }

    /// (Re)starts one plugin from its settings entry.
    pub fn start(&mut self, id: &str, s: &PluginSettings, ctx: &egui::Context, ext: &mut Ext<'_>) {
        self.stop(id, ext);
        let Some(entry) = s.installed.get(id) else {
            return;
        };
        let read = match dev_folder(entry) {
            Some(folder) => read_folder(&folder),
            None => match &self.pkg_dir {
                Some(d) => install::read_installed(&d.join(id), entry),
                None => Err("no place to keep plugins on this computer".into()),
            },
        };
        let (manifest, wasm) = match read {
            Ok(x) => x,
            Err(e) => {
                self.loaded.insert(id.to_owned(), failed(id, e));
                return;
            }
        };
        let mut l = Loaded {
            manifest,
            running: None,
            registered: false,
            error: None,
        };
        if l.manifest.id != id {
            l.error = Some(format!("plugin.toml now says id {:?}", l.manifest.id));
        } else if !s.developer_mode && dev_folder(entry).is_some() {
            l.error = Some("Unsigned: runs only in developer mode".into());
        } else if !entry.enabled {
            l.error = None;
        } else {
            let grants = grants_for(&l.manifest, entry);
            match l.manifest.kind {
                Kind::Viewer => {
                    let storage = (self.data_dir.as_ref())
                        .map(|d| Storage::new(d.join(id), freebv_plugin_host::DEFAULT_CAP));
                    let net = self
                        .net
                        .get_or_insert_with(|| Arc::new(net::UreqNet::new()));
                    let setup = ViewerSetup {
                        id: id.to_owned(),
                        grants,
                        storage,
                        net: Some(net.clone() as Arc<dyn freebv_plugin_host::Net>),
                    };
                    let r = Runner::start(wasm, setup, ctx.clone());
                    if let Some(b) = &self.board {
                        r.send(Msg::Board(Some(b.clone())));
                    }
                    if let Some(sel) = &self.selection {
                        r.send(Msg::Selection(sel.clone()));
                    }
                    r.send(Msg::Notes(self.notes.clone()));
                    l.running = Some(Running::Viewer(r));
                }
                Kind::Format => match FormatPlugin::load(&l.manifest, &wasm) {
                    Ok(f) if grants.has(&Permission::FormatParse) => {
                        l.running = Some(Running::Format(Arc::new(f)));
                    }
                    Ok(_) => l.error = Some("format.parse is not granted".into()),
                    Err(e) => l.error = Some(e.to_string()),
                },
                Kind::Server => l.error = Some("a server plugin; it runs in FreeBV_SRV".into()),
            }
        }
        self.loaded.insert(id.to_owned(), l);
        self.sync_formats();
    }

    /// Stops a plugin and takes away what it added.
    pub fn stop(&mut self, id: &str, ext: &mut Ext<'_>) {
        let prefix = format!("{id}/");
        let ids: Vec<String> = (ext.panels.list())
            .filter(|(pid, _, _)| pid.starts_with(&prefix))
            .map(|(pid, _, _)| pid.to_owned())
            .collect();
        for pid in ids {
            ext.panels.unregister(&pid);
        }
        ext.overlays.unregister(&prefix);
        let cmds: Vec<String> = (ext.commands.iter())
            .filter(|c| c.builtin.is_none() && c.id.starts_with(&prefix))
            .map(|c| c.id.to_string())
            .collect();
        for c in cmds {
            ext.commands.unregister(&c);
        }
        let was_format = matches!(
            self.loaded.get(id).and_then(|l| l.running.as_ref()),
            Some(Running::Format(_))
        );
        self.loaded.remove(id);
        if was_format {
            self.sync_formats();
        }
    }

    fn sync_formats(&self) {
        let mut handlers = Vec::new();
        for l in self.loaded.values() {
            if let Some(Running::Format(f)) = &l.running {
                for d in f.formats() {
                    handlers.push(Arc::new(formats::PluginFormat::new(
                        f.clone(),
                        &l.manifest.name,
                        d,
                    )));
                }
            }
        }
        formats::set_plugin_formats(handlers);
    }

    /// Once a frame: registers what newly loaded plugins add and collects
    /// what they asked for, by plugin id.
    pub fn poll(&mut self, ext: &mut Ext<'_>) -> Vec<(String, Request)> {
        let mut out = Vec::new();
        for (id, l) in &mut self.loaded {
            let Some(Running::Viewer(r)) = &l.running else {
                continue;
            };
            let mut s = r.shared();
            out.extend(s.requests.drain(..).map(|q| (id.clone(), q)));
            let reg = match &s.loaded {
                Some(Ok(reg)) if !l.registered => reg.clone(),
                Some(Err(e)) if l.error.is_none() => {
                    l.error = Some(e.clone());
                    continue;
                }
                _ => continue,
            };
            drop(s);
            l.registered = true;
            let name = l.manifest.name.clone();
            for p in &reg.panels {
                ext.panels.register(Box::new(view::PluginPanel::new(
                    id,
                    &name,
                    p,
                    r.handle(),
                    r.sender(),
                )));
            }
            for c in &reg.commands {
                let _ = ext.commands.register(CommandInfo {
                    id: format!("{id}/{}", c.id).into(),
                    label: format!("{} ({name})", c.label).into(),
                    without_board: !c.needs_board,
                    builtin: None,
                });
            }
            if reg.overlay {
                ext.overlays.register(Box::new(view::PluginOverlay {
                    id: format!("{id}/"),
                    shared: r.handle(),
                }));
            }
        }
        out
    }

    fn viewers(&self) -> impl Iterator<Item = (&String, &Runner)> {
        self.loaded.iter().filter_map(|(id, l)| match &l.running {
            Some(Running::Viewer(r)) => Some((id, r)),
            _ => None,
        })
    }

    /// Hands this frame's events to the running plugins.
    pub fn dispatch(&mut self, events: &[AppEvent], board: Option<&Board>) {
        for e in events {
            match e {
                AppEvent::BoardOpened { format, .. } => {
                    self.board = None;
                    // Copied once per board, and only if a plugin runs.
                    let any = self.viewers().next().is_some();
                    if let (Some(b), true) = (board, any) {
                        self.board = Some((Arc::new(b.clone()), format.clone()));
                    }
                    self.selection = None;
                    for (_, r) in self.viewers() {
                        r.send(Msg::Board(self.board.clone()));
                    }
                }
                AppEvent::BoardClosed { .. } => {
                    self.board = None;
                    self.selection = None;
                    self.notes.clear();
                    for (_, r) in self.viewers() {
                        r.send(Msg::Board(None));
                    }
                }
                AppEvent::SelectionChanged(info) => {
                    let sel = selection_of(info);
                    self.selection = Some(sel.clone());
                    for (_, r) in self.viewers() {
                        r.send(Msg::Selection(sel.clone()));
                    }
                }
                AppEvent::CommandInvoked(id) => {
                    if let Some((plugin, cmd)) = id.split_once('/') {
                        if let Some((_, r)) = self.viewers().find(|(p, _)| *p == plugin) {
                            r.send(Msg::Command(cmd.to_owned()));
                        }
                    }
                }
            }
        }
    }

    /// The open board's notes, for plugins with `notes.read`.
    pub fn set_notes(&mut self, notes: Vec<NoteInfo>) {
        if notes == self.notes {
            return;
        }
        self.notes = notes;
        for (_, r) in self.viewers() {
            r.send(Msg::Notes(self.notes.clone()));
        }
    }

    /// Applies new permission ticks to a running plugin at once.
    pub fn regrant(&self, id: &str, s: &PluginSettings) {
        if let (Some(l), Some(e)) = (self.loaded.get(id), s.installed.get(id)) {
            if let Some(Running::Viewer(r)) = &l.running {
                r.send(Msg::Grants(grants_for(&l.manifest, e)));
            }
        }
    }

    /// Opens the install screen for a plugin folder (developer mode).
    pub fn begin_install(&mut self, folder: PathBuf, s: &PluginSettings) {
        match read_folder(&folder) {
            Ok((manifest, _)) => {
                // A package waiting for consent makes way for this folder.
                self.pending = None;
                let old = s.installed.get(&manifest.id);
                let replaces = old.map(|e| e.version.clone());
                let ticks = (manifest.permissions.iter())
                    .map(|p| {
                        let was = old.is_some_and(|e| e.granted.contains(&p.to_string()));
                        // Network is off until ticked, every time.
                        let on = was || !matches!(p, Permission::Net(_));
                        (p.clone(), on)
                    })
                    .collect();
                self.consent = Some(Consent {
                    manifest,
                    folder,
                    ticks,
                    signature: "Unsigned, from a local folder (developer mode)".into(),
                    requested_by: "you".into(),
                    replaces,
                });
                self.notice = None;
            }
            Err(e) => self.notice = Some(e),
        }
    }

    /// The user accepted the install screen: records it in the settings.
    pub fn finish_install(&mut self, c: Consent, s: &mut PluginSettings) -> String {
        let granted = (c.ticks.iter())
            .filter(|(_, on)| *on)
            .map(|(p, _)| p.to_string())
            .collect();
        let id = c.manifest.id.clone();
        s.installed.insert(
            id.clone(),
            PluginEntry {
                version: c.manifest.version.clone(),
                enabled: true,
                granted,
                auto_update: false,
                source: format!("{DEV_PREFIX}{}", c.folder.display()),
                key: String::new(),
            },
        );
        id
    }

    /// The plugin's data folder.
    pub fn storage(&self, id: &str) -> Option<Storage> {
        (self.data_dir.as_ref()).map(|d| Storage::new(d.join(id), freebv_plugin_host::DEFAULT_CAP))
    }
}

fn failed(id: &str, e: String) -> Loaded {
    Loaded {
        manifest: Manifest {
            id: id.to_owned(),
            name: id.to_owned(),
            version: String::new(),
            publisher: String::new(),
            licence: String::new(),
            source: None,
            description: String::new(),
            kind: Kind::Viewer,
            api: String::new(),
            wasm: String::new(),
            sha256: None,
            permissions: Vec::new(),
            formats: Vec::new(),
        },
        running: None,
        registered: false,
        error: Some(e),
    }
}

/// A plugin's navigation request in the app's terms.
pub fn navigate_action(board: &Board, to: &NavigateTo) -> Vec<crate::app::Action> {
    use crate::app::Action;
    match to {
        NavigateTo::Net(n) => (board.find_net(n))
            .map(|id| vec![Action::SelectNet(id), Action::ZoomNet(id)])
            .unwrap_or_default(),
        NavigateTo::Part(p) => (board.find_part(p))
            .map(|part| {
                vec![
                    Action::SelectPart { part, add: false },
                    Action::ZoomPart(part),
                ]
            })
            .unwrap_or_default(),
        NavigateTo::Pin((part, pin)) => board
            .find_part(part)
            .and_then(|p| {
                (board.part(p).pins.iter())
                    .copied()
                    .find(|&id| board.pin(id).number == *pin)
            })
            .map(|id| vec![Action::SelectPin(id), Action::ZoomPin(id)])
            .unwrap_or_default(),
        NavigateTo::Clear => vec![Action::ClearSelection],
    }
}

/// A note target from a plugin (`board`, `part:U1`, `net:VCC`,
/// `pin:U1.3`), checked against the board.
pub fn note_target(board: &Board, t: &str) -> Option<freebv_store::Target> {
    use freebv_store::Target;
    if t == "board" {
        return Some(Target::Board);
    }
    let (kind, name) = t.split_once(':')?;
    match kind {
        "part" => board.find_part(name).map(|_| Target::part(name)),
        "net" => board.find_net(name).map(|_| Target::net(name)),
        "pin" => {
            let (part, pin) = name.rsplit_once('.')?;
            let p = board.find_part(part)?;
            (board.part(p).pins.iter())
                .any(|&id| board.pin(id).number == pin)
                .then(|| Target::pin(part, pin))
        }
        _ => None,
    }
}

/// A store target as a plugin sees it.
pub fn target_name(t: &freebv_store::Target) -> Option<String> {
    use freebv_store::Target;
    Some(match t {
        Target::Board => "board".into(),
        Target::Part { part } => format!("part:{part}"),
        Target::Net { net } => format!("net:{net}"),
        Target::Pin { part, pin } => format!("pin:{part}.{pin}"),
        Target::Pdf { .. } => return None,
    })
}
