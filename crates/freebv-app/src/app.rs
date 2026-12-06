//! The viewer window: menus, toolbar, board canvas, info panel, search,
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
    BoardTheme, Dock, FlipAnchor, HiddenMode, MinimapPlace, NetLines, Settings, ThemeChoice,
    TraceSettings,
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
    OpenDialog,
    Open(PathBuf),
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
    FlipVertical,
    Mirror,
    ToggleButterfly,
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
    toast: Option<(String, f64)>,
    actions: Vec<Action>,
    hover_since: Option<(Item, f64)>,
    pub sch: SchematicPane,
    /// A schematic to open on the next frame (needs the egui context).
    pending_schematic: Option<PathBuf>,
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
    pdf_for_board: Option<PathBuf>,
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
            actions: Vec::new(),
            hover_since: None,
            sch: SchematicPane::default(),
            pending_schematic: None,
            headless: false,
            show_shortcuts: false,
            key_capture: None,
            key_note: None,
            crash_report: None,
            themed: false,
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
    let loaded = freebv_formats::load_path_with(path, options).map_err(|e| match e {
        Error::FzKeyRequired => LoadError::Key {
            kind: KeyKind::Fz,
            rejected: false,
        },
        Error::FzKeyRejected => LoadError::Key {
            kind: KeyKind::Fz,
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
    let scene = Scene::new(loaded.board, path.to_path_buf(), loaded.format);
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
                let img = image::open(&p).ok()?.to_rgba8();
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
        app.prune_recent();
        app.notes.store = freebv_store::Store::open_default();
        app.library.index = app.notes.store.as_ref().map(|s| s.library_path());
        app.servers.path = app
            .notes
            .store
            .as_ref()
            .map(|s| s.dir().join("servers.json"));
        app.jobs.path = app.notes.store.as_ref().map(|s| s.jobs_path());
        app.updates.startup(&cc.egui_ctx, &app.settings.updates);
        app.guides.dir = app.notes.store.as_ref().map(|s| s.guides_dir());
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
    pub fn save_board_state(&mut self) {
        if self.scene.is_some() {
            let v = self.view_state();
            self.notes.save_view(v);
        }
    }

    pub fn save_to(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, KEY_SETTINGS, &self.settings);
        eframe::set_value(storage, KEY_RECENT, &self.recent);
    }

    fn prune_recent(&mut self) {
        self.recent.retain(|p| p.is_file());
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
                self.open(board);
                self.pdf_for_board = Some(pdf);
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
        if self.loading.is_some() {
            self.pdf_for_board = Some(path);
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
                self.recent.retain(|p| p != &path);
                self.recent.insert(0, path.clone());
                self.recent.truncate(MAX_RECENT);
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
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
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
        self.scene = Some(scene);
        self.search.cache = Default::default();
        self.net_lists = None;
        self.trace = None;
        self.sel = Selection::default();
        self.extra_parts.clear();
        self.history.clear();
        self.zoom_ring = None;
        self.photos = [None, None];
        self.pending_photos = photos;
        self.pending_fit = true;
        self.error = None;
        if let Some(pdf) = self.pdf_for_board.take() {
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

    fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time)));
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

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        let (vp, vside) = self.active_vp.unwrap_or(self.main_vp);
        let centre = vp.center();
        match action {
            Action::OpenDialog => {
                if self.headless {
                    return;
                }
                let mut dlg = rfd::FileDialog::new().set_title("Open board or PDF");
                let mut exts: Vec<&str> = freebv_formats::Format::ALL
                    .iter()
                    .flat_map(|f| f.extensions().iter().copied())
                    .collect();
                exts.sort_unstable();
                exts.dedup();
                let mut all = exts.clone();
                all.push("pdf");
                all.push("fbvpack");
                dlg = dlg
                    .add_filter("Boards, PDFs and packs", &all)
                    .add_filter("Boardview files", &exts)
                    .add_filter("PDF documents", &["pdf"])
                    .add_filter("FreeBV packs", &["fbvpack"])
                    .add_filter("All files", &["*"]);
                if let Some(dir) = self.recent.first().and_then(|p| p.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                // Several files at once: a board and its schematic.
                if let Some(files) = dlg.pick_files() {
                    self.open_request(crate::assoc::OpenRequest::from_paths(files));
                }
            }
            Action::Open(p) => self.open_any(p),
            Action::SelectPin(pin) => {
                let Some(scene) = &self.scene else { return };
                let p = scene.board.pin(pin);
                let (net, part) = (p.net, p.part);
                self.sel.pin = Some(pin);
                self.sel.net = net;
                self.sel.parts = vec![part];
                if let Some(n) = net {
                    self.push_history(HistoryItem::Net(n));
                }
            }
            Action::SelectNet(net) => {
                self.sel.net = Some(net);
                self.sel.pin = None;
                self.push_history(HistoryItem::Net(net));
            }
            Action::SelectPart { part, add } => {
                if add {
                    if let Some(i) = self.sel.parts.iter().position(|p| *p == part) {
                        self.sel.parts.remove(i);
                    } else {
                        self.sel.parts.push(part);
                    }
                } else {
                    self.sel.parts = vec![part];
                    self.sel.pin = None;
                    self.sel.net = None;
                }
                self.push_history(HistoryItem::Part(part));
            }
            Action::ClearSelection => {
                self.sel = Selection::default();
                self.extra_parts.clear();
            }
            Action::ViewPart(part) => {
                let Some(scene) = &self.scene else { return };
                let r = scene.parts[part.index()].bounds;
                let side = scene.board.part(part).side;
                let _ = scene;
                self.show_side(side);
                self.cam.center = r.center();
            }
            Action::ZoomPart(part) => {
                let Some(scene) = &self.scene else { return };
                let r = scene.parts[part.index()].bounds;
                let side = scene.board.part(part).side;
                let _ = scene;
                self.show_side(side);
                self.zoom_to(ctx, r, 6.0);
            }
            Action::ZoomNet(net) => {
                let Some(scene) = &self.scene else { return };
                let board = &scene.board;
                let pins = &board.net(net).pins;
                let Some(r) = Rect::from_points(pins.iter().map(|&p| board.pin(p).position)) else {
                    return;
                };
                let top = pins
                    .iter()
                    .filter(|&&p| board.pin(p).side != Side::Bottom)
                    .count();
                let side = if top * 2 >= pins.len() {
                    Side::Top
                } else {
                    Side::Bottom
                };
                if !self.butterfly {
                    self.show_side(side);
                }
                self.zoom_to(ctx, r, 2.0);
            }
            Action::CentrePin(pin) => {
                let Some(scene) = &self.scene else { return };
                let p = scene.board.pin(pin);
                let (pos, side) = (p.position, p.side);
                let r = scene.pin_radius[pin.index()];
                self.show_side(side);
                self.cam.center = pos;
                self.zoom_ring = Some((pos, r, ctx.input(|i| i.time)));
            }
            Action::ZoomPin(pin) => {
                let Some(scene) = &self.scene else { return };
                let p = scene.board.pin(pin);
                let (pos, side, part) = (p.position, p.side, p.part);
                let r = scene.parts[part.index()].bounds;
                let pr = scene.pin_radius[pin.index()];
                self.show_side(side);
                self.zoom_to(ctx, r, 3.0);
                self.cam.center = pos;
                self.zoom_ring = Some((pos, pr * 2.0, ctx.input(|i| i.time)));
            }
            Action::PrefixGroup(part) => {
                let Some(scene) = &self.scene else { return };
                let prefix = scene.parts[part.index()].prefix.clone();
                self.extra_parts = (0..scene.board.parts.len())
                    .filter(|&i| scene.parts[i].prefix == prefix)
                    .map(|i| PartId(i as u32))
                    .collect();
                let n = self.extra_parts.len();
                self.toast(ctx, format!("{n} parts with prefix {prefix}"));
            }
            Action::Copy(text) => {
                ctx.copy_text(text.clone());
                self.toast(ctx, format!("Copied {text}"));
            }
            Action::Fit => self.fit(),
            Action::Rotate(q) => {
                let anchor = if self.butterfly { vp.center() } else { centre };
                self.cam.rotate(q, vside, vp, anchor);
            }
            Action::FlipSide(at) => {
                let anchor = match (self.settings.flip_anchor, at) {
                    (FlipAnchor::Pointer, Some(p)) => p,
                    _ => self.main_vp.0.center(),
                };
                self.cam.flip_side(self.main_vp.0, anchor);
            }
            Action::FlipVertical => self
                .cam
                .flip_vertical(self.main_vp.0, self.main_vp.0.center()),
            Action::Mirror => self
                .cam
                .toggle_mirror(self.main_vp.0, self.main_vp.0.center()),
            Action::ToggleButterfly => {
                self.butterfly = !self.butterfly;
                self.pending_fit = true;
            }
            Action::Zoom(f) => self.cam.zoom_at(f, vside, vp, centre),
            Action::Pan(d) => self.cam.pan_pixels(vside, vp, d),
            Action::JumpTo(p) => self.cam.center = p,
            Action::Screenshot => {
                let (tx, rx) = channel();
                let c = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let _ = tx.send(img);
                    c.request_repaint();
                });
                self.screenshot = Some(rx);
            }
            Action::ExportSvg => {
                let Some(scene) = &self.scene else { return };
                if self.headless {
                    return;
                }
                let side = self.cam.side;
                let name = format!(
                    "{}-{}.svg",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy(),
                    if side == Side::Bottom {
                        "bottom"
                    } else {
                        "top"
                    }
                );
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("SVG", &["svg"])
                    .save_file()
                {
                    let msg = match std::fs::write(&p, crate::export::svg(scene, side)) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save {}: {e}", p.display()),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::ExportBvr => {
                let Some(scene) = &self.scene else { return };
                if self.headless {
                    return;
                }
                let name = format!(
                    "{}.bvr",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy()
                );
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("BVR3", &["bvr"])
                    .save_file()
                {
                    let text = freebv_formats::export::bvr3::write(&scene.board);
                    let msg = match std::fs::write(&p, text) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save {}: {e}", p.display()),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::OpenFolder => {
                let Some(dir) = self
                    .scene
                    .as_ref()
                    .and_then(|s| s.path.parent().map(Path::to_path_buf))
                else {
                    return;
                };
                if let Err(e) = open_in_file_manager(&dir) {
                    self.toast(ctx, format!("Could not open folder: {e}"));
                }
            }
            Action::SetTraceDepth(d) => {
                self.settings.trace.depth = d.min(TraceSettings::MAX_DEPTH);
            }
            Action::CycleTraceDepth => {
                let t = &mut self.settings.trace;
                t.depth = (t.depth + 1) % (TraceSettings::MAX_DEPTH + 1);
                let msg = match t.depth {
                    0 => "Net tracing off".to_string(),
                    d => format!(
                        "Net tracing: {d} link{} deep",
                        if d == 1 { "" } else { "s" }
                    ),
                };
                self.toast(ctx, msg);
            }
            Action::ToggleConstellation => {
                let t = &mut self.settings.trace;
                t.lines = match t.lines {
                    NetLines::Web => NetLines::Constellation,
                    NetLines::Constellation => NetLines::Web,
                };
                let label = t.lines.label();
                self.toast(ctx, format!("Net lines: {label}"));
            }
            Action::AddNote(target) => self.notes.start_new(target),
            Action::EditNote(i) => self.notes.start_edit(i),
            Action::RecordMeter => {
                let now = ctx.input(|i| i.time);
                let live = self.meter.live(now, self.settings.meter.window);
                let (Some(scene), Some(net)) = (&self.scene, self.sel.net) else {
                    self.toast(ctx, "Select a net first, then record the reading");
                    return;
                };
                match live {
                    Some(l) if l.stable && !l.stale => {
                        // The meter's unit wins when it cannot be the chosen
                        // quantity (Ω while set to diode).
                        let chosen = self.settings.meter.quantity;
                        let q = match l.unit {
                            Some(h) if !chosen.accepts(Some(h)) => h,
                            _ => chosen,
                        };
                        self.notes.record(scene, net, q, l.value, Source::Meter);
                        self.meter.flash_at = Some(now);
                        let msg = format!(
                            "{} {} recorded on {}",
                            q.label(),
                            q.format(l.value),
                            scene.board.net(net).name
                        );
                        self.toast(ctx, msg);
                        self.walk_recorded(ctx, net);
                    }
                    Some(_) => self.toast(ctx, "The meter reading is not stable yet"),
                    None => self.toast(ctx, "No meter reading (Settings > Multimeter)"),
                }
            }
            Action::RecordReading {
                net,
                quantity,
                value,
            } => {
                if let Some(scene) = &self.scene {
                    self.notes
                        .record(scene, net, quantity, value, Source::Manual);
                    self.walk_recorded(ctx, net);
                }
            }
            Action::ClearReading { net, quantity } => {
                if let Some(scene) = &self.scene {
                    self.notes.clear_reading(scene, net, quantity);
                }
            }
            Action::GoToTarget(target) => {
                let found = self
                    .scene
                    .as_ref()
                    .and_then(|sc| crate::notes::resolve(sc, &target));
                match found {
                    Some(Resolved::Item(Item::Part(p))) => {
                        self.apply(
                            ctx,
                            Action::SelectPart {
                                part: p,
                                add: false,
                            },
                        );
                        self.apply(ctx, Action::ViewPart(p));
                    }
                    Some(Resolved::Item(Item::Pin(p))) => {
                        self.apply(ctx, Action::SelectPin(p));
                        self.apply(ctx, Action::CentrePin(p));
                    }
                    Some(Resolved::Net(n)) => self.apply(ctx, Action::SelectNet(n)),
                    Some(Resolved::Board) => {}
                    None if matches!(target, Target::Pdf { .. }) => {
                        self.goto_pdf_note(ctx, &target)
                    }
                    _ => self.toast(ctx, format!("{} is not on this board", target.label())),
                }
            }
            Action::CycleHidden => {
                self.settings.hidden_mode = self.settings.hidden_mode.next();
                let label = self.settings.hidden_mode.label();
                self.toast(ctx, label);
            }
            Action::ShowSearch => {
                self.search.open = true;
                self.search.focus = true;
            }
            Action::ShowMultisearch => {
                self.multi.open = true;
                self.multi.focus = true;
            }
            Action::ShowSettings => self.show_settings = true,
            Action::ShowFileTypes => self.assoc.window = true,
            Action::FindInSchematic { text, source } => {
                if !self.sch.is_open() {
                    self.toast(ctx, "No schematic open: use Schematic > Open PDF");
                    return;
                }
                self.settings.schematic.show = true;
                self.sch.search(&text, &source, &self.settings.schematic);
                if self.sch.text().is_some() {
                    let msg = match (self.sch.hits.len(), &self.sch.variant) {
                        (0, _) => format!("{source} not found in the schematic"),
                        (n, Some(v)) => format!("{source}: {n} hits as {v}"),
                        (n, None) => format!("{source}: {n} hits in the schematic"),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::PickFromSchematic(name) => self.pick_from_schematic(ctx, &name),
            Action::OpenSchematicDialog => {
                if self.headless {
                    return;
                }
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Open schematic")
                    .add_filter("PDF", &["pdf", "PDF"]);
                if let Some(dir) = self.scene.as_ref().and_then(|s| s.path.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(p) = dlg.pick_file() {
                    self.apply(ctx, Action::OpenSchematic(p));
                }
            }
            Action::OpenSchematic(p) => {
                if let Some(scene) = &self.scene {
                    let key = scene.path.to_string_lossy().into_owned();
                    self.settings.schematic.per_board.insert(key, p.clone());
                    self.pdf_without_board = false;
                } else {
                    self.pdf_without_board = true;
                }
                self.settings.schematic.show = true;
                self.sch.open(ctx, p);
            }
            Action::CloseSchematic => {
                if let Some(scene) = &self.scene {
                    let key = scene.path.to_string_lossy().into_owned();
                    self.settings.schematic.per_board.remove(&key);
                }
                self.pdf_without_board = false;
                self.sch.close();
            }
            Action::ToggleSchematic => {
                self.settings.schematic.show = !self.settings.schematic.show;
            }
            Action::ShowShortcuts => self.show_shortcuts = !self.show_shortcuts,
            Action::ShowLibrary => self.library.show(),
            Action::ShowServers => self.servers.show(),
            Action::ShowJobs => self.jobs.show(),
            Action::ShowDevice => self.device.open = !self.device.open,
            Action::CreateDevice => {
                let Some(scene) = &self.scene else { return };
                let sch = self.sch.path.clone();
                self.device.create(
                    self.notes.store.as_ref(),
                    &scene.path,
                    &mut self.notes.state,
                    sch.as_deref(),
                );
                self.notes.save();
            }
            Action::AddDeviceFiles(kind) => {
                if self.headless {
                    return;
                }
                let mut dlg = rfd::FileDialog::new().set_title("Add to the device");
                dlg = if kind.is_pdf() {
                    dlg.add_filter("PDF documents", &["pdf"])
                } else {
                    let exts: Vec<&str> = freebv_formats::Format::ALL
                        .iter()
                        .flat_map(|f| f.extensions().iter().copied())
                        .collect();
                    dlg.add_filter("Boardview files", &exts)
                };
                if let Some(dir) = self.scene.as_ref().and_then(|s| s.path.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(files) = dlg.pick_files() {
                    self.device
                        .add_files(self.notes.store.as_ref(), &files, kind);
                }
            }
            Action::AddDeviceFile(p, kind) => {
                self.device.add_files(self.notes.store.as_ref(), &[p], kind);
            }
            Action::OpenDeviceFile(f) => {
                let Some(p) = self.notes.store.as_ref().and_then(|s| s.locate(&f)) else {
                    self.toast(ctx, format!("{} is not on this computer", f.name));
                    return;
                };
                if f.kind.is_pdf() || crate::assoc::is_pdf(&p) {
                    self.apply(ctx, Action::OpenSchematic(p));
                } else if f.kind == freebv_store::FileKind::Boardview {
                    self.open(p);
                } else if let Some(dir) = p.parent() {
                    if let Err(e) = open_in_file_manager(dir) {
                        self.toast(ctx, format!("Could not open folder: {e}"));
                    }
                }
            }
            Action::UploadDevice { server, public } => {
                let (Some(store), Some(d), Some(srv)) = (
                    self.notes.store.as_ref(),
                    self.device.device.clone(),
                    self.servers.list.servers.get(server).cloned(),
                ) else {
                    return;
                };
                if self.device.busy().is_some() {
                    return;
                }
                let vis = if public {
                    freebv_client::api::device::Visibility::Public
                } else {
                    freebv_client::api::device::Visibility::Private
                };
                let job = crate::server_devices::upload_job(store.clone(), d.clone(), srv, vis);
                self.device.spawn(&format!("Uploading {}…", d.name), job);
            }
            Action::DeleteDevice => {
                if let (Some(store), Some(mut d)) =
                    (self.notes.store.as_ref(), self.device.device.take())
                {
                    d.meta.delete();
                    if let Err(e) = store.save_device(&d) {
                        self.toast(ctx, format!("Could not delete the device: {e}"));
                    }
                }
                self.notes.state.device = None;
                self.notes.save();
            }
            Action::ExportPack => {
                let (Some(scene), Some(store)) = (&self.scene, &self.notes.store) else {
                    return;
                };
                if self.headless || self.device.busy().is_some() {
                    return;
                }
                let (spec, missing) = crate::device_ui::export_spec(
                    store,
                    self.device.device.as_ref(),
                    &scene.path,
                    &self.notes.state,
                    self.sch.path.as_deref(),
                );
                let stem = match &self.device.device {
                    Some(d) => freebv_store::proto::safe_file_name(&d.name),
                    None => scene
                        .path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                };
                let Some(dest) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.fbvpack"))
                    .add_filter("FreeBV pack", &["fbvpack"])
                    .save_file()
                else {
                    return;
                };
                if !missing.is_empty() {
                    self.toast(
                        ctx,
                        format!("Not on this computer, left out: {}", missing.join(", ")),
                    );
                }
                self.device
                    .spawn("Exporting pack…", crate::device_ui::export_job(spec, dest));
            }
            Action::ImportPackDialog => {
                if self.headless {
                    return;
                }
                if let Some(p) = rfd::FileDialog::new()
                    .set_title("Import a FreeBV pack")
                    .add_filter("FreeBV pack", &["fbvpack"])
                    .pick_file()
                {
                    self.apply(ctx, Action::ImportPack(p));
                }
            }
            Action::ImportPack(p) => {
                let Some(store) = self.notes.store.clone() else {
                    self.toast(ctx, "FreeBV has no data folder to import into");
                    return;
                };
                if self.device.busy().is_some() {
                    self.toast(ctx, "Wait for the current import or export to finish");
                    return;
                }
                // Save first so the import merges with the latest state.
                self.notes.save();
                self.device
                    .spawn("Importing pack…", crate::device_ui::import_job(store, p));
            }
            Action::EditReadings(edit) => {
                self.notes.edit_readings(self.scene.as_ref(), edit);
            }
            Action::ShowReadingSets => self.readings_ui.sets_open = !self.readings_ui.sets_open,
            Action::ExportSet(id) => {
                let (Some(scene), Some(board)) = (&self.scene, self.notes.state.records.board)
                else {
                    return;
                };
                if self.headless || self.device.busy().is_some() {
                    return;
                }
                let set_name = self
                    .notes
                    .state
                    .records
                    .set(id)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                let name = format!(
                    "{} - {}.fbvpack",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy(),
                    freebv_store::proto::safe_file_name(&set_name)
                );
                let Some(dest) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("FreeBV pack", &["fbvpack"])
                    .save_file()
                else {
                    return;
                };
                let spec = freebv_store::packs::Export {
                    boards: vec![(board, self.notes.state.records.only_sets(&[id]))],
                    ..Default::default()
                };
                self.device.spawn(
                    "Exporting reading set…",
                    crate::device_ui::export_job(spec, dest),
                );
            }
            Action::WalkStart(kind) => {
                let Some(scene) = &self.scene else { return };
                let nets = crate::readings_ui::walk_nets(kind, scene, &self.notes);
                if nets.is_empty() {
                    let msg = match kind {
                        crate::readings_ui::WalkKind::Unmeasured => {
                            "Nothing to walk: pick a reference set with readings this set lacks"
                        }
                        _ => "No nets to walk",
                    };
                    self.toast(ctx, msg);
                    return;
                }
                self.readings_ui.walk = Some(crate::readings_ui::Walk { kind, nets, pos: 0 });
                self.walk_show(ctx);
            }
            Action::WalkStep(d) => {
                if let Some(w) = self.readings_ui.walk.as_mut() {
                    let n = w.nets.len() as i64;
                    w.pos = (w.pos as i64 + d as i64).clamp(0, n - 1) as usize;
                    self.walk_show(ctx);
                }
            }
            Action::WalkStop => self.readings_ui.walk = None,
            Action::AttachPhoto => {
                if self.headless || self.notes.editor.is_none() {
                    return;
                }
                let Some(files) = rfd::FileDialog::new()
                    .set_title("Attach photos")
                    .add_filter("Photos", &["jpg", "jpeg", "png"])
                    .pick_files()
                else {
                    return;
                };
                self.attach_photos(ctx, &files);
            }
            Action::ExportCsv => {
                let Some(scene) = &self.scene else { return };
                if self.headless {
                    return;
                }
                let name = format!(
                    "{}-readings.csv",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy()
                );
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("CSV", &["csv"])
                    .save_file()
                {
                    let csv = self.notes.state.records.readings_csv(None);
                    let msg = match std::fs::write(&p, csv) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save {}: {e}", p.display()),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::ShowGuides => self.guides.show(),
            Action::GuideStep(d) => {
                let mut acts = Vec::new();
                self.guides.step(d, &mut acts);
                for a in acts {
                    self.apply(ctx, a);
                }
            }
            Action::ShowPartFind => {
                self.sch.part_find.open = true;
                if self.sch.part_find.folder.is_empty() {
                    if let Some(dir) = self
                        .sch
                        .path
                        .as_ref()
                        .or(self.scene.as_ref().map(|s| &s.path))
                        .and_then(|p| p.parent())
                    {
                        self.sch.part_find.folder = dir.display().to_string();
                    }
                }
            }
        }
    }

    /// Selects a name picked in the schematic on the board: a part with that
    /// name, else a net, else a net matching one of the name's variants.
    fn pick_from_schematic(&mut self, ctx: &egui::Context, name: &str) {
        let Some(scene) = &self.scene else {
            self.toast(ctx, format!("{name}: no board open"));
            return;
        };
        match find_on_board(&scene.board, name) {
            Some(BoardMatch::Part(part)) => {
                self.apply(ctx, Action::SelectPart { part, add: false });
                self.apply(ctx, Action::ZoomPart(part));
                self.toast(ctx, format!("Part {name}"));
            }
            Some(BoardMatch::Net(net, how)) => {
                self.apply(ctx, Action::SelectNet(net));
                self.apply(ctx, Action::ZoomNet(net));
                let shown = self.scene.as_ref().map(|s| s.board.net(net).name.clone());
                let msg = match (how, shown) {
                    (true, Some(n)) => format!("Net {n} (closest to {name})"),
                    (_, Some(n)) => format!("Net {n}"),
                    _ => String::new(),
                };
                self.toast(ctx, msg);
            }
            None => self.toast(ctx, format!("{name} is not on this board")),
        }
    }

    /// Makes sure `side` is the one shown (single view only).
    fn show_side(&mut self, side: Side) {
        if !self.butterfly && side != Side::Both && side != self.cam.side {
            let c = self.cam.center;
            self.cam.side = side;
            self.cam.center = c;
        }
    }

    fn zoom_to(&mut self, ctx: &egui::Context, r: Rect, margin_factor: f64) {
        let size = r.width().max(r.height()).max(60.0);
        let rr = Rect {
            min: Point::new(
                r.center().x - size * margin_factor / 2.0,
                r.center().y - size * margin_factor / 2.0,
            ),
            max: Point::new(
                r.center().x + size * margin_factor / 2.0,
                r.center().y + size * margin_factor / 2.0,
            ),
        };
        let vp = self.main_vp.0;
        if self.settings.search_zoom {
            self.cam.fit(rr, vp);
        } else {
            self.cam.center = r.center();
        }
        self.zoom_ring = Some((r.center(), size / 2.0, ctx.input(|i| i.time)));
    }

    fn fit(&mut self) {
        if let Some(scene) = &self.scene {
            self.cam.fit(scene.bounds, self.main_vp.0);
        }
    }

    // ------------------------------------------------------------------- frame

    /// Runs one frame of the whole UI.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.themed {
            crate::theme::install(&ctx);
            self.themed = true;
        }
        self.poll_background(&ctx);
        self.apply_theme(&ctx);
        self.handle_input(&ctx);

        if let Some(p) = self.pending_schematic.take() {
            self.sch.open(&ctx, p);
        }
        self.update_title(&ctx);
        self.sch.poll(&ctx, &self.settings.schematic);
        self.updates.poll(&mut self.settings.updates);
        self.sch.handle_keys(&ctx, &self.settings.schematic);

        self.refresh_trace();
        self.poll_meter(&ctx);
        self.menu_bar(ui);
        self.status_bar(ui);
        if self.settings.show_info_panel && self.scene.is_some() {
            egui::Panel::right("info")
                .resizable(true)
                .default_size(300.0)
                .min_size(220.0)
                .show(ui, |ui| self.info_panel(ui));
        } else {
            self.hover_panel = None;
            self.hover_panel_net = None;
        }
        if self.pdf_alone() {
            self.pdf_view(ui);
        } else {
            self.schematic_pane(ui);
            egui::CentralPanel::no_frame().show(ui, |ui| self.canvas(ui));
        }

        let mut sch_acts = Vec::new();
        self.sch.part_find_window(&ctx, &mut sch_acts);
        self.sch_actions(&ctx, sch_acts);
        self.search_window(&ctx);
        self.multisearch_window(&ctx);
        self.settings_window(&ctx);
        self.file_types_window(&ctx);
        self.about_window(&ctx);
        self.updates.show(&ctx, &mut self.settings.updates);
        self.shortcuts_window(&ctx);
        self.note_window(&ctx);
        let mut lib_acts = Vec::new();
        let board_path = self.scene.as_ref().map(|s| s.path.clone());
        self.library
            .window(&ctx, self.headless, board_path.as_deref(), &mut lib_acts);
        self.actions.extend(lib_acts);
        self.servers.window(&ctx);
        for s in std::mem::take(&mut self.servers.sync_now) {
            self.notes_sync.request(&s);
        }
        if !self.headless || cfg!(test) {
            self.notes_sync.tick(
                &ctx,
                &self.servers.list.servers,
                &mut self.notes,
                self.scene.as_ref(),
            );
        }
        self.servers.sync_status.clone_from(&self.notes_sync.status);
        if let Some((srv, id, name)) = self.servers.browse.take_open() {
            match (&self.notes.store, self.device.busy()) {
                (None, _) => self.toast(&ctx, "FreeBV has no data folder to keep downloads in"),
                (Some(_), Some(b)) => self.toast(&ctx, format!("Wait for: {b}")),
                (Some(store), None) => {
                    let job = crate::server_devices::download_job(store.clone(), srv, id);
                    self.device.spawn(&format!("Downloading {name}…"), job);
                }
            }
        }
        let mut job_acts = Vec::new();
        self.jobs.window(
            &ctx,
            board_path.as_deref(),
            &self.settings.technician,
            &self.settings.technician_email,
            &mut job_acts,
        );
        self.actions.extend(job_acts);
        let mut dev_acts = Vec::new();
        let sch_path = self.sch.path.clone();
        let signed_in: Vec<(usize, String)> = self
            .servers
            .list
            .servers
            .iter()
            .enumerate()
            .filter(|(_, s)| s.token.is_some())
            .map(|(i, s)| {
                let name = if s.name.is_empty() {
                    &s.address
                } else {
                    &s.name
                };
                (i, name.clone())
            })
            .collect();
        self.device.window(
            &ctx,
            self.notes.store.as_ref(),
            board_path.as_deref(),
            sch_path.as_deref(),
            &signed_in,
            &mut dev_acts,
        );
        self.actions.extend(dev_acts);
        self.device_task(&ctx);
        self.photo_cache.poll(&ctx);
        self.sch.regions = match self.sch.doc_blob {
            Some(doc) => crate::notes_ui::pdf_regions(self.notes.state.live_notes(), &doc),
            None => Vec::new(),
        };
        self.photo_cache.viewer(&ctx);
        let mut r_acts = Vec::new();
        let jobs = std::mem::take(&mut self.jobs.jobs);
        self.readings_ui
            .sets_window(&ctx, &self.notes, &jobs, &mut r_acts);
        self.jobs.jobs = jobs;
        if let Some(scene) = &self.scene {
            self.readings_ui
                .walk_bar(&ctx, scene, &self.notes, &mut r_acts);
            self.readings_ui
                .quick_window(&ctx, scene, self.settings.meter.quantity, &mut r_acts);
        }
        self.actions.extend(r_acts);
        let mut guide_acts = Vec::new();
        let board_name = self.scene.as_ref().map(|s| s.file_name());
        self.guides
            .window(&ctx, self.headless, board_name.as_deref(), &mut guide_acts);
        self.actions.extend(guide_acts);
        self.error_window(&ctx);
        self.crash_window(&ctx);
        self.key_window(&ctx);

        let actions = std::mem::take(&mut self.actions);
        for a in actions {
            self.apply(&ctx, a);
        }
        if let Some(scene) = &self.scene {
            if let Some(step) = self.text_warm.pop() {
                crate::render::warm_text_step(&ctx, &scene.label_chars, step);
                ctx.request_repaint();
            }
        }
        if self.zoom_ring.is_some() || self.loading.is_some() {
            animate(&ctx, self.settings.max_fps);
        }
        self.drop_hint(&ctx);
    }

    /// A PDF is open and no board: the PDF gets the whole window.
    fn pdf_alone(&self) -> bool {
        self.scene.is_none() && self.loading.is_none() && self.sch.path.is_some()
    }

    /// The PDF viewer on its own, without a board.
    fn pdf_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut acts = Vec::new();
        self.sch.standalone = true;
        let sch = &mut self.sch;
        let settings = &mut self.settings.schematic;
        egui::CentralPanel::default_margins().show(ui, |ui| {
            acts = sch.ui(ui, settings, false);
        });
        self.sch_actions(&ctx, acts);
    }

    /// While files are dragged over the window: say what dropping does.
    fn drop_hint(&self, ctx: &egui::Context) {
        let hovered = ctx.input(|i| i.raw.hovered_files.clone());
        if hovered.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = hovered.iter().filter_map(|h| h.path.clone()).collect();
        let pdfs = paths.iter().filter(|p| crate::assoc::is_pdf(p)).count();
        let boards = paths.len() - pdfs;
        let text = match (boards > 0, pdfs > 0) {
            (true, true) => "Drop to open the board with this PDF as its schematic",
            (false, true) if self.scene.is_some() => {
                "Drop to open this PDF as the board's schematic"
            }
            (false, true) => "Drop to open this PDF",
            _ => "Drop to open",
        };
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop-hint"),
        ));
        // A dark veil in either theme, so the dark theme's accent reads.
        let theme = crate::theme::Theme::DARK;
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(140));
        let frame = rect.shrink(16.0);
        painter.rect_stroke(
            frame,
            12.0,
            egui::Stroke::new(3.0, theme.accent),
            egui::StrokeKind::Inside,
        );
        let galley = painter.layout_no_wrap(
            text.to_string(),
            egui::FontId::proportional(22.0),
            Color32::WHITE,
        );
        let card =
            ScreenRect::from_center_size(rect.center(), galley.size() + Vec2::new(48.0, 32.0));
        painter.rect_filled(card, 10.0, Color32::from_gray(24));
        painter.rect_stroke(
            card,
            10.0,
            egui::Stroke::new(1.5, theme.accent),
            egui::StrokeKind::Inside,
        );
        painter.galley(card.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }

    fn poll_meter(&mut self, ctx: &egui::Context) {
        let m = &self.settings.meter;
        let Some(file) = m.file.as_ref().filter(|_| m.enabled) else {
            return;
        };
        let now = ctx.input(|i| i.time);
        self.meter.poll(file, now, m.window);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }

    /// Rebuilds the selected net's trace when the selection or the
    /// tracing settings changed.
    fn refresh_trace(&mut self) {
        let (Some(scene), Some(net)) = (&self.scene, self.sel.net) else {
            self.trace = None;
            return;
        };
        let key = (net, self.settings.trace, self.settings.dark);
        if self.trace.as_ref().map(|t| &t.key) != Some(&key) {
            self.trace = Some(TraceView::build(
                scene,
                net,
                &self.settings.trace,
                self.settings.dark,
            ));
        }
    }

    /// The schematic pane, docked beside the board or in its own window.
    fn schematic_pane(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.sch.standalone = false;
        let s = &self.settings.schematic;
        // An empty pane only takes room from the board: show it once a PDF
        // is open (or opening). Schematic > Open PDF and the toolbar open one.
        if !s.show || self.sch.path.is_none() {
            return;
        }
        let mut acts = Vec::new();
        if s.popped_out {
            let mut dock_back = false;
            let sch = &mut self.sch;
            let settings = &mut self.settings.schematic;
            let title = if sch.path.is_some() {
                format!("{} - FreeBV", sch.file_name())
            } else {
                "Schematic - FreeBV".to_string()
            };
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("freebv-schematic"),
                egui::ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([900.0, 700.0]),
                |ui, _class| {
                    egui::CentralPanel::default_margins().show(ui, |ui| {
                        acts = sch.ui(ui, settings, true);
                    });
                    if ui.input(|i| i.viewport().close_requested()) {
                        dock_back = true;
                    }
                },
            );
            if dock_back {
                self.settings.schematic.popped_out = false;
            }
        } else {
            let avail = ui.available_rect_before_wrap();
            let split = s.split.clamp(0.1, 0.9);
            let sch = &mut self.sch;
            let settings = &mut self.settings.schematic;
            let resp = match settings.dock {
                Dock::Right | Dock::Left => {
                    let panel = if settings.dock == Dock::Right {
                        egui::Panel::right("schematic")
                    } else {
                        egui::Panel::left("schematic")
                    };
                    panel
                        .resizable(true)
                        .default_size(avail.width() * split)
                        .min_size(200.0)
                        .max_size((avail.width() - 240.0).max(200.0))
                        .show(ui, |ui| acts = sch.ui(ui, settings, false))
                        .response
                }
                Dock::Bottom => {
                    egui::Panel::bottom("schematic-bottom")
                        .resizable(true)
                        .default_size(avail.height() * split)
                        .min_size(150.0)
                        .max_size((avail.height() - 160.0).max(150.0))
                        .show(ui, |ui| acts = sch.ui(ui, settings, false))
                        .response
                }
            };
            // Remember the split for the next run.
            let frac = match settings.dock {
                Dock::Bottom => resp.rect.height() / avail.height().max(1.0),
                _ => resp.rect.width() / avail.width().max(1.0),
            };
            if frac.is_finite() && frac > 0.05 {
                settings.split = frac;
            }
        }
        self.sch_actions(&ctx, acts);
    }

    fn sch_actions(&mut self, ctx: &egui::Context, acts: Vec<SchAction>) {
        for a in acts {
            match a {
                SchAction::Pick(name) => self.actions.push(Action::PickFromSchematic(name)),
                SchAction::NoteRegion { page, rect } => match self.sch.doc_blob {
                    Some(doc) => self.actions.push(Action::AddNote(Target::Pdf {
                        doc,
                        page: page as u32,
                        rect,
                    })),
                    None => self.toast(ctx, "Could not read this PDF to attach a note"),
                },
                SchAction::EditNote(id) => self.actions.push(Action::EditNote(id)),
                SchAction::OpenDialog => self.actions.push(Action::OpenSchematicDialog),
                SchAction::PickFolder => {
                    if !self.headless {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.sch.part_find.folder = d.display().to_string();
                        }
                    }
                }
                SchAction::OpenHit(hit) => {
                    // Open the matching board too, if it is not the one shown.
                    let exts: Vec<&str> = freebv_formats::Format::ALL
                        .iter()
                        .flat_map(|f| f.extensions().iter().copied())
                        .collect();
                    if let Some(board) = freebv_pdf::board_for_schematic(&hit.path, &exts) {
                        let same = self.scene.as_ref().is_some_and(|s| s.path == board);
                        if !same {
                            self.settings
                                .schematic
                                .per_board
                                .insert(board.to_string_lossy().into_owned(), hit.path.clone());
                            self.open(board);
                        }
                    }
                    self.settings.schematic.show = true;
                    self.sch.open_at(ctx, hit.path, hit.page, hit.cluster.rect);
                }
            }
        }
    }

    /// "board.brd - FreeBV" in the title bar, so the task bar says which
    /// board is open.
    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.scene {
            Some(s) => format!("{} - FreeBV", s.file_name()),
            None if self.sch.path.is_some() => format!("{} - FreeBV", self.sch.file_name()),
            None => "FreeBV".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        let theme = if self.settings.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_theme(theme);
        let delay = self.settings.tooltip_delay;
        ctx.global_style_mut(|s| s.interaction.tooltip_delay = delay);
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        if let Some((path, rx)) = &self.loading {
            match rx.try_recv() {
                Ok(Ok((scene, photos))) => {
                    self.loading = None;
                    self.install(scene, photos);
                }
                Ok(Err(LoadError::Key { kind, rejected })) => {
                    let p = path.clone();
                    self.loading = None;
                    self.key_prompt = Some(KeyPrompt::new(kind, p, rejected));
                }
                Ok(Err(LoadError::Message(e))) => {
                    let p = path.clone();
                    self.loading = None;
                    self.recent.retain(|r| r != &p || r.is_file());
                    self.error = Some((p, e));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let p = path.clone();
                    self.loading = None;
                    self.error = Some((
                        p,
                        "the loader stopped unexpectedly (the file may be damaged)".into(),
                    ));
                }
            }
        }
        for (i, img) in self.pending_photos.iter_mut().enumerate() {
            if let Some(img) = img.take() {
                let name = if i == 0 { "photo-top" } else { "photo-bottom" };
                self.photos[i] = Some(ctx.load_texture(name, img, egui::TextureOptions::LINEAR));
            }
        }
        if let Some(rx) = &self.screenshot {
            if let Ok(img) = rx.try_recv() {
                self.screenshot = None;
                self.save_screenshot(ctx, &img);
            }
        }
        // Files dropped on the window, or opened from Finder on macOS.
        let mut paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        paths.extend(crate::assoc::take_opened());
        // Photos dropped while a note is open are attached to it.
        if self.notes.editor.is_some() {
            let (photos, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| {
                p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    ["jpg", "jpeg", "png"].contains(&e.to_ascii_lowercase().as_str())
                })
            });
            if !photos.is_empty() {
                self.attach_photos(ctx, &photos);
            }
            paths = rest;
        }
        if !paths.is_empty() {
            let req = crate::assoc::OpenRequest::from_paths(paths);
            if req.is_empty() {
                self.toast(ctx, "Nothing to open there (folders can't be opened)");
            } else {
                self.open_request(req);
            }
        }
    }

    /// Copies photos into the store and adds them to the note being edited.
    pub fn attach_photos(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        let Some(store) = self.notes.store.clone() else {
            self.toast(ctx, "FreeBV has no data folder to keep photos in");
            return;
        };
        for f in files {
            match store.put_blob_file(f, crate::notes_ui::MAX_PHOTO_BYTES) {
                Ok((blob, _)) => {
                    if let Some(ed) = self.notes.editor.as_mut() {
                        if !ed.photos.iter().any(|p| p.blob == blob) {
                            ed.photos.push(freebv_store::Photo {
                                blob,
                                name: f
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                            });
                        }
                    }
                }
                Err(e) => self.toast(ctx, format!("Could not attach {}: {e}", f.display())),
            }
        }
    }

    /// Shows the PDF region a note is on, opening its PDF if needed.
    fn goto_pdf_note(&mut self, ctx: &egui::Context, target: &Target) {
        let Target::Pdf { doc, page, rect } = target else {
            return;
        };
        let fr = rect.fractions();
        if self.sch.doc_blob == Some(*doc) {
            self.settings.schematic.show = true;
            self.sch.set_page(*page as usize);
            return;
        }
        let path = self
            .notes
            .store
            .as_ref()
            .and_then(|s| s.file_index().files.get(doc).cloned())
            .filter(|p| p.is_file());
        match path {
            Some(p) => {
                self.settings.schematic.show = true;
                // The page size is not known until the PDF opens: aim at
                // the page with a rectangle in A4 points as a hint.
                let r = freebv_pdf::PRect::new(
                    fr[0] * 595.0,
                    fr[1] * 842.0,
                    fr[2] * 595.0,
                    fr[3] * 842.0,
                );
                self.sch.open_at(ctx, p, *page as usize, r);
            }
            None => self.toast(ctx, "The PDF this note is on is not on this computer"),
        }
    }

    /// Selects the walk's current net and centres a pin to probe.
    fn walk_show(&mut self, ctx: &egui::Context) {
        let (Some(scene), Some(net)) = (
            &self.scene,
            self.readings_ui.walk.as_ref().and_then(|w| w.current()),
        ) else {
            return;
        };
        let pin = crate::readings_ui::probe_pin(scene, net);
        self.apply(ctx, Action::SelectNet(net));
        if let Some(p) = pin {
            self.apply(ctx, Action::CentrePin(p));
        }
    }

    /// After a reading on `net`: a walk standing on it moves on.
    fn walk_recorded(&mut self, ctx: &egui::Context, net: NetId) {
        let Some(w) = self.readings_ui.walk.as_mut() else {
            return;
        };
        if w.current() != Some(net) {
            return;
        }
        if w.pos + 1 >= w.nets.len() {
            self.readings_ui.walk = None;
            self.toast(ctx, "Walk finished: every net has a reading");
        } else {
            w.pos += 1;
            self.walk_show(ctx);
        }
    }

    /// The net under the pointer on the board, if clicking it would select
    /// it.
    fn hovered_net(&self) -> Option<NetId> {
        let scene = self.scene.as_ref()?;
        let b = &scene.board;
        let net = match self.hover_board? {
            Item::Pin(p) => b.pin(p).net,
            Item::Nail(n) => b.nails[n].net,
            Item::Via(v) => b.vias[v].net,
            Item::Part(_) => None,
        }?;
        (!scene.is_ground(Some(net)) && !scene.is_nc(Some(net))).then_some(net)
    }

    /// Handles a finished pack import or export.
    fn device_task(&mut self, ctx: &egui::Context) {
        if self.device.busy().is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let Some(r) = self.device.poll() else { return };
        match r {
            crate::device_ui::TaskResult::Exported(p) => {
                self.toast(ctx, format!("Saved {}", p.display()));
            }
            crate::device_ui::TaskResult::Failed(e) => self.toast(ctx, e),
            crate::device_ui::TaskResult::Uploaded(m) => self.toast(ctx, m),
            crate::device_ui::TaskResult::Downloaded(d) => {
                self.toast(ctx, format!("Opened {} from {}", d.device.name, d.server));
                let board = d.first(|k| k == freebv_store::FileKind::Boardview).cloned();
                let pdf = d
                    .first(|k| k == freebv_store::FileKind::Schematic)
                    .or_else(|| d.first(|k| k.is_pdf()))
                    .cloned();
                match (board, pdf) {
                    (Some(b), pdf) => {
                        self.open(b);
                        self.pdf_for_board = pdf;
                    }
                    (None, Some(p)) => self.open_pdf(p),
                    (None, None) => {}
                }
            }
            crate::device_ui::TaskResult::Imported(i) => {
                let what = match &i.device {
                    Some(d) => format!("Imported {}", d.name),
                    None => "Imported the pack".to_string(),
                };
                self.toast(
                    ctx,
                    format!(
                        "{what}: {} files, {} notes and readings new or changed",
                        i.files.len(),
                        i.changed
                    ),
                );
                if let Some(b) = i.first_board() {
                    self.open(b.clone());
                } else if let Some(scene) = &self.scene {
                    // Records for the open board: reload them.
                    let scene_path = scene.path.clone();
                    if let Some(st) = self.notes.store.as_ref().map(|s| s.load(&scene_path)) {
                        self.notes.state = st;
                        if let Some(scene) = &self.scene {
                            self.notes.rebuild_marks(scene);
                        }
                    }
                }
            }
        }
    }

    fn save_screenshot(&mut self, ctx: &egui::Context, img: &ColorImage) {
        let bytes = match crate::export::png(img) {
            Ok(b) => b,
            Err(e) => {
                self.toast(ctx, format!("Screenshot failed: {e}"));
                return;
            }
        };
        let default_name = self
            .scene
            .as_ref()
            .map(|s| {
                format!(
                    "{}.png",
                    s.path.file_stem().unwrap_or_default().to_string_lossy()
                )
            })
            .unwrap_or_else(|| "freebv.png".into());
        let target = if self.headless {
            None
        } else {
            rfd::FileDialog::new()
                .set_file_name(&default_name)
                .add_filter("PNG", &["png"])
                .save_file()
        };
        if let Some(p) = target {
            let msg = match std::fs::write(&p, bytes) {
                Ok(()) => format!("Saved {}", p.display()),
                Err(e) => format!("Could not save {}: {e}", p.display()),
            };
            self.toast(ctx, msg);
        }
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        if let Some(cmd) = self.key_capture {
            // The settings window is waiting for a key: nothing else gets it.
            match ctx.input_mut(crate::keys::capture) {
                Some(Ok(b)) => {
                    let taken = self.settings.keys.add(cmd, b);
                    self.key_note = (!taken.is_empty()).then(|| {
                        let names: Vec<&str> = taken.iter().map(|c| c.label()).collect();
                        format!("{} no longer does: {}", b.text(ctx), names.join(", "))
                    });
                    self.key_capture = None;
                }
                Some(Err(())) => self.key_capture = None,
                None => {}
            }
            return;
        }
        let keys = &self.settings.keys;
        let mut pressed = ctx.input_mut(|i| keys.pressed(i, true));
        let typing = ctx.egui_wants_keyboard_input();
        if !typing {
            pressed.extend(ctx.input_mut(|i| keys.pressed(i, false)));
            let question = ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "?"))
            });
            if question {
                pressed.push((Command::Help, false));
            }
        }
        let loaded = self.scene.is_some();
        // A value typed with the pointer over a net opens the quick entry
        // box with that first character.
        if loaded && !typing && self.readings_ui.quick.is_none() {
            if let (Some(net), Some(text), Some(at)) = (
                self.hovered_net(),
                crate::readings_ui::typed_value_start(ctx),
                ctx.input(|i| i.pointer.hover_pos()),
            ) {
                self.readings_ui.quick = Some(crate::readings_ui::Quick {
                    net,
                    text,
                    at,
                    focus: true,
                });
            }
        }
        let s = &self.settings;
        let vp = self.active_vp.unwrap_or(self.main_vp).0;
        let hover = ctx.input(|i| i.pointer.hover_pos());
        let mut acts = Vec::new();
        // Arrow keys pan; they are not remappable.
        if loaded && !typing {
            ctx.input(|i| {
                let mult = if i.modifiers.shift {
                    s.pan_shift_multiplier
                } else {
                    1.0
                };
                let step_x = vp.width() * s.pan_step * mult;
                let step_y = vp.height() * s.pan_step * mult;
                for (k, d) in [
                    (Key::ArrowLeft, Vec2::new(step_x, 0.0)),
                    (Key::ArrowRight, Vec2::new(-step_x, 0.0)),
                    (Key::ArrowUp, Vec2::new(0.0, step_y)),
                    (Key::ArrowDown, Vec2::new(0.0, -step_y)),
                ] {
                    if i.key_pressed(k) {
                        acts.push(Action::Pan(d));
                    }
                }
            });
        }
        for (cmd, shift) in pressed {
            if !loaded && !cmd.without_board() {
                continue;
            }
            let zs = if shift {
                s.zoom_step_large
            } else {
                s.zoom_step
            };
            acts.push(match cmd {
                Command::Open => Action::OpenDialog,
                Command::Search => Action::ShowSearch,
                Command::Multisearch => Action::ShowMultisearch,
                Command::Library => Action::ShowLibrary,
                Command::Jobs => Action::ShowJobs,
                Command::Guides => Action::ShowGuides,
                Command::GuidePrevious => Action::GuideStep(-1),
                Command::GuideNext => Action::GuideStep(1),
                Command::Settings => Action::ShowSettings,
                Command::Screenshot => Action::Screenshot,
                Command::Help => Action::ShowShortcuts,
                Command::Fit => Action::Fit,
                Command::ZoomIn => Action::Zoom(zs),
                Command::ZoomOut => Action::Zoom(1.0 / zs),
                Command::RotateLeft => Action::Rotate(1),
                Command::RotateRight => Action::Rotate(-1),
                Command::Flip => Action::FlipSide(hover),
                Command::FlipVertical => Action::FlipVertical,
                Command::Mirror => Action::Mirror,
                Command::Butterfly => Action::ToggleButterfly,
                Command::Hidden => Action::CycleHidden,
                Command::TraceDepth => Action::CycleTraceDepth,
                Command::Constellation => Action::ToggleConstellation,
                Command::RecordMeter => Action::RecordMeter,
                Command::WalkNext => Action::WalkStep(1),
                Command::WalkPrevious => Action::WalkStep(-1),
                Command::ClearSelection => Action::ClearSelection,
            });
        }
        self.actions.extend(acts);
    }

    // ------------------------------------------------------------- menu & bars

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui
                        .add(
                            egui::Button::new("Open…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Open)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::OpenDialog);
                    }
                    if ui
                        .add(
                            egui::Button::new("Library…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Library)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowLibrary);
                    }
                    if ui
                        .add(
                            egui::Button::new("Repair jobs…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Jobs)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowJobs);
                    }
                    if ui
                        .button("Servers…")
                        .on_hover_text("FreeBV servers: sign in, share and administer")
                        .clicked()
                    {
                        self.actions.push(Action::ShowServers);
                    }
                    if ui
                        .add(
                            egui::Button::new("Diagnostic guides…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Guides)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowGuides);
                    }
                    ui.menu_button("Open recent", |ui| {
                        self.prune_recent();
                        if self.recent.is_empty() {
                            ui.label("No recent files");
                        }
                        for p in self.recent.clone() {
                            let name = p
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            if ui
                                .button(name)
                                .on_hover_text(p.display().to_string())
                                .clicked()
                            {
                                self.actions.push(Action::Open(p));
                            }
                        }
                        if !self.recent.is_empty() {
                            ui.separator();
                            if ui.button("Clear list").clicked() {
                                self.recent.clear();
                            }
                        }
                    });
                    if ui.button("Import pack…").on_hover_text("Open a .fbvpack: a device, its files, notes and readings").clicked() {
                        self.actions.push(Action::ImportPackDialog);
                    }
                    ui.separator();
                    let loaded = self.scene.is_some();
                    if ui.add_enabled(loaded, egui::Button::new("Device…")).on_hover_text("Every boardview and PDF of this product").clicked() {
                        self.actions.push(Action::ShowDevice);
                    }
                    if ui.add_enabled(loaded && self.device.busy().is_none(), egui::Button::new("Export pack…")).on_hover_text("Save this board (or its whole device) with notes and readings as one .fbvpack file").clicked() {
                        self.actions.push(Action::ExportPack);
                    }
                    let has_readings = self.notes.state.records.live_readings().next().is_some();
                    if ui.add_enabled(loaded && has_readings, egui::Button::new("Export readings (CSV)…")).clicked() {
                        self.actions.push(Action::ExportCsv);
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Export SVG…"))
                        .clicked()
                    {
                        self.actions.push(Action::ExportSvg);
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Export BVR…"))
                        .clicked()
                    {
                        self.actions.push(Action::ExportBvr);
                    }
                    if ui
                        .add(
                            egui::Button::new("Screenshot…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Screenshot)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::Screenshot);
                    }
                    ui.separator();
                    if ui
                        .button("Default app for file types…")
                        .on_hover_text("Open boards and PDFs in FreeBV when you double-click them")
                        .clicked()
                    {
                        self.actions.push(Action::ShowFileTypes);
                    }
                    if ui
                        .add(
                            egui::Button::new("Settings…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Settings)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowSettings);
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("View", |ui| {
                    let mut acts = Vec::new();
                    let mut a = |ui: &mut egui::Ui, label: &str, key: &str, act: Action| {
                        if ui
                            .add(egui::Button::new(label).shortcut_text(key))
                            .clicked()
                        {
                            acts.push(act);
                        }
                    };
                    a(ui, "Fit board", "F / Home", Action::Fit);
                    a(ui, "Zoom in", "+", Action::Zoom(self.settings.zoom_step));
                    a(
                        ui,
                        "Zoom out",
                        "-",
                        Action::Zoom(1.0 / self.settings.zoom_step),
                    );
                    a(
                        ui,
                        "Zoom in (large)",
                        "Shift++",
                        Action::Zoom(self.settings.zoom_step_large),
                    );
                    a(
                        ui,
                        "Zoom out (large)",
                        "Shift+-",
                        Action::Zoom(1.0 / self.settings.zoom_step_large),
                    );
                    ui.separator();
                    a(ui, "Rotate left", "<", Action::Rotate(1));
                    a(ui, "Rotate right", ">", Action::Rotate(-1));
                    a(
                        ui,
                        "Flip side (horizontal)",
                        "Space",
                        Action::FlipSide(None),
                    );
                    a(ui, "Flip vertical", "V", Action::FlipVertical);
                    a(ui, "Mirror", "M", Action::Mirror);
                    a(
                        ui,
                        self.settings.hidden_mode.label(),
                        "H",
                        Action::CycleHidden,
                    );
                    self.actions.extend(acts);
                    ui.separator();
                    let mut b = self.butterfly;
                    if ui.checkbox(&mut b, "Butterfly view (B)").changed() {
                        self.actions.push(Action::ToggleButterfly);
                    }
                    ui.menu_button("Net tracing", |ui| {
                        let t = &mut self.settings.trace;
                        ui.label(RichText::new("Follow the net across links (T)").small());
                        for (d, label) in [
                            (0, "Off: just the net"),
                            (1, "1 link"),
                            (2, "2 links"),
                            (3, "3 links"),
                        ] {
                            ui.radio_value(&mut t.depth, d, label);
                        }
                        ui.separator();
                        ui.label(RichText::new("Net lines (C)").small());
                        for m in [NetLines::Web, NetLines::Constellation] {
                            ui.radio_value(&mut t.lines, m, m.label());
                        }
                        ui.checkbox(&mut t.dashed, "Dashed");
                        ui.checkbox(&mut t.dim_others, "Fade other pads");
                    });
                    ui.checkbox(&mut self.settings.show_info_panel, "Info panel");
                    ui.checkbox(&mut self.settings.show_minimap, "Minimap");
                    ui.menu_button("Theme", |ui| {
                        let cur = self.settings.theme();
                        for t in ThemeChoice::ALL {
                            if ui.radio(cur == t, t.label()).clicked() {
                                self.settings.set_theme(t);
                            }
                        }
                    });
                });
                ui.menu_button("Layers", |ui| {
                    let l = &mut self.settings.layers;
                    ui.checkbox(&mut l.board_fill, "Board fill");
                    ui.checkbox(&mut l.board_outline, "Board outline");
                    ui.checkbox(&mut l.photo, "Board photo");
                    ui.checkbox(&mut l.part_fill, "Part fill");
                    ui.checkbox(&mut l.part_outline, "Part outline");
                    ui.checkbox(&mut l.part_hull, "Part hull (pad outline)");
                    ui.checkbox(&mut l.pins, "Pins");
                    ui.checkbox(&mut l.pin_fill, "Pin fill");
                    ui.checkbox(&mut l.pin1_marker, "Pin 1 marker")
                        .on_hover_text("A small dot on the corner of each part's pin 1 (or A1), to show orientation.");
                    ui.checkbox(&mut l.pad_shapes, "Pad shapes");
                    ui.checkbox(&mut l.drills, "Drill holes");
                    ui.checkbox(&mut l.vias, "Vias");
                    ui.checkbox(&mut l.test_points, "Test points");
                    ui.checkbox(&mut l.silkscreen, "Silkscreen");
                    ui.checkbox(&mut l.silk_values, "Silkscreen value texts");
                    ui.separator();
                    ui.checkbox(&mut l.part_names, "Part names");
                    ui.checkbox(&mut l.part_values, "Part values");
                    ui.checkbox(&mut l.pin_numbers, "Pin numbers");
                    ui.checkbox(&mut l.pin_names, "Pin names");
                    ui.checkbox(&mut l.net_names, "Pin net names");
                    ui.separator();
                    ui.checkbox(&mut l.net_web, "Net lines");
                    ui.checkbox(&mut l.readings, "Measured values");
                    ui.checkbox(&mut l.grid, "Grid");
                    ui.checkbox(&mut l.centrelines, "Centrelines");
                    ui.checkbox(&mut l.origin, "Origin");
                    ui.checkbox(&mut l.side_label, "Side label");
                    ui.checkbox(&mut l.ghost_cursor, "Ghost cursor");
                });
                ui.menu_button("Search", |ui| {
                    if ui
                        .add(
                            egui::Button::new("Find part or net…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Search)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowSearch);
                    }
                    if ui
                        .add(
                            egui::Button::new("Multisearch…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Multisearch)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowMultisearch);
                    }
                    if ui
                        .add(egui::Button::new("Clear selection").shortcut_text("Esc"))
                        .clicked()
                    {
                        self.actions.push(Action::ClearSelection);
                    }
                });
                ui.menu_button("Readings", |ui| {
                    let loaded = self.scene.is_some();
                    if ui.add_enabled(loaded, egui::Button::new("Reading sets…")).clicked() {
                        self.actions.push(Action::ShowReadingSets);
                    }
                    ui.separator();
                    ui.label(RichText::new("Walk: step through nets, N for next").small().weak());
                    if ui.add_enabled(loaded, egui::Button::new("Walk power rails")).clicked() {
                        self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::PowerRails));
                    }
                    let part = self.sel.parts.first().copied();
                    let label = match (&self.scene, part) {
                        (Some(sc), Some(p)) => format!("Walk pins of {}", sc.board.part(p).name),
                        _ => "Walk pins of the selected part".to_string(),
                    };
                    if ui.add_enabled(part.is_some(), egui::Button::new(label)).clicked() {
                        if let Some(p) = part {
                            self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::PartPins(p)));
                        }
                    }
                    if ui
                        .add_enabled(loaded && self.notes.state.reference().is_some(), egui::Button::new("Walk nets still to measure"))
                        .on_hover_text("Nets the reference set has and this set does not yet")
                        .clicked()
                    {
                        self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::Unmeasured));
                    }
                    if ui.add_enabled(self.readings_ui.walk.is_some(), egui::Button::new("Stop walking")).clicked() {
                        self.actions.push(Action::WalkStop);
                    }
                    ui.separator();
                    let has = self.notes.state.records.live_readings().next().is_some();
                    if ui.add_enabled(loaded && has, egui::Button::new("Export readings (CSV)…")).clicked() {
                        self.actions.push(Action::ExportCsv);
                    }
                });
                ui.menu_button("Schematic", |ui| {
                    if ui.button("Open PDF…").clicked() {
                        self.actions.push(Action::OpenSchematicDialog);
                    }
                    let dev_pdfs: Vec<freebv_store::DeviceFile> = self
                        .device
                        .device
                        .as_ref()
                        .map(|d| d.pdfs().cloned().collect())
                        .unwrap_or_default();
                    if !dev_pdfs.is_empty() {
                        ui.menu_button("This device's PDFs", |ui| {
                            for f in dev_pdfs {
                                let label = format!("{} ({})", f.name, f.kind.label().to_lowercase());
                                if ui.button(label).clicked() {
                                    self.actions.push(Action::OpenDeviceFile(f));
                                    ui.close();
                                }
                            }
                        });
                    }
                    let board = self.scene.as_ref().map(|s| s.path.clone());
                    ui.add_enabled_ui(board.is_some(), |ui| {
                        ui.menu_button("PDFs next to this board", |ui| {
                            let list = board
                                .as_deref()
                                .map(freebv_pdf::schematic_candidates)
                                .unwrap_or_default();
                            if list.is_empty() {
                                ui.label("No PDFs in the board's folder");
                            }
                            for p in list.into_iter().take(30) {
                                let name = p
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                let cur = self.sch.path.as_ref() == Some(&p);
                                if ui.selectable_label(cur, name).clicked() {
                                    self.actions.push(Action::OpenSchematic(p));
                                    ui.close();
                                }
                            }
                        });
                    });
                    if ui
                        .add_enabled(self.sch.is_open(), egui::Button::new("Close schematic"))
                        .clicked()
                    {
                        self.actions.push(Action::CloseSchematic);
                    }
                    ui.separator();
                    let mut show = self.settings.schematic.show;
                    if ui.checkbox(&mut show, "Show schematic pane").changed() {
                        self.actions.push(Action::ToggleSchematic);
                    }
                    ui.checkbox(&mut self.settings.schematic.popped_out, "In its own window");
                    ui.menu_button("Dock", |ui| {
                        for d in Dock::ALL {
                            ui.radio_value(&mut self.settings.schematic.dock, d, d.label());
                        }
                    });
                    ui.separator();
                    if ui.button("Search schematic").clicked() {
                        self.settings.schematic.show = true;
                        self.sch.focus_search();
                    }
                    if ui.button("Part Find…").clicked() {
                        self.actions.push(Action::ShowPartFind);
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui
                        .add(egui::Button::new("Keyboard shortcuts").shortcut_text("F1"))
                        .clicked()
                    {
                        self.actions.push(Action::ShowShortcuts);
                    }
                    ui.separator();
                    if ui.button("Check for updates…").clicked() {
                        self.updates.start(ui.ctx(), &self.settings.updates, true);
                    }
                    if ui.button("About FreeBV").clicked() {
                        self.show_about = true;
                    }
                });
            });
            ui.horizontal(|ui| self.toolbar(ui));
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        use crate::icons::{button, toggle, Icon};
        let loaded = self.scene.is_some();
        let mut acts = Vec::new();
        fn tool(acts: &mut Vec<Action>, ui: &mut egui::Ui, icon: Icon, tip: &str, act: Action) {
            if button(ui, icon, tip).clicked() {
                acts.push(act);
            }
        }
        tool(
            &mut acts,
            ui,
            Icon::Open,
            "Open board (Ctrl+O)",
            Action::OpenDialog,
        );
        ui.add_enabled_ui(loaded, |ui| {
            tool(
                &mut acts,
                ui,
                Icon::Search,
                "Find part, net or pin (Ctrl+F or /)",
                Action::ShowSearch,
            );
            ui.separator();
            tool(&mut acts, ui, Icon::Fit, "Fit board (F)", Action::Fit);
            tool(
                &mut acts,
                ui,
                Icon::ZoomIn,
                "Zoom in (+)",
                Action::Zoom(self.settings.zoom_step_large),
            );
            tool(
                &mut acts,
                ui,
                Icon::ZoomOut,
                "Zoom out (-)",
                Action::Zoom(1.0 / self.settings.zoom_step_large),
            );
            tool(
                &mut acts,
                ui,
                Icon::RotateLeft,
                "Rotate left (,)",
                Action::Rotate(1),
            );
            tool(
                &mut acts,
                ui,
                Icon::RotateRight,
                "Rotate right (.)",
                Action::Rotate(-1),
            );
            ui.separator();
            tool(
                &mut acts,
                ui,
                Icon::FlipSide,
                "Flip to the other side (Space, middle click)",
                Action::FlipSide(None),
            );
            tool(
                &mut acts,
                ui,
                Icon::FlipVertical,
                "Flip vertical (V)",
                Action::FlipVertical,
            );
            if toggle(ui, Icon::Mirror, "Mirror (M)", self.cam.mirror).clicked() {
                acts.push(Action::Mirror);
            }
            if toggle(
                ui,
                Icon::Butterfly,
                "Butterfly: both sides at once (B)",
                self.butterfly,
            )
            .clicked()
            {
                acts.push(Action::ToggleButterfly);
            }
            ui.separator();
            let hidden_icon = match self.settings.hidden_mode {
                HiddenMode::Hidden => Icon::Hidden,
                HiddenMode::ShownInactive => Icon::ShownInactive,
                HiddenMode::ShownActive => Icon::ShownActive,
            };
            if button(
                ui,
                hidden_icon,
                &format!("{} (H to change)", self.settings.hidden_mode.label()),
            )
            .clicked()
            {
                acts.push(Action::CycleHidden);
            }
            ui.separator();
            // Which side is shown; click to flip.
            let side = if self.butterfly {
                "TOP | BOTTOM".to_string()
            } else {
                let s = match self.cam.side {
                    Side::Bottom => "BOTTOM",
                    _ => "TOP",
                };
                if self.cam.mirror {
                    format!("{s} · MIRRORED")
                } else {
                    s.to_string()
                }
            };
            if loaded {
                let theme = crate::theme::Theme::of(ui);
                let r = ui
                    .add(
                        egui::Button::new(
                            RichText::new(side).monospace().strong().color(theme.accent),
                        )
                        .frame_when_inactive(false),
                    )
                    .on_hover_text("Side shown. Click (or Space) to flip.");
                if r.clicked() && !self.butterfly {
                    acts.push(Action::FlipSide(None));
                }
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(egui::Button::new(RichText::new("?").strong()).frame_when_inactive(false))
                .on_hover_text("Keyboard shortcuts (F1)")
                .clicked()
            {
                acts.push(Action::ShowShortcuts);
            }
            ui.add_enabled_ui(loaded, |ui| {
                if toggle(
                    ui,
                    Icon::Panel,
                    "Info panel",
                    self.settings.show_info_panel && loaded,
                )
                .clicked()
                {
                    self.settings.show_info_panel = !self.settings.show_info_panel;
                }
            });
            let sch_on = self.settings.schematic.show && self.sch.path.is_some();
            let tip = if self.sch.path.is_some() {
                format!("Schematic pane: {}", self.sch.file_name())
            } else {
                "Open a PDF schematic".to_string()
            };
            if toggle(ui, Icon::Schematic, &tip, sch_on).clicked() {
                if self.sch.path.is_some() {
                    acts.push(Action::ToggleSchematic);
                } else {
                    acts.push(Action::OpenSchematicDialog);
                }
            }
        });
        self.actions.extend(acts);
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some((p, _)) = &self.loading {
                    ui.spinner();
                    ui.label(format!("Loading {}…", p.display()));
                } else if let Some(scene) = &self.scene {
                    let r = ui
                        .add(
                            egui::Label::new(RichText::new(scene.file_name()).strong())
                                .sense(Sense::click()),
                        )
                        .on_hover_text(format!(
                            "{}\nClick to open the folder",
                            scene.path.display()
                        ));
                    if r.clicked() {
                        self.actions.push(Action::OpenFolder);
                    }
                    ui.label(format!("{}", scene.format));
                    ui.separator();
                    ui.label(self.selection_summary(scene));
                    if let Some(h) = self.hover_board {
                        ui.separator();
                        let theme = crate::theme::Theme::of(ui);
                        ui.label(RichText::new(hover_summary(scene, h)).color(theme.accent));
                    }
                } else {
                    ui.label("No board open");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(p) = self.pointer_board {
                        ui.monospace(format!(
                            "{:>8.1}, {:>8.1} mil  ({:.2}, {:.2} mm)",
                            p.x,
                            p.y,
                            p.x * 0.0254,
                            p.y * 0.0254
                        ));
                    }
                    if self.scene.is_some() {
                        ui.separator();
                        ui.monospace(format!("{:.0} px/in", self.cam.scale * 1000.0));
                    }
                    if self.settings.meter.enabled {
                        let now = ui.input(|i| i.time);
                        let theme = crate::theme::Theme::of(ui);
                        let live = self.meter.live(now, self.settings.meter.window);
                        let flash = self.meter.flash_at.is_some_and(|t| now - t < 0.6);
                        let (text, color, tip) = match (live, &self.meter.error) {
                            (_, Some(e)) => (
                                "Meter: error".to_string(),
                                ui.visuals().error_fg_color,
                                e.clone(),
                            ),
                            (None, None) => (
                                "Meter: waiting".to_string(),
                                ui.visuals().weak_text_color(),
                                "No reading in the meter file yet".to_string(),
                            ),
                            (Some(l), None) => {
                                let q = l.unit.unwrap_or(Quantity::Voltage);
                                let (c, state) = if l.stale {
                                    (
                                        ui.visuals().weak_text_color(),
                                        "stale: the file stopped changing",
                                    )
                                } else if l.stable {
                                    (
                                        Color32::from_rgb(80, 200, 120),
                                        "stable: R records it on the selected net",
                                    )
                                } else {
                                    (theme.accent, "settling")
                                };
                                (
                                    format!("Meter: {}", q.format(l.value)),
                                    c,
                                    state.to_string(),
                                )
                            }
                        };
                        let mut rt = RichText::new(text).monospace().color(color);
                        if flash {
                            rt = rt.background_color(color.gamma_multiply(0.35));
                        }
                        ui.label(rt).on_hover_text(tip);
                        ui.separator();
                    }
                    if let Some((msg, t)) = &self.toast {
                        if ui.input(|i| i.time) - t < 4.0 {
                            ui.label(RichText::new(msg).italics());
                        }
                    }
                });
            });
        });
    }

    fn selection_summary(&self, scene: &Scene) -> String {
        let b = &scene.board;
        let mut parts: Vec<String> = Vec::new();
        if let Some(pin) = self.sel.pin {
            let p = b.pin(pin);
            parts.push(format!("Pin {}.{}", b.part(p.part).name, p.number));
        } else if !self.sel.parts.is_empty() {
            let names: Vec<&str> = self
                .sel
                .parts
                .iter()
                .take(4)
                .map(|&p| b.part(p).name.as_str())
                .collect();
            let more = self.sel.parts.len().saturating_sub(4);
            parts.push(if more > 0 {
                format!("{} +{more}", names.join(", "))
            } else {
                names.join(", ")
            });
        }
        if let Some(n) = self.sel.net {
            parts.push(format!(
                "Net {} ({} pins)",
                b.net(n).name,
                b.net(n).pins.len()
            ));
        }
        if parts.is_empty() {
            "Nothing selected".into()
        } else {
            parts.join("  ·  ")
        }
    }

    // ------------------------------------------------------------------ canvas

    fn viewports(&self, rect: ScreenRect) -> Vec<(ScreenRect, Side)> {
        if self.butterfly {
            let mid = rect.center().x;
            vec![
                (
                    ScreenRect::from_min_max(rect.min, Pos2::new(mid - 2.0, rect.max.y)),
                    Side::Top,
                ),
                (
                    ScreenRect::from_min_max(Pos2::new(mid + 2.0, rect.min.y), rect.max),
                    Side::Bottom,
                ),
            ]
        } else {
            vec![(rect, self.cam.side)]
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let pal = Palette::for_settings(&self.settings);
        let painter = ui.painter_at(rect);
        let Some(scene) = &self.scene else {
            painter.rect_filled(rect, 0.0, pal.background);
            self.pointer_board = None;
            self.main_vp = (rect, Side::Top);
            if self.loading.is_some() {
                self.loading_overlay(ui, rect);
            } else {
                self.welcome(ui, rect);
            }
            return;
        };
        let vps = self.viewports(rect);
        self.main_vp = vps[0];
        if self.pending_fit && rect.width() > 10.0 {
            self.cam.fit(scene.bounds, vps[0].0);
            self.pending_fit = false;
        }

        // Which half is under the pointer.
        let hover_pos = response.hover_pos();
        let interact_pos = hover_pos.or(ui.input(|i| i.pointer.interact_pos()));
        let active = interact_pos.and_then(|p| vps.iter().copied().find(|(r, _)| r.contains(p)));
        if response.dragged() || response.hovered() {
            self.active_vp = active.or(self.active_vp);
        }
        let (avp, aside) = active.unwrap_or(vps[0]);

        // Mouse navigation.
        if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Secondary)
        {
            self.cam.pan_pixels(aside, avp, response.drag_delta());
        }
        if let Some(p) = hover_pos {
            let line_px = ui.ctx().options(|o| o.input_options.line_scroll_speed);
            let (scroll, zoom) = ui.input(|i| wheel_and_pinch(i, line_px));
            let mut factor = zoom as f64;
            if scroll != 0.0 {
                factor *= self.settings.zoom_step.powf(scroll as f64 / 50.0);
            }
            if (factor - 1.0).abs() > 1e-6 {
                self.cam.zoom_at(factor, aside, avp, p);
            }
        }
        if response.middle_clicked() {
            self.actions.push(Action::FlipSide(hover_pos));
        }

        // Hit test.
        let xf_active = Xf::new(self.cam, aside, avp);
        let board_pt = hover_pos.map(|p| xf_active.to_board(p));
        self.pointer_board = board_pt;
        let hit = board_pt.and_then(|bp| {
            let slack = 3.0 / self.cam.scale;
            let accept_part = |id: PartId| self.part_active(scene, id);
            scene
                .pin_at(bp, aside, slack, |pin| {
                    accept_part(scene.board.pin(pin).part)
                })
                .map(Item::Pin)
                .or_else(|| scene.nail_at(bp, aside, slack).map(Item::Nail))
                .or_else(|| {
                    self.settings
                        .layers
                        .vias
                        .then(|| scene.via_at(bp, aside, slack).map(Item::Via))
                        .flatten()
                })
                .or_else(|| scene.part_at(bp, aside, accept_part).map(Item::Part))
        });
        self.hover_board = hit;

        if response.clicked() {
            let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            // With muted ground on, a click on ground never selects the
            // ground net: a ground pin selects its part instead, and ground
            // test points and vias do nothing.
            //
            // With NC pins muted, a click on a not connected pin (or an NC
            // test point or via) does nothing: there is no net to show.
            let nc = |net: Option<NetId>| self.settings.muted_nc && scene.is_nc(net);
            let muted = |net: Option<NetId>| {
                (self.settings.muted_ground && scene.is_ground(net)) || nc(net)
            };
            match hit {
                Some(Item::Pin(pin)) => {
                    let p = scene.board.pin(pin);
                    if nc(p.net) {
                        // Unclickable.
                    } else if muted(p.net) {
                        self.actions.push(Action::SelectPart { part: p.part, add });
                    } else {
                        self.actions.push(Action::SelectPin(pin));
                    }
                }
                Some(Item::Part(part)) => self.actions.push(Action::SelectPart { part, add }),
                Some(Item::Nail(n)) => {
                    if let Some(net) = scene.board.nails[n].net.filter(|&n| !muted(Some(n))) {
                        self.actions.push(Action::SelectNet(net));
                    }
                }
                Some(Item::Via(v)) => {
                    if let Some(net) = scene.board.vias[v].net.filter(|&n| !muted(Some(n))) {
                        self.actions.push(Action::SelectNet(net));
                    }
                }
                None => {
                    if !add {
                        self.actions.push(Action::ClearSelection);
                    }
                }
            }
        }
        // Right click on a part or pin searches the schematic, when one is
        // open; Shift+right click (or right click on empty board) still
        // opens the menu.
        let mut suppress_menu = false;
        if response.secondary_clicked() {
            self.context_target = hit;
            let shift = ui.input(|i| i.modifiers.shift);
            if self.settings.schematic.right_click_search && self.sch.is_open() && !shift {
                if let Some(a) = hit.and_then(|h| schematic_query(scene, h)) {
                    self.actions.push(a);
                    suppress_menu = true;
                }
            }
        }

        // Draw each side.
        let (search_item, search_net) = match self.hover_search {
            Some(Hit::Part(p)) => (Some(Item::Part(p)), None),
            Some(Hit::Pin(p)) => (Some(Item::Pin(p)), None),
            Some(Hit::Net(n)) => (None, Some(n)),
            None => (None, None),
        };
        let hover = self.hover_panel.or(search_item).or(hit);
        let hl = Highlight {
            net: self.sel.net,
            pin: self.sel.pin,
            parts: &self.sel.parts,
            extra_parts: &self.extra_parts,
            hover,
            hover_net: self.hover_panel_net.or(search_net),
            trace: self.trace.as_ref(),
            notes: Some(&self.notes.marks),
            readings: Some(&self.notes.readings),
        };
        let now = ui.input(|i| i.time);
        let draw_start = std::time::Instant::now();
        for &(vp, side) in &vps {
            let xf = Xf::new(self.cam, side, vp);
            let photo = self.photos[if side == Side::Bottom { 1 } else { 0 }].as_ref();
            render::draw_board(&painter, &xf, scene, &self.settings, &hl, &pal, photo);
            let p = painter.with_clip_rect(vp);
            if self.settings.layers.side_label {
                render::side_label(&p, &xf, &pal);
            }
            if let Some((c, r, t0)) = self.zoom_ring {
                let t = ((now - t0) / ZOOM_RING_SECONDS) as f32;
                if t <= 1.0 {
                    render::zoom_ring(&p, xf.to_screen(c), xf.px(r), t, &pal);
                }
            }
            if self.butterfly && self.settings.layers.ghost_cursor && side != aside {
                if let Some(bp) = board_pt {
                    render::ghost_cursor(&p, xf.to_screen(bp), &pal);
                }
            }
        }
        self.last_board_draw = draw_start.elapsed();
        if let Some((_, _, t0)) = self.zoom_ring {
            if now - t0 > ZOOM_RING_SECONDS {
                self.zoom_ring = None;
            }
        }
        if let (true, true, Some(net), [(tv, _), (bv, _)]) = (
            self.butterfly,
            self.settings.trace.butterfly_links,
            self.sel.net,
            vps.as_slice(),
        ) {
            if !scene.ground[net.index()] && !scene.nc[net.index()] {
                let xt = Xf::new(self.cam, Side::Top, *tv);
                let xb = Xf::new(self.cam, Side::Bottom, *bv);
                let width = (self.settings.trace.line_width * 0.8).clamp(0.5, 4.0);
                let color = pal.net_web.gamma_multiply(0.55);
                let p = painter.with_clip_rect(rect);
                let pairs = crate::tracing::butterfly_pairs(&scene.board, net);
                if self.settings.trace.dashed {
                    let style = crate::netlines::DashStyle::for_width(width, false);
                    let mut batch = crate::netlines::DashBatch::new();
                    for (a, b) in pairs {
                        batch.segment(xt.to_screen(a), xb.to_screen(b), color, &style, rect);
                    }
                    batch.paint(&p);
                } else {
                    let stroke = egui::Stroke::new(width, color);
                    for (a, b) in pairs {
                        p.line_segment([xt.to_screen(a), xb.to_screen(b)], stroke);
                    }
                }
            }
        }
        if self.butterfly {
            let mid = rect.center().x;
            painter.line_segment(
                [Pos2::new(mid, rect.min.y), Pos2::new(mid, rect.max.y)],
                egui::Stroke::new(2.0, pal.part_outline),
            );
        }

        // Tooltip after the configured delay.
        let delay = self.settings.tooltip_delay as f64;
        match (hit, self.hover_since) {
            (Some(h), Some((prev, _))) if prev == h => {}
            (Some(h), _) => self.hover_since = Some((h, now)),
            (None, _) => self.hover_since = None,
        }
        let show_tip =
            self.hover_since.is_some_and(|(_, t)| now - t >= delay) && !response.dragged();
        if let (Some(h), false) = (hit, show_tip) {
            let _ = h;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(delay.max(0.05)));
        }
        let mut response = response;
        if show_tip {
            if let Some(h) = hit {
                response =
                    response.on_hover_ui_at_pointer(|ui| item_tooltip(ui, scene, h, &self.notes));
            }
        }

        // Context menu.
        let target = self.context_target;
        let mut acts = Vec::new();
        let has_sch = self.sch.is_open();
        if !suppress_menu {
            response.context_menu(|ui| {
                context_menu(ui, scene, target, has_sch, &mut acts);
            });
        }
        self.actions.extend(acts);

        if self.settings.show_minimap {
            self.minimap(ui, rect, &pal);
        }
        if self.loading.is_some() {
            self.loading_overlay(ui, rect);
        }
    }

    /// A card over the canvas while a board loads.
    fn loading_overlay(&self, ui: &mut egui::Ui, rect: ScreenRect) {
        let Some((path, _)) = &self.loading else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let card = ScreenRect::from_center_size(rect.center(), Vec2::new(320.0, 64.0));
        let v = ui.visuals();
        ui.painter()
            .rect_filled(card, 8.0, v.window_fill.gamma_multiply(0.96));
        ui.painter()
            .rect_stroke(card, 8.0, v.window_stroke, egui::StrokeKind::Inside);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(card.shrink(14.0))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.add(egui::Spinner::new().size(24.0));
        child.vertical(|ui| {
            ui.label(RichText::new(format!("Opening {name}")).strong());
            ui.label(
                RichText::new("Reading parts, pins and nets…")
                    .small()
                    .weak(),
            );
        });
    }

    /// The start page: open a board, pick a recent one, or drop a file.
    fn welcome(&mut self, ui: &mut egui::Ui, rect: ScreenRect) {
        let theme = crate::theme::Theme::of(ui);
        let width = 460.0_f32.min(rect.width() - 32.0);
        let recent: Vec<PathBuf> = self.recent.iter().take(8).cloned().collect();
        let height = 230.0 + recent.len() as f32 * 42.0;
        let top = (rect.center().y - height / 2.0).max(rect.top() + 24.0);
        let area = ScreenRect::from_min_size(
            Pos2::new(rect.center().x - width / 2.0, top),
            Vec2::new(width, height),
        );
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("FreeBV")
                    .size(30.0)
                    .strong()
                    .color(theme.accent),
            );
            ui.label(RichText::new(env!("CARGO_PKG_VERSION")).small().weak());
        });
        ui.label(RichText::new("Open boardview viewer for board repair").weak());
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let open = egui::Button::new(RichText::new("Open…").size(15.0).strong())
                .min_size(Vec2::new(150.0, 32.0))
                .fill(ui.visuals().selection.bg_fill);
            if ui.add(open).clicked() {
                self.actions.push(Action::OpenDialog);
            }
            if ui
                .add(egui::Button::new("Library…").min_size(Vec2::new(0.0, 32.0)))
                .on_hover_text("Find a board in your folders by name or board code")
                .clicked()
            {
                self.actions.push(Action::ShowLibrary);
            }
            ui.label(
                RichText::new(format!(
                    "{}  ·  or drop a file anywhere",
                    self.settings.keys.first_text(ui.ctx(), Command::Open)
                ))
                .weak(),
            );
        });
        ui.add_space(16.0);
        if !recent.is_empty() {
            ui.label(RichText::new("Recent files").strong());
            ui.add_space(2.0);
            for (i, p) in recent.iter().enumerate() {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dir = p
                    .parent()
                    .map(|d| d.display().to_string())
                    .unwrap_or_default();
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    &name,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(14.0),
                        color: ui.visuals().strong_text_color(),
                        ..Default::default()
                    },
                );
                job.append(
                    &format!("\n{dir}"),
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(11.0),
                        color: ui.visuals().weak_text_color(),
                        ..Default::default()
                    },
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(width - 20.0);
                let r = ui
                    .add(
                        egui::Button::new(job)
                            .frame_when_inactive(false)
                            .min_size(Vec2::new(width, 36.0)),
                    )
                    .on_hover_text(p.display().to_string());
                if r.clicked() {
                    self.actions.push(Action::Open(p.clone()));
                }
                let _ = i;
            }
            ui.add_space(12.0);
        }
        let formats: Vec<&str> = freebv_formats::Format::ALL
            .iter()
            .map(|f| f.name())
            .collect();
        ui.label(
            RichText::new(format!(
                "Reads {}, and PDFs (schematics, layouts) on their own or beside the board.",
                formats.join(", ")
            ))
            .small()
            .weak(),
        );
        if crate::winsys::on_wayland(self.window_system) {
            ui.label(
                RichText::new(
                    "Dropping files onto the window doesn't work on Wayland yet. \
                     Settings > Files can switch FreeBV to X11, where it does.",
                )
                .small()
                .weak(),
            );
        }
        ui.label(
            RichText::new("Press F1 for keyboard shortcuts.")
                .small()
                .weak(),
        );
    }

    fn minimap(&mut self, ui: &mut egui::Ui, canvas: ScreenRect, pal: &Palette) {
        let Some(scene) = &self.scene else { return };
        let place = self.settings.minimap_place;
        let size = Vec2::new(200.0, 140.0);
        let mut collapsed = self.settings.minimap_collapsed;
        let mut jump = None;
        let mut draw = |ui: &mut egui::Ui, rect: ScreenRect| {
            let resp = ui.allocate_rect(rect, Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, pal.background.gamma_multiply(0.92));
            painter.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.0, pal.part_outline),
                egui::StrokeKind::Inside,
            );
            let mut cam = Camera {
                side: self.cam.side,
                mirror: self.cam.mirror,
                rotation: self.cam.rotation,
                ..Camera::default()
            };
            let side = if self.butterfly {
                Side::Top
            } else {
                self.cam.side
            };
            cam.side = side;
            let inner = rect.shrink(6.0);
            cam.fit(scene.bounds, inner);
            let xf = Xf::new(cam, side, inner);
            for path in &scene.board.outline {
                let pts: Vec<Pos2> = path.iter().map(|p| xf.to_screen(*p)).collect();
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(
                        pts,
                        egui::Stroke::new(1.0, pal.board_outline),
                    ));
                }
            }
            for (i, info) in scene.parts.iter().enumerate() {
                let part = &scene.board.parts[i];
                if !part.side.visible_from(side) {
                    continue;
                }
                let a = xf.to_screen(info.bounds.min);
                let b = xf.to_screen(info.bounds.max);
                let r = ScreenRect::from_two_pos(a, b);
                let id = PartId(i as u32);
                let color = if self.sel.parts.contains(&id) {
                    pal.part_selected
                } else if Some(Item::Part(id)) == self.hover_board
                    || Some(Item::Part(id)) == self.hover_panel
                {
                    pal.pin_hover
                } else {
                    pal.part_outline.gamma_multiply(0.35)
                };
                painter.rect_filled(r, 0.0, color);
            }
            if let Some(net) = self.sel.net {
                for &p in &scene.board.net(net).pins {
                    painter.circle_filled(
                        xf.to_screen(scene.board.pin(p).position),
                        1.5,
                        pal.pin_selected,
                    );
                }
            }
            if let Some(Item::Pin(p)) = self.hover_board.or(self.hover_panel) {
                painter.circle_stroke(
                    xf.to_screen(scene.board.pin(p).position),
                    3.0,
                    egui::Stroke::new(1.5, pal.pin_hover),
                );
            }
            // Current view rectangle.
            let main = Xf::new(self.cam, side, self.main_vp.0);
            let vis = main.visible_board_rect();
            let vr = ScreenRect::from_two_pos(xf.to_screen(vis.min), xf.to_screen(vis.max));
            painter.rect_stroke(
                vr,
                0.0,
                egui::Stroke::new(1.5, pal.part_selected),
                egui::StrokeKind::Middle,
            );
            if let Some(p) = resp.interact_pointer_pos() {
                if resp.clicked() || resp.dragged() {
                    jump = Some(xf.to_board(p));
                }
            }
        };
        if place == MinimapPlace::Floating {
            egui::Window::new("Minimap")
                .default_size(size)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    draw(ui, rect);
                });
        } else {
            let margin = 8.0;
            let full = if collapsed {
                Vec2::new(100.0, 22.0)
            } else {
                size + Vec2::new(0.0, 22.0)
            };
            let min = match place {
                MinimapPlace::TopLeft => canvas.left_top() + Vec2::new(margin, margin + 30.0),
                MinimapPlace::TopRight => {
                    Pos2::new(canvas.right() - full.x - margin, canvas.top() + margin)
                }
                MinimapPlace::BottomLeft => {
                    Pos2::new(canvas.left() + margin, canvas.bottom() - full.y - margin)
                }
                _ => Pos2::new(
                    canvas.right() - full.x - margin,
                    canvas.bottom() - full.y - margin,
                ),
            };
            let area = ScreenRect::from_min_size(min, full);
            let header = ScreenRect::from_min_size(min, Vec2::new(full.x, 20.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
            child.scope_builder(egui::UiBuilder::new().max_rect(header), |ui| {
                let label = if collapsed {
                    "Show minimap"
                } else {
                    "Hide minimap"
                };
                if ui
                    .add(egui::Button::new(RichText::new(label).small()).frame_when_inactive(false))
                    .clicked()
                {
                    collapsed = !collapsed;
                }
            });
            if !collapsed {
                let body = ScreenRect::from_min_size(min + Vec2::new(0.0, 22.0), size);
                draw(&mut child, body);
            }
        }
        self.settings.minimap_collapsed = collapsed;
        if let Some(p) = jump {
            self.actions.push(Action::JumpTo(p));
        }
    }

    // -------------------------------------------------------------- info panel

    fn info_panel(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &self.scene else { return };
        if let Some(net) = self.sel.net {
            if self.net_lists.as_ref().map(|l| l.net) != Some(net) {
                self.net_lists = Some(NetLists {
                    net,
                    associated: scene.associated_nets(net),
                    links: scene.links_on_net(net),
                });
            }
        }
        let net_lists = self.net_lists.as_ref();
        let board = &scene.board;
        let mut acts: Vec<Action> = Vec::new();
        let mut hover_item: Option<Item> = None;
        let mut hover_net: Option<NetId> = None;
        let board_hover = self.hover_board;
        let has_sch = self.sch.is_open();

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading(scene.file_name());
            let s = board.summary();
            ui.label(format!(
                "{} · {} parts ({} top, {} bottom) · {} pins · {} nets",
                scene.format, s.parts, s.parts_top, s.parts_bottom, s.pins, s.nets
            ));
            if board.outline_is_generated {
                ui.label(RichText::new("No outline in file: showing the pin bounding box.").small().italics());
            }
            ui.separator();

            // Selected net.
            if let Some(net) = self.sel.net {
                let n = board.net(net);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Net").strong());
                    copy_label(ui, &n.name, &mut acts);
                    if ui.small_button("Zoom").clicked() {
                        acts.push(Action::ZoomNet(net));
                    }
                    if ui
                        .add_enabled(has_sch, egui::Button::new("Schematic").small())
                        .on_hover_text("Find this net in the schematic")
                        .on_disabled_hover_text("Open a schematic first (Schematic > Open PDF)")
                        .clicked()
                    {
                        acts.push(Action::FindInSchematic {
                            text: n.name.clone(),
                            source: format!("Net {}", n.name),
                        });
                    }
                });
                notes_block(ui, &self.notes, &mut self.photo_cache, Target::net(&n.name), &mut acts);
                self.readings_ui.panel(ui, &self.notes, &mut self.settings.meter.quantity, net, &n.name, &mut acts);
                if let Some(pin) = self.sel.pin.filter(|p| board.pin(*p).net == Some(net)) {
                    let pn = board.pin(pin);
                    let t = Target::pin(&board.part(pn.part).name, &pn.number);
                    if !self.notes.on(&t).is_empty() {
                        ui.label(RichText::new(format!("Pin {}", t.label())).strong());
                        notes_block(ui, &self.notes, &mut self.photo_cache, t, &mut acts);
                    }
                }
                if scene.ground[net.index()] {
                    ui.label(RichText::new("Ground net: no net lines or tracing.").small().italics());
                } else if scene.nc[net.index()] {
                    ui.label(RichText::new("Not connected: no net lines or tracing.").small().italics());
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Trace")
                            .on_hover_text("Follow the net across fuses, inductors, jumpers and low-ohm resistors (T)");
                        for d in 0..=TraceSettings::MAX_DEPTH {
                            let label = if d == 0 { "off".to_string() } else { d.to_string() };
                            if ui.selectable_label(self.settings.trace.depth == d, label).clicked() {
                                acts.push(Action::SetTraceDepth(d));
                            }
                        }
                    });
                }
                if let Some(t) = self.trace.as_ref().filter(|t| t.start == net && t.trace.nets.len() > 1) {
                    let traced = &t.trace.nets[1..];
                    egui::CollapsingHeader::new(format!("Traced nets ({})", traced.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            for tn in traced {
                                ui.horizontal(|ui| {
                                    let color = t.colors.get(&tn.net).copied().unwrap_or(Color32::GRAY);
                                    swatch(ui, color);
                                    let via = tn.via.map(|p| board.part(p).name.as_str()).unwrap_or("");
                                    let r = ui.selectable_label(false, &board.net(tn.net).name)
                                        .on_hover_text(format!("{} link{} away, through {via}", tn.depth, if tn.depth == 1 { "" } else { "s" }));
                                    if r.hovered() {
                                        hover_net = Some(tn.net);
                                    }
                                    if r.clicked() {
                                        acts.push(Action::SelectNet(tn.net));
                                    }
                                    let vr = ui.selectable_label(tn.via.is_some_and(|p| board_hover == Some(Item::Part(p))), RichText::new(format!("via {via}")).small());
                                    if let Some(p) = tn.via {
                                        if vr.hovered() {
                                            hover_item = Some(Item::Part(p));
                                        }
                                        if vr.clicked() {
                                            acts.push(Action::ViewPart(p));
                                        }
                                    }
                                });
                            }
                        });
                }
                let lists = net_lists.filter(|l| l.net == net);
                let assoc = lists.map_or(&[][..], |l| &l.associated[..]);
                if !assoc.is_empty() {
                    egui::CollapsingHeader::new(format!("Associated nets ({})", assoc.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            lazy_rows(ui, assoc.len(), |ui, i| {
                                let a = assoc[i];
                                let name = &board.net(a).name;
                                let r = ui.horizontal(|ui| {
                                    swatch(ui, crate::tracing::net_color(name, ui.visuals().dark_mode));
                                    ui.selectable_label(false, name)
                                }).inner;
                                if r.hovered() {
                                    hover_net = Some(a);
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectNet(a));
                                }
                            });
                        });
                }
                let links = lists.map_or(&[][..], |l| &l.links[..]);
                if !links.is_empty() {
                    egui::CollapsingHeader::new(format!("Links on the net ({})", links.len()))
                        .default_open(false)
                        .show(ui, |ui| {
                            lazy_rows(ui, links.len(), |ui, i| {
                                let (part, other) = links[i];
                                let other = other.map(|o| board.net(o).name.as_str()).unwrap_or("not connected");
                                let txt = format!("{}  ->  {}", board.part(part).name, other);
                                let r = ui.selectable_label(board_hover == Some(Item::Part(part)), txt);
                                if r.hovered() {
                                    hover_item = Some(Item::Part(part));
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectPart { part, add: false });
                                    acts.push(Action::ViewPart(part));
                                }
                            });
                        });
                }
                if n.pins.len() > 2 && !scene.ground[net.index()] && !scene.nc[net.index()] {
                    const PROBES: usize = 5;
                    egui::CollapsingHeader::new("Where to probe")
                        .default_open(true)
                        .show(ui, |ui| {
                            for pin in crate::tracing::probe_points(scene, net, PROBES) {
                                let p = board.pin(pin);
                                let side = if p.side == Side::Bottom { "Bottom" } else { "Top" };
                                let txt = format!("{}.{}", board.part(p.part).name, p.number);
                                let r = ui
                                    .horizontal(|ui| {
                                        let r = ui.selectable_label(board_hover == Some(Item::Pin(pin)) || self.sel.pin == Some(pin), txt);
                                        ui.label(
                                            RichText::new(format!("{}, {side}", crate::tracing::probe_hint(scene, pin)))
                                                .small()
                                                .weak(),
                                        );
                                        r
                                    })
                                    .inner;
                                if r.hovered() {
                                    hover_item = Some(Item::Pin(pin));
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectPin(pin));
                                    acts.push(Action::CentrePin(pin));
                                }
                            }
                            if n.pins.len() > PROBES {
                                ui.label(RichText::new(format!("{} more pads in the list below", n.pins.len() - PROBES)).small().weak());
                            }
                        })
                        .header_response
                        .on_hover_text("Pads of this net ranked by how easy they are to reach with a probe: test points, then passives, top side first, bigger pads first.");
                }
                egui::CollapsingHeader::new(format!("Pins on the net ({})", n.pins.len()))
                    .default_open(true)
                    .show(ui, |ui| {
                        lazy_rows(ui, n.pins.len().min(2000), |ui, i| {
                            let pin = n.pins[i];
                            let p = board.pin(pin);
                            let mut txt = format!("{}.{}", board.part(p.part).name, p.number);
                            if let Some(name) = p.name.as_ref().filter(|n| **n != p.number) {
                                txt.push_str(&format!("  ({name})"));
                            }
                            if p.side == Side::Bottom {
                                txt.push_str("  [B]");
                            }
                            let r = ui.selectable_label(board_hover == Some(Item::Pin(pin)) || self.sel.pin == Some(pin), txt);
                            if r.hovered() {
                                hover_item = Some(Item::Pin(pin));
                            }
                            if r.clicked() {
                                acts.push(Action::SelectPin(pin));
                                acts.push(Action::CentrePin(pin));
                            }
                        });
                        if n.pins.len() > 2000 {
                            ui.label(format!("… and {} more", n.pins.len() - 2000));
                        }
                    });
                ui.separator();
            }

            // Selected parts.
            for &part in &self.sel.parts {
                let p = board.part(part);
                let info = &scene.parts[part.index()];
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Part").strong());
                    copy_label(ui, &p.name, &mut acts);
                });
                ui.horizontal(|ui| {
                    if ui.small_button("View").on_hover_text("Centre on this part").clicked() {
                        acts.push(Action::ViewPart(part));
                    }
                    if ui.small_button("Zoom").on_hover_text("Zoom to this part").clicked() {
                        acts.push(Action::ZoomPart(part));
                    }
                    if ui
                        .add_enabled(has_sch, egui::Button::new("Schematic").small())
                        .on_hover_text("Find this part in the schematic")
                        .on_disabled_hover_text("Open a schematic first (Schematic > Open PDF)")
                        .clicked()
                    {
                        acts.push(Action::FindInSchematic {
                            text: p.name.clone(),
                            source: format!("Part {}", p.name),
                        });
                    }
                    if ui.small_button("Prefix").on_hover_text(format!("Highlight every {} part", info.prefix)).clicked() {
                        acts.push(Action::PrefixGroup(part));
                    }
                });
                egui::Grid::new(("part-details", part.0)).num_columns(2).show(ui, |ui| {
                    ui.label("Side");
                    ui.label(format!("{:?}", p.side));
                    ui.end_row();
                    ui.label("Pins");
                    ui.label(info.pin_count.to_string());
                    ui.end_row();
                    if let Some(v) = &p.value {
                        ui.label("Value");
                        copy_label(ui, v, &mut acts);
                        ui.end_row();
                    }
                    if let Some(pk) = &p.package {
                        ui.label("Package");
                        copy_label(ui, pk, &mut acts);
                        ui.end_row();
                    }
                    if let Some(reason) = info.hide_reason(&self.settings.hide_rules()) {
                        ui.label("Hidden");
                        ui.label(reason.label());
                        ui.end_row();
                    }
                });
                notes_block(ui, &self.notes, &mut self.photo_cache, Target::part(&p.name), &mut acts);
                egui::CollapsingHeader::new(format!("Pins of {}", p.name))
                    .id_salt(("pins-of", part.0))
                    .default_open(p.pins.len() <= 16)
                    .show(ui, |ui| {
                        lazy_rows(ui, p.pins.len(), |ui, i| {
                            let pin = p.pins[i];
                            let pn = board.pin(pin);
                            let net = board.pin_net_name(pin).unwrap_or("—");
                            let txt = format!("{}  {}", pn.number, net);
                            let r = ui.selectable_label(board_hover == Some(Item::Pin(pin)) || self.sel.pin == Some(pin), txt);
                            if r.hovered() {
                                hover_item = Some(Item::Pin(pin));
                            }
                            if r.clicked() {
                                acts.push(Action::SelectPin(pin));
                            }
                        });
                    });
                ui.separator();
            }

            if self.sel.net.is_none() && self.sel.parts.is_empty() {
                ui.label(RichText::new("Click a pin to select its net, or a part to see its details. Ctrl+F or / finds a part, net or pin. F1 lists every shortcut.").italics());
                ui.separator();
            }

            // Every note on the board.
            let total = self.notes.state.live_notes().count();
            let tags = self.notes.state.tags();
            let all: Vec<&freebv_store::Note> = self
                .notes
                .state
                .live_notes()
                .filter(|n| self.notes_list.matches(n))
                .collect();
            let first_note = total > 0 && self.notes_shown == 0;
            self.notes_shown = total;
            egui::CollapsingHeader::new(if total == 0 {
                "Notes on this board".to_string()
            } else if all.len() == total {
                format!("Notes on this board ({total})")
            } else {
                format!("Notes on this board ({} of {total})", all.len())
            })
                .id_salt("board-notes")
                .default_open(total > 0)
                // The first note on a board opens the list.
                .open(first_note.then_some(true))
                .show(ui, |ui| {
                        if total > 3 || !tags.is_empty() {
                            self.notes_list.filters(ui, &tags);
                        }
                        crate::notes_ui::add_board_note(ui, &mut acts);
                        for note in all {
                            let found = match &note.target {
                                // PDF regions open their PDF.
                                Target::Pdf { .. } => Some(Resolved::Board),
                                t => crate::notes::resolve(scene, t),
                            };
                            ui.horizontal(|ui| {
                                let label = crate::notes_ui::target_title(&note.target);
                                let r = ui.add_enabled(found.is_some(), egui::Button::selectable(false, RichText::new(label).strong()))
                                    .on_disabled_hover_text("Not on this board (the file changed?)");
                                if r.hovered() {
                                    match found {
                                        Some(Resolved::Item(it)) => hover_item = Some(it),
                                        Some(Resolved::Net(n)) => hover_net = Some(n),
                                        Some(Resolved::Board) | None => {}
                                    }
                                }
                                if r.clicked() {
                                    acts.push(Action::GoToTarget(note.target.clone()));
                                }
                                if ui.small_button("Edit").clicked() {
                                    acts.push(Action::EditNote(note.id));
                                }
                            });
                            let first = note.text.lines().next().unwrap_or("");
                            let more = note.text.lines().count() > 1 || first.chars().count() > 80;
                            let short: String = first.chars().take(80).collect();
                            let mut line = if more { format!("{short}…") } else { short };
                            if !note.photos.is_empty() {
                                line.push_str(&match note.photos.len() {
                                    1 => "  · 1 photo".to_string(),
                                    n => format!("  · {n} photos"),
                                });
                            }
                            ui.label(RichText::new(line).small())
                                .on_hover_text(&note.text);
                        }
                    });
            if let Some(e) = &self.notes.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }

            // Inspection history.
            if !self.history.is_empty() {
                egui::CollapsingHeader::new("History").default_open(false).show(ui, |ui| {
                    for h in &self.history {
                        match *h {
                            HistoryItem::Part(p) => {
                                let r = ui.selectable_label(false, format!("Part {}", board.part(p).name));
                                if r.hovered() {
                                    hover_item = Some(Item::Part(p));
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectPart { part: p, add: false });
                                    acts.push(Action::ViewPart(p));
                                }
                            }
                            HistoryItem::Net(n) => {
                                let r = ui.selectable_label(false, format!("Net {}", board.net(n).name));
                                if r.hovered() {
                                    hover_net = Some(n);
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectNet(n));
                                }
                            }
                        }
                    }
                });
            }
        });
        self.hover_panel = hover_item;
        self.hover_panel_net = hover_net;
        self.actions.extend(acts);
    }

    // ----------------------------------------------------------------- windows

    fn search_window(&mut self, ctx: &egui::Context) {
        self.hover_search = None;
        if !self.search.open {
            return;
        }
        let Some(scene) = &self.scene else {
            self.search.open = false;
            return;
        };
        let board = &scene.board;
        let mut open = true;
        let mut acts = Vec::new();
        let mut preview: Option<Hit> = None;
        let st = &mut self.search;
        let (up, down, enter, esc) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Escape),
            )
        });
        // Top left of the board, away from where a result is zoomed to.
        let at = self.main_vp.0.left_top() + Vec2::new(12.0, 12.0);
        egui::Window::new("Find part, net or pin")
            .open(&mut open)
            .default_pos(at)
            .default_width(400.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.columns(st.columns, |cols| {
                    for (c, ui) in cols.iter_mut().enumerate() {
                        let edit = egui::TextEdit::singleline(&mut st.queries[c])
                            .hint_text("R12, PP3V3, U4.37 …")
                            .font(egui::TextStyle::Heading)
                            .desired_width(f32::INFINITY);
                        let r = ui.add(edit);
                        if c == 0 && st.focus {
                            r.request_focus();
                            st.focus = false;
                        }
                        if r.has_focus() && st.active != c {
                            st.active = c;
                            st.cursor = 0;
                        }
                        if r.changed() {
                            st.cursor = 0;
                        }
                        let key = (st.queries[c].clone(), st.mode, st.parts, st.nets);
                        if st.cache[c].as_ref().is_none_or(|(k, _, _)| *k != key) {
                            let hits = search::search(
                                board,
                                &st.queries[c],
                                st.mode,
                                st.parts,
                                st.nets,
                                300,
                            );
                            let near = if hits.is_empty() {
                                search::did_you_mean(board, &st.queries[c], st.parts, st.nets, 5)
                            } else {
                                Vec::new()
                            };
                            st.cache[c] = Some((key, hits, near));
                        }
                        let (hits, near) = st.cache[c]
                            .as_ref()
                            .map(|(_, h, n)| (h.clone(), n.clone()))
                            .unwrap_or_default();
                        if st.active == c && !hits.is_empty() {
                            if down {
                                st.cursor = (st.cursor + 1).min(hits.len() - 1);
                            }
                            if up {
                                st.cursor = st.cursor.saturating_sub(1);
                            }
                            let cur = hits[st.cursor.min(hits.len() - 1)];
                            preview = Some(cur);
                            if enter {
                                pick(cur, &mut acts);
                                r.request_focus();
                            }
                        }
                        if !st.queries[c].trim().is_empty() {
                            ui.label(
                                RichText::new(match hits.len() {
                                    0 => "No matches".to_string(),
                                    1 => "1 match".to_string(),
                                    300 => "300+ matches".to_string(),
                                    n => format!("{n} matches"),
                                })
                                .small()
                                .weak(),
                            );
                        }
                        if !near.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Did you mean").small());
                                for h in &near {
                                    if ui.small_button(h.name(board)).clicked() {
                                        st.queries[c] = h.name(board);
                                        st.cursor = 0;
                                        pick(*h, &mut acts);
                                    }
                                }
                            });
                        }
                        let mut hovered = None;
                        egui::ScrollArea::vertical()
                            .id_salt(("results", c))
                            .max_height(360.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (i, h) in hits.iter().enumerate() {
                                    let current = st.active == c && st.cursor == i;
                                    let resp = result_row(ui, board, *h, current);
                                    if current && (up || down) {
                                        resp.scroll_to_me(None);
                                    }
                                    if resp.hovered() {
                                        hovered = Some(*h);
                                    }
                                    if resp.clicked() {
                                        st.active = c;
                                        st.cursor = i;
                                        pick(*h, &mut acts);
                                    }
                                }
                            });
                        if hovered.is_some() {
                            preview = hovered;
                        }
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.toggle_value(&mut st.parts, "Parts")
                        .on_hover_text("Search part names (and PART.PIN)");
                    ui.toggle_value(&mut st.nets, "Nets")
                        .on_hover_text("Search net names");
                    egui::ComboBox::from_id_salt("match-mode")
                        .selected_text(st.mode.label())
                        .show_ui(ui, |ui| {
                            for m in MatchMode::ALL {
                                ui.selectable_value(&mut st.mode, m, m.label());
                            }
                        });
                    ui.toggle_value(&mut self.settings.search_zoom, "Zoom to result")
                        .on_hover_text("Off: centre on the result without zooming");
                    ui.add(
                        egui::DragValue::new(&mut st.columns)
                            .range(1..=3)
                            .prefix("Columns: "),
                    )
                    .on_hover_text("Search up to three names side by side");
                });
                ui.label(
                    RichText::new("Up / Down to choose · Enter jumps · Esc closes")
                        .small()
                        .weak(),
                );
            });
        if esc {
            open = false;
        }
        st.open = open;
        self.hover_search = preview.filter(|_| open);
        self.actions.extend(acts);

        fn pick(h: Hit, acts: &mut Vec<Action>) {
            match h {
                Hit::Part(p) => {
                    acts.push(Action::SelectPart {
                        part: p,
                        add: false,
                    });
                    acts.push(Action::ZoomPart(p));
                }
                Hit::Net(n) => {
                    acts.push(Action::SelectNet(n));
                    acts.push(Action::ZoomNet(n));
                }
                Hit::Pin(p) => {
                    acts.push(Action::SelectPin(p));
                    acts.push(Action::ZoomPin(p));
                }
            }
        }
    }

    fn multisearch_window(&mut self, ctx: &egui::Context) {
        if !self.multi.open {
            return;
        }
        let Some(scene) = &self.scene else {
            self.multi.open = false;
            return;
        };
        let board = &scene.board;
        let mut open = true;
        let mut acts = Vec::new();
        let mut new_extra = None;
        let m = &mut self.multi;
        egui::Window::new("Multisearch")
            .open(&mut open)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.label("Part names, separated by spaces or commas:");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut m.text)
                        .hint_text("U1 C12 R7")
                        .desired_width(f32::INFINITY),
                );
                if m.focus {
                    r.request_focus();
                    m.focus = false;
                }
                ui.checkbox(&mut m.include_ground, "Include ground nets");
                let (parts, missing) = search::parse_part_list(board, &m.text);
                if r.changed() {
                    new_extra = Some(parts.clone());
                }
                if !missing.is_empty() {
                    ui.colored_label(
                        Color32::from_rgb(230, 120, 80),
                        format!("Not found: {}", missing.join(", ")),
                    );
                }
                ui.separator();
                if parts.len() < 2 {
                    ui.label(
                        RichText::new("Enter two or more parts to list the nets they share.")
                            .italics(),
                    );
                    return;
                }
                let shared = search::shared_nets(board, &parts, m.include_ground);
                ui.label(format!("{} shared nets", shared.len()));
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (net, count) in shared {
                            let txt =
                                format!("{}  ({count} of {})", board.net(net).name, parts.len());
                            if ui.selectable_label(false, txt).clicked() {
                                acts.push(Action::SelectNet(net));
                            }
                        }
                    });
            });
        m.open = open;
        if let Some(e) = new_extra {
            self.extra_parts = e;
        }
        if !open {
            self.extra_parts.clear();
        }
        self.actions.extend(acts);
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        let headless = self.headless;
        let capture = &mut self.key_capture;
        let key_note = &mut self.key_note;
        let s = &mut self.settings;
        let assoc = &mut self.assoc;
        let running_ws = self.window_system;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(360.0)
            .show(ctx, |ui| {
                egui::CollapsingHeader::new("Navigation")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("nav").num_columns(2).show(ui, |ui| {
                            ui.label("Zoom step");
                            ui.add(egui::Slider::new(&mut s.zoom_step, 1.05..=2.0));
                            ui.end_row();
                            ui.label("Large zoom step");
                            ui.add(egui::Slider::new(&mut s.zoom_step_large, 1.2..=5.0));
                            ui.end_row();
                            ui.label("Pan step (of view)");
                            ui.add(egui::Slider::new(&mut s.pan_step, 0.02..=0.5));
                            ui.end_row();
                            ui.label("Shift pan multiplier");
                            ui.add(egui::Slider::new(&mut s.pan_shift_multiplier, 1.0..=10.0));
                            ui.end_row();
                            ui.label("Flip around");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut s.flip_anchor, FlipAnchor::Pointer, "Pointer");
                                ui.radio_value(
                                    &mut s.flip_anchor,
                                    FlipAnchor::ViewCentre,
                                    "View centre",
                                );
                            });
                            ui.end_row();
                        });
                        ui.checkbox(
                            &mut s.auto_rotate,
                            "Rotate on load so the long edge is horizontal",
                        );
                        ui.checkbox(&mut s.auto_flip, "Show the side with more pins on load");
                        ui.checkbox(
                            &mut s.muted_ground,
                            "Gray ground pins; clicking them doesn't select the ground net",
                        )
                        .on_hover_text(
                            "Clicking a ground pin selects its part instead. \
                             Search can still select a ground net.",
                        );
                        ui.checkbox(
                            &mut s.muted_nc,
                            "Blue not connected (NC) pins; clicking them does nothing",
                        )
                        .on_hover_text(
                            "Pins with no net or a net named NC, N/C, NC_*, \
                             unconnected-*, ... are drawn blue and ignore clicks.",
                        );
                    });
                egui::CollapsingHeader::new("Labels and tooltips")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("labels").num_columns(2).show(ui, |ui| {
                            ui.label("Pin labels from (px radius)");
                            ui.add(egui::Slider::new(&mut s.pin_label_px, 3.0..=40.0));
                            ui.end_row();
                            ui.label("Net names from (px radius)");
                            ui.add(egui::Slider::new(&mut s.net_label_px, 5.0..=80.0));
                            ui.end_row();
                            ui.label("Pin text size");
                            ui.add(
                                egui::Slider::new(&mut s.pin_text_scale, 0.5..=1.5)
                                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                                    .custom_parser(|t| {
                                        t.trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0)
                                    }),
                            )
                            .on_hover_text("100% fits pin labels inside the pad");
                            ui.end_row();
                            ui.label("Tooltip delay (s)");
                            ui.add(egui::Slider::new(&mut s.tooltip_delay, 0.0..=2.0));
                            ui.end_row();
                        });
                    });
                egui::CollapsingHeader::new("Hidden parts")
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.checkbox(
                            &mut s.hide_mechanical,
                            "Mechanical parts (heatsinks, shields, holes)",
                        );
                        ui.checkbox(&mut s.hide_unconnected, "Parts with no connected pin");
                        ui.checkbox(&mut s.hide_ground, "Parts where every pin is ground");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut s.hide_large, "Parts larger than");
                            ui.add(
                                egui::DragValue::new(&mut s.hide_large_percent)
                                    .range(1.0..=100.0)
                                    .suffix(" % of board"),
                            );
                        });
                        egui::ComboBox::from_label("Matching parts are")
                            .selected_text(s.hidden_mode.label())
                            .show_ui(ui, |ui| {
                                for m in [
                                    HiddenMode::Hidden,
                                    HiddenMode::ShownInactive,
                                    HiddenMode::ShownActive,
                                ] {
                                    ui.selectable_value(&mut s.hidden_mode, m, m.label());
                                }
                            });
                    });
                egui::CollapsingHeader::new("Net tracing")
                    .default_open(false)
                    .show(ui, |ui| {
                        let t = &mut s.trace;
                        egui::Grid::new("trace").num_columns(2).show(ui, |ui| {
                            ui.label("Net lines");
                            egui::ComboBox::from_id_salt("net_lines")
                                .selected_text(t.lines.label())
                                .show_ui(ui, |ui| {
                                    for m in [NetLines::Web, NetLines::Constellation] {
                                        ui.selectable_value(&mut t.lines, m, m.label());
                                    }
                                });
                            ui.end_row();
                            ui.label("Line thickness");
                            ui.add(egui::Slider::new(&mut t.line_width, 0.5..=6.0));
                            ui.end_row();
                            ui.label("Links to follow");
                            ui.add(egui::Slider::new(&mut t.depth, 0..=TraceSettings::MAX_DEPTH));
                            ui.end_row();
                        });
                        ui.label("Parts that count as links:");
                        ui.checkbox(&mut t.fuses, "Fuses (F, PF)");
                        ui.checkbox(&mut t.inductors, "Inductors and ferrite beads (L, FB)");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut t.resistors, "Resistors up to");
                            ui.add(
                                egui::DragValue::new(&mut t.max_ohms)
                                    .range(0.0..=100.0)
                                    .speed(0.05)
                                    .suffix(" Ω"),
                            );
                        });
                        ui.checkbox(&mut t.jumpers, "Jumpers and net ties (JP, XW, SJ)");
                        ui.checkbox(
                            &mut t.butterfly_links,
                            "Butterfly view: join the net's pads across the two halves",
                        );
                        ui.label("Look:");
                        ui.checkbox(&mut t.dashed, "Dashed net lines");
                        ui.add_enabled(t.dashed, egui::Checkbox::new(&mut t.glow, "Glow under the lines (dark themes)"));
                        ui.checkbox(&mut t.pins_match_lines, "Colour the net's pads like its lines");
                        ui.checkbox(&mut t.dim_others, "Fade pads that are not on the selected net");
                    });
                egui::CollapsingHeader::new("Repair jobs")
                    .default_open(false)
                    .show(ui, |ui| {
                        egui::Grid::new("tech").num_columns(2).show(ui, |ui| {
                            ui.label("Technician");
                            ui.text_edit_singleline(&mut s.technician);
                            ui.end_row();
                            ui.label("Email");
                            ui.text_edit_singleline(&mut s.technician_email);
                            ui.end_row();
                        });
                        ui.label(RichText::new("Filled in on new jobs.").small().weak());
                    });
                egui::CollapsingHeader::new("Multimeter")
                    .default_open(false)
                    .show(ui, |ui| {
                        let m = &mut s.meter;
                        ui.label("FreeBV reads the last line of a text file that a meter-logging program keeps writing, for example mmdata.txt.");
                        ui.checkbox(&mut m.enabled, "Read the meter file");
                        ui.horizontal(|ui| {
                            let mut text = m.file.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                            if ui.add(egui::TextEdit::singleline(&mut text).hint_text("path to mmdata.txt").desired_width(220.0)).changed() {
                                m.file = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
                            }
                            if !headless && ui.button("Browse…").clicked() {
                                if let Some(p) = rfd::FileDialog::new().set_title("Meter file").pick_file() {
                                    m.file = Some(p);
                                    m.enabled = true;
                                }
                            }
                        });
                        egui::Grid::new("meter").num_columns(2).show(ui, |ui| {
                            ui.label("Readings that must agree");
                            ui.add(egui::Slider::new(&mut m.window, 1..=20));
                            ui.end_row();
                            ui.label("Record volts as");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut m.quantity, Quantity::Diode, "Diode");
                                ui.radio_value(&mut m.quantity, Quantity::Voltage, "Voltage");
                            });
                            ui.end_row();
                            ui.label("Value labels from (px radius)");
                            ui.add(egui::Slider::new(&mut s.reading_label_px, 3.0..=60.0));
                            ui.end_row();
                        });
                    });
                egui::CollapsingHeader::new("Look")
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Theme");
                            let cur = s.theme();
                            for t in ThemeChoice::ALL {
                                if ui.selectable_label(cur == t, t.label()).clicked() {
                                    s.set_theme(t);
                                }
                            }
                        });
                        if s.board_theme == BoardTheme::Custom {
                            custom_theme_editor(ui, s);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Board photo opacity");
                            ui.add(egui::Slider::new(&mut s.photo_opacity, 0.0..=1.0));
                        });
                        ui.checkbox(&mut s.show_minimap, "Minimap");
                        egui::ComboBox::from_label("Minimap position")
                            .selected_text(s.minimap_place.label())
                            .show_ui(ui, |ui| {
                                for p in MinimapPlace::ALL {
                                    ui.selectable_value(&mut s.minimap_place, p, p.label());
                                }
                            });
                    });
                egui::CollapsingHeader::new("Files")
                    .default_open(false)
                    .show(ui, |ui| files_settings(ui, assoc, running_ws));
                egui::CollapsingHeader::new("Keys")
                    .default_open(false)
                    .show(ui, |ui| keys_editor(ui, &mut s.keys, capture, key_note));
                egui::CollapsingHeader::new("Performance")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Frame cap while animating");
                            ui.add(
                                egui::Slider::new(&mut s.max_fps, 0..=240)
                                    .suffix(" fps")
                                    .custom_formatter(|v, _| {
                                        if v == 0.0 { "none".into() } else { format!("{v:.0}") }
                                    }),
                            );
                        });
                        ui.label(
                            RichText::new("FreeBV only draws when something changes, so an idle window uses no CPU.")
                                .small()
                                .weak(),
                        );
                    });
                egui::CollapsingHeader::new("ASUS FZ key")
                    .default_open(false)
                    .show(ui, |ui| {
                        if s.fz_key.is_some() {
                            ui.label("A key is saved. Encrypted FZ files open with it.");
                            if ui.button("Forget key").clicked() {
                                s.fz_key = None;
                            }
                        } else {
                            ui.label("No key saved. FreeBV asks for one when you open an encrypted FZ file.");
                        }
                    });
                egui::CollapsingHeader::new("XZZ PCB key")
                    .default_open(false)
                    .show(ui, |ui| {
                        if s.xzz_key.is_some() {
                            ui.label("A key is saved. XZZ files open with it.");
                            if ui.button("Forget key").clicked() {
                                s.xzz_key = None;
                            }
                        } else {
                            ui.label("No key saved. FreeBV asks for one when you open an XZZ file.");
                        }
                    });
                egui::CollapsingHeader::new("Updates")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.checkbox(
                            &mut s.updates.check_on_startup,
                            "Check for a newer version on start (once a day)",
                        );
                        ui.checkbox(&mut s.updates.include_prereleases, "Include pre-releases");
                        if let Some(v) = s.updates.skipped.clone() {
                            ui.horizontal(|ui| {
                                ui.label(format!("Skipping {v}."));
                                if ui.small_button("Stop skipping").clicked() {
                                    s.updates.skipped = None;
                                }
                            });
                        }
                    });
                ui.separator();
                if ui.button("Restore defaults").clicked() {
                    // Keep the user's own data: the keys and the schematic
                    // chosen for each board are not preferences.
                    let key = s.fz_key.take();
                    let xzz_key = s.xzz_key.take();
                    let per_board = std::mem::take(&mut s.schematic.per_board);
                    let custom = s.custom_palette.take();
                    let keys = std::mem::take(&mut s.keys);
                    *s = Settings { fz_key: key, xzz_key, custom_palette: custom, keys, ..Settings::default() };
                    s.schematic.per_board = per_board;
                }
            });
        self.show_settings = open;
        if !open {
            self.key_capture = None;
        }
    }

    /// File > Default app for file types…: Settings > Files on its own.
    fn file_types_window(&mut self, ctx: &egui::Context) {
        if !self.assoc.window {
            return;
        }
        let mut open = true;
        let running_ws = self.window_system;
        let assoc = &mut self.assoc;
        egui::Window::new("Default app for file types")
            .open(&mut open)
            .default_width(360.0)
            .collapsible(false)
            .show(ctx, |ui| files_settings(ui, assoc, running_ws));
        self.assoc.window = open;
    }

    fn note_window(&mut self, ctx: &egui::Context) {
        let Some(ed) = self.notes.editor.as_mut() else {
            return;
        };
        let mut open = true;
        let (mut save, mut delete, mut cancel) = (false, false, false);
        // Before the text box sees them: Ctrl+Enter saves, Esc cancels.
        let (ctrl_enter, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let title = match &ed.target {
            Target::Board => "Note on the board".to_string(),
            t => format!(
                "Note on {}",
                crate::notes_ui::target_title(t).to_lowercase()
            ),
        };
        let mut attach = false;
        let mut remove_photo = None;
        let store = self.notes.store.clone();
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .default_width(360.0)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::multiline(&mut ed.text)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY)
                        .hint_text("What you found, measured or replaced. #tags like #reflowed or #replaced make notes easy to find; **bold**, - lists."),
                );
                if ed.focus {
                    r.request_focus();
                    ed.focus = false;
                }
                let tags = freebv_store::proto::extract_tags(&ed.text);
                if !tags.is_empty() {
                    ui.label(
                        RichText::new(tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join("  "))
                            .small()
                            .color(Color32::from_rgb(100, 170, 255)),
                    );
                }
                if !ed.photos.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (i, p) in ed.photos.iter().enumerate() {
                            ui.vertical(|ui| {
                                crate::notes_ui::thumbnails(ui, &mut self.photo_cache, store.as_ref(), std::slice::from_ref(p));
                                if ui.small_button("Remove").clicked() {
                                    remove_photo = Some(i);
                                }
                            });
                        }
                    });
                }
                ui.horizontal(|ui| {
                    save = ui.button("Save").on_hover_text("Ctrl+Enter").clicked();
                    cancel = ui.button("Cancel").clicked();
                    attach = ui
                        .button("Attach photo…")
                        .on_hover_text("A photo from a microscope or camera (JPEG or PNG); dropping image files here works too")
                        .clicked();
                    if ed.id.is_some() {
                        delete = ui.button("Delete").clicked();
                    }
                });
                ui.label(
                    RichText::new("Notes are saved for this board in FreeBV's data folder.")
                        .small()
                        .weak(),
                );
            });
        if let (Some(i), Some(ed)) = (remove_photo, self.notes.editor.as_mut()) {
            ed.photos.remove(i);
        }
        if attach {
            self.actions.push(Action::AttachPhoto);
        }
        let Some(scene) = &self.scene else {
            self.notes.editor = None;
            return;
        };
        if save || ctrl_enter {
            self.notes.commit(scene);
        } else if delete {
            if let Some(id) = self.notes.editor.as_ref().and_then(|e| e.id) {
                self.notes.delete(scene, id);
            }
        } else if cancel || esc || !open {
            self.notes.editor = None;
        }
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_about;
        egui::Window::new("About FreeBV")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading(format!("FreeBV {}", env!("CARGO_PKG_VERSION")));
                ui.label("A free and open source boardview viewer.");
                ui.label("Licensed under the GNU GPL, version 3 or later.");
                ui.hyperlink("https://github.com/MMorokk/FreeBV");
            });
        self.show_about = open;
    }

    fn key_window(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.key_prompt.as_mut() else {
            return;
        };
        match prompt.show(ctx, self.headless) {
            PromptOutcome::Open => {}
            PromptOutcome::Cancel => self.key_prompt = None,
            PromptOutcome::UseKey(key) => self.use_key(key),
        }
    }

    /// Saves `key` and reopens the file the key prompt was for.
    fn use_key(&mut self, key: FileKey) {
        match &key {
            FileKey::Fz(_) => self.settings.fz_key = Some(key.to_text()),
            FileKey::Xzz(_) => self.settings.xzz_key = Some(key.to_text()),
        }
        if let Some(prompt) = self.key_prompt.take() {
            self.open(prompt.path);
        }
    }

    fn crash_window(&mut self, ctx: &egui::Context) {
        let Some(path) = self.crash_report.clone() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new("FreeBV closed unexpectedly")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label("FreeBV crashed the last time it ran. A report was saved:");
                ui.label(RichText::new(path.display().to_string()).small().monospace());
                ui.label(
                    "Attaching it to a bug report helps fix the problem. It holds no board data, only where the program stopped.",
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !self.headless && ui.button("Show the folder").clicked() {
                        if let Some(dir) = path.parent() {
                            let _ = open_in_file_manager(dir);
                        }
                    }
                    if ui.button("Copy the report").clicked() {
                        if let Ok(text) = std::fs::read_to_string(&path) {
                            ctx.copy_text(text);
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.crash_report = None;
        }
    }

    fn error_window(&mut self, ctx: &egui::Context) {
        let Some((path, err)) = self.error.clone() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        egui::Window::new("Could not open the file")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(420.0)
            .show(ctx, |ui| {
                let theme = crate::theme::Theme::of(ui);
                ui.label(RichText::new(&name).heading().strong());
                ui.label(RichText::new(path.display().to_string()).small().weak());
                ui.add_space(6.0);
                ui.label(RichText::new(capitalise(&err)).color(theme.danger));
                ui.add_space(4.0);
                ui.label(error_hint(&path, &err));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Open another file…").clicked() {
                        self.actions.push(Action::OpenDialog);
                        close = true;
                    }
                    if !self.recent.is_empty() && ui.button("Open the last board").clicked() {
                        self.actions.push(Action::Open(self.recent[0].clone()));
                        close = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.error = None;
        }
    }

    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = true;
        let keys = &self.settings.keys;
        let k = |c: Command| (keys.text(ctx, c), c.label());
        let groups: [(&str, Vec<(String, &str)>); 4] = [
            (
                "Files and windows",
                vec![
                    k(Command::Open),
                    k(Command::Search),
                    k(Command::Multisearch),
                    k(Command::Library),
                    k(Command::Jobs),
                    k(Command::Guides),
                    k(Command::Settings),
                    k(Command::Screenshot),
                    (
                        format!("{}  /  ?", keys.text(ctx, Command::Help)),
                        "This list",
                    ),
                ],
            ),
            (
                "View",
                vec![
                    k(Command::Fit),
                    k(Command::ZoomIn),
                    k(Command::ZoomOut),
                    ("Wheel".into(), "Zoom at the pointer"),
                    ("Drag".into(), "Pan (left or right button)"),
                    ("Arrows".into(), "Pan (Shift: faster)"),
                    k(Command::RotateLeft),
                    k(Command::RotateRight),
                    (
                        format!("{}  /  middle click", keys.text(ctx, Command::Flip)),
                        Command::Flip.label(),
                    ),
                    k(Command::FlipVertical),
                    k(Command::Mirror),
                    k(Command::Butterfly),
                    k(Command::Hidden),
                    k(Command::TraceDepth),
                    k(Command::Constellation),
                    k(Command::RecordMeter),
                    k(Command::GuidePrevious),
                    k(Command::GuideNext),
                ],
            ),
            (
                "Selecting",
                vec![
                    ("Click pin".into(), "Select its net"),
                    ("Click part".into(), "Select the part"),
                    ("Ctrl/Shift+click".into(), "Add a part to the selection"),
                    ("Right click".into(), "Find in schematic (Shift: menu)"),
                    k(Command::ClearSelection),
                    ("Up Down Enter".into(), "Pick a search result and jump"),
                ],
            ),
            (
                "Schematic",
                vec![
                    ("Right click a name".into(), "Select it on the board"),
                    ("F3  /  Shift+F3".into(), "Next / previous hit"),
                    ("PgUp  PgDn".into(), "Previous / next page"),
                ],
            ),
        ];
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.columns(2, |cols| {
                    for (i, (title, rows)) in groups.iter().enumerate() {
                        let ui = &mut cols[if i == 0 || i == 3 { 0 } else { 1 }];
                        ui.label(RichText::new(*title).strong());
                        egui::Grid::new(("keys", i))
                            .num_columns(2)
                            .spacing([16.0, 4.0])
                            .show(ui, |ui| {
                                for (k, what) in rows {
                                    ui.label(
                                        RichText::new(k)
                                            .monospace()
                                            .background_color(ui.visuals().code_bg_color),
                                    );
                                    ui.label(*what);
                                    ui.end_row();
                                }
                            });
                        ui.add_space(10.0);
                    }
                });
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.show_shortcuts = false;
        }
    }
}

