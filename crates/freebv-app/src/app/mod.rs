//! The viewer window: menus, toolbar, board canvas, Inspector, search,
//! settings and status bar.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Rect as ScreenRect, RichText, Sense, Vec2};
use freebv_core::{NetId, PartId, PinId, Point, Rect, Side};

use crate::camera::{Camera, Xf};
use crate::key_prompt::{FileKey, KeyKind, KeyPrompt, PromptOutcome};
use crate::keys::Command;
use crate::meter::Meter;
use crate::notes::{Notes, Resolved};
use crate::render::{self, Highlight, Item, Palette};
use crate::scene::Scene;
use crate::schematic::{SchAction, SchematicPane};
use crate::search::{self, Hit, MatchMode};
use crate::settings::{
    BoardTheme, Dock, FlipAnchor, HiddenMode, MinimapPlace, NetLines, ScrollGesture, Settings,
    ThemeChoice, TraceSettings,
};
use crate::tracing::TraceView;
use freebv_store::{Id, Quantity, Source, Target, ViewState};

const MAX_RECENT: usize = 12;
const MAX_HISTORY: usize = 50;
const ZOOM_RING_SECONDS: f64 = 0.7;

/// Storage keys.
const KEY_SETTINGS: &str = "freebv.settings";
const KEY_RECENT: &str = "freebv.recent";

/// Everything that changes app state goes through here, so UI code can
/// borrow the scene immutably and queue changes.
#[derive(Debug, Clone)]
pub enum Action {
    /// Runs a command by id (see [`crate::ext::CommandRegistry`]). Keys
    /// still map straight to built-in actions; this is for panels, menus
    /// and plugins that only know ids.
    #[allow(dead_code)]
    RunCommand(String),
    /// Shows or hides a registered panel by id.
    TogglePanel(String),
    /// Opens the Servers window on adding this server (from a server list).
    /// `fingerprint` is the one the signed list gives for a self-signed
    /// server.
    AddListedServer {
        address: String,
        fingerprint: Option<String>,
    },
    OpenDialog,
    Open(PathBuf),
    /// File > Close board: the board and its schematic, back to the start
    /// page.
    CloseBoard,
    /// Next (1) or previous (-1) match: the schematic's hits, else the
    /// board search's results.
    FindStep(i32),
    ToggleFullScreen,
    /// Back (-1) or Forward (1) through the places jumped to.
    Navigate(i32),
    /// The actions after this one this frame are a jump Back can return
    /// from (a pick from a list that only selects).
    NavMark,
    SelectPin(PinId),
    SelectNet(NetId),
    SelectPart {
        part: PartId,
        add: bool,
    },
    ClearSelection,
    ViewPart(PartId),
    ZoomPart(PartId),
    ZoomNet(NetId),
    CentrePin(PinId),
    /// Zoom in on one pin's part and ring the pin.
    ZoomPin(PinId),
    PrefixGroup(PartId),
    Copy(String),
    Fit,
    Rotate(i32),
    FlipSide(Option<Pos2>),
    /// A click on the marker of a pad on the hidden side: flip to that
    /// side around the marker and select the pad.
    DiveTo(PinId, Pos2),
    FlipVertical,
    Mirror,
    ToggleButterfly,
    /// The toolbar's Top | Bottom | Both control.
    ShowView(SideView),
    /// View > Inspector: show or hide the panel beside the board.
    ToggleInspector,
    /// The start page's Remove from Recents.
    RemoveRecent(PathBuf),
    /// Show a file in the system's file manager (its folder).
    RevealInFolder(PathBuf),
    Zoom(f64),
    Pan(Vec2),
    JumpTo(Point),
    Screenshot,
    ExportSvg,
    ExportBvr,
    OpenFolder,
    CycleHidden,
    ShowSearch,
    ShowMultisearch,
    ShowSettings,
    /// Settings with the Files section open (File > Default app…).
    ShowFileTypes,
    /// Search the schematic for a board name. `source` says what it is
    /// ("part R12").
    FindInSchematic {
        text: String,
        source: String,
    },
    /// A name picked in the schematic: select it on the board.
    PickFromSchematic(String),
    OpenSchematicDialog,
    OpenSchematic(PathBuf),
    CloseSchematic,
    ToggleSchematic,
    ShowPartFind,
    ShowShortcuts,
    /// Mycelium: follow the selected net across this many link parts.
    SetTraceDepth(u8),
    CycleTraceDepth,
    ToggleConstellation,
    /// View > Diode values: show or hide the board file's diode values.
    ToggleDiodeValues,
    /// Write a new note on a part, pin or net.
    AddNote(Target),
    /// Edit the note with this id.
    EditNote(Id),
    /// Select and show the item a note is on.
    GoToTarget(Target),
    /// Record the multimeter's stable reading on the selected net.
    RecordMeter,
    ShowLibrary,
    ShowServers,
    ShowJobs,
    /// The open board's device window.
    ShowDevice,
    CreateDevice,
    /// Pick files to add to the device.
    AddDeviceFiles(freebv_store::FileKind),
    AddDeviceFile(PathBuf, freebv_store::FileKind),
    OpenDeviceFile(freebv_store::DeviceFile),
    DeleteDevice,
    /// Send the open board's device to the saved server with this index.
    UploadDevice {
        server: usize,
        public: bool,
    },
    ExportPack,
    ImportPackDialog,
    ImportPack(PathBuf),
    ExportCsv,
    EditReadings(crate::notes::ReadingsEdit),
    ShowReadingSets,
    /// Save one reading set as a pack.
    ExportSet(freebv_store::Id),
    WalkStart(crate::readings_ui::WalkKind),
    WalkStep(i32),
    WalkStop,
    /// Pick a photo for the note being edited.
    AttachPhoto,
    ShowGuides,
    /// Move through the open guide's steps.
    GuideStep(i32),
    RecordReading {
        net: NetId,
        quantity: Quantity,
        value: f64,
    },
    ClearReading {
        net: NetId,
        quantity: Quantity,
    },
}

