//! Notes on parts, pins and nets, and the rest of a board's saved state,
//! kept in the central store (`freebv-store`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use freebv_core::NetId;
use freebv_store::{BoardState, Id, Quantity, Source, Store, Target, ViewState};

use crate::render::Item;
use crate::scene::Scene;

/// A note being written or edited.
#[derive(Debug, Clone)]
pub struct Editor {
    pub target: Target,
    /// The note being edited, or `None` for a new one.
    pub id: Option<Id>,
    pub text: String,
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
    /// Latest readings per net, as a short label (`D 452 mV  V 3.300 V`).
    pub readings: HashMap<NetId, String>,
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
                let label = self
                    .state
                    .latest(t)
                    .iter()
                    .map(|r| format!("{} {}", r.quantity.letter(), r.quantity.format(r.value)))
                    .collect::<Vec<_>>()
                    .join("  ");
                self.readings.insert(n, label);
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
                focus: true,
            });
        }
    }

    /// Saves what the editor holds and closes it.
    pub fn commit(&mut self, scene: &Scene) {
        let Some(ed) = self.editor.take() else { return };
        match ed.id {
            Some(id) => self.state.edit_note(id, &ed.text),
            None => {
                self.state.add_note(ed.target, &ed.text);
            }
        }
        self.rebuild_marks(scene);
        self.save();
    }

    pub fn delete(&mut self, scene: &Scene, id: Id) {
        self.state.delete_note(id);
        self.editor = None;
        self.rebuild_marks(scene);
        self.save();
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