/// The Keys section of the settings window: every command with its keys.
/// Click a key to remove it, + to add one (the next key pressed).
fn keys_editor(
    ui: &mut egui::Ui,
    keys: &mut crate::keys::KeyMap,
    capture: &mut Option<Command>,
    note: &mut Option<String>,
) {
    ui.label(
        RichText::new("Click a key to remove it. Click + and press a key to add one; Esc cancels.")
            .small()
            .weak(),
    );
    if let Some(n) = note.as_ref() {
        ui.colored_label(ui.visuals().warn_fg_color, n);
    }
    egui::Grid::new("keys-edit")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for cmd in Command::ALL {
                ui.label(cmd.label());
                ui.horizontal_wrapped(|ui| {
                    for b in keys.bindings(cmd) {
                        if ui
                            .small_button(RichText::new(b.text(ui.ctx())).monospace())
                            .on_hover_text("Remove this key")
                            .clicked()
                        {
                            keys.remove(cmd, b);
                            *note = None;
                        }
                    }
                    if *capture == Some(cmd) {
                        ui.label(RichText::new("press a key…").italics());
                    } else if ui.small_button("+").on_hover_text("Add a key").clicked() {
                        *capture = Some(cmd);
                        *note = None;
                    }
                    if !keys.is_default(cmd) && ui.small_button("Reset").clicked() {
                        keys.reset(cmd);
                    }
                });
                ui.end_row();
            }
        });
    if ui.button("Reset all keys").clicked() {
        keys.reset_all();
        *note = None;
    }
}

