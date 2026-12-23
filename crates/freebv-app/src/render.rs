//! Drawing the board with egui's painter.

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Align2, Color32, FontId, Painter, Pos2, Shape, Stroke, StrokeKind, TextureHandle};
use freebv_core::{NetId, NetKind, PartId, PinId, Point, Side, SilkKind};

use crate::camera::Xf;
use crate::netlines::{other_side_marker, DashBatch, DashStyle};
use crate::scene::{PadGeom, Scene, NAIL_RADIUS};
use crate::settings::{HiddenMode, NetLines, Settings};
use crate::tracing::TraceView;

/// Something on the board the mouse can point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    Pin(PinId),
    Part(PartId),
    Nail(usize),
    Via(usize),
}

/// Colours for one theme.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Palette {
    pub background: Color32,
    pub board_fill: Color32,
    pub board_outline: Color32,
    pub part_fill: Color32,
    pub part_outline: Color32,
    pub part_selected: Color32,
    pub part_highlight: Color32,
    pub part_hull: Color32,
    pub pin: Color32,
    pub pin_ground: Color32,
    /// Not connected pins (no net, or an `NC_*` net).
    pub pin_nc: Color32,
    /// Pins with no net when NC coloring is off.
    pub pin_unconnected: Color32,
    pub pin_selected: Color32,
    pub pin_hover: Color32,
    pub pin1: Color32,
    pub text: Color32,
    pub pin_text: Color32,
    pub net_web: Color32,
    /// Net lines and lit tracks of power rails, clocks and resets, when
    /// colouring by net kind is on. Unset like the reading colours below.
    #[serde(default = "unset_color")]
    pub net_power: Color32,
    #[serde(default = "unset_color")]
    pub net_clock: Color32,
    #[serde(default = "unset_color")]
    pub net_reset: Color32,
    pub note: Color32,
    pub reading: Color32,
    /// Diode values that came in the board file, drawn by their pins.
    /// Unset like the reading colours below.
    #[serde(default = "unset_color")]
    pub diode: Color32,
    /// Readings against a reference set: within 10%, 10 to 30% off, and
    /// beyond. Unset (transparent, as in custom palettes saved before
    /// these existed) means the built-in colours for a dark or light
    /// background.
    #[serde(default = "unset_color")]
    pub reading_good: Color32,
    #[serde(default = "unset_color")]
    pub reading_off: Color32,
    #[serde(default = "unset_color")]
    pub reading_bad: Color32,
    /// Things AI help points at (marks and walkthrough steps). Unset
    /// like the reading colours above.
    #[serde(default = "unset_color")]
    pub marker: Color32,
    pub nail: Color32,
    /// Copper tracks of the side being viewed. Unset like the reading
    /// colours above.
    #[serde(default = "unset_color")]
    pub track: Color32,
    pub via: Color32,
    pub drill: Color32,
    pub silk: Color32,
    pub grid_minor: Color32,
    pub grid_major: Color32,
    pub axis: Color32,
    pub inactive_alpha: f32,
}

impl Default for Palette {
    fn default() -> Self {
        Palette::dark()
    }
}

impl Palette {
    pub fn dark() -> Palette {
        Palette {
            background: Color32::from_rgb(18, 20, 24),
            board_fill: Color32::from_rgb(22, 44, 32),
            board_outline: Color32::from_rgb(200, 200, 120),
            part_fill: Color32::from_rgba_unmultiplied(70, 80, 95, 110),
            part_outline: Color32::from_rgb(150, 160, 175),
            part_selected: Color32::from_rgb(255, 170, 40),
            part_highlight: Color32::from_rgb(90, 180, 255),
            part_hull: Color32::from_rgb(110, 110, 160),
            // Signal pins warm orange, ground grey, not connected blue (the
            // FlexBV habit): orange against grey and blue still reads for
            // colour-blind users, unlike red against green.
            pin: Color32::from_rgb(226, 128, 52),
            pin_ground: Color32::from_rgb(150, 150, 155),
            pin_nc: Color32::from_rgb(55, 95, 215),
            pin_unconnected: Color32::from_rgb(105, 105, 110),
            pin_selected: Color32::from_rgb(255, 235, 60),
            pin_hover: Color32::WHITE,
            pin1: Color32::from_rgb(240, 240, 240),
            text: Color32::from_rgb(230, 230, 230),
            pin_text: Color32::from_rgb(15, 15, 15),
            net_web: Color32::from_rgba_unmultiplied(40, 215, 255, 235),
            note: Color32::from_rgb(255, 196, 64),
            reading: Color32::from_rgb(80, 220, 200),
            // Light green: apart from the teal of the user's own readings.
            diode: Color32::from_rgb(170, 230, 110),
            reading_good: Color32::from_rgb(60, 207, 127),
            reading_off: Color32::from_rgb(240, 165, 48),
            reading_bad: Color32::from_rgb(255, 92, 117),
            // Magenta: unlike the amber selection and the cyan net.
            marker: Color32::from_rgb(240, 90, 230),
            // Violet: apart from the cyan of a selected net, and a diamond.
            nail: Color32::from_rgb(186, 150, 255),
            track: Color32::from_rgb(54, 96, 70),
            net_power: Color32::from_rgb(255, 190, 60),
            net_clock: Color32::from_rgb(190, 140, 255),
            net_reset: Color32::from_rgb(255, 160, 130),
            via: Color32::from_rgb(170, 140, 70),
            drill: Color32::from_rgb(10, 10, 12),
            silk: Color32::from_rgba_unmultiplied(235, 235, 225, 200),
            grid_minor: Color32::from_rgba_unmultiplied(255, 255, 255, 14),
            grid_major: Color32::from_rgba_unmultiplied(255, 255, 255, 36),
            axis: Color32::from_rgba_unmultiplied(120, 200, 255, 120),
            inactive_alpha: 0.25,
        }
    }

    pub fn light() -> Palette {
        Palette {
            background: Color32::from_rgb(236, 236, 232),
            board_fill: Color32::from_rgb(196, 222, 196),
            board_outline: Color32::from_rgb(70, 90, 40),
            part_fill: Color32::from_rgba_unmultiplied(255, 255, 255, 150),
            part_outline: Color32::from_rgb(60, 60, 70),
            part_selected: Color32::from_rgb(220, 110, 0),
            part_highlight: Color32::from_rgb(20, 110, 220),
            part_hull: Color32::from_rgb(90, 90, 150),
            pin: Color32::from_rgb(196, 92, 18),
            pin_ground: Color32::from_rgb(105, 105, 105),
            pin_nc: Color32::from_rgb(40, 80, 205),
            pin_unconnected: Color32::from_rgb(150, 150, 150),
            pin_selected: Color32::from_rgb(235, 180, 0),
            pin_hover: Color32::BLACK,
            pin1: Color32::from_rgb(20, 20, 20),
            text: Color32::from_rgb(20, 20, 20),
            pin_text: Color32::WHITE,
            net_web: Color32::from_rgba_unmultiplied(0, 125, 165, 235),
            note: Color32::from_rgb(230, 150, 0),
            reading: Color32::from_rgb(0, 140, 130),
            diode: Color32::from_rgb(60, 130, 20),
            reading_good: Color32::from_rgb(10, 138, 74),
            reading_off: Color32::from_rgb(184, 110, 0),
            reading_bad: Color32::from_rgb(200, 30, 58),
            marker: Color32::from_rgb(176, 20, 170),
            nail: Color32::from_rgb(124, 72, 200),
            track: Color32::from_rgb(150, 192, 152),
            net_power: Color32::from_rgb(190, 110, 0),
            net_clock: Color32::from_rgb(120, 60, 200),
            net_reset: Color32::from_rgb(205, 85, 55),
            via: Color32::from_rgb(150, 115, 30),
            drill: Color32::from_rgb(250, 250, 250),
            silk: Color32::from_rgba_unmultiplied(30, 30, 40, 200),
            grid_minor: Color32::from_rgba_unmultiplied(0, 0, 0, 16),
            grid_major: Color32::from_rgba_unmultiplied(0, 0, 0, 40),
            axis: Color32::from_rgba_unmultiplied(0, 90, 200, 120),
            inactive_alpha: 0.3,
        }
    }

    /// Olive drab board on a warm dark background, like an old military
    /// PCB.
    pub fn olive() -> Palette {
        Palette {
            background: Color32::from_rgb(24, 24, 18),
            board_fill: Color32::from_rgb(58, 64, 34),
            board_outline: Color32::from_rgb(214, 200, 140),
            part_fill: Color32::from_rgba_unmultiplied(40, 42, 28, 150),
            part_outline: Color32::from_rgb(190, 184, 150),
            part_hull: Color32::from_rgb(150, 140, 100),
            pin: Color32::from_rgb(214, 160, 70),
            pin_ground: Color32::from_rgb(120, 122, 100),
            pin_nc: Color32::from_rgb(90, 92, 80),
            silk: Color32::from_rgba_unmultiplied(240, 232, 200, 200),
            track: Color32::from_rgb(96, 104, 56),
            via: Color32::from_rgb(160, 130, 70),
            ..Palette::dark()
        }
    }

