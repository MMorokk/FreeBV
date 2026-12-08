//! ASUS FZ boardview files.
//!
//! An FZ file is a small container around two zlib streams:
//!
//! ```text
//! [4 bytes header][zlib: content][4 bytes][zlib: description][u32 LE: len]
//! ```
//!
//! The content stream starts at offset 4. The description (a parts list)
//! starts at `file_len - len + 4`. Most files are also encrypted as a whole
//! with RC6 in an 8-bit cipher feedback mode, see [`decrypt`].
//!
//! **FreeBV does not ship the decryption key** and never fetches one. The
//! caller passes a key the user supplied ([`FzKey`]), usually through
//! [`crate::LoadOptions`]. An encrypted file without a key fails with
//! [`Error::FzKeyRequired`], and a key that does not decrypt the file fails
//! with [`Error::FzKeyRejected`], so the application can ask the user for one.
//! Unencrypted files open without a key.
//!
//! The decompressed content is `!`-separated text. `A!` lines start a block
//! and name its columns; `S!` lines are records:
//!
//! ```text
//! A!REFDES!COMP_INSERTION_CODE!SYM_NAME!SYM_MIRROR!SYM_ROTATE!
//! S!U1!IC!QFN32!NO!90!                       (mirror YES = bottom side)
//! A!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!PIN_X!PIN_Y!TEST_POINT!RADIUS!
//! S!VCC!U1!1!VDD!1500!2000!!7.5!
//! A!TESTVIA!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!TESTVIA_X!TESTVIA_Y!TEST_POINT!RADIUS!
//! S!Y!GND!U1!2!GND!1600!2000!T!10!
//! ```
//!
//! Coordinates are mils unless a `UNIT:millimeters` line appears. Many
//! exporters write that line on files that are really in mils, so it is only
//! honoured when the coordinates span no more than 700 units (a board in mm).
//! Some files leave `PIN_NUMBER` as `0` and put the ball name (`AJ31`) in
//! `PIN_NAME`; the name is used as the number then.
//!
//! The description stream is tab-separated, two header lines then
//! `part_no, description, quantity, locations, ...`, where `locations` is a
//! comma-separated list of reference designators. The description becomes
//! each listed part's value.
//!
//! The layout follows public descriptions of the format (OpenBoardView's
//! FZFile and BoardRipper's FZ_FORMAT.md). No code was copied.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;

use freebv_core::{BoardBuilder, PartId, PartSpec, PinSpec, Point, Side};

use crate::text::{decode_text, numbered_lines, parse_float, parse_int};
use crate::{Error, Format};

const F: Format = Format::Fz;
/// Number of 32-bit words in an expanded RC6 key with 20 rounds.
pub const KEY_WORDS: usize = 44;
const ROUNDS: usize = 20;
/// Largest coordinate span still believed when a file says it is in mm.
const MM_PLAUSIBLE_MAX_SPAN: f64 = 700.0;
const MM: f64 = 1000.0 / 25.4;

/// An expanded RC6 key (44 words) for decrypting FZ files.
///
/// Users supply this; FreeBV never contains one.
#[derive(Clone, PartialEq, Eq)]
pub struct FzKey(pub [u32; KEY_WORDS]);

/// Why a piece of text could not be read as an [`FzKey`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("an FZ key is 44 hexadecimal words; found {found}")]
pub struct FzKeyParseError {
    pub found: usize,
}

impl FzKey {
    /// Reads a key from text: 44 hexadecimal 32-bit words, separated by
    /// anything that is not a letter or digit. If any word is written with a
    /// `0x` prefix, only `0x` words count (so surrounding prose in a key file
    /// is ignored); otherwise only words of exactly eight hex digits count.
    pub fn parse(text: &str) -> Result<FzKey, FzKeyParseError> {
        let tokens: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        let prefixed = tokens
            .iter()
            .any(|t| t.len() > 2 && (t.starts_with("0x") || t.starts_with("0X")));
        let words: Vec<u32> = tokens
            .iter()
            .filter_map(|t| {
                let hex = if prefixed {
                    t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"))?
                } else if t.len() == 8 {
                    t
                } else {
                    return None;
                };
                if hex.is_empty() || hex.len() > 8 {
                    return None;
                }
                u32::from_str_radix(hex, 16).ok()
            })
            .collect();
        let found = words.len();
        let arr: [u32; KEY_WORDS] = words.try_into().map_err(|_| FzKeyParseError { found })?;
        Ok(FzKey(arr))
    }

