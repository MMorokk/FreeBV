//! Pad shapes, vias and silkscreen.
//!
//! These are optional extras: many boardview formats carry only a pin centre
//! and maybe a radius. CAD exchange formats (GenCAD, and later KiCad, Eagle,
//! ODB++, IPC-2581) also describe the copper shape of each pad, the vias and
//! the silkscreen artwork, and the viewer draws them when present.

use std::f64::consts::{PI, TAU};

use crate::{CopperLayer, NetId, PartId, Point, Rect, Side};

/// Copper shape of a pad, centred on the pin position.
///
/// Sizes are in mils. `rotation` is in degrees counter-clockwise and already
/// includes the part's placement rotation, so the shape is in board
/// orientation like every other coordinate in the model.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PadShape {
    Circle {
        radius: f64,
    },
    Rect {
        width: f64,
        height: f64,
        rotation: f64,
    },
    /// Stadium (a rectangle with fully rounded short ends), often called
    /// oblong, oval or finger.
    Oval {
        width: f64,
        height: f64,
        rotation: f64,
    },
    /// Regular octagon fitted inside a `width` x `height` box, with corners
    /// cut at 45 degrees. Eagle and several older tools use it for
    /// through-hole pads.
    Octagon {
        width: f64,
        height: f64,
        rotation: f64,
    },
    /// Any other outline, as points relative to the pin position in board
    /// orientation. Not repeated at the end.
    Polygon(Vec<Point>),
}

/// Segments used per full turn when curves are turned into polygons.
const CURVE_STEPS: usize = 32;

impl PadShape {
    /// Size of a rectangle's rounded corner in [`PadShape::display_outline`],
    /// as a fraction of its shorter side. A superellipse corner this big
    /// looks about as round as a circular fillet of two thirds the size.
    pub const G2_CORNER: f64 = 0.3;

    /// Outline as a closed polygon around `center` (first point not repeated).
    /// Circles and round ends are approximated with straight segments.
    pub fn outline(&self, center: Point) -> Vec<Point> {
        let local: Vec<Point> = match *self {
            PadShape::Circle { radius } => circle_points(Point::default(), radius, CURVE_STEPS),
            PadShape::Rect {
                width,
                height,
                rotation,
            } => {
                let (w, h) = (width / 2.0, height / 2.0);
                rotate_all(
                    vec![
                        Point::new(-w, -h),
                        Point::new(w, -h),
                        Point::new(w, h),
                        Point::new(-w, h),
                    ],
                    rotation,
                )
            }
            PadShape::Oval {
                width,
                height,
                rotation,
            } => rotate_all(stadium(width, height), rotation),
            PadShape::Octagon {
                width,
                height,
                rotation,
            } => {
                let (w, h) = (width / 2.0, height / 2.0);
                // Cut length from a regular octagon on the short side.
                let c = w.min(h) * (1.0 - (PI / 8.0).tan());
                rotate_all(
                    vec![
                        Point::new(-w + c, -h),
                        Point::new(w - c, -h),
                        Point::new(w, -h + c),
                        Point::new(w, h - c),
                        Point::new(w - c, h),
                        Point::new(-w + c, h),
                        Point::new(-w, h - c),
                        Point::new(-w, -h + c),
                    ],
                    rotation,
                )
            }
            PadShape::Polygon(ref pts) => pts.clone(),
        };
        local.into_iter().map(|p| p + center).collect()
    }

    /// Outline to draw: like [`PadShape::outline`], except that rectangles
    /// get softly rounded corners with continuous curvature (G2, as in a
    /// squircle), so the straight edges flow into the corners without the
    /// visible kink of a circular fillet. Hit tests still use the exact
    /// shape.
    pub fn display_outline(&self, center: Point) -> Vec<Point> {
        match *self {
            PadShape::Rect {
                width,
                height,
                rotation,
            } if width > 0.0 && height > 0.0 => {
                rotate_all(g2_rounded_rect(width, height), rotation)
                    .into_iter()
                    .map(|p| p + center)
                    .collect()
            }
            _ => self.outline(center),
        }
    }