/// The notes on `target`, each word-wrapped with an Edit button, and an
/// Add note button.
fn notes_block(
    ui: &mut egui::Ui,
    notes: &Notes,
    photos: &mut crate::notes_ui::PhotoCache,
    target: Target,
    acts: &mut Vec<Action>,
) {
    for n in notes.state.notes_on(&target) {
        egui::Frame::group(ui.style())
            .fill(ui.visuals().faint_bg_color)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let job = crate::notes_ui::note_job(&n.text, ui, ui.available_width());
                ui.label(job);
                crate::notes_ui::thumbnails(ui, photos, notes.store.as_ref(), &n.photos);
                if ui.small_button("Edit").clicked() {
                    acts.push(Action::EditNote(n.id));
                }
            });
    }
    if ui
        .small_button(format!("Add note to {}…", target.kind()))
        .clicked()
    {
        acts.push(Action::AddNote(target));
    }
}

/// Colour pickers for the custom board theme.
fn custom_theme_editor(ui: &mut egui::Ui, s: &mut Settings) {
    let pal = s.custom_palette.get_or_insert_with(Palette::dark);
    egui::Grid::new("custom-theme")
        .num_columns(4)
        .show(ui, |ui| {
            let rows: [(&str, &mut Color32); 16] = [
                ("Background", &mut pal.background),
                ("Board", &mut pal.board_fill),
                ("Board outline", &mut pal.board_outline),
                ("Part fill", &mut pal.part_fill),
                ("Part outline", &mut pal.part_outline),
                ("Selected part", &mut pal.part_selected),
                ("Pins", &mut pal.pin),
                ("Ground pins", &mut pal.pin_ground),
                ("Selected net", &mut pal.pin_selected),
                ("Net lines", &mut pal.net_web),
                ("Text", &mut pal.text),
                ("Pin text", &mut pal.pin_text),
                ("Silkscreen", &mut pal.silk),
                ("Vias", &mut pal.via),
                ("Test points", &mut pal.nail),
                ("Readings", &mut pal.reading),
            ];
            for (i, (label, c)) in rows.into_iter().enumerate() {
                ui.color_edit_button_srgba(c);
                ui.label(label);
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.dark, "Dark window");
        ui.label("Start from:");
        for (label, p) in [
            ("Dark", Palette::dark()),
            ("Light", Palette::light()),
            ("Olive", Palette::olive()),
            ("Retro", Palette::retro()),
        ] {
            if ui.small_button(label).clicked() {
                s.custom_palette = Some(p);
            }
        }
    });
}

