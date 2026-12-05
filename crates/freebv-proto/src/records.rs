//! The notes and readings of one boardview: the unit that is saved,
//! exported, imported and synced.

use serde::{Deserialize, Serialize};

use crate::{merge, BlobId, Id, Note, Reading, ReadingSet, Record, Target};

/// Notes, reading sets and readings of one boardview file. Lists keep
/// tombstones; use the `live_*` helpers to skip them.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardRecords {
    /// The boardview file these belong to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board: Option<BlobId>,
    pub notes: Vec<Note>,
    pub sets: Vec<ReadingSet>,
    pub readings: Vec<Reading>,
}

impl BoardRecords {
    pub fn live_notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.iter().filter(|n| !n.is_deleted())
    }

    pub fn live_sets(&self) -> impl Iterator<Item = &ReadingSet> {
        self.sets.iter().filter(|s| !s.is_deleted())
    }

    pub fn live_readings(&self) -> impl Iterator<Item = &Reading> {
        self.readings.iter().filter(|r| !r.is_deleted())
    }

    pub fn note(&self, id: Id) -> Option<&Note> {
        self.live_notes().find(|n| n.id == id)
    }

    pub fn note_mut(&mut self, id: Id) -> Option<&mut Note> {
        self.notes
            .iter_mut()
            .find(|n| n.id == id && !n.is_deleted())
    }

    pub fn set(&self, id: Id) -> Option<&ReadingSet> {
        self.live_sets().find(|s| s.id == id)
    }

    pub fn set_mut(&mut self, id: Id) -> Option<&mut ReadingSet> {
        self.sets.iter_mut().find(|s| s.id == id && !s.is_deleted())
    }

    /// Live notes on `target`, oldest first.
    pub fn notes_on(&self, target: &Target) -> impl Iterator<Item = &Note> {
        let target = target.clone();
        self.live_notes().filter(move |n| n.target == target)
    }

    /// Live readings in `set`.
    pub fn readings_in(&self, set: Id) -> impl Iterator<Item = &Reading> {
        self.live_readings().filter(move |r| r.set == set)
    }

    /// The latest live reading of each quantity on `target` in `set`,
    /// in [`crate::Quantity`] order.
    pub fn latest(&self, set: Id, target: &Target) -> Vec<&Reading> {
        let mut out: Vec<&Reading> = Vec::new();
        for r in self.readings_in(set).filter(|r| &r.target == target) {
            match out.iter_mut().find(|o| o.quantity == r.quantity) {
                Some(o) if o.meta.created_ms <= r.meta.created_ms => *o = r,
                Some(_) => {}
                None => out.push(r),
            }
        }
        out.sort_by_key(|r| r.quantity);
        out
    }

    /// The latest live reading in `set` measuring the same thing as `r`.
    pub fn matching<'a>(&'a self, set: Id, r: &Reading) -> Option<&'a Reading> {
        self.readings_in(set)
            .filter(|o| o.same_kind(r))
            .max_by_key(|o| o.meta.created_ms)
    }

    /// Deletes a note (tombstone). Returns false if there was none.
    pub fn delete_note(&mut self, id: Id) -> bool {
        match self.note_mut(id) {
            Some(n) => {
                n.meta.delete();
                true
            }
            None => false,
        }
    }

    /// Deletes a reading set and every reading in it.
    pub fn delete_set(&mut self, id: Id) -> bool {
        let Some(s) = self.set_mut(id) else {
            return false;
        };
        s.meta.delete();
        for r in self
            .readings
            .iter_mut()
            .filter(|r| r.set == id && !r.is_deleted())
        {
            r.meta.delete();
        }
        true
    }

    /// Deletes the readings matching `keep == false`; returns how many.
    pub fn delete_readings(&mut self, mut pred: impl FnMut(&Reading) -> bool) -> usize {
        let mut n = 0;
        for r in self.readings.iter_mut().filter(|r| !r.is_deleted()) {
            if pred(r) {
                r.meta.delete();
                n += 1;
            }
        }
        n
    }

    /// Merges another copy of the same board's records; returns how many
    /// records changed or were added.
    pub fn merge(&mut self, other: BoardRecords) -> usize {
        if self.board.is_none() {
            self.board = other.board;
        }
        merge(&mut self.notes, other.notes)
            + merge(&mut self.sets, other.sets)
            + merge(&mut self.readings, other.readings)
    }

    /// True when there are no records at all, tombstones included.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.sets.is_empty() && self.readings.is_empty()
    }

    /// A copy holding only the given reading sets and their readings (no
    /// notes, no tombstones), for sharing one set.
    pub fn only_sets(&self, sets: &[Id]) -> BoardRecords {
        BoardRecords {
            board: self.board,
            notes: Vec::new(),
            sets: self
                .live_sets()
                .filter(|s| sets.contains(&s.id))
                .cloned()
                .collect(),
            readings: self
                .live_readings()
                .filter(|r| sets.contains(&r.set))
                .cloned()
                .collect(),
        }
    }

    /// A copy without tombstones, for sharing.
    pub fn without_tombstones(&self) -> BoardRecords {
        BoardRecords {
            board: self.board,
            notes: self.live_notes().cloned().collect(),
            sets: self.live_sets().cloned().collect(),
            readings: self.live_readings().cloned().collect(),
        }
    }

    /// Readings as CSV (RFC 4180), one row per live reading, oldest
    /// first. Text cells that a spreadsheet would run as a formula are
    /// prefixed with `'`.
    pub fn readings_csv(&self, sets: Option<&[Id]>) -> String {
        let mut out = String::from(
            "set,target_kind,target,quantity,value,unit,display,power_state,lead,meter,note,source,taken_utc,author\r\n",
        );
        let mut rows: Vec<&Reading> = self
            .live_readings()
            .filter(|r| sets.map_or(true, |s| s.contains(&r.set)))
            .collect();
        rows.sort_by_key(|r| (r.meta.created_ms, r.id));
        for r in rows {
            let set = self.set(r.set).map_or("", |s| s.name.as_str());
            let value = if r.value.is_finite() {
                format!("{}", r.value)
            } else {
                "OL".into()
            };
            let lead = if r.quantity == crate::Quantity::Diode {
                r.lead.label()
            } else {
                ""
            };
            let source = match r.source {
                crate::Source::Manual => "manual",
                crate::Source::Meter => "meter",
                crate::Source::Import => "import",
                crate::Source::Other => "other",
            };
            let cells = [
                csv_text(set),
                r.target.kind().to_string(),
                csv_text(&r.target.label()),
                r.quantity.label().to_lowercase(),
                value,
                r.quantity.unit().to_string(),
                csv_text(&r.quantity.format(r.value)),
                csv_text(r.state.as_ref().map_or("", |s| s.label())),
                lead.to_string(),
                csv_text(&r.meter),
                csv_text(&r.note),
                source.to_string(),
                crate::format_utc(r.meta.created_ms),
                csv_text(&r.meta.author),
            ];
            out.push_str(&cells.join(","));
            out.push_str("\r\n");
        }
        out
    }
}