    /// Black screen, bright outlines and pads: the look of the early
    /// boardview viewers.
    pub fn retro() -> Palette {
        Palette {
            background: Color32::BLACK,
            board_fill: Color32::BLACK,
            board_outline: Color32::from_rgb(0, 220, 0),
            part_fill: Color32::TRANSPARENT,
            part_outline: Color32::from_rgb(200, 200, 200),
            part_hull: Color32::from_rgb(120, 120, 120),
            pin: Color32::from_rgb(0, 160, 255),
            pin_ground: Color32::from_rgb(90, 90, 90),
            pin_nc: Color32::from_rgb(70, 70, 70),
            pin_selected: Color32::from_rgb(255, 255, 0),
            // Pins are already blue here: keep the net lines yellow.
            net_web: Color32::from_rgba_unmultiplied(255, 255, 0, 220),
            text: Color32::WHITE,
            pin_text: Color32::BLACK,
            silk: Color32::from_rgba_unmultiplied(200, 200, 200, 160),
            track: Color32::from_rgb(0, 72, 96),
            via: Color32::from_rgb(120, 120, 0),
            grid_minor: Color32::from_rgba_unmultiplied(0, 255, 0, 18),
            grid_major: Color32::from_rgba_unmultiplied(0, 255, 0, 40),
            ..Palette::dark()
        }
    }

    /// Gruvbox (github.com/morhetz/gruvbox) on its hard dark background:
    /// bright colours, ground pins in its gray, not connected in its blue.
    pub fn gruvbox_dark() -> Palette {
        use crate::theme::gruvbox::*;
        let a = |c: Color32, al: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), al);
        Palette {
            background: BG0_H,
            // Aqua and green mixed into the background, for the board and
            // its copper.
            board_fill: Color32::from_rgb(43, 55, 46),
            board_outline: GREEN,
            part_fill: a(BG2, 120),
            part_outline: FG4,
            part_selected: YELLOW,
            part_highlight: BLUE,
            part_hull: BG4,
            pin: ORANGE,
            pin_ground: GRAY,
            pin_nc: BLUE_N,
            pin_unconnected: BG4,
            pin_selected: YELLOW,
            pin_hover: FG0,
            pin1: FG1,
            text: FG1,
            pin_text: BG0_H,
            net_web: a(AQUA, 235),
            net_power: YELLOW,
            net_clock: PURPLE,
            net_reset: RED,
            note: YELLOW_N,
            reading: BLUE,
            diode: GREEN,
            reading_good: GREEN,
            reading_off: ORANGE,
            reading_bad: RED,
            marker: PURPLE,
            nail: PURPLE_N,
            track: Color32::from_rgb(66, 68, 31),
            via: YELLOW_F,
            drill: BG0_H,
            silk: a(FG2, 200),
            grid_minor: a(FG1, 14),
            grid_major: a(FG1, 36),
            axis: a(BLUE, 120),
            inactive_alpha: 0.25,
        }
    }

    /// Gruvbox light: faded colours on its cream background.
    pub fn gruvbox_light() -> Palette {
        use crate::theme::gruvbox::*;
        let a = |c: Color32, al: u8| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), al);
        Palette {
            background: L_BG0,
            board_fill: Color32::from_rgb(223, 223, 182),
            board_outline: GREEN_F,
            part_fill: a(L_BG0_H, 150),
            part_outline: L_FG1,
            part_selected: ORANGE_F,
            part_highlight: BLUE_N,
            part_hull: L_FG4,
            pin: ORANGE_N,
            pin_ground: GRAY,
            pin_nc: BLUE_F,
            pin_unconnected: L_BG4,
            pin_selected: YELLOW_N,
            pin_hover: L_FG0,
            pin1: L_FG0,
            text: L_FG0,
            pin_text: L_BG0,
            // Aqua, so a selected net stands apart from blue NC pins.
            net_web: a(AQUA_F, 235),
            net_power: YELLOW_F,
            net_clock: PURPLE_F,
            net_reset: RED_F,
            note: YELLOW_F,
            reading: BLUE_N,
            diode: GREEN_F,
            reading_good: GREEN_F,
            reading_off: ORANGE_F,
            reading_bad: RED_F,
            marker: PURPLE_F,
            nail: PURPLE_N,
            track: Color32::from_rgb(221, 214, 147),
            via: YELLOW_N,
            drill: L_BG0_H,
            silk: a(L_FG1, 200),
            grid_minor: a(L_FG1, 16),
            grid_major: a(L_FG1, 40),
            axis: a(BLUE_F, 120),
            inactive_alpha: 0.3,
        }
    }

    pub fn for_settings(s: &Settings) -> Palette {
        use crate::settings::BoardTheme;
        match s.board_theme {
            BoardTheme::Classic if s.dark => Palette::dark(),
            BoardTheme::Classic => Palette::light(),
            BoardTheme::Olive => Palette::olive(),
            BoardTheme::Retro => Palette::retro(),
            BoardTheme::Gruvbox if s.dark => Palette::gruvbox_dark(),
            BoardTheme::Gruvbox => Palette::gruvbox_light(),
            BoardTheme::Custom => match s.custom_palette {
                Some(mut p) => {
                    p.fill_unset();
                    p
                }
                None if s.dark => Palette::dark(),
                None => Palette::light(),
            },
        }
    }
}

/// What to emphasise.
#[derive(Debug, Clone, Copy, Default)]
pub struct Highlight<'a> {
    pub net: Option<NetId>,
    pub pin: Option<PinId>,
    pub parts: &'a [PartId],
    /// Parts emphasised in a second colour: multisearch picks, prefix group.
    pub extra_parts: &'a [PartId],
    /// Hovered on the board or in the info panel.
    pub hover: Option<Item>,
    /// Nets hovered in the info panel.
    pub hover_net: Option<NetId>,
    /// The selected net's trace: nets reached across link parts, their
    /// colours, link parts and constellation paths.
    pub trace: Option<&'a TraceView>,
    /// Parts and pins that have notes.
    pub notes: Option<&'a std::collections::HashSet<Item>>,
    /// Reading labels of measured nets.
    pub readings: Option<&'a std::collections::HashMap<NetId, crate::notes::ReadingMark>>,
    /// Drawn as one half of the butterfly view. The other half shows the
    /// far side's pads, so net lines to them are left out here: clipped at
    /// the divider, each would meet its mirror image from the other half
    /// and read as one line running across both.
    pub butterfly: bool,
}

fn fade(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a)
}

/// How strongly pads off the selected net fade when dimming is on.
const DIMMED_PIN_ALPHA: f32 = 0.35;

/// Whether a background is dark enough for glowing lines.
fn is_dark(bg: Color32) -> bool {
    let [r, g, b, _] = bg.to_array();
    (r as u32 * 3 + g as u32 * 6 + b as u32) / 10 < 110
}

/// `c` at full opacity.
fn opaque(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgb(r, g, b)
}

