//! Format 1 state files (FreeBV 0.1.0-alpha.1 and alpha.2), read once and
//! converted.

use std::path::PathBuf;

use serde::Deserialize;

use crate::{
    BoardState, Id, Meta, Note, Quantity, Reading, ReadingSet, SetKind, Source, Target, ViewState,
    DEFAULT_SET_NAME,
};

#[derive(Deserialize)]
struct NoteV1 {
    target: Target,
    text: String,
    #[serde(default)]
    created: u64,
    #[serde(default)]
    updated: u64,
}

#[derive(Deserialize)]
struct MeasurementV1 {
    target: Target,
    quantity: Quantity,
    #[serde(deserialize_with = "ol")]
    value: f64,
    #[serde(default)]
    taken: u64,
    #[serde(default)]
    source: String,
}

fn ol<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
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

#[derive(Deserialize, Default)]
#[serde(default)]
struct StateV1 {
    file_name: String,
    last_path: Option<PathBuf>,
    view: Option<ViewState>,
    schematic: Option<PathBuf>,
    notes: Vec<NoteV1>,
    measurements: Vec<MeasurementV1>,
}

/// Converts a format 1 file. Notes keep their times; readings go into one
/// set named [`DEFAULT_SET_NAME`] with no power state (format 1 had none).
pub fn migrate(bytes: &[u8]) -> Option<BoardState> {
    let old: StateV1 = serde_json::from_slice(bytes).ok()?;
    let mut st = BoardState {
        file_name: old.file_name,
        last_path: old.last_path,
        view: old.view,
        schematic: old.schematic,
        ..BoardState::default()
    };
    for n in old.notes {
        let created = n.created.saturating_mul(1000);
        let mut note = Note::new(n.target, &n.text);
        if note.text.is_empty() {
            continue;
        }
        note.id = Id::with_time(created);
        note.meta = Meta {
            created_ms: created,
            updated_ms: n.updated.saturating_mul(1000).max(created),
            ..Meta::default()
        };
        st.records.notes.push(note);
    }
    if !old.measurements.is_empty() {
        let first = old.measurements.iter().map(|m| m.taken).min().unwrap_or(0) * 1000;
        let mut set = ReadingSet::new(DEFAULT_SET_NAME, SetKind::Repair);
        set.id = Id::with_time(first);
        set.meta = Meta::at(first);
        let sid = set.id;
        st.records.sets.push(set);
        st.active_set = Some(sid);
        for m in old.measurements {
            let t = m.taken.saturating_mul(1000);
            let mut r = Reading::new(sid, m.target, m.quantity, m.value);
            r.id = Id::with_time(t);
            r.meta = Meta::at(t);
            r.source = if m.source == "meter" {
                Source::Meter
            } else {
                Source::Manual
            };
            st.records.readings.push(r);
        }
    }
    Some(st)
}
