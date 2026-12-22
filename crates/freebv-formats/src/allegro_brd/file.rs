//! Header, strings and blocks of an Allegro database.

use std::cell::Cell;
use std::collections::HashMap;

use super::err;
use crate::text::contains;
use crate::Error;

/// Where the string table starts.
const STRINGS_AT: usize = 0x1200;
/// The version text, such as `allegro_16.6-S001`, by header layout.
const VERSION_TEXT: usize = 60;
/// Layer counts beyond this mean a damaged padstack.
const MAX_LAYERS: usize = 256;
/// Marks the seventh word of every header.
const HEADER_MARK: u32 = 0x000a_0d0a;

/// Words in file order. Allegro versions are written as in `172` for 17.2.
#[derive(Clone)]
pub struct Words<'a> {
    b: &'a [u8],
    at: usize,
    pub ver: u16,
}

impl<'a> Words<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }

    pub fn word(&mut self) -> Option<u32> {
        let b = self.bytes(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    }

    /// A signed length or coordinate.
    pub fn int(&mut self) -> Option<f64> {
        self.word().map(|w| f64::from(w as i32))
    }

    /// Two 16-bit halves of a word.
    pub fn halves(&mut self) -> Option<[usize; 2]> {
        let w = self.word()? as usize;
        Some([w & 0xffff, w >> 16])
    }

    /// Four bytes of a word.
    pub fn quarters(&mut self) -> Option<[u8; 4]> {
        self.word().map(u32::to_le_bytes)
    }

    /// A floating point number, stored high word first.
    pub fn float(&mut self) -> Option<f64> {
        let (high, low) = (self.word()?, self.word()?);
        Some(f64::from_bits(u64::from(high) << 32 | u64::from(low))).filter(|v| v.is_finite())
    }

    /// The text of a string block (`0x31`), from its start.
    pub fn string(&mut self) -> Option<String> {
        self.skip(4)?;
        let [_, size] = self.halves()?;
        self.skip_from(174, 1)?;
        self.bytes(size).map(text)
    }

    pub fn skip(&mut self, words: usize) -> Option<()> {
        self.bytes(words.checked_mul(4)?).map(|_| ())
    }

    /// Skips words that only exist from version `from` on.
    pub fn skip_from(&mut self, from: u16, words: usize) -> Option<()> {
        self.skip(if self.ver >= from { words } else { 0 })
    }

    /// Skips words that only exist before version `until`.
    pub fn skip_until(&mut self, until: u16, words: usize) -> Option<()> {
        self.skip(if self.ver < until { words } else { 0 })
    }
}

/// Text up to the first zero byte.
fn text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    encoding_rs::WINDOWS_1252
        .decode_without_bom_handling(&b[..end])
        .0
        .trim()
        .to_owned()
}

/// A linked list: key of the first block, and the key that ends it.
#[derive(Debug, Clone, Copy, Default)]
pub struct List {
    pub first: u32,
    pub end: u32,
}

/// The lists this reader follows, by their place in the header.
#[derive(Debug, Clone, Copy)]
#[repr(usize)]
pub enum Head {
    LooseCopper = 0,
    Components = 1,
    Shapes = 3,
    Graphics = 4,
    Nets = 5,
    Areas = 7,
    Footprints = 9,
    Texts = 10,
}

/// What a file's first word says.
enum Version {
    Known(u16),
    /// Before 16.0: a different layout.
    Old,
    Unknown,
}

fn version(magic: u32) -> Version {
    Version::Known(match magic >> 8 {
        0x1300 => 160,
        0x1302 => 161,
        0x1304 | 0x1305 => 162,
        0x130c => 164,
        0x1310 => 165,
        0x1315 => 166,
        0x1404..=0x1407 => 172,
        0x1409 | 0x140e => 174,
        0x1415 => 175,
        0x1500 => 180,
        0x1502 => 181,
        0x1601 => 190,
        _ if magic >> 16 <= 0x12 => return Version::Old,
        // Allegro 14 and 15 have the number in the top byte.
        _ if matches!(magic >> 24, 0x0f..=0x12) && (magic >> 16) & 0xff == 0 => {
            return Version::Old
        }
        _ => return Version::Unknown,
    })
}

