//! Panels: windows that features (and later plugins) add without touching
//! the main window code. Each gets read-only access to the board and the
//! selection, and changes the app only by queueing [`Action`]s.

use std::path::PathBuf;

use crate::app::Action;
use crate::scene::Scene;

use super::{AppEvent, SelectionInfo};

/// What a panel may see and do while it draws.
pub struct PanelCtx<'a> {
    pub scene: Option<&'a Scene>,
    pub selection: &'a SelectionInfo,
    /// Changes to apply after the frame, like every other UI.
    pub actions: &'a mut Vec<Action>,
}

/// A window with its own state.
pub trait Panel {
    /// Stable id, e.g. `"ai-help"` or `"<plugin>/<panel>"`.
    fn id(&self) -> &str;
    fn title(&self) -> &str;
    /// Called once per frame for each event, open or not.
    fn on_event(&mut self, _event: &AppEvent) {}
    /// A starting size for a resizable window; `None` fits the content.
    fn default_size(&self) -> Option<egui::Vec2> {
        None
    }
    /// Files were dropped on the window while this panel is open. Returns
    /// true if the panel took them; else the app opens them as usual.
    fn take_files(&mut self, _ctx: &egui::Context, _files: &[PathBuf]) -> bool {
        false
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>);
}

struct Entry {
    panel: Box<dyn Panel>,
    open: bool,
}

/// Registered panels, in registration order.
#[derive(Default)]
pub struct Panels {
    list: Vec<Entry>,
}

impl Panels {
    /// Adds a panel (closed), replacing one with the same id.
    pub fn register(&mut self, panel: Box<dyn Panel>) {
        let e = Entry { panel, open: false };
        match self.list.iter().position(|x| x.panel.id() == e.panel.id()) {
            Some(i) => self.list[i] = e,
            None => self.list.push(e),
        }
    }

    pub fn unregister(&mut self, id: &str) {
        self.list.retain(|e| e.panel.id() != id);
    }

    /// Ids and titles, for menus.
    pub fn list(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        (self.list.iter()).map(|e| (e.panel.id(), e.panel.title(), e.open))
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.list.iter().any(|e| e.open && e.panel.id() == id)
    }

    pub fn set_open(&mut self, id: &str, open: bool) {
        for e in self.list.iter_mut().filter(|e| e.panel.id() == id) {
            e.open = open;
        }
    }

    pub fn toggle(&mut self, id: &str) {
        let open = self.is_open(id);
        self.set_open(id, !open);
    }

    pub fn dispatch(&mut self, events: &[AppEvent]) {
        for e in &mut self.list {
            for ev in events {
                e.panel.on_event(ev);
            }
        }
    }

    /// Offers dropped files to the open panels; true if one took them.
    pub fn take_files(&mut self, ctx: &egui::Context, files: &[PathBuf]) -> bool {
        (self.list.iter_mut())
            .filter(|e| e.open)
            .any(|e| e.panel.take_files(ctx, files))
    }

    /// Shows the open panels as windows.
    pub fn show(&mut self, ctx: &egui::Context, cx: &mut PanelCtx<'_>) {
        for e in self.list.iter_mut().filter(|e| e.open) {
            let mut open = true;
            let mut w = egui::Window::new(e.panel.title().to_owned())
                .id(egui::Id::unique(("panel", e.panel.id().to_owned())))
                .open(&mut open)
                .default_width(320.0);
            if let Some(size) = e.panel.default_size() {
                w = w.default_size(size).resizable(true);
            }
            w.show(ctx, |ui| e.panel.ui(ui, cx));
            e.open = open;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Counter(usize);
    impl Panel for Counter {
        fn id(&self) -> &str {
            "test/counter"
        }
        fn title(&self) -> &str {
            "Counter"
        }
        fn on_event(&mut self, _: &AppEvent) {
            self.0 += 1;
        }
        fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>) {
            ui.label(format!("{}", self.0));
            if self.0 > 0 {
                cx.actions.push(Action::ClearSelection);
            }
        }
    }

    #[test]
    fn panels_open_get_events_and_queue_actions() {
        let mut p = Panels::default();
        p.register(Box::new(Counter(0)));
        assert!(!p.is_open("test/counter"));
        p.toggle("test/counter");
        assert!(p.is_open("test/counter"));
        p.dispatch(&[AppEvent::CommandInvoked("x".into())]);
        let ctx = egui::Context::default();
        let mut acts = Vec::new();
        let sel = SelectionInfo::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut cx = PanelCtx {
                scene: None,
                selection: &sel,
                actions: &mut acts,
            };
            p.show(ui.ctx(), &mut cx);
        });
        out.textures_delta.clear();
        assert!(matches!(acts.as_slice(), [Action::ClearSelection]));
    }
}