/// Draws one side of the board into `xf.viewport`.
pub fn draw_board(
    painter: &Painter,
    xf: &Xf,
    scene: &Scene,
    settings: &Settings,
    hl: &Highlight<'_>,
    pal: &Palette,
    photo: Option<&TextureHandle>,
) {
    let layers = &settings.layers;
    let painter = painter.with_clip_rect(xf.viewport);
    let mut text = crate::glyphs::TextBatch::new(painter.ctx());
    painter.rect_filled(xf.viewport, 0.0, pal.background);
    let board = &scene.board;
    let visible = xf.visible_board_rect().expanded(scene.max_pin_radius * 2.0);

    // Board fill and photo.
    if layers.board_fill && !scene.fill_triangles.is_empty() {
        let mut mesh = Mesh::default();
        for tri in &scene.fill_triangles {
            let base = mesh.vertices.len() as u32;
            for p in tri {
                mesh.vertices.push(Vertex {
                    pos: xf.to_screen(*p),
                    uv: WHITE_UV,
                    color: pal.board_fill,
                });
            }
            mesh.indices.extend([base, base + 1, base + 2]);
        }
        painter.add(Shape::mesh(mesh));
    }
    if let (true, Some(tex)) = (layers.photo, photo) {
        draw_photo(&painter, xf, scene, tex, settings.photo_opacity);
    }
    if layers.grid {
        draw_grid(&painter, xf, pal);
    }
    if layers.board_outline {
        let stroke = Stroke::new(1.5, pal.board_outline);
        for path in &board.outline {
            let pts = screen_path(xf, path);
            if pts.len() >= 2 {
                painter.add(Shape::line(pts, stroke));
            }
        }
    }
    if layers.centrelines {
        let c = scene.bounds.center();
        let s = Stroke::new(1.0, pal.axis);
        let b = scene.bounds.expanded(200.0);
        painter.line_segment(
            [
                xf.to_screen(Point::new(b.min.x, c.y)),
                xf.to_screen(Point::new(b.max.x, c.y)),
            ],
            s,
        );
        painter.line_segment(
            [
                xf.to_screen(Point::new(c.x, b.min.y)),
                xf.to_screen(Point::new(c.x, b.max.y)),
            ],
            s,
        );
    }
    if layers.origin {
        let o = xf.to_screen(Point::default());
        let s = Stroke::new(1.5, pal.axis);
        painter.line_segment([o - egui::vec2(12.0, 0.0), o + egui::vec2(12.0, 0.0)], s);
        painter.line_segment([o - egui::vec2(0.0, 12.0), o + egui::vec2(0.0, 12.0)], s);
        painter.circle_stroke(o, 5.0, s);
    }

    // Copper tracks under the parts; the selected net's come later, lit.
    let lit = lit_nets(scene, settings, hl, pal);
    let is_lit = |n: Option<NetId>| n.is_some() && lit.iter().any(|&(l, _)| Some(l) == n);
    if layers.pours {
        crate::pours::draw_board_pours(&painter, xf, scene, pal, visible, is_lit);
    }
    crate::pours::draw_lit_pours(&painter, xf, scene, &lit, pal.background, visible);
    if layers.tracks {
        crate::tracks::draw_board_tracks(&painter, xf, scene, settings, pal, visible, is_lit);
    }

    // Each part's opacity, or None when hidden. Worked out once here, not
    // for every pin.
    let rules = settings.hide_rules();
    let part_alpha: Vec<Option<f32>> = scene
        .parts
        .iter()
        .map(|info| match info.hide_reason(&rules) {
            None => Some(1.0),
            Some(_) => match settings.hidden_mode {
                HiddenMode::Hidden => None,
                HiddenMode::ShownInactive => Some(pal.inactive_alpha),
                HiddenMode::ShownActive => Some(1.0),
            },
        })
        .collect();
    let part_state = |id: PartId| -> Option<f32> { part_alpha[id.index()] };

    // Parts.
    let mut ids = Vec::new();
    scene.parts_in(visible, &mut ids);
    let mut label_parts = Vec::new();
    let mut tiny_parts = Mesh::default();
    for &i in &ids {
        let id = PartId(i);
        let part = board.part(id);
        if !part.side.visible_from(xf.side) {
            continue;
        }
        let Some(alpha) = part_state(id) else {
            continue;
        };
        let info = &scene.parts[id.index()];
        // Not fitted (DNP): no body, a dashed outline, empty pads.
        let dnp = info.not_fitted.is_some();
        let selected = hl.parts.contains(&id);
        let extra = hl.extra_parts.contains(&id);
        let hovered = hl.hover == Some(Item::Part(id));
        let outline_color = if selected {
            pal.part_selected
        } else if extra {
            pal.part_highlight
        } else if hovered {
            pal.pin_hover
        } else {
            pal.part_outline
        };
        let width = if selected || extra || hovered {
            2.0
        } else {
            1.0
        };
        // A few pixels across: a filled box looks the same as the part's
        // outline and fill, and is two triangles instead of dozens.
        let tiny =
            (layers.part_outline || layers.part_fill) && !(selected || extra || hovered) && {
                let (a, b) = (xf.to_screen(info.bounds.min), xf.to_screen(info.bounds.max));
                (a.x - b.x).abs().max((a.y - b.y).abs()) < TINY_PART_PX
            };
        if layers.part_fill && info.hull.len() >= 3 && !tiny && !dnp {
            let pts = screen_path(xf, &info.hull);
            let fill = if selected {
                fade(pal.part_selected, 0.25)
            } else {
                pal.part_fill
            };
            painter.add(Shape::convex_polygon(pts, fade(fill, alpha), Stroke::NONE));
        }
        if tiny {
            let (a, b) = (xf.to_screen(info.bounds.min), xf.to_screen(info.bounds.max));
            let r = egui::Rect::from_two_pos(a, b);
            let r = egui::Rect::from_center_size(r.center(), r.size().max(egui::vec2(1.0, 1.0)));
            let color = if layers.part_outline {
                outline_color
            } else {
                pal.part_fill
            };
            tiny_parts.add_colored_rect(r, fade(color, alpha));
        } else if layers.part_outline || selected || extra || hovered {
            let mut pts = screen_path(xf, &info.outline);
            let stroke = Stroke::new(width, fade(outline_color, alpha));
            if pts.len() >= 2 && dnp {
                pts.push(pts[0]);
                painter.extend(Shape::dashed_line(&pts, stroke, 5.0, 4.0));
            } else if pts.len() >= 2 {
                painter.add(Shape::closed_line(pts, stroke));
            }
        }
        if layers.part_hull && info.outline_from_file && info.hull.len() >= 3 {
            let pts = screen_path(xf, &info.hull);
            painter.add(Shape::closed_line(
                pts,
                Stroke::new(1.0, fade(pal.part_hull, alpha)),
            ));
        }
        if layers.part_names {
            label_parts.push((id, alpha));
        }
    }
    if !tiny_parts.is_empty() {
        painter.add(Shape::mesh(tiny_parts));
    }

    if layers.silkscreen {
        draw_silkscreen(
            &painter,
            &mut text,
            xf,
            scene,
            pal,
            visible,
            layers.silk_values,
            &part_state,
        );
        text.flush(&painter);
    }
    if !lit.is_empty() {
        let glow = settings.trace.glow && is_dark(pal.background);
        crate::tracks::draw_lit_tracks(&painter, xf, scene, &lit, pal.background, glow, visible);
    }
    if layers.vias {
        draw_vias(&painter, xf, scene, settings, hl, pal, visible);
    }

    // Pins.
    if layers.pins {
        // Pins smaller than a few pixels go into one mesh: a zoomed-out big
        // board has tens of thousands of them.
        let mut dots = Mesh::default();
        let mut reading_labels: Vec<(Pos2, &str, Color32)> = Vec::new();
        // File diode values, above their pins (readings go below).
        let mut diode_labels: Vec<(Pos2, String, f32)> = Vec::new();
        // With a net selected, its pads can take the line colour and the
        // other pads fade back, so the net reads as one family.
        let net_pin_color = selected_net_color(
            settings,
            pal,
            hl.net
                .map_or(pal.net_web, |n| net_line_color(scene, settings, pal, n)),
        );
        let dim_others = settings.trace.dim_others
            && hl
                .net
                .is_some_and(|n| !scene.ground[n.index()] && !scene.nc[n.index()]);
        let mut pending_labels: Vec<egui::Rect> = Vec::new();
        scene.pins_in(visible, &mut ids);
        for &i in &ids {
            let id = PinId(i);
            let pin = board.pin(id);
            if !pin.side.visible_from(xf.side) {
                continue;
            }
            let Some(alpha) = part_state(pin.part) else {
                continue;
            };
            let r = scene.pin_radius[id.index()];
            let rp = xf.px(r);
            let c = xf.to_screen(pin.position);
            let on_net = hl.net.is_some() && pin.net == hl.net;
            let on_hover_net = hl.hover_net.is_some() && pin.net == hl.hover_net;
            // Not connected pins are blue (the FlexBV habit).
            let nc = !on_net && settings.muted_nc && scene.is_nc(pin.net);
            let fill = layers.pin_fill && scene.parts[pin.part.index()].not_fitted.is_none();
            let mut color = if on_net {
                net_pin_color
            } else if nc {
                pal.pin_nc
            } else if pin.net.is_none() {
                pal.pin_unconnected
            } else if settings.muted_ground && scene.is_ground(pin.net) {
                pal.pin_ground
            } else {
                pal.pin
            };
            let mut traced = false;
            if !on_net {
                if let Some(tc) = hl.trace.and_then(|t| t.color_of(pin.net)) {
                    color = tc;
                    traced = true;
                }
            }
            if on_hover_net && !on_net {
                color = pal.part_highlight;
            }
            let alpha = if dim_others && !on_net && !traced && !on_hover_net {
                alpha * DIMMED_PIN_ALPHA
            } else {
                alpha
            };
            let color = fade(color, alpha);
            let geom = scene.pads[id.index()]
                .as_ref()
                .filter(|_| layers.pad_shapes);
            let hovered = hl.hover == Some(Item::Pin(id));
            let ring = hovered || hl.pin == Some(id);
            // Pin labels are batched, but a pad drawn over an earlier
            // pin's label must still hide it, as when each label was drawn
            // right after its pin: paint the pending labels first.
            let pad_px = rp.max(xf.px(scene.pin_extent[id.index()]));
            let pad_box = egui::Rect::from_center_size(c, egui::Vec2::splat(pad_px * 2.0));
            if pending_labels
                .iter()
                .any(|r: &egui::Rect| r.intersects(pad_box))
            {
                text.flush(&painter);
                pending_labels.clear();
            }
            // The pad's shape, when it is big enough on screen to draw.
            let shape = geom.filter(|_| xf.px(scene.pin_extent[id.index()]) >= 1.5);
            if let Some(g) = shape {
                draw_pad(&painter, xf, g, color, fill);
                if ring {
                    let pts: Vec<Pos2> = g.outline.iter().map(|p| xf.to_screen(*p)).collect();
                    painter.add(Shape::closed_line(pts, Stroke::new(2.0, pal.pin_hover)));
                }
            } else if rp < 1.5 {
                let h = rp.max(0.75);
                dots.add_colored_rect(
                    egui::Rect::from_center_size(c, egui::vec2(h * 2.0, h * 2.0)),
                    color,
                );
            } else if fill {
                painter.circle_filled(c, rp, color);
            } else {
                painter.circle_stroke(c, rp - 0.5, Stroke::new(1.0, color));
            }
            if ring && shape.is_none() {
                painter.circle_stroke(c, rp + 2.0, Stroke::new(2.0, pal.pin_hover));
            }
            if let (true, Some(d)) = (layers.drills, pin.drill) {
                let dr = xf.px(d / 2.0);
                if dr >= 1.5 && dr < rp.max(xf.px(scene.pin_extent[id.index()])) {
                    painter.circle_filled(c, dr, fade(pal.drill, alpha));
                }
            }
            // Labels sit on the copper, which may be beside the pin.
            let (c_label, r_label) = geom
                .and_then(|g| g.label)
                .map_or((c, rp), |(p, r)| (xf.to_screen(p), xf.px(r)));
            if layers.pin1_marker
                && r_label >= 3.0
                && scene.parts[pin.part.index()].pin_count > 1
                && (pin.number == "1" || pin.number.eq_ignore_ascii_case("A1"))
            {
                // A dot on the pad's upper-left edge, clear of the label.
                let d = r_label * 0.62;
                let dot = c_label + egui::vec2(-d, -d);
                let dr = (r_label * 0.28).clamp(1.5, 6.0);
                painter.circle_filled(dot, dr + 1.0, fade(pal.background, alpha));
                painter.circle_filled(dot, dr, fade(pal.pin1, alpha));
            }
            if r_label >= settings.pin_label_px {
                draw_pin_labels(
                    &mut text, xf, scene, settings, pal, id, geom, c_label, r_label, alpha,
                );
                pending_labels.push(pad_box);
            }
            if let (true, Some(mark)) = (
                layers.readings,
                hl.readings.and_then(|r| pin.net.and_then(|n| r.get(&n))),
            ) {
                let size = rp.max(xf.px(scene.pin_extent[id.index()]));
                let ring = size.max(1.5) + 1.5;
                let col = deviation_color(mark.deviation, pal);
                let width = if mark.deviation.is_some() { 2.0 } else { 1.5 };
                painter.circle_stroke(c, ring, Stroke::new(width, fade(col, alpha)));
                if size >= settings.reading_label_px {
                    reading_labels.push((
                        c + egui::vec2(0.0, ring + 2.0),
                        mark.label.as_str(),
                        col,
                    ));
                }
            }
            if let (true, Some(d)) = (layers.diode_values, pin.diode) {
                let size = rp.max(xf.px(scene.pin_extent[id.index()]));
                if size >= settings.reading_label_px {
                    let at = c - egui::vec2(0.0, size.max(1.5) + 3.5);
                    diode_labels.push((at, crate::diode::board_label(d), alpha));
                }
            }
        }
        if !dots.is_empty() {
            painter.add(Shape::mesh(dots));
        }
        text.flush(&painter);
        // Readings go on top of every pad, under the pin, on a dark plate.
        for (at, label, col) in reading_labels {
            let (mut shape, on_screen) = text_shape(&painter, label, 11.0, col);
            let r = Align2::CENTER_TOP.anchor_size(at, on_screen);
            painter.rect_filled(r.expand(2.0), 3.0, fade(pal.background, 0.85));
            shape.pos = r.min;
            painter.add(shape);
        }
        for (at, label, alpha) in diode_labels {
            let (mut shape, on_screen) = text_shape(&painter, &label, 11.0, fade(pal.diode, alpha));
            let r = Align2::CENTER_BOTTOM.anchor_size(at, on_screen);
            painter.rect_filled(r.expand(2.0), 3.0, fade(pal.background, 0.85 * alpha));
            shape.pos = r.min;
            painter.add(shape);
        }
    }

    // Test points.
    if layers.test_points {
        scene.nails_in(visible, &mut ids);
        for &i in &ids {
            let nail = &board.nails[i as usize];
            if !nail.side.visible_from(xf.side) {
                continue;
            }
            let c = xf.to_screen(nail.position);
            let r = xf.px(NAIL_RADIUS).max(2.0);
            let color = if hl.net.is_some() && nail.net == hl.net {
                pal.pin_selected
            } else {
                pal.nail
            };
            let pts = vec![
                c + egui::vec2(0.0, -r),
                c + egui::vec2(r, 0.0),
                c + egui::vec2(0.0, r),
                c + egui::vec2(-r, 0.0),
            ];
            let stroke = if hl.hover == Some(Item::Nail(i as usize)) {
                Stroke::new(2.0, pal.pin_hover)
            } else {
                Stroke::NONE
            };
            painter.add(Shape::convex_polygon(pts, color, stroke));
        }
    }

    if let Some(net) = hl.net {
        draw_net_lines(&painter, xf, scene, settings, hl, pal, net, &part_state);
    }

    if let Some(marks) = hl.notes {
        draw_note_marks(&painter, xf, scene, pal, marks);
    }

    // Part labels last so they sit on top of the pins.
    for (id, alpha) in label_parts {
        draw_part_label(&mut text, xf, scene, settings, pal, id, alpha);
    }
    text.flush(&painter);
}