    /// Shape for a pad outline given as points relative to the pin. A
    /// rectangle centred on the pin, at any angle, becomes [`PadShape::Rect`]
    /// (so it is drawn with rounded corners); anything else stays a polygon.
    pub fn from_outline(mut pts: Vec<Point>) -> Option<PadShape> {
        const EPS: f64 = 1e-3;
        if pts.len() > 3 && pts[0].distance(pts[pts.len() - 1]) < EPS {
            pts.pop();
        }
        if pts.len() < 3 {
            return None;
        }
        if pts.len() == 4 {
            let e = |i: usize| pts[(i + 1) % 4] - pts[i];
            let dot = |a: Point, b: Point| a.x * b.x + a.y * b.y;
            let (a, b) = (e(0), e(1));
            let (la, lb) = (a.length(), b.length());
            let tol = EPS * la.max(lb).max(1.0);
            let square_corners =
                (0..4).all(|i| dot(e(i), e((i + 1) % 4)).abs() <= tol * la.max(lb));
            let parallelogram = (e(0) + e(2)).length() <= tol && (e(1) + e(3)).length() <= tol;
            let centre = Point::new(
                pts.iter().map(|p| p.x).sum::<f64>() / 4.0,
                pts.iter().map(|p| p.y).sum::<f64>() / 4.0,
            );
            if la > 0.0 && lb > 0.0 && square_corners && parallelogram && centre.length() <= tol {
                let mut rotation = a.y.atan2(a.x).to_degrees();
                // Prefer the smallest angle: 0 for axis-aligned pads.
                let (mut width, mut height) = (la, lb);
                while rotation > 45.0 + 1e-9 {
                    rotation -= 90.0;
                    std::mem::swap(&mut width, &mut height);
                }
                while rotation <= -45.0 - 1e-9 {
                    rotation += 90.0;
                    std::mem::swap(&mut width, &mut height);
                }
                if rotation.abs() < 1e-6 {
                    rotation = 0.0;
                }
                return Some(PadShape::Rect {
                    width,
                    height,
                    rotation,
                });
            }
        }
        Some(PadShape::Polygon(pts))
    }

    /// Distance from the centre to the farthest point of the shape.
    pub fn extent(&self) -> f64 {
        match *self {
            PadShape::Circle { radius } => radius,
            PadShape::Rect { width, height, .. } | PadShape::Octagon { width, height, .. } => {
                width.hypot(height) / 2.0
            }
            PadShape::Oval { width, height, .. } => width.max(height) / 2.0,
            PadShape::Polygon(ref pts) => pts.iter().map(|p| p.length()).fold(0.0, f64::max),
        }
    }

    /// Half the smallest dimension: the radius of a round pad of similar
    /// size, for formats and code paths that only know about radii.
    pub fn equivalent_radius(&self) -> f64 {
        match *self {
            PadShape::Circle { radius } => radius,
            PadShape::Rect { width, height, .. }
            | PadShape::Oval { width, height, .. }
            | PadShape::Octagon { width, height, .. } => width.min(height) / 2.0,
            PadShape::Polygon(ref pts) => {
                // Distance from the centre to the nearest edge.
                if pts.len() < 3 {
                    return 0.0;
                }
                self.edge_distance(Point::default())
            }
        }
    }

    /// A roomy circle inside the pad, for text: its middle relative to the
    /// pin and its radius. `None` when the pin's own position is already a
    /// good spot. Only polygons can need one: their pin may sit at an edge
    /// or outside the copper. The circle is found by sampling, so it is
    /// close to the largest one, not exact.
    pub fn label_circle(&self) -> Option<(Point, f64)> {
        const STEPS: usize = 16;
        /// The pin is good enough with this share of the best radius.
        const GOOD: f64 = 0.6;
        /// How much radius to give up to be nearer the pad's middle.
        const PULL: f64 = 0.1;
        let PadShape::Polygon(pts) = self else {
            return None;
        };
        let bounds = Rect::from_points(pts.iter().copied())?;
        let room = |p: Point| {
            if point_in_polygon(pts, p) {
                self.edge_distance(p)
            } else {
                0.0
            }
        };
        let middle = bounds.center();
        let mut best = (middle, room(middle));
        let mut best_score = best.1;
        for i in 0..STEPS * STEPS {
            let at = |k: usize, lo: f64, size: f64| lo + size * (k as f64 + 0.5) / STEPS as f64;
            let p = Point::new(
                at(i % STEPS, bounds.min.x, bounds.width()),
                at(i / STEPS, bounds.min.y, bounds.height()),
            );
            let r = room(p);
            let score = r - PULL * p.distance(middle);
            if r > 0.0 && (best.1 <= 0.0 || score > best_score) {
                best = (p, r);
                best_score = score;
            }
        }
        (best.1 > 0.0 && room(Point::default()) < GOOD * best.1).then_some(best)
    }

    /// Distance from `p` to the nearest edge of a polygon.
    fn edge_distance(&self, p: Point) -> f64 {
        let PadShape::Polygon(pts) = self else {
            return 0.0;
        };
        let n = pts.len();
        (0..n)
            .map(|i| distance_to_segment(p, pts[i], pts[(i + 1) % n]))
            .fold(f64::INFINITY, f64::min)
    }

