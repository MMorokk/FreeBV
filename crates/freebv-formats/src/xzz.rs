//! XZZ PCB boardview files (`.pcb`).
//!
//! An XZZ file is a little-endian binary file that starts with `XZZPCB`
//! (usually `XZZPCB V1.0`). Layout, as described publicly by OpenBoardView's
//! XZZPCBFile (MIT) and BoardRipper's XZZ_FORMAT.md:
//!
//! ```text
//! 0x00  "XZZPCB V1.0"
//! 0x10  u8   XOR key; when non-zero every byte before the "v6v6555v6v6"
//!            marker is XORed with it (the key byte itself becomes 0)
//! 0x20  u32  main block stream offset, relative to 0x20
//! 0x24  u32  image block offset, relative to 0x20 (not used)
//! 0x28  u32  net block offset, relative to 0x20
//! ```
//!
//! The main stream is `u32 size` then `[u8 type][u32 len][len bytes]`
//! blocks:
//!
//! - `0x01` arc: `layer, cx, cy, r, start, end[, width, net]`, angles in
//!   degrees x 10000, swept counter-clockwise from start to end.
//! - `0x02` via: `x, y, pad, drill, layer_from, layer_to, net, ...`.
//! - `0x05` line: `layer, x1, y1, x2, y2, width, net`.
//! - `0x06` text: `layer, x, y, height, ?, angle, u8, u8, len, text`.
//! - `0x07` part, **DES encrypted** (ECB, 8-byte blocks; a short tail is left
//!   as is). Decrypted: `u32 size, u32 flag, i32 x, i32 y, u32 angle, u8, u8,
//!   u32 group_len, group`, then a `0x06` label with the reference designator
//!   and sub-blocks: `0x09` pin, `0x05` line, `0x06` label, `0x01` arc.
//! - `0x09` test pad: laid out like a pin.
//!
//! Pin: `u32 size, u32 flag, i32 x, i32 y, u32 drill, u32 pad_angle,
//! u32 name_len, name, 3 x (u32 w, u32 h, u8 shape), 5 zero bytes, u32 net`.
//!
//! The net block is `u32 size` then entries `u32 entry_len, u32 index, name`
//! (the length counts its own 8 bytes). Index 0 means "no net".
//!
//! Layers: 1 to 16 copper, 17 silkscreen, 28 board outline. Coordinates are
//! integers in 1/10000 mil, +Y up. The file has no side field: exporters
//! draw the top and the bottom of the board next to each other.
//! `xzz_fold.rs` recognises the two halves and lays them on top of each
//! other. Boards it is not sure about keep every part on the top side, with
//! the halves side by side as the file draws them.
//!
//! Strings are GB2312 when written by Chinese tools and UTF-8 otherwise; see
//! [`decode`].
//!
//! **FreeBV does not ship the DES key** and never fetches one. The caller
//! passes a key the user supplied ([`XzzKey`]), usually through
//! [`crate::LoadOptions`]. A file with parts and no key fails with
//! [`Error::XzzKeyRequired`]; a key that does not decrypt it fails with
//! [`Error::XzzKeyRejected`].
//!
//! After the net block, a `v6v6555v6v6` marker may start a plain-text tail
//! with diode readings and part values (read in `xzz_tail.rs`).
//!
//! Lines and arcs on layers 1 to 16 are copper tracks. The numbers do not say
//! which layer is outermost, so that is worked out from the pads the tracks
//! end on (also in `xzz_fold.rs`). Not read yet: the image list. No code was copied from
//! either source.

use std::collections::HashMap;
use std::fmt;

use des::cipher::generic_array::GenericArray;
use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use des::Des;
use freebv_core::{
    Board, BoardBuilder, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind, SilkText,
    TrackSpec, ViaSpec,
};

use crate::xzz_fold::{self, Drawing, RawNail, RawTrack, RawVia};
use crate::{xzz_tail, Error, Format};

const F: Format = Format::Xzz;
const MAGIC: &[u8] = b"XZZPCB";
const TAIL_MARKER: &[u8] = b"v6v6555v6v6";
/// Raw units per mil.
const SCALE: f64 = 10_000.0;
const LAYERS_COPPER: std::ops::RangeInclusive<u32> = 1..=16;
const LAYER_SILK: u32 = 17;
const LAYER_OUTLINE: u32 = 28;
const HEADER_LEN: usize = 0x2c;

/// A 64-bit DES key for the part blocks of XZZ files.
///
/// Users supply this; FreeBV never contains one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct XzzKey(pub u64);

/// Why a piece of text could not be read as an [`XzzKey`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum XzzKeyParseError {
    #[error("an XZZ key is 16 hexadecimal digits; found {0}")]
    Length(usize),
    #[error("that is not an XZZ key (its parity bits do not match); check for a typo")]
    Parity,
}

impl XzzKey {
    /// Reads a key from text: 16 hexadecimal digits, optionally with a `0x`
    /// prefix and with spaces, `:` or `-` between bytes.
    pub fn parse(text: &str) -> Result<XzzKey, XzzKeyParseError> {
        let t = text.trim();
        let t = t
            .strip_prefix("0x")
            .or_else(|| t.strip_prefix("0X"))
            .unwrap_or(t);
        let digits: String = t
            .chars()
            .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n' | ':' | '-' | ','))
            .collect();
        if digits.len() != 16 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(XzzKeyParseError::Length(digits.len()));
        }
        let key = XzzKey(u64::from_str_radix(&digits, 16).expect("checked hex"));
        if !key.parity_ok() {
            return Err(XzzKeyParseError::Parity);
        }
        Ok(key)
    }

    /// The key as `0x` and 16 hex digits, which [`XzzKey::parse`] reads back.
    pub fn to_text(&self) -> String {
        format!("0x{:016x}", self.0)
    }

    /// The key that circulates for these files has a fixed parity pattern:
    /// the high byte has odd parity, the other seven even. OpenBoardView
    /// checks the same, which catches most typos.
    pub fn parity_ok(&self) -> bool {
        self.0
            .to_be_bytes()
            .iter()
            .enumerate()
            .all(|(i, b)| (b.count_ones() % 2 == 1) == (i == 0))
    }

    fn cipher(&self) -> Des {
        Des::new_from_slice(&self.0.to_be_bytes()).expect("DES takes 8 bytes")
    }
}