/// Nets whose copper tracks and pours are lit, with their colours: the selected net
/// and the nets traced from it. Ground and not-connected nets are left
/// out, as they are from net lines: they would light the whole board.
fn lit_nets(
    scene: &Scene,
    settings: &Settings,
    hl: &Highlight<'_>,
    pal: &Palette,
) -> Vec<(NetId, Color32)> {
    let Some(net) = hl.net.filter(|_| settings.trace.lit_tracks) else {
        return Vec::new();
    };
    let no_copper = scene.board.tracks.is_empty() && scene.board.pours.is_empty();
    if no_copper || scene.ground[net.index()] || scene.nc[net.index()] {
        return Vec::new();
    }
    let line = net_line_color(scene, settings, pal, net);
    let mut out = vec![(net, selected_net_color(settings, pal, line))];
    if let Some(t) = hl.trace {
        out.extend(t.colors.iter().map(|(&n, &c)| (n, c)));
    }
    out
}

/// Lines joining the pads of the selected net and of the nets traced from
/// it: a web from the clicked pad, or a constellation path. Ground nets
/// have hundreds of pins and get no lines. Link parts crossed by the trace
/// get a diamond in the colour of the net they lead to.
#[allow(clippy::too_many_arguments)]
fn draw_net_lines(
    painter: &Painter,
    xf: &Xf,
    scene: &Scene,
    settings: &Settings,
    hl: &Highlight<'_>,
    pal: &Palette,
    net: NetId,
    part_state: &dyn Fn(PartId) -> Option<f32>,
) {
    let board = &scene.board;
    let width = settings.trace.line_width.clamp(0.5, 6.0);
    let dashed = settings.trace.dashed;
    let glow = settings.trace.glow && is_dark(pal.background);
    let style = DashStyle::for_width(width, glow);
    // Lines to pads on the far side: thinner, fainter, short dashes.
    let hidden_style = DashStyle {
        dash: 5.0,
        gap: 4.0,
        glow_width: 0.0,
        width: (width - 0.2).max(0.5),
        ..style
    };
    let mut batch = DashBatch::new();
    let mut solid: Vec<Shape> = Vec::new();
    let mut far_ends: Vec<(Pos2, Color32)> = Vec::new();
    let clip = xf.viewport;
    // A pin's part opacity, or None when its part is hidden.
    let pin_alpha = |p: PinId| part_state(board.pin(p).part);
    let mut seg = |a: PinId, b: PinId, color: Color32| {
        // No line to a pad whose part is hidden; a fainter one to a pad
        // whose part is shown inactive.
        let (Some(a_alpha), Some(b_alpha)) = (pin_alpha(a), pin_alpha(b)) else {
            return;
        };
        let color = fade(color, a_alpha.min(b_alpha));
        let (a, b) = (board.pin(a), board.pin(b));
        let (a, a_side, b, b_side) = (a.position, a.side, b.position, b.side);
        let (pa, pb) = (xf.to_screen(a), xf.to_screen(b));
        let (a_vis, b_vis) = (a_side.visible_from(xf.side), b_side.visible_from(xf.side));
        if a_vis && b_vis {
            if dashed {
                batch.segment(pa, pb, color, &style, clip);
            } else {
                solid.push(Shape::line_segment([pa, pb], Stroke::new(width, color)));
            }
        } else if !hl.butterfly {
            batch.segment(pa, pb, fade(color, 0.6), &hidden_style, clip);
            // A ring on the far pad; clicking it flips there (canvas).
            for (p, vis) in [(pa, a_vis), (pb, b_vis)] {
                if !vis && clip.contains(p) {
                    far_ends.push((p, color));
                }
            }
        }
    };

    let trace = hl.trace.filter(|t| t.start == net);
    let mut nets: Vec<(NetId, Color32)> = vec![(net, net_line_color(scene, settings, pal, net))];
    if let Some(t) = trace {
        nets.extend(t.trace.nets.iter().skip(1).map(|tn| {
            (
                tn.net,
                t.colors.get(&tn.net).copied().unwrap_or(pal.net_web),
            )
        }));
    }

    if settings.layers.net_web {
        for &(n, color) in &nets {
            if scene.ground[n.index()] || scene.nc[n.index()] {
                continue;
            }
            let pins = &board.net(n).pins;
            if pins.len() < 2 {
                continue;
            }
            let path = trace
                .filter(|_| settings.trace.lines == NetLines::Constellation)
                .and_then(|t| t.paths.iter().find(|(pn, _)| *pn == n))
                .map(|(_, p)| p)
                .filter(|p| !p.is_empty());
            if let Some(path) = path {
                for w in path.windows(2) {
                    seg(w[0], w[1], color);
                }
                continue;
            }
            let tree = trace
                .filter(|_| settings.trace.lines == NetLines::Tree)
                .and_then(|t| t.tree.iter().find(|(tn, _)| *tn == n))
                .map(|(_, e)| e)
                .filter(|e| !e.is_empty());
            if let Some(edges) = tree {
                for &(a, b) in edges {
                    seg(a, b, color);
                }
                continue;
            }
            // The web starts from a pad that is shown, never from one whose
            // part is hidden.
            let shown = |p: &PinId| pin_alpha(*p).is_some();
            let Some(from) = hl
                .pin
                .filter(|p| board.pin(*p).net == Some(n) && shown(p))
                .or_else(|| {
                    pins.iter()
                        .copied()
                        .find(|p| shown(p) && board.pin(*p).side.visible_from(xf.side))
                })
                .or_else(|| pins.iter().copied().find(shown))
            else {
                continue;
            };
            for &p in pins {
                if p == from {
                    continue;
                }
                seg(from, p, color);
            }
        }
    }

    painter.extend(solid);
    batch.paint(painter);
    for (p, color) in far_ends {
        other_side_marker(painter, p, color, pal.background);
    }

    // Diamonds on the link parts the trace crossed.
    if let Some(t) = trace {
        for &(part, _, color) in &t.links {
            let p = board.part(part);
            if !p.side.visible_from(xf.side) {
                continue;
            }
            let c = xf.to_screen(scene.parts[part.index()].bounds.center());
            let r = 7.0;
            let pts = vec![
                c + egui::vec2(0.0, -r),
                c + egui::vec2(r, 0.0),
                c + egui::vec2(0.0, r),
                c + egui::vec2(-r, 0.0),
            ];
            painter.add(Shape::convex_polygon(
                pts,
                fade(color, 0.85),
                Stroke::new(1.5, pal.background),
            ));
        }
    }
}

