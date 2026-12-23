//! User preferences, saved between runs by eframe's storage.

use serde::{Deserialize, Serialize};

use crate::scene::HideRules;

/// What to do with parts the hide heuristics match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HiddenMode {
    /// Not drawn at all.
    #[default]
    Hidden,
    /// Drawn faded and ignored by the mouse.
    ShownInactive,
    /// Drawn and clickable like any other part.
    ShownActive,
}

impl HiddenMode {
    pub fn next(self) -> HiddenMode {
        match self {
            HiddenMode::Hidden => HiddenMode::ShownInactive,
            HiddenMode::ShownInactive => HiddenMode::ShownActive,
            HiddenMode::ShownActive => HiddenMode::Hidden,
        }
    }

    pub const ALL: [HiddenMode; 3] = [
        HiddenMode::Hidden,
        HiddenMode::ShownInactive,
        HiddenMode::ShownActive,
    ];

    /// One word for the toolbar's pop-up button.
    pub fn short(self) -> &'static str {
        match self {
            HiddenMode::Hidden => "Hide",
            HiddenMode::ShownInactive => "Dim",
            HiddenMode::ShownActive => "Show",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HiddenMode::Hidden => "Hidden parts: Hide",
            HiddenMode::ShownInactive => "Hidden parts: Dim",
            HiddenMode::ShownActive => "Hidden parts: Show",
        }
    }

    /// What the choice does, for tooltips and the pop-up's items.
    pub fn hint(self) -> &'static str {
        match self {
            HiddenMode::Hidden => "Not drawn at all",
            HiddenMode::ShownInactive => "Drawn faded; clicks go to what is under them",
            HiddenMode::ShownActive => "Drawn and clickable like any other part",
        }
    }
}

/// Light or dark windows. `System` follows the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    /// Whether windows are dark, given what the system asks for (`None`:
    /// it doesn't say, and FreeBV's dark look is used).
    pub fn is_dark(self, system: Option<egui::Theme>) -> bool {
        match self {
            Appearance::System => system != Some(egui::Theme::Light),
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }
}

/// Named sets of layers for the Layers menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerPreset {
    /// The defaults: what a repair needs, without clutter.
    Repair,
    Everything,
    /// Outlines, pins and part names only.
    Minimal,
}

impl LayerPreset {
    pub const ALL: [LayerPreset; 3] = [
        LayerPreset::Repair,
        LayerPreset::Everything,
        LayerPreset::Minimal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LayerPreset::Repair => "Repair (default)",
            LayerPreset::Everything => "Everything",
            LayerPreset::Minimal => "Minimal",
        }
    }

    pub fn layers(self) -> Layers {
        match self {
            LayerPreset::Repair => Layers::default(),
            LayerPreset::Everything => Layers::all(true),
            LayerPreset::Minimal => Layers {
                board_outline: true,
                part_outline: true,
                pins: true,
                pin_fill: true,
                part_names: true,
                test_points: true,
                pad_shapes: true,
                ..Layers::all(false)
            },
        }
    }

    /// The preset these layers are exactly, if any ("Custom" otherwise).
    pub fn matching(l: &Layers) -> Option<LayerPreset> {
        LayerPreset::ALL.into_iter().find(|p| p.layers() == *l)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlipAnchor {
    Pointer,
    ViewCentre,
}

/// What scrolling (a mouse wheel or two fingers on a trackpad) does on the
/// board and the schematic. A pinch always zooms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScrollGesture {
    /// A trackpad pans and a mouse wheel zooms.
    #[default]
    Automatic,
    /// Both zoom, as a mouse wheel does.
    AlwaysZoom,
    /// Both pan, as a trackpad does.
    AlwaysPan,
}

