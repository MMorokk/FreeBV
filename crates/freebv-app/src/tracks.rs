//! Copper tracks: every track of the side being viewed, faint, and the
//! tracks of the selected (and traced) nets lit up in the net colour on
//! every layer, so the path a signal takes stands out.
//!
//! Tracks go into one mesh per frame as quads with round ends, like the
//! dashed net lines: a big board has tens of thousands of pieces.

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Pos2, Rect, Vec2};
use freebv_core::{CopperLayer, NetId, Side, Track};

use crate::camera::Xf;
use crate::netlines::clip_segment;
use crate::render::Palette;
use crate::scene::Scene;
use crate::settings::Settings;

/// Inner layer tracks are drawn this much fainter than outer ones.
pub const INNER_ALPHA: f32 = 0.55;
/// Lit tracks on the far side of the board, seen through it.
pub const FAR_ALPHA: f32 = 0.35;

/// Collects track pieces into a glow mesh and a body mesh.
#[derive(Default)]
pub struct TrackBatch {
    glow: Mesh,
    body: Mesh,
}

impl TrackBatch {
    pub fn new() -> TrackBatch {
        TrackBatch::default()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.body.is_empty() && self.glow.is_empty()
    }

    /// Adds a piece from `a` to `b`, `width` points wide, cut to `clip`.
    /// Thinner than a point, it is drawn one point wide and fainter.
    /// `glow` adds a soft wider underlay of that width.
    pub fn piece(&mut self, a: Pos2, b: Pos2, width: f32, color: Color32, glow: f32, clip: Rect) {
        let margin = width.max(glow);
        let Some((t0, t1)) = clip_segment(a, b, clip.expand(margin)) else {
            return;
        };
        let (a, b) = (a + (b - a) * t0, a + (b - a) * t1);
        let (width, color) = if width < 1.0 {
            (1.0, color.gamma_multiply(width.max(0.35)))
        } else {
            (width, color)
        };
        if glow > width {
            let g = color.gamma_multiply(0.25);
            stroke(&mut self.glow, a, b, glow, g);
        }
        stroke(&mut self.body, a, b, width, color);
    }

    pub fn paint(self, painter: &egui::Painter) {
        if !self.glow.is_empty() {
            painter.add(egui::Shape::mesh(self.glow));
        }
        if !self.body.is_empty() {
            painter.add(egui::Shape::mesh(self.body));
        }
    }
}

/// A `width` wide piece from `a` to `b` with round ends when it is wide
/// enough for the ends to show.
fn stroke(mesh: &mut Mesh, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let d = b - a;
    let len = d.length();
    let r = width * 0.5;
    if len >= 1e-3 {
        let n = Vec2::new(-d.y, d.x) / len * r;
        let base = mesh.vertices.len() as u32;
        for p in [a + n, b + n, b - n, a - n] {
            push(mesh, p, color);
        }
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    if r >= 1.5 {
        cap(mesh, a, r, color);
        if len >= 1e-3 {
            cap(mesh, b, r, color);
        }
    }
}

fn push(mesh: &mut Mesh, pos: Pos2, color: Color32) {
    mesh.vertices.push(Vertex {
        pos,
        uv: WHITE_UV,
        color,
    });
}

/// A filled disc as a fan: 8 sides small, 16 large.
fn cap(mesh: &mut Mesh, c: Pos2, r: f32, color: Color32) {
    let n: u32 = if r < 6.0 { 8 } else { 16 };
    let base = mesh.vertices.len() as u32;
    push(mesh, c, color);
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        push(mesh, c + Vec2::new(a.cos(), a.sin()) * r, color);
    }
    for i in 0..n {
        mesh.indices
            .extend([base, base + 1 + i, base + 1 + (i + 1) % n]);
    }
}

/// Whether a track on `layer` shows when looking at `view`, and how
/// strongly: outer layers of the side in view fully, inner ones fainter.
pub fn layer_alpha(layer: CopperLayer, view: Side) -> Option<f32> {
    match layer {
        CopperLayer::Inner(_) => Some(INNER_ALPHA),
        l if l.side().visible_from(view) => Some(1.0),
        _ => None,
    }
}

/// `c` faded toward `bg` by `alpha`, opaque: overlapping pieces and their
/// round ends then show no darker beads where they meet.
pub fn mix(bg: Color32, c: Color32, alpha: f32) -> Color32 {
    let [br, bgc, bb, _] = bg.to_srgba_unmultiplied();
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let t = alpha.clamp(0.0, 1.0) * a as f32 / 255.0;
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(br, r), m(bgc, g), m(bb, b))
}

