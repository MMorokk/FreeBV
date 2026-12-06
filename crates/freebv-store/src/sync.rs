//! Bookkeeping for syncing notes and readings with a server.
//!
//! The store never talks to a server itself. It answers two questions for
//! whoever does: which records changed here since they were last sent or
//! received ([`Store::local_changes`]), and how to take in records that
//! came from the server ([`Store::merge_board`]). What a server has already
//! seen is kept per server in `sync/<server>.json` as a [`SyncState`].
//!
//! Merging is the same last-writer-wins rule everywhere
//! ([`freebv_proto::merge`]), so sending a record twice, or receiving one
//! that is older than ours, is harmless.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{read_state, write_atomic, BlobId, BoardRecords, BoardState, Id, Record, Store};

/// The version of a record a server is known to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub updated_ms: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

impl Seen {
    pub fn of<R: Record>(r: &R) -> Seen {
        Seen {
            updated_ms: r.meta().updated_ms,
            deleted: r.is_deleted(),
        }
    }
}

/// What one server has of this computer's records.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncState {
    /// The server's change cursor after the last pull.
    pub cursor: u64,
    /// Record id to the version the server has.
    pub seen: BTreeMap<Id, Seen>,
    /// Photo files already uploaded to the server.
    pub photos: BTreeSet<BlobId>,
    /// Time of the last finished sync, ms since the epoch.
    pub last_ms: u64,
}

impl SyncState {
    fn changed<R: Record>(&self, r: &R) -> bool {
        self.seen.get(&r.id()) != Some(&Seen::of(r))
    }

    /// Notes that the server now has these records (sent or received).
    pub fn mark(&mut self, recs: &BoardRecords) {
        for n in &recs.notes {
            self.seen.insert(n.id, Seen::of(n));
        }
        for s in &recs.sets {
            self.seen.insert(s.id, Seen::of(s));
        }
        for r in &recs.readings {
            self.seen.insert(r.id, Seen::of(r));
        }
    }
}

/// A file-name-safe key for a server address.
fn server_key(address: &str) -> String {
    let s: String = address
        .trim_start_matches("https://")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect();
    if s.is_empty() {
        "_".into()
    } else {
        s
    }
}

impl Store {
    fn sync_path(&self, address: &str) -> PathBuf {
        self.dir()
            .join("sync")
            .join(format!("{}.json", server_key(address)))
    }