/// A small folded-page marker on every part and pin that has a note: at the
/// top-right corner of a part, beside a pin.
fn draw_note_marks(
    painter: &Painter,
    xf: &Xf,
    scene: &Scene,
    pal: &Palette,
    marks: &std::collections::HashSet<Item>,
) {
    let board = &scene.board;
    for &item in marks {
        let at = match item {
            Item::Part(p) => {
                if !board.part(p).side.visible_from(xf.side) {
                    continue;
                }
                let b = scene.parts[p.index()].bounds;
                let corners = [
                    b.min,
                    b.max,
                    Point::new(b.min.x, b.max.y),
                    Point::new(b.max.x, b.min.y),
                ]
                .map(|c| xf.to_screen(c));
                let x = corners.iter().map(|c| c.x).fold(f32::MIN, f32::max);
                let y = corners.iter().map(|c| c.y).fold(f32::MAX, f32::min);
                Pos2::new(x, y)
            }
            Item::Pin(p) => {
                let pin = board.pin(p);
                if !pin.side.visible_from(xf.side) {
                    continue;
                }
                let r = xf.px(scene.pin_radius[p.index()]).max(2.0);
                xf.to_screen(pin.position) + egui::vec2(r * 0.8, -r * 0.8)
            }
            _ => continue,
        };
        if !xf.viewport.expand(8.0).contains(at) {
            continue;
        }
        note_glyph(painter, at, pal);
    }
}

/// A 10 px note glyph centred on `at`.
pub fn note_glyph(painter: &Painter, at: Pos2, pal: &Palette) {
    let s = 5.0;
    let fold = 3.0;
    let pts = vec![
        at + egui::vec2(-s, -s),
        at + egui::vec2(s - fold, -s),
        at + egui::vec2(s, -s + fold),
        at + egui::vec2(s, s),
        at + egui::vec2(-s, s),
    ];
    painter.add(Shape::convex_polygon(
        pts,
        pal.note,
        Stroke::new(1.0, pal.background),
    ));
    let line = Stroke::new(1.0, pal.background);
    for dy in [-1.0, 1.5] {
        painter.line_segment(
            [at + egui::vec2(-s + 2.0, dy), at + egui::vec2(s - 2.0, dy)],
            line,
        );
    }
}

/// Board points to screen points, dropping points less than
/// [`MIN_PATH_STEP`] pixels from the last one kept (the last point is
/// always kept). Zoomed out, outlines and silkscreen curves have many
/// points per pixel; tessellating them all was most of a big board's
/// triangles. Dropping points of a convex polygon keeps it convex.
pub fn screen_path(xf: &Xf, pts: &[Point]) -> Vec<Pos2> {
    let mut out: Vec<Pos2> = Vec::with_capacity(pts.len());
    let n = pts.len();
    for (i, p) in pts.iter().enumerate() {
        let q = xf.to_screen(*p);
        match out.last() {
            Some(l) if i + 1 < n && l.distance_sq(q) < MIN_PATH_STEP * MIN_PATH_STEP => {}
            _ => out.push(q),
        }
    }
    out
}

/// Parts smaller than this on screen, in pixels, are drawn as a box.
const TINY_PART_PX: f32 = 4.0;

/// See [`screen_path`].
const MIN_PATH_STEP: f32 = 1.0;

/// Fills (or outlines) a pad shape.
fn draw_pad(painter: &Painter, xf: &Xf, g: &PadGeom, color: Color32, fill: bool) {
    // Rounded corners smaller than a few pixels don't show; the plain
    // rectangle is a quarter of the triangles.
    let outline = if !g.sharp.is_empty() && xf.px(g.corner) < 3.0 {
        &g.sharp
    } else {
        &g.outline
    };
    if !fill {
        painter.add(Shape::closed_line(
            screen_path(xf, outline),
            Stroke::new(1.0, color),
        ));
    } else if g.convex {
        painter.add(Shape::convex_polygon(
            screen_path(xf, outline),
            color,
            Stroke::NONE,
        ));
    } else {
        let mut mesh = Mesh::default();
        for tri in &g.triangles {
            let base = mesh.vertices.len() as u32;
            for p in tri {
                mesh.vertices.push(Vertex {
                    pos: xf.to_screen(*p),
                    uv: WHITE_UV,
                    color,
                });
            }
            mesh.indices.extend([base, base + 1, base + 2]);
        }
        painter.add(Shape::mesh(mesh));
    }
}

