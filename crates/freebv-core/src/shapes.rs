//! Pad shapes, vias and silkscreen.
//!
//! These are optional extras: many boardview formats carry only a pin centre
//! and maybe a radius. CAD exchange formats (GenCAD, and later KiCad, Eagle,
//! ODB++, IPC-2581) also describe the copper shape of each pad, the vias and
//! the silkscreen artwork, and the viewer draws them when present.

use std::f64::consts::{PI, TAU};

use crate::{NetId, PartId, Point, Side};

/// Copper shape of a pad, centred on the pin position.
///
/// Sizes are in mils. `rotation` is in degrees counter-clockwise and already
/// includes the part's placement rotation, so the shape is in board
/// orientation like every other coordinate in the model.
#[derive(Debug, Clone, PartialEq)]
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
                let n = pts.len();
                if n < 3 {
                    return 0.0;
                }
                (0..n)
                    .map(|i| distance_to_segment(Point::default(), pts[i], pts[(i + 1) % n]))
                    .fold(f64::INFINITY, f64::min)
            }
        }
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
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    pub position: Point,
    /// `Both` for a through via. Blind vias give the outer side they reach.
    pub side: Side,
    pub net: Option<NetId>,
    /// Copper pad radius in mils, when known.
    pub radius: Option<f64>,
    /// Drill diameter in mils, when known.
    pub drill: Option<f64>,
}

/// One piece of silkscreen artwork.
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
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
#[derive(Debug, Clone, PartialEq)]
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