/// Screen width of a track, in points.
fn width_px(xf: &Xf, t: &Track) -> f32 {
    xf.px(t.width)
}

/// Every track of the side in view, in the palette's track colour.
/// `skip` leaves out tracks drawn lit later.
pub fn draw_board_tracks(
    painter: &egui::Painter,
    xf: &Xf,
    scene: &Scene,
    settings: &Settings,
    pal: &Palette,
    visible: freebv_core::Rect,
    skip: impl Fn(Option<NetId>) -> bool,
) {
    let board = &scene.board;
    if board.tracks.is_empty() {
        return;
    }
    let mut ids = Vec::new();
    scene.tracks_in(visible, &mut ids);
    let mut batch = TrackBatch::new();
    for i in ids {
        let t = &board.tracks[i as usize];
        if t.layer.is_inner() && !settings.layers.inner_tracks {
            continue;
        }
        let Some(alpha) = layer_alpha(t.layer, xf.side) else {
            continue;
        };
        if skip(t.net) {
            continue;
        }
        let (a, b) = (xf.to_screen(t.start), xf.to_screen(t.end));
        let w = width_px(xf, t);
        // Zoomed far out a piece is a speck under its neighbours.
        if w < 0.5 && (b - a).length() < 0.75 {
            continue;
        }
        let color = mix(pal.background, pal.track, alpha);
        batch.piece(a, b, w, color, 0.0, xf.viewport);
    }
    batch.paint(painter);
}

/// The tracks of `nets`, each in its colour, on every layer: the side in
/// view fully (with a glow on dark backgrounds), inner layers fainter, the
/// far side faintest.
pub fn draw_lit_tracks(
    painter: &egui::Painter,
    xf: &Xf,
    scene: &Scene,
    nets: &[(NetId, Color32)],
    bg: Color32,
    glow: bool,
    visible: freebv_core::Rect,
) {
    let board = &scene.board;
    let mut batch = TrackBatch::new();
    for &(net, color) in nets {
        for &i in &board.net(net).tracks {
            let t = &board.tracks[i];
            if !touches(visible, t) {
                continue;
            }
            let alpha = layer_alpha(t.layer, xf.side).unwrap_or(FAR_ALPHA);
            let (a, b) = (xf.to_screen(t.start), xf.to_screen(t.end));
            let w = width_px(xf, t).max(1.5);
            let g = if glow && alpha >= 1.0 {
                w * 2.5 + 3.0
            } else {
                0.0
            };
            batch.piece(a, b, w, mix(bg, color, alpha), g, xf.viewport);
        }
    }
    batch.paint(painter);
}

fn touches(r: freebv_core::Rect, t: &Track) -> bool {
    let h = t.width / 2.0;
    t.start.x.min(t.end.x) - h <= r.max.x
        && t.start.x.max(t.end.x) + h >= r.min.x
        && t.start.y.min(t.end.y) - h <= r.max.y
        && t.start.y.max(t.end.y) + h >= r.min.y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_side_hidden_inner_faint() {
        assert_eq!(layer_alpha(CopperLayer::Top, Side::Top), Some(1.0));
        assert_eq!(layer_alpha(CopperLayer::Bottom, Side::Top), None);
        assert_eq!(
            layer_alpha(CopperLayer::Inner(2), Side::Bottom),
            Some(INNER_ALPHA)
        );
    }

    #[test]
    fn pieces_are_clipped_and_capped() {
        let clip = Rect::from_min_max(Pos2::ZERO, Pos2::new(100.0, 100.0));
        let mut b = TrackBatch::new();
        b.piece(
            Pos2::new(500.0, 500.0),
            Pos2::new(600.0, 600.0),
            4.0,
            Color32::RED,
            0.0,
            clip,
        );
        assert!(b.is_empty(), "a piece off screen was kept");
        b.piece(
            Pos2::new(10.0, 10.0),
            Pos2::new(50.0, 10.0),
            4.0,
            Color32::RED,
            0.0,
            clip,
        );
        // A quad and two round ends.
        assert_eq!(b.body.vertices.len(), 4 + 2 * 9);
        let mut thin = TrackBatch::new();
        thin.piece(
            Pos2::new(10.0, 10.0),
            Pos2::new(50.0, 10.0),
            0.2,
            Color32::RED,
            0.0,
            clip,
        );
        assert_eq!(thin.body.vertices.len(), 4, "a hairline got round ends");
    }
}