impl ScrollGesture {
    pub const ALL: [ScrollGesture; 3] = [
        ScrollGesture::Automatic,
        ScrollGesture::AlwaysZoom,
        ScrollGesture::AlwaysPan,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScrollGesture::Automatic => "Automatic",
            ScrollGesture::AlwaysZoom => "Always zoom",
            ScrollGesture::AlwaysPan => "Always pan",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ScrollGesture::Automatic => {
                "Two fingers on a trackpad pan, a mouse wheel zooms. Pinch, or scroll \
                 with the command key held, to zoom on a trackpad."
            }
            ScrollGesture::AlwaysZoom => "A trackpad zooms too, like a mouse wheel.",
            ScrollGesture::AlwaysPan => {
                "A mouse wheel pans too (Shift: sideways). Pinch, or scroll with the \
                 command key held, to zoom."
            }
        }
    }

    /// Whether a scroll event moves the view like a trackpad does (pans),
    /// rather than like a mouse wheel.
    pub fn pans(self, source: egui::MouseWheelSource, unit: egui::MouseWheelUnit) -> bool {
        use egui::{MouseWheelSource as S, MouseWheelUnit as U};
        match self {
            ScrollGesture::AlwaysZoom => false,
            ScrollGesture::AlwaysPan => true,
            ScrollGesture::Automatic => match source {
                S::Trackpad | S::Momentum => true,
                S::Wheel => false,
                // The platform doesn't say: precise deltas come from
                // trackpads, whole lines from wheels.
                _ => unit == U::Point,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MinimapPlace {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Floating,
}

impl MinimapPlace {
    pub const ALL: [MinimapPlace; 5] = [
        MinimapPlace::TopLeft,
        MinimapPlace::TopRight,
        MinimapPlace::BottomLeft,
        MinimapPlace::BottomRight,
        MinimapPlace::Floating,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MinimapPlace::TopLeft => "Top left",
            MinimapPlace::TopRight => "Top right",
            MinimapPlace::BottomLeft => "Bottom left",
            MinimapPlace::BottomRight => "Bottom right",
            MinimapPlace::Floating => "Floating window",
        }
    }
}

/// Every drawable layer, each with its own toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layers {
    pub board_fill: bool,
    pub board_outline: bool,
    pub part_fill: bool,
    pub part_outline: bool,
    /// Outline generated around the pads, drawn even when the file has its
    /// own part outline.
    pub part_hull: bool,
    pub pins: bool,
    pub pin_fill: bool,
    pub part_names: bool,
    pub pin_numbers: bool,
    pub pin_names: bool,
    pub net_names: bool,
    pub part_values: bool,
    pub pin1_marker: bool,
    pub test_points: bool,
    /// Draw pads with their shape from the file (rectangles, ovals,
    /// octagons, polygons) instead of circles.
    pub pad_shapes: bool,
    /// Drill holes of through-hole pins and vias.
    pub drills: bool,
    pub vias: bool,
    /// Copper tracks of the side being viewed, when the file has them.
    pub tracks: bool,
    /// Tracks on inner layers too, fainter.
    pub inner_tracks: bool,
    /// Copper pours of the side being viewed, when the file has them.
    pub pours: bool,
    pub silkscreen: bool,
    /// Silkscreen texts other than reference designators (values).
    pub silk_values: bool,
    pub grid: bool,
    pub centrelines: bool,
    pub origin: bool,
    pub side_label: bool,
    pub ghost_cursor: bool,
    pub net_web: bool,
    pub photo: bool,
    /// Measured values on pins, and a ring on every pin whose net has one.
    pub readings: bool,
    /// Diode-mode values that came in the board file (XZZ), next to
    /// their pins. Draws nothing on boards without them.
    pub diode_values: bool,
    /// A small key to the pin colours in a corner of the board.
    pub legend: bool,
}

impl Layers {
    /// Every layer on, or every layer off.
    pub fn all(on: bool) -> Layers {
        Layers {
            board_fill: on,
            board_outline: on,
            part_fill: on,
            part_outline: on,
            part_hull: on,
            pins: on,
            pin_fill: on,
            part_names: on,
            pin_numbers: on,
            pin_names: on,
            net_names: on,
            part_values: on,
            pin1_marker: on,
            test_points: on,
            pad_shapes: on,
            drills: on,
            vias: on,
            tracks: on,
            inner_tracks: on,
            pours: on,
            silkscreen: on,
            silk_values: on,
            grid: on,
            centrelines: on,
            origin: on,
            side_label: on,
            ghost_cursor: on,
            net_web: on,
            photo: on,
            readings: on,
            diode_values: on,
            legend: on,
        }
    }
}

impl Layers {
    /// Buried vias show with the inner tracks they join.
    pub fn buried_vias(&self) -> bool {
        self.tracks && self.inner_tracks
    }
}

impl Default for Layers {
    fn default() -> Self {
        Layers {
            board_fill: true,
            board_outline: true,
            part_fill: true,
            part_outline: true,
            part_hull: false,
            pins: true,
            pin_fill: true,
            part_names: true,
            pin_numbers: true,
            pin_names: false,
            net_names: true,
            part_values: false,
            pin1_marker: true,
            test_points: true,
            pad_shapes: true,
            drills: true,
            vias: true,
            tracks: false,
            inner_tracks: false,
            pours: false,
            silkscreen: true,
            silk_values: false,
            grid: false,
            centrelines: false,
            origin: false,
            // The toolbar's Top | Bottom | Both control says the side; the
            // halves of the butterfly view are labelled either way.
            side_label: false,
            ghost_cursor: true,
            net_web: true,
            photo: true,
            readings: true,
            diode_values: true,
            legend: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Light or dark windows, or as the system says.
    pub appearance: Appearance,
    /// Whether the window is dark right now: [`Settings::appearance`]
    /// worked out against the system's setting each frame. Not saved.
    #[serde(skip)]
    pub dark: bool,
    /// `dark` as older versions saved it; [`Settings::migrate`] turns it
    /// into an [`Appearance`].
    #[serde(rename = "dark", default, skip_serializing)]
    pub legacy_dark: Option<bool>,
    /// Small text labels under the toolbar's icons.
    pub toolbar_labels: bool,
    /// Size of the window's text and controls (egui zoom), 0.9 to 1.5.
    pub text_scale: f32,
    pub layers: Layers,
    /// Zoom factor for one wheel notch and for the small zoom keys.
    pub zoom_step: f64,
    /// Zoom factor for the large zoom keys (Shift).
    pub zoom_step_large: f64,
    /// Keyboard pan step as a fraction of the viewport.
    pub pan_step: f32,
    /// Multiplier on the pan step while Shift is held.
    pub pan_shift_multiplier: f32,
    pub flip_anchor: FlipAnchor,
    /// What scrolling does on the board and the schematic.
    pub scroll_gesture: ScrollGesture,
    /// Steady highlights instead of blinks, and messages that go away
    /// without fading. Older settings kept this in `schematic` only; see
    /// [`Settings::migrate`].
    pub reduce_motion: bool,
    pub tooltip_delay: f32,
    /// Pin labels appear once a pin is this many pixels in radius.
    pub pin_label_px: f32,
    /// Net names appear once a pin is this many pixels in radius.
    pub net_label_px: f32,
    /// Pin label size: 1.0 fills the pad, bigger may spill over it.
    pub pin_text_scale: f32,
    pub auto_rotate: bool,
    pub auto_flip: bool,
    pub hide_mechanical: bool,
    pub hide_unconnected: bool,
    pub hide_ground: bool,
    /// Parts the file or their value marks not fitted (DNP).
    pub hide_not_fitted: bool,
    /// Draw ground pins gray and don't select the ground net when one is
    /// clicked on the board (it would light up half the board). Search and
    /// the schematic can still select it.
    pub muted_ground: bool,
    /// Draw not connected pins (no net, `NC`, `NC_*`, ...) blue and ignore
    /// clicks on them.
    pub muted_nc: bool,
    pub hide_large: bool,
    /// Size limit, as a percentage of the board's bounding box.
    pub hide_large_percent: f64,
    pub hidden_mode: HiddenMode,
    pub show_minimap: bool,
    pub minimap_place: MinimapPlace,
    pub minimap_collapsed: bool,
    pub photo_opacity: f32,
    pub search_zoom: bool,
    pub show_info_panel: bool,
    /// ASUS FZ decryption key the user supplied, as text. FreeBV ships none.
    pub fz_key: Option<String>,
    /// ASUS CAE decryption key the user supplied, as text. FreeBV ships none.
    pub cae_key: Option<String>,
    /// XZZ PCB DES key the user supplied, as text. FreeBV ships none.
    pub xzz_key: Option<String>,
    pub schematic: SchematicSettings,
    pub trace: TraceSettings,
    pub updates: crate::update::UpdateSettings,
    pub meter: MeterSettings,
    /// Value labels appear once a pin is this many pixels in radius.
    pub reading_label_px: f32,
    /// Readings within this many percent of the reference are good;
    /// within `reading_off_pct` somewhat off; beyond, far off.
    pub reading_good_pct: f64,
    pub reading_off_pct: f64,
    /// Board colours. `Classic` follows the dark / light setting.
    pub board_theme: BoardTheme,
    /// The user's own board colours, used by [`BoardTheme::Custom`].
    pub custom_palette: Option<crate::render::Palette>,
    /// Filled in on new repair jobs.
    pub technician: String,
    pub technician_email: String,
    /// Keyboard shortcuts the user changed.
    pub keys: crate::keys::KeyMap,
    /// Frame cap while something animates (0: no cap). FreeBV draws
    /// nothing while idle either way.
    pub max_fps: u32,
    /// Installed plugins and what they may do (see `crate::plugins`).
    pub plugins: PluginSettings,
}

/// Plugin state kept in the settings file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginSettings {
    /// Allows unsigned plugins from a local folder (shown with a banner).
    pub developer_mode: bool,
    /// By plugin id.
    pub installed: std::collections::BTreeMap<String, PluginEntry>,
    /// Registry index URLs, the official one first.
    pub registries: Vec<String>,
}

impl Default for PluginSettings {
    fn default() -> Self {
        PluginSettings {
            developer_mode: false,
            installed: Default::default(),
            registries: vec![freebv_plugin_host::registry::OFFICIAL.to_owned()],
        }
    }
}

/// One installed plugin.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginEntry {
    pub version: String,
    pub enabled: bool,
    /// Permissions the user granted, as written in the manifest
    /// (`board.read`, `ui.panel`, `net:<host>`, ...).
    pub granted: Vec<String>,
    /// Update on its own when a new version asks for no new permissions.
    pub auto_update: bool,
    /// Where it came from: a registry name, or a local folder in
    /// developer mode.
    pub source: String,
    /// Pinned signing key (minisign public key), from the first install.
    pub key: String,
}

/// Board colour schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BoardTheme {
    #[default]
    Classic,
    Olive,
    Retro,
    /// Gruvbox colours for the board and the windows; follows the dark /
    /// light setting like `Classic`.
    Gruvbox,
    Custom,
}

