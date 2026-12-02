//! Per-board saved state for FreeBV: how the board was last viewed, its
//! schematic, notes on parts, pins and nets, and measured values.
//!
//! Everything lives in one central folder (see [`Store::default_dir`]), one
//! JSON file per board, so board folders stay clean. A board's file is keyed
//! by a hash of its file name and size: the state follows the board when the
//! file is moved or copied, and two different boards that happen to share a
//! generic name (`board.brd`) do not share notes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub mod guides;
pub mod jobs;
pub mod library;

/// Bumped when the file layout changes incompatibly.
pub const FORMAT_VERSION: u32 = 1;

/// What a note or a measurement is attached to. Items are named, not
/// indexed, so state survives a parser change that reorders the board.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
    Part { part: String },
    Pin { part: String, pin: String },
    Net { net: String },
}

impl Target {
    pub fn part(part: impl Into<String>) -> Target {
        Target::Part { part: part.into() }
    }

    pub fn pin(part: impl Into<String>, pin: impl Into<String>) -> Target {
        Target::Pin {
            part: part.into(),
            pin: pin.into(),
        }
    }

    pub fn net(net: impl Into<String>) -> Target {
        Target::Net { net: net.into() }
    }

    /// Short display name: `U7`, `U7.12`, `PP3V3_S5`.
    pub fn label(&self) -> String {
        match self {
            Target::Part { part } => part.clone(),
            Target::Pin { part, pin } => format!("{part}.{pin}"),
            Target::Net { net } => net.clone(),
        }
    }

    /// `part`, `pin` or `net`.
    pub fn kind(&self) -> &'static str {
        match self {
            Target::Part { .. } => "part",
            Target::Pin { .. } => "pin",
            Target::Net { .. } => "net",
        }
    }
}

/// A free-text note on a board item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub target: Target,
    pub text: String,
    /// Seconds since the Unix epoch.
    pub created: u64,
    pub updated: u64,
}

/// What a meter reading measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quantity {
    /// Diode-mode drop in volts, red lead on ground.
    Diode,
    Voltage,
    Resistance,
}

impl Quantity {
    pub const ALL: [Quantity; 3] = [Quantity::Diode, Quantity::Voltage, Quantity::Resistance];

    pub fn label(self) -> &'static str {
        match self {
            Quantity::Diode => "Diode",
            Quantity::Voltage => "Voltage",
            Quantity::Resistance => "Resistance",
        }
    }

    /// One letter for labels on the board.
    pub fn letter(self) -> char {
        match self {
            Quantity::Diode => 'D',
            Quantity::Voltage => 'V',
            Quantity::Resistance => 'R',
        }
    }

    /// Formats a value in this quantity's unit: `0.452 V`, `1.20 kΩ`.
    /// `f64::INFINITY` is an open circuit, `OL`.
    pub fn format(self, value: f64) -> String {
        if value.is_infinite() {
            return "OL".into();
        }
        match self {
            Quantity::Diode | Quantity::Voltage => {
                if value.abs() < 1.0 && value != 0.0 {
                    format!("{:.0} mV", value * 1000.0)
                } else {
                    format!("{value:.3} V")
                }
            }
            Quantity::Resistance => {
                let (v, p) = if value >= 1e6 {
                    (value / 1e6, "M")
                } else if value >= 1e3 {
                    (value / 1e3, "k")
                } else {
                    (value, "")
                };
                let digits = if v >= 100.0 {
                    0
                } else if v >= 10.0 {
                    1
                } else {
                    2
                };
                format!("{v:.digits$} {p}Ω")
            }
        }
    }
}

/// Parses a reading typed by hand or written by a meter program: `0.452`,
/// `452mV`, `3.3 V`, `1.2k`, `47 Ω`, `10 kohm`, `OL`. Returns the value in
/// volts or ohms, and the quantity when the unit says (a bare number or a
/// volt reading could be diode mode, so `V` gives `Voltage` only as a
/// hint). Open circuit is infinity.
pub fn parse_reading(text: &str) -> Option<(f64, Option<Quantity>)> {
    let t = text.trim();
    let upper = t.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "OL" | "O.L" | "O.L." | "OPEN" | "OVER" | "-OL"
    ) {
        return Some((f64::INFINITY, None));
    }
    let num_end = t
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0)))
        .map_or(t.len(), |(i, _)| i);
    let value: f64 = t[..num_end].parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let mut unit = t[num_end..].trim();
    let mut mult = 1.0;
    let mut chars = unit.chars();
    let first = chars.next();
    let rest = chars.as_str();
    // A prefix letter counts only when something follows it or it is the
    // whole unit (`1.2k`); a lone `m` is milli.
    let prefix = match first {
        Some('m') => Some(1e-3),
        Some('u') | Some('µ') | Some('μ') => Some(1e-6),
        Some('k') | Some('K') => Some(1e3),
        Some('M') => Some(1e6),
        _ => None,
    };
    if let Some(p) = prefix {
        let lower_rest = rest.to_ascii_lowercase();
        if rest.is_empty()
            || rest.starts_with(['V', 'v', '\u{3a9}', '\u{2126}', 'R'])
            || lower_rest.starts_with("ohm")
        {
            mult = p;
            unit = rest;
        }
    }
    let u = unit.to_ascii_lowercase();
    let quantity = if u.starts_with('v') {
        Some(Quantity::Voltage)
    } else if u.starts_with(['\u{3c9}', '\u{2126}', '\u{3a9}']) || u.starts_with("ohm") || u == "r"
    {
        Some(Quantity::Resistance)
    } else if u.is_empty() || u.starts_with("dc") {
        None
    } else {
        return None;
    };
    Some((value * mult, quantity))
}