/// A small square of a net's colour.
fn swatch(ui: &mut egui::Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, color);
}

/// One line about the item under the pointer, for the status bar.
fn hover_summary(scene: &Scene, item: Item) -> String {
    let b = &scene.board;
    let net = |n: Option<NetId>| n.map(|n| b.net(n).name.as_str()).unwrap_or("not connected");
    match item {
        Item::Pin(pin) => {
            let p = b.pin(pin);
            let mut s = format!("{}.{}", b.part(p.part).name, p.number);
            if let Some(name) = p.name.as_ref().filter(|n| **n != p.number) {
                s.push_str(&format!(" ({name})"));
            }
            s.push_str(&format!("  ·  {}", net(p.net)));
            s
        }
        Item::Part(id) => {
            let part = b.part(id);
            match &part.value {
                Some(v) => format!("{}  {}", part.name, v),
                None => part.name.clone(),
            }
        }
        Item::Via(i) => format!("Via  ·  {}", net(b.vias[i].net)),
        Item::Nail(i) => format!(
            "Test point {}  ·  {}",
            b.nails[i].probe,
            net(b.nails[i].net)
        ),
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// What the user can do about a load error.
fn error_hint(path: &Path, err: &str) -> String {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let formats: Vec<&str> = freebv_formats::Format::ALL
        .iter()
        .map(|f| f.name())
        .collect();
    let later = match ext.as_str() {
        "kicad_pcb" => Some("KiCad"),
        "asc" => Some("PADS ASCII"),
        "hyp" => Some("HyperLynx"),
        "epro" => Some("EasyEDA Pro"),
        "tvw" => Some("Tebo TVW"),
        "cad" | "brd" | "bvr" | "bdv" | "fz" => None,
        _ => None,
    };
    if err.starts_with("unrecognised") {
        match later {
            Some(f) => format!(
                "{f} files are not supported yet. FreeBV reads {}.",
                formats.join(", ")
            ),
            None => format!(
                "This does not look like a boardview file FreeBV knows. It reads {}.",
                formats.join(", ")
            ),
        }
    } else if err.starts_with("could not read") {
        "Check that the file still exists and that you can read it.".into()
    } else {
        "The file may be damaged, or written by an exporter FreeBV does not handle yet. \
         If other viewers open it, please report it with the file."
            .into()
    }
}

/// One search result: a coloured kind tag, the name, and a detail.
fn result_row(
    ui: &mut egui::Ui,
    board: &freebv_core::Board,
    h: Hit,
    current: bool,
) -> egui::Response {
    let theme = crate::theme::Theme::of(ui);
    let (tag, color, name, detail) = match h {
        Hit::Part(p) => {
            let part = board.part(p);
            let mut d = Vec::new();
            if let Some(v) = &part.value {
                d.push(v.clone());
            }
            d.push(format!("{} pins", part.pins.len()));
            if part.side == Side::Bottom {
                d.push("bottom".into());
            }
            ("PART", theme.part, part.name.clone(), d.join(" · "))
        }
        Hit::Net(n) => {
            let net = board.net(n);
            (
                "NET",
                theme.net,
                net.name.clone(),
                format!("{} pins", net.pins.len()),
            )
        }
        Hit::Pin(p) => {
            let net = board.pin_net_name(p).unwrap_or("not connected").to_string();
            ("PIN", theme.pin, h.name(board), net)
        }
    };
    let mut job = egui::text::LayoutJob::default();
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    job.append(
        tag,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::monospace(small.size),
            color,
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.append(
        &name,
        8.0,
        egui::TextFormat {
            font_id: body,
            color: ui.visuals().strong_text_color(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.append(
        &detail,
        10.0,
        egui::TextFormat {
            font_id: small,
            color: ui.visuals().weak_text_color(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    ui.add(egui::Button::selectable(current, job).min_size(Vec2::new(ui.available_width(), 0.0)))
}

/// A label that copies its text when clicked.
fn copy_label(ui: &mut egui::Ui, text: &str, acts: &mut Vec<Action>) {
    let r = ui
        .add(egui::Label::new(RichText::new(text).monospace()).sense(Sense::click()))
        .on_hover_text("Click to copy");
    if r.clicked() {
        acts.push(Action::Copy(text.to_string()));
    }
}

/// Short text for a pad shape, sizes in mm.
fn pad_description(shape: &freebv_core::PadShape) -> String {
    use freebv_core::PadShape;
    let mm = |v: f64| v * 0.0254;
    match *shape {
        PadShape::Circle { radius } => format!("round, {:.2} mm", mm(radius * 2.0)),
        PadShape::Rect { width, height, .. } => {
            format!("rectangle, {:.2} x {:.2} mm", mm(width), mm(height))
        }
        PadShape::Oval { width, height, .. } => {
            format!("oval, {:.2} x {:.2} mm", mm(width), mm(height))
        }
        PadShape::Octagon { width, height, .. } => {
            format!("octagon, {:.2} x {:.2} mm", mm(width), mm(height))
        }
        PadShape::Polygon(ref pts) => {
            let r = freebv_core::Rect::from_points(pts.iter().copied());
            match r {
                Some(r) => format!("custom, {:.2} x {:.2} mm", mm(r.width()), mm(r.height())),
                None => "custom".into(),
            }
        }
    }
}

fn item_tooltip(ui: &mut egui::Ui, scene: &Scene, item: Item, notes: &Notes) {
    item_details(ui, scene, item);
    let mut targets: Vec<Target> = crate::notes::target_of(scene, item).into_iter().collect();
    let net = match item {
        Item::Pin(p) => scene.board.pin(p).net,
        _ => None,
    };
    if let Some(n) = net {
        targets.push(Target::net(&scene.board.net(n).name));
    }
    for t in targets {
        for (_, text) in notes.on(&t) {
            ui.separator();
            ui.label(
                RichText::new(format!("Note on {} {}", t.kind(), t.label()))
                    .small()
                    .strong(),
            );
            ui.set_max_width(320.0);
            ui.label(text);
        }
    }
}

fn item_details(ui: &mut egui::Ui, scene: &Scene, item: Item) {
    let b = &scene.board;
    match item {
        Item::Pin(pin) => {
            let p = b.pin(pin);
            let part = b.part(p.part);
            ui.strong(format!("{}.{}", part.name, p.number));
            if let Some(n) = &p.name {
                ui.label(format!("Pin name: {n}"));
            }
            ui.label(format!(
                "Net: {}",
                b.pin_net_name(pin).unwrap_or("not connected")
            ));
            if let Some(net) = p.net {
                let n = b.net(net).pins.len();
                ui.label(if n == 1 {
                    "Only pin on this net".to_string()
                } else {
                    format!("{n} pins on this net")
                });
            }
            if let Some(probe) = p.probe {
                ui.label(format!("Probe: {probe}"));
            }
            if let Some(shape) = &p.shape {
                ui.label(format!("Pad: {}", pad_description(shape)));
            }
            if let Some(d) = p.drill {
                ui.label(format!("Drill: {:.1} mil ({:.2} mm)", d, d * 0.0254));
            }
            if let Some(v) = &part.value {
                ui.label(format!("Part value: {v}"));
            }
        }
        Item::Part(id) => {
            let part = b.part(id);
            ui.strong(&part.name);
            if let Some(v) = &part.value {
                ui.label(v);
            }
            if let Some(p) = &part.package {
                ui.label(format!("Package: {p}"));
            }
            ui.label(format!("{} pins, {:?} side", part.pins.len(), part.side));
        }
        Item::Via(i) => {
            let v = &b.vias[i];
            ui.strong("Via");
            ui.label(format!(
                "Net: {}",
                v.net
                    .map(|id| b.net(id).name.as_str())
                    .unwrap_or("not connected")
            ));
            if let Some(d) = v.drill {
                ui.label(format!("Drill: {:.1} mil ({:.2} mm)", d, d * 0.0254));
            }
        }
        Item::Nail(i) => {
            let n = &b.nails[i];
            ui.strong(format!("Test point {}", n.probe));
            ui.label(format!(
                "Net: {}",
                n.net
                    .map(|id| b.net(id).name.as_str())
                    .unwrap_or("not connected")
            ));
        }
    }
}

fn context_menu(
    ui: &mut egui::Ui,
    scene: &Scene,
    target: Option<Item>,
    has_sch: bool,
    acts: &mut Vec<Action>,
) {
    let b = &scene.board;
    if let Some(a) = target.and_then(|t| schematic_query(scene, t)) {
        let label = match &a {
            Action::FindInSchematic { source, .. } => format!("Find {source} in schematic"),
            _ => String::new(),
        };
        if ui.add_enabled(has_sch, egui::Button::new(label)).clicked() {
            acts.push(a);
            ui.close();
        }
    }
    match target {
        Some(Item::Pin(pin)) => {
            let p = b.pin(pin);
            let name = format!("{}.{}", b.part(p.part).name, p.number);
            ui.label(RichText::new(&name).strong());
            if let Some(net) = p.net {
                if ui
                    .button(format!("Select net {}", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::SelectPin(pin));
                    ui.close();
                }
                if ui.button("Copy net name").clicked() {
                    acts.push(Action::Copy(b.net(net).name.clone()));
                    ui.close();
                }
            }
            if ui.button("Copy pin name").clicked() {
                acts.push(Action::Copy(name.clone()));
                ui.close();
            }
            if ui.button(format!("Add note to pin {name}…")).clicked() {
                acts.push(Action::AddNote(Target::pin(
                    &b.part(p.part).name,
                    &p.number,
                )));
                ui.close();
            }
            if let Some(net) = p.net {
                if ui
                    .button(format!("Add note to net {}…", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::AddNote(Target::net(&b.net(net).name)));
                    ui.close();
                }
            }
            if ui
                .button(format!("Select part {}", b.part(p.part).name))
                .clicked()
            {
                acts.push(Action::SelectPart {
                    part: p.part,
                    add: false,
                });
                ui.close();
            }
            ui.separator();
        }
        Some(Item::Part(part)) => {
            let name = &b.part(part).name;
            ui.label(RichText::new(name).strong());
            if ui.button("Select").clicked() {
                acts.push(Action::SelectPart { part, add: false });
                ui.close();
            }
            if ui.button("Add to selection").clicked() {
                acts.push(Action::SelectPart { part, add: true });
                ui.close();
            }
            if ui.button("Zoom to part").clicked() {
                acts.push(Action::ZoomPart(part));
                ui.close();
            }
            if ui.button("Copy name").clicked() {
                acts.push(Action::Copy(name.clone()));
                ui.close();
            }
            if ui.button(format!("Add note to {name}…")).clicked() {
                acts.push(Action::AddNote(Target::part(name)));
                ui.close();
            }
            if ui
                .button(format!(
                    "Highlight all {} parts",
                    scene.parts[part.index()].prefix
                ))
                .clicked()
            {
                acts.push(Action::PrefixGroup(part));
                ui.close();
            }
            ui.separator();
        }
        Some(Item::Via(i)) => {
            if let Some(net) = b.vias[i].net {
                if ui
                    .button(format!("Select net {}", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::SelectNet(net));
                    ui.close();
                }
                ui.separator();
            }
        }
        Some(Item::Nail(i)) => {
            if let Some(net) = b.nails[i].net {
                if ui
                    .button(format!("Select net {}", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::SelectNet(net));
                    ui.close();
                }
                ui.separator();
            }
        }
        None => {}
    }
    for (label, act) in [
        ("Flip side", Action::FlipSide(None)),
        ("Rotate left", Action::Rotate(1)),
        ("Rotate right", Action::Rotate(-1)),
        ("Fit board", Action::Fit),
        ("Search…", Action::ShowSearch),
        ("Clear selection", Action::ClearSelection),
    ] {
        if ui.button(label).clicked() {
            acts.push(act);
            ui.close();
        }
    }
}

/// Mouse wheel movement (points, up is positive) and pinch zoom factor
/// this frame, for zooming the board.
///
/// egui's `smooth_scroll_delta` spreads each wheel notch over about a
/// tenth of a second, and Ctrl+wheel goes through the same smoothing into
/// `zoom_delta`. On the board that read as zoom lagging behind the wheel,
/// so the wheel events are read directly. `line_px` is egui's
/// `line_scroll_speed`, points per wheel line. Shift+wheel stays unused, as
/// before.
pub(crate) fn wheel_and_pinch(i: &egui::InputState, line_px: f32) -> (f32, f32) {
    let mut scroll = 0.0;
    let mut pinch = 1.0;
    for e in &i.events {
        match e {
            egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
                phase: egui::TouchPhase::Move,
                ..
            } if !modifiers.shift => {
                scroll += match unit {
                    egui::MouseWheelUnit::Point => delta.y,
                    egui::MouseWheelUnit::Line => delta.y * line_px,
                    egui::MouseWheelUnit::Page => delta.y * i.viewport_rect().height(),
                };
            }
            egui::Event::Zoom(f) => pinch *= f,
            _ => {}
        }
    }
    let pinch = i.multi_touch().map_or(pinch, |t| t.zoom_delta);
    (scroll, pinch)
}

/// Draws rows `0..n` of a list with `row`, but only the rows inside the
/// clip rect: the others just take their height. A ground net's pin list
/// is thousands of labels that used to be laid out every frame.
///
/// Every row is assumed to be as tall as the first one.
fn lazy_rows(ui: &mut egui::Ui, n: usize, mut row: impl FnMut(&mut egui::Ui, usize)) {
    if n == 0 {
        return;
    }
    let top = ui.cursor().min.y;
    row(ui, 0);
    let step = (ui.cursor().min.y - top).max(1.0);
    let mut i = 1;
    while i < n {
        let y = ui.cursor().min.y;
        let clip = ui.clip_rect();
        if y + step < clip.min.y {
            let k = (((clip.min.y - y) / step) as usize).clamp(1, n - i);
            ui.add_space(k as f32 * step);
            i += k;
        } else if y > clip.max.y {
            ui.add_space((n - i) as f32 * step);
            break;
        } else {
            row(ui, i);
            i += 1;
        }
    }
}

/// The schematic search for a board item: a part's name, or a pin's, test
/// point's or via's net.
fn schematic_query(scene: &Scene, item: Item) -> Option<Action> {
    let b = &scene.board;
    let (text, source) = match item {
        Item::Part(p) => {
            let n = &b.part(p).name;
            (n.clone(), format!("Part {n}"))
        }
        Item::Pin(pin) => match b.pin(pin).net {
            Some(net) => {
                let n = &b.net(net).name;
                (n.clone(), format!("Net {n}"))
            }
            None => {
                let n = &b.part(b.pin(pin).part).name;
                (n.clone(), format!("Part {n}"))
            }
        },
        Item::Nail(i) => {
            let n = &b.net(b.nails[i].net?).name;
            (n.clone(), format!("Net {n}"))
        }
        Item::Via(i) => {
            let n = &b.net(b.vias[i].net?).name;
            (n.clone(), format!("Net {n}"))
        }
    };
    (!text.is_empty()).then_some(Action::FindInSchematic { text, source })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoardMatch {
    Part(PartId),
    /// The net, and whether only a name variant matched.
    Net(NetId, bool),
}

/// Finds a name from the schematic on the board.
fn find_on_board(board: &freebv_core::Board, name: &str) -> Option<BoardMatch> {
    use freebv_pdf::search::{strip_marks, unescape, variants};
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(i) = board
        .parts
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(name))
    {
        return Some(BoardMatch::Part(PartId(i as u32)));
    }
    let norm = |s: &str| {
        let s = unescape(s);
        let s = strip_marks(&s);
        s.rsplit('/').next().unwrap_or(s).to_uppercase()
    };
    let key = norm(name);
    let nets = &board.nets;
    if let Some(i) = nets
        .iter()
        .position(|n| unescape(&n.name).eq_ignore_ascii_case(name))
        .or_else(|| nets.iter().position(|n| norm(&n.name) == key))
    {
        return Some(BoardMatch::Net(NetId(i as u32), false));
    }
    for v in variants(name) {
        let vk = v.name.to_uppercase();
        let found = nets.iter().position(|n| {
            let nn = norm(&n.name);
            if v.suffixed {
                nn.strip_prefix(&vk)
                    .is_some_and(|r| r.len() > 1 && r.starts_with('_'))
            } else {
                nn == vk
            }
        });
        if let Some(i) = found {
            return Some(BoardMatch::Net(NetId(i as u32), true));
        }
    }
    None
}

/// Settings > Files: make FreeBV the default app, and (Linux) pick the
/// window system.
fn files_settings(ui: &mut egui::Ui, a: &mut AssocUi, running_ws: crate::winsys::WindowSystem) {
    use crate::assoc::{BOARD_TYPES, PDF_TYPE};
    ui.label("Open these files with FreeBV when you double-click them:");
    egui::Grid::new("assoc-types")
        .num_columns(3)
        .show(ui, |ui| {
            for (i, t) in BOARD_TYPES.iter().enumerate() {
                let mut on = a.sel.exts.contains(&t.ext);
                if ui
                    .checkbox(&mut on, format!(".{}", t.ext))
                    .on_hover_text(t.description)
                    .changed()
                {
                    if on {
                        a.sel.exts.push(t.ext);
                    } else {
                        a.sel.exts.retain(|e| *e != t.ext);
                    }
                }
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
    ui.checkbox(&mut a.sel.pdf, format!(".{} (all PDF files)", PDF_TYPE.ext))
        .on_hover_text("PDFs then open in FreeBV instead of your usual PDF viewer");
    ui.horizontal(|ui| {
        if ui
            .button("Set as default")
            .on_hover_text("For your user account only; no admin rights needed")
            .clicked()
        {
            a.result = Some(match crate::assoc::register(&a.sel) {
                Ok(m) => (true, m),
                Err(e) => (false, e),
            });
        }
        if ui
            .button("Remove")
            .on_hover_text("Undo \"Set as default\"")
            .clicked()
        {
            a.result = Some(match crate::assoc::unregister() {
                Ok(m) => (true, m),
                Err(e) => (false, e),
            });
        }
    });
    if let Some((ok, msg)) = &a.result {
        let text = RichText::new(msg.as_str()).small();
        ui.label(if *ok {
            text
        } else {
            text.color(ui.visuals().error_fg_color)
        });
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        ui.add_space(6.0);
        ui.label("Window system (takes effect after a restart):");
        let current = a.window_system.unwrap_or(running_ws);
        let mut pick = current;
        for w in crate::winsys::WindowSystem::ALL {
            ui.radio_value(&mut pick, w, w.label());
        }
        if pick != current {
            a.window_system = Some(pick);
            if let Err(e) = crate::winsys::save(pick) {
                a.result = Some((false, format!("Couldn't save the window system: {e}")));
            }
        }
        if crate::winsys::on_wayland(running_ws) {
            ui.label(
                RichText::new(
                    "On Wayland, files can't be dropped onto the window yet. \
                     X11 (XWayland) supports dropping.",
                )
                .small()
                .weak(),
            );
        }
    }
}

/// Asks for the next frame of an animation, no sooner than `max_fps`
/// allows (0: as soon as the display can).
fn animate(ctx: &egui::Context, max_fps: u32) {
    if max_fps == 0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(1.0 / max_fps as f64));
    }
}

pub(crate) fn open_in_file_manager(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let cmd = "xdg-open";
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ())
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

#[cfg(test)]
#[path = "shots.rs"]
mod shots;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, RawInput};

    fn fixtures() -> Vec<PathBuf> {
        let root = std::env::var_os("FREEBV_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
            });
        let mut out = Vec::new();
        for dir in ["brd", "bvr", "gencad"] {
            if let Ok(rd) = std::fs::read_dir(root.join(dir)) {
                for e in rd.flatten() {
                    let p = e.path();
                    if !p.extension().is_some_and(|x| x == "pdf") {
                        out.push(p);
                    }
                }
            }
        }
        if out.is_empty() {
            eprintln!("skipping: no fixtures under {}", root.display());
        }
        out.sort();
        out
    }

    fn input(events: Vec<Event>, _modifiers: Modifiers) -> RawInput {
        RawInput {
            screen_rect: Some(ScreenRect::from_min_size(
                Pos2::ZERO,
                Vec2::new(1280.0, 800.0),
            )),
            events,
            ..Default::default()
        }
    }

    fn key(k: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn click(at: Pos2, button: PointerButton) -> Vec<Event> {
        vec![
            Event::PointerMoved(at),
            Event::PointerButton {
                pos: at,
                button,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: at,
                button,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ]
    }

    /// A made-up FZ key. It is not the real one.
    fn test_key() -> freebv_formats::FzKey {
        freebv_formats::FzKey(std::array::from_fn(|i| {
            (i as u32 + 7).wrapping_mul(0x0101_0101) ^ 0xa5a5_1234
        }))
    }

    fn encrypted_fz(name: &str) -> PathBuf {
        let content = "A!REFDES!CIC!SNAME!MIRROR!ROTATE!\nS!U1!IC!QFN!NO!0!\nS!C1!C!0402!YES!0!\n\
                       A!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!PIN_X!PIN_Y!TEST_POINT!RADIUS!\n\
                       S!VCC!U1!1!VDD!100!100!!5!\nS!GND!U1!2!GND!200!100!!5!\n\
                       S!VCC!C1!1!1!100!300!!5!\nS!GND!C1!2!2!150!300!!5!\n";
        let mut bytes = freebv_formats::fz::pack(content, "");
        freebv_formats::fz::encrypt(&mut bytes, &test_key());
        let dir = std::env::temp_dir().join(format!("freebv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// Runs frames until the background load finishes.
    fn run_until_loaded(app: &mut FreeBv, ctx: &egui::Context) {
        for _ in 0..500 {
            let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
            if app.loading.is_none() {
                // One more frame so the windows draw.
                let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
                out.textures_delta.clear();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("load did not finish");
    }

    #[test]
    fn encrypted_fz_asks_for_key_then_opens() {
        let path = encrypted_fz("needs-key.fz");
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };

        app.open(path.clone());
        run_until_loaded(&mut app, &ctx);
        assert!(app.scene.is_none());
        assert!(app.error.is_none(), "expected the key prompt, not an error");
        let prompt = app.key_prompt.as_mut().expect("key prompt");
        assert!(!prompt.rejected);

        prompt.set_text(&test_key().to_text());
        let key = prompt.parsed().unwrap();
        app.use_key(key);
        run_until_loaded(&mut app, &ctx);
        assert!(app.key_prompt.is_none());
        let scene = app.scene.as_ref().expect("board opened");
        assert_eq!(scene.board.parts.len(), 2);
        assert!(app.settings.fz_key.is_some());

        // The saved key opens the file directly next time.
        let mut again = FreeBv {
            headless: true,
            settings: app.settings.clone(),
            ..FreeBv::default()
        };
        again.open(path);
        run_until_loaded(&mut again, &ctx);
        assert!(again.scene.is_some() && again.key_prompt.is_none());
    }

    #[test]
    fn wrong_saved_fz_key_is_reported() {
        let path = encrypted_fz("wrong-key.fz");
        let ctx = egui::Context::default();
        let mut wrong = test_key();
        wrong.0[0] ^= 0x10;
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.settings.fz_key = Some(wrong.to_text());
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        assert!(app.key_prompt.as_ref().expect("key prompt").rejected);
        assert!(app.scene.is_none());
    }

    fn xzz_file(name: &str) -> PathBuf {
        let key = freebv_formats::xzz::synth::dummy_key();
        let bytes = freebv_formats::xzz::synth::sample(&key, 0);
        let dir = std::env::temp_dir().join(format!("freebv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn xzz_asks_for_key_then_opens() {
        let path = xzz_file("needs-key.pcb");
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.open(path.clone());
        run_until_loaded(&mut app, &ctx);
        assert!(app.scene.is_none());
        assert!(app.error.is_none(), "expected the key prompt, not an error");
        let prompt = app.key_prompt.as_mut().expect("key prompt");
        assert_eq!(prompt.kind, KeyKind::Xzz);
        assert!(!prompt.rejected);

        // An FZ-shaped key is refused before it is used.
        prompt.set_text(&test_key().to_text());
        assert!(prompt.parsed().is_err());
        let key = freebv_formats::xzz::synth::dummy_key();
        prompt.set_text(&key.to_text());
        let key = prompt.parsed().unwrap();
        app.use_key(key);
        run_until_loaded(&mut app, &ctx);
        assert!(app.key_prompt.is_none());
        let scene = app.scene.as_ref().expect("board opened");
        assert_eq!(scene.board.parts.len(), 3);
        assert!(app.settings.xzz_key.is_some() && app.settings.fz_key.is_none());

        // A wrong saved key is reported as rejected.
        let mut wrong = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        wrong.settings.xzz_key =
            Some(freebv_formats::XzzKey(0x8003_0506_090a_0c00 ^ (3 << 56)).to_text());
        wrong.open(path);
        run_until_loaded(&mut wrong, &ctx);
        assert!(wrong.key_prompt.as_ref().expect("key prompt").rejected);
    }

    /// Drives the whole UI headless over every sample board: selection,
    /// butterfly, flips, rotation, search and the settings window. Checks
    /// that nothing panics and that clicking a (non-ground) pin selects its net.
    #[test]
    fn ui_smoke_test_on_samples() {
        for path in fixtures() {
            let ctx = egui::Context::default();
            let mut app = FreeBv {
                headless: true,
                ..FreeBv::default()
            };
            app.open_now(&path).unwrap_or_else(|e| panic!("{e}"));
            let frame = |app: &mut FreeBv, ev: Vec<Event>, m: Modifiers| {
                let mut out = ctx.run_ui(input(ev, m), |ui| app.show(ui));
                out.textures_delta.clear();
            };
            frame(&mut app, vec![], Modifiers::NONE);
            frame(&mut app, vec![], Modifiers::NONE);

            // Click on the screen position of the first visible pin.
            let scene = app.scene.as_ref().unwrap();
            let (vp, side) = app.main_vp;
            let xf = Xf::new(app.cam, side, vp);
            let target = scene
                .board
                .pins
                .iter()
                .enumerate()
                .find(|(i, p)| {
                    p.side.visible_from(side)
                        && p.net.is_some()
                        && !scene.is_ground(p.net)
                        && !scene.is_nc(p.net)
                        && vp.shrink(5.0).contains(xf.to_screen(p.position))
                        && app.part_active(scene, p.part)
                        && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
                })
                .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position), p.net));
            // Clicking a via (away from any pin) selects its net.
            let scene = app.scene.as_ref().unwrap();
            let via = scene
                .board
                .vias
                .iter()
                .find(|v| {
                    v.net.is_some()
                        && !scene.is_ground(v.net)
                        && !scene.is_nc(v.net)
                        && v.side.visible_from(side)
                        && vp.shrink(5.0).contains(xf.to_screen(v.position))
                        && scene
                            .pin_at(v.position, side, 3.0 / app.cam.scale, |_| true)
                            .is_none()
                        && scene
                            .nail_at(v.position, side, 3.0 / app.cam.scale)
                            .is_none()
                })
                .map(|v| (xf.to_screen(v.position), v.net));
            if let Some((at, net)) = via {
                frame(&mut app, click(at, PointerButton::Primary), Modifiers::NONE);
                frame(&mut app, vec![], Modifiers::NONE);
                assert_eq!(app.sel.net, net, "via on {}", path.display());
            }

            if let Some((_, at, net)) = target {
                frame(&mut app, click(at, PointerButton::Primary), Modifiers::NONE);
                frame(&mut app, vec![], Modifiers::NONE);
                assert_eq!(app.sel.net, net, "{}", path.display());
                assert!(app.sel.pin.is_some());
                // Right click opens the context menu on the same spot.
                frame(
                    &mut app,
                    click(at, PointerButton::Secondary),
                    Modifiers::NONE,
                );
                frame(&mut app, vec![], Modifiers::NONE);
            }

            let cam_before = app.cam;
            for k in [
                Key::Space,
                Key::Comma,
                Key::Period,
                Key::M,
                Key::V,
                Key::H,
                Key::B,
                Key::Plus,
                Key::ArrowLeft,
            ] {
                frame(&mut app, vec![key(k, Modifiers::NONE)], Modifiers::NONE);
            }
            assert!(app.butterfly);
            assert_ne!(app.cam, cam_before);
            // Hover both halves for the ghost cursor, then scroll to zoom.
            frame(
                &mut app,
                vec![Event::PointerMoved(Pos2::new(300.0, 400.0))],
                Modifiers::NONE,
            );
            frame(
                &mut app,
                vec![Event::PointerMoved(Pos2::new(800.0, 400.0))],
                Modifiers::NONE,
            );

            // Search for the first part and pick it with Enter.
            frame(
                &mut app,
                vec![key(Key::F, Modifiers::COMMAND)],
                Modifiers::COMMAND,
            );
            assert!(app.search.open);
            frame(&mut app, vec![], Modifiers::NONE);
            let name = app.scene.as_ref().unwrap().board.parts[0].name.clone();
            frame(&mut app, vec![Event::Text(name.clone())], Modifiers::NONE);
            frame(
                &mut app,
                vec![key(Key::Enter, Modifiers::NONE)],
                Modifiers::NONE,
            );
            frame(&mut app, vec![], Modifiers::NONE);
            assert_eq!(app.search.queries[0], name, "{}", path.display());
            let picked = app
                .sel
                .parts
                .first()
                .map(|&p| app.scene.as_ref().unwrap().board.part(p).name.clone());
            assert_eq!(picked.as_deref(), Some(name.as_str()), "{}", path.display());

            // Multisearch and settings windows.
            app.actions.push(Action::ShowMultisearch);
            app.actions.push(Action::ShowSettings);
            frame(
                &mut app,
                vec![key(Key::Escape, Modifiers::NONE)],
                Modifiers::NONE,
            );
            frame(&mut app, vec![], Modifiers::NONE);
            app.settings.layers.grid = true;
            app.settings.layers.centrelines = true;
            app.settings.layers.origin = true;
            app.settings.minimap_place = MinimapPlace::Floating;
            frame(&mut app, vec![], Modifiers::NONE);
            app.apply(&ctx, Action::ClearSelection);
            assert!(app.sel.net.is_none());
        }
    }

    /// The polish features: F1 sheet, `/` search, jumping to a pin by
    /// typing PART.PIN, opening a recent board from the start page, and no
    /// empty schematic pane taking room from the board.
    #[test]
    fn shortcuts_pin_search_and_start_page() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            recent: vec![path.clone()],
            ..FreeBv::default()
        };
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![key(Key::F1, Modifiers::NONE)]);
        assert!(app.show_shortcuts);
        frame(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!app.show_shortcuts);

        // The start page lists the recent board; open it as its button does.
        app.actions.push(Action::Open(app.recent[0].clone()));
        frame(&mut app, vec![]);
        run_until_loaded(&mut app, &ctx);
        assert!(app.scene.is_some());
        assert_eq!(app.title, "meadow-f7-micro.cad - FreeBV");
        // No PDF is next to this board: the board gets the whole width.
        assert!(app.sch.path.is_none());
        assert!(app.main_vp.0.width() > 900.0, "{:?}", app.main_vp);

        frame(&mut app, vec![key(Key::Slash, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        assert!(app.search.open);
        frame(&mut app, vec![Event::Text("U4.37".into())]);
        frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        let scene = app.scene.as_ref().unwrap();
        let pin = app.sel.pin.expect("pin selected");
        let p = scene.board.pin(pin);
        assert_eq!(scene.board.part(p.part).name, "U4");
        assert_eq!(p.number, "37");
        assert_eq!(app.sel.net, p.net);
    }

    #[test]
    fn remapped_keys() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("hexberry-v-20q100.cad"))
        else {
            return;
        };
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        frame(&mut app, vec![]);

        // The settings window waits for a key: B goes to Mirror and is
        // taken from Butterfly, without doing either.
        app.key_capture = Some(Command::Mirror);
        frame(&mut app, vec![key(Key::B, Modifiers::NONE)]);
        assert_eq!(app.key_capture, None);
        assert!(!app.cam.mirror && !app.butterfly);
        assert!(app.settings.keys.bindings(Command::Butterfly).is_empty());
        assert!(app.key_note.as_deref().unwrap().contains("Butterfly"));
        frame(&mut app, vec![key(Key::B, Modifiers::NONE)]);
        assert!(app.cam.mirror && !app.butterfly);

        // Ctrl+B is a different key: added to Butterfly, it works too.
        let ctrl_b = crate::keys::Binding::new(Modifiers::COMMAND, Key::B);
        app.settings.keys.add(Command::Butterfly, ctrl_b);
        frame(&mut app, vec![key(Key::B, Modifiers::COMMAND)]);
        assert!(app.cam.mirror && app.butterfly);

        // Esc cancels a capture and leaves the keys alone.
        let before = app.settings.keys.clone();
        app.key_capture = Some(Command::Fit);
        frame(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert_eq!(app.key_capture, None);
        assert_eq!(app.settings.keys, before);

        // Butterfly links: every pair ends on a pad of the net on each side.
        let scene = app.scene.as_ref().unwrap();
        let b = &scene.board;
        for n in 0..b.nets.len() {
            let net = NetId(n as u32);
            let pins = &b.net(net).pins;
            let has_top = pins.iter().any(|&p| b.pin(p).side.visible_from(Side::Top));
            let below = pins.iter().filter(|&&p| b.pin(p).side != Side::Top).count();
            let pairs = crate::tracing::butterfly_pairs(b, net);
            if pins.len() <= 400 {
                assert_eq!(
                    pairs.len(),
                    if has_top {
                        below
                    } else {
                        pins.iter()
                            .filter(|&&p| b.pin(p).side == Side::Both)
                            .count()
                    }
                );
            }
        }
    }

    #[test]
    fn trace_keys_follow_links() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("hexberry-v-20q100.cad"))
        else {
            return;
        };
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        let net = app.scene.as_ref().unwrap().board.find_net("3V3").unwrap();
        app.actions.push(Action::SelectNet(net));
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        assert_eq!(app.trace.as_ref().unwrap().trace.nets.len(), 1);

        // T: one link deep reaches the rails behind the inductors.
        frame(&mut app, vec![key(Key::T, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        assert_eq!(app.settings.trace.depth, 1);
        let t = app.trace.as_ref().unwrap();
        assert!(t.trace.nets.len() > 3, "{:?}", t.trace.nets);
        assert_eq!(t.links.len(), t.trace.nets.len() - 1);

        // C: constellation paths visit every pad of each net once.
        frame(&mut app, vec![key(Key::C, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        let scene = app.scene.as_ref().unwrap();
        let t = app.trace.as_ref().unwrap();
        assert_eq!(t.paths.len(), t.trace.nets.len());
        for (n, path) in &t.paths {
            assert_eq!(path.len(), scene.board.net(*n).pins.len());
        }

        // Three more presses wrap back to off.
        for _ in 0..3 {
            frame(&mut app, vec![key(Key::T, Modifiers::NONE)]);
        }
        assert_eq!(app.settings.trace.depth, 0);
    }

    #[test]
    fn notes_and_view_are_saved_per_board() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let data = std::env::temp_dir().join(format!("freebv-notes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let new_app = || FreeBv {
            headless: true,
            notes: Notes {
                store: Some(freebv_store::Store::at(&data)),
                ..Notes::default()
            },
            ..FreeBv::default()
        };

        let mut app = new_app();
        app.open(path.clone());
        run_until_loaded(&mut app, &ctx);
        let scene = app.scene.as_ref().unwrap();
        let u3 = scene.board.find_part("U3").unwrap();
        let pin = scene.board.part(u3).pins[0];
        let pin_number = scene.board.pin(pin).number.clone();

        // Write a note through the editor, as the context menu does.
        app.actions.push(Action::AddNote(Target::part("U3")));
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        assert!(app.notes.editor.is_some());
        frame(&mut app, vec![Event::Text("Reflowed, still no 3V3".into())]);
        frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
        assert!(app.notes.editor.is_none());
        assert_eq!(app.notes.state.live_notes().count(), 1);
        assert!(app.notes.marks.contains(&Item::Part(u3)));
        app.notes
            .state
            .add_note(Target::pin("U3", &pin_number), "0.45 V diode");
        app.notes.save();

        // Rotate and flip, then leave the board.
        app.actions.push(Action::Rotate(1));
        app.actions.push(Action::FlipSide(None));
        frame(&mut app, vec![]);
        let cam = app.cam;
        app.save_board_state();

        let mut app = new_app();
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        frame(&mut app, vec![]);
        let texts: Vec<&str> = app
            .notes
            .state
            .live_notes()
            .map(|n| n.text.as_str())
            .collect();
        assert_eq!(texts.len(), 2);
        assert!(texts.contains(&"Reflowed, still no 3V3"), "{texts:?}");
        assert!(app.notes.marks.contains(&Item::Pin(pin)));
        assert_eq!(app.cam.rotation, cam.rotation);
        assert_eq!(app.cam.side, cam.side);

        // Editing to an empty text deletes the note.
        let first = app
            .notes
            .state
            .live_notes()
            .find(|n| n.text == "Reflowed, still no 3V3")
            .unwrap()
            .id;
        app.actions.push(Action::EditNote(first));
        frame(&mut app, vec![]);
        app.notes.editor.as_mut().unwrap().text.clear();
        frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
        assert_eq!(app.notes.state.live_notes().count(), 1);
        assert!(!app.notes.marks.contains(&Item::Part(u3)));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn device_pack_round_trip() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("freebv-pack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv| {
            let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let new = |dir: &str| FreeBv {
            headless: true,
            notes: Notes {
                store: Some(freebv_store::Store::at(tmp.join(dir))),
                ..Notes::default()
            },
            ..FreeBv::default()
        };

        // Computer A: a device with a note and a reading.
        let mut app = new("a");
        app.open(path.clone());
        run_until_loaded(&mut app, &ctx);
        app.actions.push(Action::CreateDevice);
        frame(&mut app);
        let dev = app.device.device.clone().expect("device made");
        assert_eq!(dev.boardviews().count(), 1);
        assert_eq!(app.notes.state.device, Some(dev.id));
        app.notes
            .state
            .add_note(Target::part("U3"), "swapped #replaced");
        app.notes.state.measure(
            Target::net("/EN_3V3"),
            Quantity::Diode,
            0.55,
            Source::Manual,
        );
        app.notes.save();
        let store = app.notes.store.clone().unwrap();
        let scene = app.scene.as_ref().unwrap();
        let (spec, missing) = crate::device_ui::export_spec(
            &store,
            app.device.device.as_ref(),
            &scene.path,
            &app.notes.state,
            None,
        );
        assert!(missing.is_empty());
        let pack = tmp.join("meadow.fbvpack");
        assert!(matches!(
            crate::device_ui::export_job(spec, pack.clone())(),
            crate::device_ui::TaskResult::Exported(_)
        ));

        // Computer B: dropping the pack imports it and opens the board.
        let mut app = new("b");
        app.open_request(crate::assoc::OpenRequest::from_paths([pack]));
        for _ in 0..400 {
            frame(&mut app);
            if app.device.busy().is_none() && app.loading.is_none() && app.scene.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        run_until_loaded(&mut app, &ctx);
        let scene = app.scene.as_ref().expect("board opened from the pack");
        assert!(scene.path.starts_with(tmp.join("b")));
        assert_eq!(app.device.device.as_ref().map(|d| d.id), Some(dev.id));
        assert!(app.notes.state.has_notes(&Target::part("U3")));
        assert_eq!(
            app.notes.state.latest(&Target::net("/EN_3V3"))[0].value,
            0.55
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn notes_v2_board_pdf_photos() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("freebv-notes2-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let mut app = FreeBv {
            headless: true,
            notes: Notes {
                store: Some(freebv_store::Store::at(tmp.join("data"))),
                ..Notes::default()
            },
            ..FreeBv::default()
        };
        app.open(path);
        run_until_loaded(&mut app, &ctx);

        // A board note with tags and a photo.
        let photo = tmp.join("u3.png");
        image::RgbaImage::from_pixel(40, 30, image::Rgba([200, 30, 30, 255]))
            .save(&photo)
            .unwrap();
        app.actions.push(Action::AddNote(Target::Board));
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        frame(
            &mut app,
            vec![Event::Text("No power. #no-power #reflowed".into())],
        );
        app.attach_photos(&ctx, std::slice::from_ref(&photo));
        assert_eq!(app.notes.editor.as_ref().unwrap().photos.len(), 1);
        frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
        let note = app.notes.state.live_notes().next().unwrap().clone();
        assert_eq!(note.target, Target::Board);
        assert_eq!(note.tags, ["no-power", "reflowed"]);
        assert_eq!(note.photos.len(), 1);
        assert_eq!(app.notes.state.tags()[0].1, 1);

        // A note on a PDF region, drawn in the schematic pane.
        let doc = freebv_store::BlobId::of(b"pretend pdf");
        app.sch.doc_blob = Some(doc);
        let rect = freebv_store::PdfRect::from_fractions([0.1, 0.2], [0.3, 0.4]);
        app.sch_actions(&ctx, vec![SchAction::NoteRegion { page: 4, rect }]);
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        frame(
            &mut app,
            vec![Event::Text("Check R12 value #missing".into())],
        );
        frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
        let pdf_note = app
            .notes
            .state
            .live_notes()
            .find(|n| matches!(n.target, Target::Pdf { .. }))
            .unwrap()
            .clone();
        assert_eq!(pdf_note.target, Target::Pdf { doc, page: 4, rect });
        frame(&mut app, vec![]);
        assert_eq!(app.sch.regions.len(), 1);
        assert_eq!(app.sch.regions[0].1, 4);

        // The notes list filters by tag and words.
        app.notes_list.tag = Some("missing".into());
        assert!(app.notes_list.matches(&pdf_note) && !app.notes_list.matches(&note));
        app.notes_list.tag = None;
        app.notes_list.query = "no power".into();
        assert!(app.notes_list.matches(&note) && !app.notes_list.matches(&pdf_note));

        // The photo travels in a pack.
        let store = app.notes.store.clone().unwrap();
        let scene = app.scene.as_ref().unwrap();
        let (spec, missing) =
            crate::device_ui::export_spec(&store, None, &scene.path, &app.notes.state, None);
        assert!(missing.is_empty(), "{missing:?}");
        assert!(
            spec.files
                .iter()
                .any(|(f, _)| f.kind == freebv_store::FileKind::Photo
                    && f.blob == note.photos[0].blob)
        );

        // Thumbnails decode in the background.
        let p = crate::notes_ui::photo_path(Some(&store), &note.photos[0]).unwrap();
        let mut got = None;
        for _ in 0..200 {
            app.photo_cache.poll(&ctx);
            got = app.photo_cache.get(&ctx, &note.photos[0], &p, 192);
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(got.unwrap().size(), [40, 30]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn reference_sets_colour_and_walks() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv| {
            let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        let net = app.scene.as_ref().unwrap().board.find_net("+3V3").unwrap();
        use crate::notes::ReadingsEdit as E;
        use freebv_store::SetKind;

        // Known-good values first.
        app.actions.push(Action::EditReadings(E::NewSet(
            "Known-good".into(),
            SetKind::Reference,
        )));
        app.actions.push(Action::RecordReading {
            net,
            quantity: Quantity::Diode,
            value: 0.40,
        });
        frame(&mut app);
        let good = app.notes.state.reference_set.expect("reference picked");
        // Then this repair: 30%+ off is bad.
        app.actions.push(Action::EditReadings(E::NewSet(
            "Job 1".into(),
            SetKind::Repair,
        )));
        app.actions.push(Action::RecordReading {
            net,
            quantity: Quantity::Diode,
            value: 0.60,
        });
        frame(&mut app);
        assert_eq!(app.notes.state.reference_set, Some(good));
        let m = app.notes.readings.get(&net).unwrap();
        assert_eq!(m.deviation, Some(freebv_store::Deviation::Bad));
        assert!(m.label.contains("+50%"), "{}", m.label);
        // A different power state does not compare.
        app.actions.push(Action::EditReadings(E::State(Some(
            freebv_store::PowerState::On,
        ))));
        app.actions.push(Action::RecordReading {
            net,
            quantity: Quantity::Voltage,
            value: 3.3,
        });
        frame(&mut app);
        assert_eq!(
            app.notes.readings.get(&net).unwrap().deviation,
            Some(freebv_store::Deviation::Bad)
        );
        // Comparing with nothing clears the colours, and stays that way.
        app.actions.push(Action::EditReadings(E::Reference(None)));
        frame(&mut app);
        assert_eq!(app.notes.readings.get(&net).unwrap().deviation, None);

        // Walk the power rails: each reading moves on to the next net.
        app.actions
            .push(Action::WalkStart(crate::readings_ui::WalkKind::PowerRails));
        frame(&mut app);
        let walk = app.readings_ui.walk.clone().expect("walking");
        assert!(walk.nets.len() >= 2, "{:?}", walk.nets);
        let first = walk.nets[0];
        assert_eq!(app.sel.net, Some(first));
        app.actions.push(Action::RecordReading {
            net: first,
            quantity: Quantity::Diode,
            value: 0.5,
        });
        frame(&mut app);
        assert_eq!(app.readings_ui.walk.as_ref().unwrap().pos, 1);
        assert_eq!(app.sel.net, Some(walk.nets[1]));
        frame(&mut app);
        app.actions.push(Action::WalkStep(-1));
        frame(&mut app);
        assert_eq!(app.sel.net, Some(first));
        app.actions.push(Action::WalkStop);
        frame(&mut app);
        assert!(app.readings_ui.walk.is_none());
    }

    #[test]
    fn readings_from_the_panel_and_the_meter() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("freebv-readings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mm = tmp.join("mmdata.txt");
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut frame = |app: &mut FreeBv, ev: Vec<Event>| {
            t += 0.25;
            let mut inp = input(ev, Modifiers::NONE);
            inp.time = Some(t);
            let mut out = ctx.run_ui(inp, |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let mut app = FreeBv {
            headless: true,
            notes: Notes {
                store: Some(freebv_store::Store::at(tmp.join("data"))),
                ..Notes::default()
            },
            ..FreeBv::default()
        };
        app.settings.meter.enabled = true;
        app.settings.meter.file = Some(mm.clone());
        app.settings.meter.window = 3;
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        let net = app
            .scene
            .as_ref()
            .unwrap()
            .board
            .find_net("/EN_3V3")
            .unwrap();
        app.actions.push(Action::SelectNet(net));
        frame(&mut app, vec![]);

        // Typed in the panel.
        app.actions.push(Action::RecordReading {
            net,
            quantity: Quantity::Resistance,
            value: f64::INFINITY,
        });
        frame(&mut app, vec![]);
        assert_eq!(
            app.notes.readings.get(&net).map(|m| m.label.as_str()),
            Some("R OL")
        );

        // From the meter: unstable readings are refused, stable ones kept.
        for line in ["0.300", "0.451 V", "0.452 V"] {
            std::fs::write(&mm, line).unwrap();
            frame(&mut app, vec![]);
        }
        frame(&mut app, vec![key(Key::R, Modifiers::NONE)]);
        assert_eq!(app.notes.state.records.live_readings().count(), 1);
        std::fs::write(&mm, "0.452 V\n").unwrap();
        frame(&mut app, vec![]);
        frame(&mut app, vec![key(Key::R, Modifiers::NONE)]);
        assert_eq!(app.notes.state.records.live_readings().count(), 2);
        let label = &app.notes.readings.get(&net).unwrap().label;
        assert_eq!(label, "D 452 mV  R OL");

        app.actions.push(Action::ClearReading {
            net,
            quantity: Quantity::Resistance,
        });
        frame(&mut app, vec![]);
        assert_eq!(app.notes.readings.get(&net).unwrap().label, "D 452 mV");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn library_finds_and_opens_a_board() {
        let fx = fixtures();
        let Some(dir) = fx
            .iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
            .and_then(|p| p.parent()?.parent().map(Path::to_path_buf))
        else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("freebv-lib-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.library.index = Some(tmp.join("library.json"));
        frame(&mut app, vec![key(Key::L, Modifiers::COMMAND)]);
        frame(&mut app, vec![]);
        assert!(app.library.open);
        app.library.add_root(dir);
        for _ in 0..500 {
            frame(&mut app, vec![]);
            if !app.library.is_scanning() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            app.library
                .lib
                .count(freebv_store::library::EntryKind::Board)
                >= 5
        );
        assert!(tmp.join("library.json").is_file());

        frame(&mut app, vec![Event::Text("meadow micro".into())]);
        frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        run_until_loaded(&mut app, &ctx);
        assert_eq!(
            app.scene.as_ref().map(|s| s.file_name()),
            Some("meadow-f7-micro.cad".to_string())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn diagnostic_guides() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("freebv-guides-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.guides.dir = Some(tmp.clone());
        app.open(path);
        run_until_loaded(&mut app, &ctx);
        let (n1, n2, part) = {
            let b = &app.scene.as_ref().unwrap().board;
            (
                b.nets[1].name.clone(),
                b.nets[2].name.clone(),
                b.parts[0].name.clone(),
            )
        };

        // Ctrl+G opens the window; an empty folder gets the example guide.
        frame(&mut app, vec![key(Key::G, Modifiers::COMMAND)]);
        assert!(app.guides.open);
        assert!(tmp.join("example.txt").is_file());
        std::fs::write(
            tmp.join("meadow.md"),
            format!("# Meadow checks\nboards: meadow\n\n## One\nnet: {n1}\n\n## Two\nnet: {n2}\n\n## Three\npart: {part}\n"),
        )
        .unwrap();
        std::fs::write(
            tmp.join("other.md"),
            "# Other board\nboards: 820-00165\n## A\n",
        )
        .unwrap();
        app.guides.reload();
        assert_eq!(app.guides.guides.len(), 3);
        let gi = app
            .guides
            .guides
            .iter()
            .position(|g| g.title == "Meadow checks")
            .unwrap();
        assert!(!app
            .guides
            .guides
            .iter()
            .find(|g| g.title == "Other board")
            .unwrap()
            .fits("meadow-f7-micro.cad"));

        // Starting at step one selects its net; ] and [ move along.
        app.guides.current = Some((gi, 0));
        app.actions.push(Action::GuideStep(0));
        frame(&mut app, vec![]);
        let net = |app: &FreeBv| {
            app.sel
                .net
                .map(|n| app.scene.as_ref().unwrap().board.net(n).name.clone())
        };
        assert_eq!(net(&app).as_deref(), Some(n1.as_str()));
        frame(&mut app, vec![key(Key::CloseBracket, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        assert_eq!(app.guides.current, Some((gi, 1)));
        assert_eq!(net(&app).as_deref(), Some(n2.as_str()));
        frame(&mut app, vec![key(Key::CloseBracket, Modifiers::NONE)]);
        frame(&mut app, vec![key(Key::CloseBracket, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        assert_eq!(app.guides.current, Some((gi, 2)), "stops at the last step");
        assert!(!app.sel.parts.is_empty());
        frame(&mut app, vec![key(Key::OpenBracket, Modifiers::NONE)]);
        frame(&mut app, vec![]);
        assert_eq!(app.guides.current, Some((gi, 1)));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn repair_jobs_window() {
        let Some(path) = fixtures()
            .into_iter()
            .find(|p| p.ends_with("meadow-f7-micro.cad"))
        else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("freebv-jobs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let ctx = egui::Context::default();
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.jobs.path = Some(tmp.join("jobs.json"));
        app.settings.technician = "Sam".into();
        app.open(path.clone());
        run_until_loaded(&mut app, &ctx);
        frame(&mut app, vec![key(Key::J, Modifiers::COMMAND)]);
        frame(&mut app, vec![]);
        assert!(app.jobs.open);
        let id = app.jobs.new_job(Some(&path), "Sam", "");
        frame(&mut app, vec![]);
        let job = &app.jobs.jobs.jobs[0];
        assert_eq!(job.id, id);
        assert_eq!(job.title, "meadow-f7-micro");
        assert_eq!(job.technician, "Sam");
        let saved = freebv_store::jobs::Jobs::load(&tmp.join("jobs.json"));
        assert_eq!(saved.jobs.len(), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn auto_rotate_and_flip() {
        use freebv_core::{BoardBuilder, PartSpec, PinSpec};
        let mut b = BoardBuilder::new();
        let p = b.add_part(PartSpec::new("U1", Side::Bottom));
        b.add_pin(p, PinSpec::at(Point::new(0.0, 0.0)).net("A"));
        b.add_pin(p, PinSpec::at(Point::new(10.0, 3000.0)).net("B"));
        let scene = Scene::new(b.finish(), "tall.brd".into(), freebv_formats::Format::Brd);
        let mut app = FreeBv::default();
        app.install(scene, [None, None]);
        assert_eq!(app.cam.rotation, 1);
        assert_eq!(app.cam.side, Side::Bottom);
        assert_eq!(app.recent.len(), 1);
    }

    #[test]
    fn names_from_the_schematic_find_board_items() {
        use freebv_core::{BoardBuilder, PartSpec, PinSpec};
        let mut b = BoardBuilder::new();
        let p = b.add_part(PartSpec::new("R12", Side::Top));
        b.add_pin(p, PinSpec::at(Point::new(0.0, 0.0)).net("/sensors/SDA"));
        b.add_pin(p, PinSpec::at(Point::new(10.0, 0.0)).net("PP3V3_S5"));
        b.add_pin(p, PinSpec::at(Point::new(20.0, 0.0)).net("PP1V8_REG"));
        b.add_pin(p, PinSpec::at(Point::new(30.0, 0.0)).net("MOSI{slash}SDA"));
        let board = b.finish();
        let net = |n: &str| NetId(board.nets.iter().position(|x| x.name == n).unwrap() as u32);
        assert_eq!(
            find_on_board(&board, "r12"),
            Some(BoardMatch::Part(PartId(0)))
        );
        assert_eq!(
            find_on_board(&board, "SDA"),
            Some(BoardMatch::Net(net("/sensors/SDA"), false))
        );
        assert_eq!(
            find_on_board(&board, "PP3V3_S5"),
            Some(BoardMatch::Net(net("PP3V3_S5"), false))
        );
        // Schematic name longer or shorter than the board's.
        assert_eq!(
            find_on_board(&board, "PP3V3_S5_SW"),
            Some(BoardMatch::Net(net("PP3V3_S5"), true))
        );
        assert_eq!(
            find_on_board(&board, "PP1V8"),
            Some(BoardMatch::Net(net("PP1V8_REG"), true))
        );
        assert_eq!(
            find_on_board(&board, "MOSI/SDA"),
            Some(BoardMatch::Net(net("MOSI{slash}SDA"), false))
        );
        assert_eq!(find_on_board(&board, "U99"), None);
        assert_eq!(find_on_board(&board, " "), None);
    }

    /// Opens a sample board with its schematic, searches a part from the
    /// board, right clicks the hit in the PDF and checks the board selection.
    /// Needs pdfium; skips without it unless FREEBV_REQUIRE_PDFIUM is set.
    #[test]
    fn clicking_ground_pin_selects_part_not_net() {
        let root = std::env::var_os("FREEBV_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
            });
        let board = root.join("brd/mlab-ALTIMET02.brd");
        if !board.is_file() {
            eprintln!("skipping: no {}", board.display());
            return;
        }
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        assert!(app.settings.muted_ground, "on by default");
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        app.open_now(&board).unwrap();
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);

        // A clickable on-screen pin, ground or not.
        let find = |app: &FreeBv, ground: bool| {
            let scene = app.scene.as_ref().unwrap();
            let (vp, side) = app.main_vp;
            let xf = Xf::new(app.cam, side, vp);
            scene
                .board
                .pins
                .iter()
                .enumerate()
                .find(|(i, p)| {
                    p.net.is_some()
                        && scene.is_ground(p.net) == ground
                        && !scene.is_nc(p.net)
                        && p.side.visible_from(side)
                        && vp.shrink(5.0).contains(xf.to_screen(p.position))
                        && app.part_active(scene, p.part)
                        && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
                })
                .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position)))
                .expect("pin on screen")
        };

        let (gnd, at) = find(&app, true);
        frame(&mut app, click(at, PointerButton::Primary));
        frame(&mut app, vec![]);
        let part = app.scene.as_ref().unwrap().board.pin(gnd).part;
        assert_eq!(app.sel.net, None, "ground net selected by a click");
        assert_eq!(app.sel.parts, vec![part]);

        // Other pins still select their net. Let the info panel settle first.
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        let (sig, at) = find(&app, false);
        frame(&mut app, click(at, PointerButton::Primary));
        eprintln!(
            "DBG hover={:?} acts={:?}",
            app.hover_board,
            app.actions.len()
        );
        frame(&mut app, vec![]);
        assert_eq!(app.sel.pin, Some(sig));
        assert!(app.sel.net.is_some());

        // Search can still select ground explicitly.
        let gnd_net = app.scene.as_ref().unwrap().board.pin(gnd).net.unwrap();
        app.actions.push(Action::SelectNet(gnd_net));
        frame(&mut app, vec![]);
        assert_eq!(app.sel.net, Some(gnd_net));

        // With the setting off, a ground pin click selects the net again.
        app.settings.muted_ground = false;
        app.actions.push(Action::ClearSelection);
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        let (_, at) = find(&app, true);
        frame(&mut app, click(at, PointerButton::Primary));
        frame(&mut app, vec![]);
        assert_eq!(app.sel.net, Some(gnd_net));
    }

    /// Panning or zooming the schematic stays put: the view must not jump
    /// back to the whole page on later frames.
    #[test]
    fn schematic_view_keeps_pan_and_zoom() {
        let root = std::env::var_os("FREEBV_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
            });
        let board = root.join("brd/mlab-ALTIMET02.brd");
        if !board.is_file() {
            eprintln!("skipping: no {}", board.display());
            return;
        }
        if let Err(e) = freebv_pdf::engine::engine() {
            if std::env::var_os("FREEBV_REQUIRE_PDFIUM").is_some() {
                panic!("{e}");
            }
            eprintln!("skipping: {e}");
            return;
        }
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        app.open_now(&board).unwrap();
        for _ in 0..3000 {
            frame(&mut app, vec![]);
            if app.sch.text().is_some() && app.sch.page_count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        let home = app.sch.view();
        let vp = app.sch.viewport();
        let c = vp.center();

        // Wheel zoom (Ctrl+wheel) in the middle of the page.
        frame(&mut app, vec![Event::PointerMoved(c)]);
        frame(
            &mut app,
            vec![
                Event::PointerMoved(c),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: Vec2::new(0.0, 40.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Modifiers::COMMAND,
                },
            ],
        );
        let zoomed = app.sch.view();
        eprintln!("home {home:?} zoomed {zoomed:?}");
        assert!(zoomed.1 > home.1 * 1.1, "wheel did not zoom");

        // Drag the page.
        let mut ev = vec![Event::PointerButton {
            pos: c,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }];
        frame(&mut app, std::mem::take(&mut ev));
        for i in 1..=10 {
            frame(
                &mut app,
                vec![Event::PointerMoved(
                    c + Vec2::new(10.0 * i as f32, 6.0 * i as f32),
                )],
            );
        }
        frame(
            &mut app,
            vec![Event::PointerButton {
                pos: c + Vec2::new(100.0, 60.0),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let panned = app.sch.view();
        eprintln!("panned {panned:?}");
        assert!(panned.0 != zoomed.0, "drag did not pan");

        // Idle frames, long enough for detail renders to land.
        for _ in 0..200 {
            frame(
                &mut app,
                vec![Event::PointerMoved(c + Vec2::new(100.0, 60.0))],
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let after = app.sch.view();
        eprintln!("after {after:?}");
        assert_eq!(after, panned, "the view moved by itself");
    }

    #[test]
    fn clicking_nc_pin_does_nothing() {
        let root = std::env::var_os("FREEBV_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
            });
        // Has a KiCad style "unconnected-(U3-NC-Pad4)" net.
        let board = root.join("brd/thunderfly-TFRPM01.brd");
        if !board.is_file() {
            eprintln!("skipping: no {}", board.display());
            return;
        }
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        assert!(app.settings.muted_nc, "on by default");
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        app.open_now(&board).unwrap();
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        let find = |app: &FreeBv, nc: bool| {
            let scene = app.scene.as_ref().unwrap();
            let (vp, side) = app.main_vp;
            let xf = Xf::new(app.cam, side, vp);
            scene
                .board
                .pins
                .iter()
                .enumerate()
                .find(|(i, p)| {
                    scene.is_nc(p.net) == nc
                        && !scene.is_ground(p.net)
                        && p.side.visible_from(side)
                        && vp.shrink(5.0).contains(xf.to_screen(p.position))
                        && app.part_active(scene, p.part)
                        && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
                })
                .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position)))
                .expect("pin on screen")
        };
        let (nc, nc_at) = find(&app, true);
        assert!(
            app.scene.as_ref().unwrap().board.pin(nc).net.is_some(),
            "named NC net"
        );

        // Select a signal pin, then click the NC pin: nothing changes.
        let (sig, at) = find(&app, false);
        frame(&mut app, click(at, PointerButton::Primary));
        frame(&mut app, vec![]);
        assert_eq!(app.sel.pin, Some(sig));
        let before = (app.sel.pin, app.sel.net, app.sel.parts.clone());
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        frame(&mut app, click(nc_at, PointerButton::Primary));
        frame(&mut app, vec![]);
        assert_eq!((app.sel.pin, app.sel.net, app.sel.parts.clone()), before);

        // With the setting off, the NC pin is clickable again.
        app.settings.muted_nc = false;
        for _ in 0..5 {
            frame(&mut app, vec![]);
        }
        frame(&mut app, click(nc_at, PointerButton::Primary));
        frame(&mut app, vec![]);
        assert_eq!(app.sel.pin, Some(nc));
    }

    #[test]
    fn schematic_links_both_ways() {
        let root = std::env::var_os("FREEBV_FIXTURES")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
            });
        let board = root.join("brd/mlab-ALTIMET02.brd");
        if !board.is_file() {
            eprintln!("skipping: no {}", board.display());
            return;
        }
        if let Err(e) = freebv_pdf::engine::engine() {
            if std::env::var_os("FREEBV_REQUIRE_PDFIUM").is_some() {
                panic!("{e}");
            }
            eprintln!("skipping: {e}");
            return;
        }
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        let frame = |app: &mut FreeBv, ev: Vec<Event>| {
            let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        app.open_now(&board).unwrap();
        // The schematic named like the board opens by itself.
        for _ in 0..3000 {
            frame(&mut app, vec![]);
            if app.sch.text().is_some() && app.sch.page_count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let sch = app.sch.path.clone().expect("schematic opened");
        assert!(sch
            .to_string_lossy()
            .ends_with("mlab-ALTIMET02-schematic.pdf"));
        assert!(app.sch.text().is_some(), "text extraction did not finish");

        // Board to schematic, as the info panel button does.
        app.actions.push(Action::FindInSchematic {
            text: "R2".into(),
            source: "Part R2".into(),
        });
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        assert!(!app.sch.hits.is_empty(), "R2 not found in the schematic");
        assert_eq!(app.sch.hits[0].text, "R2");

        // Schematic to board: right click the hit.
        let at = app.sch.current_hit_screen().expect("hit on screen");
        frame(&mut app, click(at, PointerButton::Secondary));
        frame(&mut app, vec![]);
        let scene = app.scene.as_ref().unwrap();
        let names: Vec<&str> = app
            .sel
            .parts
            .iter()
            .map(|&p| scene.board.part(p).name.as_str())
            .collect();
        assert_eq!(names, ["R2"]);

        // Right click on the board searches the schematic.
        app.sch.hits.clear();
        let (vp, side) = app.main_vp;
        let xf = Xf::new(app.cam, side, vp);
        let gnd = scene
            .board
            .pins
            .iter()
            .enumerate()
            .find(|(i, p)| {
                p.net.is_some_and(|n| scene.board.net(n).name == "GND")
                    && p.side.visible_from(side)
                    && vp.shrink(5.0).contains(xf.to_screen(p.position))
                    && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
            })
            .map(|(_, p)| xf.to_screen(p.position));
        if let Some(at) = gnd {
            frame(&mut app, click(at, PointerButton::Secondary));
            frame(&mut app, vec![]);
            assert!(
                !app.sch.hits.is_empty(),
                "GND not found from a board right click"
            );
            assert!(app
                .sch
                .hits
                .iter()
                .all(|h| h.text.eq_ignore_ascii_case("GND")));
        }

        // Paging, hit stepping, every dock position and the pop-out window.
        frame(&mut app, vec![key(Key::F3, Modifiers::NONE)]);
        frame(&mut app, vec![key(Key::PageDown, Modifiers::NONE)]);
        for d in Dock::ALL {
            app.settings.schematic.dock = d;
            frame(&mut app, vec![]);
        }
        app.settings.schematic.popped_out = true;
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        app.settings.schematic.popped_out = false;
        app.settings.schematic.invert = true;
        app.settings.schematic.hit_style = crate::settings::HitStyle::Outline;
        app.actions.push(Action::ShowPartFind);
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        assert!(app.sch.part_find.open);
        assert!(!app.sch.part_find.folder.is_empty());
    }

    /// PDFs open on their own without a board, stay open when a board is
    /// opened after them, and pair with a board given at the same time.
    #[test]
    fn standalone_pdf_and_pairs() {
        let fx = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/brd");
        let pdf = fx.join("mlab-ALTIMET02-schematic.pdf");
        let other = fx.join("thunderfly-TFRPM01.brd");
        let board = fx.join("mlab-ALTIMET02.brd");
        if !pdf.is_file() || !other.is_file() {
            eprintln!("skipping: no fixtures");
            return;
        }
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.settings.schematic.auto_load = false;
        let frame = |app: &mut FreeBv| {
            let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        let wait_board = |app: &mut FreeBv| {
            for _ in 0..2000 {
                frame(app);
                if app.loading.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            frame(app);
        };

        // A PDF alone fills the window and goes in the recent list.
        app.open_any(pdf.clone());
        frame(&mut app);
        assert_eq!(app.sch.path.as_ref(), Some(&pdf));
        assert!(app.pdf_alone());
        assert!(app.sch.standalone);
        assert_eq!(app.title, "mlab-ALTIMET02-schematic.pdf - FreeBV");
        assert_eq!(app.recent.first(), Some(&pdf));

        // A board opened afterwards: the PDF stays, docked beside it, and
        // is not remembered as that board's schematic.
        app.open_any(other.clone());
        wait_board(&mut app);
        assert!(app.scene.is_some());
        assert_eq!(app.sch.path.as_ref(), Some(&pdf));
        assert!(!app.pdf_alone());
        assert!(!app.sch.standalone);
        assert!(app.settings.schematic.per_board.is_empty());

        // Close it, then open a board and a PDF together: they pair up.
        app.actions.push(Action::CloseSchematic);
        frame(&mut app);
        assert!(app.sch.path.is_none());
        app.open_request(crate::assoc::OpenRequest::from_paths([
            pdf.clone(),
            board.clone(),
        ]));
        wait_board(&mut app);
        assert_eq!(app.scene.as_ref().map(|s| &s.path), Some(&board));
        assert_eq!(app.sch.path.as_ref(), Some(&pdf));
        assert_eq!(
            app.settings
                .schematic
                .per_board
                .get(&board.to_string_lossy().into_owned()),
            Some(&pdf)
        );

        // A PDF opened while a board is open becomes its schematic.
        app.open_any(other.clone());
        wait_board(&mut app);
        app.open_any(pdf.clone());
        frame(&mut app);
        assert_eq!(app.sch.path.as_ref(), Some(&pdf));
        assert!(app
            .settings
            .schematic
            .per_board
            .contains_key(&other.to_string_lossy().into_owned()));
    }
}