impl fmt::Debug for XzzKey {
    /// Never prints the key itself, so it cannot end up in logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("XzzKey(..)")
    }
}

/// Decrypts a part block in place. Whole 8-byte blocks only.
pub fn decrypt(data: &mut [u8], key: &XzzKey) {
    let des = key.cipher();
    for chunk in data.chunks_exact_mut(8) {
        des.decrypt_block(GenericArray::from_mut_slice(chunk));
    }
}

/// Encrypts a part block in place (the inverse of [`decrypt`]). FreeBV uses
/// this only to build test files.
pub fn encrypt(data: &mut [u8], key: &XzzKey) {
    let des = key.cipher();
    for chunk in data.chunks_exact_mut(8) {
        des.encrypt_block(GenericArray::from_mut_slice(chunk));
    }
}

/// True if the bytes start like an XZZ file, plain or XOR obfuscated.
pub fn is_xzz(data: &[u8]) -> bool {
    if data.len() < HEADER_LEN {
        return false;
    }
    if data.starts_with(MAGIC) {
        return true;
    }
    let x = data[0x10];
    x != 0
        && data[..MAGIC.len()]
            .iter()
            .zip(MAGIC)
            .all(|(b, m)| b ^ x == *m)
}

/// Decodes a string from the file. UTF-8 is kept only when it is made of
/// characters these files really contain; anything else is GB18030 (a
/// superset of GB2312), because GB2312 text is often also valid UTF-8 that
/// reads as nonsense.
pub fn decode(bytes: &[u8]) -> String {
    let plausible = |c: char| {
        matches!(c as u32,
            0x00..=0x7f
            | 0xa0..=0xbf | 0xd7 | 0xf7      // Latin-1 symbols, x and divide
            | 0x370..=0x3ff                  // Greek (ohm, micro)
            | 0x2000..=0x206f                // punctuation
            | 0x2100..=0x214f                // letter-like symbols
            | 0x2190..=0x22ff                // arrows, maths
            | 0x3000..=0x303f                // CJK punctuation
            | 0x4e00..=0x9fff                // CJK ideographs
            | 0xff00..=0xffef) // full width forms
    };
    let s = match std::str::from_utf8(bytes) {
        Ok(s) if s.chars().all(plausible) => s.to_owned(),
        _ => encoding_rs::GB18030.decode(bytes).0.into_owned(),
    };
    s.trim_end_matches('\0').trim().to_owned()
}

/// Little-endian reader that never panics.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Reader { data, pos }
    }
    fn u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos.checked_add(4)?)?;
        self.pos += 4;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        let end = self.pos.checked_add(n)?;
        (end <= self.data.len()).then(|| self.pos = end)
    }
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.data.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(b)
    }
    /// `u32 len` then that many bytes, decoded.
    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        Some(decode(self.bytes(n)?))
    }
    fn point(&mut self) -> Option<Point> {
        let x = self.i32()?;
        let y = self.i32()?;
        Some(pt(x, y))
    }
}

fn pt(x: i32, y: i32) -> Point {
    Point::new(f64::from(x) / SCALE, f64::from(y) / SCALE)
}

fn mils(v: u32) -> f64 {
    f64::from(v) / SCALE
}

/// Undoes the XOR obfuscation, if any.
fn deobfuscate(bytes: &[u8]) -> Vec<u8> {
    let mut data = bytes.to_vec();
    let x = data[0x10];
    if x != 0 {
        let end = data
            .windows(TAIL_MARKER.len())
            .position(|w| w == TAIL_MARKER)
            .unwrap_or(data.len());
        for b in &mut data[..end] {
            *b ^= x;
        }
    }
    data
}

/// Points along an XZZ arc: counter-clockwise from `start` to `end`.
fn arc_points(center: Point, radius: f64, start: f64, end: f64) -> Vec<Point> {
    let mut sweep = end - start;
    if sweep <= 0.0 {
        sweep += 360.0;
    }
    crate::geom::arc_sweep(center, radius, start, sweep)
}

/// One pin or test pad record, read from just after its size field.
#[derive(Debug, Clone)]
pub(crate) struct RawPin {
    pub pos: Point,
    pub drill: f64,
    pub name: String,
    /// Width, height and shape byte of the first pad record.
    pub pad: (u32, u32, u8),
    pub pad_angle: f64,
    pub net: u32,
}

fn read_pin(r: &mut Reader) -> Option<RawPin> {
    r.u32()?; // flag, or the test pad number
    let pos = r.point()?;
    let drill = mils(r.u32()?);
    let pad_angle = mils(r.u32()?);
    let name = r.string()?;
    let w = r.u32()?;
    let h = r.u32()?;
    let shape = r.u8()?;
    // Two more pad records (same values) and a 5-byte terminator.
    r.skip(18 + 5)?;
    let net = r.u32()?;
    Some(RawPin {
        pos,
        drill,
        name,
        pad: (w, h, shape),
        pad_angle,
        net,
    })
}

