//! Answers with clickable names: every word in Claude's text that is
//! exactly a part or net on the open board becomes a link that selects it
//! and zooms to it. Only names the board really has are linked, so a name
//! Claude got wrong stays plain text.
//!
//! Also a little light formatting, since models write some Markdown
//! anyway: `**bold**`, `# headings` and numbered or bulleted lists.

use std::collections::HashMap;
use std::path::PathBuf;

use egui::{Label, RichText, Sense};

use super::marks::Target;
use crate::app::Action;
use crate::scene::Scene;
use crate::theme::Theme;

/// Part and net names of the open board, for finding links.
#[derive(Default)]
pub struct Names {
    map: HashMap<String, Target>,
    /// Which board the map is for: path, part and net counts.
    key: Option<(PathBuf, usize, usize)>,
}

impl Names {
    /// Rebuilds the map when the board changed.
    pub fn sync(&mut self, scene: Option<&Scene>) {
        let key = scene.map(|s| (s.path.clone(), s.board.parts.len(), s.board.nets.len()));
        if key == self.key {
            return;
        }
        self.key = key;
        self.map.clear();
        let Some(s) = scene else { return };
        let b = &s.board;
        for (i, n) in b.nets.iter().enumerate() {
            self.map
                .insert(n.name.clone(), Target::Net(freebv_core::NetId(i as u32)));
        }
        // A part wins over a net of the same name.
        for (i, p) in b.parts.iter().enumerate() {
            self.map
                .insert(p.name.clone(), Target::Part(freebv_core::PartId(i as u32)));
        }
        self.map.retain(|k, _| k.chars().count() >= 2);
    }

    pub fn get(&self, word: &str) -> Option<Target> {
        self.map.get(word).copied()
    }

    #[cfg(test)]
    pub fn from_pairs(pairs: &[(&str, Target)]) -> Names {
        Names {
            map: pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            key: None,
        }
    }
}

/// A run of text, or a link to a part or net.
#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    Text { text: String, bold: bool },
    Link { text: String, target: Target },
}

const OPENERS: &[char] = &['(', '"', '\'', '\u{201c}', '\u{2018}', '[', '`', '*'];
const CLOSERS: &[char] = &[
    '.', ',', ';', ':', '!', '?', ')', '"', '\'', '\u{201d}', '\u{2019}', ']', '`', '*',
];

fn push_text(out: &mut Vec<Seg>, s: &str, bold: bool) {
    if s.is_empty() {
        return;
    }
    if let Some(Seg::Text { text, bold: b }) = out.last_mut() {
        if *b == bold {
            text.push_str(s);
            return;
        }
    }
    out.push(Seg::Text {
        text: s.to_owned(),
        bold,
    });
}

/// The name inside `word`, allowing punctuation around it:
/// `(U7),` holds `U7`. Returns the byte range.
fn find_name(word: &str, names: &Names) -> Option<(usize, usize, Target)> {
    let pre: Vec<usize> = std::iter::once(0)
        .chain(
            word.char_indices()
                .take_while(|(_, c)| OPENERS.contains(c))
                .map(|(i, c)| i + c.len_utf8()),
        )
        .collect();
    let suf: Vec<usize> = std::iter::once(word.len())
        .chain(
            word.char_indices()
                .rev()
                .take_while(|(_, c)| CLOSERS.contains(c))
                .map(|(i, _)| i),
        )
        .collect();
    for &a in &pre {
        for &b in &suf {
            if a < b {
                if let Some(t) = names.get(&word[a..b]) {
                    return Some((a, b, t));
                }
            }
        }
    }
    None
}

/// Splits one line into text and links.
pub fn segments(line: &str, names: &Names) -> Vec<Seg> {
    let mut out = Vec::new();
    for (i, piece) in line.split("**").enumerate() {
        let bold = i % 2 == 1;
        let mut rest = piece;
        while !rest.is_empty() {
            let ws = rest.len() - rest.trim_start().len();
            push_text(&mut out, &rest[..ws], bold);
            rest = &rest[ws..];
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word = &rest[..end];
            match find_name(word, names) {
                Some((a, b, target)) => {
                    push_text(&mut out, &word[..a], bold);
                    out.push(Seg::Link {
                        text: word[a..b].to_owned(),
                        target,
                    });
                    push_text(&mut out, &word[b..], bold);
                }
                None => push_text(&mut out, word, bold),
            }
            rest = &rest[end..];
        }
    }
    out
}

