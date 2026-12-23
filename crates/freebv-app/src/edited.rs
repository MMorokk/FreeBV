//! A text field for a stored value that is tidied on every change: a name
//! that gets trimmed, or a list kept as separate words.
//!
//! Showing the tidied value while the user types would eat the space or
//! comma they just typed, so the field shows the typed text as long as it
//! has the focus, and the stored value otherwise.

pub struct Edited {
    id: egui::Id,
    pub text: String,
}

impl Edited {
    /// The text for the field `id` (give the `TextEdit` the same id).
    pub fn start(ui: &egui::Ui, id: egui::Id, stored: &str) -> Edited {
        let typed = ui.data(|d| d.get_temp::<String>(id));
        Edited {
            id,
            text: typed.unwrap_or_else(|| stored.to_owned()),
        }
    }

    /// The new text, if it was changed.
    pub fn finish(self, ui: &egui::Ui, r: &egui::Response) -> Option<String> {
        // Asked first: both need egui's lock.
        let typing = r.has_focus();
        ui.data_mut(|d| {
            if typing {
                d.insert_temp(self.id, self.text.clone());
            } else {
                d.remove::<String>(self.id);
            }
        });
        r.changed().then_some(self.text)
    }
}

/// The words of a comma-separated list, without blanks.
pub fn split_list(text: &str) -> Vec<String> {
    (text.split(','))
        .map(|w| w.trim().to_owned())
        .filter(|w| !w.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Types into a name field whose stored value is trimmed on every
    /// change, as reading sets and the meter name are.
    #[test]
    fn names_can_have_spaces() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("name");
        let mut stored = "Old".to_string();
        let frame = |events: Vec<egui::Event>, focus: bool, stored: &mut String| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut shown = String::new();
            let mut out = ctx.run_ui(raw, |ui| {
                let mut e = Edited::start(ui, id, stored);
                let r = ui.add(egui::TextEdit::singleline(&mut e.text).id(id));
                if focus {
                    r.request_focus();
                } else {
                    r.surrender_focus();
                }
                shown.clone_from(&e.text);
                if let Some(t) = e.finish(ui, &r).filter(|t| !t.trim().is_empty()) {
                    *stored = t.trim().to_string();
                }
            });
            out.textures_delta.clear();
            shown
        };
        frame(vec![], true, &mut stored);
        frame(vec![], true, &mut stored);
        for _ in 0..3 {
            let back = egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            };
            frame(vec![back], true, &mut stored);
        }
        for c in "Good board".chars() {
            frame(vec![egui::Event::Text(c.to_string())], true, &mut stored);
        }
        assert_eq!(stored, "Good board");
        // Without the focus the field shows the stored name again.
        stored = "Synced".into();
        frame(vec![], false, &mut stored);
        frame(vec![], false, &mut stored);
        assert_eq!(frame(vec![], false, &mut stored), "Synced");
    }

    /// A comma has to be typed before the word after it.
    #[test]
    fn lists_can_be_typed() {
        assert_eq!(split_list(" m1, ,usb-c,"), ["m1", "usb-c"]);
        assert_eq!(split_list(""), Vec::<String>::new());
    }
}
