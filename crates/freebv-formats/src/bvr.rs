//! Boardview Raw (BVR), an open text format. Two versions exist.
//!
//! **BVR 1** (`BVRAW_FORMAT_1`) is tab-separated with three sections, each
//! followed by one column-header line. Coordinates are inches.
//!
//! ```text
//! <<Layout>>    "x y" or "x,y" outline points
//! <<Pin>>       part (T|B) id pin_name x y layer net [probe]
//! <<Nail>>      probe x y type grid (T|B) net_id net
//! ```
//!
//! **BVR 3** (`BVRAW_FORMAT_3`) is a keyword-per-line format in mils:
//!
//! ```text
//! PART_NAME R1
//!  PART_SIDE T            (T, B, or O for both)
//!  PART_ORIGIN x y
//!  PART_MOUNT SMD         (SMD or TH)
//!  PIN_ID 1
//!   PIN_NUMBER 1
//!   PIN_NAME VCC
//!   PIN_SIDE T
//!   PIN_ORIGIN x y        (relative to PART_ORIGIN)
//!   PIN_RADIUS r
//!   PIN_NET VCC
//!   PIN_OUTLINE_RELATIVE x y x y ...   (pad copper, relative to the pin)
//!  PIN_END
//! PART_END
//! OUTLINE_POINTS x y x y ...
//! OUTLINE_SEGMENTED x1 y1 x2 y2 x1 y1 x2 y2 ...
//! ```
//!
//! `PART_OUTLINE_RELATIVE` comes in two shapes: a polygon, or (as exported
//! by some tools) loose line segments `x1 y1 x2 y2 ...` that chain into a
//! closed outline. `PART_OUTLINE_DISABLE` hides the part's outline.
//! `PIN_OUTLINE_RELATIVE` gives the pad's real shape, usually a rectangle;
//! `PIN_RADIUS` is then only a rough size (often half the longer side, so a
//! long thin ground pad would become a huge circle). Files mark some pads
//! `PIN_OUTLINE_DISABLE`, but viewers still draw those with their outline.

use std::collections::HashMap;

use freebv_core::{Board, BoardBuilder, Mount, PadShape, PartId, PartSpec, PinSpec, Point, Side};

use crate::text::{contains, decode_text, numbered_lines, parse_float, parse_int};
use crate::{Error, Format};

const INCH: f64 = 1000.0;

pub fn is_v1(bytes: &[u8]) -> bool {
    contains(bytes, b"BVRAW_FORMAT_1")
}

pub fn is_v3(bytes: &[u8]) -> bool {
    contains(bytes, b"BVRAW_FORMAT_3")
}

fn tb_side(s: &str) -> Side {
    if s == "(T)" {
        Side::Top
    } else {
        Side::Bottom
    }
}