impl BoardTheme {
    /// The window colours that go with these board colours.
    pub fn flavor(self) -> crate::theme::Flavor {
        match self {
            BoardTheme::Gruvbox => crate::theme::Flavor::Gruvbox,
            _ => crate::theme::Flavor::Classic,
        }
    }
}

/// The themes offered in menus: each sets the board colours and whether
/// the window is dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeChoice {
    /// Classic colours, light or dark as the system is.
    System,
    Dark,
    Light,
    Olive,
    Retro,
    GruvboxDark,
    GruvboxLight,
    Custom,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 8] = [
        ThemeChoice::System,
        ThemeChoice::Dark,
        ThemeChoice::Light,
        ThemeChoice::Olive,
        ThemeChoice::Retro,
        ThemeChoice::GruvboxDark,
        ThemeChoice::GruvboxLight,
        ThemeChoice::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => "Follow appearance",
            ThemeChoice::Dark => "Dark",
            ThemeChoice::Light => "Light",
            ThemeChoice::Olive => "Olive",
            ThemeChoice::Retro => "Retro",
            ThemeChoice::GruvboxDark => "Gruvbox dark",
            ThemeChoice::GruvboxLight => "Gruvbox light",
            ThemeChoice::Custom => "Custom",
        }
    }
}

impl Settings {
    pub fn theme(&self) -> ThemeChoice {
        match (self.board_theme, self.appearance) {
            (BoardTheme::Classic, Appearance::System) => ThemeChoice::System,
            (BoardTheme::Classic, Appearance::Dark) => ThemeChoice::Dark,
            (BoardTheme::Classic, Appearance::Light) => ThemeChoice::Light,
            (BoardTheme::Olive, _) => ThemeChoice::Olive,
            (BoardTheme::Retro, _) => ThemeChoice::Retro,
            (BoardTheme::Gruvbox, _) if self.dark => ThemeChoice::GruvboxDark,
            (BoardTheme::Gruvbox, _) => ThemeChoice::GruvboxLight,
            (BoardTheme::Custom, _) => ThemeChoice::Custom,
        }
    }