/// One recorded reading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    pub target: Target,
    pub quantity: Quantity,
    /// Volts or ohms; infinity for an open circuit (OL).
    #[serde(with = "ol_float")]
    pub value: f64,
    /// Seconds since the Unix epoch.
    pub taken: u64,
    /// `manual` or `meter`.
    pub source: String,
}

/// JSON has no infinity: store open circuit as the string "OL".
mod ol_float {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        if v.is_finite() {
            s.serialize_f64(*v)
        } else {
            s.serialize_str("OL")
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum V {
            N(f64),
            S(serde::de::IgnoredAny),
        }
        Ok(match V::deserialize(d)? {
            V::N(n) => n,
            V::S(_) => f64::INFINITY,
        })
    }
}

/// How the board was last shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewState {
    /// Quarter turns counter-clockwise, 0 to 3.
    pub rotation: u8,
    pub mirror: bool,
    /// Looking at the bottom side.
    pub bottom: bool,
    pub butterfly: bool,
}

/// Everything FreeBV remembers about one board.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardState {
    pub version: u32,
    /// The board's file name when last saved, for people reading the
    /// folder.
    pub file_name: String,
    /// Full path when last opened.
    pub last_path: Option<PathBuf>,
    pub view: Option<ViewState>,
    pub schematic: Option<PathBuf>,
    pub notes: Vec<Note>,
    /// Every reading taken, oldest first.
    pub measurements: Vec<Measurement>,
}

impl BoardState {
    /// Notes on `target`, oldest first.
    pub fn notes_on<'a>(&'a self, target: &'a Target) -> impl Iterator<Item = (usize, &'a Note)> {
        self.notes
            .iter()
            .enumerate()
            .filter(move |(_, n)| &n.target == target)
    }

    pub fn has_notes(&self, target: &Target) -> bool {
        self.notes.iter().any(|n| &n.target == target)
    }

    /// Adds a note and returns its index. Blank text adds nothing.
    pub fn add_note(&mut self, target: Target, text: &str) -> Option<usize> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let now = now();
        self.notes.push(Note {
            target,
            text: text.to_string(),
            created: now,
            updated: now,
        });
        Some(self.notes.len() - 1)
    }

    /// Replaces a note's text; blank text deletes the note.
    pub fn edit_note(&mut self, index: usize, text: &str) {
        let text = text.trim();
        if index >= self.notes.len() {
            return;
        }
        if text.is_empty() {
            self.notes.remove(index);
        } else if self.notes[index].text != text {
            self.notes[index].text = text.to_string();
            self.notes[index].updated = now();
        }
    }

    pub fn delete_note(&mut self, index: usize) {
        if index < self.notes.len() {
            self.notes.remove(index);
        }
    }

    /// Records a reading.
    pub fn measure(&mut self, target: Target, quantity: Quantity, value: f64, source: &str) {
        self.measurements.push(Measurement {
            target,
            quantity,
            value,
            taken: now(),
            source: source.to_string(),
        });
    }

    /// The latest reading of each quantity on `target`.
    pub fn latest(&self, target: &Target) -> Vec<&Measurement> {
        let mut out: Vec<&Measurement> = Vec::new();
        for m in self.measurements.iter().rev() {
            if &m.target == target && !out.iter().any(|o| o.quantity == m.quantity) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| m.quantity);
        out
    }

    /// Removes every reading of `quantity` on `target`.
    pub fn clear_measurement(&mut self, target: &Target, quantity: Quantity) {
        self.measurements
            .retain(|m| !(&m.target == target && m.quantity == quantity));
    }

    /// True when there is nothing worth a file.
    pub fn is_empty(&self) -> bool {
        self.view.is_none()
            && self.schematic.is_none()
            && self.notes.is_empty()
            && self.measurements.is_empty()
    }
}

