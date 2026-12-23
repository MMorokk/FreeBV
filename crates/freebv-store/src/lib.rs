//! Per-board saved state for FreeBV: how the board was last viewed, its
//! schematic, notes, reading sets and readings.
//!
//! Everything lives in one central folder (see [`Store::default_dir`]), one
//! JSON file per board, so board folders stay clean.
//!
//! Format 2 keys a board's file by the BLAKE3 hash of the board file
//! (`boards/<hash>.json`), the same id a FreeBV server uses, so state
//! follows the exact file wherever it is copied. Format 1 keyed files by a
//! hash of the file name and size; those files are migrated on load, and
//! the name and size key stays as a fallback (`boards/<key>.alias` points
//! to the hash) so a board whose bytes change keeps its notes.
//!
//! The records themselves are the shared [`freebv_proto`] types.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use freebv_proto::{
    self as proto, deviation, deviation_within, parse_reading, BlobId, BoardRecords, Deviation,
    Device, DeviceFile, FileKind, Id, Lead, Licence, Meta, Note, PdfRect, Photo, PowerState,
    Quantity, Reading, ReadingSet, Record, SetKind, Source, Target, Tolerance,
};

pub mod devices;
pub mod donors;
pub mod file;
pub mod guides;
pub mod jobs;
pub mod library;
pub mod packs;
pub mod runs;
pub mod sync;
mod v1;

/// Bumped when the file layout changes incompatibly.
pub const FORMAT_VERSION: u32 = 2;

/// Name of the reading set made for readings taken before any set was
/// chosen.
pub const DEFAULT_SET_NAME: &str = "My readings";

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

/// Context given to every new reading until changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EntryDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<PowerState>,
    pub lead: Lead,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub meter: String,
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
    /// The local device this board belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<Id>,
    /// Notes, reading sets and readings (`board` is the file's hash).
    #[serde(flatten)]
    pub records: BoardRecords,
    /// The set new readings go into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_set: Option<Id>,
    /// The set readings are compared against.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_set: Option<Id>,
    /// The user chose to compare with nothing.
    #[serde(skip_serializing_if = "is_false")]
    pub no_reference: bool,
    pub entry: EntryDefaults,
}

impl BoardState {
    /// Live notes on `target`, oldest first.
    pub fn notes_on(&self, target: &Target) -> impl Iterator<Item = &Note> {
        self.records.notes_on(target)
    }

    pub fn has_notes(&self, target: &Target) -> bool {
        self.notes_on(target).next().is_some()
    }

    pub fn live_notes(&self) -> impl Iterator<Item = &Note> {
        self.records.live_notes()
    }

    /// Adds a note and returns its id. Blank text adds nothing.
    pub fn add_note(&mut self, target: Target, text: &str) -> Option<Id> {
        let n = Note::new(target, text);
        if n.text.is_empty() {
            return None;
        }
        let id = n.id;
        self.records.notes.push(n);
        Some(id)
    }

    /// Replaces a note's text; blank text deletes the note.
    pub fn edit_note(&mut self, id: Id, text: &str) {
        if text.trim().is_empty() {
            self.records.delete_note(id);
        } else if let Some(n) = self.records.note_mut(id) {
            n.set_text(text);
        }
    }

    /// Replaces a note's photos.
    pub fn set_note_photos(&mut self, id: Id, photos: Vec<proto::Photo>) {
        if let Some(n) = self.records.note_mut(id) {
            if n.photos != photos {
                n.photos = photos;
                n.meta.touch();
            }
        }
    }