    /// The key as text that [`FzKey::parse`] reads back: four `0x` words per
    /// line.
    pub fn to_text(&self) -> String {
        self.0
            .chunks(4)
            .map(|c| {
                c.iter()
                    .map(|w| format!("0x{w:08x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl fmt::Debug for FzKey {
    /// Never prints the key itself, so it cannot end up in logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FzKey(..)")
    }
}

/// One RC6 block encryption of `state` with the expanded key `s`.
fn rc6_block(s: &[u32; KEY_WORDS], [mut a, mut b, mut c, mut d]: [u32; 4]) -> [u32; 4] {
    b = b.wrapping_add(s[0]);
    d = d.wrapping_add(s[1]);
    for i in 1..=ROUNDS {
        let t = b
            .wrapping_mul(b.wrapping_mul(2).wrapping_add(1))
            .rotate_left(5);
        let u = d
            .wrapping_mul(d.wrapping_mul(2).wrapping_add(1))
            .rotate_left(5);
        a = (a ^ t).rotate_left(u & 31).wrapping_add(s[2 * i]);
        c = (c ^ u).rotate_left(t & 31).wrapping_add(s[2 * i + 1]);
        (a, b, c, d) = (b, c, d, a);
    }
    a = a.wrapping_add(s[2 * ROUNDS + 2]);
    c = c.wrapping_add(s[2 * ROUNDS + 3]);
    [a, b, c, d]
}

/// Runs the FZ cipher over `data`. The cipher is RC6 in 8-bit cipher
/// feedback mode with a zero IV: each byte is XORed with the low byte of the
/// first word of RC6(last 16 ciphertext bytes).
fn cfb8(data: &mut [u8], key: &FzKey, decrypting: bool) {
    let mut window = [0u8; 16];
    for byte in data.iter_mut() {
        let words: [u32; 4] = std::array::from_fn(|i| {
            u32::from_le_bytes([
                window[4 * i],
                window[4 * i + 1],
                window[4 * i + 2],
                window[4 * i + 3],
            ])
        });
        let keystream = rc6_block(&key.0, words)[0] as u8;
        let cipher = if decrypting { *byte } else { *byte ^ keystream };
        *byte ^= keystream;
        window.rotate_left(1);
        window[15] = cipher;
    }
}

/// Decrypts FZ data in place.
pub fn decrypt(data: &mut [u8], key: &FzKey) {
    cfb8(data, key, true);
}

/// Encrypts FZ data in place (the inverse of [`decrypt`]). FreeBV uses this
/// only to build test files.
pub fn encrypt(data: &mut [u8], key: &FzKey) {
    cfb8(data, key, false);
}

/// True if a zlib header sits at offset 4.
fn zlib_at_4(data: &[u8]) -> bool {
    matches!(data, [_, _, _, _, 0x78, flg, ..] if (0x7800u16 | *flg as u16) % 31 == 0)
}

/// True if the bytes look like an unencrypted FZ file. Encrypted files cannot
/// be recognised without the key.
pub fn is_plain_fz(data: &[u8]) -> bool {
    data.len() > 12 && zlib_at_4(data) && description_len(data).is_some()
}

/// True if `key` turns the start of `data` into an FZ container. Cheap: only
/// the first six bytes are decrypted.
pub fn key_fits(data: &[u8], key: &FzKey) -> bool {
    let mut head = data[..data.len().min(6)].to_vec();
    decrypt(&mut head, key);
    zlib_at_4(&head)
}

fn description_len(data: &[u8]) -> Option<usize> {
    let tail: [u8; 4] = data.get(data.len().checked_sub(4)?..)?.try_into().ok()?;
    let len = u32::from_le_bytes(tail) as usize;
    (len >= 4 && len <= data.len() - 4).then_some(len)
}

/// The most a stream may inflate to. Real boards are a few MiB; a file
/// that inflates past this is a zip bomb, not a board.
const MAX_INFLATED: u64 = 512 * 1024 * 1024;

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    inflate_limited(data, MAX_INFLATED)
}

/// Inflates a zlib stream, or None if it is damaged or would inflate to
/// more than `limit` bytes.
fn inflate_limited(data: &[u8], limit: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    // One byte past the limit tells a stream of exactly `limit` bytes from
    // a longer one.
    flate2::read::ZlibDecoder::new(data)
        .take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .ok()?;
    (out.len() as u64 <= limit).then_some(out)
}

/// Splits a decrypted container into decompressed content and description.
fn unpack(data: &[u8]) -> Result<(Vec<u8>, Option<Vec<u8>>), Error> {
    if !zlib_at_4(data) {
        return Err(Error::invalid(F, "not an FZ container"));
    }
    let content =
        inflate(&data[4..]).ok_or_else(|| Error::invalid(F, "content stream is damaged"))?;
    // The description is optional; converters are sometimes a few bytes off.
    let description = description_len(data).and_then(|len| {
        let start = data.len() - len + 4;
        [start, start - 4, start + 4]
            .into_iter()
            .filter(|&s| s + 2 <= data.len() && s > 4 && zlib_at_4(&data[s - 4..]))
            .find_map(|s| inflate(&data[s..]))
    });
    Ok((content, description))
}

/// Parses an FZ file, decrypting it with `key` if it is encrypted.
pub fn parse(bytes: &[u8], key: Option<&FzKey>) -> Result<freebv_core::Board, Error> {
    if bytes.len() < 12 {
        return Err(Error::invalid(F, "file is too short"));
    }
    if zlib_at_4(bytes) {
        if let Ok((content, descr)) = unpack(bytes) {
            return parse_text(
                &decode_text(&content),
                descr.as_deref().map(decode_text).as_deref(),
            );
        }
    }
    let key = key.ok_or(Error::FzKeyRequired)?;
    if !key_fits(bytes, key) {
        return Err(Error::FzKeyRejected);
    }
    let mut data = bytes.to_vec();
    decrypt(&mut data, key);
    let (content, descr) = unpack(&data)?;
    parse_text(
        &decode_text(&content),
        descr.as_deref().map(decode_text).as_deref(),
    )
}

struct RawPin {
    part: String,
    number: String,
    name: Option<String>,
    net: String,
    pos: Point,
    probe: Option<i32>,
    radius: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Block {
    Other,
    Parts,
    Pins,
    Nails,
}

/// Parses decompressed FZ content and (optional) description text.
pub fn parse_text(content: &str, description: Option<&str>) -> Result<freebv_core::Board, Error> {
    let mut block = Block::Other;
    let mut declared_mm = false;
    let mut parts: Vec<PartSpec> = Vec::new();
    let mut pins: Vec<RawPin> = Vec::new();
    let mut nails: Vec<(String, Point, Side)> = Vec::new();

    for (_, line) in numbered_lines(content) {
        if line.eq_ignore_ascii_case("UNIT:millimeters") || line.eq_ignore_ascii_case("UNIT:mm") {
            declared_mm = true;
            continue;
        }
        let mut fields = line.split('!');
        match fields.next() {
            Some("A") => {
                block = match fields.next().unwrap_or("") {
                    "REFDES" => Block::Parts,
                    "NET_NAME" => Block::Pins,
                    "TESTVIA" => Block::Nails,
                    _ => Block::Other,
                };
                continue;
            }
            Some("S") => {}
            _ => continue,
        }
        let f: Vec<&str> = fields.map(str::trim).collect();
        let get = |i: usize| f.get(i).copied().unwrap_or("");
        match block {
            Block::Other => {}
            Block::Parts => {
                if get(0).is_empty() {
                    continue;
                }
                let side = if get(3).eq_ignore_ascii_case("YES") {
                    Side::Bottom
                } else {
                    Side::Top
                };
                parts.push(PartSpec {
                    package: Some(get(2).to_owned()).filter(|s| !s.is_empty()),
                    rotation: parse_float(get(4)),
                    ..PartSpec::new(get(0), side)
                });
            }
            Block::Pins => {
                let (Some(x), Some(y)) = (parse_float(get(4)), parse_float(get(5))) else {
                    continue;
                };
                let (number, name) = match (get(2), get(3)) {
                    ("" | "0", name) if !name.is_empty() => (name.to_owned(), None),
                    (num, name) => (
                        num.to_owned(),
                        Some(name.to_owned()).filter(|n| !n.is_empty()),
                    ),
                };
                pins.push(RawPin {
                    part: get(1).to_owned(),
                    number,
                    name,
                    net: get(0).to_owned(),
                    pos: Point::new(x, y),
                    probe: parse_int(get(6)).map(|p| p as i32),
                    radius: parse_float(get(7)).filter(|r| *r > 0.0),
                });
            }
            Block::Nails => {
                // S!Y!net!refdes!pin_number!pin_name!x!y!T|B!radius!
                let (Some(x), Some(y)) = (parse_float(get(5)), parse_float(get(6))) else {
                    continue;
                };
                let side = if get(7).eq_ignore_ascii_case("T") {
                    Side::Top
                } else {
                    Side::Bottom
                };
                nails.push((get(1).to_owned(), Point::new(x, y), side));
            }
        }
    }

    if parts.is_empty() && pins.is_empty() {
        return Err(Error::invalid(F, "no REFDES or NET_NAME records found"));
    }

    let span =
        freebv_core::Rect::from_points(pins.iter().map(|p| p.pos).chain(nails.iter().map(|n| n.1)))
            .map_or(0.0, |r| r.width().max(r.height()));
    let scale = if declared_mm && span <= MM_PLAUSIBLE_MAX_SPAN {
        MM
    } else {
        1.0
    };
    let scaled = |p: Point| Point::new(p.x * scale, p.y * scale);

    if let Some(text) = description {
        apply_description(&mut parts, text);
    }

    let mut b = BoardBuilder::new();
    let mut by_name: HashMap<String, PartId> = HashMap::new();
    for spec in parts {
        let name = spec.name.clone();
        let id = b.add_part(spec);
        by_name.entry(name).or_insert(id);
    }
    for pin in pins {
        let part = match by_name.get(&pin.part) {
            Some(&id) => id,
            None => {
                // A pin of a part the REFDES block did not list.
                let id = b.add_part(PartSpec::new(pin.part.clone(), Side::Top));
                by_name.insert(pin.part.clone(), id);
                id
            }
        };
        b.add_pin(
            part,
            PinSpec {
                number: pin.number,
                name: pin.name,
                position: scaled(pin.pos),
                net: Some(pin.net),
                probe: pin.probe,
                radius: pin.radius.map(|r| r * scale),
                ..Default::default()
            },
        );
    }
    for (i, (net, pos, side)) in nails.into_iter().enumerate() {
        b.add_nail(i as u32 + 1, scaled(pos), side, Some(&net));
    }
    Ok(b.finish())
}

/// Copies part descriptions from the description table onto the parts.
fn apply_description(parts: &mut [PartSpec], text: &str) {
    let index: HashMap<String, usize> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.name.clone(), i))
        .collect();
    for (_, line) in numbered_lines(text).into_iter().skip(2) {
        if line.starts_with('s') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        let (Some(desc), Some(locations)) = (cols.get(1), cols.get(3)) else {
            continue;
        };
        let desc = desc.trim_start_matches("//").trim();
        if desc.is_empty() {
            continue;
        }
        for loc in locations
            .split(',')
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            let i = index.get(loc).or_else(|| index.get(&loc.replace(' ', "_")));
            if let Some(&i) = i {
                parts[i].value = Some(desc.to_owned());
            }
        }
    }
}

/// Builds an unencrypted FZ container from content and description text.
/// [`encrypt`] it to get an encrypted file. Used for tests and tooling.
pub fn pack(content: &str, description: &str) -> Vec<u8> {
    use std::io::Write;
    let zlib = |text: &str| {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        // Writing to a Vec cannot fail.
        let _ = e.write_all(text.as_bytes());
        e.finish().unwrap_or_default()
    };
    let c = zlib(content);
    let d = zlib(description);
    let mut out = vec![0u8; 4];
    out.extend_from_slice(&c);
    out.extend_from_slice(&(d.len() as u32).to_le_bytes());
    out.extend_from_slice(&d);
    out.extend_from_slice(&(8 + d.len() as u32).to_le_bytes());
    out
}

#[cfg(test)]
pub(crate) mod testutil {
    pub use super::pack as container;