    /// True if `p` lies inside the pad placed at `center`.
    pub fn contains(&self, center: Point, p: Point) -> bool {
        let d = p - center;
        match *self {
            PadShape::Circle { radius } => d.length() <= radius,
            PadShape::Rect {
                width,
                height,
                rotation,
            } => {
                let l = d.rotated(-rotation);
                l.x.abs() <= width / 2.0 && l.y.abs() <= height / 2.0
            }
            PadShape::Oval {
                width,
                height,
                rotation,
            } => {
                let l = d.rotated(-rotation);
                let (w, h) = (width / 2.0, height / 2.0);
                let r = w.min(h);
                let (cx, cy) = ((w - r).max(0.0), (h - r).max(0.0));
                let q = Point::new((l.x.abs() - cx).max(0.0), (l.y.abs() - cy).max(0.0));
                q.length() <= r
            }
            PadShape::Octagon { .. } | PadShape::Polygon(_) => {
                point_in_polygon(&self.outline(Point::default()), d)
            }
        }
    }
}

fn rotate_all(pts: Vec<Point>, degrees: f64) -> Vec<Point> {
    if degrees == 0.0 {
        return pts;
    }
    pts.into_iter().map(|p| p.rotated(degrees)).collect()
}

/// Exponent of the superellipse corners. Anything above 2 has zero
/// curvature where it meets the straight edges (G2 continuity); 4 is the
/// classic squircle.
const G2_EXPONENT: f64 = 4.0;
/// Points per corner, ends included.
const G2_STEPS: usize = 8;

/// Rectangle centred on the origin with superellipse corners, counter-
/// clockwise from the right edge's top end. First point not repeated.
fn g2_rounded_rect(width: f64, height: f64) -> Vec<Point> {
    let (w, h) = (width / 2.0, height / 2.0);
    let r = width.min(height) * PadShape::G2_CORNER;
    let pow = 2.0 / G2_EXPONENT;
    let mut pts: Vec<Point> = Vec::with_capacity(4 * (G2_STEPS + 1));
    for (k, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        let c = Point::new(sx * (w - r), sy * (h - r));
        for i in 0..=G2_STEPS {
            let t = (k as f64 + i as f64 / G2_STEPS as f64) * PI / 2.0;
            let (s, co) = t.sin_cos();
            let d = Point::new(
                co.signum() * co.abs().powf(pow),
                s.signum() * s.abs().powf(pow),
            );
            let p = Point::new(c.x + r * d.x, c.y + r * d.y);
            if pts.last().map_or(true, |l| l.distance(p) > 1e-9) {
                pts.push(p);
            }
        }
    }
    if pts.len() > 1 && pts[0].distance(pts[pts.len() - 1]) <= 1e-9 {
        pts.pop();
    }
    pts
}