fn draw_vias(
    painter: &Painter,
    xf: &Xf,
    scene: &Scene,
    settings: &Settings,
    hl: &Highlight<'_>,
    pal: &Palette,
    visible: freebv_core::Rect,
) {
    let mut ids = Vec::new();
    scene.vias_in(visible, &mut ids);
    for i in ids {
        let i = i as usize;
        let via = &scene.board.vias[i];
        if !via.side.visible_from(xf.side) {
            continue;
        }
        let c = xf.to_screen(via.position);
        let r = xf.px(scene.via_radius[i]);
        let on_net = hl.net.is_some() && via.net == hl.net;
        let buried = via.is_buried();
        if buried && !on_net && !settings.layers.buried_vias() {
            continue;
        }
        let mut color = if on_net { pal.pin_selected } else { pal.via };
        if !on_net && hl.hover_net.is_some() && via.net == hl.hover_net {
            color = pal.part_highlight;
        }
        if buried {
            color = crate::tracks::mix(pal.background, color, crate::tracks::INNER_ALPHA);
        }
        if r < 1.0 {
            // Too small to see as a ring. Still show vias on the picked net.
            if on_net {
                painter.circle_filled(c, 1.5, color);
            }
            continue;
        }
        painter.circle_filled(c, r, color);
        if settings.layers.drills {
            let dr = via.drill.map_or(r * 0.5, |d| xf.px(d / 2.0)).min(r * 0.8);
            if dr >= 1.0 {
                painter.circle_filled(c, dr, pal.drill);
            }
        }
        if hl.hover == Some(Item::Via(i)) {
            painter.circle_stroke(c, r + 2.0, Stroke::new(2.0, pal.pin_hover));
        }
    }
}

/// Silkscreen artwork of the side being viewed. Lines are drawn at least one
/// pixel wide; text is kept readable (never upside down or mirrored).
#[allow(clippy::too_many_arguments)]
fn draw_silkscreen(
    painter: &Painter,
    text: &mut crate::glyphs::TextBatch,
    xf: &Xf,
    scene: &Scene,
    pal: &Palette,
    visible: freebv_core::Rect,
    show_values: bool,
    part_state: &dyn Fn(PartId) -> Option<f32>,
) {
    for (i, (silk, bounds)) in scene
        .board
        .silkscreen
        .iter()
        .zip(&scene.silk_bounds)
        .enumerate()
    {
        if (scene.silk_extra_text[i] && !show_values)
            || !silk.side.visible_from(xf.side)
            || bounds.max.x < visible.min.x
            || bounds.min.x > visible.max.x
            || bounds.max.y < visible.min.y
            || bounds.min.y > visible.max.y
        {
            continue;
        }
        let alpha = match silk.part {
            Some(p) => match part_state(p) {
                Some(a) => a,
                None => continue,
            },
            None => 1.0,
        };
        let color = fade(pal.silk, alpha);
        let stroke = Stroke::new(xf.px(silk.width).max(1.0), color);
        match &silk.kind {
            SilkKind::Path(pts) => {
                let pts = screen_path(xf, pts);
                if pts.len() >= 2 {
                    painter.add(Shape::line(pts, stroke));
                }
            }
            SilkKind::Circle { center, radius } => {
                painter.circle_stroke(xf.to_screen(*center), xf.px(*radius), stroke);
            }
            SilkKind::Text(t) => {
                let size = xf.px(t.height);
                if !(5.0..=400.0).contains(&size) {
                    continue;
                }
                // Baseline direction on screen, from two board points.
                let dir = Point::new(1.0, 0.0).rotated(t.rotation);
                let a = xf.to_screen(t.position);
                let b = xf.to_screen(t.position + Point::new(dir.x * 100.0, dir.y * 100.0));
                let mut angle = (b.y - a.y).atan2(b.x - a.x);
                if angle > std::f32::consts::FRAC_PI_2 + 0.01 {
                    angle -= std::f32::consts::PI;
                } else if angle < -std::f32::consts::FRAC_PI_2 - 0.01 {
                    angle += std::f32::consts::PI;
                }
                // Centred on the anchor, turned about it.
                text.add(&t.text, a, Align2::CENTER_CENTER, size, angle, color);
            }
        }
    }
}

/// Smallest pin label drawn, in points. A line that would be smaller is
/// left out.
const MIN_PIN_TEXT: f32 = 6.0;

/// Line height of stacked pin labels, as a multiple of the font size.
const PIN_LINE_HEIGHT: f32 = 1.1;

/// Most of the label box height one line may take when lines are
/// stacked, so a short pin number leaves room for the net name.
const MAX_LINE_SHARE: f32 = 0.5;

/// The on-screen box pin labels are fitted into: the pad's screen bounds
/// when it is a roughly axis-aligned shape, else a box inside its circle.
fn pin_label_box(xf: &Xf, geom: Option<&PadGeom>, c: Pos2, rp: f32) -> egui::Vec2 {
    let circle = egui::vec2(rp * 1.6, rp * 1.5);
    let Some(g) = geom else {
        return circle;
    };
    let pts: Vec<Pos2> = g.outline.iter().map(|p| xf.to_screen(*p)).collect();
    let r = egui::Rect::from_points(&pts);
    // Shoelace area against the bounding box: a rotated pad's bounds are
    // much bigger than the pad, so fall back to the circle for those.
    let mut area = 0.0;
    for (i, a) in pts.iter().enumerate() {
        let b = pts[(i + 1) % pts.len()];
        area += a.x * b.y - b.x * a.y;
    }
    let area = (area / 2.0).abs();
    if r.area() <= 0.0 || area < 0.75 * r.area() || !r.contains(c) {
        return circle;
    }
    let fill = r.size() * egui::vec2(0.9, 0.8);
    if fill.x * fill.y > circle.x * circle.y {
        fill
    } else {
        circle
    }
}