/// Quotes a CSV cell and defuses formula injection.
fn csv_text(s: &str) -> String {
    let mut s = s.to_string();
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        s.insert(0, '\'');
    }
    if s.contains([',', '"', '\n', '\r']) || s.starts_with('\'') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PowerState, Quantity, SetKind};

    #[test]
    fn latest_and_delete() {
        let mut b = BoardRecords::default();
        let set = ReadingSet::new("Job 41", SetKind::Repair);
        let sid = set.id;
        b.sets.push(set);
        let vbus = Target::net("VBUS");
        let mut r1 = Reading::new(sid, vbus.clone(), Quantity::Diode, 0.45);
        r1.meta.created_ms = 1;
        let mut r2 = Reading::new(sid, vbus.clone(), Quantity::Diode, 0.452);
        r2.meta.created_ms = 2;
        let r3 = Reading::new(sid, vbus.clone(), Quantity::Voltage, 19.8);
        b.readings.extend([r2, r1, r3]);
        let l = b.latest(sid, &vbus);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].value, 0.452);
        assert_eq!(b.delete_readings(|r| r.quantity == Quantity::Diode), 2);
        assert_eq!(b.latest(sid, &vbus).len(), 1);
        assert!(b.delete_set(sid));
        assert_eq!(b.live_readings().count(), 0);
        assert_eq!(b.readings.len(), 3, "tombstones stay");
        assert!(b.without_tombstones().is_empty());
    }

    #[test]
    fn csv() {
        let mut b = BoardRecords::default();
        let set = ReadingSet::new("Known, good", SetKind::Reference);
        let sid = set.id;
        b.sets.push(set);
        let mut r = Reading::new(sid, Target::net("=HYPERLINK(\"x\")"), Quantity::Diode, 0.45);
        r.state = Some(PowerState::Off);
        r.note = "line1\nline2".into();
        b.readings.push(r);
        b.readings.push(Reading::new(
            sid,
            Target::net("PP3V3"),
            Quantity::Resistance,
            f64::INFINITY,
        ));
        let csv = b.readings_csv(None);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert!(lines[0].starts_with("set,target_kind"));
        assert!(lines.iter().any(|l| l.starts_with("\"Known, good\",net,\"'=HYPERLINK(\"\"x\"\")\",diode,0.45,V,450 mV,Off,red on ground")), "{csv}");
        assert!(csv.contains("\"line1\nline2\""));
        assert!(csv.contains("resistance,OL,Ω,OL"));
        assert!(b.readings_csv(Some(&[])).lines().count() == 1);
    }

    #[test]
    fn share_one_set() {
        let mut b = BoardRecords::default();
        let a = ReadingSet::new("A", SetKind::Reference);
        let c = ReadingSet::new("C", SetKind::Repair);
        let (aid, cid) = (a.id, c.id);
        b.sets.extend([a, c]);
        b.readings
            .push(Reading::new(aid, Target::net("X"), Quantity::Voltage, 1.0));
        b.readings
            .push(Reading::new(cid, Target::net("X"), Quantity::Voltage, 2.0));
        b.notes.push(Note::new(Target::Board, "private"));
        let s = b.only_sets(&[aid]);
        assert_eq!((s.notes.len(), s.sets.len(), s.readings.len()), (0, 1, 1));
        let mut other = BoardRecords::default();
        assert_eq!(other.merge(s.clone()), 2);
        assert_eq!(other.merge(s), 0);
    }
}
