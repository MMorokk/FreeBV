//! BVR3 writer. See [`crate::bvr`] for the format.
//!
//! Test points (nails) have no BVR3 representation and are not written.

use std::fmt::Write as _;

use freebv_core::{Board, Mount, Side};

fn side(s: Side) -> &'static str {
    match s {
        Side::Top => "T",
        Side::Bottom => "B",
        Side::Both => "O",
    }
}

/// Formats a coordinate without needless trailing zeros.
fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// Names cannot hold whitespace in BVR3; replace it.
fn token(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join("_")
}

/// Writes `board` as BVR3 text.
pub fn write(board: &Board) -> String {
    let mut out = String::from("BVRAW_FORMAT_3\n");
    for path in &board.outline {
        if board.outline_is_generated {
            break;
        }
        let segs: Vec<String> = path
            .windows(2)
            .map(|w| {
                format!(
                    "{} {} {} {}",
                    num(w[0].x),
                    num(w[0].y),
                    num(w[1].x),
                    num(w[1].y)
                )
            })
            .collect();
        let _ = writeln!(out, "OUTLINE_SEGMENTED {}", segs.join(" "));
    }
    for part in &board.parts {
        let origin = part.origin.unwrap_or_default();
        let _ = writeln!(out, "\nPART_NAME {}", token(&part.name));
        let _ = writeln!(out, "   PART_SIDE {}", side(part.side));
        let _ = writeln!(out, "   PART_ORIGIN {} {}", num(origin.x), num(origin.y));
        let mount = if part.mount == Mount::Smd {
            "SMD"
        } else {
            "TH"
        };
        let _ = writeln!(out, "   PART_MOUNT {mount}");
        if !part.outline.is_empty() {
            let pts: Vec<String> = part
                .outline
                .iter()
                .map(|p| format!("{} {}", num(p.x - origin.x), num(p.y - origin.y)))
                .collect();
            let _ = writeln!(out, "   PART_OUTLINE_RELATIVE {}", pts.join(" "));
        }
        for (i, &pin_id) in part.pins.iter().enumerate() {
            let pin = board.pin(pin_id);
            let rel = pin.position - origin;
            let _ = writeln!(out, "   PIN_ID {}", i + 1);
            let _ = writeln!(out, "      PIN_NUMBER {}", token(&pin.number));
            if let Some(name) = &pin.name {
                let _ = writeln!(out, "      PIN_NAME {}", token(name));
            }
            let _ = writeln!(out, "      PIN_SIDE {}", side(pin.side));
            let _ = writeln!(out, "      PIN_ORIGIN {} {}", num(rel.x), num(rel.y));
            if let Some(r) = pin.radius {
                let _ = writeln!(out, "      PIN_RADIUS {}", num(r));
            }
            if let Some(net) = board.pin_net_name(pin_id) {
                let _ = writeln!(out, "      PIN_NET {}", token(net));
            }
            if let Some(shape) = pin
                .shape
                .as_ref()
                .filter(|s| !matches!(s, freebv_core::PadShape::Circle { .. }))
            {
                let pts: Vec<String> = shape
                    .outline(freebv_core::Point::default())
                    .iter()
                    .map(|p| format!("{} {}", num(p.x), num(p.y)))
                    .collect();
                let _ = writeln!(out, "      PIN_OUTLINE_RELATIVE {}", pts.join(" "));
            }
            out.push_str("   PIN_END\n");
        }
        out.push_str("PART_END\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Format;

    /// Every reader's fixture survives a trip through BVR3 with the same
    /// parts, pins and connectivity.
    #[test]
    fn roundtrip_preserves_connectivity() {
        let sources: [(Format, &str); 2] = [
            (Format::Bvr3, crate::bvr::tests::V3),
            (Format::Brd, crate::brd::tests::SAMPLE),
        ];
        for (format, text) in sources {
            let a = format.parse(text.as_bytes()).unwrap();
            let written = write(&a);
            let b = crate::bvr::parse_v3(written.as_bytes()).unwrap();
            b.validate().unwrap();
            assert_eq!(a.parts.len(), b.parts.len(), "{format}");
            for (pa, pb) in a.parts.iter().zip(&b.parts) {
                assert_eq!(pa.name, pb.name);
                assert_eq!(pa.side, pb.side);
                assert_eq!(pa.mount, pb.mount);
                for (&ia, &ib) in pa.pins.iter().zip(&pb.pins) {
                    let (x, y) = (a.pin(ia), b.pin(ib));
                    assert_eq!(x.number, y.number);
                    assert!(x.position.distance(y.position) < 1e-3);
                    assert_eq!(a.pin_net_name(ia), b.pin_net_name(ib));
                }
            }
            if !a.outline_is_generated {
                assert_eq!(a.outline.len(), b.outline.len(), "{format}");
            }
        }
    }

    #[test]
    fn numbers_are_compact() {
        assert_eq!(num(12.0), "12");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(1.25), "1.25");
    }
}