    /// Sets the appearance and what `dark` follows from it (`system`: the
    /// system's choice, as egui reports it).
    pub fn set_appearance(&mut self, a: Appearance, system: Option<egui::Theme>) {
        self.appearance = a;
        self.dark = a.is_dark(system);
    }

    pub fn set_theme(&mut self, t: ThemeChoice) {
        match t {
            ThemeChoice::System => {
                self.board_theme = BoardTheme::Classic;
                self.appearance = Appearance::System;
            }
            ThemeChoice::Dark | ThemeChoice::Light => {
                self.board_theme = BoardTheme::Classic;
                let a = if t == ThemeChoice::Dark {
                    Appearance::Dark
                } else {
                    Appearance::Light
                };
                self.set_appearance(a, None);
            }
            ThemeChoice::Olive => {
                self.board_theme = BoardTheme::Olive;
                self.set_appearance(Appearance::Dark, None);
            }
            ThemeChoice::Retro => {
                self.board_theme = BoardTheme::Retro;
                self.set_appearance(Appearance::Dark, None);
            }
            ThemeChoice::GruvboxDark | ThemeChoice::GruvboxLight => {
                self.board_theme = BoardTheme::Gruvbox;
                let a = if t == ThemeChoice::GruvboxDark {
                    Appearance::Dark
                } else {
                    Appearance::Light
                };
                self.set_appearance(a, None);
            }
            ThemeChoice::Custom => {
                // Start from what is on screen now.
                if self.custom_palette.is_none() {
                    self.custom_palette = Some(crate::render::Palette::for_settings(self));
                }
                self.board_theme = BoardTheme::Custom;
            }
        }
    }
}