pub fn is_allegro(bytes: &[u8]) -> bool {
    let word = |i: usize| {
        let b = bytes.get(i * 4..i * 4 + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    };
    match word(0) {
        None | Some(0) => false,
        Some(magic) => {
            word(6) == Some(HEADER_MARK)
                || !matches!(version(magic), Version::Unknown)
                    && contains(&bytes[..bytes.len().min(STRINGS_AT)], b"allegro")
        }
    }
}

/// Number of words of the blocks with a fixed size: type, words, then
/// `(from, before, words)` for words only some versions have. The four
/// bytes with the type are not counted.
type Size = (u8, usize, &'static [(u16, u16, usize)]);
const ANY: u16 = u16::MAX;
#[rustfmt::skip]
const SIZES: &[Size] = &[
    (0x01, 19, &[(172, ANY, 1)]),
    (0x04,  4, &[(174, ANY, 1)]),
    (0x05, 14, &[(172, ANY, 2)]),
    (0x06,  8, &[(172, ANY, 1)]),
    (0x07,  8, &[(172, ANY, 3), (0, 172, 1)]),
    (0x08,  4, &[(172, ANY, 3), (0, 172, 1)]),
    (0x09, 10, &[(172, ANY, 1), (174, ANY, 1)]),
    (0x0a, 16, &[(172, ANY, 1), (174, ANY, 1)]),
    (0x0c, 13, &[(172, ANY, 2), (174, ANY, 1)]),
    (0x0d,  9, &[(172, ANY, 1), (174, ANY, 1)]),
    (0x0e, 14, &[(172, ANY, 2)]),
    (0x0f,  5, &[(172, ANY, 1), (174, ANY, 1), (0, 190, 8), (190, ANY, 1)]),
    (0x10,  7, &[(172, ANY, 1), (174, ANY, 1)]),
    (0x11,  5, &[(174, ANY, 1)]),
    (0x12,  5, &[(165, ANY, 1), (174, ANY, 1)]),
    (0x14,  7, &[(172, ANY, 1)]),
    (0x15,  9, &[(172, ANY, 1)]),
    (0x16,  9, &[(172, ANY, 1)]),
    (0x17,  9, &[(172, ANY, 1)]),
    (0x1a, 21, &[]),
    (0x1b, 13, &[(172, ANY, 1)]),
    (0x20,  9, &[(174, ANY, 10)]),
    (0x22,  9, &[(172, ANY, 1)]),
    (0x23, 16, &[(164, ANY, 4), (174, ANY, 1)]),
    (0x24, 12, &[(172, ANY, 1)]),
    (0x26,  4, &[(172, ANY, 1), (174, ANY, 1)]),
    (0x28, 15, &[(172, ANY, 3), (0, 172, 1)]),
    (0x29, 13, &[]),
    (0x2b, 16, &[(164, ANY, 1), (172, ANY, 1)]),
    (0x2c,  7, &[(172, ANY, 3), (0, 172, 1)]),
    (0x2d, 14, &[(172, ANY, 3), (0, 172, 1)]),
    (0x2e,  8, &[(172, ANY, 1)]),
    (0x2f,  7, &[]),
    (0x30,  7, &[(172, ANY, 6), (0, 172, 3), (174, ANY, 1), (181, ANY, 1)]),
    (0x32, 18, &[(172, ANY, 2)]),
    (0x33, 17, &[(172, ANY, 2)]),
    (0x34,  7, &[(172, ANY, 1)]),
    (0x35, 30, &[]),
    (0x38, 10, &[(0, 166, 5), (166, ANY, 2), (174, ANY, 1)]),
    (0x39, 14, &[]),
    (0x3a,  3, &[(174, ANY, 1)]),
    (0x3e, 10, &[]),
];

/// Where to find a block.
#[derive(Debug, Clone, Copy)]
struct Place {
    kind: u8,
    at: usize,
}

/// A block, to be read word by word.
pub struct Block<'a> {
    pub kind: u8,
    /// The three bytes after the type; often a layer in the last two.
    pub head: [u8; 3],
    pub words: Words<'a>,
}

pub struct File<'a> {
    bytes: &'a [u8],
    pub ver: u16,
    /// Mils per coordinate unit.
    pub scale: f64,
    lists: Vec<List>,
    /// Key of the subclass name list of each layer class.
    layers: Vec<u32>,
    strings: HashMap<u32, &'a [u8]>,
    blocks: HashMap<u32, Place>,
    /// Font table (block `0x36`, code 8).
    fonts: Vec<[f64; 2]>,
    /// Steps left for following lists: damaged lists may run in circles.
    steps: Cell<usize>,
}