impl Action {
    /// A jump to a part, net or pin (or a pick from a list) that Back can
    /// return from.
    fn is_jump(&self) -> bool {
        matches!(
            self,
            Action::ViewPart(_)
                | Action::ZoomPart(_)
                | Action::ZoomNet(_)
                | Action::CentrePin(_)
                | Action::ZoomPin(_)
                | Action::PickFromSchematic(_)
                | Action::GoToTarget(_)
                | Action::NavMark
        )
    }
}

/// Which side the board view shows: one, or both side by side
/// (butterfly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideView {
    Top,
    Bottom,
    Both,
}

impl SideView {
    pub fn label(self) -> &'static str {
        match self {
            SideView::Top => "Top",
            SideView::Bottom => "Bottom",
            SideView::Both => "Both",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryItem {
    Part(PartId),
    Net(NetId),
}

#[derive(Debug, Default, Clone)]
struct Selection {
    net: Option<NetId>,
    pin: Option<PinId>,
    parts: Vec<PartId>,
}

/// A search key, its hits, and "Did you mean" names when there are none.
type SearchResults = (SearchKey, Vec<Hit>, Vec<Hit>);

struct SearchUi {
    open: bool,
    queries: [String; 3],
    columns: usize,
    mode: MatchMode,
    parts: bool,
    nets: bool,
    active: usize,
    cursor: usize,
    focus: bool,
    /// Results per column, kept until the query or the options change.
    /// Each entry: the key, the hits, and "Did you mean" names when
    /// there are no hits.
    cache: [Option<SearchResults>; 3],
}

type SearchKey = (String, MatchMode, bool, bool);

impl Default for SearchUi {
    fn default() -> Self {
        SearchUi {
            open: false,
            queries: Default::default(),
            columns: 1,
            mode: MatchMode::Smart,
            parts: true,
            nets: true,
            active: 0,
            cursor: 0,
            focus: false,
            cache: Default::default(),
        }
    }
}

#[derive(Default)]
struct MultiUi {
    open: bool,
    text: String,
    include_ground: bool,
    focus: bool,
}

/// Why a board could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    Message(String),
    /// An encrypted FZ or XZZ file needs a key; `rejected` if the given one
    /// failed.
    Key {
        kind: KeyKind,
        rejected: bool,
    },
}

type LoadResult = Result<(Scene, [Option<ColorImage>; 2]), LoadError>;

/// The whole viewer.
pub struct FreeBv {
    /// Frame-time log, when `FREEBV_PERF_LOG` is set.
    pub perf_log: Option<crate::perf::PerfLog>,
    /// Extension points: commands, panels, overlays and events.
    pub commands: crate::ext::CommandRegistry,
    pub panels: crate::ext::Panels,
    pub overlays: crate::ext::Overlays,
    pub events: crate::ext::EventBus,
    /// Plugins: loaded, running, and the Plugins window.
    pub plugins: crate::plugins::Plugins,
    /// Plugin actions queued from outside the Plugins window (the banner).
    plugin_acts: Vec<crate::plugins::ui::PluginAction>,
    pub settings: Settings,
    pub recent: Vec<PathBuf>,
    pub scene: Option<Scene>,
    pub cam: Camera,
    pub butterfly: bool,
    sel: Selection,
    extra_parts: Vec<PartId>,
    history: Vec<HistoryItem>,
    hover_board: Option<Item>,
    hover_panel: Option<Item>,
    hover_panel_net: Option<NetId>,
    /// The search result under the pointer or the cursor, shown on the board.
    hover_search: Option<Hit>,
    loading: Option<(PathBuf, Receiver<LoadResult>)>,
    /// A board that failed to open, and why.
    error: Option<(PathBuf, String)>,
    key_prompt: Option<KeyPrompt>,
    search: SearchUi,
    multi: MultiUi,
    show_settings: bool,
    show_about: bool,
    updates: crate::update::UpdateUi,
    zoom_ring: Option<(Point, f64, f64)>,
    /// Board text sizes whose glyphs aren't rasterised yet, one done per
    /// frame after a board loads (see [`render::warm_text_step`]).
    text_warm: Vec<f32>,
    /// How long the board view took to build last frame (shapes only, not
    /// tessellation). For the timing tests.
    pub last_board_draw: std::time::Duration,
    context_target: Option<Item>,
    pending_fit: bool,
    /// Viewport and side of the main (or left) view, from the last frame.
    main_vp: (ScreenRect, Side),
    /// Viewport and side under the pointer, from the last frame.
    active_vp: Option<(ScreenRect, Side)>,
    pointer_board: Option<Point>,
    photos: [Option<egui::TextureHandle>; 2],
    pending_photos: [Option<ColorImage>; 2],
    screenshot: Option<Receiver<Arc<ColorImage>>>,
    toast: Option<hud::Toast>,
    /// Back and Forward.
    nav: nav::NavHistory,
    /// The board canvas last frame, where messages are shown.
    canvas_rect: Option<ScreenRect>,
    actions: Vec<Action>,
    hover_since: Option<(Item, f64)>,
    pub sch: SchematicPane,
    /// A schematic to open on the next frame (needs the egui context).
    pending_schematic: Option<PathBuf>,
    /// Where the docked schematic pane was last frame, so board keys skip
    /// it while the pointer is over it.
    sch_pane_rect: Option<ScreenRect>,
    /// Settings > Restore defaults asks before resetting.
    confirm_restore: bool,
    /// The settings window's open tab.
    settings_tab: settings_ui::SettingsTab,
    /// Set by tests and headless runs: never open native dialogs.
    pub headless: bool,
    show_shortcuts: bool,
    /// The settings window waits for a key for this command.
    key_capture: Option<Command>,
    /// What the last rebinding took away from other commands.
    key_note: Option<String>,
    /// A crash report from the last run, shown once at start.
    pub crash_report: Option<PathBuf>,
    /// FreeBV's widget style is installed on the first frame.
    themed: bool,
    /// The text size (egui zoom) last applied, see `apply_theme`.
    text_scale_applied: f32,
    /// Last window title sent, so it is only sent when it changes.
    title: String,
    /// Associated nets and links of the selected net, worked out once per
    /// selection instead of every frame.
    net_lists: Option<NetLists>,
    /// The selected net's Mycelium trace and constellation paths.
    trace: Option<TraceView>,
    /// Notes and saved per-board state.
    pub notes: Notes,
    meter: Meter,
    pub library: crate::library_ui::LibraryUi,
    pub servers: crate::servers_ui::ServersUi,
    /// Notes and readings sync with servers.
    pub notes_sync: crate::notes_sync::NotesSync,
    pub jobs: crate::jobs_ui::JobsUi,
    pub device: crate::device_ui::DeviceUi,
    pub guides: crate::guides_ui::GuidesUi,
    /// Text typed into the reading boxes, per quantity.
    pub readings_ui: crate::readings_ui::ReadingsUi,
    pub photo_cache: crate::notes_ui::PhotoCache,
    pub notes_list: crate::notes_ui::NotesList,
    /// Notes the board notes list counted last frame.
    notes_shown: usize,
    /// A PDF given together with a board that is still loading: it becomes
    /// that board's schematic once the board is in.
    pdf_for_board: Option<(PathBuf, PathBuf)>,
    /// The open PDF was opened on its own, not as a board's schematic, so
    /// opening a board doesn't close it.
    pdf_without_board: bool,
    /// Settings > Files: the file types to make FreeBV the default for.
    assoc: AssocUi,
    /// The Linux window system this run uses (Settings > Files).
    pub window_system: crate::winsys::WindowSystem,
}

/// Settings > Files state: what to register, and the last result.
#[derive(Default)]
struct AssocUi {
    sel: crate::assoc::Selection,
    /// (ok, message) from the last "Set as default" or "Remove".
    result: Option<(bool, String)>,
    /// The window system picked in Settings, saved for the next start.
    window_system: Option<crate::winsys::WindowSystem>,
    /// The "Default app" window (File > Default app for file types…).
    window: bool,
}

/// The info panel's lists for one selected net.
struct NetLists {
    net: NetId,
    associated: Vec<NetId>,
    links: Vec<(PartId, Option<NetId>)>,
}

impl Default for FreeBv {
    fn default() -> Self {
        FreeBv {
            perf_log: crate::perf::PerfLog::from_env(),
            commands: Default::default(),
            panels: Default::default(),
            overlays: Default::default(),
            events: Default::default(),
            plugins: Default::default(),
            plugin_acts: Vec::new(),
            settings: Settings::default(),
            recent: Vec::new(),
            scene: None,
            cam: Camera::default(),
            butterfly: false,
            sel: Selection::default(),
            extra_parts: Vec::new(),
            history: Vec::new(),
            hover_board: None,
            hover_panel: None,
            hover_panel_net: None,
            hover_search: None,
            loading: None,
            error: None,
            key_prompt: None,
            search: SearchUi::default(),
            multi: MultiUi::default(),
            show_settings: false,
            show_about: false,
            updates: Default::default(),
            zoom_ring: None,
            text_warm: Vec::new(),
            last_board_draw: std::time::Duration::ZERO,
            context_target: None,
            pending_fit: false,
            main_vp: (
                ScreenRect::from_min_size(Pos2::ZERO, Vec2::splat(800.0)),
                Side::Top,
            ),
            active_vp: None,
            pointer_board: None,
            photos: [None, None],
            pending_photos: [None, None],
            screenshot: None,
            toast: None,
            nav: Default::default(),
            canvas_rect: None,
            actions: Vec::new(),
            hover_since: None,
            sch: SchematicPane::default(),
            pending_schematic: None,
            sch_pane_rect: None,
            confirm_restore: false,
            settings_tab: Default::default(),
            headless: false,
            show_shortcuts: false,
            key_capture: None,
            key_note: None,
            crash_report: None,
            themed: false,
            text_scale_applied: 1.0,
            net_lists: None,
            trace: None,
            notes: Notes::default(),
            meter: Meter::default(),
            library: Default::default(),
            servers: Default::default(),
            notes_sync: Default::default(),
            jobs: Default::default(),
            device: Default::default(),
            guides: Default::default(),
            readings_ui: Default::default(),
            photo_cache: Default::default(),
            notes_list: Default::default(),
            notes_shown: 0,
            title: String::new(),
            pdf_for_board: None,
            pdf_without_board: false,
            assoc: AssocUi::default(),
            window_system: Default::default(),
        }
    }
}

/// Reads, parses and prepares a board. Runs on a worker thread.
pub fn load_scene(path: &Path, options: &freebv_formats::LoadOptions) -> LoadResult {
    use freebv_formats::Error;
    let ext = path.extension().and_then(|e| e.to_str());
    let registry = crate::plugins::formats::registry();
    let loaded = freebv_formats::read_board_file(path)
        .map_err(Error::from)
        .and_then(|bytes| freebv_formats::load_from(&registry, &bytes, ext, options))
        .map_err(|e| match e {
            Error::FzKeyRequired => LoadError::Key {
                kind: KeyKind::Fz,
                rejected: false,
            },
            Error::FzKeyRejected => LoadError::Key {
                kind: KeyKind::Fz,
                rejected: true,
            },
            Error::CaeKeyRequired => LoadError::Key {
                kind: KeyKind::Cae,
                rejected: false,
            },
            Error::CaeKeyRejected => LoadError::Key {
                kind: KeyKind::Cae,
                rejected: true,
            },
            Error::XzzKeyRequired => LoadError::Key {
                kind: KeyKind::Xzz,
                rejected: false,
            },
            Error::XzzKeyRejected => LoadError::Key {
                kind: KeyKind::Xzz,
                rejected: true,
            },
            e => LoadError::Message(e.to_string()),
        })?;
    let scene = Scene::new(loaded.board, path.to_path_buf(), loaded.format_name);
    Ok((scene, load_photos(path)))
}

/// Looks for `<name>-top.jpg` / `<name>-bottom.jpg` (or .png) next to the
/// board file.
fn load_photos(path: &Path) -> [Option<ColorImage>; 2] {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem()) else {
        return [None, None];
    };
    let stem = stem.to_string_lossy();
    let find = |suffix: &str| -> Option<ColorImage> {
        for ext in ["jpg", "jpeg", "png"] {
            let p = dir.join(format!("{stem}-{suffix}.{ext}"));
            if p.is_file() {
                // A file that does not decode does not hide the next one.
                let Ok(img) = image::open(&p) else { continue };
                let img = img.to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                return Some(ColorImage::from_rgba_unmultiplied(size, img.as_raw()));
            }
        }
        None
    };
    [find("top"), find("bottom")]
}