/// Parses BVR 1.
pub fn parse_v1(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);
    #[derive(PartialEq)]
    enum Block {
        None,
        Layout,
        Pin,
        Nail,
    }
    let mut block = Block::None;
    let mut b = BoardBuilder::new();
    let mut outline = Vec::new();
    // Parts by name: a part's pins need not be on consecutive lines.
    let mut parts: HashMap<String, PartId> = HashMap::new();

    for (_, line) in numbered_lines(&text) {
        match line {
            "<<Layout>>" => {
                block = Block::Layout;
                continue;
            }
            "<<Pin>>" => {
                block = Block::Pin;
                continue;
            }
            "<<Nail>>" => {
                block = Block::Nail;
                continue;
            }
            _ => {}
        }
        // Header lines and anything else that does not have the expected
        // numeric fields are skipped.
        match block {
            Block::None => {}
            Block::Layout => {
                let t: Vec<&str> = line
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|s| !s.is_empty())
                    .collect();
                if let [x, y] = t[..] {
                    if let (Some(x), Some(y)) = (parse_float(x), parse_float(y)) {
                        outline.push(Point::new(x * INCH, y * INCH));
                    }
                }
            }
            Block::Pin => {
                let t: Vec<&str> = line.split_whitespace().collect();
                if t.len() < 7 {
                    continue;
                }
                let (Some(x), Some(y)) = (parse_float(t[4]), parse_float(t[5])) else {
                    continue;
                };
                if parse_int(t[2]).is_none() {
                    continue;
                }
                let part = match parts.get(t[0]) {
                    Some(&id) => id,
                    None => {
                        let id = b.add_part(PartSpec::new(t[0], tb_side(t[1])));
                        parts.insert(t[0].to_owned(), id);
                        id
                    }
                };
                b.add_pin(
                    part,
                    PinSpec {
                        number: t[3].to_owned(),
                        position: Point::new(x * INCH, y * INCH),
                        net: t.get(7).map(|s| s.to_string()),
                        probe: t.get(8).and_then(|s| parse_int(s)).map(|p| p as i32),
                        ..Default::default()
                    },
                );
            }
            Block::Nail => {
                let t: Vec<&str> = line.split_whitespace().collect();
                if t.len() < 8 {
                    continue;
                }
                let probe = parse_int(t[0].trim_start_matches(|c: char| !c.is_ascii_digit()));
                if let (Some(probe), Some(x), Some(y)) =
                    (probe, parse_float(t[1]), parse_float(t[2]))
                {
                    b.add_nail(
                        probe.max(0) as u32,
                        Point::new(x * INCH, y * INCH),
                        tb_side(t[5]),
                        Some(t[7]),
                    );
                }
            }
        }
    }
    if outline.len() >= 2 {
        b.add_outline_path(outline);
    }
    Ok(b.finish())
}

fn bvr3_side(s: &str) -> Side {
    match s {
        "T" => Side::Top,
        "B" => Side::Bottom,
        _ => Side::Both,
    }
}

fn numbers(s: &str) -> Vec<f64> {
    s.split_whitespace().map_while(parse_float).collect()
}

fn pairs(v: &[f64]) -> Vec<Point> {
    v.chunks_exact(2).map(|c| Point::new(c[0], c[1])).collect()
}

/// Joins loose segments into as few paths as possible by matching end points.
/// Segments may be stored in either direction.
pub(crate) fn chain_segments(mut segs: Vec<(Point, Point)>) -> Vec<Vec<Point>> {
    const EPS: f64 = 1e-6;
    let close = |a: Point, b: Point| a.distance(b) <= EPS;
    // Removes a segment touching `at` and returns its other end.
    let take = |segs: &mut Vec<(Point, Point)>, at: Point| {
        let i = segs
            .iter()
            .position(|(p, q)| close(*p, at) || close(*q, at))?;
        let (p, q) = segs.swap_remove(i);
        Some(if close(p, at) { q } else { p })
    };
    let mut paths = Vec::new();
    while let Some((a, b)) = segs.pop() {
        let mut path = vec![a, b];
        while !close(path[0], path[path.len() - 1]) {
            if let Some(next) = take(&mut segs, path[path.len() - 1]) {
                path.push(next);
            } else if let Some(prev) = take(&mut segs, path[0]) {
                path.insert(0, prev);
            } else {
                break;
            }
        }
        paths.push(path);
    }
    paths
}

/// Reads `PART_OUTLINE_RELATIVE`: a polygon, or line segments when the
/// numbers chain into closed loops as segments.
fn part_outline(v: &[f64]) -> Vec<Point> {
    if v.len() >= 12 && v.len() % 4 == 0 {
        let segs: Vec<(Point, Point)> = v
            .chunks_exact(4)
            .map(|c| (Point::new(c[0], c[1]), Point::new(c[2], c[3])))
            .collect();
        let paths = chain_segments(segs);
        if let [path] = &paths[..] {
            if path.len() >= 4 && path[0].distance(path[path.len() - 1]) <= 1e-6 {
                let mut path = path.clone();
                path.pop();
                return path;
            }
        }
    }
    pairs(v)
}

#[derive(Default)]
struct PendingPin {
    spec: PinSpec,
    relative: Option<Point>,
}

