//! Back and Forward: the places the user jumped to (a search pick, a zoom
//! to a part or net, a name picked in the schematic, a pick from a list),
//! like a web browser's history. Panning and zooming by hand add nothing;
//! they are kept in the entry the user leaves.

use super::*;

/// The most places kept.
pub(super) const MAX_NAV: usize = 100;

/// One place: the view and what was selected.
#[derive(Debug, Clone)]
pub(super) struct Place {
    cam: Camera,
    butterfly: bool,
    sel: Selection,
}

#[derive(Debug, Default)]
pub(super) struct NavHistory {
    places: Vec<Place>,
    /// The entry shown now.
    index: usize,
    /// The place before a jump that is under way this frame.
    pending: Option<Place>,
}

impl NavHistory {
    pub fn clear(&mut self) {
        *self = NavHistory::default();
    }

    pub fn can_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_forward(&self) -> bool {
        self.index + 1 < self.places.len()
    }
}

impl FreeBv {
    fn place(&self) -> Place {
        Place {
            cam: self.cam,
            butterfly: self.butterfly,
            sel: self.sel.clone(),
        }
    }

    /// A jump starts: remember where the user was, once per frame.
    pub(super) fn nav_begin(&mut self) {
        if self.scene.is_some() && self.nav.pending.is_none() {
            self.nav.pending = Some(self.place());
        }
    }

    /// After the frame's actions: a jump that happened becomes a new entry,
    /// and the entries ahead of it are dropped.
    pub(super) fn nav_commit(&mut self) {
        let Some(before) = self.nav.pending.take() else {
            return;
        };
        let now = self.place();
        let nav = &mut self.nav;
        if nav.places.is_empty() {
            nav.places.push(before);
        } else {
            nav.places.truncate(nav.index + 1);
            nav.places[nav.index] = before;
        }
        nav.places.push(now);
        let excess = nav.places.len().saturating_sub(MAX_NAV);
        nav.places.drain(..excess);
        nav.index = nav.places.len() - 1;
    }

    /// Goes back (`-1`) or forward (`1`) one place.
    pub(super) fn nav_go(&mut self, d: i32) {
        self.nav.pending = None;
        let target = self.nav.index as i64 + d as i64;
        if target < 0 || target >= self.nav.places.len() as i64 {
            return;
        }
        // The place left keeps the view as the user left it.
        let here = self.place();
        self.nav.places[self.nav.index] = here;
        self.nav.index = target as usize;
        let p = self.nav.places[self.nav.index].clone();
        if self.butterfly != p.butterfly {
            self.butterfly = p.butterfly;
        }
        self.cam = p.cam;
        self.sel = p.sel;
        self.extra_parts.clear();
        self.zoom_ring = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_and_forward_is_dropped() {
        let mut app = FreeBv::default();
        // No board: nothing is recorded.
        app.nav_begin();
        app.nav_commit();
        assert!(!app.nav.can_back());
        app.scene = Some(crate::app::tests::tiny_scene());
        for i in 0..150 {
            app.nav_begin();
            app.cam.scale = i as f64 + 1.0;
            app.nav_commit();
        }
        assert_eq!(app.nav.places.len(), MAX_NAV);
        assert!(app.nav.can_back() && !app.nav.can_forward());
        app.nav_go(-1);
        app.nav_go(-1);
        assert_eq!(app.cam.scale, 148.0);
        assert!(app.nav.can_forward());
        // A new jump drops what was ahead.
        app.nav_begin();
        app.cam.scale = 1000.0;
        app.nav_commit();
        assert!(!app.nav.can_forward());
        app.nav_go(-1);
        assert_eq!(app.cam.scale, 148.0);
    }
}