/// A list marker at the start of a line: `1. `, `2) `, `- `, `* `.
fn list_marker(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    for m in ["- ", "* ", "\u{2022} "] {
        if let Some(rest) = t.strip_prefix(m) {
            return Some(("\u{2022}", rest));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let rest = &t[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return Some((&t[..digits + 1], &rest[2..]));
        }
    }
    None
}

/// What clicking a link does.
pub fn show_actions(t: Target, actions: &mut Vec<Action>) {
    match t {
        Target::Part(p) => {
            actions.push(Action::SelectPart {
                part: p,
                add: false,
            });
            actions.push(Action::ZoomPart(p));
        }
        Target::Net(n) => {
            actions.push(Action::SelectNet(n));
            actions.push(Action::ZoomNet(n));
        }
        Target::Pin(p) => {
            actions.push(Action::SelectPin(p));
            actions.push(Action::ZoomPin(p));
        }
    }
}

fn wrapped(
    ui: &mut egui::Ui,
    segs: &[Seg],
    actions: &mut Vec<Action>,
    color: Option<egui::Color32>,
) {
    let th = Theme::of(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for s in segs {
            match s {
                Seg::Text { text, bold } => {
                    let mut t = RichText::new(text);
                    if *bold {
                        t = t.strong();
                    }
                    if let Some(c) = color {
                        t = t.color(c);
                    }
                    ui.label(t);
                }
                Seg::Link { text, target } => {
                    let (c, what) = match target {
                        Target::Net(_) => (th.net, "net"),
                        _ => (th.part, "part"),
                    };
                    let r = ui
                        .add(
                            Label::new(RichText::new(text).color(c).underline())
                                .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!("Show {what} {text} on the board"));
                    if r.clicked() {
                        show_actions(*target, actions);
                    }
                }
            }
        }
    });
}

/// Draws `text` with links; `color` overrides the plain text colour.
pub fn rich(
    ui: &mut egui::Ui,
    text: &str,
    names: &Names,
    actions: &mut Vec<Action>,
    color: Option<egui::Color32>,
) {
    ui.spacing_mut().item_spacing.y = 3.0;
    for line in text.lines() {
        if line.trim().is_empty() {
            ui.add_space(4.0);
            continue;
        }
        let head = line.trim_start().trim_start_matches('#');
        if head.len() < line.trim_start().len() {
            let mut segs = segments(head.trim_start(), names);
            for s in &mut segs {
                if let Seg::Text { bold, .. } = s {
                    *bold = true;
                }
            }
            wrapped(ui, &segs, actions, color);
            continue;
        }
        match list_marker(line) {
            Some((marker, rest)) => {
                ui.horizontal_top(|ui| {
                    let w = ui.spacing().interact_size.y;
                    ui.add_sized([w, 0.0], Label::new(RichText::new(marker).weak()));
                    ui.vertical(|ui| wrapped(ui, &segments(rest, names), actions, color));
                });
            }
            None => wrapped(ui, &segments(line, names), actions, color),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{NetId, PartId};

    fn names() -> Names {
        Names::from_pairs(&[
            ("U7", Target::Part(PartId(0))),
            ("/EN_3V3", Target::Net(NetId(0))),
            ("Net-(R1-Pad2)", Target::Net(NetId(1))),
        ])
    }

    fn links(segs: &[Seg]) -> Vec<&str> {
        (segs.iter())
            .filter_map(|s| match s {
                Seg::Link { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn finds_real_names_with_punctuation_around() {
        let n = names();
        let s = segments("Check (U7), then /EN_3V3. U77 is not here.", &n);
        assert_eq!(links(&s), ["U7", "/EN_3V3"]);
        // The text reads the same once joined.
        let joined: String = (s.iter())
            .map(|x| match x {
                Seg::Text { text, .. } | Seg::Link { text, .. } => text.as_str(),
            })
            .collect();
        assert_eq!(joined, "Check (U7), then /EN_3V3. U77 is not here.");
        // Names with brackets in them match whole first.
        let s = segments("Probe Net-(R1-Pad2).", &n);
        assert_eq!(links(&s), ["Net-(R1-Pad2)"]);
        // Bold and links together.
        let s = segments("**U7** is the regulator", &n);
        assert_eq!(links(&s), ["U7"]);
        assert!(matches!(&s[1], Seg::Text { bold: false, .. }));
    }

    #[test]
    fn list_markers() {
        assert_eq!(list_marker("1. Measure"), Some(("1.", "Measure")));
        assert_eq!(list_marker("  - item"), Some(("\u{2022}", "item")));
        assert_eq!(list_marker("3.3 V is fine"), None);
        assert_eq!(list_marker("U7 is fine"), None);
    }
}
