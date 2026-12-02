//! Binary Eagle boards (Eagle 3 to 5, before the XML format).
//!
//! The file is a stream of 24-byte records. Each record's first two bytes
//! name its kind, and container records (libraries, packages, elements,
//! signals, ...) give the number of records nested under them. Long strings
//! that do not fit in a record are stored once, in order, in a free-text
//! block after the records.
//!
//! The record layouts are ported from KiCad's binary Eagle importer
//! (`common/io/eagle/eagle_bin_parser.cpp`, GPL-2.0-or-later), which in turn
//! ported them from pcb-rnd's `io_eagle` plugin (`eagle_bin.c`, by Tibor
//! Palinkas and Erich S. Heinzle). Like KiCad, this module rebuilds the
//! board as Eagle XML and hands it to the XML reader ([`crate::eagle`]), so
//! both formats share one board mapping.
//!
//! Coordinates are in units of 0.1 micrometre; rotations are 12-bit
//! fractions of a full turn.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// True if `bytes` start like a binary Eagle drawing.
pub fn is_eagle_binary(bytes: &[u8]) -> bool {
    bytes.len() >= 48
        && bytes[0] == 0x10
        && (bytes[1] & 0x7f) == 0
        && (3..=5).contains(&bytes[8])
        && bytes[24] == 0x11
}

#[derive(Clone, Copy)]
enum Field {
    /// Bit mask on one byte, a yes/no flag.
    Bmb(usize, u8),
    /// Unsigned bit field: offset, width in bytes, first and last bit.
    Ubf(usize, usize, u32, u32),
    /// Signed little-endian integer: offset, length.
    Int(usize, usize),
    /// Unsigned little-endian integer: offset, length.
    Uint(usize, usize),
    /// NUL-padded string: offset, length.
    Str(usize, usize),
    /// Raw bytes as hex.
    Raw(usize, usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Count {
    /// The count is of direct children.
    Direct,
    /// The count is of all nested records.
    Recursive,
    /// As `Recursive`, less one.
    RecursiveMinus1,
}

struct Row {
    cmd: u16,
    mask: u16,
    name: Option<&'static str>,
    /// Child counts: offset, length, kind, optional wrapper node name.
    subs: &'static [(usize, usize, Count, Option<&'static str>)],
    attrs: &'static [(&'static str, Field)],
}

const SECT_START: u16 = 0x1000;
const SECT_LIBRARY: u16 = 0x1500;
const SECT_PACKAGES: u16 = 0x1900;
const SECT_BOARD: u16 = 0x1b00;
const SECT_SIGNAL: u16 = 0x1c00;
const SECT_SYMBOL: u16 = 0x1d00;
const SECT_PACKAGE: u16 = 0x1e00;
const SECT_SCHEMANET: u16 = 0x1f00;
const SECT_POLYGON: u16 = 0x2100;
const SECT_LINE: u16 = 0x2200;
const SECT_ARC: u16 = 0x2400;
const SECT_CIRCLE: u16 = 0x2500;
const SECT_RECTANGLE: u16 = 0x2600;
const SECT_HOLE: u16 = 0x2800;
const SECT_VIA: u16 = 0x2900;
const SECT_PAD: u16 = 0x2a00;
const SECT_SMD: u16 = 0x2b00;
const SECT_PIN: u16 = 0x2c00;
const SECT_GATE: u16 = 0x2d00;
const SECT_ELEMENT: u16 = 0x2e00;
const SECT_ELEMENT2: u16 = 0x2f00;
const SECT_INSTANCE: u16 = 0x3000;
const SECT_TEXT: u16 = 0x3100;
const SECT_LONGTEXT: u16 = 0x3200;
const SECT_NETBUSLABEL: u16 = 0x3300;
const SECT_SMASHEDNAME: u16 = 0x3400;
const SECT_SMASHEDVALUE: u16 = 0x3500;
const SECT_PACKAGEVARIANT: u16 = 0x3600;
const SECT_DEVICE: u16 = 0x3700;
const SECT_PART: u16 = 0x3800;
const SECT_SCHEMABUS: u16 = 0x3a00;
const SECT_CONTACTREF: u16 = 0x3e00;
const SECT_SMASHEDPART: u16 = 0x3f00;
const SECT_SMASHEDGATE: u16 = 0x4000;
const SECT_ATTRIBUTE: u16 = 0x4100;
const SECT_ATTRIBUTEVALUE: u16 = 0x4200;
const SECT_SMASHEDXREF: u16 = 0x4400;
const SECT_DEVICES: u16 = 0x1700;
const SECT_SYMBOLS: u16 = 0x1800;
const SECT_LAYER: u16 = 0x1300;

use Count::*;
use Field::*;

/// Shared layout of the text-like records.
const TEXT_ATTRS: &[(&str, Field)] = &[
    ("layer", Ubf(3, 1, 0, 7)),
    ("x", Int(4, 4)),
    ("y", Int(8, 4)),
    ("size", Uint(12, 2)),
    ("ratio", Ubf(14, 2, 2, 6)),
    ("bin_rot", Ubf(16, 2, 0, 11)),
    ("mirrored", Ubf(16, 2, 12, 12)),
    ("spin", Ubf(16, 2, 14, 14)),
    ("textfield", Str(18, 6)),
];

const BOUNDS: [(&str, Field); 4] = [
    ("minx", Int(4, 2)),
    ("miny", Int(6, 2)),
    ("maxx", Int(8, 2)),
    ("maxy", Int(10, 2)),
];

