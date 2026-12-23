//! Diagnostic and repair guides: step-by-step checks written as plain text
//! files, so anyone can write and share one.
//!
//! ```text
//! # No power, 820-00165
//! boards: 820-00165, J680
//! A short introduction.
//!
//! ## Check the 5V rail
//! Measure PPBUS_G3H to ground. It should read about 12.5 V.
//! net: PPBUS_G3H
//! link: https://example.com/ppbus-explained
//!
//! ## Check the charger chip
//! part: U7000
//! pin: U7000.3
//! expect: diode 0.3..0.6 V
//! ```
//!
//! `# ` starts the guide, `## ` each step. `boards:` lists words that
//! match board file names (an empty list fits every board). In a step,
//! `net:`, `part:` and `pin:` (part, dot, pin) name what to show on the
//! board and `link:` adds a web link. `expect:` gives the value a good
//! board reads there (see [`Expect::parse`]), so the step can be passed or
//! failed from a reading. Every other line is text.

use std::fs;
use std::path::{Path, PathBuf};

use freebv_proto::{parse_reading, Quantity};

use crate::Target;

/// Tolerance used when an expected value is a single number.
pub const DEFAULT_TOLERANCE: f64 = 0.10;

/// What a good board reads at a step: a quantity and a range of values (in
/// SI units; infinity is open circuit, `OL`).
#[derive(Debug, Clone, PartialEq)]
pub struct Expect {
    pub quantity: Quantity,
    pub min: f64,
    pub max: f64,
}

impl Expect {
    /// Reads an `expect:` value. The quantity comes first as a word
    /// (`diode`, `voltage`, `resistance`, `capacitance`, `current`,
    /// `frequency`, `continuity`) or from the unit; one of them is needed.
    ///
    /// - `12.5 V`: within [`DEFAULT_TOLERANCE`] of 12.5 V
    /// - `12.5 V ±5%` (or `+-5%`): within 5 %
    /// - `diode 0.3..0.6 V`, `0.3 - 0.6 V`, `0.3 to 0.6 V`: a range
    /// - `resistance > 100k`, `continuity < 2`: one-sided
    /// - `resistance OL`: open circuit
    pub fn parse(text: &str) -> Option<Expect> {
        let text = text.trim();
        let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let (named, rest) = match quantity_word(word) {
            Some(q) => (Some(q), rest.trim()),
            None => (None, text),
        };
        let mut hint = None;
        let mut value = |s: &str| {
            let (v, h) = parse_reading(s)?;
            hint = hint.or(h);
            Some(v)
        };
        let (min, max) = if let Some(v) = rest.strip_prefix(">=").or(rest.strip_prefix('>')) {
            (value(v)?, f64::INFINITY)
        } else if let Some(v) = rest.strip_prefix("<=").or(rest.strip_prefix('<')) {
            (f64::NEG_INFINITY, value(v)?)
        } else if let Some((a, b)) = split_range(rest) {
            // A unit given only after the second number counts for both.
            let a = match unit_suffix(a) {
                "" => format!("{}{}", a.trim(), unit_suffix(b)),
                _ => a.trim().to_string(),
            };
            (value(&a)?, value(b)?)
        } else if let Some((v, tol)) = split_tolerance(rest) {
            let v = value(v)?;
            let t = tol.trim();
            let d = match t.strip_suffix('%') {
                Some(p) => v.abs() * p.trim().parse::<f64>().ok()? / 100.0,
                None => value(t)?.abs(),
            };
            (v - d, v + d)
        } else {
            let v = value(rest)?;
            if v.is_infinite() {
                (v, v)
            } else {
                let d = v.abs() * DEFAULT_TOLERANCE;
                (v - d, v + d)
            }
        };
        let quantity = match (named, hint) {
            (Some(q), h) if q.accepts(h) => q,
            (Some(_), _) => return None,
            (None, Some(h)) => h,
            (None, None) => return None,
        };
        let (min, max) = if min <= max { (min, max) } else { (max, min) };
        (!min.is_nan() && !max.is_nan()).then_some(Expect { quantity, min, max })
    }

    /// True when `value` (same quantity) is in range.
    pub fn accepts(&self, value: f64) -> bool {
        value >= self.min && value <= self.max
    }