impl<'a> File<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, Error> {
        let word = |at: usize| {
            let b = bytes.get(at..at + 4).and_then(|b| b.try_into().ok());
            b.map(u32::from_le_bytes)
                .ok_or_else(|| err("the file header is cut short"))
        };
        let magic = word(0)?;
        let ver = match version(magic) {
            Version::Known(v) => v,
            Version::Old => {
                return Err(err(
                    "saved by an Allegro version before 16.0, whose files FreeBV cannot read; \
                     open it in Allegro 16 or later and save it again",
                ))
            }
            Version::Unknown => return Err(err(format!("unknown Allegro version {magic:#010x}"))),
        };
        if word(8)? == 2 {
            return Err(err("this is a footprint drawing (.dra), not a board"));
        }

        // The header grew twice; everything after the lists moved with it.
        let (lists_at, list_count, text_at) = match ver {
            0..=179 => (0x3c, 23, 0xf8),
            180 => (0x60, 24, 0x124),
            _ => (0x60, 24, 0x144),
        };
        let mut lists = Vec::new();
        for i in 0..list_count {
            let at = lists_at + 8 * i;
            lists.push(List {
                end: word(at)?,
                first: word(at + 4)?,
            });
        }
        let units_at = text_at + VERSION_TEXT + if ver < 180 { 4 * 19 } else { 4 * 11 };
        let (xref_end, string_count, after) = if ver < 180 {
            let at = units_at + 4;
            (word(at + 8)?, word(at + 16)?, at + 20)
        } else {
            (word(0x28)?, word(0x34)?, units_at + 12)
        };
        let divisor_at = after + 4 * 53;
        let unit = match word(units_at)? & 0xff {
            1 => 1.0,
            2 => 1000.0,
            3 => crate::geom::MM,
            4 => crate::geom::MM * 10.0,
            5 => crate::geom::MM / 1000.0,
            u => return Err(err(format!("unknown board unit {u}"))),
        };
        let divisor = word(divisor_at)?;
        if divisor == 0 {
            return Err(err("the header gives no coordinate precision"));
        }
        let layers_at = divisor_at + 4 + 4 * if ver < 181 { 110 } else { 102 };
        let layers = (0..28)
            .map(|i| word(layers_at + 8 * i + 4))
            .collect::<Result<_, _>>()?;

        let mut file = File {
            bytes,
            ver,
            scale: unit / f64::from(divisor),
            lists,
            layers,
            strings: HashMap::new(),
            blocks: HashMap::new(),
            fonts: Vec::new(),
            steps: Cell::new(0),
        };
        let at = file.read_strings(string_count)?;
        file.index_blocks(at, xref_end as usize)?;
        file.steps.set(1000 + 16 * file.blocks.len());
        Ok(file)
    }

    /// Reads the string table; gives the offset after it.
    fn read_strings(&mut self, count: u32) -> Result<usize, Error> {
        let mut at = STRINGS_AT;
        for i in 0..count {
            let next = (|| {
                let key = self.bytes.get(at..at + 4)?.try_into().ok()?;
                let rest = &self.bytes[at + 4..];
                let len = rest.iter().position(|&c| c == 0)?;
                self.strings.insert(u32::from_le_bytes(key), &rest[..len]);
                Some(at + 4 + (len + 4) / 4 * 4)
            })();
            at = next.ok_or_else(|| err(format!("string {} of {count} is cut short", i + 1)))?;
        }
        Ok(at)
    }

    fn index_blocks(&mut self, mut at: usize, xref_end: usize) -> Result<(), Error> {
        while let Some(&kind) = self.bytes.get(at) {
            if kind == 0 {
                if self.bytes[at..].iter().any(|&b| b != 0) {
                    return Err(err(format!("unexpected data after the blocks, at {at:#x}")));
                }
                break;
            }
            if kind == 0x27 {
                // Cross references of the constraint manager: runs to a
                // place given in the header.
                if xref_end == 0 {
                    break;
                }
                let end = xref_end - 1;
                if end <= at || end > self.bytes.len() {
                    return Err(err(format!("block 0x27 at {at:#x} has a bad end")));
                }
                at = end;
                continue;
            }
            let mut w = self.words(at + 4);
            let known = SIZES.iter().find(|s| s.0 == kind);
            let read = match known {
                Some((_, base, extra)) => {
                    let extra = (extra.iter())
                        .filter(|(from, before, _)| (*from..*before).contains(&self.ver))
                        .map(|e| e.2)
                        .sum::<usize>();
                    w.clone().word().and_then(|key| {
                        w.skip(base + extra)?;
                        Some(Some(key))
                    })
                }
                None => self.skip_block(kind, at, &mut w),
            };
            let Some(key) = read else {
                let known = known.is_some() || VARIABLE.contains(&kind);
                let what = if known { "damaged" } else { "unknown" };
                return Err(err(format!("{what} block {kind:#04x} at {at:#x}")));
            };
            if let Some(key) = key {
                self.blocks.insert(key, Place { kind, at });
            }
            at = w.at;
        }
        Ok(())
    }

    fn words(&self, at: usize) -> Words<'a> {
        Words {
            b: self.bytes,
            at,
            ver: self.ver,
        }
    }

    /// Gets past a block whose size depends on what is in it. Gives its
    /// key, if it has one.
    fn skip_block(&mut self, kind: u8, at: usize, w: &mut Words<'a>) -> Option<Option<u32>> {
        let ver = self.ver;
        let head = self.bytes.get(at + 1..at + 4)?;
        // Text and other bytes are filled up to a whole word.
        let pad = |n: usize| n.div_ceil(4);
        let code = usize::from(head[1]) | usize::from(head[2]) << 8;
        let mut key = w.clone().word();
        match kind {
            0x03 => {
                w.skip(2)?;
                w.skip_from(172, 1)?;
                let [form, size] = w.halves()?;
                w.skip_from(172, 1)?;
                match form & 0xff {
                    0x65 => {}
                    0x64 | 0x66 | 0x67 | 0x6a => w.skip(1)?,
                    0x69 => w.skip(2)?,
                    0x68 | 0x6b | 0x6d | 0x6e | 0x6f | 0x71 | 0x73 | 0x78 => w.skip(pad(size))?,
                    0x6c => {
                        let n = w.word()? as usize;
                        w.skip(n)?;
                    }
                    0x70 | 0x74 => {
                        let [pairs, size] = w.halves()?;
                        w.skip(pad(size) + pairs)?;
                    }
                    0xf6 => w.skip(20)?,
                    _ if size == 4 || size == 8 => w.skip(size / 4)?,
                    _ => return None,
                }
            }
            0x1c => {
                read_padstack(usize::from(head[1]), w)?;
            }
            0x1d => {
                w.skip(4)?;
                let [a, b] = w.halves()?;
                w.skip(b * if ver == 161 { 12 } else { 14 } + a * 64)?;
                w.skip_from(172, 1)?;
            }
            0x1e => {
                w.skip(3)?;
                w.skip_from(161, 1)?;
                let size = w.word()? as usize;
                w.skip_from(172, 1)?;
                w.skip(pad(size))?;
            }
            0x1f => {
                w.skip(5)?;
                let [_, n] = w.halves()?;
                w.skip(match ver {
                    175.. => n * 96 + 2,
                    172.. => n * 70 + 2,
                    162.. => n * 70 + 1,
                    _ => n * 60 + 1,
                })?;
            }
            0x21 => {
                let size = w.word()? as usize;
                key = w.word();
                w.skip(size.checked_sub(12)?.div_ceil(4))?;
            }
            0x2a => {
                w.skip_from(174, 1)?;
                w.skip(code * if ver < 165 { 9 } else { 3 })?;
                key = w.word();
            }
            0x31 => {
                w.skip(4)?;
                let [_, size] = w.halves()?;
                w.skip_from(174, 1)?;
                w.skip(pad(size))?;
            }
            0x36 => {
                w.skip(2)?;
                w.skip_from(172, 1)?;
                let (n, used) = (w.word()? as usize, w.word()? as usize);
                w.skip(2)?;
                w.skip_from(174, 1)?;
                if code == 8 && self.fonts.is_empty() {
                    let mut w = w.clone();
                    for _ in 0..used.min(n) {
                        w.skip(2)?;
                        let (height, width) = (w.int()?, w.int()?);
                        self.fonts.push([height, width]);
                        w.skip(4)?;
                        w.skip(usize::from((174..190).contains(&ver)))?;
                        w.skip_from(172, 8)?;
                    }
                }
                let from = |v: u16, words: usize| if ver >= v { words } else { 0 };
                w.skip(n.checked_mul(match code {
                    0x02 => 22 + from(164, 3) + from(172, 2),
                    0x03 => 8 + from(172, 8) + from(174, 1),
                    0x05 => 7 + from(175, 1),
                    0x06 => 2 + if ver < 172 { 50 } else { 0 },
                    0x08 => 8 + from(172, 8) + usize::from((174..190).contains(&ver)),
                    0x0b => 254,
                    0x0c => 58,
                    0x0d => 50,
                    0x0f => 5,
                    0x10 => 27 + from(180, 1),
                    0x12 => 263,
                    _ => return None,
                })?)?;
            }
            0x37 => {
                w.skip(3)?;
                let room = w.word()? as usize;
                w.skip(2)?;
                w.skip_from(174, 1)?;
                w.skip(room)?;
            }
            0x3b => {
                key = None;
                let size = w.word()? as usize;
                w.skip(42)?;
                w.skip_from(172, 1)?;
                w.skip(pad(size))?;
            }
            0x3c => {
                w.skip(1)?;
                w.skip_from(174, 1)?;
                let n = w.word()? as usize;
                w.skip(n)?;
            }
            _ => return None,
        }
        Some(key)
    }

    /// The block with this key.
    pub fn block(&self, key: u32) -> Option<Block<'a>> {
        let p = self.blocks.get(&key)?;
        Some(Block {
            kind: p.kind,
            head: self.bytes.get(p.at + 1..p.at + 4)?.try_into().ok()?,
            words: self.words(p.at + 4),
        })
    }

    /// The block with this key, if it has this type.
    pub fn block_of(&self, kind: u8, key: u32) -> Option<Block<'a>> {
        self.block(key).filter(|b| b.kind == kind)
    }

    pub fn string(&self, key: u32) -> Option<String> {
        self.strings
            .get(&key)
            .map(|s| text(s))
            .filter(|s| !s.is_empty())
    }

    /// Text of a property (`0x03`), and the number that says which one it is.
    pub fn property(&self, block: &Block<'a>) -> Option<(u16, String)> {
        let mut w = block.words.clone();
        w.skip(2)?;
        w.skip_from(172, 1)?;
        let [form, size] = w.halves()?;
        w.skip_from(172, 1)?;
        if block.kind != 0x03 || form & 0xff != 0x68 {
            return None;
        }
        let text = text(w.bytes(size)?);
        let code = u16::from_le_bytes([block.head[1], block.head[2]]);
        (!text.is_empty()).then_some((code, text))
    }

    pub fn list(&self, head: Head) -> List {
        self.lists[head as usize]
    }

    /// Height and width of the characters of a font, by its number.
    pub fn font(&self, number: u8) -> Option<[f64; 2]> {
        self.fonts.get(usize::from(number).checked_sub(1)?).copied()
    }

    /// Number of subclasses that a layer class has a name for.
    pub fn subclasses(&self, class: u8) -> usize {
        (self.layers.get(usize::from(class)))
            .and_then(|&key| self.block_of(0x2a, key))
            .map_or(0, |b| usize::from(b.head[1]) | usize::from(b.head[2]) << 8)
    }

    /// The blocks of a list. Fails when lists run in circles.
    pub fn follow(&self, list: List) -> Result<Vec<Block<'a>>, Error> {
        self.follow_by(list, |b| {
            // Most blocks have the next key right after their own.
            let at = match b.kind {
                0x08 if self.ver >= 172 => 2,
                0x08 | 0x0d | 0x11 => 2,
                0x2b => 7,
                _ => 1,
            };
            let mut w = b.words.clone();
            w.skip(at)?;
            w.word()
        })
    }

    pub fn follow_by(
        &self,
        list: List,
        next: impl Fn(&Block<'a>) -> Option<u32>,
    ) -> Result<Vec<Block<'a>>, Error> {
        let mut out = Vec::new();
        let mut key = list.first;
        while key != 0 && key != list.end {
            let Some(block) = self.block(key) else { break };
            let left = self.steps.get();
            if left == 0 {
                return Err(err("the lists in the file run in circles"));
            }
            self.steps.set(left - 1);
            key = next(&block).unwrap_or(0);
            out.push(block);
        }
        Ok(out)
    }
}

