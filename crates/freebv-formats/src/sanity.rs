//! The last check on a board just read: every position is a real number
//! and somewhere near a board.
//!
//! A damaged file can still read well and leave one pin a light year away
//! or at "not a number". The viewer sizes its lookup tables from the board's
//! extent, so such a board could use up all memory.

use freebv_core::{Board, PadShape, Point, SilkKind};

/// The farthest position accepted, in mils (254 m). Plugins have the same
/// limit.
const MAX_COORD: f64 = 1.0e7;

fn sane(v: f64) -> bool {
    v.abs() <= MAX_COORD
}

fn sane_point(p: Point) -> bool {
    sane(p.x) && sane(p.y)
}

fn sane_shape(s: &PadShape) -> bool {
    match s {
        PadShape::Circle { radius } => sane(*radius),
        PadShape::Rect {
            width,
            height,
            rotation,
        }
        | PadShape::Oval {
            width,
            height,
            rotation,
        }
        | PadShape::Octagon {
            width,
            height,
            rotation,
        } => sane(*width) && sane(*height) && rotation.is_finite(),
        PadShape::Polygon(points) => points.iter().copied().all(sane_point),
    }
}

/// Says what is out of place, for things the board is wrong without. What
/// it can do without (pad shapes and sizes, part outlines, silkscreen) is
/// dropped where broken, as if the file did not have it.
pub fn check(board: &mut Board) -> Result<(), String> {
    let bad = |what: String| {
        Err(format!(
            "{what} has an impossible position; the file may be damaged"
        ))
    };
    if let Some(p) = board.pins.iter().find(|p| !sane_point(p.position)) {
        return bad(format!("pin {} of {}", p.number, board.part(p.part).name));
    }
    if let Some(n) = board.nails.iter().find(|n| !sane_point(n.position)) {
        return bad(format!("test point {}", n.probe));
    }
    if board.vias.iter().any(|v| !sane_point(v.position)) {
        return bad("a via".into());
    }
    if board.outline.iter().flatten().any(|p| !sane_point(*p)) {
        return bad("the board outline".into());
    }
    let track = |t: &freebv_core::Track| sane_point(t.start) && sane_point(t.end) && sane(t.width);
    if !board.tracks.iter().all(track) {
        return bad("a copper track".into());
    }

    let size = |v: &mut Option<f64>| *v = v.filter(|v| sane(*v));
    for p in &mut board.pins {
        p.shape = p.shape.take().filter(sane_shape);
        size(&mut p.radius);
        size(&mut p.drill);
    }
    for v in &mut board.vias {
        size(&mut v.radius);
        size(&mut v.drill);
    }
    for p in &mut board.parts {
        p.origin = p.origin.filter(|o| sane_point(*o));
        p.rotation = p.rotation.filter(|r| r.is_finite());
        if !p.outline.iter().copied().all(sane_point) {
            p.outline.clear();
        }
    }
    board.silkscreen.retain(|s| {
        sane(s.width)
            && match &s.kind {
                SilkKind::Path(points) => points.iter().copied().all(sane_point),
                SilkKind::Circle { center, radius } => sane_point(*center) && sane(*radius),
                SilkKind::Text(t) => {
                    sane_point(t.position) && sane(t.height) && t.rotation.is_finite()
                }
            }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load, Error};

    const BOARD: &str = "BRDOUT: 4 1000 500\n0 0\n1000 0\n1000 500\n0 500\n\nNETS: 1\n1 GND\n\n\
                         PARTS: 1\nR1 100 100 200 200 0 1\n\nPINS: 2\n150 150 1 1\nX 150 1 1\n";

    #[test]
    fn a_pin_far_away_is_an_error() {
        let with = |x: &str| load(BOARD.replace('X', x).as_bytes());
        assert_eq!(with("180").unwrap().board.pins.len(), 2);
        for x in ["1e18", "nan"] {
            match with(x) {
                Err(Error::Invalid { message, .. }) => {
                    assert!(message.contains("pin 2 of R1"), "{message}")
                }
                // Some readers refuse the number itself.
                Err(Error::Parse { .. }) => {}
                other => panic!("{x}: {other:?}"),
            }
        }
    }

    #[test]
    fn broken_extras_are_dropped() {
        let mut b = load(BOARD.replace('X', "180").as_bytes()).unwrap().board;
        b.pins[0].shape = Some(PadShape::Circle { radius: f64::NAN });
        b.pins[1].radius = Some(1.0e300);
        b.parts[0].outline = vec![Point::new(0.0, f64::INFINITY); 3];
        check(&mut b).unwrap();
        assert_eq!(b.pins[0].shape, None);
        assert_eq!(b.pins[1].radius, None);
        assert!(b.parts[0].outline.is_empty());

        b.vias.push(freebv_core::Via {
            position: Point::new(f64::NAN, 0.0),
            side: freebv_core::Side::Both,
            layers: None,
            net: None,
            radius: None,
            drill: None,
        });
        assert!(check(&mut b).unwrap_err().contains("a via"));
    }
}
