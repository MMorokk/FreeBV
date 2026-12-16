//! The plain-text tail of XZZ files: diode readings and part values.
//!
//! After the `v6v6555v6v6` marker some XZZ files carry text that is never
//! XOR-obfuscated or encrypted. Seen in the wild:
//!
//! ```text
//! v6v6555v6v6===<section title>
//! =OL=J1(7)
//! =535=J1(4)
//! =342=U1(A29)
//! ===<section title>
//! {"part":[{"reference":"U3","value":"ABC123","pad":[{"name":"1","diode":"399"}]}]}
//! ```
//!
//! Lines end in CRLF or LF. A line starting with `===` opens a section; its
//! title is GB18030 text and is not needed, so sections are told apart by
//! shape only. `=VALUE=PART(PIN)` lines are diode-mode readings: `OL` for an
//! open line, otherwise whole millivolts. A line starting with `{` starts a
//! JSON object that runs to the end of the file: `part[].pad[].diode` holds
//! more readings and `part[].value` the part's value.
//!
//! The JSON section looks like a layer of later edits: in the one sample with
//! both, every JSON pad repeats a pin from the text lines with a different
//! value (two neighbouring pins swap `OL` and a reading, `24` becomes
//! `240`), so a JSON reading replaces a text one for the same pin.
//!
//! Anything that does not have exactly this shape (a value such as `OL'` or
//! `0.4`, a reading for a part or pin the board does not have) is skipped and
//! counted; it never fails the board and is never matched loosely.
//! Diode values in the JSON section must be strings (`"399"`, `"OL"`), as
//! files write them; a JSON number is not taken, so `1e3` cannot slip in.
//! Part and pin names longer than [`MAX_NAME`] bytes are malformed too.

use std::collections::HashMap;

use freebv_core::{BoardBuilder, DiodeValue, PartId, PinId};

use crate::json::{self, Json};
use crate::xzz::decode;

/// Longest part or pin name (and part value) taken from the tail, in bytes.
/// Real ones are a few dozen at most; the limit keeps hostile files cheap.
pub(crate) const MAX_NAME: usize = 256;

/// What the tail holds, before it is matched against the board.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Tail {
    /// Part names, each once; [`Reading::part`] indexes this.
    pub parts: Vec<String>,
    /// Readings in file order: the text lines first, then the JSON pads
    /// (marked [`Reading::edit`]).
    pub readings: Vec<Reading>,
    /// `(part, value)` pairs from the JSON section, `part` as in `parts`.
    pub values: Vec<(usize, String)>,
    /// Lines (or JSON entries) that were not readings of the expected shape.
    pub malformed: usize,
    /// Interns `parts`.
    names: HashMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    /// Index into [`Tail::parts`].
    pub part: usize,
    pub pin: String,
    pub value: DiodeValue,
    /// From the JSON section, which overrides the text lines.
    pub edit: bool,
}

/// How the tail matched the board.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Applied {
    /// Pins that got a reading.
    pub pins: usize,
    /// Parts that got a value.
    pub values: usize,
    /// Readings for a part that is not on the board.
    pub unknown_part: usize,
    /// Readings for a pin its part does not have.
    pub unknown_pin: usize,
    /// Readings for a part name used by several parts, or a pin number used
    /// by several pins of its part: skipped rather than guessed.
    pub ambiguous: usize,
    /// Text readings for a pin that already had one; the first is kept.
    pub duplicate: usize,
    /// JSON readings that replaced a different text reading.
    pub replaced: usize,
    /// See [`Tail::malformed`].
    pub malformed: usize,
}

impl Tail {
    /// True when there is nothing to put on the board.
    pub fn is_empty(&self) -> bool {
        self.readings.is_empty() && self.values.is_empty()
    }

    /// The index of part `name` in [`Tail::parts`], added if new.
    fn part(&mut self, name: String) -> usize {
        if let Some(&i) = self.names.get(&name) {
            return i;
        }
        let i = self.parts.len();
        self.parts.push(name.clone());
        self.names.insert(name, i);
        i
    }
}

/// Reads a diode value: `OL`, or whole millivolts.
fn diode_value(s: &str) -> Option<DiodeValue> {
    if s == "OL" {
        return Some(DiodeValue::Open);
    }
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().map(DiodeValue::Millivolts)
}

