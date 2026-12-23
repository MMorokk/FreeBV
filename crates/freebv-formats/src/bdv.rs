//! Honhan BDV, an obfuscated text boardview format used for laptops.
//!
//! The file is a text listing hidden behind a simple rolling key, see
//! [`decode`]. Once decoded it has three sections:
//!
//! ```text
//! <<format.asc>>     header lines, then "x y" outline points (inches)
//! <<pins.asc>>       header lines, then for each part:
//!                      Part NAME (T|B)
//!                      id pin_name x y layer net probe     (one per pin)
//! <<nails.asc>>      header lines, then
//!                      $probe x y type grid (T|B) net_id net
//! ```
//!
//! Header lines are skipped by shape: only lines whose fields parse as the
//! expected numbers are used. Coordinates are inches and are converted to
//! mils.

use freebv_core::{Board, BoardBuilder, PartId, PartSpec, PinSpec, Point, Side};

use crate::text::{contains, decode_text, numbered_lines, parse_float, parse_int};
use crate::{Error, Format};

const F: Format = Format::Bdv;
const PLAIN_MARKERS: [&[u8]; 2] = [b"<<format.asc>>", b"<<pins.asc>>"];
/// The start of an encoded file, as seen in the wild.
const ENCODED_SIGNATURE: &[u8] = b"dd:1.3?,r?-=bb";
const INCH: f64 = 1000.0;

/// Decodes (or, since the operation is its own inverse, encodes) BDV data in
/// place.
///
/// The key starts at 0xA0 and goes up by one at every CR LF line break,
/// falling back to 159 once it passes 285. Each byte other than CR, LF and NUL
/// becomes `key - byte` (mod 256).
pub fn decode(bytes: &mut [u8]) {
    let mut key: i32 = 0xa0;
    for i in 0..bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            key += 1;
        }
        let b = bytes[i];
        if !matches!(b, b'\r' | b'\n' | 0) {
            bytes[i] = (key - b as i32).rem_euclid(256) as u8;
        }
        if key > 285 {
            key = 159;
        }
    }
}

fn is_plain(bytes: &[u8]) -> bool {
    PLAIN_MARKERS.iter().all(|m| contains(bytes, m))
}

pub fn is_bdv(bytes: &[u8]) -> bool {
    if contains(bytes, ENCODED_SIGNATURE) || is_plain(bytes) {
        return true;
    }
    let mut probe = bytes[..bytes.len().min(64 * 1024)].to_vec();
    decode(&mut probe);
    contains(&probe, PLAIN_MARKERS[0])
}

fn side_of(s: &str) -> Side {
    if s == "(T)" {
        Side::Top
    } else {
        Side::Bottom
    }
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let mut data = bytes.to_vec();
    if !is_plain(&data) {
        decode(&mut data);
    }
    let text = decode_text(&data);

    #[derive(PartialEq)]
    enum Block {
        None,
        Outline,
        Pins,
        Nails,
    }
    let mut block = Block::None;
    let mut b = BoardBuilder::new();
    let mut outline = Vec::new();
    let mut part: Option<PartId> = None;
    let mut seen_section = false;

    for (n, line) in numbered_lines(&text) {
        match line {
            "<<format.asc>>" => {
                block = Block::Outline;
                seen_section = true;
                continue;
            }
            "<<pins.asc>>" => {
                block = Block::Pins;
                seen_section = true;
                continue;
            }
            "<<nails.asc>>" => {
                block = Block::Nails;
                seen_section = true;
                continue;
            }
            _ => {}
        }
        let t: Vec<&str> = line.split_whitespace().collect();
        let fl = |i: usize| t.get(i).and_then(|s| parse_float(s));
        match block {
            Block::None => {}
            Block::Outline => {
                if let (2, Some(x), Some(y)) = (t.len(), fl(0), fl(1)) {
                    outline.push(Point::new(x * INCH, y * INCH));
                }
            }
            Block::Pins => {
                // `Part R1 (T)`; a title such as "Part Pins List" is not one.
                if t.len() >= 3 && t[0] == "Part" && t[2].starts_with('(') {
                    part = Some(b.add_part(PartSpec::new(t[1], side_of(t[2]))));
                    continue;
                }
                if t.len() < 7 {
                    continue;
                }
                let (Some(_id), Some(x), Some(y), Some(_layer)) =
                    (parse_int(t[0]), fl(2), fl(3), parse_int(t[4]))
                else {
                    continue;
                };
                let Some(part) = part else {
                    return Err(Error::Parse {
                        format: F,
                        line: n,
                        message: "pin before any Part line".into(),
                    });
                };
                b.add_pin(
                    part,
                    PinSpec {
                        number: t[1].to_owned(),
                        position: Point::new(x * INCH, y * INCH),
                        net: Some(t[5].to_owned()),
                        probe: parse_int(t[6]).map(|p| p as i32),
                        ..Default::default()
                    },
                );
            }
            Block::Nails => {
                if t.len() < 8 {
                    continue;
                }
                let probe = t[0].get(1..).and_then(parse_int);
                if let (Some(probe), Some(x), Some(y)) = (probe, fl(1), fl(2)) {
                    let side = side_of(t[5]);
                    b.add_nail(
                        probe.max(0) as u32,
                        Point::new(x * INCH, y * INCH),
                        side,
                        Some(t[7]),
                    );
                }
            }
        }
    }
    if !seen_section {
        return Err(Error::invalid(
            F,
            "no <<format.asc>> or <<pins.asc>> section after decoding",
        ));
    }
    if outline.len() >= 2 {
        b.add_outline_path(outline);
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = "<<format.asc>>\r
Board outline\r
Unit: inch\r
X Y\r
0.000 0.000\r
2.000 0.000\r
2.000 1.000\r
0.000 1.000\r
<<pins.asc>>\r
Pin listing\r
Id Name X Y Layer Net Probe\r
Part R1 (T)\r
1 1 0.100 0.100 1 VCC 5\r
2 2 0.200 0.100 1 GND 6\r
Part U1 (B)\r
1 A1 1.000 0.500 2 VCC 5\r
2 A2 1.050 0.500 2 SDA 7\r
<<nails.asc>>\r
Probe X Y Type Grid Side NetId Net\r
$5 0.100 0.100 1 A1 (T) #1 VCC\r
$7 1.050 0.500 1 A2 (B) #3 SDA\r
";

    fn check(board: &Board) {
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets, s.nails), (2, 4, 3, 2));
        assert_eq!(board.outline[0].len(), 4);
        let u1 = board.find_part("U1").unwrap();
        assert_eq!(board.part(u1).side, Side::Bottom);
        let a2 = board.find_pin(u1, "A2").unwrap();
        assert_eq!(board.pin(a2).position, Point::new(1050.0, 500.0));
        assert_eq!(board.pin_net_name(a2), Some("SDA"));
        assert_eq!(board.pin(a2).probe, Some(7));
        assert_eq!(board.nails[1].side, Side::Bottom);
    }

    #[test]
    fn parses_plain() {
        assert!(is_bdv(SAMPLE.as_bytes()));
        check(&parse(SAMPLE.as_bytes()).unwrap());
    }

    #[test]
    fn parses_encoded() {
        let mut enc = SAMPLE.as_bytes().to_vec();
        decode(&mut enc); // decode is its own inverse
        assert!(!is_plain(&enc));
        assert!(is_bdv(&enc));
        assert_eq!(crate::detect(&enc), Some(Format::Bdv));
        check(&parse(&enc).unwrap());
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"hello world").is_err());
    }
}
