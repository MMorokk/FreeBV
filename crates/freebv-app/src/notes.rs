//! Notes on parts, pins and nets, and the rest of a board's saved state,
//! kept in the central store (`freebv-store`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use freebv_core::NetId;
use freebv_store::{
    deviation_within, BoardState, Deviation, Id, Lead, PowerState, Quantity, SetKind, Source,
    Store, Target, ViewState,
};

use crate::render::Item;
use crate::scene::Scene;

/// The readings drawn on one net.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadingMark {
    /// `D 452 mV (−1%)  V 3.300 V`.
    pub label: String,
    /// The worst deviation from the reference set, if any reading has a
    /// reference to compare with.
    pub deviation: Option<Deviation>,
}

/// A change to reading sets or to the context of new readings.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadingsEdit {
    ActiveSet(Id),
    /// Compare with this set, or with none.
    Reference(Option<Id>),
    NewSet(String, SetKind),
    RenameSet(Id, String),
    SetKind(Id, SetKind),
    SetJob(Id, Option<u64>),
    DeleteSet(Id),
    State(Option<PowerState>),
    Lead(Lead),
    Meter(String),
}

/// A note being written or edited.
#[derive(Debug, Clone)]
pub struct Editor {
    pub target: Target,
    /// The note being edited, or `None` for a new one.
    pub id: Option<Id>,
    pub text: String,
    pub photos: Vec<freebv_store::Photo>,
    pub focus: bool,
}

/// The open board's notes and saved state.
#[derive(Debug, Default)]
pub struct Notes {
    /// Where state is saved. `None` in tests and when the platform has no
    /// data folder; notes then last for the session only.
    pub store: Option<Store>,
    /// The board the state belongs to.
    pub board: Option<PathBuf>,
    pub state: BoardState,
    /// Parts and pins with at least one note, for the board markers.
    pub marks: HashSet<Item>,
    /// Nets with at least one note.
    pub net_marks: HashSet<NetId>,
    /// Latest readings per net in the active set, compared with the
    /// reference set.
    pub readings: HashMap<NetId, ReadingMark>,
    /// How far off a reading may be from the reference (from settings).
    pub tolerance: freebv_store::Tolerance,
    pub editor: Option<Editor>,
    /// The last save error, shown until the next successful save.
    pub error: Option<String>,
}

impl Notes {
    /// Loads the state of the board in `scene`.
    pub fn load(&mut self, scene: &Scene) {
        self.state = match &self.store {
            Some(s) => s.load(&scene.path),
            None => BoardState::default(),
        };
        self.board = Some(scene.path.clone());
        self.editor = None;
        self.error = None;
        self.rebuild_marks(scene);
    }

    /// Writes the state to the store.
    pub fn save(&mut self) {
        if let (Some(store), Some(board)) = (&self.store, &self.board) {
            self.error = store
                .save(board, &self.state)
                .err()
                .map(|e| format!("Could not save notes: {e}"));
        }
    }

    /// Records the view and saves.
    pub fn save_view(&mut self, view: ViewState) {
        if self.board.is_some() && self.state.view != Some(view) {
            self.state.view = Some(view);
            self.save();
        }
    }

    pub fn rebuild_marks(&mut self, scene: &Scene) {
        self.marks.clear();
        self.net_marks.clear();
        self.readings.clear();
        let active = self.state.active_set;
        let mut targets: Vec<&Target> = self
            .state
            .records
            .live_readings()
            .filter(|r| Some(r.set) == active)
            .map(|r| &r.target)
            .collect();
        targets.sort();
        targets.dedup();
        for t in targets {
            if let Some(Resolved::Net(n)) = resolve(scene, t) {
                let mut worst: Option<Deviation> = None;
                let parts: Vec<String> = self
                    .state
                    .latest(t)
                    .iter()
                    .map(|r| {
                        let mut s =
                            format!("{} {}", r.quantity.letter(), r.quantity.format(r.value));
                        if let Some(rf) = self.state.reference_for(r) {
                            let (d, rel) =
                                deviation_within(r.quantity, r.value, rf.value, self.tolerance);
                            worst = worst.max(Some(d));
                            if let Some(rel) = rel.filter(|x| x.abs() >= 0.005) {
                                s.push_str(&format!(" ({})", percent(rel)));
                            }
                        }
                        s
                    })
                    .collect();
                self.readings.insert(
                    n,
                    ReadingMark {
                        label: parts.join("  "),
                        deviation: worst,
                    },
                );
            }
        }
        for note in self.state.live_notes() {
            match resolve(scene, &note.target) {
                Some(Resolved::Item(i)) => {
                    self.marks.insert(i);
                }
                Some(Resolved::Net(n)) => {
                    self.net_marks.insert(n);
                }
                Some(Resolved::Board) | None => {}
            }
        }
    }

    /// Opens the editor for a new note on `target`.
    pub fn start_new(&mut self, target: Target) {
        self.editor = Some(Editor {
            target,
            id: None,
            text: String::new(),
            photos: Vec::new(),
            focus: true,
        });
    }

    /// Opens the editor on an existing note.
    pub fn start_edit(&mut self, id: Id) {
        if let Some(n) = self.state.records.note(id) {
            self.editor = Some(Editor {
                target: n.target.clone(),
                id: Some(id),
                text: n.text.clone(),
                photos: n.photos.clone(),
                focus: true,
            });
        }
    }