impl FreeBv {
    pub fn new(cc: &eframe::CreationContext<'_>) -> FreeBv {
        let mut app = FreeBv::default();
        if let Some(storage) = cc.storage {
            if let Some(s) = eframe::get_value(storage, KEY_SETTINGS) {
                app.settings = s;
            }
            if let Some(r) = eframe::get_value::<Vec<PathBuf>>(storage, KEY_RECENT) {
                app.recent = r;
            }
        }
        app.settings.migrate();
        app.prune_recent();
        app.notes.store = freebv_store::Store::open_default();
        app.library.index = app.notes.store.as_ref().map(|s| s.library_path());
        app.servers.path = app
            .notes
            .store
            .as_ref()
            .map(|s| s.dir().join("servers.json"));
        app.jobs.path = app.notes.store.as_ref().map(|s| s.jobs_path());
        app.panels
            .register(Box::new(crate::server_browser::Browser::new(
                app.notes
                    .store
                    .as_ref()
                    .map(|s| s.dir().join("server_lists.json")),
            )));
        app.panels
            .register(Box::new(crate::donors::DonorsPanel::new(
                app.notes.store.as_ref().map(|s| s.donors_path()),
            )));
        app.updates.startup(&cc.egui_ctx, &app.settings.updates);
        app.guides.dir = app.notes.store.as_ref().map(|s| s.guides_dir());
        app.guides.runs_path = app.notes.store.as_ref().map(|s| s.runs_path());
        let ai_config = (app.notes.store.as_ref()).map(|s| crate::ai::config_path(s.dir()));
        let ai = crate::ai::AiHelp::new(ai_config, Box::new(crate::ai::Keychain))
            .with_servers(app.servers.path.clone());
        crate::ai::install(&mut app.panels, &mut app.overlays, ai);
        app.plugins = crate::plugins::Plugins::new(app.notes.store.as_ref().map(|s| s.dir()));
        app.start_plugins(&cc.egui_ctx);
        app.plugins_startup_check(&cc.egui_ctx);
        crate::perf::mark("app state loaded");
        app
    }

