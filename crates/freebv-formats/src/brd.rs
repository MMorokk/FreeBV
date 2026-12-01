//! Testlink BRD, the classic text boardview format (Apple, many laptops).
//!
//! Layout, one block per header line:
//!
//! ```text
//! str_length:            (ignored)
//! var_data:              num_format num_parts num_pins num_nails
//! Format:                one "x y" outline point per line
//! Parts: (or Pins1:)     name type_layer end_of_pins
//! Pins:  (or Pins2:)     x y probe part_number [net]
//! Nails:                 probe x y side net
//! ```
//!
//! Coordinates are integer mils. `part_number` is 1-based. The
//! `type_layer` field packs mount type and side: bits 2-3 set means SMD;
//! 1 or 4..=7 is top, 2 or 8 and above is bottom. Some variants leave a pin's
//! net empty and give it through the nail with the same probe number.
//!
//! Some files are lightly obfuscated. They start with the bytes
//! `23 E2 63 28` and every byte except CR, LF and NUL needs [`decode`].

use std::collections::HashMap;

use freebv_core::{Board, BoardBuilder, Mount, PartSpec, PinSpec, Point, Side};

use crate::text::{contains, decode_text, numbered_lines, Fields};
use crate::{Error, Format};

const ENCODED_MAGIC: [u8; 4] = [0x23, 0xe2, 0x63, 0x28];
const F: Format = Format::Brd;

/// True if the bytes look like a (possibly encoded) BRD file.
pub fn is_brd(bytes: &[u8]) -> bool {
    bytes.starts_with(&ENCODED_MAGIC)
        || (contains(bytes, b"str_length:") && contains(bytes, b"var_data:"))
}

/// Decodes an obfuscated BRD file in place. Each byte other than CR, LF and
/// NUL becomes `!(b.rotate_left(2))`.
pub fn decode(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        if !matches!(*b, b'\r' | b'\n' | 0) {
            *b = !(b.rotate_left(2));
        }
    }
}

/// The inverse of [`decode`]. Used by tests to build encoded fixtures.
pub fn encode(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        if !matches!(*b, b'\r' | b'\n' | 0) {
            *b = (!*b).rotate_right(2);
        }
    }
}

/// Side and mount from the packed `type_layer` field.
fn part_kind(t: u32) -> (Side, Mount) {
    let mount = if t & 0xc != 0 {
        Mount::Smd
    } else {
        Mount::ThroughHole
    };
    let side = match t {
        1 | 4..=7 => Side::Top,
        2 | 8.. => Side::Bottom,
        _ => Side::Both,
    };
    (side, mount)
}

struct RawPin {
    pos: Point,
    probe: i32,
    part: u32,
    net: String,
    line: usize,
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let mut data = bytes.to_vec();
    if data.starts_with(&ENCODED_MAGIC) {
        decode(&mut data);
    }
    let text = decode_text(&data);

    #[derive(PartialEq)]
    enum Block {
        None,
        Header,
        Format,
        Parts,
        Pins,
        Nails,
    }
    let mut block = Block::None;
    let mut counts: Option<[u32; 4]> = None;
    let mut outline = Vec::new();
    let mut parts: Vec<(String, u32)> = Vec::new();
    let mut pins: Vec<RawPin> = Vec::new();
    let mut nails: Vec<(u32, Point, Side, String)> = Vec::new();

    for (n, line) in numbered_lines(&text) {
        match line {
            "str_length:" => {
                block = Block::None;
                continue;
            }
            "var_data:" => {
                block = Block::Header;
                continue;
            }
            "Format:" | "format:" => {
                block = Block::Format;
                continue;
            }
            "Parts:" | "Pins1:" => {
                block = Block::Parts;
                continue;
            }
            "Pins:" | "Pins2:" => {
                block = Block::Pins;
                continue;
            }
            "Nails:" => {
                block = Block::Nails;
                continue;
            }
            _ => {}
        }
        // "var_data: 1 2 3 4" may also sit on one line.
        let (line, block_here) = match line.strip_prefix("var_data:") {
            Some(rest) => (rest, &Block::Header),
            None => (line, &block),
        };
        let mut f = Fields::new(F, n, line);
        match block_here {
            Block::None => {}
            Block::Header => {
                counts = Some([
                    f.uint("outline count")?,
                    f.uint("part count")?,
                    f.uint("pin count")?,
                    f.uint("nail count")?,
                ]);
                block = Block::None;
            }
            Block::Format => {
                let x = f.int("x")?;
                let y = f.int("y")?;
                outline.push(Point::new(x as f64, y as f64));
            }
            Block::Parts => {
                let name = f.str("part name")?.to_owned();
                let kind = f.uint("part type")?;
                f.uint("end of pins")?;
                parts.push((name, kind));
            }
            Block::Pins => {
                let x = f.int("x")?;
                let y = f.int("y")?;
                let probe = f.int("probe")? as i32;
                let part = f.uint("part number")?;
                let net = f.opt_str().unwrap_or("").to_owned();
                pins.push(RawPin {
                    pos: Point::new(x as f64, y as f64),
                    probe,
                    part,
                    net,
                    line: n,
                });
            }
            Block::Nails => {
                let probe = f.uint("probe")?;
                let x = f.int("x")?;
                let y = f.int("y")?;
                let side = if f.uint("side")? == 1 {
                    Side::Top
                } else {
                    Side::Bottom
                };
                let net = f.opt_str().unwrap_or("").to_owned();
                nails.push((probe, Point::new(x as f64, y as f64), side, net));
            }
        }
    }

