//! A small event bus. The app emits [`AppEvent`]s while it runs; once per
//! frame they are handed to every panel and overlay, then dropped.
//!
//! Events name things (part, net and pin names, file paths) rather than
//! index ids, so listeners do not depend on how a board was loaded.

use std::path::PathBuf;

use freebv_core::{Board, NetId, PartId, PinId};

/// The selection, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionInfo {
    pub net: Option<String>,
    /// Part name and pin number.
    pub pin: Option<(String, String)>,
    pub parts: Vec<String>,
}

impl SelectionInfo {
    pub fn new(
        board: &Board,
        net: Option<NetId>,
        pin: Option<PinId>,
        parts: &[PartId],
    ) -> SelectionInfo {
        SelectionInfo {
            net: net.map(|n| board.net(n).name.clone()),
            pin: pin.map(|p| {
                let pin = board.pin(p);
                (board.part(pin.part).name.clone(), pin.number.clone())
            }),
            parts: parts.iter().map(|&p| board.part(p).name.clone()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.net.is_none() && self.pin.is_none() && self.parts.is_empty()
    }
}

/// Something that happened in the app.
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// A board finished loading and is shown.
    BoardOpened { path: PathBuf, format: String },
    /// The board was closed (File > Close board).
    BoardClosed { path: PathBuf },
    /// The selection changed (compared once per frame).
    SelectionChanged(SelectionInfo),
    /// A command that is not built in was run (by id).
    CommandInvoked(String),
}

/// Events waiting for the end of the frame.
#[derive(Debug, Default)]
pub struct EventBus {
    queue: Vec<AppEvent>,
    /// Last selection seen, to emit `SelectionChanged` only on change.
    last_selection: SelectionInfo,
}

impl EventBus {
    pub fn emit(&mut self, e: AppEvent) {
        self.queue.push(e);
    }

    /// Emits `SelectionChanged` when `now` differs from the last call.
    pub fn selection(&mut self, now: SelectionInfo) {
        if now != self.last_selection {
            self.last_selection = now.clone();
            self.emit(AppEvent::SelectionChanged(now));
        }
    }

    /// The current selection as last seen.
    pub fn current_selection(&self) -> &SelectionInfo {
        &self.last_selection
    }

    /// Takes this frame's events.
    pub fn take(&mut self) -> Vec<AppEvent> {
        std::mem::take(&mut self.queue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_changes_are_reported_once() {
        let mut bus = EventBus::default();
        bus.selection(SelectionInfo::default());
        assert!(bus.take().is_empty());
        let s = SelectionInfo {
            net: Some("VCC".into()),
            ..Default::default()
        };
        bus.selection(s.clone());
        bus.selection(s.clone());
        assert_eq!(bus.take(), vec![AppEvent::SelectionChanged(s)]);
        assert!(bus.take().is_empty());
    }
}
