//! CST boardview files (`.cst`).
//!
//! A CST file is an MFC archive: lists of objects, each list a `u16`
//! count, then a new-class tag (`FF FF`, `u16` schema, `u16` name length,
//! class name such as `CPad`), then the objects. All numbers are
//! little-endian. The layout is the one OpenBoardView's CSTFile (MIT)
//! reads; no code was copied.
//!
//! ```text
//! u16 part count, class tag
//! part:  u8 name length, name, 4 bytes, u8 side (0x0C top, 0x01 bottom),
//!        6 bytes (the last part's final 2 bytes are the net count)
//! net:   u8 name length, name                       (indexed from 0)
//! ...    other lists, skipped
//! u16 pad count, class tag "CPad"
//! pad:   i16 part (-1 = none), i16 probe, i16 net, i16 x, i16 y,
//!        i16 shape, 4 bytes                         (16 bytes)
//! ```
//!
//! Coordinates are mils. The file has no outline, so FreeBV draws one
//! around the pins and marks it as generated. Pads that belong to no part
//! become test points (nails), seen from both sides.

use freebv_core::{Board, BoardBuilder, PartId, PartSpec, PinSpec, Point, Side};

use crate::text::contains;
use crate::{Error, Format};

const F: Format = Format::Cst;
const PAD_CLASS: &[u8] = b"CPad";
const PAD_LEN: usize = 16;