/// Multimeter link preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeterSettings {
    pub enabled: bool,
    /// The text file a meter-logging program writes readings to.
    pub file: Option<std::path::PathBuf>,
    /// Readings averaged; this many in a row must agree to be stable.
    pub window: usize,
    /// What a volt reading is recorded as (diode mode or voltage).
    pub quantity: freebv_store::Quantity,
}

impl Default for MeterSettings {
    fn default() -> Self {
        MeterSettings {
            enabled: false,
            file: None,
            window: 5,
            quantity: freebv_store::Quantity::Diode,
        }
    }
}

/// How the pads of a selected net are joined on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetLines {
    /// Each pad joined to a near neighbour: the shortest tree through all
    /// pads, like a spider web.
    Tree,
    /// A line from the clicked pad to every other pad.
    Web,
    /// One short path through every pad.
    Constellation,
}

impl NetLines {
    pub const ALL: [NetLines; 3] = [NetLines::Tree, NetLines::Constellation, NetLines::Web];

    pub fn label(self) -> &'static str {
        match self {
            NetLines::Tree => "Spider web (pad to nearest pad)",
            NetLines::Web => "Star (clicked pad to every pad)",
            NetLines::Constellation => "Constellation (one path through all pads)",
        }
    }
}

/// Net tracing preferences (Mycelium depth, line style, link parts).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraceSettings {
    /// Stored under a new name so saved settings from before the spider
    /// web existed start with it.
    #[serde(rename = "net_lines")]
    pub lines: NetLines,
    /// Line thickness in points.
    pub line_width: f32,
    /// Link hops to follow from the selected net (0 to 3).
    pub depth: u8,
    pub fuses: bool,
    pub inductors: bool,
    pub resistors: bool,
    /// Resistors up to this many ohms count as links.
    pub max_ohms: f64,
    pub jumpers: bool,
    /// In butterfly view, join the selected net's pads across the two
    /// halves.
    pub butterfly_links: bool,
    /// Draw net lines dashed, with a soft glow on dark themes.
    pub dashed: bool,
    /// Soft underlay below dashed lines (dark themes only).
    pub glow: bool,
    /// Pads of the selected net take the net line colour.
    pub pins_match_lines: bool,
    /// Fade pads that are not on the selected or traced nets.
    pub dim_others: bool,
    /// Light up the copper tracks of the selected and traced nets, on
    /// every layer, even with the track layer off.
    pub lit_tracks: bool,
    /// Colour net lines and lit tracks by what the net's name suggests:
    /// power rails, clocks and resets each get their own colour.
    pub kind_colors: bool,
}

impl Default for TraceSettings {
    fn default() -> Self {
        let r = freebv_core::trace::LinkRules::default();
        TraceSettings {
            lines: NetLines::Tree,
            line_width: 1.2,
            depth: 0,
            fuses: r.fuses,
            inductors: r.inductors,
            resistors: r.resistors,
            max_ohms: r.max_ohms,
            jumpers: r.jumpers,
            butterfly_links: true,
            dashed: true,
            glow: true,
            pins_match_lines: true,
            dim_others: true,
            lit_tracks: true,
            kind_colors: true,
        }
    }
}

