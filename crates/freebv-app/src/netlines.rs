//! Dashed, glowing net lines built into one mesh per frame.
//!
//! egui's `Shape::dashed_line` makes one shape per dash, and a big net
//! drawn at a wide zoom can need tens of thousands of dashes. Here every
//! segment is first clipped to the viewport, then its dashes go into a
//! single mesh as quads. The dash pattern is anchored at the segment's
//! start point, so it does not crawl along the line while panning.

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, Pos2, Rect, Vec2};

/// Past this many dash quads in one frame the remaining segments are drawn
/// solid: still readable, and the frame stays fast.
pub const MAX_DASHES: usize = 60_000;

/// How dashed lines look on screen, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DashStyle {
    pub width: f32,
    pub dash: f32,
    pub gap: f32,
    /// Width of the soft underlay drawn below the dashes (0 for none).
    pub glow_width: f32,
    /// Opacity of the underlay, relative to the line colour.
    pub glow_alpha: f32,
}

impl DashStyle {
    /// The default look for a given line thickness: long dashes, short
    /// gaps, so the line reads as a line and not as dots.
    pub fn for_width(width: f32, glow: bool) -> DashStyle {
        let width = width.clamp(0.5, 6.0);
        DashStyle {
            width,
            dash: 6.0 + 4.0 * width,
            gap: 2.5 + 2.0 * width,
            glow_width: if glow { width * 3.5 + 1.0 } else { 0.0 },
            glow_alpha: 0.22,
        }
    }

    fn period(&self) -> f32 {
        (self.dash + self.gap).max(1.0)
    }
}

/// Collects dashed segments into a glow mesh and a dash mesh.
#[derive(Default)]
pub struct DashBatch {
    glow: Mesh,
    dashes: Mesh,
    count: usize,
}

impl DashBatch {
    pub fn new() -> DashBatch {
        DashBatch::default()
    }

    /// Dash quads emitted so far.
    #[cfg(test)]
    pub fn dash_count(&self) -> usize {
        self.count
    }

    /// Adds a dashed segment from `a` to `b`, keeping only what falls
    /// inside `clip`.
    pub fn segment(&mut self, a: Pos2, b: Pos2, color: Color32, style: &DashStyle, clip: Rect) {
        let margin = style.width.max(style.glow_width);
        let Some((t0, t1)) = clip_segment(a, b, clip.expand(margin)) else {
            return;
        };
        let d = b - a;
        let len = d.length();
        if len < 0.01 {
            return;
        }
        let dir = d / len;
        let (s0, s1) = (t0 * len, t1 * len);
        if style.glow_width > 0.0 {
            let glow = color.gamma_multiply(style.glow_alpha);
            quad(
                &mut self.glow,
                a + dir * s0,
                a + dir * s1,
                style.glow_width,
                glow,
            );
        }
        if self.count >= MAX_DASHES {
            quad(
                &mut self.dashes,
                a + dir * s0,
                a + dir * s1,
                style.width,
                color,
            );
            return;
        }
        // First dash start at or before s0, on the pattern anchored at a.
        let period = style.period();
        let mut s = (s0 / period).floor() * period;
        while s < s1 {
            let from = s.max(s0);
            let to = (s + style.dash).min(s1);
            if to > from {
                quad(
                    &mut self.dashes,
                    a + dir * from,
                    a + dir * to,
                    style.width,
                    color,
                );
                self.count += 1;
                if self.count >= MAX_DASHES {
                    let rest = to.max(from);
                    if rest < s1 {
                        quad(
                            &mut self.dashes,
                            a + dir * rest,
                            a + dir * s1,
                            style.width,
                            color,
                        );
                    }
                    return;
                }
            }
            s += period;
        }
    }

    /// Paints the glow first, then the dashes on top.
    pub fn paint(self, painter: &egui::Painter) {
        if !self.glow.is_empty() {
            painter.add(egui::Shape::mesh(self.glow));
        }
        if !self.dashes.is_empty() {
            painter.add(egui::Shape::mesh(self.dashes));
        }
    }
}