#[rustfmt::skip]
static SCRIPT: &[Row] = &[
    Row { cmd: SECT_START, mask: 0xff7f, name: Some("drawing"),
        subs: &[(4, 4, RecursiveMinus1, None)],
        attrs: &[("numsecs", Int(4, 4)), ("v1", Int(8, 1)), ("v2", Int(9, 1))] },
    Row { cmd: 0x1100, mask: 0xffff, name: Some("unknown11"), subs: &[], attrs: &[] },
    Row { cmd: 0x1200, mask: 0xff7f, name: Some("grid"), subs: &[], attrs: &[] },
    Row { cmd: SECT_LAYER, mask: 0xff7f, name: Some("layer"), subs: &[],
        attrs: &[("number", Ubf(3, 1, 0, 7)), ("name", Str(15, 9))] },
    Row { cmd: 0x1400, mask: 0xff00, name: Some("schema"),
        subs: &[(4, 4, Direct, None)], attrs: &[("xref_format", Str(19, 5))] },
    Row { cmd: SECT_LIBRARY, mask: 0xff7f, name: Some("library"),
        subs: &[(4, 4, Recursive, None), (8, 4, Recursive, None), (12, 4, Recursive, None)],
        attrs: &[("name", Str(16, 8))] },
    Row { cmd: SECT_DEVICES, mask: 0xff7f, name: Some("devices"),
        subs: &[(4, 4, Direct, None)], attrs: &[("library", Str(16, 8))] },
    Row { cmd: SECT_SYMBOLS, mask: 0xff7f, name: Some("symbols"),
        subs: &[(4, 4, Recursive, None)], attrs: &[("library", Str(16, 8))] },
    Row { cmd: SECT_PACKAGES, mask: 0xff5f, name: Some("packages"),
        subs: &[(4, 4, Recursive, None)],
        attrs: &[("desc", Str(10, 6)), ("library", Str(16, 8))] },
    Row { cmd: 0x1a00, mask: 0xff00, name: Some("schemasheet"),
        subs: &[(2, 2, Direct, None)], attrs: &[] },
    Row { cmd: SECT_BOARD, mask: 0xff37, name: Some("board"),
        subs: &[
            (12, 4, Recursive, Some("libraries")),
            (2, 2, Direct, Some("plain")),
            (16, 4, Recursive, Some("elements")),
            (20, 4, Recursive, Some("signals")),
        ],
        attrs: &BOUNDS },
    Row { cmd: SECT_SIGNAL, mask: 0xffb3, name: Some("signal"),
        subs: &[(2, 2, Recursive, None)], attrs: &[("name", Str(16, 8))] },
    Row { cmd: SECT_SYMBOL, mask: 0xff7f, name: Some("symbol"),
        subs: &[(2, 2, Recursive, None)], attrs: &[("name", Str(16, 8))] },
    Row { cmd: SECT_PACKAGE, mask: 0xff00, name: Some("package"),
        subs: &[(2, 2, Recursive, None)],
        attrs: &[("desc", Str(13, 5)), ("name", Str(18, 6))] },
    Row { cmd: SECT_SCHEMANET, mask: 0xff00, name: Some("schemanet"),
        subs: &[(2, 2, Recursive, None)], attrs: &[("name", Str(16, 8))] },
    Row { cmd: 0x2000, mask: 0xff00, name: Some("path"),
        subs: &[(2, 2, Recursive, None)], attrs: &[] },
    Row { cmd: SECT_POLYGON, mask: 0xff00, name: Some("polygon"),
        subs: &[(2, 2, Direct, None)],
        attrs: &[("half_width", Uint(12, 2)), ("layer", Ubf(18, 1, 0, 7))] },
    Row { cmd: SECT_LINE, mask: 0xff00, name: Some("wire"), subs: &[],
        attrs: &[
            ("layer", Ubf(3, 1, 0, 7)),
            ("half_width", Int(20, 2)),
            ("ccw", Bmb(22, 0x20)),
            ("linetype", Ubf(23, 1, 0, 7)),
            ("linetype_0_x1", Int(4, 4)),
            ("linetype_0_y1", Int(8, 4)),
            ("linetype_0_x2", Int(12, 4)),
            ("linetype_0_y2", Int(16, 4)),
            ("arc_negflags", Ubf(19, 1, 0, 4)),
            ("arc_c1", Int(7, 1)),
            ("arc_c2", Int(11, 1)),
            ("arc_c3", Int(15, 1)),
            ("arc_x1", Int(4, 3)),
            ("arc_y1", Int(8, 3)),
            ("arc_x2", Int(12, 3)),
            ("arc_y2", Int(16, 3)),
        ] },
    Row { cmd: SECT_ARC, mask: 0xff7f, name: Some("arc"), subs: &[],
        attrs: &[
            ("layer", Ubf(3, 1, 0, 7)),
            ("half_width", Int(20, 2)),
            ("ccw", Bmb(22, 0x20)),
            ("arctype", Ubf(23, 1, 0, 7)),
            ("arc_negflags", Ubf(19, 1, 0, 7)),
            ("arc_c1", Int(7, 1)),
            ("arc_c2", Int(11, 1)),
            ("arc_c3", Int(15, 1)),
            ("arc_x1", Int(4, 3)),
            ("arc_y1", Int(8, 3)),
            ("arc_x2", Int(12, 3)),
            ("arc_y2", Int(16, 3)),
            ("arctype_other_x1", Int(4, 4)),
            ("arctype_other_y1", Int(8, 4)),
            ("arctype_other_x2", Int(12, 4)),
            ("arctype_other_y2", Int(16, 4)),
        ] },
    Row { cmd: SECT_CIRCLE, mask: 0xff53, name: Some("circle"), subs: &[],
        attrs: &[
            ("layer", Ubf(3, 1, 0, 7)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("radius", Int(12, 4)),
            ("half_width", Int(20, 4)),
        ] },
    Row { cmd: SECT_RECTANGLE, mask: 0xff00, name: Some("rectangle"), subs: &[],
        attrs: &[
            ("layer", Ubf(3, 1, 0, 7)),
            ("x1", Int(4, 4)),
            ("y1", Int(8, 4)),
            ("x2", Int(12, 4)),
            ("y2", Int(16, 4)),
            ("bin_rot", Int(20, 2)),
        ] },
    Row { cmd: 0x2700, mask: 0xff00, name: Some("junction"), subs: &[], attrs: &[] },
    Row { cmd: SECT_HOLE, mask: 0xff53, name: Some("hole"), subs: &[],
        attrs: &[("x", Int(4, 4)), ("y", Int(8, 4)), ("half_drill", Ubf(12, 2, 0, 15))] },
    Row { cmd: SECT_VIA, mask: 0xff00, name: Some("via"), subs: &[],
        attrs: &[
            ("shape", Int(2, 1)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("half_drill", Ubf(12, 2, 0, 15)),
            ("half_diameter", Ubf(14, 2, 0, 15)),
        ] },
    // Eagle 3 pads and SMDs: no rotation, name inline at 16. Only used for
    // version 3 files (see `V3_ROWS`).
    Row { cmd: SECT_PAD, mask: 0xffdf, name: Some("pad"), subs: &[],
        attrs: &[
            ("shape", Int(2, 1)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("half_drill", Ubf(12, 2, 0, 15)),
            ("half_diameter", Ubf(14, 2, 0, 15)),
            ("name", Str(16, 8)),
        ] },
    Row { cmd: SECT_SMD, mask: 0xff80, name: Some("smd"), subs: &[],
        attrs: &[
            ("roundness", Int(2, 1)),
            ("layer", Ubf(3, 1, 0, 7)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("half_dx", Ubf(12, 2, 0, 15)),
            ("half_dy", Ubf(14, 2, 0, 15)),
            ("name", Str(16, 8)),
        ] },
    Row { cmd: SECT_PAD, mask: 0xff5f, name: Some("pad"), subs: &[],
        attrs: &[
            ("shape", Int(2, 1)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("half_drill", Ubf(12, 2, 0, 15)),
            ("half_diameter", Ubf(14, 2, 0, 15)),
            ("bin_rot", Int(16, 2)),
            ("name", Str(19, 5)),
        ] },
    Row { cmd: SECT_SMD, mask: 0xff00, name: Some("smd"), subs: &[],
        attrs: &[
            ("roundness", Int(2, 1)),
            ("layer", Ubf(3, 1, 0, 7)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("half_dx", Ubf(12, 2, 0, 15)),
            ("half_dy", Ubf(14, 2, 0, 15)),
            ("bin_rot", Ubf(16, 2, 0, 11)),
            ("name", Str(19, 5)),
        ] },
    Row { cmd: SECT_PIN, mask: 0xff7f, name: Some("pin"), subs: &[],
        attrs: &[("x", Int(4, 4)), ("y", Int(8, 4)), ("bin_rot", Ubf(12, 1, 6, 7)), ("name", Str(14, 10))] },
    Row { cmd: SECT_GATE, mask: 0xff7f, name: Some("gate"), subs: &[],
        attrs: &[("name", Str(16, 8))] },
    Row { cmd: SECT_ELEMENT, mask: 0xff00, name: Some("element"),
        subs: &[(2, 2, Direct, None)],
        attrs: &[
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("library", Int(12, 2)),
            ("package", Int(14, 2)),
            ("bin_rot", Ubf(16, 2, 0, 11)),
            ("mirrored", Bmb(17, 0x10)),
            ("spin", Bmb(17, 0x40)),
        ] },
    Row { cmd: SECT_ELEMENT2, mask: 0xff5f, name: Some("element2"), subs: &[],
        attrs: &[("name", Str(2, 8)), ("value", Str(10, 14))] },
    Row { cmd: SECT_INSTANCE, mask: 0xff00, name: Some("instance"),
        subs: &[(2, 2, Direct, None)], attrs: &[] },
    Row { cmd: SECT_TEXT, mask: 0xff53, name: Some("text"), subs: &[],
        attrs: &[
            ("layer", Ubf(3, 1, 0, 7)),
            ("x", Int(4, 4)),
            ("y", Int(8, 4)),
            ("half_size", Uint(12, 2)),
            ("ratio", Ubf(14, 2, 2, 6)),
            ("bin_rot", Ubf(16, 2, 0, 11)),
            ("mirrored", Ubf(16, 2, 12, 12)),
            ("spin", Ubf(16, 2, 14, 14)),
            ("textfield", Str(18, 6)),
        ] },
    Row { cmd: SECT_LONGTEXT, mask: 0xffff, name: Some("longtext"), subs: &[],
        attrs: &[("textfield", Str(2, 22))] },
    Row { cmd: SECT_NETBUSLABEL, mask: 0xff00, name: Some("netbuslabel"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: SECT_SMASHEDNAME, mask: 0xff00, name: Some("name"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: SECT_SMASHEDVALUE, mask: 0xff00, name: Some("value"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: SECT_PACKAGEVARIANT, mask: 0xff7f, name: Some("packagevariant"),
        subs: &[(2, 2, Direct, None)],
        attrs: &[("table", Str(6, 13)), ("name", Str(19, 5))] },
    Row { cmd: SECT_DEVICE, mask: 0xff7f, name: Some("device"),
        subs: &[(4, 2, Recursive, Some("variants")), (2, 2, Recursive, Some("gates"))],
        attrs: &[("prefix", Str(8, 5)), ("desc", Str(13, 5)), ("name", Str(18, 5))] },
    Row { cmd: SECT_PART, mask: 0xff00, name: Some("part"),
        subs: &[(2, 2, Recursive, None)],
        attrs: &[("name", Str(11, 5)), ("value", Str(16, 8))] },
    Row { cmd: SECT_SCHEMABUS, mask: 0xff00, name: None, subs: &[], attrs: &[("name", Str(4, 20))] },
    Row { cmd: 0x3c00, mask: 0xff7f, name: Some("variantconnections"), subs: &[],
        attrs: &[("pads", Raw(2, 22))] },
    Row { cmd: 0x3d00, mask: 0xff00, name: None, subs: &[], attrs: &[] },
    Row { cmd: SECT_CONTACTREF, mask: 0xff57, name: Some("contactref"), subs: &[],
        attrs: &[("partnumber", Int(4, 2)), ("pin", Int(6, 2))] },
    Row { cmd: SECT_SMASHEDPART, mask: 0xff7f, name: Some("smashedpart"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: SECT_SMASHEDGATE, mask: 0xff7f, name: Some("smashedgate"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: SECT_ATTRIBUTE, mask: 0xff00, name: Some("attribute"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: SECT_ATTRIBUTEVALUE, mask: 0xff7f, name: Some("attribute-value"), subs: &[],
        attrs: &[("symbol", Str(2, 5)), ("attribute", Str(7, 17))] },
    Row { cmd: 0x4300, mask: 0xff00, name: Some("frame"), subs: &[], attrs: &[] },
    Row { cmd: SECT_SMASHEDXREF, mask: 0xff7f, name: Some("smashedxref"), subs: &[], attrs: TEXT_ATTRS },
    Row { cmd: 0x5300, mask: 0xffff, name: None, subs: &[], attrs: &[] },
    Row { cmd: 0x2d84, mask: 0xffff, name: None, subs: &[], attrs: &[] },
];

/// Rows with the Eagle 3 pad layout; skipped for later versions.
fn is_v3_row(row: &Row) -> bool {
    (row.cmd == SECT_PAD && row.mask == 0xffdf) || (row.cmd == SECT_SMD && row.mask == 0xff80)
}

/// Nesting limit, against hostile input.
const MAX_DEPTH: usize = 64;

#[derive(Default)]
struct Node {
    id: u16,
    name: &'static str,
    props: BTreeMap<&'static str, String>,
    text: Option<String>,
    children: Vec<Node>,
}

impl Node {
    fn new(id: u16, name: &'static str) -> Node {
        Node {
            id,
            name,
            ..Default::default()
        }
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.props.get(k).map(String::as_str)
    }

    fn int(&self, k: &str) -> Option<i64> {
        self.get(k)?.parse().ok()
    }

    fn set(&mut self, k: &'static str, v: impl ToString) {
        self.props.insert(k, v.to_string());
    }

    fn walk(&mut self, f: &mut impl FnMut(&mut Node)) {
        f(self);
        for c in &mut self.children {
            c.walk(f);
        }
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    major: u8,
    /// String fields that point into the free-text block, in record order:
    /// path of child indices to the node, and the field.
    long_refs: Vec<(Vec<usize>, &'static str)>,
}

fn u32_le(b: &[u8]) -> u32 {
    b.iter().rev().fold(0, |acc, &x| (acc << 8) | x as u32)
}

impl Reader<'_> {
    fn field(&self, at: usize, f: Field) -> Option<String> {
        let b = self.buf;
        let bytes = |off: usize, len: usize| b.get(at + off..at + off + len);
        Some(match f {
            Bmb(off, mask) => if bytes(off, 1)?[0] & mask != 0 {
                "yes"
            } else {
                "no"
            }
            .to_owned(),
            Ubf(off, len, first, last) => {
                let v = u32_le(bytes(off, len)?) >> first;
                (v & ((1u32 << (last - first + 1)) - 1)).to_string()
            }
            Int(off, len) => {
                let raw = bytes(off, len)?;
                let mut v = u32_le(raw) as i64;
                if raw[len - 1] & 0x80 != 0 {
                    v -= 1i64 << (8 * len);
                }
                v.to_string()
            }
            Uint(off, len) => u32_le(bytes(off, len)?).to_string(),
            Str(off, len) => {
                let raw = bytes(off, len)?;
                let end = raw.iter().position(|&c| c == 0).unwrap_or(len);
                String::from_utf8_lossy(&raw[..end]).into_owned()
            }
            Raw(off, len) => bytes(off, len)?.iter().fold(String::new(), |mut s, x| {
                let _ = write!(s, "{x:02x}");
                s
            }),
        })
    }

    /// Reads one record and the records nested under it into `parent`.
    /// `left` counts the records still expected at this level. Returns the
    /// number of records read, or 0 at the free-text block.
    fn block(&mut self, left: &mut i64, parent: &mut Node, path: &mut Vec<usize>) -> Option<i64> {
        let b = self.buf;
        if b.get(self.pos..self.pos + 2) == Some(&[0x13, 0x12]) {
            *left = 0;
            return Some(0);
        }
        if self.pos + 24 > b.len() || path.len() > MAX_DEPTH {
            return None;
        }
        let at = self.pos;
        self.pos += 24;
        if *left < 0 && b[at] == 0x10 {
            *left = i64::from(u32_le(&b[at + 4..at + 8]) as i32);
        }
        let row = SCRIPT.iter().find(|r| {
            let [ch, cl] = r.cmd.to_be_bytes();
            let [mh, ml] = r.mask.to_be_bytes();
            ch == b[at] & mh && cl == b[at + 1] & ml && !(self.major > 3 && is_v3_row(r))
        })?;
        let mut node = Node::new(row.cmd, row.name.unwrap_or("unknown"));
        path.push(parent.children.len());
        for &(name, f) in row.attrs {
            let v = self.field(at, f)?;
            if let Str(off, _) = f {
                if b.get(at + off) == Some(&0x7f) && at + off + 5 <= b.len() {
                    self.long_refs.push((path.clone(), name));
                }
            }
            node.props.insert(name, v);
        }
        *left -= 1;
        let mut read = 1;
        for &(off, len, kind, wrap) in row.subs {
            let mut n = u32_le(b.get(at + off..at + off + len)?) as i64;
            let target: &mut Node = match wrap {
                Some(w) => {
                    node.children.push(Node::new(0, w));
                    path.push(node.children.len() - 1);
                    node.children.last_mut().unwrap()
                }
                None => &mut node,
            };
            if kind == Direct {
                for _ in 0..n {
                    if *left <= 0 {
                        break;
                    }
                    match self.block(left, target, path)? {
                        0 => break,
                        r => read += r,
                    }
                }
            } else {
                if kind == RecursiveMinus1 && n > 0 {
                    n -= 1;
                }
                let mut rem = n;
                for _ in 0..n {
                    if rem <= 0 {
                        break;
                    }
                    match self.block(&mut rem, target, path)? {
                        0 => break,
                        r => {
                            *left -= r;
                            read += r;
                        }
                    }
                }
            }
            if wrap.is_some() {
                path.pop();
            }
        }
        path.pop();
        parent.children.push(node);
        Some(read)
    }

    /// The free-text block: NUL-separated strings.
    fn notes(&mut self) -> Vec<String> {
        let b = self.buf;
        if b.get(self.pos..self.pos + 2) != Some(&[0x13, 0x12]) {
            return Vec::new();
        }
        let Some(len) = b.get(self.pos + 4..self.pos + 8).map(u32_le) else {
            return Vec::new();
        };
        let start = self.pos + 8;
        let Some(blob) = b.get(start..start.saturating_add(len as usize)) else {
            return Vec::new();
        };
        blob.split(|&c| c == 0)
            .take_while(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    }
}

fn node_at<'a>(root: &'a mut Node, path: &[usize]) -> Option<&'a mut Node> {
    let mut n = root;
    for &i in path {
        n = n.children.get_mut(i)?;
    }
    Some(n)
}

/// Assigns free-text strings to the fields that point at them. The block
/// holds them in record order, but each record writes its own fields last
/// first.
fn resolve_long_text(root: &mut Node, refs: &[(Vec<usize>, &'static str)], notes: Vec<String>) {
    if refs.is_empty() {
        return;
    }
    let mut placed: Vec<Option<String>> = vec![None; refs.len()];
    let mut strings = notes.into_iter();
    if strings.len() == refs.len() {
        let mut first = 0;
        while first < refs.len() {
            let mut end = first + 1;
            while end < refs.len() && refs[end].0 == refs[first].0 {
                end += 1;
            }
            for slot in placed[first..end].iter_mut().rev() {
                *slot = strings.next();
            }
            first = end;
        }
    } else {
        // Counts differ: fall back to plain order.
        for slot in &mut placed {
            *slot = strings.next();
        }
    }
    for ((path, field), s) in refs.iter().zip(placed) {
        if let (Some(n), Some(s)) = (node_at(root, path), s) {
            n.props.insert(field, s);
        }
    }
}

/// Arc centre and sweep of a wire or arc record (pcb-rnd's `arc_decode`).
/// Sets `x1`..`y2` and `curve` (degrees, positive counter-clockwise).
fn arc_decode(n: &mut Node, arc_type: i64, line_type: i64) {
    let int = |n: &Node, k: &str| n.int(k).unwrap_or(0);
    let fix = |num: i64, neg: bool| match (num < 0, num > 0, neg) {
        (false, true, true) => num - 0x80_0000,
        (true, false, false) => num + 0x80_0000,
        _ => num,
    };
    if line_type == 129 || arc_type == 0 {
        let flags = int(n, "arc_negflags");
        let x1 = fix(int(n, "arc_x1"), flags & 0x02 != 0);
        let y1 = fix(int(n, "arc_y1"), flags & 0x04 != 0);
        let x2 = fix(int(n, "arc_x2"), flags & 0x08 != 0);
        let y2 = fix(int(n, "arc_y2"), flags & 0x10 != 0);
        let mut c = (int(n, "arc_c1") & 0xff)
            | ((int(n, "arc_c2") & 0xff) << 8)
            | ((int(n, "arc_c3") & 0xff) << 16);
        if c & 0x80_0000 != 0 {
            c -= 0x100_0000;
        }
        let c = fix(c, flags & 0x01 != 0);
        let (x3, y3) = ((x1 + x2) / 2, (y1 + y2) / 2);
        let (cx, cy) = if x1 == x2 && y1 == y2 {
            (x1, y1)
        } else if (x2 - x1).abs() < (y2 - y1).abs() {
            (c, (x3 - c) * (x2 - x1) / (y2 - y1) + y3)
        } else {
            ((y3 - c) * (y2 - y1) / (x2 - x1) + x3, c)
        };
        n.set("x1", x1);
        n.set("y1", y1);
        n.set("x2", x2);
        n.set("y2", y2);
        let a1 = ((y1 - cy) as f64).atan2((x1 - cx) as f64).to_degrees();
        let a2 = ((y2 - cy) as f64).atan2((x2 - cx) as f64).to_degrees();
        let mut d = a2 - a1;
        while d < -180.0 {
            d += 360.0;
        }
        while d > 180.0 {
            d -= 360.0;
        }
        if d.abs() > 1e-6 && (x1, y1) != (x2, y2) {
            n.set("curve", d);
        }
    } else if (line_type > 0 && line_type < 129) || arc_type > 0 {
        let (x1, y1, x2, y2) = if n.props.contains_key("arctype_other_x1") {
            (
                int(n, "arctype_other_x1"),
                int(n, "arctype_other_y1"),
                int(n, "arctype_other_x2"),
                int(n, "arctype_other_y2"),
            )
        } else {
            (
                int(n, "linetype_0_x1"),
                int(n, "linetype_0_y1"),
                int(n, "linetype_0_x2"),
                int(n, "linetype_0_y2"),
            )
        };
        let dir = if n.get("ccw") == Some("yes") { 1 } else { -1 };
        let sweep = match (line_type, arc_type) {
            (0x78..=0x7b, _) | (_, 1..=4) => 90,
            (0x7c..=0x7f, _) | (_, 5..=8) => 180,
            _ => 0,
        };
        n.set("x1", x1);
        n.set("y1", y1);
        n.set("x2", x2);
        n.set("y2", y2);
        if sweep != 0 {
            n.set("curve", dir * sweep);
        }
    }
}

/// Doubles a half-size field into its full name.
fn doubled(n: &mut Node, from: &str, to: &'static str) {
    if let Some(v) = n.int(from) {
        n.set(to, 2 * v);
    }
}

fn is_text(id: u16) -> bool {
    matches!(
        id,
        SECT_TEXT
            | SECT_NETBUSLABEL
            | SECT_SMASHEDNAME
            | SECT_SMASHEDVALUE
            | SECT_SMASHEDPART
            | SECT_SMASHEDGATE
            | SECT_ATTRIBUTE
            | SECT_SMASHEDXREF
    )
}

/// Folds `longtext` records into the text record before them.
fn fold_long_text(n: &mut Node) {
    let mut kept: Vec<Node> = Vec::with_capacity(n.children.len());
    let mut host = false;
    for c in std::mem::take(&mut n.children) {
        if c.id == SECT_LONGTEXT {
            if host {
                if let (Some(prev), Some(t)) = (kept.last_mut(), c.get("textfield")) {
                    prev.set("textfield", t);
                }
            }
            host = false;
            continue;
        }
        host = is_text(c.id) && c.props.contains_key("textfield");
        kept.push(c);
    }
    n.children = kept;
    for c in &mut n.children {
        fold_long_text(c);
    }
}

/// Converts decimicrons to millimetres.
fn to_mm(v: &str) -> Option<String> {
    let v: f64 = v.parse().ok()?;
    Some(format!("{}", v * 0.0001))
}

/// Rewrites the record tree into the shape of an Eagle XML board.
fn post_process(root: &mut Node) -> Option<()> {
    fold_long_text(root);
    let drawing = root.children.first_mut()?;
    let board = drawing.children.iter_mut().find(|c| c.id == SECT_BOARD)?;

    // Libraries hold bare `packages` records; wrap each in a library, named
    // after its packages, with repeated names made unique.
    let libraries = board.children.iter_mut().find(|c| c.name == "libraries")?;
    if !libraries.children.iter().any(|c| c.id == SECT_LIBRARY) {
        let pkgs = std::mem::take(&mut libraries.children);
        libraries.children = pkgs
            .into_iter()
            .filter(|c| c.id == SECT_PACKAGES)
            .map(|p| {
                let mut lib = Node::new(SECT_LIBRARY, "library");
                lib.children.push(p);
                lib
            })
            .collect();
    }
    let mut seen_libs: BTreeMap<String, usize> = BTreeMap::new();
    for (li, lib) in libraries.children.iter_mut().enumerate() {
        let pkgs_name = lib
            .children
            .iter()
            .find(|c| c.id == SECT_PACKAGES)
            .and_then(|p| p.get("library"))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("lib{}", li + 1));
        let count = seen_libs.entry(pkgs_name.clone()).or_default();
        *count += 1;
        let name = if *count > 1 {
            format!("{pkgs_name}_{}", *count - 1)
        } else {
            pkgs_name
        };
        lib.set("name", name);
        if let Some(pkgs) = lib.children.iter_mut().find(|c| c.id == SECT_PACKAGES) {
            let mut seen: BTreeMap<String, usize> = BTreeMap::new();
            for (pi, pkg) in pkgs.children.iter_mut().enumerate() {
                let base = pkg
                    .get("name")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("pkg{}", pi + 1));
                let count = seen.entry(base.clone()).or_default();
                *count += 1;
                let name = if *count > 1 {
                    format!("{base}_{}", *count - 1)
                } else {
                    base
                };
                pkg.set("name", name);
            }
        }
    }

    // Elements take their name and value from the `element2` record under
    // them; their library and package are 1-based ordinals.
    let libs = &board
        .children
        .iter()
        .find(|c| c.name == "libraries")?
        .children;
    let package = |lib: i64, pkg: i64| -> Option<(&Node, &Node)> {
        let lib = libs.get(usize::try_from(lib - 1).ok()?)?;
        let pkgs = lib.children.iter().find(|c| c.id == SECT_PACKAGES)?;
        Some((lib, pkgs.children.get(usize::try_from(pkg - 1).ok()?)?))
    };
    let mut element_info = Vec::new();
    if let Some(elements) = board.children.iter().find(|c| c.name == "elements") {
        for el in &elements.children {
            let mut name = String::new();
            let mut value = String::new();
            for c in el.children.iter().filter(|c| c.id == SECT_ELEMENT2) {
                name = c.get("name").unwrap_or_default().to_owned();
                value = c.get("value").unwrap_or_default().to_owned();
            }
            if name == "-" {
                name = "HYPHEN".into();
            }
            let resolved = package(
                el.int("library").unwrap_or(0),
                el.int("package").unwrap_or(0),
            );
            // Pad names of the package in record order, for contact refs.
            let pads: Vec<String> = resolved
                .map(|(_, p)| {
                    p.children
                        .iter()
                        .filter(|c| matches!(c.id & 0xff00, SECT_PAD | SECT_SMD | SECT_PIN))
                        .map(|c| c.get("name").unwrap_or_default().to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let names = resolved.map(|(l, p)| {
                (
                    l.get("name").unwrap_or_default().to_owned(),
                    p.get("name").unwrap_or_default().to_owned(),
                )
            });
            element_info.push((name, value, names, pads));
        }
    }
    if let Some(elements) = board.children.iter_mut().find(|c| c.name == "elements") {
        for (el, (name, value, names, _)) in elements.children.iter_mut().zip(&element_info) {
            el.set("name", name);
            el.set("value", value);
            if let Some((l, p)) = names {
                el.set("library", l);
                el.set("package", p);
            }
            // Smashed name and value become XML attributes.
            let mut smashed = false;
            for c in &mut el.children {
                let attr = match c.id {
                    SECT_SMASHEDNAME => "NAME",
                    SECT_SMASHEDVALUE => "VALUE",
                    _ => continue,
                };
                smashed = true;
                c.name = "attribute";
                c.id = SECT_ATTRIBUTE;
                c.props.remove("textfield");
                c.set("name", attr);
            }
            if smashed {
                el.set("smashed", "yes");
            }
        }
    }
    if let Some(signals) = board.children.iter_mut().find(|c| c.name == "signals") {
        for sig in &mut signals.children {
            for cr in sig.children.iter_mut().filter(|c| c.id == SECT_CONTACTREF) {
                let Some(info) = cr
                    .int("partnumber")
                    .and_then(|i| element_info.get(usize::try_from(i - 1).ok()?))
                else {
                    continue;
                };
                let pin = cr.int("pin").unwrap_or(0);
                let pad = usize::try_from(pin - 1)
                    .ok()
                    .and_then(|i| info.3.get(i))
                    .cloned()
                    .unwrap_or_else(|| pin.to_string());
                cr.set("element", &info.0);
                cr.set("pad", pad);
            }
        }
    }

    root.walk(&mut |n| {
        match n.id {
            SECT_LINE => {
                let lt = n.int("linetype").unwrap_or(-1);
                if lt >= 0 {
                    for (from, to) in [
                        ("linetype_0_x1", "x1"),
                        ("linetype_0_y1", "y1"),
                        ("linetype_0_x2", "x2"),
                        ("linetype_0_y2", "y2"),
                    ] {
                        if let Some(v) = n.get(from).map(str::to_owned) {
                            n.set(to, v);
                        }
                    }
                    doubled(n, "half_width", "width");
                }
                if lt > 0 {
                    arc_decode(n, -1, lt);
                }
            }
            SECT_ARC => {
                let at = n.int("arctype").unwrap_or(-1);
                if at >= 0 {
                    doubled(n, "half_width", "width");
                }
                arc_decode(n, at, -1);
                // The XML reader draws arcs as curved wires.
                n.name = "wire";
            }
            SECT_CIRCLE => doubled(n, "half_width", "width"),
            SECT_SMD => {
                doubled(n, "half_dx", "dx");
                doubled(n, "half_dy", "dy");
            }
            SECT_PAD | SECT_HOLE | SECT_VIA | SECT_TEXT => {
                doubled(n, "half_drill", "drill");
                doubled(n, "half_diameter", "diameter");
                doubled(n, "half_size", "size");
            }
            _ => {}
        }
        if n.id == SECT_PAD {
            let shape = match n.int("shape") {
                Some(0) => Some("square"),
                Some(1) => Some("round"),
                Some(2) => Some("octagon"),
                Some(3) => Some("long"),
                Some(4) => Some("offset"),
                _ => None,
            };
            match shape {
                Some(s) => n.set("shape", s),
                None => {
                    n.props.remove("shape");
                }
            }
        }
        if is_text(n.id) {
            n.text = n.get("textfield").map(str::to_owned);
        }
        let rotatable = matches!(
            n.id,
            SECT_SMD | SECT_PIN | SECT_RECTANGLE | SECT_PAD | SECT_ELEMENT | SECT_INSTANCE
        ) || is_text(n.id);
        if rotatable {
            if let Some(r) = n.int("bin_rot") {
                let flag = |k| n.get(k).is_some_and(|v| v != "no" && v != "0");
                let deg = if n.id == SECT_PIN || n.id == SECT_INSTANCE {
                    (r & 3) as f64 * 90.0
                } else {
                    360.0 * (r & 0xfff) as f64 / 4096.0
                };
                let mut rot = String::new();
                if flag("spin") {
                    rot.push('S');
                }
                if flag("mirrored") {
                    rot.push('M');
                }
                let _ = write!(rot, "R{deg}");
                n.set("rot", rot);
            }
        }
    });

    // Polygon outlines become vertices, from each wire's start point.
    root.walk(&mut |n| {
        if n.id != SECT_POLYGON {
            return;
        }
        doubled(n, "half_width", "width");
        for c in &mut n.children {
            if c.id != SECT_LINE {
                continue;
            }
            let mut v = Node::new(0, "vertex");
            for (from, to) in [("x1", "x"), ("y1", "y"), ("curve", "curve")] {
                if let Some(s) = c.get(from) {
                    v.set(to, s);
                }
            }
            *c = v;
        }
    });

    root.walk(&mut |n| {
        for k in [
            "x", "y", "x1", "y1", "x2", "y2", "width", "drill", "diameter", "radius", "size", "dx",
            "dy",
        ] {
            if let Some(v) = n.get(k).and_then(to_mm) {
                n.set(k, v);
            }
        }
    });
    Some(())
}

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

fn to_xml(n: &Node, out: &mut String) {
    out.push('<');
    out.push_str(n.name);
    for (k, v) in &n.props {
        let _ = write!(out, " {k}=\"");
        escape(v, out);
        out.push('"');
    }
    out.push('>');
    if let Some(t) = &n.text {
        escape(t, out);
    }
    for c in &n.children {
        to_xml(c, out);
    }
    out.push_str("</");
    out.push_str(n.name);
    out.push('>');
}

/// Rebuilds a binary Eagle board as Eagle XML.
pub fn to_eagle_xml(bytes: &[u8]) -> Option<String> {
    if !is_eagle_binary(bytes) {
        return None;
    }
    let mut r = Reader {
        buf: bytes,
        pos: 0,
        major: bytes[8],
        long_refs: Vec::new(),
    };
    let mut root = Node::new(0, "eagle");
    let mut left = -1;
    r.block(&mut left, &mut root, &mut Vec::new())?;
    let notes = r.notes();
    let refs = std::mem::take(&mut r.long_refs);
    resolve_long_text(&mut root, &refs, notes);
    post_process(&mut root)?;
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    to_xml(&root, &mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Option<Vec<u8>> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/eagle/blink1_b1a-binary-v5.brd");
        std::fs::read(p).ok()
    }

    /// Signal wires end on the pads they connect, which checks package
    /// placement, rotation and mirroring as well as the net names.
    #[test]
    fn wires_end_on_pins() {
        use freebv_core::{Point, Side};
        let Some(bytes) = sample() else { return };
        let xml = to_eagle_xml(&bytes).unwrap();
        let b = crate::eagle::parse(&bytes).unwrap();
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let mils = |n: roxmltree::Node, k: &str| -> f64 {
            n.attribute(k).unwrap().parse::<f64>().unwrap() / 0.0254
        };
        let (mut checked, mut bottom) = (0, 0);
        for sig in doc.descendants().filter(|n| n.has_tag_name("signal")) {
            let name = sig.attribute("name").unwrap();
            let ends: Vec<Point> = sig
                .children()
                .filter(|n| n.has_tag_name("wire"))
                .flat_map(|w| {
                    [
                        Point::new(mils(w, "x1"), mils(w, "y1")),
                        Point::new(mils(w, "x2"), mils(w, "y2")),
                    ]
                })
                .collect();
            if ends.is_empty() {
                continue;
            }
            let net = b.find_net(name).unwrap_or_else(|| panic!("net {name}"));
            for &pin in &b.net(net).pins {
                let p = b.pin(pin);
                let d = ends
                    .iter()
                    .map(|e| e.distance(p.position))
                    .fold(f64::INFINITY, f64::min);
                let part = &b.part(p.part);
                assert!(
                    d < 2.0,
                    "{name}: {}.{} is {d:.1} mil from any wire",
                    part.name,
                    p.number
                );
                checked += 1;
                if part.side == Side::Bottom {
                    bottom += 1;
                }
            }
        }
        assert!(checked >= 30, "{checked} pins checked");
        // Bottom parts confirm the mirroring (rotate, then mirror in X).
        assert!(bottom >= 10, "{bottom} bottom-side pins checked");
    }

    #[test]
    fn no_panics_on_damaged_input() {
        let Some(bytes) = sample() else { return };
        // Sampled cut points and damage throughout.
        for cut in (0..bytes.len()).step_by(211) {
            let _ = to_eagle_xml(&bytes[..cut]);
            let mut d = bytes.clone();
            d[cut] ^= 0xa5;
            let _ = to_eagle_xml(&d);
        }
    }
}