    /// A made-up key for tests. It is not the real FZ key.
    pub fn dummy_key() -> super::FzKey {
        super::FzKey(std::array::from_fn(|i| {
            (i as u32 + 1).wrapping_mul(0x9e37_79b9) ^ 0x5eed_f00d
        }))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::testutil::*;
    use super::*;

    pub(crate) const CONTENT: &str =
        "A!REFDES!COMP_INSERTION_CODE!SYM_NAME!SYM_MIRROR!SYM_ROTATE!\r
S!U1!IC!QFN32!NO!90!\r
S!C1!CAP!C0402!YES!0!\r
A!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!PIN_X!PIN_Y!TEST_POINT!RADIUS!\r
S!PP3V3!U1!1!VDD!1500!2000!!7.5!\r
S!GND!U1!0!A2!1550,5!2000!!7.5!\r
S!PP3V3!C1!1!1!1500!2100!3!10!\r
S!GND!C1!2!2!1540!2100!!10!\r
S!NC_X!R9!1!1!1600!2200!!5!\r
A!TESTVIA!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!TESTVIA_X!TESTVIA_Y!TEST_POINT!RADIUS!\r
S!Y!GND!C1!2!2!1540!2100!B!10!\r
";

    const DESCRIPTION: &str = "Board X99 rev 1.0
PARTNO\tDESCRIPTION\tQTY\tLOCATION\tPARTNO2
11G0000001\tIC PMIC QFN32\t1\tU1\t
11G0000002\t//CAP 1UF 16V 0402\t1\tC1\t
sIGNORED\tnot used\t1\tU1\t
";

    fn check(board: &freebv_core::Board) {
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets, s.nails), (3, 5, 3, 1));
        assert!(board.outline_is_generated);