/// Parses BVR 3.
pub fn parse_v3(bytes: &[u8]) -> Result<Board, Error> {
    const F: Format = Format::Bvr3;
    let text = decode_text(bytes);
    let mut b = BoardBuilder::new();
    let mut part: Option<PartSpec> = None;
    let mut outline_disabled = false;
    let mut pins: Vec<PendingPin> = Vec::new();
    let mut pin = PendingPin::default();
    let mut segments = Vec::new();

    for (n, line) in numbered_lines(&text) {
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let need_part = |p: &mut Option<PartSpec>| -> Result<(), Error> {
            if p.is_none() {
                return Err(Error::Parse {
                    format: F,
                    line: n,
                    message: format!("{key} outside a part"),
                });
            }
            Ok(())
        };
        match key {
            "PART_NAME" => {
                part = Some(PartSpec::new(rest, Side::Top));
                outline_disabled = false;
                pins.clear();
            }
            "PART_SIDE" => {
                need_part(&mut part)?;
                if let Some(p) = part.as_mut() {
                    p.side = bvr3_side(rest);
                }
            }
            "PART_ORIGIN" => {
                need_part(&mut part)?;
                if let (Some(p), [x, y, ..]) = (part.as_mut(), &numbers(rest)[..]) {
                    let (x, y) = (*x, *y);
                    p.origin = Some(Point::new(x, y));
                }
            }
            "PART_MOUNT" => {
                need_part(&mut part)?;
                if let Some(p) = part.as_mut() {
                    p.mount = if rest == "SMD" {
                        Mount::Smd
                    } else {
                        Mount::ThroughHole
                    };
                }
            }
            "PART_OUTLINE_RELATIVE" => {
                need_part(&mut part)?;
                if let Some(p) = part.as_mut() {
                    p.outline = part_outline(&numbers(rest));
                }
            }
            "PART_OUTLINE_DISABLE" => outline_disabled = true,
            "PIN_OUTLINE_RELATIVE" => {
                pin.spec.shape = PadShape::from_outline(pairs(&numbers(rest)))
            }
            "PIN_ID" | "PIN_TYPE" | "PIN_COMMENT" | "PIN_OUTLINE_DISABLE" => {}
            "PIN_NUMBER" => pin.spec.number = rest.to_owned(),
            "PIN_NAME" => pin.spec.name = Some(rest.to_owned()),
            "PIN_SIDE" => pin.spec.side = Some(bvr3_side(rest)),
            "PIN_ORIGIN" => {
                if let [x, y, ..] = numbers(rest)[..] {
                    pin.relative = Some(Point::new(x, y));
                }
            }
            "PIN_RADIUS" => pin.spec.radius = parse_float(rest),
            "PIN_NET" => pin.spec.net = Some(rest.to_owned()),
            "PIN_END" => {
                need_part(&mut part)?;
                if pin.spec.shape.is_some() {
                    // The outline is the real size; let it set the radius.
                    pin.spec.radius = None;
                }
                pins.push(std::mem::take(&mut pin));
            }
            "PART_END" => {
                let Some(mut spec) = part.take() else {
                    return Err(Error::Parse {
                        format: F,
                        line: n,
                        message: "PART_END without PART_NAME".into(),
                    });
                };
                let origin = spec.origin.unwrap_or_default();
                if outline_disabled {
                    spec.outline.clear();
                }
                for p in spec.outline.iter_mut() {
                    *p = *p + origin;
                }
                let id = b.add_part(spec);
                for mut p in pins.drain(..) {
                    p.spec.position = origin + p.relative.unwrap_or_default();
                    b.add_pin(id, p.spec);
                }
            }
            "OUTLINE_POINTS" => b.add_outline_path(pairs(&numbers(rest))),
            "OUTLINE_SEGMENTED" => {
                let v = numbers(rest);
                segments.extend(
                    v.chunks_exact(4)
                        .map(|c| (Point::new(c[0], c[1]), Point::new(c[2], c[3]))),
                );
            }
            _ => {} // BVRAW_FORMAT_3 and unknown keys
        }
    }
    if part.is_some() {
        return Err(Error::invalid(
            F,
            "file ends inside a part (missing PART_END)",
        ));
    }
    for path in chain_segments(segments) {
        b.add_outline_path(path);
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const V1: &str = "BVRAW_FORMAT_1
<<Layout>>
X\tY
0.0,0.0
2.0,0.0
2.0,1.0
0.0,1.0
<<Pin>>
Part\tSide\tId\tName\tX\tY\tLayer\tNet\tProbe
R1\t(T)\t1\t1\t0.100\t0.100\t1\tVCC\t3
R1\t(T)\t2\t2\t0.200\t0.100\t1\tGND\t4
U1\t(B)\t1\tA1\t1.000\t0.500\t2\tVCC\t3
<<Nail>>
Probe\tX\tY\tType\tGrid\tSide\tNetId\tNet
$3\t0.100\t0.100\t1\tA1\t(T)\t#1\tVCC
";

    #[test]
    fn parses_v1() {
        assert_eq!(crate::detect(V1.as_bytes()), Some(Format::Bvr1));
        let board = parse_v1(V1.as_bytes()).unwrap();
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets, s.nails), (2, 3, 2, 1));
        let u1 = board.find_part("U1").unwrap();
        assert_eq!(board.part(u1).side, Side::Bottom);
        let a1 = board.find_pin(u1, "A1").unwrap();
        assert_eq!(board.pin(a1).position, Point::new(1000.0, 500.0));
        assert_eq!(board.outline[0].len(), 4);
        assert!(!board.outline_is_generated);
    }

    #[test]
    fn v1_pins_of_a_part_need_not_be_consecutive() {
        let text = "BVRAW_FORMAT_1
<<Pin>>
Part\tSide\tId\tName\tX\tY\tLayer\tNet\tProbe
R1\t(T)\t1\t1\t0.100\t0.100\t1\tVCC\t3
U1\t(B)\t1\tA1\t1.000\t0.500\t2\tVCC\t3
R1\t(T)\t2\t2\t0.200\t0.100\t1\tGND\t4
";
        let board = parse_v1(text.as_bytes()).unwrap();
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins), (2, 3));
        let r1 = board.find_part("R1").unwrap();
        assert!(board.find_pin(r1, "1").is_some());
        assert!(board.find_pin(r1, "2").is_some());
    }

    pub(crate) const V3: &str = "BVRAW_FORMAT_3