    /// Saves what the editor holds and closes it.
    pub fn commit(&mut self, scene: &Scene) {
        let Some(mut ed) = self.editor.take() else {
            return;
        };
        if ed.text.trim().is_empty() && !ed.photos.is_empty() {
            // Photos can be all there is to say; a note needs some text.
            ed.text = "Photo".into();
        }
        let id = match ed.id {
            Some(id) => {
                self.state.edit_note(id, &ed.text);
                Some(id)
            }
            None => self.state.add_note(ed.target, &ed.text),
        };
        if let Some(id) = id {
            self.state.set_note_photos(id, ed.photos);
        }
        self.rebuild_marks(scene);
        self.save();
    }

    /// Saves a note still being written, unless it is blank.
    pub fn keep_draft(&mut self, scene: &Scene) {
        let worth_it = |e: &Editor| {
            let old = e.id.and_then(|id| self.state.records.note(id));
            let same = old.is_some_and(|n| n.text == e.text && n.photos == e.photos);
            !same && !(e.text.trim().is_empty() && e.photos.is_empty())
        };
        if self.editor.as_ref().is_some_and(worth_it) {
            self.commit(scene);
        }
    }

    pub fn delete(&mut self, scene: &Scene, id: Id) {
        self.state.delete_note(id);
        self.editor = None;
        self.rebuild_marks(scene);
        self.save();
    }

    /// Applies a change to sets or entry context, then saves.
    pub fn edit_readings(&mut self, scene: Option<&Scene>, edit: ReadingsEdit) {
        let st = &mut self.state;
        match edit {
            ReadingsEdit::ActiveSet(id) => st.active_set = Some(id),
            ReadingsEdit::Reference(id) => {
                st.reference_set = id;
                st.no_reference = id.is_none();
            }
            ReadingsEdit::NewSet(name, kind) => {
                st.add_set(&name, kind);
            }
            ReadingsEdit::RenameSet(id, name) => {
                let name: String = name.trim().chars().take(120).collect();
                if let Some(s) = st
                    .records
                    .set_mut(id)
                    .filter(|s| s.name != name && !name.is_empty())
                {
                    s.name = name;
                    s.meta.touch();
                }
            }
            ReadingsEdit::SetKind(id, kind) => {
                if let Some(s) = st.records.set_mut(id).filter(|s| s.kind != kind) {
                    s.kind = kind;
                    s.meta.touch();
                }
            }
            ReadingsEdit::SetJob(id, job) => {
                if let Some(s) = st.records.set_mut(id).filter(|s| s.job != job) {
                    s.job = job;
                    s.meta.touch();
                }
            }
            ReadingsEdit::DeleteSet(id) => st.delete_set(id),
            ReadingsEdit::State(v) => st.entry.state = v,
            ReadingsEdit::Lead(l) => st.entry.lead = l,
            ReadingsEdit::Meter(m) => st.entry.meter = m.trim().chars().take(60).collect(),
        }
        if let Some(scene) = scene {
            self.rebuild_marks(scene);
        }
        self.save();
    }

    /// Live sets: (id, name, kind, reading count), oldest first.
    pub fn sets(&self) -> Vec<(Id, String, SetKind, usize)> {
        self.state
            .records
            .live_sets()
            .map(|s| {
                (
                    s.id,
                    s.name.clone(),
                    s.kind,
                    self.state.records.readings_in(s.id).count(),
                )
            })
            .collect()
    }

    /// Records a reading on a net and saves.
    pub fn record(&mut self, scene: &Scene, net: NetId, q: Quantity, value: f64, source: Source) {
        let t = Target::net(&scene.board.net(net).name);
        self.state.measure(t, q, value, source);
        self.rebuild_marks(scene);
        self.save();
    }

    pub fn clear_reading(&mut self, scene: &Scene, net: NetId, q: Quantity) {
        let t = Target::net(&scene.board.net(net).name);
        self.state.clear_measurement(&t, q);
        self.rebuild_marks(scene);
        self.save();
    }

    /// Ids and texts of the notes on `target`.
    pub fn on(&self, target: &Target) -> Vec<(Id, &str)> {
        self.state
            .notes_on(target)
            .map(|n| (n.id, n.text.as_str()))
            .collect()
    }
}

/// `+12%`, `−3%` (a real minus sign).
pub fn percent(rel: f64) -> String {
    let p = (rel * 100.0).round();
    if p < 0.0 {
        format!("\u{2212}{}%", -p)
    } else {
        format!("+{p}%")
    }
}

/// A note's target found on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolved {
    Item(Item),
    Net(NetId),
    Board,
}

/// Finds a note's target on the board, if it is still there.
pub fn resolve(scene: &Scene, target: &Target) -> Option<Resolved> {
    let b = &scene.board;
    match target {
        Target::Part { part } => b.find_part(part).map(|p| Resolved::Item(Item::Part(p))),
        Target::Pin { part, pin } => b
            .find_part(part)
            .and_then(|p| b.find_pin(p, pin))
            .map(|p| Resolved::Item(Item::Pin(p))),
        Target::Net { net } => b.find_net(net).map(Resolved::Net),
        Target::Board => Some(Resolved::Board),
        // PDF regions are resolved by the schematic pane.
        Target::Pdf { .. } => None,
    }
}

/// The note target for a board item (parts and pins only).
pub fn target_of(scene: &Scene, item: Item) -> Option<Target> {
    let b = &scene.board;
    match item {
        Item::Part(p) => Some(Target::part(&b.part(p).name)),
        Item::Pin(p) => {
            let pin = b.pin(p);
            Some(Target::pin(&b.part(pin.part).name, &pin.number))
        }
        Item::Nail(_) | Item::Via(_) => None,
    }
}
