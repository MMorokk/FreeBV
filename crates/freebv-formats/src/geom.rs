//! Geometry helpers shared by the CAD format parsers.

use freebv_core::Point;

/// Millimetres to mils.
pub const MM: f64 = 1000.0 / 25.4;

/// Points along an arc around `center` from `start_deg`, sweeping
/// `sweep_deg` (positive is counter-clockwise). Includes both ends, with
/// roughly one point every 10 degrees.
pub fn arc_sweep(center: Point, radius: f64, start_deg: f64, sweep_deg: f64) -> Vec<Point> {
    let steps = ((sweep_deg.abs() / 10.0).ceil() as usize).clamp(2, 72);
    (0..=steps)
        .map(|i| {
            let a = (start_deg + sweep_deg * i as f64 / steps as f64).to_radians();
            Point::new(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect()
}

/// Arc from `start` around `center` by `sweep_deg` (positive is
/// counter-clockwise).
pub fn arc_from(center: Point, start: Point, sweep_deg: f64) -> Vec<Point> {
    let r = start.distance(center);
    let a0 = (start.y - center.y).atan2(start.x - center.x).to_degrees();
    let mut pts = arc_sweep(center, r, a0, sweep_deg);
    pts[0] = start;
    pts
}

/// Arc through three points. Falls back to a straight line when the points
/// are (nearly) collinear.
pub fn arc_through(start: Point, mid: Point, end: Point) -> Vec<Point> {
    let Some(c) = circle_center(start, mid, end) else {
        return vec![start, end];
    };
    let ang = |p: Point| (p.y - c.y).atan2(p.x - c.x).to_degrees();
    let (a0, am, a1) = (ang(start), ang(mid), ang(end));
    let norm = |a: f64| a.rem_euclid(360.0);
    // Counter-clockwise sweep from start to end, and whether mid lies on it.
    let ccw = norm(a1 - a0);
    let sweep = if norm(am - a0) <= ccw {
        ccw
    } else {
        ccw - 360.0
    };
    let mut pts = arc_sweep(c, start.distance(c), a0, sweep);
    pts[0] = start;
    *pts.last_mut().unwrap() = end;
    pts
}

fn circle_center(a: Point, b: Point, c: Point) -> Option<Point> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (
        a.x * a.x + a.y * a.y,
        b.x * b.x + b.y * b.y,
        c.x * c.x + c.y * c.y,
    );
    Some(Point::new(
        (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d,
        (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d,
    ))
}

/// Consecutive pairs of a path, as segments.
pub fn segments(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    points.windows(2).map(|w| (w[0], w[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Point, x: f64, y: f64) -> bool {
        (a.x - x).abs() < 1e-6 && (a.y - y).abs() < 1e-6
    }

    #[test]
    fn three_point_arcs_go_through_mid() {
        // Counter-clockwise quarter circles either way round.
        let pts = arc_through(
            Point::new(1.0, 0.0),
            Point::new(0.0, 1.0),
            Point::new(-1.0, 0.0),
        );
        assert!(pts.iter().all(|p| p.y >= -1e-9));
        let pts = arc_through(
            Point::new(1.0, 0.0),
            Point::new(0.0, -1.0),
            Point::new(-1.0, 0.0),
        );
        assert!(pts.iter().all(|p| p.y <= 1e-9));
        assert!(near(pts[pts.len() - 1], -1.0, 0.0));
    }

    #[test]
    fn sweep_from_start() {
        let pts = arc_from(Point::new(0.0, 0.0), Point::new(2.0, 0.0), -90.0);
        assert!(near(pts[pts.len() - 1], 0.0, -2.0));
    }
}
