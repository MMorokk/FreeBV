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

    /// True when there is nothing worth a file.
    pub fn is_empty(&self) -> bool {
        self.view.is_none() && self.schematic.is_none() && self.notes.is_empty()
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
