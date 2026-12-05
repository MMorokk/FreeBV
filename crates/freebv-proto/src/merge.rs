//! Record metadata and merging copies of a record list that were edited
//! apart (two computers, or the app and a server).
//!
//! Each record is merged on its own, last writer wins: the copy with the
//! later `updated_ms` is kept. Deleting a record keeps a tombstone (the
//! record with `deleted_ms` set) so the delete spreads instead of the old
//! copy coming back. The result does not depend on the order copies are
//! merged in, or on merging the same copy twice.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Id;

/// Who wrote a record and when. Times are ms since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Meta {
    /// The author's name or server user id; empty for the local user.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// Set when deleted; the record stays as a tombstone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_ms: Option<u64>,
}

impl Meta {
    /// Metadata for a record created now by the local user.
    pub fn now() -> Meta {
        let t = crate::now_ms();
        Meta::at(t)
    }

    /// Metadata for a record created at `ms`.
    pub fn at(ms: u64) -> Meta {
        Meta {
            author: String::new(),
            created_ms: ms,
            updated_ms: ms,
            deleted_ms: None,
        }
    }

    /// Marks an edit now. The time never goes backwards, so an edit always
    /// wins over the copy it was made from, even with a wrong clock.
    pub fn touch(&mut self) {
        self.updated_ms = crate::now_ms().max(self.updated_ms + 1);
    }

    /// Turns the record into a tombstone.
    pub fn delete(&mut self) {
        self.touch();
        self.deleted_ms = Some(self.updated_ms);
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted_ms.is_some()
    }
}

/// A mergeable record: notes, readings, reading sets and devices.
pub trait Record: Clone + Serialize {
    fn id(&self) -> Id;
    fn meta(&self) -> &Meta;
    fn meta_mut(&mut self) -> &mut Meta;

    fn is_deleted(&self) -> bool {
        self.meta().is_deleted()
    }
}

/// Which of two copies of one record wins. Later `updated_ms` wins; on a
/// tie a tombstone wins, then the larger JSON form, so every computer
/// picks the same copy.
pub fn newer<T: Record>(a: &T, b: &T) -> Ordering {
    let (ma, mb) = (a.meta(), b.meta());
    ma.updated_ms
        .cmp(&mb.updated_ms)
        .then(ma.is_deleted().cmp(&mb.is_deleted()))
        .then_with(|| {
            let ja = serde_json::to_vec(a).unwrap_or_default();
            let jb = serde_json::to_vec(b).unwrap_or_default();
            ja.cmp(&jb)
        })
}

/// Merges `incoming` into `local`. The result is sorted by id (oldest
/// first) with one copy of each record. Returns how many records changed
/// or were added.
pub fn merge<T: Record>(local: &mut Vec<T>, incoming: impl IntoIterator<Item = T>) -> usize {
    let mut by_id: BTreeMap<Id, T> = BTreeMap::new();
    for r in local.drain(..) {
        insert(&mut by_id, r);
    }
    let mut changed = 0;
    for r in incoming {
        if insert(&mut by_id, r) {
            changed += 1;
        }
    }
    local.extend(by_id.into_values());
    changed
}

/// Keeps the winning copy; true when `r` replaced or added something.
fn insert<T: Record>(map: &mut BTreeMap<Id, T>, r: T) -> bool {
    match map.get_mut(&r.id()) {
        Some(cur) => {
            if newer(&r, cur) == Ordering::Greater {
                *cur = r;
                true
            } else {
                false
            }
        }
        None => {
            map.insert(r.id(), r);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Note, Target};

    fn note(id: u128, updated: u64, text: &str, deleted: bool) -> Note {
        let mut n = Note::new(Target::Board, text);
        n.id = Id::from_parts(1, id);
        n.meta = Meta::at(updated);
        if deleted {
            n.meta.deleted_ms = Some(updated);
        }
        n
    }

    fn sorted(v: &[Note]) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn later_edit_and_tombstones_win() {
        let mut a = vec![note(1, 10, "old", false), note(2, 10, "keep", false)];
        let b = vec![
            note(1, 20, "new", false),
            note(2, 30, "keep", true),
            note(3, 5, "added", false),
        ];
        assert_eq!(merge(&mut a, b.clone()), 3);
        assert_eq!(a.len(), 3);
        assert_eq!(a[0].text, "new");
        assert!(a[1].is_deleted());
        assert_eq!(a[2].text, "added");
        // Merging again changes nothing.
        assert_eq!(merge(&mut a, b), 0);
    }

    #[test]
    fn order_does_not_matter() {
        // A small deterministic random walk instead of a property-test
        // dependency.
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..200 {
            let mut copies: Vec<Vec<Note>> = Vec::new();
            for _ in 0..3 {
                let mut v = Vec::new();
                for _ in 0..rnd(6) {
                    let id = rnd(4) as u128;
                    let t = rnd(5);
                    let text = ["a", "b", "c"][rnd(3) as usize];
                    v.push(note(id, t, text, rnd(4) == 0));
                }
                copies.push(v);
            }
            let fold = |order: &[usize]| {
                let mut acc = Vec::new();
                for &i in order {
                    merge(&mut acc, copies[i].clone());
                }
                sorted(&acc)
            };
            let first = fold(&[0, 1, 2]);
            for order in [[2, 1, 0], [1, 0, 2], [0, 2, 1], [1, 2, 0]] {
                assert_eq!(fold(&order), first);
            }
            assert_eq!(fold(&[0, 1, 2, 1, 0]), first);
        }
    }

    #[test]
    fn touch_never_goes_back() {
        let mut m = Meta::at(u64::MAX / 2);
        let before = m.updated_ms;
        m.touch();
        assert!(m.updated_ms > before);
        m.delete();
        assert!(m.is_deleted());
    }
}