    /// Every tag on live notes with how often it is used, most used first.
    pub fn tags(&self) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        for n in self.live_notes() {
            for t in &n.tags {
                *counts.entry(t.as_str()).or_default() += 1;
            }
        }
        let mut v: Vec<(String, usize)> = counts
            .into_iter()
            .map(|(t, c)| (t.to_string(), c))
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    }

    pub fn delete_note(&mut self, id: Id) {
        self.records.delete_note(id);
    }

    /// The set new readings go into, if it still exists.
    pub fn active(&self) -> Option<&ReadingSet> {
        self.active_set.and_then(|id| self.records.set(id))
    }

    /// The reference set, if chosen and still there.
    pub fn reference(&self) -> Option<&ReadingSet> {
        self.reference_set.and_then(|id| self.records.set(id))
    }

    /// The active set's id, making a default set (or picking the newest
    /// existing one) when there is none.
    pub fn ensure_active_set(&mut self) -> Id {
        if let Some(s) = self.active() {
            return s.id;
        }
        let id = match self
            .records
            .live_sets()
            .filter(|s| s.kind == SetKind::Repair)
            .last()
        {
            Some(s) => s.id,
            None => {
                let s = ReadingSet::new(DEFAULT_SET_NAME, SetKind::Repair);
                let id = s.id;
                self.records.sets.push(s);
                id
            }
        };
        self.active_set = Some(id);
        id
    }

    /// After loading (or importing): when the active or reference set is
    /// gone or unset, picks the newest repair set and the newest
    /// reference set there are.
    pub fn pick_sets(&mut self) {
        if self.active().is_none() {
            self.active_set = self
                .records
                .live_sets()
                .filter(|s| s.kind == SetKind::Repair)
                .max_by_key(|s| s.meta.created_ms)
                .or_else(|| self.records.live_sets().max_by_key(|s| s.meta.created_ms))
                .map(|s| s.id);
        }
        if self.reference().is_none() && !self.no_reference {
            self.reference_set = self
                .records
                .live_sets()
                .filter(|s| s.kind == SetKind::Reference)
                .max_by_key(|s| s.meta.created_ms)
                .map(|s| s.id);
        }
    }

    /// Adds a reading set and makes it active (or the reference, for a
    /// reference set). Returns its id.
    pub fn add_set(&mut self, name: &str, kind: SetKind) -> Id {
        let s = ReadingSet::new(
            if name.trim().is_empty() {
                "Readings"
            } else {
                name
            },
            kind,
        );
        let id = s.id;
        self.records.sets.push(s);
        match kind {
            SetKind::Repair => self.active_set = Some(id),
            SetKind::Reference => {
                if self.reference().is_none() {
                    self.no_reference = false;
                    self.reference_set = Some(id);
                }
                self.active_set = Some(id);
            }
        }
        id
    }

    /// Deletes a set and its readings.
    pub fn delete_set(&mut self, id: Id) {
        self.records.delete_set(id);
        if self.active_set == Some(id) {
            self.active_set = None;
        }
        if self.reference_set == Some(id) {
            self.reference_set = None;
        }
    }

    /// Records a reading in the active set with the current entry context
    /// and returns its id.
    pub fn measure(
        &mut self,
        target: Target,
        quantity: Quantity,
        value: f64,
        source: Source,
    ) -> Id {
        let set = self.ensure_active_set();
        let mut r = Reading::new(set, target, quantity, value);
        r.source = source;
        r.state = self.entry.state.clone();
        r.lead = self.entry.lead;
        r.meter = self.entry.meter.clone();
        let id = r.id;
        self.records.readings.push(r);
        id
    }

    /// The latest reading of each quantity on `target` in the active set.
    pub fn latest(&self, target: &Target) -> Vec<&Reading> {
        match self.active() {
            Some(s) => self.records.latest(s.id, target),
            None => Vec::new(),
        }
    }

    /// The reference reading to compare `r` with, if any.
    pub fn reference_for(&self, r: &Reading) -> Option<&Reading> {
        let refset = self.reference()?;
        if refset.id == r.set {
            return None;
        }
        self.records.matching(refset.id, r)
    }

    /// Deletes every reading of `quantity` on `target` in the active set.
    pub fn clear_measurement(&mut self, target: &Target, quantity: Quantity) {
        if let Some(set) = self.active_set {
            self.records
                .delete_readings(|r| r.set == set && &r.target == target && r.quantity == quantity);
        }
    }

    /// True when there is nothing worth a file.
    pub fn is_empty(&self) -> bool {
        self.view.is_none()
            && self.schematic.is_none()
            && self.device.is_none()
            && self.records.is_empty()
    }
}