/// `steps` points evenly spaced on a circle, counter-clockwise from +X.
pub fn circle_points(center: Point, radius: f64, steps: usize) -> Vec<Point> {
    (0..steps)
        .map(|i| {
            let a = TAU * i as f64 / steps as f64;
            Point::new(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect()
}

/// Stadium outline centred on the origin, long axis along X if wider.
fn stadium(width: f64, height: f64) -> Vec<Point> {
    let (w, h) = (width / 2.0, height / 2.0);
    let r = w.min(h);
    let half = CURVE_STEPS / 2;
    let arc = |c: Point, start: f64| {
        (0..=half).map(move |i| {
            let a = start + PI * i as f64 / half as f64;
            Point::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
    };
    if w >= h {
        let d = w - r;
        arc(Point::new(d, 0.0), -PI / 2.0)
            .chain(arc(Point::new(-d, 0.0), PI / 2.0))
            .collect()
    } else {
        let d = h - r;
        arc(Point::new(0.0, d), 0.0)
            .chain(arc(Point::new(0.0, -d), PI))
            .collect()
    }
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0);
    p.distance(Point::new(a.x + ab.x * t, a.y + ab.y * t))
}

/// Even-odd point in polygon test.
pub fn point_in_polygon(poly: &[Point], p: Point) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// A plated hole joining copper layers, not belonging to any part.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Via {
    pub position: Point,
    /// `Both` for a through via. Blind vias give the outer side they reach.
    /// Buried vias ([`Via::is_buried`]) say `Both`, like inner tracks.
    pub side: Side,
    /// First and last copper layer of a blind or buried via, from the top.
    /// `None` for through vias, and when the file does not say.
    #[serde(default)]
    pub layers: Option<(CopperLayer, CopperLayer)>,
    pub net: Option<NetId>,
    /// Copper pad radius in mils, when known.
    pub radius: Option<f64>,
    /// Drill diameter in mils, when known.
    pub drill: Option<f64>,
}

impl Via {
    /// Joins inner layers only: it shows on neither side of the board.
    pub fn is_buried(&self) -> bool {
        matches!(self.layers, Some((a, b)) if a.is_inner() && b.is_inner())
    }
}

/// One piece of silkscreen artwork.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Silk {
    /// `Top` or `Bottom`.
    pub side: Side,
    /// The part this artwork belongs to, if it came from a footprint.
    pub part: Option<PartId>,
    /// Stroke width in mils. `0` means "thinnest visible line".
    pub width: f64,
    pub kind: SilkKind,
}

/// Geometry of a [`Silk`] item. Coordinates are absolute board mils.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SilkKind {
    /// Open or closed polyline. A closed one repeats its first point.
    Path(Vec<Point>),
    Circle {
        center: Point,
        radius: f64,
    },
    Text(SilkText),
}

/// A silkscreen string, such as a reference designator or a value.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SilkText {
    pub text: String,
    /// Anchor of the text. Formats differ on where the anchor is; viewers
    /// centre the text on it.
    pub position: Point,
    /// Character height in mils.
    pub height: f64,
    /// Degrees counter-clockwise.
    pub rotation: f64,
    /// Written mirrored, as bottom-side text usually is.
    pub mirrored: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_go_inside_polygons_that_miss_their_pin() {
        let polygon = |pts: &[(f64, f64)]| {
            PadShape::Polygon(pts.iter().map(|&(x, y)| Point::new(x, y)).collect())
        };
        // A 40 x 20 pad whose pin sits on its left edge.
        let side = polygon(&[(0.0, -10.0), (40.0, -10.0), (40.0, 10.0), (0.0, 10.0)]);
        assert_eq!(side.label_circle(), Some((Point::new(20.0, 0.0), 10.0)));
        // A U whose pin sits in the gap: the label goes on the copper.
        let u = polygon(&[
            (-20.0, -20.0),
            (20.0, -20.0),
            (20.0, 20.0),
            (10.0, 20.0),
            (10.0, -5.0),
            (-10.0, -5.0),
            (-10.0, 20.0),
            (-20.0, 20.0),
        ]);
        let (p, r) = u.label_circle().unwrap();
        assert!(u.contains(Point::default(), p) && r > 5.0, "{p:?} {r}");
        // A pin well inside its pad keeps its label.
        let good = polygon(&[(-20.0, -10.0), (25.0, -10.0), (20.0, 10.0), (-20.0, 10.0)]);
        assert_eq!(good.label_circle(), None);
        assert_eq!(PadShape::Circle { radius: 5.0 }.label_circle(), None);
    }

    #[test]
    fn g2_rect_stays_inside_and_touches_edges() {
        let r = PadShape::Rect {
            width: 25.0,
            height: 170.0,
            rotation: 0.0,
        };
        let pts = r.display_outline(Point::new(100.0, 50.0));
        assert!(pts.len() > 8);
        for p in &pts {
            let d = *p - Point::new(100.0, 50.0);
            assert!(d.x.abs() <= 12.5 + 1e-9 && d.y.abs() <= 85.0 + 1e-9);
        }
        // Reaches every edge, and the corner is cut.
        let max_x = pts.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        let max_y = pts.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!((max_x - 112.5).abs() < 1e-9 && (max_y - 135.0).abs() < 1e-9);
        assert!(!pts
            .iter()
            .any(|p| (p.x - 112.5).abs() < 1e-6 && (p.y - 135.0).abs() < 1e-6));
        // Convex and counter-clockwise.
        let n = pts.len();
        for i in 0..n {
            let (a, b, c) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
            let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
            assert!(cross >= -1e-9, "not convex at {i}");
        }
    }

    #[test]
    fn g2_corner_has_no_curvature_jump() {
        // The step angle next to a straight edge is much smaller than in
        // the middle of the corner (a circular fillet turns evenly).
        let pts = g2_rounded_rect(100.0, 100.0);
        let turn = |i: usize| {
            let n = pts.len();
            let (a, b, c) = (pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
            let u = (b - a).rotated(0.0);
            let v = c - b;
            (u.x * v.y - u.y * v.x).atan2(u.x * v.x + u.y * v.y)
        };
        assert!(turn(0) < turn(G2_STEPS / 2 - 1) * 0.6);
    }

    #[test]
    fn outline_to_rect() {
        let p = Point::new;
        let r = PadShape::from_outline(vec![
            p(12.5, 85.0),
            p(12.5, -85.0),
            p(-12.5, -85.0),
            p(-12.5, 85.0),
        ]);
        let Some(PadShape::Rect {
            width,
            height,
            rotation,
        }) = r
        else {
            panic!("not a rect: {r:?}");
        };
        assert_eq!(rotation, 0.0);
        assert!((width - 25.0).abs() < 1e-9 && (height - 170.0).abs() < 1e-9);

        // Rotated 30 degrees.
        let pts: Vec<Point> = [p(-10.0, -4.0), p(10.0, -4.0), p(10.0, 4.0), p(-10.0, 4.0)]
            .into_iter()
            .map(|q| q.rotated(30.0))
            .collect();
        let Some(PadShape::Rect {
            width,
            height,
            rotation,
        }) = PadShape::from_outline(pts)
        else {
            panic!();
        };
        assert!(
            (rotation - 30.0).abs() < 1e-6
                && (width - 20.0).abs() < 1e-6
                && (height - 8.0).abs() < 1e-6
        );

        // Off-centre rectangles and other polygons stay polygons.
        let off =
            PadShape::from_outline(vec![p(0.0, 0.0), p(10.0, 0.0), p(10.0, 5.0), p(0.0, 5.0)]);
        assert!(matches!(off, Some(PadShape::Polygon(ref v)) if v.len() == 4));
        let tri = PadShape::from_outline(vec![p(0.0, 5.0), p(-5.0, -5.0), p(5.0, -5.0)]);
        assert!(matches!(tri, Some(PadShape::Polygon(_))));
        assert_eq!(PadShape::from_outline(vec![p(0.0, 0.0), p(1.0, 1.0)]), None);
    }

    #[test]
    fn rect_contains_respects_rotation() {
        let r = PadShape::Rect {
            width: 40.0,
            height: 10.0,
            rotation: 90.0,
        };
        let c = Point::new(100.0, 100.0);
        assert!(r.contains(c, Point::new(100.0, 118.0)));
        assert!(!r.contains(c, Point::new(118.0, 100.0)));
        assert_eq!(r.outline(c).len(), 4);
        assert!((r.equivalent_radius() - 5.0).abs() < 1e-9);
        assert!((r.extent() - 40f64.hypot(10.0) / 2.0).abs() < 1e-9);
    }

    #[test]
    fn oval_and_octagon() {
        let o = PadShape::Oval {
            width: 60.0,
            height: 20.0,
            rotation: 0.0,
        };
        assert!(o.contains(Point::default(), Point::new(29.0, 0.0)));
        assert!(!o.contains(Point::default(), Point::new(29.0, 9.0)));
        let pts = o.outline(Point::default());
        let r = Rect::from_points(pts).unwrap();
        assert!((r.width() - 60.0).abs() < 1e-6 && (r.height() - 20.0).abs() < 1e-6);

        let tall = PadShape::Oval {
            width: 20.0,
            height: 60.0,
            rotation: 0.0,
        };
        let r = Rect::from_points(tall.outline(Point::default())).unwrap();
        assert!((r.height() - 60.0).abs() < 1e-6);

        let oct = PadShape::Octagon {
            width: 50.0,
            height: 50.0,
            rotation: 0.0,
        };
        let pts = oct.outline(Point::default());
        assert_eq!(pts.len(), 8);
        // Regular: all edges the same length.
        let edges: Vec<f64> = (0..8).map(|i| pts[i].distance(pts[(i + 1) % 8])).collect();
        assert!(
            edges.iter().all(|e| (e - edges[0]).abs() < 1e-6),
            "{edges:?}"
        );
        assert!(oct.contains(Point::default(), Point::new(20.0, 0.0)));
        assert!(!oct.contains(Point::default(), Point::new(24.0, 24.0)));
    }

    #[test]
    fn polygon_radius() {
        let sq = PadShape::Polygon(vec![
            Point::new(-10.0, -10.0),
            Point::new(10.0, -10.0),
            Point::new(10.0, 10.0),
            Point::new(-10.0, 10.0),
        ]);
        assert!((sq.equivalent_radius() - 10.0).abs() < 1e-9);
        assert!(sq.contains(Point::new(5.0, 5.0), Point::new(14.0, 14.0)));
        assert!(!sq.contains(Point::new(5.0, 5.0), Point::new(16.0, 5.0)));
    }

    use crate::Rect;
}