impl TraceSettings {
    pub const MAX_DEPTH: u8 = 3;

    pub fn rules(&self) -> freebv_core::trace::LinkRules {
        freebv_core::trace::LinkRules {
            fuses: self.fuses,
            inductors: self.inductors,
            resistors: self.resistors,
            max_ohms: self.max_ohms,
            jumpers: self.jumpers,
        }
    }
}

/// Where the schematic pane sits in the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dock {
    Right,
    Left,
    Bottom,
}

impl Dock {
    pub const ALL: [Dock; 3] = [Dock::Right, Dock::Left, Dock::Bottom];

    pub fn label(self) -> &'static str {
        match self {
            Dock::Right => "Right",
            Dock::Left => "Left",
            Dock::Bottom => "Bottom",
        }
    }
}

/// How search hits are marked on the schematic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HitStyle {
    Filled,
    Outline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SchematicSettings {
    /// Show the pane (docked or popped out).
    pub show: bool,
    pub dock: Dock,
    /// In its own window instead of docked.
    pub popped_out: bool,
    /// Share of the window the docked pane takes (0.4 = 60/40 split).
    pub split: f32,
    pub hit_style: HitStyle,
    /// Swap black and white, for a dark schematic.
    pub invert: bool,
    pub antialias: bool,
    /// The wheel zooms (true) or scrolls the page (false). Ctrl swaps.
    pub wheel_zooms: bool,
    /// Zoom factor for one wheel notch.
    pub zoom_rate: f32,
    /// Zoom in on a hit when jumping to it.
    pub zoom_to_hit: bool,
    pub match_mode: freebv_pdf::MatchMode,
    pub case_sensitive: bool,
    /// Try trimmed and extended names when the exact name is missing.
    pub variants: bool,
    /// Open a PDF named like the board when the board opens.
    pub auto_load: bool,
    /// Alt+click (Option+click on a Mac) on a part or pin searches the
    /// schematic. Right click always opens the menu, whose first item does
    /// the same. Was `right_click_search`, when right click searched.
    #[serde(alias = "right_click_search")]
    pub option_click_search: bool,
    /// Mark a picked name with a steady highlight instead of a blink. Kept
    /// equal to [`Settings::reduce_motion`], which older settings lacked.
    pub reduce_motion: bool,
    /// Schematic chosen for each board, by board path.
    pub per_board: std::collections::BTreeMap<String, std::path::PathBuf>,
}

impl Default for SchematicSettings {
    fn default() -> Self {
        SchematicSettings {
            show: true,
            dock: Dock::Right,
            popped_out: false,
            split: 0.4,
            hit_style: HitStyle::Filled,
            invert: false,
            antialias: true,
            wheel_zooms: true,
            zoom_rate: 1.2,
            zoom_to_hit: true,
            match_mode: freebv_pdf::MatchMode::Whole,
            case_sensitive: false,
            variants: true,
            auto_load: true,
            option_click_search: true,
            reduce_motion: false,
            per_board: Default::default(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            appearance: Appearance::System,
            dark: true,
            legacy_dark: None,
            toolbar_labels: true,
            text_scale: 1.0,
            layers: Layers::default(),
            zoom_step: 1.2,
            zoom_step_large: 2.0,
            pan_step: 0.1,
            pan_shift_multiplier: 4.0,
            flip_anchor: FlipAnchor::Pointer,
            scroll_gesture: ScrollGesture::Automatic,
            reduce_motion: false,
            tooltip_delay: 0.4,
            pin_label_px: 9.0,
            net_label_px: 30.0,
            pin_text_scale: 1.0,
            auto_rotate: true,
            auto_flip: true,
            hide_mechanical: true,
            hide_unconnected: false,
            hide_ground: false,
            hide_not_fitted: false,
            muted_ground: true,
            muted_nc: true,
            hide_large: true,
            hide_large_percent: 25.0,
            hidden_mode: HiddenMode::ShownInactive,
            show_minimap: true,
            minimap_place: MinimapPlace::BottomRight,
            minimap_collapsed: false,
            photo_opacity: 0.6,
            search_zoom: true,
            show_info_panel: true,
            fz_key: None,
            cae_key: None,
            xzz_key: None,
            schematic: SchematicSettings::default(),
            trace: TraceSettings::default(),
            updates: Default::default(),
            meter: MeterSettings::default(),
            reading_label_px: 15.0,
            reading_good_pct: 10.0,
            reading_off_pct: 30.0,
            board_theme: BoardTheme::Classic,
            custom_palette: None,
            technician: String::new(),
            technician_email: String::new(),
            keys: crate::keys::KeyMap::default(),
            max_fps: 60,
            plugins: PluginSettings::default(),
        }
    }
}

/// The range Settings > Appearance > Text size offers.
pub const TEXT_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.9..=1.5;

/// A text size inside [`TEXT_SCALE_RANGE`] (1.0 for nonsense).
pub fn clamp_text_scale(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(*TEXT_SCALE_RANGE.start(), *TEXT_SCALE_RANGE.end())
    } else {
        1.0
    }
}