/// Font sizes for pin label lines stacked in a `bx` box, given each
/// line's width at 1 point. Each line is as big as its width allows; the
/// box height is shared so that short lines (pin numbers) take the room
/// long ones (net names) can't use, up to [`MAX_LINE_SHARE`] of it.
/// `scale` is the user's label size setting.
///
/// Every size is proportional to the box, so labels grow steadily while
/// zooming in. Callers pass every line the pin *could* show and hide
/// some afterwards, never refit: a net name appearing must not shrink
/// the pin number above it.
pub fn fit_pin_lines(widths: &[f32], bx: egui::Vec2, scale: f32) -> Vec<f32> {
    let fits: Vec<f32> = widths.iter().map(|w| bx.x / w.max(0.01)).collect();
    let total = |cap: f32| -> f32 { fits.iter().map(|f| f.min(cap) * PIN_LINE_HEIGHT).sum() };
    let share = if fits.len() > 1 { MAX_LINE_SHARE } else { 1.0 };
    let (mut lo, mut hi) = (0.0f32, bx.y * share / PIN_LINE_HEIGHT);
    if total(hi) <= bx.y {
        lo = hi;
    } else {
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if total(mid) <= bx.y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    }
    fits.iter().map(|f| f.min(lo) * scale).collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_pin_labels(
    text: &mut crate::glyphs::TextBatch,
    xf: &Xf,
    scene: &Scene,
    settings: &Settings,
    pal: &Palette,
    id: PinId,
    geom: Option<&PadGeom>,
    c: Pos2,
    rp: f32,
    alpha: f32,
) {
    let layers = &settings.layers;
    let pin = scene.board.pin(id);
    // Every line the pin can show, sized together whether or not the
    // net name is shown yet (see fit_pin_lines). The flag says if it is.
    let mut lines: Vec<(&str, bool)> = Vec::new();
    if layers.pin_numbers {
        lines.push((&pin.number, true));
    }
    if layers.pin_names {
        if let Some(n) = pin.name.as_deref().filter(|n| *n != pin.number) {
            lines.push((n, true));
        }
    }
    if layers.net_names {
        if let Some(n) = scene.board.pin_net_name(id) {
            lines.push((n, rp >= settings.net_label_px));
        }
    }
    if lines.is_empty() {
        return;
    }
    // Widths at 1 pt, measured at a fixed size so the layouts stay cached.
    const MEASURE: f32 = 16.0;
    let widths: Vec<f32> = lines
        .iter()
        .map(|(l, _)| text.measure(l, MEASURE).x / MEASURE)
        .collect();
    let bx = pin_label_box(xf, geom, c, rp);
    let scale = settings.pin_text_scale;
    let mut sizes = fit_pin_lines(&widths, bx, scale);
    if lines.iter().any(|(_, show)| !show) {
        // The net name isn't shown yet: the other lines may use its room,
        // but no bigger than they will be when it appears, so they grow,
        // hold, then grow again as you zoom in; they never shrink.
        let at_threshold = fit_pin_lines(&widths, bx * (settings.net_label_px / rp), scale);
        let (ws, ix): (Vec<f32>, Vec<usize>) = lines
            .iter()
            .zip(&widths)
            .enumerate()
            .filter(|(_, ((_, show), _))| *show)
            .map(|(i, (_, w))| (*w, i))
            .unzip();
        for (s, i) in fit_pin_lines(&ws, bx, scale).into_iter().zip(ix) {
            sizes[i] = s.min(at_threshold[i]).max(sizes[i]);
        }
    }
    let shown: Vec<(&str, f32)> = lines
        .iter()
        .zip(&sizes)
        .filter(|((_, show), s)| *show && **s >= MIN_PIN_TEXT)
        .map(|((l, _), s)| (*l, *s))
        .collect();
    if shown.is_empty() {
        return;
    }
    let total: f32 = shown.iter().map(|(_, s)| s * PIN_LINE_HEIGHT).sum();
    let mut y = c.y - total / 2.0;
    for (line, size) in shown {
        let h = size * PIN_LINE_HEIGHT;
        board_text(
            text,
            Pos2::new(c.x, y + h / 2.0),
            Align2::CENTER_CENTER,
            line,
            size,
            fade(pal.pin_text, alpha),
        );
        y += h;
    }
}

fn draw_part_label(
    text: &mut crate::glyphs::TextBatch,
    xf: &Xf,
    scene: &Scene,
    settings: &Settings,
    pal: &Palette,
    id: PartId,
    alpha: f32,
) {
    let part = scene.board.part(id);
    let info = &scene.parts[id.index()];
    let a = xf.to_screen(info.bounds.min);
    let b = xf.to_screen(info.bounds.max);
    let (w, h) = ((a.x - b.x).abs(), (a.y - b.y).abs());
    let chars = part.name.chars().count().max(2) as f32;
    let size = (w / (chars * 0.62)).min(h * 0.45).min(18.0);
    if size < 7.0 {
        return;
    }
    let c = xf.to_screen(info.bounds.center());
    let value = part
        .value
        .as_deref()
        .filter(|v| settings.layers.part_values && !v.is_empty() && size >= 8.0);
    let name_pos = if value.is_some() {
        c - egui::vec2(0.0, size * 0.55)
    } else {
        c
    };
    let color = fade(pal.text, alpha);
    // A dark halo keeps names readable over pins.
    let halo = fade(pal.background, 0.8 * alpha);
    for d in [egui::vec2(1.0, 1.0), egui::vec2(-1.0, -1.0)] {
        board_text(
            text,
            name_pos + d,
            Align2::CENTER_CENTER,
            &part.name,
            size,
            halo,
        );
    }
    board_text(
        text,
        name_pos,
        Align2::CENTER_CENTER,
        &part.name,
        size,
        color,
    );
    if let Some(v) = value {
        let vs = (size * 0.75).min(w / (v.chars().count().max(2) as f32 * 0.6));
        if vs >= 6.0 {
            board_text(
                text,
                c + egui::vec2(0.0, size * 0.6),
                Align2::CENTER_CENTER,
                v,
                vs,
                fade(pal.text, 0.75 * alpha),
            );
        }
    }
}

/// Largest font size board text is laid out at, in points. Bigger text is
/// this size scaled up.
const MAX_TEXT_STEP: f32 = 45.25;

/// Above this size, board text steps are half an octave apart.
const FINE_TEXT_STEPS_TO: f32 = 16.0;

/// The font size board text of `size` points is laid out at: the nearest
/// step of 2^(1/6) (about 12%) up to [`FINE_TEXT_STEPS_TO`], then the next
/// step of 2^(1/2) above it (scaled down, so it stays sharp), at most
/// [`MAX_TEXT_STEP`].
///
/// Board text changes size continuously while zooming. Laying it out at
/// the exact size made egui rasterise a new font size every frame, which
/// filled its font atlas and re-uploaded the whole atlas to the GPU each
/// frame: zooming a labelled board stuttered. With steps, a zoom reuses a
/// few dozen sizes and their cached layouts. Big glyphs fill the atlas
/// fast, so big sizes get few steps.
pub fn text_step(size: f32) -> f32 {
    let size = size.max(1.0);
    if size <= FINE_TEXT_STEPS_TO {
        return 2f32.powf((size.log2() * 6.0).round() / 6.0);
    }
    let k = ((size / FINE_TEXT_STEPS_TO).log2() * 2.0 - 1e-4).ceil();
    (FINE_TEXT_STEPS_TO * 2f32.powf(k / 2.0)).min(MAX_TEXT_STEP)
}

/// The font family board text uses: the proportional fonts without
/// sub-pixel binning. Binning rasterises every glyph at up to four
/// horizontal offsets, which buys nothing for text that is scaled anyway
/// and filled the font atlas four times as fast while zooming.
pub fn board_family() -> egui::FontFamily {
    egui::FontFamily::Name("board".into())
}

/// Adds [`board_family`] to `ctx`'s fonts. Call it before any text is
/// laid out in a frame, so it takes effect at once.
pub fn install_board_font(ctx: &egui::Context) {
    let mut defs = ctx.fonts(|f| f.definitions().clone());
    if defs.families.contains_key(&board_family()) {
        return;
    }
    let mut names = Vec::new();
    let prop = defs
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for name in prop {
        let Some(data) = defs.font_data.get(&name) else {
            continue;
        };
        let mut d = (**data).clone();
        d.tweak.subpixel_binning = Some(false);
        let key = format!("{name} (board)");
        defs.font_data.insert(key.clone(), std::sync::Arc::new(d));
        names.push(key);
    }
    defs.families.insert(board_family(), names);
    ctx.set_fonts(defs);
}

/// Every size [`text_step`] lays board text out at, smallest first.
/// Board text under 5 points isn't drawn.
pub fn text_steps() -> Vec<f32> {
    let mut v = vec![text_step(5.0)];
    loop {
        let last = *v.last().expect("not empty");
        if last >= MAX_TEXT_STEP {
            return v;
        }
        // The next step up: a size just above this one rounds to it.
        let mut s = last * 1.06;
        while text_step(s) <= last {
            s *= 1.06;
        }
        v.push(text_step(s));
    }
}

/// Lays out `chars` at one text step so their glyphs are rasterised and
/// cached before a zoom reaches that size (see [`crate::glyphs`]).
pub fn warm_text_step(ctx: &egui::Context, chars: &str, step: f32) {
    crate::glyphs::TextBatch::new(ctx).measure(chars, step);
}

/// A text shape at the origin that is `size` points tall on screen, laid
/// out at [`text_step`] and scaled. Returns it with its on-screen size.
fn text_shape(
    painter: &Painter,
    text: &str,
    size: f32,
    color: Color32,
) -> (egui::epaint::TextShape, egui::Vec2) {
    let step = text_step(size);
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::new(step, board_family()), color);
    let scale = size / step;
    let mut shape = egui::epaint::TextShape::new(Pos2::ZERO, galley, color);
    if (scale - 1.0).abs() > 1e-3 {
        shape.transform(egui::emath::TSTransform::from_scaling(scale));
    }
    let on_screen = shape.galley.size();
    (shape, on_screen)
}

/// Board text (labels that scale with the zoom), placed like
/// [`Painter::text`].
fn board_text(
    text: &mut crate::glyphs::TextBatch,
    pos: Pos2,
    anchor: Align2,
    label: &str,
    size: f32,
    color: Color32,
) {
    text.add(label, pos, anchor, size, 0.0, color);
}

fn draw_grid(painter: &Painter, xf: &Xf, pal: &Palette) {
    let r = xf.visible_board_rect();
    for (step, color) in [(100.0, pal.grid_minor), (1000.0, pal.grid_major)] {
        if xf.px(step) < 8.0 {
            continue;
        }
        let stroke = Stroke::new(1.0, color);
        let mut x = (r.min.x / step).floor() * step;
        while x <= r.max.x {
            painter.line_segment(
                [
                    xf.to_screen(Point::new(x, r.min.y)),
                    xf.to_screen(Point::new(x, r.max.y)),
                ],
                stroke,
            );
            x += step;
        }
        let mut y = (r.min.y / step).floor() * step;
        while y <= r.max.y {
            painter.line_segment(
                [
                    xf.to_screen(Point::new(r.min.x, y)),
                    xf.to_screen(Point::new(r.max.x, y)),
                ],
                stroke,
            );
            y += step;
        }
    }
}