    /// How the board is shown now, for the per-board state.
    fn view_state(&self) -> ViewState {
        ViewState {
            rotation: self.cam.rotation % 4,
            mirror: self.cam.mirror,
            bottom: self.cam.side == Side::Bottom,
            butterfly: self.butterfly,
        }
    }

    /// Saves the open board's view to its state file.
    /// A note still being written is saved with the board, so opening
    /// another board or quitting doesn't lose it.
    pub fn save_board_state(&mut self) {
        if let Some(scene) = &self.scene {
            self.notes.keep_draft(scene);
            self.device.save_edits(self.notes.store.as_ref());
            let v = self.view_state();
            self.notes.save_view(v);
        }
    }

    pub fn save_to(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, KEY_SETTINGS, &self.settings);
        eframe::set_value(storage, KEY_RECENT, &self.recent);
    }

    /// Drops missing files, and tidies paths saved by older versions
    /// (`a/../b`), merging any that turn out the same.
    fn prune_recent(&mut self) {
        let mut kept: Vec<PathBuf> = Vec::new();
        for p in std::mem::take(&mut self.recent) {
            let p = crate::paths::normalise(&p);
            if p.is_file() && !kept.contains(&p) {
                kept.push(p);
            }
        }
        self.recent = kept;
    }

    /// Puts `path` first in the recent files, normalised.
    pub(crate) fn add_recent(&mut self, path: &Path) {
        let p = crate::paths::normalise(path);
        self.recent.retain(|r| r != &p);
        self.recent.insert(0, p);
        self.recent.truncate(MAX_RECENT);
    }

    /// Forgets one recent file (the start page's Remove from Recents).
    pub(crate) fn remove_recent(&mut self, path: &Path) {
        let p = crate::paths::normalise(path);
        self.recent.retain(|r| r != path && *r != p);
    }

    /// Starts loading `path` in the background.
    pub fn open(&mut self, path: PathBuf) {
        let (tx, rx) = channel();
        let p = path.clone();
        let options = self.load_options();
        std::thread::spawn(move || {
            let _ = tx.send(load_scene(&p, &options));
        });
        self.loading = Some((path, rx));
    }

    /// Opens files given together (command line, drop, Finder): a board,
    /// a PDF, or a board with its schematic.
    pub fn open_request(&mut self, req: crate::assoc::OpenRequest) {
        if let Some(pack) = req.pack {
            self.actions.push(Action::ImportPack(pack));
        }
        match (req.board, req.pdf) {
            (Some(board), Some(pdf)) => {
                self.open(board.clone());
                self.pdf_for_board = Some((board, pdf));
            }
            (Some(board), None) => self.open(board),
            (None, Some(pdf)) => self.open_pdf(pdf),
            (None, None) => {}
        }
    }

    /// Opens a board, or a PDF in the PDF viewer.
    pub fn open_any(&mut self, path: PathBuf) {
        self.open_request(crate::assoc::OpenRequest::from_paths([path]));
    }

    /// Opens a PDF. With a board open (or loading) it becomes that board's
    /// schematic; without one it fills the window on its own.
    pub fn open_pdf(&mut self, path: PathBuf) {
        if let Some((board, _)) = &self.loading {
            self.pdf_for_board = Some((board.clone(), path));
            return;
        }
        match &self.scene {
            Some(scene) => {
                let key = scene.path.to_string_lossy().into_owned();
                self.settings.schematic.per_board.insert(key, path.clone());
                self.pdf_without_board = false;
            }
            None => {
                self.pdf_without_board = true;
                self.add_recent(&path);
            }
        }
        self.settings.schematic.show = true;
        self.error = None;
        self.pending_schematic = Some(path);
    }

    fn load_options(&self) -> freebv_formats::LoadOptions {
        freebv_formats::LoadOptions {
            fz_key: self
                .settings
                .fz_key
                .as_deref()
                .and_then(|t| freebv_formats::FzKey::parse(t).ok()),
            cae_key: self
                .settings
                .cae_key
                .as_deref()
                .and_then(|t| freebv_formats::FzKey::parse(t).ok()),
            xzz_key: self
                .settings
                .xzz_key
                .as_deref()
                .and_then(|t| freebv_formats::XzzKey::parse(t).ok()),
        }
    }

    /// Loads `path` on this thread. Used by tests.
    #[cfg(test)]
    pub fn open_now(&mut self, path: &Path) -> Result<(), String> {
        let r = load_scene(path, &self.load_options()).map_err(|e| match e {
            LoadError::Message(m) => format!("{}: {m}", path.display()),
            LoadError::Key { kind, rejected } => {
                self.key_prompt = Some(KeyPrompt::new(kind, path.to_path_buf(), rejected));
                "key needed".to_string()
            }
        })?;
        self.install(r.0, r.1);
        Ok(())
    }

    fn install(&mut self, scene: Scene, photos: [Option<ColorImage>; 2]) {
        // Remember how the previous board was left.
        self.save_board_state();
        self.notes.load(&scene);
        self.device
            .load_for(self.notes.store.as_ref(), &self.notes.state);
        crate::perf::mark("board shown");
        self.text_warm = crate::render::text_steps();
        self.text_warm.reverse();
        let path = scene.path.clone();
        let path_for_schematic = path.clone();
        self.add_recent(&path);
        let b = scene.bounds;
        self.cam = Camera {
            rotation: if self.settings.auto_rotate && b.height() > b.width() * 1.05 {
                1
            } else {
                0
            },
            side: if self.settings.auto_flip {
                scene.busier_side()
            } else {
                Side::Top
            },
            ..Camera::default()
        };
        // The way this board was last left wins over the load heuristics.
        if let Some(v) = self.notes.state.view {
            self.cam.rotation = v.rotation % 4;
            self.cam.mirror = v.mirror;
            self.cam.side = if v.bottom { Side::Bottom } else { Side::Top };
            self.butterfly = v.butterfly;
        }
        self.events.emit(crate::ext::AppEvent::BoardOpened {
            path: scene.path.clone(),
            format: scene.format.clone(),
        });
        self.scene = Some(scene);
        self.forget_board_items();
        self.photos = [None, None];
        self.pending_photos = photos;
        self.pending_fit = true;
        self.error = None;
        // A PDF opened together with another board, which then didn't load,
        // is not this board's schematic.
        let pdf = (self.pdf_for_board.take()).filter(|(b, _)| *b == path_for_schematic);
        if let Some((_, pdf)) = pdf {
            // Opened together with this board: it is the board's schematic.
            self.settings.schematic.per_board.insert(
                path_for_schematic.to_string_lossy().into_owned(),
                pdf.clone(),
            );
            self.settings.schematic.show = true;
            self.pdf_without_board = false;
            if self.sch.path.as_ref() != Some(&pdf) {
                self.pending_schematic = Some(pdf);
            }
        } else {
            self.auto_schematic(&path_for_schematic);
        }
    }

    /// Opens the schematic remembered for this board, or a PDF named like it.
    fn auto_schematic(&mut self, board: &Path) {
        let s = &self.settings.schematic;
        let remembered = s
            .per_board
            .get(&board.to_string_lossy().into_owned())
            .filter(|p| p.is_file())
            .cloned();
        // The device's first schematic (an imported pack has no PDF next
        // to the board).
        let from_device = || {
            let store = self.notes.store.as_ref()?;
            let d = self.device.device.as_ref()?;
            let f = d
                .pdfs()
                .find(|f| f.kind == freebv_store::FileKind::Schematic)
                .or_else(|| d.pdfs().next())?;
            store.locate(f)
        };
        let pick = remembered.or_else(from_device).or_else(|| {
            if s.auto_load {
                freebv_pdf::auto_schematic(board)
            } else {
                None
            }
        });
        match pick {
            Some(p) if self.sch.path.as_ref() != Some(&p) => {
                self.pdf_without_board = false;
                self.pending_schematic = Some(p);
            }
            Some(_) => self.pdf_without_board = false,
            // A PDF the user opened on its own stays open.
            None if self.pdf_without_board => {}
            None => {
                // A schematic for another board makes no sense here.
                if self.sch.is_open() {
                    self.sch.close();
                }
            }
        }
    }

    /// What the Top | Bottom | Both control shows now.
    pub fn side_view(&self) -> SideView {
        match (self.butterfly, self.cam.side) {
            (true, _) => SideView::Both,
            (false, Side::Bottom) => SideView::Bottom,
            (false, _) => SideView::Top,
        }
    }

    fn part_active(&self, scene: &Scene, id: PartId) -> bool {
        self.settings.hidden_mode == HiddenMode::ShownActive
            || scene.parts[id.index()]
                .hide_reason(&self.settings.hide_rules())
                .is_none()
    }

    fn push_history(&mut self, item: HistoryItem) {
        self.history.retain(|h| *h != item);
        self.history.insert(0, item);
        self.history.truncate(MAX_HISTORY);
    }

    // ---------------------------------------------------------------- actions
}