fn is_false(b: &bool) -> bool {
    !*b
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

    /// Where the donor-board stock lives.
    pub fn donors_path(&self) -> PathBuf {
        self.dir.join("donors.json")
    }

    /// Where the guided repair runs live.
    pub fn runs_path(&self) -> PathBuf {
        self.dir.join("guide-runs.json")
    }

    /// The folder of diagnostic guides.
    pub fn guides_dir(&self) -> PathBuf {
        self.dir.join("guides")
    }

    /// Where the library index lives.
    pub fn library_path(&self) -> PathBuf {
        self.dir.join("library.json")
    }

    /// The state file for a board with this file hash.
    pub fn state_path_for(&self, id: &BlobId) -> PathBuf {
        self.dir.join("boards").join(format!("{id}.json"))
    }

    /// The format 1 state file for a board (name and size key).
    fn legacy_path(&self, board: &Path) -> PathBuf {
        self.dir
            .join("boards")
            .join(format!("{}.json", board_key(board)))
    }

    fn alias_path(&self, board: &Path) -> PathBuf {
        self.dir
            .join("boards")
            .join(format!("{}.alias", board_key(board)))
    }

    /// The state file for a board file (hashes the file; falls back to
    /// the name and size key when it cannot be read).
    pub fn state_path(&self, board: &Path) -> PathBuf {
        match file_id(board) {
            Some(id) => self.state_path_for(&id),
            None => self.legacy_path(board),
        }
    }

    /// Loads a board's state; a missing or unreadable file gives the
    /// default state (with `file_name` and `records.board` filled in).
    pub fn load(&self, board: &Path) -> BoardState {
        self.load_with_id(board, file_id(board))
    }

    /// [`Store::load`] with the board file's hash already known.
    pub fn load_with_id(&self, board: &Path, id: Option<BlobId>) -> BoardState {
        let mut st = id
            .and_then(|id| read_state(&self.state_path_for(&id)))
            .or_else(|| {
                // The same name and size seen before: an edited or
                // re-exported copy of the board.
                let alias = fs::read_to_string(self.alias_path(board)).ok()?;
                let old: BlobId = alias.trim().parse().ok()?;
                read_state(&self.state_path_for(&old))
            })
            .or_else(|| {
                let legacy = self.legacy_path(board);
                let st = read_state(&legacy)?;
                // Keep the old file as a backup once migrated.
                let _ = fs::rename(&legacy, legacy.with_extension("v1.json.bak"));
                Some(st)
            })
            .unwrap_or_default();
        if st.file_name.is_empty() {
            st.file_name = file_name(board);
        }
        st.records.board = id;
        st.pick_sets();
        st
    }

    /// Saves a board's state, replacing the file in one step so a crash
    /// never leaves half a file. An empty state removes the file.
    pub fn save(&self, board: &Path, state: &BoardState) -> io::Result<()> {
        let id = state.records.board.or_else(|| file_id(board));
        let path = match &id {
            Some(id) => self.state_path_for(id),
            None => self.legacy_path(board),
        };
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
        st.records.board = id;
        let json = serde_json::to_vec_pretty(&st).map_err(io::Error::other)?;
        write_atomic(&path, &json)?;
        if let Some(id) = id {
            let alias = self.alias_path(board);
            let want = id.to_string();
            if fs::read_to_string(&alias).ok().as_deref() != Some(want.as_str()) {
                write_atomic(&alias, want.as_bytes())?;
            }
        }
        Ok(())
    }
}

/// Reads a state file of any format, migrating older ones. One that can't
/// be read is moved aside (see [`file`]).
fn read_state(path: &Path) -> Option<BoardState> {
    file::read_with(path, parse_state)
}

fn parse_state(bytes: &[u8]) -> Option<BoardState> {
    #[derive(Deserialize)]
    struct Version {
        #[serde(default)]
        version: u32,
    }
    let v: Version = serde_json::from_slice(bytes).ok()?;
    if v.version < 2 {
        return v1::migrate(bytes);
    }
    serde_json::from_slice(bytes).ok()
}

/// Writes through a temporary file and renames it into place.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

/// [`write_atomic`] for files with secrets in them (session tokens, keys):
/// other accounts on the computer can't read them at any moment.
pub fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    use io::Write;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    // A leftover would keep its old mode.
    let _ = fs::remove_file(&tmp);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    // On Windows the user's own folders are private already.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(data)?;
    fs::rename(&tmp, path)
}

/// The BLAKE3 hash of a file, or `None` when it cannot be read.
pub fn file_id(path: &Path) -> Option<BlobId> {
    let f = fs::File::open(path).ok()?;
    BlobId::of_reader(io::BufReader::new(f)).ok()
}

fn file_name(board: &Path) -> String {
    board
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The format 1 store key of a board: a hash of its file name
/// (case-insensitive) and size, as 16 hex digits.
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
mod tests;