    if counts.is_none() {
        return Err(Error::invalid(F, "missing var_data header"));
    }

    let nail_nets: HashMap<i32, &str> = nails
        .iter()
        .map(|(probe, _, _, net)| (*probe as i32, net.as_str()))
        .collect();

    let mut b = BoardBuilder::new();
    if outline.len() >= 2 {
        b.add_outline_path(outline);
    }
    let part_ids: Vec<_> = parts
        .into_iter()
        .map(|(name, kind)| {
            let (side, mount) = part_kind(kind);
            b.add_part(PartSpec {
                mount,
                ..PartSpec::new(name, side)
            })
        })
        .collect();
    for pin in pins {
        let part = *part_ids
            .get((pin.part as usize).wrapping_sub(1))
            .ok_or(Error::Parse {
                format: F,
                line: pin.line,
                message: format!("pin refers to part {} which does not exist", pin.part),
            })?;
        let net = if pin.net.is_empty() {
            nail_nets.get(&pin.probe).map(|s| s.to_string())
        } else {
            Some(pin.net)
        };
        b.add_pin(
            part,
            PinSpec {
                position: pin.pos,
                probe: Some(pin.probe),
                net,
                ..Default::default()
            },
        );
    }
    for (probe, pos, side, net) in &nails {
        b.add_nail(*probe, *pos, *side, Some(net));
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = "str_length:
var_data: 4 3 6 1
Format:
0 0
1000 0
1000 500
0 500
Parts:
R1 5 2
C1 10 4
J1 1 6
Pins:
100 100 -99 1 VCC
200 100 -99 1 GND
300 300 -99 2 VCC
300 400 -99 2 GND
500 100 12 3
600 100 -99 3 UNCONNECTED
Nails:
12 500 100 1 FROM_NAIL
";

    #[test]
    fn parses_plain() {
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets, s.nails), (3, 6, 3, 1));
        assert!(!board.outline_is_generated);
        assert_eq!(board.outline[0].len(), 4);

        let r1 = board.part(board.find_part("R1").unwrap());
        assert_eq!((r1.side, r1.mount), (Side::Top, Mount::Smd));
        let c1 = board.part(board.find_part("C1").unwrap());
        assert_eq!((c1.side, c1.mount), (Side::Bottom, Mount::Smd));
        let j1_id = board.find_part("J1").unwrap();
        let j1 = board.part(j1_id);
        assert_eq!((j1.side, j1.mount), (Side::Top, Mount::ThroughHole));

        // Net taken from the nail with the same probe number.
        let p = board.find_pin(j1_id, "1").unwrap();
        assert_eq!(board.pin_net_name(p), Some("FROM_NAIL"));
        assert_eq!(board.pin(p).side, Side::Both);
        let p2 = board.find_pin(j1_id, "2").unwrap();
        assert_eq!(board.pin(p2).net, None);

        let vcc = board.find_net("VCC").unwrap();
        assert_eq!(board.net(vcc).pins.len(), 2);
    }

    #[test]
    fn parses_encoded() {
        let mut enc = SAMPLE.as_bytes().to_vec();
        encode(&mut enc);
        assert!(enc.starts_with(&ENCODED_MAGIC));
        assert!(is_brd(&enc));
        let a = parse(&enc).unwrap();
        let b = parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn decode_roundtrip() {
        let mut all: Vec<u8> = (0x20..=0x7eu8).collect();
        let orig = all.clone();
        encode(&mut all);
        decode(&mut all);
        assert_eq!(all, orig);
    }

    #[test]
    fn bad_part_reference() {
        let bad = SAMPLE.replace("600 100 -99 3", "600 100 -99 9");
        let err = parse(bad.as_bytes()).unwrap_err();
        assert!(matches!(err, Error::Parse { line: 18, .. }), "{err}");
    }

    #[test]
    fn missing_header() {
        assert!(parse(b"Parts:\nR1 5 0\n").is_err());
    }
}