    /// For people: `11.9 V to 13.1 V`, `over 100 kΩ`, `OL`.
    pub fn describe(&self) -> String {
        let q = self.quantity;
        let f = |v: f64| q.format(v);
        let range = if self.min.is_infinite() && self.max.is_infinite() && self.min > 0.0 {
            "OL".to_string()
        } else if self.max.is_infinite() {
            format!("over {}", f(self.min))
        } else if self.min.is_infinite() {
            format!("under {}", f(self.max))
        } else {
            format!("{} to {}", f(self.min), f(self.max))
        };
        format!("{}: {range}", q.label())
    }
}

fn quantity_word(word: &str) -> Option<Quantity> {
    let w = word.to_ascii_lowercase();
    let w = w.trim_end_matches(':');
    Quantity::ALL.into_iter().find(|q| {
        let l = q.label().to_ascii_lowercase();
        w == l || (w.len() >= 4 && l.starts_with(w))
    })
}

/// `a..b`, `a - b` (spaces needed so `-0.5` stays a number) or `a to b`.
fn split_range(s: &str) -> Option<(&str, &str)> {
    s.split_once("..")
        .or_else(|| s.split_once(" - "))
        .or_else(|| s.split_once(" to "))
        .filter(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty())
}

/// `v ±t` or `v +-t`.
fn split_tolerance(s: &str) -> Option<(&str, &str)> {
    s.split_once('±').or_else(|| s.split_once("+-"))
}

/// The unit part of `12.5 mV` (`mV`), empty for a bare number.
fn unit_suffix(s: &str) -> &str {
    let t = s.trim();
    let i = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(t.len());
    t[i..].trim()
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Guide {
    pub title: String,
    /// Words that match board file names; empty fits every board.
    pub boards: Vec<String>,
    pub intro: String,
    pub steps: Vec<Step>,
    /// The file it came from.
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Step {
    pub title: String,
    pub text: String,
    pub targets: Vec<Target>,
    pub links: Vec<String>,
    /// What a good board reads here.
    pub expect: Option<Expect>,
}

fn push_line(text: &mut String, line: &str) {
    if text.is_empty() && line.trim().is_empty() {
        return;
    }
    text.push_str(line);
    text.push('\n');
}

/// Guides are shared around, so a `link:` may only open a web page, not a
/// file or another program.
fn is_web_link(v: &str) -> bool {
    let v = v.to_ascii_lowercase();
    v.starts_with("https://") || v.starts_with("http://")
}

impl Guide {
    /// Parses a guide. Returns `None` when there is no `# ` title.
    pub fn parse(src: &str) -> Option<Guide> {
        let mut g = Guide::default();
        let mut started = false;
        // Windows Notepad may start a file with a byte order mark.
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        for raw in src.lines() {
            let line = raw.trim_end();
            if let Some(t) = line.strip_prefix("## ") {
                g.steps.push(Step {
                    title: t.trim().to_string(),
                    ..Step::default()
                });
                continue;
            }
            if let Some(t) = line.strip_prefix("# ") {
                if !started {
                    g.title = t.trim().to_string();
                    started = true;
                    continue;
                }
            }
            if !started {
                continue;
            }
            let field = line
                .split_once(':')
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim()));
            match (g.steps.last_mut(), field) {
                (None, Some((k, v))) if k == "boards" || k == "board" => {
                    g.boards.extend(
                        v.split(',')
                            .map(|w| w.trim().to_lowercase())
                            .filter(|w| !w.is_empty()),
                    );
                }
                (Some(s), Some((k, v))) if k == "net" && !v.is_empty() => {
                    s.targets.push(Target::net(v));
                }
                (Some(s), Some((k, v))) if k == "part" && !v.is_empty() => {
                    s.targets.push(Target::part(v));
                }
                (Some(s), Some((k, v))) if k == "pin" => {
                    if let Some((part, pin)) = v.rsplit_once('.') {
                        s.targets.push(Target::pin(part.trim(), pin.trim()));
                    }
                }
                (Some(s), Some((k, v))) if k == "link" && is_web_link(v) => {
                    s.links.push(v.to_string());
                }
                (Some(s), Some((k, v))) if k == "expect" => match Expect::parse(v) {
                    Some(e) => s.expect = Some(e),
                    // Shown as text so a typo is visible, not silently lost.
                    None => push_line(&mut s.text, line),
                },
                (Some(s), _) => push_line(&mut s.text, line),
                (None, _) => push_line(&mut g.intro, line),
            }
        }
        if !started {
            return None;
        }
        g.intro = g.intro.trim_end().to_string();
        for s in &mut g.steps {
            s.text = s.text.trim_end().to_string();
        }
        Some(g)
    }

    /// True when the guide fits a board file named `file_name`.
    pub fn fits(&self, file_name: &str) -> bool {
        let name = file_name.to_lowercase();
        let squashed: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
        self.boards.is_empty()
            || self.boards.iter().any(|w| {
                let ws: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
                name.contains(w.as_str()) || (!ws.is_empty() && squashed.contains(&ws))
            })
    }
}