/// A name of sane length, or `None`.
fn name(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_NAME {
        return None;
    }
    Some(decode(bytes)).filter(|s| !s.is_empty())
}

/// Reads one `=VALUE=PART(PIN)` line (line ending already removed).
fn reading(line: &[u8], out: &mut Tail) -> Option<()> {
    let rest = line.strip_prefix(b"=")?;
    let eq = rest.iter().position(|&c| c == b'=')?;
    let value = diode_value(std::str::from_utf8(&rest[..eq]).ok()?)?;
    let target = rest[eq + 1..].strip_suffix(b")")?;
    let open = target.iter().rposition(|&c| c == b'(')?;
    let part = name(&target[..open])?;
    let pin = name(&target[open + 1..])?;
    let part = out.part(part);
    out.readings.push(Reading {
        part,
        pin,
        value,
        edit: false,
    });
    Some(())
}

/// Parses the tail: the bytes right after the `v6v6555v6v6` marker.
pub(crate) fn parse(tail: &[u8]) -> Tail {
    let mut out = Tail::default();
    let mut at = 0;
    while at < tail.len() {
        let end = tail[at..]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(tail.len(), |i| at + i);
        let line = &tail[at..end];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.first() == Some(&b'{') {
            read_json(&tail[at..], &mut out);
            break;
        }
        if !line.is_empty() && !line.starts_with(b"===") && reading(line, &mut out).is_none() {
            out.malformed += 1;
        }
        at = end + 1;
    }
    out
}

fn read_json(bytes: &[u8], out: &mut Tail) {
    let json = json::parse(&decode(bytes));
    let Some(parts) = json
        .as_ref()
        .and_then(|j| j.get("part"))
        .and_then(Json::as_arr)
    else {
        out.malformed += 1;
        return;
    };
    let text = |v: &Json, key: &str| {
        v.get(key)
            .and_then(Json::as_str)
            .and_then(|s| name(s.trim().as_bytes()))
    };
    for p in parts {
        // One bad reference costs one count, not one per pad.
        let Some(reference) = text(p, "reference") else {
            out.malformed += 1;
            continue;
        };
        let part = out.part(reference);
        if let Some(value) = text(p, "value") {
            out.values.push((part, value));
        }
        for pad in p.get("pad").and_then(Json::as_arr).unwrap_or_default() {
            let value = pad
                .get("diode")
                .and_then(Json::as_str)
                .and_then(diode_value);
            match (text(pad, "name"), value) {
                (Some(pin), Some(value)) => out.readings.push(Reading {
                    part,
                    pin,
                    value,
                    edit: true,
                }),
                _ => out.malformed += 1,
            }
        }
    }
}

/// A part and its pins by number; `None` for a number used by several pins.
type Entry = (PartId, HashMap<String, Option<PinId>>);

/// The board's parts by name, with their pins by number, for matching the
/// tail exactly.
#[derive(Default)]
pub(crate) struct Index {
    /// `None` when more than one part has the name.
    parts: HashMap<String, Option<Entry>>,
}

/// A name looked up in an [`Index`].
enum Found<T> {
    One(T),
    Many,
    None,
}

impl Index {
    pub fn add(&mut self, name: String, id: PartId, pins: Vec<(String, PinId)>) {
        let mut by_number = HashMap::with_capacity(pins.len());
        for (number, pin) in pins {
            by_number
                .entry(number)
                .and_modify(|e| *e = None)
                .or_insert(Some(pin));
        }
        self.parts
            .entry(name)
            .and_modify(|e| *e = None)
            .or_insert(Some((id, by_number)));
    }

    fn part(&self, name: &str) -> Found<&Entry> {
        match self.parts.get(name) {
            Some(Some(e)) => Found::One(e),
            Some(None) => Found::Many,
            None => Found::None,
        }
    }
}