fn err(message: impl Into<String>) -> Error {
    Error::invalid(F, message)
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

fn i16_at(b: &[u8], at: usize) -> Option<i16> {
    u16_at(b, at).map(|v| v as i16)
}

/// Length of the class tag at `at` (`FF FF`, schema, name length, name),
/// when there is a printable MFC class name there.
fn class_tag(b: &[u8], at: usize) -> Option<(usize, &[u8])> {
    if u16_at(b, at)? != 0xffff {
        return None;
    }
    let n = usize::from(u16_at(b, at + 4)?);
    let name = b.get(at + 6..at + 6 + n)?;
    let ok = (2..=32).contains(&n)
        && name[0] == b'C'
        && name.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_');
    ok.then_some((6 + n, name))
}

/// True if the bytes start with an MFC object list and hold a `CPad` list.
pub fn is_cst(bytes: &[u8]) -> bool {
    class_tag(bytes, 2).is_some() && contains(bytes, PAD_CLASS)
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let part_count = u16_at(bytes, 0).ok_or_else(|| err("file is too short"))? as usize;
    let (tag, _) = class_tag(bytes, 2).ok_or_else(|| err("no part list at the start"))?;
    let mut p = 2 + tag;
    let mut parts = Vec::with_capacity(part_count);
    let short = || err("file ends inside the part list");
    for i in 0..part_count {
        let n = usize::from(*bytes.get(p).ok_or_else(short)?);
        let name = bytes.get(p + 1..p + 1 + n).ok_or_else(short)?;
        let name = String::from_utf8_lossy(name).trim().to_string();
        if name.is_empty() {
            return Err(err(format!("part {} has no name", i + 1)));
        }
        p += 1 + n + 4;
        let side = match *bytes.get(p).ok_or_else(short)? {
            0x0c => Side::Top,
            0x01 => Side::Bottom,
            v => {
                return Err(err(format!(
                    "part {name} has an unknown side code 0x{v:02x}"
                )))
            }
        };
        p += 1 + 6;
        parts.push((name, side));
    }
    // The net count is the last two bytes of the last part record.
    p = p.checked_sub(2).ok_or_else(|| err("empty file"))?;
    let net_count = usize::from(u16_at(bytes, p).ok_or_else(short)?);
    p += 2;
    let mut nets = Vec::with_capacity(net_count);
    for _ in 0..net_count {
        let n = usize::from(
            *bytes
                .get(p)
                .ok_or_else(|| err("file ends inside the net list"))?,
        );
        let name = bytes
            .get(p + 1..p + 1 + n)
            .ok_or_else(|| err("file ends inside the net list"))?;
        nets.push(String::from_utf8_lossy(name).trim().to_string());
        p += 1 + n;
    }

    // The pad list: its class tag starts 4 bytes before "CPad".
    let at = (p..bytes.len().saturating_sub(PAD_CLASS.len()))
        .find(|&i| bytes[i..].starts_with(PAD_CLASS) && i >= p + 8)
        .ok_or_else(|| err("no pad list (CPad)"))?;
    let list = at - 8;
    let pad_count = usize::from(u16_at(bytes, list).ok_or_else(short)?);
    let (tag, _) = class_tag(bytes, list + 2).ok_or_else(|| err("bad CPad list header"))?;
    let mut p = list + 2 + tag;
    if pad_count * PAD_LEN > bytes.len() - p.min(bytes.len()) {
        return Err(err("file ends inside the pad list"));
    }

    let mut b = BoardBuilder::new();
    let ids: Vec<PartId> = (parts.iter())
        .map(|(name, side)| b.add_part(PartSpec::new(name.clone(), *side)))
        .collect();
    for i in 0..pad_count {
        let field = |k: usize| i16_at(bytes, p + 2 * k).expect("length checked");
        let (part, probe, net, x, y) = (field(0), field(1), field(2), field(3), field(4));
        let net = usize::try_from(net).ok().and_then(|n| nets.get(n)).cloned();
        let pos = Point::new(f64::from(x), f64::from(y));
        match usize::try_from(part) {
            Ok(k) => {
                let &id = ids
                    .get(k)
                    .ok_or_else(|| err(format!("pad {} belongs to missing part {k}", i + 1)))?;
                let mut pin = PinSpec::at(pos);
                pin.net = net;
                pin.probe = (probe > 0).then_some(i32::from(probe));
                b.add_pin(id, pin);
            }
            Err(_) => b.add_nail(probe.max(0) as u32, pos, Side::Both, net.as_deref()),
        }
        p += PAD_LEN;
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn tag(out: &mut Vec<u8>, name: &str) {
        out.extend_from_slice(&[0xff, 0xff, 1, 0]);
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }

    /// A small CST file: R1 on top, U1 on the bottom, three nets and a
    /// pad with no part.
    pub fn sample() -> Vec<u8> {
        let mut out = 2u16.to_le_bytes().to_vec();
        tag(&mut out, "CDevice");
        for (i, (name, side)) in [("R1", 0x0cu8), ("U1", 0x01)].iter().enumerate() {
            out.push(name.len() as u8);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&[0; 4]);
            out.push(*side);
            out.extend_from_slice(&[0; 4]);
            // The last part's final two bytes are the net count.
            out.extend_from_slice(&(if i == 1 { 3u16 } else { 0 }).to_le_bytes());
        }
        for net in ["GND", "+3V3", "SDA"] {
            out.push(net.len() as u8);
            out.extend_from_slice(net.as_bytes());
        }
        out.extend_from_slice(&[0, 0, 0, 0]); // another (empty) list
        out.extend_from_slice(&5u16.to_le_bytes());
        tag(&mut out, "CPad");
        let pads: [[i16; 6]; 5] = [
            [0, 0, 1, 100, 100, 0],
            [0, 0, 0, 150, 100, 0],
            [1, 3, 2, 500, 300, 0],
            [1, 0, 0, 550, 300, 0],
            [-1, 9, 2, 700, 700, 0],
        ];
        for pad in pads {
            for v in pad {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&[0; 4]);
        }
        out
    }

    #[test]
    fn reads_parts_pins_nets() {
        let file = sample();
        assert!(is_cst(&file));
        assert_eq!(crate::detect(&file), Some(Format::Cst));
        let b = parse(&file).unwrap();
        b.validate().unwrap();
        let s = b.summary();
        assert_eq!((s.parts, s.pins, s.nails), (2, 4, 1));
        let u1 = b.find_part("U1").unwrap();
        assert_eq!(b.part(u1).side, Side::Bottom);
        let pin = b.part(u1).pins[0];
        assert_eq!(b.pin(pin).position, Point::new(500.0, 300.0));
        assert_eq!(b.pin_net_name(pin), Some("SDA"));
        assert_eq!(b.pin(pin).probe, Some(3));
        assert_eq!(b.nails[0].probe, 9);
        assert!(b.outline_is_generated);
    }

    #[test]
    fn damaged_files_fail_cleanly() {
        let file = sample();
        for cut in 0..file.len() {
            let _ = parse(&file[..cut]);
            let mut bad = file.clone();
            bad[cut] ^= 0xa5;
            let _ = parse(&bad);
        }
        let mut bad = file.clone();
        bad[2 + 13 + 3 + 4] = 0x07; // R1's side code
        assert!(parse(&bad).unwrap_err().to_string().contains("side code"));
        assert!(!is_cst(b"BRDOUT: 1 2 3 CPad"));
    }
}
