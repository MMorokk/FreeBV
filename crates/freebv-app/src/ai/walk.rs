//! Guided walkthroughs: Claude lays out a check as numbered steps (what
//! to measure, where, what a good reading looks like); the user goes
//! through them one at a time with the target shown on the board, marks
//! each as expected or not, and sends the results back to Claude.

use egui::{RichText, TextEdit};

use super::links::{self, Names};
use super::marks::{Marks, Target};
use super::AiHelp;
use crate::app::Action;
use crate::ext::PanelCtx;
use crate::scene::Scene;
use crate::theme::Theme;

/// Most steps in one walkthrough.
pub const MAX_STEPS: usize = freebv_ai::help::MAX_WALK_STEPS;

#[derive(Debug, Clone, PartialEq)]
pub struct WalkStep {
    pub text: String,
    /// What a good result looks like, e.g. "3.2 to 3.4 V".
    pub expect: Option<String>,
    pub target: Option<Target>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pending,
    AsExpected,
    NotAsExpected,
    Skipped,
}

impl Outcome {
    fn words(self) -> &'static str {
        match self {
            Outcome::Pending => "not done",
            Outcome::AsExpected => "as expected",
            Outcome::NotAsExpected => "NOT as expected",
            Outcome::Skipped => "skipped",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Walkthrough {
    pub title: String,
    pub steps: Vec<WalkStep>,
    pub at: usize,
    pub outcomes: Vec<Outcome>,
    /// What the user wrote for each step (a reading, a remark).
    pub notes: Vec<String>,
}

impl Walkthrough {
    pub fn new(title: String, steps: Vec<WalkStep>) -> Walkthrough {
        let n = steps.len();
        Walkthrough {
            title,
            steps,
            at: 0,
            outcomes: vec![Outcome::Pending; n],
            notes: vec![String::new(); n],
        }
    }

    /// Marks the current step's target and points the view at it.
    pub fn show(&self, marks: &mut Marks, actions: &mut Vec<Action>) {
        let target = self.steps.get(self.at).and_then(|s| s.target);
        marks.step = target.map(|t| (self.at + 1, t));
        match target {
            Some(Target::Part(p)) => {
                actions.push(Action::SelectPart {
                    part: p,
                    add: false,
                });
                actions.push(Action::ZoomPart(p));
            }
            Some(Target::Net(n)) => {
                actions.push(Action::SelectNet(n));
                actions.push(Action::ZoomNet(n));
            }
            Some(Target::Pin(p)) => {
                actions.push(Action::SelectPin(p));
                actions.push(Action::ZoomPin(p));
            }
            None => {}
        }
    }

    /// Records the current step and moves on; `true` when it moved.
    pub fn record(&mut self, o: Outcome) -> bool {
        self.outcomes[self.at] = o;
        if self.at + 1 < self.steps.len() {
            self.at += 1;
            true
        } else {
            false
        }
    }

    pub fn finished(&self) -> bool {
        self.outcomes.iter().all(|o| *o != Outcome::Pending)
    }

    /// The results as a message to Claude.
    pub fn report(&self, scene: Option<&Scene>) -> String {
        let mut s = format!(
            "Results of the walkthrough \u{201c}{}\u{201d}:\n",
            self.title
        );
        for (i, step) in self.steps.iter().enumerate() {
            let target = match (step.target, scene) {
                (Some(t), Some(sc)) => format!(" [{}]", t.name(sc)),
                _ => String::new(),
            };
            s.push_str(&format!(
                "{}. {}{target}: {}",
                i + 1,
                step.text,
                self.outcomes[i].words()
            ));
            let note = self.notes[i].trim();
            if !note.is_empty() {
                s.push_str(&format!(" (I noted: {note})"));
            }
            s.push('\n');
        }
        s.push_str("What next?");
        s
    }
}

impl AiHelp {
    /// The walkthrough card, above the question box.
    pub(super) fn walk_card(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>, names: &Names) {
        let Some(w) = &mut self.walk else { return };
        let th = Theme::of(ui);
        let mut close = false;
        let mut send = false;
        let mut moved = false;
        egui::Frame::group(ui.style())
            .fill(ui.visuals().faint_bg_color)
            .stroke(egui::Stroke::new(1.0, th.accent.gamma_multiply(0.6)))
            .corner_radius(8.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&w.title).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("End")
                            .on_hover_text("Close the walkthrough")
                            .clicked()
                        {
                            close = true;
                        }
                        ui.label(
                            RichText::new(format!("Step {} of {}", w.at + 1, w.steps.len()))
                                .small()
                                .weak(),
                        );
                    });
                });
                // One dot per step: done, failed, skipped, current, to do.
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for (i, o) in w.outcomes.iter().enumerate() {
                        let c = match o {
                            Outcome::AsExpected => th.ok,
                            Outcome::NotAsExpected => th.danger,
                            Outcome::Skipped => ui.visuals().weak_text_color(),
                            Outcome::Pending if i == w.at => th.accent,
                            Outcome::Pending => ui.visuals().widgets.inactive.weak_bg_fill,
                        };
                        let (r, resp) =
                            ui.allocate_exact_size(egui::vec2(14.0, 6.0), egui::Sense::click());
                        ui.painter().rect_filled(r, 3.0, c);
                        if i == w.at {
                            ui.painter().rect_stroke(
                                r.expand(1.5),
                                4.0,
                                egui::Stroke::new(1.0, th.accent),
                                egui::StrokeKind::Outside,
                            );
                        }
                        if resp.on_hover_text(format!("Step {}", i + 1)).clicked() {
                            w.at = i;
                            moved = true;
                        }
                    }
                });
                ui.add_space(2.0);
                let step = w.steps[w.at].clone();
                links::rich(ui, &step.text, names, cx.actions, None);
                if let Some(e) = &step.expect {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Expected:").small().color(th.expected));
                        ui.label(RichText::new(e).color(th.expected));
                    });
                }
                ui.add(
                    TextEdit::singleline(&mut w.notes[w.at])
                        .hint_text("What you measured (optional)")
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(w.at > 0, egui::Button::new("Back"))
                        .clicked()
                    {
                        w.at -= 1;
                        moved = true;
                    }
                    if step.target.is_some()
                        && ui
                            .button("Show")
                            .on_hover_text("Show this step on the board")
                            .clicked()
                    {
                        moved = true;
                    }
                    let ok = egui::Button::new(RichText::new("As expected").color(th.ok));
                    if ui.add(ok).clicked() {
                        moved |= w.record(Outcome::AsExpected);
                    }
                    let bad = egui::Button::new(RichText::new("Not as expected").color(th.danger));
                    if ui.add(bad).clicked() {
                        moved |= w.record(Outcome::NotAsExpected);
                    }
                    if ui.button("Skip").clicked() {
                        moved |= w.record(Outcome::Skipped);
                    }
                });
                // Screenshots press a button this way.
                #[cfg(test)]
                if let Some((o, note)) = super::demo::take_press() {
                    w.notes[w.at] = note;
                    moved |= w.record(o);
                }
                let done = w
                    .outcomes
                    .iter()
                    .filter(|o| **o != Outcome::Pending)
                    .count();
                if done > 0 {
                    ui.horizontal(|ui| {
                        let label = if w.finished() {
                            "Send results to Claude"
                        } else {
                            "Send results so far"
                        };
                        let b = egui::Button::new(RichText::new(label).strong());
                        if ui
                            .add_enabled(self.pending.is_none() && !self.photos.loading(), b)
                            .clicked()
                        {
                            send = true;
                        }
                    });
                }
            });
        if moved {
            if let Some(w) = &self.walk {
                w.show(&mut self.marks.borrow_mut(), cx.actions);
            }
        }
        if send {
            // A question being typed waits in the box.
            let draft = std::mem::take(&mut self.input);
            if let Some(w) = &self.walk {
                self.input = w.report(cx.scene);
            }
            self.walk = None;
            self.marks.borrow_mut().step = None;
            self.ask(ui.ctx());
            self.input = draft;
        } else if close {
            self.walk = None;
            self.marks.borrow_mut().step = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk() -> Walkthrough {
        let step = |t: &str| WalkStep {
            text: t.into(),
            expect: Some("about 3.3 V".into()),
            target: None,
        };
        Walkthrough::new(
            "No 3.3 V".into(),
            vec![step("Measure A"), step("Measure B")],
        )
    }

    #[test]
    fn steps_record_and_report() {
        let mut w = walk();
        assert!(!w.finished());
        w.notes[0] = "0.2 V".into();
        assert!(w.record(Outcome::NotAsExpected));
        assert_eq!(w.at, 1);
        // The last step stays put.
        assert!(!w.record(Outcome::Skipped));
        assert_eq!(w.at, 1);
        assert!(w.finished());
        let r = w.report(None);
        assert!(
            r.contains("1. Measure A: NOT as expected (I noted: 0.2 V)"),
            "{r}"
        );
        assert!(r.contains("2. Measure B: skipped"), "{r}");
    }
}