fn pad_shape((w, h, shape): (u32, u32, u8), rotation: f64) -> Option<PadShape> {
    let (width, height) = (mils(w), mils(h));
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some(match shape {
        1 if w == h => PadShape::Circle {
            radius: width / 2.0,
        },
        1 => PadShape::Oval {
            width,
            height,
            rotation,
        },
        2 => PadShape::Rect {
            width,
            height,
            rotation,
        },
        _ => return None,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Part {
    pub spec: PartSpec,
    pub pins: Vec<RawPin>,
    pub silk: Vec<Vec<Point>>,
}

/// Parses a decrypted part block. `None` means the block does not look like
/// a part, which for the first part means the key is wrong.
fn read_part(b: &[u8]) -> Option<Part> {
    let mut r = Reader::new(b, 0);
    let end = (r.u32()? as usize).checked_add(4)?.min(b.len());
    r.u32()?; // flag
    let origin = r.point()?;
    let angle = mils(r.u32()?);
    r.skip(2)?;
    let group = r.string()?;
    // The reference designator is an ordinary label sub-block.
    if r.u8()? != 0x06 {
        return None;
    }
    let label_len = r.u32()? as usize;
    let label_start = r.pos;
    r.skip(26)?;
    let name = r.string()?;
    if name.is_empty() || label_start.checked_add(label_len)? > b.len() {
        return None;
    }
    let mut part = Part {
        spec: PartSpec {
            origin: Some(origin),
            rotation: Some(angle % 360.0),
            package: Some(group).filter(|g| !g.is_empty()),
            ..PartSpec::new(name, Side::Top)
        },
        pins: Vec::new(),
        silk: Vec::new(),
    };
    while r.pos < end {
        let kind = r.u8()?;
        if kind == 0 {
            continue;
        }
        let len = r.u32()? as usize;
        let body = r.bytes(len)?;
        let mut s = Reader::new(body, 0);
        match kind {
            0x09 => {
                if let Some(p) = read_pin(&mut s) {
                    part.pins.push(p);
                }
            }
            0x05 => {
                if let (Some(_layer), Some(a), Some(c)) = (s.u32(), s.point(), s.point()) {
                    part.silk.push(vec![a, c]);
                }
            }
            0x06 => {
                // A body label: the value on many exports.
                if let (Some(()), Some(text)) = (s.skip(26), s.string()) {
                    if part.spec.value.is_none() && !text.is_empty() && text != part.spec.name {
                        part.spec.value = Some(text);
                    }
                }
            }
            0x01 => {
                let f: Option<Vec<i32>> = (0..6).map(|_| s.i32()).collect();
                if let Some(f) = f {
                    part.silk.push(arc_points(
                        pt(f[1], f[2]),
                        f64::from(f[3]) / SCALE,
                        f64::from(f[4]) / SCALE,
                        f64::from(f[5]) / SCALE,
                    ));
                }
            }
            _ => {}
        }
    }
    Some(part)
}

/// Exporters that have no real values write a serial placeholder per part
/// (`Device1`, `Device2`, ...). Real values repeat (`100nF`, `10K`), so a
/// column that is nearly all distinct and alphabetic-then-numeric is dropped.
fn values_are_placeholders(parts: &[Part]) -> bool {
    let values: Vec<&str> = parts
        .iter()
        .filter_map(|p| p.spec.value.as_deref())
        .collect();
    if values.len() < 20 {
        return false;
    }
    let distinct: std::collections::HashSet<&&str> = values.iter().collect();
    let serial = values
        .iter()
        .filter(|v| {
            let t = v.trim_end_matches(|c: char| c.is_ascii_digit());
            t.len() < v.len() && !t.is_empty() && t.chars().all(|c| c.is_ascii_alphabetic())
        })
        .count();
    distinct.len() * 100 >= values.len() * 95 && serial * 100 >= values.len() * 80
}

/// Some exports write the same 12 mil round pad on every pin. That is filler,
/// not pad geometry.
fn pads_are_placeholders(parts: &[Part]) -> bool {
    let mut pads = parts.iter().flat_map(|p| &p.pins).map(|p| p.pad);
    let Some(first) = pads.next() else {
        return false;
    };
    let mut n = 1;
    for p in pads {
        if p != first {
            return false;
        }
        n += 1;
    }
    n >= 100 && first.2 == 1 && first.0 == first.1
}

/// Parses an XZZ file, decrypting its part blocks with `key`.
pub fn parse(bytes: &[u8], key: Option<&XzzKey>) -> Result<Board, Error> {
    if !is_xzz(bytes) {
        return Err(Error::invalid(F, "not an XZZ PCB file"));
    }
    let data = deobfuscate(bytes);
    let mut hr = Reader::new(&data, 0x20);
    let bad_header = || Error::invalid(F, "damaged header");
    let main = (hr.u32().ok_or_else(bad_header)? as usize).saturating_add(0x20);
    hr.u32().ok_or_else(bad_header)?;
    let net_at = (hr.u32().ok_or_else(bad_header)? as usize).saturating_add(0x20);

    let (nets, nets_end) = read_nets(&data, net_at)?;
    let net_name = |i: u32| (i != 0).then(|| nets.get(&i).cloned()).flatten();

    let mut r = Reader::new(&data, main);
    let size = r
        .u32()
        .ok_or_else(|| Error::invalid(F, "main block stream is outside the file"))?
        as usize;
    let end = r.pos.saturating_add(size);
    if end > data.len() {
        return Err(Error::invalid(F, "main block stream runs past the end"));
    }

    let mut d = Drawing::default();
    let mut tested_key = false;
    while r.pos < end {
        let damaged = || Error::invalid(F, "damaged block");
        let kind = r.u8().ok_or_else(damaged)?;
        let len = r.u32().ok_or_else(damaged)? as usize;
        let body = r.bytes(len).ok_or_else(damaged)?;
        if r.pos > end {
            return Err(damaged());
        }
        let mut s = Reader::new(body, 0);
        match kind {
            0x01 => {
                let f: Option<Vec<i32>> = (0..6).map(|_| s.i32()).collect();
                let Some(f) = f else { continue };
                let pts = arc_points(
                    pt(f[1], f[2]),
                    f64::from(f[3]) / SCALE,
                    f64::from(f[4]) / SCALE,
                    f64::from(f[5]) / SCALE,
                );
                match f[0] as u32 {
                    LAYER_OUTLINE => d.outline.extend(pts.windows(2).map(|w| (w[0], w[1]))),
                    LAYER_SILK => d.silk.push(silk_path(pts)),
                    layer if LAYERS_COPPER.contains(&layer) => {
                        // Older files end after the angles.
                        let width = s.u32().map_or(0.0, mils);
                        let net = s.u32().unwrap_or(0);
                        d.tracks.extend(pts.windows(2).map(|w| RawTrack {
                            a: w[0],
                            b: w[1],
                            width,
                            layer,
                            net,
                            copper: None,
                        }));
                    }
                    _ => {}
                }
            }
            0x02 => {
                if let (Some(pos), Some(pad), Some(drill), Some(_), Some(_), Some(net)) =
                    (s.point(), s.u32(), s.u32(), s.u32(), s.u32(), s.u32())
                {
                    d.vias.push(RawVia {
                        pos,
                        pad: mils(pad),
                        drill: mils(drill),
                        net,
                    });
                }
            }
            0x05 => {
                if let (Some(layer), Some(a), Some(c)) = (s.u32(), s.point(), s.point()) {
                    match layer {
                        LAYER_OUTLINE => d.outline.push((a, c)),
                        LAYER_SILK => d.silk.push(silk_path(vec![a, c])),
                        layer if LAYERS_COPPER.contains(&layer) => d.tracks.push(RawTrack {
                            a,
                            b: c,
                            width: s.u32().map_or(0.0, mils),
                            layer,
                            net: s.u32().unwrap_or(0),
                            copper: None,
                        }),
                        _ => {}
                    }
                }
            }
            0x06 => {
                if let Some(t) = read_text(&mut s) {
                    d.silk.push(Silk {
                        side: Side::Top,
                        part: None,
                        width: 0.0,
                        kind: SilkKind::Text(t),
                    });
                }
            }
            0x07 => {
                let key = key.ok_or(Error::XzzKeyRequired)?;
                let mut block = body.to_vec();
                decrypt(&mut block, key);
                match read_part(&block) {
                    Some(p) => d.parts.push(p),
                    None if !tested_key => return Err(Error::XzzKeyRejected),
                    None => {}
                }
                tested_key = true;
            }
            0x09 => {
                if let Some(p) = read_pin(&mut s) {
                    let probe = u32::from_le_bytes(body[..4].try_into().expect("read_pin read it"));
                    d.nails.push(RawNail {
                        probe,
                        pos: p.pos,
                        side: Side::Top,
                        net: p.net,
                    });
                }
            }
            _ => {}
        }
    }

    xzz_fold::fold(&mut d, &nets);

    let mut b = BoardBuilder::new();
    let mut parts = d.parts;
    if values_are_placeholders(&parts) {
        for p in &mut parts {
            p.spec.value = None;
        }
    }
    let keep_pads = !pads_are_placeholders(&parts);
    // The tail is plain text after the net block. The part index for it is
    // built only when there is something to match.
    let tail = data[nets_end..]
        .windows(TAIL_MARKER.len())
        .position(|w| w == TAIL_MARKER)
        .map(|at| xzz_tail::parse(&data[nets_end + at + TAIL_MARKER.len()..]))
        .filter(|t| !t.is_empty());
    let mut index = tail.as_ref().map(|_| xzz_tail::Index::default());
    for mut part in parts {
        if part.pins.iter().any(|p| p.drill > 0.0) {
            part.spec.mount = Mount::ThroughHole;
        }
        let name = index.is_some().then(|| part.spec.name.clone());
        let side = part.spec.side;
        let id = b.add_part(part.spec);
        let mut pins = Vec::new();
        for pin in part.pins {
            let shape = if keep_pads {
                pad_shape(pin.pad, pin.pad_angle)
            } else {
                None
            };
            let radius = if shape.is_none() { Some(8.0) } else { None };
            let number = index.is_some().then(|| pin.name.clone());
            let pin_id = b.add_pin(
                id,
                PinSpec {
                    number: pin.name,
                    position: pin.pos,
                    net: net_name(pin.net),
                    radius,
                    shape,
                    drill: Some(pin.drill).filter(|d| *d > 0.0),
                    ..PinSpec::default()
                },
            );
            pins.extend(number.map(|n| (n, pin_id)));
        }
        if let (Some(index), Some(name)) = (&mut index, name) {
            index.add(name, id, pins);
        }
        for path in part.silk {
            b.add_silk(Silk {
                part: Some(id),
                side,
                ..silk_path(path)
            });
        }
    }
    for v in d.vias {
        b.add_via(ViaSpec {
            net: net_name(v.net),
            radius: Some(v.pad / 2.0),
            drill: Some(v.drill).filter(|d| *d > 0.0),
            position: v.pos,
            layers: None,
            side: None,
        });
    }
    for n in d.nails {
        b.add_nail(n.probe, n.pos, n.side, net_name(n.net).as_deref());
    }
    for t in d.tracks {
        let Some(layer) = t.copper else { continue };
        b.add_track(TrackSpec {
            net: net_name(t.net),
            ..TrackSpec::new(t.a, t.b, t.width, layer)
        });
    }
    for silk in d.silk {
        b.add_silk(silk);
    }
    for path in crate::bvr::chain_segments(d.outline) {
        b.add_outline_path(path);
    }
    if let (Some(tail), Some(index)) = (&tail, &index) {
        // The counts are for tests and debugging; a reading that matches
        // nothing is skipped, not an error.
        let _ = xzz_tail::apply(tail, &mut b, index);
    }
    Ok(b.finish())
}

fn silk_path(points: Vec<Point>) -> Silk {
    Silk {
        side: Side::Top,
        part: None,
        width: 0.0,
        kind: SilkKind::Path(points),
    }
}

fn read_text(s: &mut Reader) -> Option<SilkText> {
    let _layer = s.u32()?;
    let position = s.point()?;
    let height = mils(s.u32()?);
    s.u32()?;
    let rotation = mils(s.u32()?) % 360.0;
    s.skip(2)?;
    let text = s.string()?;
    Some(SilkText {
        text,
        position,
        height: if height > 0.0 { height } else { 20.0 },
        rotation,
        mirrored: false,
    })
}

/// Reads the net block at `at`; also returns where the block ends.
fn read_nets(data: &[u8], at: usize) -> Result<(HashMap<u32, String>, usize), Error> {
    let mut r = Reader::new(data, at);
    let size = r
        .u32()
        .ok_or_else(|| Error::invalid(F, "net block is outside the file"))? as usize;
    let end = r.pos.saturating_add(size).min(data.len());
    let mut nets = HashMap::new();
    while r.pos + 8 <= end {
        let (Some(len), Some(index)) = (r.u32(), r.u32()) else {
            break;
        };
        let Some(name_len) = (len as usize).checked_sub(8) else {
            return Err(Error::invalid(F, "damaged net entry"));
        };
        let name = r
            .bytes(name_len)
            .ok_or_else(|| Error::invalid(F, "damaged net entry"))?;
        nets.insert(index, decode(name));
    }
    Ok((nets, end))
}

/// Builds synthetic XZZ files for tests. Not a general writer.
#[doc(hidden)]
pub mod synth {
    use super::{encrypt, XzzKey};

    /// A made-up key with the right parity. It is not the real one.
    pub fn dummy_key() -> XzzKey {
        let key = XzzKey(0x8003_0506_090a_0c00);
        debug_assert!(key.parity_ok());
        key
    }

    fn u32s(out: &mut Vec<u8>, vals: &[i64]) {
        for v in vals {
            out.extend_from_slice(&(*v as u32).to_le_bytes());
        }
    }

    fn string(out: &mut Vec<u8>, s: &[u8]) {
        u32s(out, &[s.len() as i64]);
        out.extend_from_slice(s);
    }

    fn block(out: &mut Vec<u8>, kind: u8, body: &[u8]) {
        out.push(kind);
        u32s(out, &[body.len() as i64]);
        out.extend_from_slice(body);
    }

    /// Mils to file units.
    pub fn u(mils: f64) -> i64 {
        (mils * 10_000.0).round() as i64
    }

    /// A pin or test pad body (without the block or sub-block header).
    #[allow(clippy::too_many_arguments)]
    pub fn pin_body(
        first: i64,
        x: f64,
        y: f64,
        drill: f64,
        name: &str,
        w: f64,
        h: f64,
        shape: u8,
        net: u32,
    ) -> Vec<u8> {
        let mut p = Vec::new();
        u32s(&mut p, &[first, u(x), u(y), u(drill), 0]);
        string(&mut p, name.as_bytes());
        for _ in 0..3 {
            u32s(&mut p, &[u(w), u(h)]);
            p.push(shape);
        }
        p.extend_from_slice(&[0; 5]);
        u32s(&mut p, &[i64::from(net)]);
        u32s(&mut p, &[0, 0]);
        p
    }

    fn label(text: &[u8]) -> Vec<u8> {
        let mut l = Vec::new();
        u32s(&mut l, &[17, 0, 0, 0, 0, 0]);
        l.extend_from_slice(&[1, 0]);
        string(&mut l, text);
        l
    }

    /// One part with `pins` as `(name, x, y, net index)`.
    pub struct PartDef<'a> {
        pub name: &'a str,
        pub value: Option<&'a str>,
        pub pins: &'a [(&'a str, f64, f64, u32)],
        pub drill: f64,
    }

    /// A plaintext part block payload (before encryption).
    pub fn part_plain(p: &PartDef) -> Vec<u8> {
        let mut inner = Vec::new();
        u32s(&mut inner, &[1, 0, 0, 0]);
        inner.extend_from_slice(&[1, 0]);
        string(&mut inner, b"PKG");
        let refdes = label(p.name.as_bytes());
        inner.push(0x06);
        u32s(&mut inner, &[refdes.len() as i64]);
        inner.extend_from_slice(&refdes);
        if let Some(v) = p.value {
            block(&mut inner, 0x06, &label(v.as_bytes()));
        }
        for &(name, x, y, net) in p.pins {
            let body = pin_body(0, x, y, p.drill, name, 20.0, 10.0, 2, net);
            block(&mut inner, 0x09, &body);
        }
        let mut line = Vec::new();
        let (x, y) = (p.pins[0].1, p.pins[0].2);
        u32s(
            &mut line,
            &[17, u(x - 5.0), u(y - 5.0), u(x + 5.0), u(y - 5.0), 0, 0],
        );
        block(&mut inner, 0x05, &line);
        let mut out = Vec::new();
        u32s(&mut out, &[inner.len() as i64]);
        out.extend_from_slice(&inner);
        out
    }

    /// A whole file: a 1000 x 500 mil outline, the given nets and parts,
    /// one via and one test pad. With `xor`, the header byte at 0x10 is set
    /// and the file obfuscated. Part blocks are encrypted with `key`.
    pub fn file(nets: &[&str], parts: &[PartDef], key: &XzzKey, xor: u8, tail: &[u8]) -> Vec<u8> {
        let mut blocks = Vec::new();
        let corners = [(0.0, 0.0), (1000.0, 0.0), (1000.0, 500.0), (0.0, 500.0)];
        for i in 0..4 {
            let (a, c) = (corners[i], corners[(i + 1) % 4]);
            let mut l = Vec::new();
            u32s(&mut l, &[28, u(a.0), u(a.1), u(c.0), u(c.1), 0, 0]);
            block(&mut blocks, 0x05, &l);
        }
        let mut arc = Vec::new();
        u32s(
            &mut arc,
            &[17, u(500.0), u(250.0), u(50.0), 0, u(90.0), 0, 0],
        );
        block(&mut blocks, 0x01, &arc);
        let mut via = Vec::new();
        u32s(&mut via, &[u(900.0), u(400.0), u(20.0), u(10.0), 1, 4, 1]);
        block(&mut blocks, 0x02, &via);
        for p in parts {
            let mut body = part_plain(p);
            encrypt(&mut body, key);
            block(&mut blocks, 0x07, &body);
        }
        block(
            &mut blocks,
            0x09,
            &pin_body(7, 950.0, 50.0, 0.0, "TP7", 30.0, 30.0, 1, 2),
        );
        let mut text = Vec::new();
        u32s(&mut text, &[17, u(100.0), u(450.0), u(30.0), 0, 0]);
        text.extend_from_slice(&[1, 0]);
        string(&mut text, "说明".as_bytes());
        block(&mut blocks, 0x06, &text);
        wrap(nets, &blocks, xor, tail)
    }

    /// Puts the header, the net block and `tail` around the main blocks.
    fn wrap(nets: &[&str], blocks: &[u8], xor: u8, tail: &[u8]) -> Vec<u8> {
        let mut net_block = Vec::new();
        for (i, n) in nets.iter().enumerate() {
            u32s(&mut net_block, &[n.len() as i64 + 8, i as i64 + 1]);
            net_block.extend_from_slice(n.as_bytes());
        }

        let mut out = b"XZZPCB V1.0".to_vec();
        out.resize(0x20, 0);
        let main = 0x44usize;
        let image = main + 4 + blocks.len();
        let net = image + 4;
        u32s(
            &mut out,
            &[
                (main - 0x20) as i64,
                (image - 0x20) as i64,
                (net - 0x20) as i64,
            ],
        );
        out.resize(0x40, 0);
        u32s(&mut out, &[blocks.len() as i64]);
        u32s(&mut out, &[blocks.len() as i64]);
        out.extend_from_slice(blocks);
        u32s(&mut out, &[0]);
        u32s(&mut out, &[net_block.len() as i64]);
        out.extend_from_slice(&net_block);
        if xor != 0 {
            for b in out.iter_mut() {
                *b ^= xor;
            }
            out[0x10] = xor;
        }
        out.extend_from_slice(tail);
        out
    }

    /// A two-sided board drawn as exporters do: a 1000 x 600 mil top with a
    /// cut corner at the origin and, 100 mil to its right, the bottom seen
    /// from below. Top chips are `U1` to `U3`, bottom ones `U11` to `U13`,
    /// each pin with a short track; one arc track is on layer 3.
    pub fn two_sided(key: &XzzKey) -> Vec<u8> {
        let from_below = |x: f64| 2100.0 - x;
        let mut blocks = Vec::new();
        let corners = [
            (0.0, 0.0),
            (1000.0, 0.0),
            (1000.0, 400.0),
            (800.0, 400.0),
            (800.0, 600.0),
            (0.0, 600.0),
        ];
        for bottom in [false, true] {
            let place = |x: f64| if bottom { from_below(x) } else { x };
            for i in 0..corners.len() {
                let (a, c) = (corners[i], corners[(i + 1) % corners.len()]);
                let mut l = Vec::new();
                u32s(
                    &mut l,
                    &[28, u(place(a.0)), u(a.1), u(place(c.0)), u(c.1), 0, 0],
                );
                block(&mut blocks, 0x05, &l);
            }
            let chips = if bottom {
                [
                    ("U11", 300.0, 320.0),
                    ("U12", 700.0, 150.0),
                    ("U13", 500.0, 100.0),
                ]
            } else {
                [
                    ("U1", 150.0, 120.0),
                    ("U2", 400.0, 200.0),
                    ("U3", 600.0, 480.0),
                ]
            };
            for (n, (name, cx, cy)) in chips.into_iter().enumerate() {
                // Counter-clockwise on the sheet: both halves are drawn as
                // seen from their own side.
                let pins: Vec<(String, f64, f64, u32)> = (0..8)
                    .map(|i| {
                        let (col, y) = if i < 4 { (i, -40.0) } else { (7 - i, 40.0) };
                        let x = place(cx) + f64::from(col) * 25.0 - 37.5;
                        (
                            (i + 1).to_string(),
                            x,
                            cy + y,
                            (n * 8 + i as usize) as u32 + 1,
                        )
                    })
                    .collect();
                let pins: Vec<_> = pins.iter().map(|p| (&*p.0, p.1, p.2, p.3)).collect();
                let mut body = part_plain(&PartDef {
                    name,
                    value: None,
                    pins: &pins,
                    drill: 0.0,
                });
                encrypt(&mut body, key);
                block(&mut blocks, 0x07, &body);
                for &(_, x, y, net) in &pins {
                    let layer = if bottom { 4 } else { 1 };
                    let y2 = if y < cy { y - 20.0 } else { y + 20.0 };
                    let mut l = Vec::new();
                    u32s(
                        &mut l,
                        &[layer, u(x), u(y), u(x), u(y2), u(5.0), i64::from(net)],
                    );
                    block(&mut blocks, 0x05, &l);
                }
            }
        }
        let mut arc = Vec::new();
        u32s(
            &mut arc,
            &[3, u(500.0), u(300.0), u(50.0), 0, u(90.0), u(6.0), 2],
        );
        block(&mut blocks, 0x01, &arc);
        let names: Vec<String> = (1..=24).map(|i| format!("SIG{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        wrap(&names, &blocks, 0, b"")
    }

    /// The plaintext of one part, for [`with_part`].
    pub fn sample_part() -> Vec<u8> {
        part_plain(&PartDef {
            name: "U1",
            value: Some("LDO 3V3"),
            pins: &[("1", 100.0, 100.0, 1), ("2", 140.0, 100.0, 2)],
            drill: 12.0,
        })
    }

    /// A file whose first part block holds `plain`, encrypted with `key`;
    /// a good part follows, so the key is seen to fit.
    pub fn with_part(mut plain: Vec<u8>, key: &XzzKey) -> Vec<u8> {
        let mut good = sample_part();
        encrypt(&mut plain, key);
        encrypt(&mut good, key);
        let mut blocks = Vec::new();
        block(&mut blocks, 0x07, &plain);
        block(&mut blocks, 0x07, &good);
        wrap(&["VCC", "GND"], &blocks, 0, &[])
    }

    /// The board used by the tests.
    pub fn sample(key: &XzzKey, xor: u8) -> Vec<u8> {
        let parts = [
            PartDef {
                name: "U1",
                value: Some("LDO 3V3"),
                pins: &[
                    ("1", 100.0, 100.0, 1),
                    ("2", 140.0, 100.0, 2),
                    ("3", 180.0, 100.0, 3),
                ],
                drill: 0.0,
            },
            PartDef {
                name: "C1",
                value: None,
                pins: &[("1", 300.0, 200.0, 1), ("2", 300.0, 240.0, 2)],
                drill: 0.0,
            },
            PartDef {
                name: "J1",
                value: Some("CONN"),
                pins: &[("A1", 600.0, 300.0, 1), ("A2", 650.0, 300.0, 4)],
                drill: 12.0,
            },
        ];
        file(
            &["VCC", "GND", "NC", "电源"],
            &parts,
            key,
            xor,
            concat!(
                "v6v6555v6v6===x\r\n=359=U1(1)\r\n=OL=U1(2)\r\n=1=X9(1)\r\n\n===y\n",
                r#"{"part":[{"reference":"J1","pad":[{"name":"A1","diode":"420"}]},"#,
                r#"{"reference":"C1","value":"100nF"}]}"#,
            )
            .as_bytes(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{dummy_key, sample, two_sided};
    use super::*;
    use freebv_core::{CopperLayer, DiodeValue};

    fn check(board: &Board) {
        assert_eq!(board.parts.len(), 3);
        assert_eq!(board.pins.len(), 7);
        let u1 = board.find_part("U1").unwrap();
        assert_eq!(board.part(u1).value.as_deref(), Some("LDO 3V3"));
        assert_eq!(board.part(u1).package.as_deref(), Some("PKG"));
        let p2 = board.find_pin(u1, "2").unwrap();
        assert_eq!(board.pin(p2).position, Point::new(140.0, 100.0));
        assert_eq!(board.pin_net_name(p2), Some("GND"));
        // "NC" is no connection.
        let p3 = board.find_pin(u1, "3").unwrap();
        assert_eq!(board.pin(p3).net, None);
        // Diode readings and values from the plain-text tail.
        let p1 = board.find_pin(u1, "1").unwrap();
        assert_eq!(board.pin(p1).diode, Some(DiodeValue::Millivolts(359)));
        assert_eq!(board.pin(p2).diode, Some(DiodeValue::Open));
        assert_eq!(board.pin(p3).diode, None);
        let c1 = board.find_part("C1").unwrap();
        assert_eq!(board.part(c1).value.as_deref(), Some("100nF"));
        let j1 = board.find_part("J1").unwrap();
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        let a2 = board.find_pin(j1, "A2").unwrap();
        assert_eq!(board.pin_net_name(a2), Some("电源"));
        assert_eq!(board.pin(a2).drill, Some(12.0));
        let a1 = board.find_pin(j1, "A1").unwrap();
        assert_eq!(board.pin(a1).diode, Some(DiodeValue::Millivolts(420)));
        assert_eq!(board.pin(a2).diode, None);
        assert!(matches!(
            board.pin(a2).shape,
            Some(PadShape::Rect { width, height, .. }) if width == 20.0 && height == 10.0
        ));
        assert!(!board.outline_is_generated);
        assert_eq!(board.outline.len(), 1);
        assert_eq!(board.vias.len(), 1);
        assert_eq!(board.nails.len(), 1);
        assert_eq!(board.nails[0].probe, 7);
        assert!(board
            .silkscreen
            .iter()
            .any(|s| matches!(&s.kind, SilkKind::Text(t) if t.text == "说明")));
        assert!(board.silkscreen.iter().any(|s| s.part == Some(u1)));
        assert_eq!(board.validate(), Ok(()));
    }

    #[test]
    fn parses_plain_file() {
        let key = dummy_key();
        let file = sample(&key, 0);
        assert!(is_xzz(&file));
        check(&parse(&file, Some(&key)).unwrap());
    }

    #[test]
    fn parses_xor_obfuscated_file() {
        let key = dummy_key();
        let file = sample(&key, 0x5a);
        assert!(is_xzz(&file));
        check(&parse(&file, Some(&key)).unwrap());
    }

    #[test]
    fn two_halves_become_two_sides() {
        let key = dummy_key();
        let board = parse(&two_sided(&key), Some(&key)).unwrap();
        assert_eq!(board.validate(), Ok(()));
        assert_eq!(board.outline.len(), 1);
        assert_eq!(board.bounds().unwrap().max, Point::new(1000.0, 600.0));
        let u11 = board.find_part("U11").unwrap();
        assert_eq!(board.part(u11).side, Side::Bottom);
        let p1 = board.pin(board.find_pin(u11, "1").unwrap());
        assert_eq!(p1.side, Side::Bottom);
        // Pin 1 is lower left seen from below, so lower right from the top.
        assert!(p1.position.distance(Point::new(337.5, 280.0)) < 1e-6);
        let u1 = board.find_part("U1").unwrap();
        assert_eq!(board.part(u1).side, Side::Top);
        assert!(board
            .silkscreen
            .iter()
            .any(|s| s.part == Some(u11) && s.side == Side::Bottom));
        // The net runs over both sides, its tracks on the right layers.
        let tracks = |l| board.tracks.iter().filter(move |t| t.layer == l);
        assert_eq!(tracks(CopperLayer::Top).count(), 24);
        assert_eq!(tracks(CopperLayer::Bottom).count(), 24);
        let arc: Vec<_> = tracks(CopperLayer::Inner(3)).collect();
        assert!(arc.len() > 3 && arc.iter().all(|t| t.width == 6.0));
        assert_eq!(arc[0].net, board.find_net("SIG2"));
        assert_eq!(arc[0].start, Point::new(550.0, 300.0));
    }

    #[test]
    fn missing_and_wrong_keys() {
        let key = dummy_key();
        let file = sample(&key, 0);
        assert!(matches!(parse(&file, None), Err(Error::XzzKeyRequired)));
        let wrong = XzzKey(key.0 ^ 0x0300_0000_0000_0000);
        assert!(wrong.parity_ok());
        assert!(matches!(
            parse(&file, Some(&wrong)),
            Err(Error::XzzKeyRejected)
        ));
    }

    #[test]
    fn des_matches_the_standard() {
        // FIPS 81 / NBS test vector: key 0123456789abcdef.
        let key = XzzKey(0x0123_4567_89ab_cdef);
        let mut block = *b"Now is t";
        encrypt(&mut block, &key);
        assert_eq!(block, [0x3f, 0xa4, 0x0e, 0x8a, 0x98, 0x4d, 0x48, 0x15]);
        decrypt(&mut block, &key);
        assert_eq!(&block, b"Now is t");
    }

    #[test]
    fn key_text() {
        let key = dummy_key();
        assert_eq!(XzzKey::parse(&key.to_text()), Ok(key));
        assert_eq!(XzzKey::parse(" 80 03 05 06 09 0a 0c 00 "), Ok(key));
        assert_eq!(XzzKey::parse("80:03:05:06:09:0A:0C:00"), Ok(key));
        assert_eq!(XzzKey::parse("0x1234"), Err(XzzKeyParseError::Length(4)));
        assert_eq!(
            XzzKey::parse("0x80030506090a0c01"),
            Err(XzzKeyParseError::Parity)
        );
        assert_eq!(format!("{key:?}"), "XzzKey(..)");
    }

    #[test]
    fn arcs_sweep_counter_clockwise() {
        // A 270 degree arc must not be drawn as its 90 degree complement.
        let pts = arc_points(Point::new(0.0, 0.0), 10.0, 0.0, 270.0);
        let mid = pts[pts.len() / 2];
        assert!(mid.x < -5.0 && mid.y > 0.0, "{mid:?}");
        let pts = arc_points(Point::new(0.0, 0.0), 10.0, 270.0, 0.0);
        let mid = pts[pts.len() / 2];
        assert!(mid.x > 5.0 && mid.y < 0.0, "{mid:?}");
    }

    #[test]
    fn decodes_gb2312_and_utf8() {
        // 芯片 in GB2312 is also valid UTF-8 ("оƬ"), which must not win.
        assert_eq!(decode(&[0xd0, 0xbe, 0xc6, 0xac]), "芯片");
        assert_eq!(decode("22µF ×2".as_bytes()), "22µF ×2");
        assert_eq!(decode(b"PP3V3\0"), "PP3V3");
    }

    #[test]
    fn placeholder_values_are_dropped() {
        let mk = |v: String| Part {
            spec: PartSpec {
                value: Some(v),
                ..PartSpec::new("R", Side::Top)
            },
            pins: Vec::new(),
            silk: Vec::new(),
        };
        let serial: Vec<Part> = (0..30).map(|i| mk(format!("Device{i}"))).collect();
        assert!(values_are_placeholders(&serial));
        let real: Vec<Part> = (0..30)
            .map(|i| mk(["10K", "100nF"][i % 2].into()))
            .collect();
        assert!(!values_are_placeholders(&real));
    }

    #[test]
    fn damaged_files_never_panic() {
        let key = dummy_key();
        damage(&sample(&key, 0), &key, 1);
    }

    #[test]
    fn damaged_two_sided_files_never_panic() {
        let key = dummy_key();
        damage(&two_sided(&key), &key, 7);
    }

    fn damage(file: &[u8], key: &XzzKey, step: usize) {
        for cut in (0..file.len()).step_by(step) {
            let _ = parse(&file[..cut], Some(key));
            let mut d = file.to_vec();
            d[cut] ^= 0xff;
            let _ = parse(&d, Some(key));
            let mut d = file.to_vec();
            d[cut] = 0x7f;
            let _ = parse(&d, Some(key));
        }
    }
}
