//! Testlink BRD2, the `BRDOUT:` variant of BRD.
//!
//! ```text
//! BRDOUT: num_points max_x max_y
//! x y                                (outline points)
//! NETS: num_nets
//! net_id name
//! PARTS: num_parts
//! name x1 y1 x2 y2 first_pin side    (side 1 top, 2 bottom, 0 both)
//! PINS: num_pins
//! x y net_id side
//! NAILS: num_nails
//! probe x y net_id side
//! ```
//!
//! Coordinates are integer mils. Exporters disagree on which items are
//! stored with Y measured from the top edge (`max_y - y`): usually it is the
//! bottom-side items, but some store the outline mirrored too. The parser
//! first picks the outline reading that holds more top-side pins, then the
//! bottom-side reading that puts more bottom pins inside that outline. With
//! no outline it mirrors the bottom side.
//! A part owns the pins from its `first_pin` up to the next part's
//! `first_pin`. Files differ on whether that index is 0- or 1-based; a first
//! part starting at 1 is taken to mean 1-based. A part whose pins are all on
//! the other side from the part is through-hole.

use std::collections::HashMap;

use freebv_core::{Board, BoardBuilder, Mount, PartSpec, PinSpec, Point, Side};

use crate::text::{contains, decode_text, numbered_lines, Fields};
use crate::{Error, Format};

const F: Format = Format::Brd2;

pub fn is_brd2(bytes: &[u8]) -> bool {
    contains(bytes, b"BRDOUT:") && contains(bytes, b"NETS:")
}

fn side_code(v: u32) -> Side {
    match v {
        1 => Side::Top,
        2 => Side::Bottom,
        _ => Side::Both,
    }
}

struct RawPart {
    name: String,
    p1: Point,
    p2: Point,
    first_pin: u32,
    side: Side,
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);

    #[derive(Clone, Copy, PartialEq)]
    enum Block {
        None,
        Outline,
        Nets,
        Parts,
        Pins,
        Nails,
    }
    let mut block = Block::None;
    let mut max_y = 0i64;
    let mut declared = HashMap::new();
    let mut outline = Vec::new();
    let mut nets: HashMap<u32, String> = HashMap::new();
    let mut parts: Vec<RawPart> = Vec::new();
    let mut pins: Vec<(Point, u32, Side)> = Vec::new();
    let mut nails: Vec<(u32, Point, u32, Side)> = Vec::new();

    for (n, line) in numbered_lines(&text) {
        let headers = [
            ("BRDOUT:", Block::Outline),
            ("NETS:", Block::Nets),
            ("PARTS:", Block::Parts),
            ("PINS:", Block::Pins),
            ("NAILS:", Block::Nails),
        ];
        if let Some((rest, b)) = headers
            .iter()
            .find_map(|(h, b)| line.strip_prefix(h).map(|r| (r, *b)))
        {
            let mut f = Fields::new(F, n, rest);
            declared.insert(b as u8, f.uint("count")?);
            if b == Block::Outline {
                f.int("max x")?;
                max_y = f.int("max y")?;
            }
            block = b;
            continue;
        }
        let mut f = Fields::new(F, n, line);
        match block {
            Block::None => {}
            Block::Outline => {
                let x = f.int("x")?;
                let y = f.int("y")?;
                outline.push(Point::new(x as f64, y as f64));
            }
            Block::Nets => {
                let id = f.uint("net id")?;
                let name = f.opt_str().unwrap_or("").to_owned();
                nets.insert(id, name);
            }
            Block::Parts => {
                let name = f.str("part name")?.to_owned();
                let (x1, y1, x2, y2) = (f.int("x1")?, f.int("y1")?, f.int("x2")?, f.int("y2")?);
                let first_pin = f.uint("first pin")?;
                let side = side_code(f.uint("side")?);
                parts.push(RawPart {
                    name,
                    p1: Point::new(x1 as f64, y1 as f64),
                    p2: Point::new(x2 as f64, y2 as f64),
                    first_pin,
                    side,
                });
            }
            Block::Pins => {
                let x = f.int("x")?;
                let y = f.int("y")?;
                let net = f.uint("net id")?;
                let side = side_code(f.uint("side")?);
                pins.push((Point::new(x as f64, y as f64), net, side));
            }
            Block::Nails => {
                let probe = f.uint("probe")?;
                let x = f.int("x")?;
                let y = f.int("y")?;
                let net = f.uint("net id")?;
                let side = if f.uint("side")? == 1 {
                    Side::Top
                } else {
                    Side::Bottom
                };
                nails.push((probe, Point::new(x as f64, y as f64), net, side));
            }
        }
    }

    if !declared.contains_key(&(Block::Outline as u8)) {
        return Err(Error::invalid(F, "missing BRDOUT header"));
    }
    for (b, got, what) in [
        (Block::Parts, parts.len(), "parts"),
        (Block::Pins, pins.len(), "pins"),
        (Block::Nails, nails.len(), "nails"),
    ] {
        if let Some(&want) = declared.get(&(b as u8)) {
            if want as usize != got {
                return Err(Error::invalid(
                    F,
                    format!("header says {want} {what}, found {got}"),
                ));
            }
        }
    }

    let mirror = |p: Point| Point::new(p.x, max_y as f64 - p.y);
    let top_pins = || pins.iter().filter(|p| p.2 == Side::Top).map(|p| p.0);
    let mirrored_outline: Vec<Point> = outline.iter().copied().map(mirror).collect();
    if fit(&mirrored_outline, top_pins()) > fit(&outline, top_pins()) {
        outline = mirrored_outline;
    }
    let bottom_pins = || pins.iter().filter(|p| p.2 != Side::Top).map(|p| p.0);
    let mirrored = fit(&outline, bottom_pins().map(mirror)) >= fit(&outline, bottom_pins());
    let flip = |p: Point| if mirrored { mirror(p) } else { p };
    let net_name = |id: u32| nets.get(&id).cloned();

    let mut b = BoardBuilder::new();
    if outline.len() >= 2 {
        b.add_outline_path(outline);
    }

    let one_based = parts.first().is_some_and(|p| p.first_pin == 1);
    let start = |p: &RawPart| (p.first_pin as usize).saturating_sub(one_based as usize);
    for (i, part) in parts.iter().enumerate() {
        let begin = start(part).min(pins.len());
        let end = parts
            .get(i + 1)
            .map_or(pins.len(), start)
            .clamp(begin, pins.len());
        let my_pins = &pins[begin..end];
        // Through-hole if no pin sits on the part's own side.
        let smd = my_pins
            .iter()
            .any(|(_, _, s)| *s == part.side && *s != Side::Both);
        let (side, mount) = if smd || my_pins.is_empty() {
            (part.side, Mount::Smd)
        } else {
            (Side::Both, Mount::ThroughHole)
        };
        let (p1, p2) = if part.side == Side::Bottom {
            (flip(part.p1), flip(part.p2))
        } else {
            (part.p1, part.p2)
        };
        let id = b.add_part(PartSpec {
            mount,
            outline: if p1 == p2 {
                Vec::new()
            } else {
                rect_path(p1, p2)
            },
            ..PartSpec::new(part.name.clone(), side)
        });
        for &(pos, net, pin_side) in my_pins {
            let pos = if pin_side == Side::Top {
                pos
            } else {
                flip(pos)
            };
            b.add_pin(
                id,
                PinSpec {
                    position: pos,
                    side: Some(pin_side),
                    net: net_name(net),
                    ..Default::default()
                },
            );
        }
    }
    for (probe, pos, net, side) in nails {
        let pos = if side == Side::Bottom { flip(pos) } else { pos };
        b.add_nail(probe, pos, side, net_name(net).as_deref());
    }
    Ok(b.finish())
}