/// A `width` wide rectangle from `a` to `b`.
fn quad(mesh: &mut Mesh, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let d = b - a;
    let len = d.length();
    if len < 1e-3 {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / len * (width * 0.5);
    let base = mesh.vertices.len() as u32;
    for p in [a + n, b + n, b - n, a - n] {
        mesh.vertices.push(Vertex {
            pos: p,
            uv: WHITE_UV,
            color,
        });
    }
    mesh.indices
        .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// The part of segment `a`..`b` inside `r`, as parameters 0..=1 along it
/// (Liang-Barsky).
pub fn clip_segment(a: Pos2, b: Pos2, r: Rect) -> Option<(f32, f32)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [
        (-d.x, a.x - r.min.x),
        (d.x, r.max.x - a.x),
        (-d.y, a.y - r.min.y),
        (d.y, r.max.y - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 < t1).then_some((t0, t1))
}

/// The pieces of a butterfly link from `a` (in the top half, `top`) to `b`
/// (in the bottom half, `bottom`) that may be drawn: the part left of the
/// divider inside the top half, and the part right of it inside the bottom
/// half. Nothing when an end lies behind the other half (panned past the
/// divider), where the line would cross that half and point at nothing.
pub fn butterfly_link_pieces(a: Pos2, b: Pos2, top: Rect, bottom: Rect) -> Vec<(Pos2, Pos2)> {
    if a.x > top.max.x || b.x < bottom.min.x {
        return Vec::new();
    }
    [top, bottom]
        .into_iter()
        .filter_map(|r| clip_segment(a, b, r))
        .map(|(t0, t1)| (a + (b - a) * t0, a + (b - a) * t1))
        .collect()
}

/// A small hollow ring at a pad that sits on the other side of the board,
/// so a line that ends there reads as "continues underneath".
pub fn other_side_marker(painter: &egui::Painter, at: Pos2, color: Color32, bg: Color32) {
    painter.circle_filled(at, 4.5, bg.gamma_multiply(0.8));
    painter.circle_stroke(at, 4.0, egui::Stroke::new(1.5, color));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r() -> Rect {
        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 100.0))
    }

    #[test]
    fn clips_to_rect() {
        let (t0, t1) = clip_segment(Pos2::new(-100.0, 50.0), Pos2::new(200.0, 50.0), r()).unwrap();
        assert!((t0 - 1.0 / 3.0).abs() < 1e-4);
        assert!((t1 - 2.0 / 3.0).abs() < 1e-4);
        assert!(clip_segment(Pos2::new(-10.0, -10.0), Pos2::new(-5.0, 200.0), r()).is_none());
        assert_eq!(
            clip_segment(Pos2::new(10.0, 10.0), Pos2::new(20.0, 20.0), r()),
            Some((0.0, 1.0))
        );
    }

    #[test]
    fn off_screen_lines_cost_nothing() {
        let style = DashStyle::for_width(1.2, true);
        let mut b = DashBatch::new();
        // A line a million points long that only crosses the viewport.
        b.segment(
            Pos2::new(-1.0e6, 50.0),
            Pos2::new(1.0e6, 50.0),
            Color32::WHITE,
            &style,
            r(),
        );
        assert!(b.dash_count() <= 12, "{} dashes", b.dash_count());
        assert!(b.dash_count() >= 5);
    }

    #[test]
    fn pattern_is_anchored_at_the_start() {
        // Panning moves the line under a fixed viewport; each dash must
        // stay on the same spot of the line, a whole number of periods
        // from its start.
        let style = DashStyle::for_width(1.0, false);
        let period = style.dash + style.gap;
        for shift in [0.0f32, -13.0, -41.5, 7.25] {
            let a = Pos2::new(-37.0 + shift, 50.0);
            let b = Pos2::new(500.0 + shift, 50.0);
            let mut m = DashBatch::new();
            m.segment(a, b, Color32::WHITE, &style, r());
            // Vertex 0 of each quad is the dash start (offset by the
            // normal, which is vertical here). Skip the clipped first one.
            let starts: Vec<f32> = m
                .dashes
                .vertices
                .iter()
                .step_by(4)
                .map(|v| v.pos.x)
                .collect();
            assert!(starts.len() > 4);
            for x in &starts[1..] {
                let k = (x - a.x) / period;
                assert!((k - k.round()).abs() < 1e-3, "shift {shift}: dash at {x}");
            }
        }
    }

    #[test]
    fn dash_budget_falls_back_to_solid() {
        let style = DashStyle::for_width(0.5, false);
        let mut b = DashBatch::new();
        let big = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0e6, 10.0));
        for _ in 0..100 {
            b.segment(
                Pos2::new(0.0, 5.0),
                Pos2::new(1.0e6, 5.0),
                Color32::WHITE,
                &style,
                big,
            );
        }
        assert_eq!(b.dash_count(), MAX_DASHES);
        // 60k dash quads plus at most 100 solid ones.
        assert!(b.dashes.vertices.len() <= (MAX_DASHES + 100) * 4);
    }

    #[test]
    fn butterfly_link_stays_in_its_halves() {
        let top = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(98.0, 100.0));
        let bottom = Rect::from_min_max(Pos2::new(102.0, 0.0), Pos2::new(200.0, 100.0));
        // Ends in their own halves: two pieces, none inside the gap.
        let p = butterfly_link_pieces(Pos2::new(50.0, 50.0), Pos2::new(150.0, 50.0), top, bottom);
        assert_eq!(p.len(), 2);
        assert!(p[0].1.x <= 98.0 + 1e-3 && p[1].0.x >= 102.0 - 1e-3);
        // The top end panned behind the bottom half: nothing drawn over it.
        let p = butterfly_link_pieces(Pos2::new(160.0, 50.0), Pos2::new(150.0, 50.0), top, bottom);
        assert!(p.is_empty());
        // The bottom end behind the top half: likewise.
        let p = butterfly_link_pieces(Pos2::new(20.0, 50.0), Pos2::new(60.0, 50.0), top, bottom);
        assert!(p.is_empty());
        // An end off screen on its own side: clipped, still drawn.
        let p = butterfly_link_pieces(Pos2::new(-500.0, 50.0), Pos2::new(150.0, 50.0), top, bottom);
        assert_eq!(p.len(), 2);
        assert!(p[0].0.x >= -1e-3);
    }
}