        let u1 = board.find_part("U1").unwrap();
        let part = board.part(u1);
        assert_eq!(part.side, Side::Top);
        assert_eq!(part.package.as_deref(), Some("QFN32"));
        assert_eq!(part.rotation, Some(90.0));
        assert_eq!(part.value.as_deref(), Some("IC PMIC QFN32"));
        // PIN_NUMBER 0: the ball name becomes the number; comma decimals work.
        let a2 = board.find_pin(u1, "A2").unwrap();
        assert_eq!(board.pin(a2).position, Point::new(1550.5, 2000.0));
        let p1 = board.find_pin(u1, "1").unwrap();
        assert_eq!(board.pin(p1).name.as_deref(), Some("VDD"));
        assert_eq!(board.pin(p1).radius, Some(7.5));

        let c1 = board.find_part("C1").unwrap();
        assert_eq!(board.part(c1).side, Side::Bottom);
        assert_eq!(board.part(c1).value.as_deref(), Some("CAP 1UF 16V 0402"));
        assert_eq!(board.pin(board.find_pin(c1, "1").unwrap()).probe, Some(3));

        // R9 only appears in the pin block.
        assert!(board.find_part("R9").is_some());
        assert_eq!(board.nails[0].side, Side::Bottom);
    }

    #[test]
    fn parses_plain_container() {
        let file = container(CONTENT, DESCRIPTION);
        assert!(is_plain_fz(&file));
        assert_eq!(crate::detect(&file), Some(Format::Fz));
        check(&parse(&file, None).unwrap());
    }