/// How many of `points` fall inside the bounding box of `outline` (plus a
/// small margin). Without an outline every point counts.
fn fit(outline: &[Point], points: impl Iterator<Item = Point>) -> usize {
    match freebv_core::Rect::from_points(outline.iter().copied()) {
        Some(r) => {
            let r = r.expanded(50.0);
            points.filter(|p| r.contains(*p)).count()
        }
        None => points.count(),
    }
}

fn rect_path(a: Point, b: Point) -> Vec<Point> {
    freebv_core::Rect::from_points([a, b])
        .map(|r| r.to_path())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = "BRDOUT: 4 1000 500
0 0
1000 0
1000 500
0 500

NETS: 2
1 VCC
2 GND

PARTS: 2
R1 90 90 210 110 0 1
J1 490 90 610 110 2 2

PINS: 4
100 100 1 1
200 100 2 1
500 100 1 1
600 100 2 1

NAILS: 1
7 500 100 2 2
";

    #[test]
    fn parses() {
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets, s.nails), (2, 4, 2, 1));

        let r1 = board.find_part("R1").unwrap();
        assert_eq!(board.part(r1).side, Side::Top);
        assert_eq!(board.part(r1).mount, Mount::Smd);
        assert_eq!(board.part(r1).pins.len(), 2);
        assert_eq!(board.part(r1).outline.len(), 5);

        // J1 is on the bottom but its pins are on top: through-hole.
        let j1 = board.find_part("J1").unwrap();
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        let pin = board.find_pin(j1, "1").unwrap();
        assert_eq!(board.pin_net_name(pin), Some("VCC"));
        assert_eq!(board.pin(pin).position, Point::new(500.0, 100.0));

        // Bottom nail Y is measured from the top edge.
        assert_eq!(board.nails[0].position, Point::new(500.0, 400.0));
        assert_eq!(board.nails[0].side, Side::Bottom);
    }

    #[test]
    fn unmirrored_bottom() {
        // Outline far from the origin; bottom pins only fit inside unmirrored.
        let s = "BRDOUT: 4 5990 4590\n4410 4590\n5990 4590\n5990 3810\n4410 3810\n\
                 NETS: 1\n1 VDD\nPARTS: 1\nC1 5179 4151 5322 4353 0 2\n\
                 PINS: 2\n5278 4313 1 2\n5278 4238 1 2\nNAILS: 0\n";
        let board = parse(s.as_bytes()).unwrap();
        assert_eq!(board.pins[0].position, Point::new(5278.0, 4313.0));
    }

    #[test]
    fn one_based_first_pin() {
        let s = SAMPLE
            .replace("210 110 0 1", "210 110 1 1")
            .replace("610 110 2 2", "610 110 3 2");
        let board = parse(s.as_bytes()).unwrap();
        let r1 = board.find_part("R1").unwrap();
        assert_eq!(board.part(r1).pins.len(), 2);
    }

    #[test]
    fn count_mismatch() {
        let s = SAMPLE.replace("PINS: 4", "PINS: 5");
        assert!(parse(s.as_bytes()).is_err());
    }
}