/// Puts the tail's readings and values on the board. Among text lines the
/// first reading for a pin wins; a JSON reading replaces a text one. A value
/// only fills a part that has none.
pub(crate) fn apply(tail: &Tail, b: &mut BoardBuilder, index: &Index) -> Applied {
    let mut done = Applied {
        malformed: tail.malformed,
        ..Applied::default()
    };
    // Each name is looked up once, however many readings use it.
    let parts: Vec<Found<&Entry>> = tail.parts.iter().map(|n| index.part(n)).collect();
    for r in &tail.readings {
        let pins = match &parts[r.part] {
            Found::One((_, pins)) => pins,
            Found::Many => {
                done.ambiguous += 1;
                continue;
            }
            Found::None => {
                done.unknown_part += 1;
                continue;
            }
        };
        let pin = match pins.get(&r.pin) {
            Some(Some(pin)) => *pin,
            Some(None) => {
                done.ambiguous += 1;
                continue;
            }
            None => {
                done.unknown_pin += 1;
                continue;
            }
        };
        let slot = &mut b.pin_mut(pin).diode;
        match *slot {
            None => {
                *slot = Some(r.value);
                done.pins += 1;
            }
            Some(old) if r.edit => {
                *slot = Some(r.value);
                done.replaced += usize::from(old != r.value);
            }
            Some(_) => done.duplicate += 1,
        }
    }
    for (part, value) in &tail.values {
        if let Found::One(&(id, _)) = &parts[*part] {
            let slot = &mut b.part_mut(id).value;
            if slot.is_none() {
                *slot = Some(value.clone());
                done.values += 1;
            }
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{PartSpec, PinSpec, Side};

    /// Readings as `(part, pin, value, edit)`, for comparing.
    fn flat(t: &Tail) -> Vec<(&str, &str, DiodeValue, bool)> {
        t.readings
            .iter()
            .map(|r| (t.parts[r.part].as_str(), r.pin.as_str(), r.value, r.edit))
            .collect()
    }

    const OPEN: DiodeValue = DiodeValue::Open;
    fn mv(v: u32) -> DiodeValue {
        DiodeValue::Millivolts(v)
    }

    #[test]
    fn text_lines_crlf_and_lf() {
        for nl in ["\r\n", "\n"] {
            let tail = ["===title", "=OL=Q1(3)", "=412=U2(B7)", "=9=Q1(4)", ""].join(nl);
            let t = parse(tail.as_bytes());
            assert_eq!(
                flat(&t),
                [
                    ("Q1", "3", OPEN, false),
                    ("U2", "B7", mv(412), false),
                    ("Q1", "4", mv(9), false),
                ]
            );
            assert_eq!(t.parts, ["Q1", "U2"]);
            assert_eq!(t.malformed, 0);
        }
    }

    #[test]
    fn gbk_title_and_no_final_newline() {
        // A GB18030 section title right after the marker, as files have it.
        let mut tail = b"===".to_vec();
        tail.extend_from_slice(&[0xb2, 0xe2, 0xca, 0xd4]);
        tail.extend_from_slice(b"\r\n=7=R5(2)");
        let t = parse(&tail);
        assert_eq!(flat(&t), [("R5", "2", mv(7), false)]);
    }

    #[test]
    fn odd_lines_are_counted_not_guessed() {
        let long = "P".repeat(MAX_NAME + 1);
        let tail = format!(
            "===t\n=OL'=Q1(1)\n=0.4=Q1(2)\n==Q1(3)\n=5=Q1\n=5=(1)\n=-3=Q1(4)\nnoise\n\
             =1e3=Q1(5)\n=5={long}(1)\n=5=Q1({long})\n"
        );
        let t = parse(tail.as_bytes());
        assert!(t.readings.is_empty());
        assert_eq!(t.malformed, 10);
    }

    #[test]
    fn json_pads_and_values() {
        let tail = concat!(
            "=300=U1(1)\r\n\n===x\n",
            r#"{"part":[{"reference":"U1","pad":[{"name":"2","diode":"OL"},"#,
            r#"{"name":"3","diode":"451"},{"name":"4","diode":"?"}]},"#,
            r#"{"reference":"L1","value":"2R2"}],"bitmap":{"x":1,"y":2}}"#,
        );
        let t = parse(tail.as_bytes());
        assert_eq!(
            flat(&t),
            [
                ("U1", "1", mv(300), false),
                ("U1", "2", OPEN, true),
                ("U1", "3", mv(451), true),
            ]
        );
        assert_eq!(t.values, [(1, "2R2".to_owned())]);
        assert_eq!(t.parts[1], "L1");
        assert_eq!(t.malformed, 1);
    }

    #[test]
    fn json_numbers_are_not_diode_values() {
        // Files write strings; a number (whole, fractional or with an
        // exponent) is rejected like the string "1e3" is.
        let t = parse(
            br#"{"part":[{"reference":"U1","pad":[{"name":"1","diode":451},{"name":"2","diode":1e3},{"name":"3","diode":"1e3"},{"name":"4","diode":0.5}]}]}"#,
        );
        assert!(t.readings.is_empty());
        assert_eq!(t.malformed, 4);
    }

    #[test]
    fn long_json_names_stay_linear() {
        // A huge reference with many pads must not be copied per pad.
        let pads = vec![r#"{"name":"1","diode":"5"}"#; 20_000].join(",");
        for (len, readings, malformed) in [(MAX_NAME, 20_000, 0), (100_000, 0, 1)] {
            let json = format!(
                r#"{{"part":[{{"reference":"{}","pad":[{pads}]}}]}}"#,
                "R".repeat(len)
            );
            let t = parse(json.as_bytes());
            assert_eq!(t.readings.len(), readings);
            assert_eq!(t.malformed, malformed);
            assert!(t.parts.len() <= 1);
        }
    }

    #[test]
    fn broken_json_is_counted() {
        let t = parse(b"=1=A(1)\n{\"part\":[");
        assert_eq!(t.readings.len(), 1);
        assert_eq!(t.malformed, 1);
    }

    /// A builder with `parts` as `(name, value, pin numbers)`, and its index.
    fn board(parts: &[(&str, Option<&str>, &[&str])]) -> (BoardBuilder, Index) {
        let mut b = BoardBuilder::new();
        let mut index = Index::default();
        for (name, value, numbers) in parts {
            let id = b.add_part(PartSpec {
                value: value.map(str::to_owned),
                ..PartSpec::new(*name, Side::Top)
            });
            let pins = numbers
                .iter()
                .map(|n| {
                    let spec = PinSpec {
                        number: (*n).into(),
                        ..PinSpec::default()
                    };
                    ((*n).to_owned(), b.add_pin(id, spec))
                })
                .collect();
            index.add((*name).to_owned(), id, pins);
        }
        (b, index)
    }

    #[test]
    fn apply_matches_exactly() {
        let (mut b, index) = board(&[("U1", Some("PMIC"), &["1", "2"]), ("C1", None, &["1", "2"])]);
        let tail = concat!(
            "=OL=U1(1)\n=444=U1(1)\n=123=u1(2)\n=5=X9(1)\n=6=C1(3)\n=bad\n",
            r#"{"part":[{"reference":"U1","value":"NEW","pad":[{"name":"1","diode":"200"},"#,
            r#"{"name":"2","diode":"222"}]},{"reference":"C1","value":"10uF"}]}"#,
        );
        let done = apply(&parse(tail.as_bytes()), &mut b, &index);
        assert_eq!(
            done,
            Applied {
                pins: 2,
                values: 1,
                unknown_part: 2,
                unknown_pin: 1,
                ambiguous: 0,
                duplicate: 1,
                replaced: 1,
                malformed: 1,
            }
        );
        let board = b.finish();
        let u1 = board.find_part("U1").unwrap();
        let c1 = board.find_part("C1").unwrap();
        let pin = |part, n| board.pin(board.find_pin(part, n).unwrap()).diode;
        // The first text reading beats a later one, the JSON one beats both;
        // case must match exactly.
        assert_eq!(pin(u1, "1"), Some(mv(200)));
        assert_eq!(pin(u1, "2"), Some(mv(222)));
        assert_eq!(pin(c1, "1"), None);
        assert_eq!(board.part(u1).value.as_deref(), Some("PMIC"));
        assert_eq!(board.part(c1).value.as_deref(), Some("10uF"));
    }

    #[test]
    fn ambiguous_parts_and_pins_are_skipped() {
        let (mut b, index) = board(&[
            ("R1", None, &["1"]),
            ("R1", None, &["1"]),
            ("U2", None, &["A1", "A1", "A2"]),
        ]);
        let tail = b"=10=R1(1)\n=20=U2(A1)\n=30=U2(A2)\n{\"part\":[{\"reference\":\"R1\",\"value\":\"1K\"}]}";
        let done = apply(&parse(tail), &mut b, &index);
        assert_eq!((done.ambiguous, done.pins, done.values), (2, 1, 0));
        let board = b.finish();
        assert!(board
            .pins
            .iter()
            .all(|p| p.number == "A2" || p.diode.is_none()));
        assert!(board.parts.iter().all(|p| p.value.is_none()));
    }
}