impl eframe::App for FreeBv {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let t = std::time::Instant::now();
        self.show(ui);
        if let Some(log) = &mut self.perf_log {
            log.frame(t.elapsed(), frame.info().cpu_usage);
            if std::env::var_os("FREEBV_PERF_CAUSES").is_some() {
                let mut c: Vec<String> = (ui.ctx().repaint_causes().iter())
                    .map(|c| format!("{c}").rsplit('/').next().unwrap_or("").to_string())
                    .collect();
                c.dedup();
                let scroll = ui.input(|i| i.time_since_last_scroll());
                eprintln!(
                    "causes t={:.3} since_scroll={scroll:.2}: {c:?}",
                    ui.input(|i| i.time)
                );
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save_to(storage);
        self.save_board_state();
    }
}

mod actions;
mod canvas;
#[cfg(test)]
mod diode_tests;
mod frame;
mod hud;
mod info_panel;
mod menus;
mod nav;
#[cfg(test)]
mod plugin_tests;
mod plugins_glue;
mod search_ui;
mod settings_ui;
#[cfg(test)]
mod switch_tests;
mod toolbar;
mod widgets;
mod windows;

use self::frame::builtin_action;
use self::search_ui::SEARCH_LIMIT;
use self::settings_ui::{files_settings, swatch};
use self::widgets::*;
pub(crate) use self::widgets::{open_in_file_manager, scroll_input};

#[cfg(test)]
mod shots;

#[cfg(test)]
mod tests;