/// Seconds since the Unix epoch.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The central folder of per-board state files.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// A store in `dir` (created on first save).
    pub fn at(dir: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into() }
    }

    /// The store in [`Store::default_dir`], or `None` when the platform
    /// gives no home folder.
    pub fn open_default() -> Option<Store> {
        Store::default_dir().map(Store::at)
    }

    /// `FREEBV_DATA_DIR` when set; otherwise the platform's per-user data
    /// folder: `$XDG_DATA_HOME/freebv` or `~/.local/share/freebv` on Linux,
    /// `%APPDATA%\FreeBV` on Windows, `~/Library/Application Support/FreeBV`
    /// on macOS.
    pub fn default_dir() -> Option<PathBuf> {
        if let Some(d) = std::env::var_os("FREEBV_DATA_DIR").filter(|d| !d.is_empty()) {
            return Some(PathBuf::from(d));
        }
        let home = || {
            std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from)
        };
        if cfg!(windows) {
            std::env::var_os("APPDATA")
                .filter(|d| !d.is_empty())
                .map(|d| PathBuf::from(d).join("FreeBV"))
        } else if cfg!(target_os = "macos") {
            home().map(|h| h.join("Library/Application Support/FreeBV"))
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .filter(|d| !d.is_empty())
                .map(|d| PathBuf::from(d).join("freebv"))
                .or_else(|| home().map(|h| h.join(".local/share/freebv")))
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the repair jobs live.
    pub fn jobs_path(&self) -> PathBuf {
        self.dir.join("jobs.json")
    }

    /// The folder of diagnostic guides.
    pub fn guides_dir(&self) -> PathBuf {
        self.dir.join("guides")
    }

    /// Where the library index lives.
    pub fn library_path(&self) -> PathBuf {
        self.dir.join("library.json")
    }

    /// The state file for a board file.
    pub fn state_path(&self, board: &Path) -> PathBuf {
        self.dir
            .join("boards")
            .join(format!("{}.json", board_key(board)))
    }

    /// Loads a board's state; a missing or unreadable file gives the
    /// default state (with `file_name` filled in).
    pub fn load(&self, board: &Path) -> BoardState {
        let mut st = fs::read(self.state_path(board))
            .ok()
            .and_then(|b| serde_json::from_slice::<BoardState>(&b).ok())
            .unwrap_or_default();
        if st.file_name.is_empty() {
            st.file_name = file_name(board);
        }
        st
    }

    /// Saves a board's state, replacing the file in one step so a crash
    /// never leaves half a file. An empty state removes the file.
    pub fn save(&self, board: &Path, state: &BoardState) -> io::Result<()> {
        let path = self.state_path(board);
        if state.is_empty() {
            return match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut st = state.clone();
        st.version = FORMAT_VERSION;
        st.file_name = file_name(board);
        st.last_path = Some(board.to_path_buf());
        let json = serde_json::to_vec_pretty(&st).map_err(io::Error::other)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, &path)
    }
}