impl Settings {
    /// Brings settings saved by an older version up to date.
    pub fn migrate(&mut self) {
        // Reduce Motion lived in the schematic's options only.
        if self.schematic.reduce_motion {
            self.reduce_motion = true;
        }
        self.schematic.reduce_motion = self.reduce_motion;
        // Older versions saved `dark: bool` and had no System choice: keep
        // the look the user had picked.
        if let Some(dark) = self.legacy_dark.take() {
            let a = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            self.set_appearance(a, None);
        }
        self.text_scale = clamp_text_scale(self.text_scale);
    }

    /// Keeps the schematic's copy of Reduce Motion equal to the general
    /// one. `before` is the general setting at the start of the frame:
    /// whichever copy changed since wins.
    pub fn sync_reduce_motion(&mut self, before: bool) {
        if self.reduce_motion != before {
            self.schematic.reduce_motion = self.reduce_motion;
        } else {
            self.reduce_motion = self.schematic.reduce_motion;
        }
    }

    /// The reading tolerance as fractions, the far-off limit never below
    /// the good one.
    pub fn reading_tolerance(&self) -> freebv_store::Tolerance {
        let good = self.reading_good_pct.clamp(0.0, 1000.0) / 100.0;
        freebv_store::Tolerance {
            good,
            off: (self.reading_off_pct.clamp(0.0, 1000.0) / 100.0).max(good),
        }
    }