OUTLINE_SEGMENTED 0 0 1000 0  1000 500 0 500  1000 0 1000 500  0 500 0 0

PART_NAME C1
   PART_SIDE B
   PART_ORIGIN 300 300
   PART_MOUNT SMD
   PART_OUTLINE_RELATIVE -20 -10 20 -10 20 10 -20 10
   PIN_ID 1
      PIN_NUMBER 1
      PIN_NAME 1
      PIN_SIDE B
      PIN_ORIGIN -10 0
      PIN_RADIUS 5
      PIN_NET VCC
   PIN_END
   PIN_ID 2
      PIN_NUMBER 2
      PIN_SIDE B
      PIN_ORIGIN 10 0
      PIN_NET GND
   PIN_END
PART_END

PART_NAME J1
   PART_SIDE O
   PART_ORIGIN 0 0
   PART_MOUNT TH
   PIN_ID 1
      PIN_NUMBER 1
      PIN_SIDE O
      PIN_ORIGIN 600 100
      PIN_NET VCC
   PIN_END
PART_END
";

    #[test]
    fn parses_v3() {
        assert_eq!(crate::detect(V3.as_bytes()), Some(Format::Bvr3));
        let board = parse_v3(V3.as_bytes()).unwrap();
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets), (2, 3, 2));

        let c1 = board.find_part("C1").unwrap();
        let part = board.part(c1);
        assert_eq!((part.side, part.mount), (Side::Bottom, Mount::Smd));
        assert_eq!(part.outline[0], Point::new(280.0, 290.0));
        let p1 = board.find_pin(c1, "1").unwrap();
        assert_eq!(board.pin(p1).position, Point::new(290.0, 300.0));
        assert_eq!(board.pin(p1).radius, Some(5.0));

        let j1 = board.find_part("J1").unwrap();
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        assert_eq!(board.pin(board.part(j1).pins[0]).side, Side::Both);

        // Four loose segments chain into one closed rectangle.
        assert_eq!(board.outline.len(), 1);
        assert_eq!(board.outline[0].len(), 5);
        assert_eq!(board.outline[0][0], board.outline[0][4]);
    }

    #[test]
    fn v3_pad_outlines_and_segment_part_outlines() {
        // As exported by a common tool: part outline as loose segments,
        // PIN_RADIUS half the long side of a thin ground pad.
        let text = "BVRAW_FORMAT_3
PART_NAME C1
   PART_SIDE T
   PART_ORIGIN 0.000 0.000
   PART_MOUNT SMD
   PART_OUTLINE_RELATIVE 184 2417.5 136 2417.5 184 2417.5 184 2440.5 184 2440.5 136 2440.5 136 2417.5 136 2440.5
   PIN_ID C1-1
      PIN_NUMBER 1
      PIN_ORIGIN 145 2429
      PIN_RADIUS 10
      PIN_NET Net10
      PIN_OUTLINE_RELATIVE 7.5 -10 7.5 10 -7.5 10 -7.5 -10
   PIN_END
PART_END
PART_NAME SH1
   PART_SIDE B
   PART_ORIGIN 0 0
   PART_MOUNT SMD
   PART_OUTLINE_DISABLE
   PIN_ID SH1-1
      PIN_NUMBER 1
      PIN_ORIGIN 783 1780
      PIN_RADIUS 85
      PIN_NET GND
      PIN_OUTLINE_RELATIVE 12.5 85 12.5 -85 -12.5 -85 -12.5 85
      PIN_OUTLINE_DISABLE
   PIN_END
PART_END
";
        let board = parse_v3(text.as_bytes()).unwrap();
        board.validate().unwrap();
        let c1 = board.find_part("C1").unwrap();
        let outline = &board.part(c1).outline;
        assert_eq!(outline.len(), 4, "{outline:?}");
        for p in outline {
            assert!((p.x == 136.0 || p.x == 184.0) && (p.y == 2417.5 || p.y == 2440.5));
        }
        let pin = board.pin(board.part(c1).pins[0]);
        assert_eq!(
            pin.shape,
            Some(PadShape::Rect {
                width: 15.0,
                height: 20.0,
                rotation: 0.0
            })
        );
        assert_eq!(pin.radius, Some(7.5));

        let sh = board.find_part("SH1").unwrap();
        assert!(board.part(sh).outline.is_empty());
        let pad = board.pin(board.part(sh).pins[0]);
        assert_eq!(
            pad.shape,
            Some(PadShape::Rect {
                width: 25.0,
                height: 170.0,
                rotation: 0.0
            })
        );
        // Not a circle of radius 85.
        assert_eq!(pad.radius, Some(12.5));
    }

    #[test]
    fn v3_pad_shape_roundtrips_through_export() {
        let text = "BVRAW_FORMAT_3
PART_NAME U1
   PART_ORIGIN 100 100
   PIN_ID 1
      PIN_NUMBER 1
      PIN_ORIGIN 10 0
      PIN_NET A
      PIN_OUTLINE_RELATIVE -5 -2 5 -2 5 2 -5 2
   PIN_END
PART_END
";
        let board = parse_v3(text.as_bytes()).unwrap();
        let again = parse_v3(crate::export::bvr3::write(&board).as_bytes()).unwrap();
        let u1 = again.find_part("U1").unwrap();
        assert_eq!(
            again.pin(again.part(u1).pins[0]).shape,
            Some(PadShape::Rect {
                width: 10.0,
                height: 4.0,
                rotation: 0.0
            })
        );
    }

    #[test]
    fn v3_unterminated_part() {
        assert!(parse_v3(b"BVRAW_FORMAT_3\nPART_NAME X\nPIN_END\n").is_err());
        assert!(parse_v3(b"BVRAW_FORMAT_3\nPART_SIDE T\n").is_err());
    }

    #[test]
    fn chaining_handles_reversed_segments() {
        let p = |x, y| Point::new(x, y);
        let paths = chain_segments(vec![
            (p(0.0, 0.0), p(1.0, 0.0)),
            (p(1.0, 1.0), p(1.0, 0.0)),
            (p(5.0, 5.0), p(6.0, 6.0)),
        ]);
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().any(|p| p.len() == 3));
    }
}
