//! Copper pours: the filled copper of the side being viewed, fainter than
//! its tracks, and the pours of the selected (and traced) nets lit up on
//! every layer.
//!
//! A ground plane can have tens of thousands of openings. Pours are cut
//! into triangles when first drawn, once per level of detail: zoomed out,
//! points closer than a pixel and openings too small to see are left out.

use std::sync::OnceLock;

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::Color32;
use freebv_core::{CopperLayer, NetId, Point, Pour, Rect};
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    math::point, BuffersBuilder, FillOptions, FillTessellator, FillVertex, VertexBuffers,
};

use crate::camera::Xf;
use crate::render::Palette;
use crate::scene::Scene;
use crate::tracks::{layer_alpha, mix, FAR_ALPHA};

/// Pours are drawn this strongly next to tracks, which stay readable on
/// them, and lit pours this strongly next to lit tracks.
const POUR_ALPHA: f32 = 0.5;
const LIT_ALPHA: f32 = 0.4;

/// Detail left out at each level, in mils.
const LEVELS: [f64; 4] = [0.0, 3.0, 9.0, 27.0];
/// Triangles per culling box.
const CHUNK: usize = 128;

/// One pour, ready to draw.
#[derive(Default)]
pub struct PourGeom {
    levels: [OnceLock<Fill>; LEVELS.len()],
}

/// Triangles with their bounds in groups, so that zoomed in only what is in
/// view is drawn.
#[derive(Default)]
struct Fill {
    triangles: Vec<[Point; 3]>,
    bounds: Vec<Rect>,
}

/// `path` without points closer than `step` to the one before, or `None`
/// when nothing worth drawing is left.
fn thin(path: &[Point], step: f64) -> Option<Vec<Point>> {
    let size = Rect::from_points(path.iter().copied())?;
    if size.width().max(size.height()) < step * 1.5 {
        return None;
    }
    let mut out: Vec<Point> = Vec::with_capacity(path.len());
    for &p in path {
        if out.last().is_none_or(|l| l.distance(p) >= step) {
            out.push(p);
        }
    }
    (out.len() >= 3).then_some(out)
}

impl Fill {
    fn new(pour: &Pour, step: f64) -> Fill {
        let Some(outline) = thin(&pour.outline, step) else {
            return Fill::default();
        };
        let mut path = Path::builder();
        for ring in std::iter::once(outline).chain(pour.holes.iter().filter_map(|h| thin(h, step)))
        {
            let mut at = ring.iter().map(|p| point(p.x as f32, p.y as f32));
            if let Some(first) = at.next() {
                path.begin(first);
                at.for_each(|p| {
                    path.line_to(p);
                });
                path.end(true);
            }
        }
        let mut out: VertexBuffers<Point, u32> = VertexBuffers::new();
        // Even-odd, the default: an opening is the second ring around it.
        // It only fails on numbers that are not finite, which pours never
        // have; what was filled until then is kept.
        let _ = FillTessellator::new().tessellate_path(
            &path.build(),
            &FillOptions::default().with_tolerance(0.1),
            &mut BuffersBuilder::new(&mut out, |v: FillVertex| {
                let p = v.position();
                Point::new(p.x.into(), p.y.into())
            }),
        );
        let triangles: Vec<[Point; 3]> = (out.indices.chunks_exact(3))
            .map(|t| [t[0], t[1], t[2]].map(|i| out.vertices[i as usize]))
            .collect();
        let bounds = (triangles.chunks(CHUNK))
            .filter_map(|c| Rect::from_points(c.iter().flatten().copied()))
            .collect();
        Fill { triangles, bounds }
    }

    fn draw(&self, mesh: &mut Mesh, xf: &Xf, visible: Rect, color: Color32) {
        for (chunk, bounds) in self.triangles.chunks(CHUNK).zip(&self.bounds) {
            if !overlap(*bounds, visible) {
                continue;
            }
            for tri in chunk {
                let base = mesh.vertices.len() as u32;
                mesh.vertices.extend(tri.iter().map(|p| Vertex {
                    pos: xf.to_screen(*p),
                    uv: WHITE_UV,
                    color,
                }));
                mesh.indices.extend([base, base + 1, base + 2]);
            }
        }
    }
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y
}

impl PourGeom {
    fn draw(&self, pour: &Pour, mesh: &mut Mesh, xf: &Xf, visible: Rect, color: Color32) {
        let level = (LEVELS.iter())
            .rposition(|&step| xf.px(step) <= 1.0)
            .unwrap_or(0);
        self.levels[level]
            .get_or_init(|| Fill::new(pour, LEVELS[level]))
            .draw(mesh, xf, visible, color);
    }
}

/// Every pour of the side in view. Pours on inner layers would cover each
/// other and are only shown lit. `skip` leaves out pours drawn lit later.
pub fn draw_board_pours(
    painter: &egui::Painter,
    xf: &Xf,
    scene: &Scene,
    pal: &Palette,
    visible: Rect,
    skip: impl Fn(Option<NetId>) -> bool,
) {
    let color = mix(pal.board_fill, pal.track, POUR_ALPHA);
    let mut mesh = Mesh::default();
    for (pour, geom) in scene.board.pours.iter().zip(&scene.pours) {
        if !pour.layer.is_inner() && pour.layer.side().visible_from(xf.side) && !skip(pour.net) {
            geom.draw(pour, &mut mesh, xf, visible, color);
        }
    }
    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// The pours of `nets`, each in its colour, on every layer: the side in
/// view on top, inner layers fainter, the far side faintest.
pub fn draw_lit_pours(
    painter: &egui::Painter,
    xf: &Xf,
    scene: &Scene,
    nets: &[(NetId, Color32)],
    bg: Color32,
    visible: Rect,
) {
    let strength = |layer: CopperLayer| layer_alpha(layer, xf.side).unwrap_or(FAR_ALPHA);
    let mut pours: Vec<(usize, f32, Color32)> = (nets.iter())
        .flat_map(|&(net, color)| scene.board.net(net).pours.iter().map(move |&i| (i, color)))
        .map(|(i, color)| (i, strength(scene.board.pours[i].layer), color))
        .collect();
    pours.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut mesh = Mesh::default();
    for (i, alpha, color) in pours {
        let color = mix(bg, color, alpha * LIT_ALPHA);
        scene.pours[i].draw(&scene.board.pours[i], &mut mesh, xf, visible, color);
    }
    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(x: f64, y: f64, half: f64) -> Vec<Point> {
        [(-half, -half), (half, -half), (half, half), (-half, half)]
            .map(|(dx, dy)| Point::new(x + dx, y + dy))
            .to_vec()
    }

    fn area(f: &Fill) -> f64 {
        (f.triangles.iter())
            .map(|[a, b, c]| ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() / 2.0)
            .sum()
    }

    #[test]
    fn openings_stay_open_until_they_are_too_small_to_see() {
        let pour = Pour {
            outline: ring(500.0, 500.0, 500.0),
            holes: vec![ring(300.0, 300.0, 100.0), ring(700.0, 700.0, 2.0)],
            layer: CopperLayer::Top,
            net: None,
        };
        let full = Fill::new(&pour, 0.0);
        assert!((area(&full) - (1e6 - 4e4 - 16.0)).abs() < 1.0);
        assert!((area(&Fill::new(&pour, 9.0)) - (1e6 - 4e4)).abs() < 1.0);
        assert!(Fill::new(&pour, 1e4).triangles.is_empty());
        let boxes = Rect::from_points(full.bounds.iter().flat_map(|r| [r.min, r.max])).unwrap();
        assert_eq!(boxes.max, Point::new(1000.0, 1000.0));
    }
}