/// Block types [`File::skip_block`] knows.
const VARIABLE: [u8; 12] = [
    0x03, 0x1c, 0x1d, 0x1e, 0x1f, 0x21, 0x2a, 0x31, 0x36, 0x37, 0x3b, 0x3c,
];

/// One pad shape of a padstack.
#[derive(Debug, Clone, Copy, Default)]
pub struct PadFigure {
    pub kind: u8,
    pub size: [f64; 2],
    /// Corner radius or chamfer, where the version has one.
    pub corner: Option<f64>,
    pub offset: [f64; 2],
    /// The polygon of a drawn shape.
    pub shape: u32,
}

/// What a pin or via is made of.
#[derive(Debug, Clone, Default)]
pub struct Padstack {
    /// Copper on each layer it spans, top first.
    pub pads: Vec<PadFigure>,
    /// Hole size; both the same unless it is a slot. Zero without a hole.
    pub hole: [f64; 2],
    pub plated: bool,
}

/// Reads block `0x1c`. `tail` is the second byte of its head.
pub fn read_padstack(tail: usize, w: &mut Words) -> Option<Padstack> {
    let old = w.ver < 172;
    w.skip(3)?;
    let (drill, slot, flags, layers);
    if old {
        drill = w.int()?;
        w.skip(5)?;
        flags = w.quarters()?[1] & 0x01;
        w.skip(1)?;
        layers = w.halves()?[1];
        w.skip(5)?;
        slot = [w.int()?, w.int()?];
        w.skip(1)?;
        w.skip_from(165, 1)?;
    } else {
        w.skip(3)?;
        flags = w.quarters()?[2] & 0x20;
        w.skip(3)?;
        layers = w.halves()?[0];
        w.skip(4)?;
        drill = w.int()?;
        w.skip(2)?;
        slot = [w.int()?, w.int()?];
        w.skip(6 + 21)?;
        w.skip_from(180, 8)?;
    }
    if layers > MAX_LAYERS {
        return None;
    }
    // Masks, paste and the like come first, then a group for each layer:
    // antipad, thermal relief, pad and, since 17.2, keepout.
    let (fixed, group) = match w.ver {
        0..=164 => (10, 3),
        165..=171 => (11, 3),
        _ => (21, 4),
    };
    let count = fixed + layers * group;
    let mut pads = Vec::new();
    for i in 0..count {
        let kind = w.quarters()?[0];
        w.skip_from(172, 1)?;
        let size = [w.int()?, w.int()?];
        let corner = if old { None } else { Some(w.int()?) };
        let offset = [w.int()?, w.int()?];
        w.skip_from(172, 1)?;
        let shape = w.word()?;
        if old && i + 1 < count {
            w.skip(1)?;
        }
        if i >= fixed && (i - fixed) % group == 2 {
            pads.push(PadFigure {
                kind,
                size,
                corner,
                offset,
                shape,
            });
        }
    }
    w.skip(tail * if old { 8 } else { 10 })?;
    Some(Padstack {
        pads,
        hole: if slot[1] > 0.0 { slot } else { [drill; 2] },
        plated: flags != 0,
    })
}