    #[test]
    fn parses_encrypted_container() {
        let key = dummy_key();
        let mut file = container(CONTENT, DESCRIPTION);
        encrypt(&mut file, &key);
        assert!(!zlib_at_4(&file));
        assert!(key_fits(&file, &key));
        check(&parse(&file, Some(&key)).unwrap());
    }

    #[test]
    fn missing_and_wrong_keys() {
        let key = dummy_key();
        let mut file = container(CONTENT, DESCRIPTION);
        encrypt(&mut file, &key);
        assert!(matches!(parse(&file, None), Err(Error::FzKeyRequired)));
        let mut wrong = key.clone();
        wrong.0[7] ^= 1;
        assert!(matches!(
            parse(&file, Some(&wrong)),
            Err(Error::FzKeyRejected)
        ));
    }

    #[test]
    fn cipher_roundtrip() {
        let key = dummy_key();
        let orig: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut data = orig.clone();
        encrypt(&mut data, &key);
        assert_ne!(data, orig);
        decrypt(&mut data, &key);
        assert_eq!(data, orig);
    }

    /// RC6 is a stream cipher here: decrypting a prefix gives the same bytes
    /// as decrypting the whole file.
    #[test]
    fn prefix_decrypts_alone() {
        let key = dummy_key();
        let mut data = container(CONTENT, DESCRIPTION);
        encrypt(&mut data, &key);
        let mut head = data[..32].to_vec();
        decrypt(&mut head, &key);
        decrypt(&mut data, &key);
        assert_eq!(head, data[..32]);
    }