    pub fn hide_rules(&self) -> HideRules {
        HideRules {
            mechanical: self.hide_mechanical,
            all_unconnected: self.hide_unconnected,
            all_ground: self.hide_ground,
            not_fitted: self.hide_not_fitted,
            too_large: self.hide_large,
            max_area_fraction: self.hide_large_percent / 100.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Palette;

    #[test]
    fn plugin_table_round_trips() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.plugins, PluginSettings::default());
        let mut s = Settings::default();
        s.plugins.installed.insert(
            "probe".into(),
            PluginEntry {
                version: "1.0.0".into(),
                enabled: true,
                granted: vec!["board.read".into()],
                ..Default::default()
            },
        );
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.plugins, s.plugins);
    }

    #[test]
    fn older_settings_carry_over() {
        // Right click search became Option-click search.
        let old: Settings =
            serde_json::from_str(r#"{"schematic":{"right_click_search":false}}"#).unwrap();
        assert!(!old.schematic.option_click_search);
        assert!(Settings::default().schematic.option_click_search);
        assert_eq!(old.scroll_gesture, ScrollGesture::Automatic);
        // Reduce Motion moved from the schematic to the general settings.
        let mut old: Settings =
            serde_json::from_str(r#"{"schematic":{"reduce_motion":true}}"#).unwrap();
        old.migrate();
        assert!(old.reduce_motion && old.schematic.reduce_motion);
        // Turned off from Settings > Look, the schematic follows.
        old.reduce_motion = false;
        old.sync_reduce_motion(true);
        assert!(!old.schematic.reduce_motion);
        // Turned on from the schematic's options, the general one follows.
        old.schematic.reduce_motion = true;
        old.sync_reduce_motion(false);
        assert!(old.reduce_motion);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(back, old);
    }

    #[test]
    fn scroll_gesture_sorts_trackpads_from_wheels() {
        use egui::{MouseWheelSource as S, MouseWheelUnit as U};
        let a = ScrollGesture::Automatic;
        assert!(a.pans(S::Trackpad, U::Point));
        assert!(a.pans(S::Momentum, U::Point));
        assert!(!a.pans(S::Wheel, U::Line));
        assert!(a.pans(S::Unknown, U::Point));
        assert!(!a.pans(S::Unknown, U::Line));
        assert!(!ScrollGesture::AlwaysZoom.pans(S::Trackpad, U::Point));
        assert!(ScrollGesture::AlwaysPan.pans(S::Wheel, U::Line));
    }

    #[test]
    fn dark_setting_becomes_appearance() {
        // New installs follow the system.
        let mut new: Settings = serde_json::from_str("{}").unwrap();
        new.migrate();
        assert_eq!(new.appearance, Appearance::System);
        assert_eq!(Settings::default().appearance, Appearance::System);
        // Files from before Appearance keep the look the user picked.
        for (json, want, dark) in [
            (r#"{"dark":true}"#, Appearance::Dark, true),
            (r#"{"dark":false}"#, Appearance::Light, false),
        ] {
            let mut old: Settings = serde_json::from_str(json).unwrap();
            old.migrate();
            assert_eq!(old.appearance, want, "{json}");
            assert_eq!(old.dark, dark, "{json}");
            // Saved again, the old key is gone and the choice stays.
            let text = serde_json::to_string(&old).unwrap();
            assert!(!text.contains("\"dark\""), "{text}");
            let mut back: Settings = serde_json::from_str(&text).unwrap();
            back.migrate();
            assert_eq!(back.appearance, want);
        }
        // System follows what the system says; no answer means dark.
        assert!(Appearance::System.is_dark(None));
        assert!(Appearance::System.is_dark(Some(egui::Theme::Dark)));
        assert!(!Appearance::System.is_dark(Some(egui::Theme::Light)));
        assert!(Appearance::Dark.is_dark(Some(egui::Theme::Light)));
        // A text size from a hand-edited file is brought into range.
        let mut big: Settings = serde_json::from_str(r#"{"text_scale":9.0}"#).unwrap();
        big.migrate();
        assert_eq!(big.text_scale, 1.5);
    }

    #[test]
    fn layer_presets() {
        let mut l = Layers::default();
        assert_eq!(LayerPreset::matching(&l), Some(LayerPreset::Repair));
        for p in LayerPreset::ALL {
            assert_eq!(LayerPreset::matching(&p.layers()), Some(p));
        }
        let all = LayerPreset::Everything.layers();
        assert!(all.grid && all.origin && all.side_label && all.legend);
        let min = LayerPreset::Minimal.layers();
        assert!(min.pins && min.part_names && min.board_outline);
        assert!(!min.net_names && !min.silkscreen && !min.legend);
        // Change one flag and it is Custom.
        l.grid = !l.grid;
        assert_eq!(LayerPreset::matching(&l), None);
        // Older files without the legend flag get it from the defaults.
        let old: Layers = serde_json::from_str(r#"{"grid":true}"#).unwrap();
        assert!(old.grid && old.legend);
    }

    #[test]
    fn themes() {
        let mut s = Settings {
            appearance: Appearance::Dark,
            ..Settings::default()
        };
        assert_eq!(s.theme(), ThemeChoice::Dark);
        s.set_theme(ThemeChoice::System);
        assert_eq!(s.appearance, Appearance::System);
        for t in ThemeChoice::ALL {
            s.set_theme(t);
            assert_eq!(s.theme(), t);
        }
        s.set_theme(ThemeChoice::Light);
        assert!(!s.dark);
        assert_eq!(Palette::for_settings(&s), Palette::light());
        s.set_theme(ThemeChoice::Retro);
        assert!(s.dark);
        assert_eq!(Palette::for_settings(&s).background, egui::Color32::BLACK);
        s.set_theme(ThemeChoice::GruvboxLight);
        assert!(!s.dark);
        assert_eq!(Palette::for_settings(&s), Palette::gruvbox_light());
        s.set_theme(ThemeChoice::GruvboxDark);
        assert!(s.dark);
        assert_eq!(Palette::for_settings(&s), Palette::gruvbox_dark());
        assert_eq!(s.board_theme.flavor(), crate::theme::Flavor::Gruvbox);
        // Custom keeps the colours it was first given.
        let mut pal = Palette::olive();
        pal.pin = egui::Color32::from_rgb(1, 2, 3);
        s.custom_palette = Some(pal);
        s.set_theme(ThemeChoice::Custom);
        assert_eq!(
            Palette::for_settings(&s).pin,
            egui::Color32::from_rgb(1, 2, 3)
        );
    }
}