    /// What the server at `address` has; empty before the first sync.
    pub fn load_sync(&self, address: &str) -> SyncState {
        fs::read(self.sync_path(address))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_sync(&self, address: &str, s: &SyncState) -> io::Result<()> {
        let json = serde_json::to_vec(s).map_err(io::Error::other)?;
        write_atomic(&self.sync_path(address), &json)
    }

    /// Forgets what the server has, so the next sync sends everything
    /// again (after signing in as someone else, for example).
    pub fn reset_sync(&self, address: &str) -> io::Result<()> {
        match fs::remove_file(self.sync_path(address)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Boards with a saved state, by file hash.
    pub fn board_ids(&self) -> Vec<BlobId> {
        let Ok(rd) = fs::read_dir(self.dir().join("boards")) else {
            return Vec::new();
        };
        let mut v: Vec<BlobId> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                name.strip_suffix(".json")?.parse().ok()
            })
            .collect();
        v.sort();
        v
    }

    /// The saved state of the board with this hash, if any.
    pub fn load_for_id(&self, id: &BlobId) -> Option<BoardState> {
        read_state(&self.state_path_for(id))
    }

    /// Records of every board that differ from what the server has seen,
    /// one entry per board (tombstones included).
    pub fn local_changes(&self, sync: &SyncState) -> Vec<BoardRecords> {
        let mut out = Vec::new();
        for id in self.board_ids() {
            let Some(st) = self.load_for_id(&id) else {
                continue;
            };
            let r = &st.records;
            let changes = BoardRecords {
                board: Some(id),
                notes: r
                    .notes
                    .iter()
                    .filter(|x| sync.changed(*x))
                    .cloned()
                    .collect(),
                sets: r
                    .sets
                    .iter()
                    .filter(|x| sync.changed(*x))
                    .cloned()
                    .collect(),
                readings: r
                    .readings
                    .iter()
                    .filter(|x| sync.changed(*x))
                    .cloned()
                    .collect(),
            };
            if !changes.is_empty() {
                out.push(changes);
            }
        }
        out
    }

    /// Merges records from a server into the board with hash `id`,
    /// creating its state if this computer has never opened that board.
    /// Returns how many records changed here.
    pub fn merge_board(&self, id: BlobId, recs: BoardRecords) -> io::Result<usize> {
        let mut st = self.load_for_id(&id).unwrap_or_default();
        let n = st.records.merge(recs);
        if n > 0 {
            st.records.board = Some(id);
            st.version = crate::FORMAT_VERSION;
            st.pick_sets();
            let json = serde_json::to_vec_pretty(&st).map_err(io::Error::other)?;
            write_atomic(&self.state_path_for(&id), &json)?;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Note, Quantity, Reading, SetKind, Target};

    fn temp() -> Store {
        let d = std::env::temp_dir().join(format!("freebv-sync-{}", Id::new()));
        Store::at(d)
    }

    fn board(n: u8) -> BlobId {
        BlobId::from_bytes([n; 32])
    }

    #[test]
    fn changes_and_marks() {
        let s = temp();
        let mut st = BoardState::default();
        st.add_note(Target::Board, "first");
        let set = st.ensure_active_set();
        st.records
            .readings
            .push(Reading::new(set, Target::Board, Quantity::Voltage, 3.3));
        st.records.board = Some(board(1));
        st.version = crate::FORMAT_VERSION;
        let json = serde_json::to_vec(&st).unwrap();
        write_atomic(&s.state_path_for(&board(1)), &json).unwrap();

        let mut sync = SyncState::default();
        let ch = s.local_changes(&sync);
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].board, Some(board(1)));
        assert_eq!(
            (ch[0].notes.len(), ch[0].sets.len(), ch[0].readings.len()),
            (1, 1, 1)
        );
        for c in &ch {
            sync.mark(c);
        }
        assert!(s.local_changes(&sync).is_empty(), "all sent");

        // An edit shows up again, alone.
        let mut st = s.load_for_id(&board(1)).unwrap();
        let id = st.records.notes[0].id;
        st.edit_note(id, "edited");
        write_atomic(
            &s.state_path_for(&board(1)),
            &serde_json::to_vec(&st).unwrap(),
        )
        .unwrap();
        let ch = s.local_changes(&sync);
        assert_eq!(ch[0].notes.len(), 1);
        assert!(ch[0].sets.is_empty() && ch[0].readings.is_empty());

        s.save_sync("https://example.org:8443", &sync).unwrap();
        assert_eq!(s.load_sync("https://example.org:8443"), sync);
        assert_eq!(s.load_sync("https://other:8443"), SyncState::default());
        s.reset_sync("https://example.org:8443").unwrap();
        assert_eq!(
            s.load_sync("https://example.org:8443"),
            SyncState::default()
        );
        let _ = fs::remove_dir_all(s.dir());
    }

    #[test]
    fn merging_from_a_server() {
        let s = temp();
        // A board this computer never opened.
        let n = Note::new(Target::Board, "from the other computer");
        let recs = BoardRecords {
            board: Some(board(2)),
            notes: vec![n.clone()],
            ..BoardRecords::default()
        };
        assert_eq!(s.merge_board(board(2), recs.clone()).unwrap(), 1);
        assert_eq!(
            s.merge_board(board(2), recs).unwrap(),
            0,
            "twice is harmless"
        );
        let st = s.load_for_id(&board(2)).unwrap();
        assert_eq!(st.records.notes, std::slice::from_ref(&n));
        assert_eq!(s.board_ids(), [board(2)]);

        // An older copy loses; a delete wins.
        let mut old = n.clone();
        old.text = "old".into();
        old.meta.updated_ms -= 10;
        let mut gone = n.clone();
        gone.meta.delete();
        let recs = BoardRecords {
            board: Some(board(2)),
            notes: vec![old, gone.clone()],
            ..BoardRecords::default()
        };
        s.merge_board(board(2), recs).unwrap();
        assert_eq!(s.load_for_id(&board(2)).unwrap().records.notes, [gone]);

        // Reading sets from a server become pickable.
        let set = crate::ReadingSet::new("Known-good", SetKind::Reference);
        s.merge_board(
            board(2),
            BoardRecords {
                board: Some(board(2)),
                sets: vec![set.clone()],
                ..BoardRecords::default()
            },
        )
        .unwrap();
        assert_eq!(
            s.load_for_id(&board(2)).unwrap().reference_set,
            Some(set.id)
        );
        let _ = fs::remove_dir_all(s.dir());
    }

    #[test]
    fn keys_are_safe_file_names() {
        assert_eq!(server_key("https://127.0.0.1:8443"), "127.0.0.1_8443");
        assert_eq!(server_key("https://../../etc"), ".._.._etc");
        assert!(!server_key("https://a/b\\c").contains(['/', '\\']));
    }
}