    #[test]
    fn mm_unit_only_when_plausible() {
        let mm = "UNIT:millimeters\nA!REFDES!X!Y!MIRROR!ROT!\nS!R1!R!R0402!NO!0!\n\
                  A!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!PIN_X!PIN_Y!TEST_POINT!RADIUS!\n\
                  S!A!R1!1!1!10!10!!0.25!\nS!B!R1!2!2!35.4!10!!0.25!\n";
        let b = parse_text(mm, None).unwrap();
        assert!((b.pins[1].position.x - 35.4 * MM).abs() < 1e-9);
        // The same header on mil-sized coordinates is ignored.
        let mils = mm.replace("35.4", "2400");
        let b = parse_text(&mils, None).unwrap();
        assert_eq!(b.pins[1].position.x, 2400.0);
    }

    #[test]
    fn key_text_roundtrip() {
        let key = dummy_key();
        let text = key.to_text();
        assert_eq!(FzKey::parse(&text).unwrap(), key);
        // Bare 8-digit words, commas, and surrounding prose are fine.
        let bare: Vec<String> = key.0.iter().map(|w| format!("{w:08X}")).collect();
        let prose = format!("# my key\nhere it is: {}\nend", bare.join(", "));
        assert_eq!(FzKey::parse(&prose).unwrap(), key);
        assert_eq!(FzKey::parse("0x1 0x2").unwrap_err().found, 2);
        assert_eq!(format!("{key:?}"), "FzKey(..)");
    }

    #[test]
    fn rejects_damage_without_panicking() {
        let key = dummy_key();
        let plain = container(CONTENT, DESCRIPTION);
        let mut enc = plain.clone();
        encrypt(&mut enc, &key);
        for file in [&plain, &enc] {
            for cut in 0..file.len() {
                let _ = parse(&file[..cut], Some(&key));
                let mut d = file.clone();
                d[cut] ^= 0x55;
                let _ = parse(&d, Some(&key));
            }
        }
    }

    #[test]
    fn inflate_stops_at_the_limit() {
        use std::io::Write;
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(&[0u8; 4096]).unwrap();
        let z = e.finish().unwrap();
        assert_eq!(inflate_limited(&z, 4096).map(|v| v.len()), Some(4096));
        assert_eq!(inflate_limited(&z, 4095), None);
        assert_eq!(inflate(&z).map(|v| v.len()), Some(4096));
    }
}