/// A guide file's text: UTF-8, or UTF-16 with a byte order mark (Notepad's
/// "Unicode"). Bytes that are neither show as `\u{fffd}`, so one odd
/// character doesn't hide the whole guide.
fn text(bytes: &[u8]) -> String {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = (bytes[2..].chunks_exact(2))
            .map(|c| unit([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => utf16(u16::from_le_bytes),
        [0xfe, 0xff, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Every guide (`.txt` or `.md`) in `dir`, sorted by title. Files that
/// are not guides are skipped.
pub fn load_dir(dir: &Path) -> Vec<Guide> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Guide> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("md"))
        })
        .filter_map(|p| {
            let mut g = Guide::parse(&text(&fs::read(&p).ok()?))?;
            g.path = p;
            Some(g)
        })
        .collect();
    out.sort_by_key(|g| g.title.to_lowercase());
    out
}

/// A starter guide written into an empty guides folder, to show the format.
pub const EXAMPLE: &str = "# Example: no power
boards:
A guide is a text file in this folder. Each step can point at a net,
part or pin, which FreeBV selects when you reach the step.
Use [ and ] to move between steps.

## Find the input power
Look for the connector or fuse where power comes in and measure it.
link: https://en.wikipedia.org/wiki/Fuse_(electrical)

## Check for a short
Measure the main rail to ground in diode mode. A reading near 0 means
a short. Type the reading below the step to pass or fail it.
expect: diode > 0.1 V

## Note what you found
Record the reading with R (when a meter is linked) or add a note.
";

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "Ignored before the title.
# No power, 820-00165
boards: 820-00165, J680
Start with the charger.

## Check PPBUS
Measure it.
It should read 12.5 V.
net: PPBUS_G3H
link: https://example.com/a

## Check the charger
part: U7000
pin: U7000.3
pin: nonsense
expect: diode 0.3..0.6 V
";

    #[test]
    fn parses_steps_and_targets() {
        let g = Guide::parse(SRC).unwrap();
        assert_eq!(g.title, "No power, 820-00165");
        assert_eq!(g.boards, ["820-00165", "j680"]);
        assert_eq!(g.intro, "Start with the charger.");
        assert_eq!(g.steps.len(), 2);
        assert_eq!(g.steps[0].text, "Measure it.\nIt should read 12.5 V.");
        assert_eq!(g.steps[0].targets, [Target::net("PPBUS_G3H")]);
        assert_eq!(g.steps[0].links, ["https://example.com/a"]);
        assert_eq!(
            g.steps[1].targets,
            [Target::part("U7000"), Target::pin("U7000", "3")]
        );
        assert_eq!(
            g.steps[1].expect,
            Some(Expect {
                quantity: Quantity::Diode,
                min: 0.3,
                max: 0.6
            })
        );
        assert!(Guide::parse("no title here").is_none());
        assert_eq!(Guide::parse(EXAMPLE).unwrap().steps.len(), 3);
    }

    fn range(text: &str) -> (Quantity, f64, f64) {
        let e = Expect::parse(text).unwrap_or_else(|| panic!("{text}"));
        (e.quantity, e.min, e.max)
    }

    fn close(a: (Quantity, f64, f64), b: (Quantity, f64, f64)) {
        let eq = |x: f64, y: f64| x == y || (x - y).abs() < 1e-9;
        assert!(a.0 == b.0 && eq(a.1, b.1) && eq(a.2, b.2), "{a:?} != {b:?}");
    }

    #[test]
    fn parses_expected_values() {
        use Quantity::*;
        let inf = f64::INFINITY;
        close(range("12.5 V"), (Voltage, 11.25, 13.75));
        close(range("12.5 V ±5%"), (Voltage, 11.875, 13.125));
        close(range("voltage 3.3 +- 0.1"), (Voltage, 3.2, 3.4));
        close(range("diode 0.3..0.6 V"), (Diode, 0.3, 0.6));
        close(range("diode 300 - 600 mV"), (Diode, 0.3, 0.6));
        close(range("0.3 to 0.6 V"), (Voltage, 0.3, 0.6));
        close(range("resistance > 100k"), (Resistance, 100e3, inf));
        close(range("continuity < 2"), (Continuity, -inf, 2.0));
        close(range("resistance OL"), (Resistance, inf, inf));
        close(range("capacitance 10uF ±20%"), (Capacitance, 8e-6, 12e-6));
        // A quantity is needed, and the unit must fit it.
        assert!(Expect::parse("12.5").is_none());
        assert!(Expect::parse("resistance 5 V").is_none());
        assert!(Expect::parse("diode").is_none());
        assert!(Expect::parse("").is_none());

        let e = Expect::parse("diode 0.3..0.6 V").unwrap();
        assert!(e.accepts(0.45) && !e.accepts(0.1) && !e.accepts(f64::INFINITY));
        assert_eq!(e.describe(), "Diode: 300 mV to 600 mV");
        let ol = Expect::parse("resistance OL").unwrap();
        assert!(ol.accepts(f64::INFINITY) && !ol.accepts(1e6));
        assert_eq!(ol.describe(), "Resistance: OL");
        assert_eq!(
            Expect::parse("resistance > 100k").unwrap().describe(),
            "Resistance: over 100 kΩ"
        );
        // A bad expect line stays visible as text.
        let g = Guide::parse("# T\n## S\nexpect: twelve volts\n").unwrap();
        assert_eq!(g.steps[0].expect, None);
        assert_eq!(g.steps[0].text, "expect: twelve volts");
    }

    #[test]
    fn fits_boards() {
        let g = Guide::parse(SRC).unwrap();
        assert!(g.fits("820-00165_MLB.brd"));
        assert!(g.fits("82000165.bvr"));
        assert!(g.fits("J680 board.brd"));
        assert!(!g.fits("820-01700.brd"));
        assert!(Guide::parse("# Any").unwrap().fits("whatever.brd"));
    }

    #[test]
    fn loads_a_folder() {
        let d = std::env::temp_dir().join(format!("freebv-guides-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("b.md"), SRC).unwrap();
        fs::write(d.join("a.txt"), EXAMPLE).unwrap();
        fs::write(d.join("notes.txt"), "not a guide").unwrap();
        fs::write(d.join("c.pdf"), "# Not read").unwrap();
        let all = load_dir(&d);
        let titles: Vec<&str> = all.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Example: no power", "No power, 820-00165"]);
        assert_eq!(all[1].path, d.join("b.md"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn guides_from_any_editor_are_read() {
        let d = std::env::temp_dir().join(format!("freebv-guides-enc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.txt"), "\u{feff}# A\n## One\n").unwrap();
        // An old Windows code page: the degree sign is a single byte.
        fs::write(d.join("b.txt"), b"# B\n## Heat to 90\xb0\n").unwrap();
        let utf16: Vec<u8> = ("\u{feff}# C\r\n## Ω\r\n".encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(d.join("c.txt"), utf16).unwrap();
        let all = load_dir(&d);
        let titles: Vec<&str> = all.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["A", "B", "C"]);
        assert_eq!(all[2].steps[0].title, "Ω");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_web_links_become_links() {
        let g = Guide::parse(
            "# Check\n## One\nlink: file:///C:/tool.exe\nlink: ms-msdt:/id\nlink: HTTPS://example.com/a\n",
        )
        .unwrap();
        assert_eq!(g.steps[0].links, ["HTTPS://example.com/a"]);
        // Shown as text instead of dropped.
        assert!(g.steps[0].text.contains("file:///C:/tool.exe"));
    }
}