fn file_name(board: &Path) -> String {
    board
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The store key of a board: a hash of its file name (case-insensitive)
/// and size, as 16 hex digits.
pub fn board_key(board: &Path) -> String {
    let name = file_name(board).to_lowercase();
    let size = fs::metadata(board).map(|m| m.len()).unwrap_or(0);
    // FNV-1a, 64 bit: stable across versions and platforms, unlike
    // std's hasher.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes().chain(size.to_le_bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("freebv-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_and_follow_a_moved_board() {
        let root = temp("rt");
        let store = Store::at(root.join("data"));
        let a = root.join("a/logic.brd");
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::write(&a, b"board bytes").unwrap();

        let mut st = store.load(&a);
        assert_eq!(st.file_name, "logic.brd");
        assert!(st.notes.is_empty());
        st.add_note(Target::part("U7"), "  replaced, was shorted  ")
            .unwrap();
        st.add_note(Target::pin("U7", "A1"), "0.42 V diode")
            .unwrap();
        assert!(st.add_note(Target::net("PP3V3"), "   ").is_none());
        st.view = Some(ViewState {
            rotation: 1,
            mirror: false,
            bottom: true,
            butterfly: false,
        });
        store.save(&a, &st).unwrap();

        // Same name and size somewhere else: same state.
        let b = root.join("b/logic.brd");
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        fs::copy(&a, &b).unwrap();
        let back = store.load(&b);
        assert_eq!(back.notes.len(), 2);
        assert_eq!(back.notes[0].text, "replaced, was shorted");
        assert_eq!(back.view, st.view);
        assert_eq!(back.last_path.as_deref(), Some(a.as_path()));

        // A different board with the same generic name: separate state.
        let c = root.join("c/logic.brd");
        fs::create_dir_all(c.parent().unwrap()).unwrap();
        fs::write(&c, b"other board, other size").unwrap();
        assert!(store.load(&c).notes.is_empty());

        // Editing to blank deletes; an empty state removes the file.
        let mut st = back;
        st.edit_note(0, "");
        assert_eq!(st.notes.len(), 1);
        st.delete_note(0);
        st.view = None;
        store.save(&b, &st).unwrap();
        assert!(!store.state_path(&b).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn notes_by_target() {
        let mut st = BoardState::default();
        st.add_note(Target::part("R1"), "one");
        st.add_note(Target::net("VBUS"), "two");
        st.add_note(Target::part("R1"), "three");
        let r1 = Target::part("R1");
        let texts: Vec<&str> = st.notes_on(&r1).map(|(_, n)| n.text.as_str()).collect();
        assert_eq!(texts, ["one", "three"]);
        assert!(st.has_notes(&Target::net("VBUS")));
        assert!(!st.has_notes(&Target::pin("R1", "1")));
        assert_eq!(Target::pin("U7", "A1").label(), "U7.A1");
    }

    #[test]
    fn json_is_readable() {
        let mut st = BoardState::default();
        st.add_note(Target::pin("U1", "3"), "x");
        let json = serde_json::to_string(&st).unwrap();
        assert!(
            json.contains(r#""kind":"pin","part":"U1","pin":"3""#),
            "{json}"
        );
        // Unknown and missing fields are fine (older and newer versions).
        let old: BoardState = serde_json::from_str(r#"{"notes":[],"future":1}"#).unwrap();
        assert!(old.notes.is_empty());
    }

    #[test]
    fn measurements() {
        let mut st = BoardState::default();
        let vbus = Target::net("VBUS");
        st.measure(vbus.clone(), Quantity::Diode, 0.45, "manual");
        st.measure(vbus.clone(), Quantity::Voltage, 19.8, "meter");
        st.measure(vbus.clone(), Quantity::Diode, 0.452, "meter");
        st.measure(
            Target::net("PP3V3"),
            Quantity::Resistance,
            f64::INFINITY,
            "manual",
        );
        let latest = st.latest(&vbus);
        assert_eq!(latest.len(), 2);
        assert_eq!(latest[0].quantity, Quantity::Diode);
        assert_eq!(latest[0].value, 0.452);

        let json = serde_json::to_string(&st).unwrap();
        assert!(json.contains(r#""value":"OL""#), "{json}");
        let back: BoardState = serde_json::from_str(&json).unwrap();
        assert!(back.latest(&Target::net("PP3V3"))[0].value.is_infinite());

        st.clear_measurement(&vbus, Quantity::Diode);
        assert_eq!(st.latest(&vbus).len(), 1);

        assert_eq!(Quantity::Diode.format(0.452), "452 mV");
        assert_eq!(Quantity::Voltage.format(19.8), "19.800 V");
        assert_eq!(Quantity::Resistance.format(1200.0), "1.20 kΩ");
        assert_eq!(Quantity::Resistance.format(47.0), "47.0 Ω");
        assert_eq!(Quantity::Resistance.format(f64::INFINITY), "OL");
    }

    #[test]
    fn readings() {
        let v = Some(Quantity::Voltage);
        let r = Some(Quantity::Resistance);
        assert_eq!(parse_reading("0.452"), Some((0.452, None)));
        assert_eq!(parse_reading(" 452mV "), Some((0.452, v)));
        assert_eq!(parse_reading("3.3 V"), Some((3.3, v)));
        assert_eq!(parse_reading("3.3VDC"), Some((3.3, v)));
        assert_eq!(parse_reading("1.2k"), Some((1200.0, None)));
        assert_eq!(parse_reading("47 Ω"), Some((47.0, r)));
        assert_eq!(parse_reading("10 kohm"), Some((10_000.0, r)));
        assert_eq!(parse_reading("2.2MΩ"), Some((2_200_000.0, r)));
        assert_eq!(parse_reading("-0.5 V"), Some((-0.5, v)));
        assert!(parse_reading("OL").unwrap().0.is_infinite());
        assert!(parse_reading("o.l").unwrap().0.is_infinite());
        assert_eq!(parse_reading("abc"), None);
        assert_eq!(parse_reading("3.3 A"), None);
        assert_eq!(parse_reading(""), None);
    }

    #[test]
    fn corrupt_file_gives_default() {
        let root = temp("bad");
        let store = Store::at(&root);
        let board = root.join("x.bvr");
        fs::write(&board, b"x").unwrap();
        let p = store.state_path(&board);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"{ not json").unwrap();
        assert!(store.load(&board).notes.is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