/// Stretches the side's photo over the board's bounding box. The bottom
/// photo is taken looking at the bottom, so its left edge is the board's
/// right edge.
fn draw_photo(painter: &Painter, xf: &Xf, scene: &Scene, tex: &TextureHandle, opacity: f32) {
    let b = scene.bounds;
    let (left, right) = if xf.side == Side::Bottom {
        (b.max.x, b.min.x)
    } else {
        (b.min.x, b.max.x)
    };
    let corners = [
        (Point::new(left, b.max.y), Pos2::new(0.0, 0.0)),
        (Point::new(right, b.max.y), Pos2::new(1.0, 0.0)),
        (Point::new(right, b.min.y), Pos2::new(1.0, 1.0)),
        (Point::new(left, b.min.y), Pos2::new(0.0, 1.0)),
    ];
    let mut mesh = Mesh::with_texture(tex.id());
    let color = Color32::WHITE.gamma_multiply(opacity);
    for (p, uv) in corners {
        mesh.vertices.push(Vertex {
            pos: xf.to_screen(p),
            uv,
            color,
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}

/// The ring drawn on the other half of the butterfly view at the spot under
/// the pointer.
pub fn ghost_cursor(painter: &Painter, at: Pos2, pal: &Palette) {
    painter.circle_stroke(
        at,
        10.0,
        Stroke::new(1.5, pal.pin_hover.gamma_multiply(0.8)),
    );
    painter.circle_filled(at, 2.0, pal.pin_hover.gamma_multiply(0.8));
}

/// A ring that shrinks onto a search result. `t` runs from 0 to 1.
pub fn zoom_ring(painter: &Painter, center: Pos2, target_radius: f32, t: f32, pal: &Palette) {
    let start = target_radius + 220.0;
    let r = start + (target_radius - start) * t;
    let alpha = 1.0 - t * 0.6;
    painter.circle_stroke(
        center,
        r,
        Stroke::new(3.0, pal.part_selected.gamma_multiply(alpha)),
    );
}

/// The colour of a net's lines and lit tracks: the net line colour, or
/// its kind's colour (power rail, clock, reset) when that is on.
pub fn net_line_color(scene: &Scene, settings: &Settings, pal: &Palette, net: NetId) -> Color32 {
    if !settings.trace.kind_colors {
        return pal.net_web;
    }
    match scene.kinds[net.index()] {
        NetKind::Power => pal.net_power,
        NetKind::Clock => pal.net_clock,
        NetKind::Reset => pal.net_reset,
        _ => pal.net_web,
    }
}

/// The pin colour the selected net's pads take, given its line colour.
pub fn selected_net_color(settings: &Settings, pal: &Palette, line: Color32) -> Color32 {
    if settings.trace.pins_match_lines && settings.layers.net_web {
        opaque(line)
    } else {
        pal.pin_selected
    }
}

/// How a pin kind is drawn in the legend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swatch {
    Dot,
    Diamond,
}

/// The rows of the pin colour legend: label, colour and mark.
fn legend_rows(settings: &Settings, pal: &Palette) -> Vec<(&'static str, Color32, Swatch)> {
    let mut rows = vec![("Signal", pal.pin, Swatch::Dot)];
    if settings.muted_ground {
        rows.push(("Ground", pal.pin_ground, Swatch::Dot));
    }
    if settings.muted_nc {
        rows.push(("Not connected", pal.pin_nc, Swatch::Dot));
    }
    rows.push((
        "Selected net",
        selected_net_color(settings, pal, pal.net_web),
        Swatch::Dot,
    ));
    if settings.layers.test_points {
        rows.push(("Test point", pal.nail, Swatch::Diamond));
    }
    rows
}

/// A small key to the pin colours, placed with `anchor` at `at`.
/// Returns the rectangle it covers.
pub fn pin_legend(
    painter: &Painter,
    at: Pos2,
    anchor: Align2,
    settings: &Settings,
    pal: &Palette,
) -> egui::Rect {
    let rows = legend_rows(settings, pal);
    let font = FontId::proportional(11.5);
    let galleys: Vec<_> = rows
        .iter()
        .map(|(t, _, _)| painter.layout_no_wrap((*t).into(), font.clone(), pal.text))
        .collect();
    let row_h = 16.0;
    let pad = 7.0;
    let mark = 14.0;
    let text_w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let size = egui::vec2(
        pad * 2.0 + mark + 6.0 + text_w,
        pad * 2.0 + row_h * rows.len() as f32,
    );
    let rect = anchor.anchor_size(at, size);
    painter.rect_filled(rect, 5.0, pal.background.gamma_multiply(0.88));
    painter.rect_stroke(
        rect,
        5.0,
        Stroke::new(1.0, pal.part_outline.gamma_multiply(0.6)),
        StrokeKind::Inside,
    );
    for (i, ((_, color, kind), g)) in rows.iter().zip(galleys).enumerate() {
        let y = rect.top() + pad + row_h * (i as f32 + 0.5);
        let c = Pos2::new(rect.left() + pad + mark / 2.0, y);
        match kind {
            Swatch::Dot => {
                painter.circle_filled(c, 4.5, *color);
            }
            Swatch::Diamond => {
                let r = 5.0;
                painter.add(Shape::convex_polygon(
                    vec![
                        c + egui::vec2(0.0, -r),
                        c + egui::vec2(r, 0.0),
                        c + egui::vec2(0.0, r),
                        c + egui::vec2(-r, 0.0),
                    ],
                    *color,
                    Stroke::NONE,
                ));
            }
        }
        let at = Pos2::new(rect.left() + pad + mark + 6.0, y - g.size().y / 2.0);
        painter.galley(at, g, pal.text);
    }
    rect
}

pub fn side_label(painter: &Painter, xf: &Xf, pal: &Palette) {
    let text = match xf.side {
        Side::Bottom => "BOTTOM",
        _ => "TOP",
    };
    let pos = xf.viewport.left_top() + egui::vec2(10.0, 8.0);
    let galley = painter.layout_no_wrap(text.into(), FontId::proportional(15.0), pal.text);
    let rect = egui::Rect::from_min_size(pos, galley.size()).expand(4.0);
    painter.rect_filled(rect, 3.0, pal.background.gamma_multiply(0.8));
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, pal.part_outline),
        StrokeKind::Inside,
    );
    painter.galley(pos, galley, pal.text);
}

/// The colour of a reading: green within 10% of the reference, amber 10 to
/// 30% off, red beyond (or a short where the reference is not), the theme's
/// reading colour when there is nothing to compare with.
pub fn deviation_color(d: Option<freebv_store::Deviation>, pal: &Palette) -> Color32 {
    use freebv_store::Deviation;
    match d {
        None => pal.reading,
        Some(Deviation::Good) => pal.reading_good,
        Some(Deviation::Off) => pal.reading_off,
        Some(Deviation::Bad) => pal.reading_bad,
    }
}

impl Palette {
    /// Gives colours a custom palette saved before they existed the
    /// built-in ones for its background, dark or light.
    pub fn fill_unset(&mut self) {
        let bg = self.background;
        let base = if bg.r() as u32 + bg.g() as u32 + bg.b() as u32 > 384 {
            Palette::light()
        } else {
            Palette::dark()
        };
        for (c, b) in [
            (&mut self.reading_good, base.reading_good),
            (&mut self.diode, base.diode),
            (&mut self.reading_off, base.reading_off),
            (&mut self.reading_bad, base.reading_bad),
            (&mut self.marker, base.marker),
            (&mut self.track, base.track),
            (&mut self.net_power, base.net_power),
            (&mut self.net_clock, base.net_clock),
            (&mut self.net_reset, base.net_reset),
        ] {
            if *c == unset_color() {
                *c = b;
            }
        }
    }
}

/// Marks a palette colour as not set (see [`Palette::reading_good`]).
fn unset_color() -> Color32 {
    Color32::TRANSPARENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_text_grows_with_the_pad_and_has_no_fixed_cap() {
        let small = fit_pin_lines(&[0.6], egui::vec2(20.0, 18.0), 1.0)[0];
        let big = fit_pin_lines(&[0.6], egui::vec2(200.0, 180.0), 1.0)[0];
        assert!((big / small - 10.0).abs() < 1e-2, "{small} -> {big}");
        assert!(big > 100.0);
    }

    #[test]
    fn sizes_are_proportional_to_the_pad() {
        // So zooming in never makes a line smaller.
        let w = [0.6, 2.5, 6.0];
        let a = fit_pin_lines(&w, egui::vec2(30.0, 27.0), 1.0);
        let b = fit_pin_lines(&w, egui::vec2(90.0, 81.0), 1.0);
        for (a, b) in a.iter().zip(&b) {
            assert!((b / a - 3.0).abs() < 1e-2, "{a} -> {b}");
        }
    }

    #[test]
    fn a_long_net_name_does_not_shrink_the_pin_number() {
        let bx = egui::vec2(60.0, 54.0);
        // Before, every line shrank to fit the longest one (60 / 6 = 10).
        let s = fit_pin_lines(&[0.6, 6.0], bx, 1.0);
        let (num, net) = (s[0], s[1]);
        assert!((net - 10.0).abs() < 1e-3);
        assert!(num > 2.0 * net);
        assert!(num * PIN_LINE_HEIGHT <= bx.y * MAX_LINE_SHARE + 0.01);
        assert!((num + net) * PIN_LINE_HEIGHT <= bx.y + 0.01);
    }

    #[test]
    fn scale_setting_multiplies_the_fit() {
        let bx = egui::vec2(60.0, 54.0);
        let a = fit_pin_lines(&[0.6, 3.0], bx, 1.0);
        let b = fit_pin_lines(&[0.6, 3.0], bx, 1.5);
        assert!((b[0] / a[0] - 1.5).abs() < 1e-3);
        assert!((b[1] / a[1] - 1.5).abs() < 1e-3);
    }
}
