//! Guided repair in the Guides window: the expected value of a step, a
//! box for the reading, Pass / Fail / Skip, and the results of a run.

use egui::{Key, RichText};
use freebv_store::guides::{Guide, Step};
use freebv_store::parse_reading;
use freebv_store::runs::{Outcome, Reading, Runs, StepResult};

use crate::theme::Theme;

/// The run being recorded and what is typed for the current step.
#[derive(Debug, Default)]
pub struct RunState {
    pub id: Option<u64>,
    pub reading: String,
    pub note: String,
    /// Show the results instead of the step.
    pub results: bool,
    /// Why the typed reading was not used.
    pub problem: Option<String>,
}

impl RunState {
    pub fn clear_inputs(&mut self) {
        self.reading.clear();
        self.note.clear();
        self.problem = None;
    }
}

/// A result about to be saved for the current step.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub outcome: Outcome,
    pub value: Option<Reading>,
    pub note: String,
}

impl Record {
    pub fn into_result(self, step: usize, title: String) -> StepResult {
        StepResult {
            step,
            title,
            outcome: self.outcome,
            value: self.value,
            note: self.note.trim().to_string(),
            at: freebv_store::now(),
        }
    }
}

/// Reads the typed value for `step`. An empty box is no reading. With an
/// expected value the reading must fit its quantity; without one it needs
/// a unit (or it could be anything).
pub fn typed_reading(step: &Step, text: &str) -> Result<Option<Reading>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let Some((value, hint)) = parse_reading(text) else {
        return Err(format!(
            "\"{}\" is not a reading, e.g. 0.45 or 3.3 V",
            text.trim()
        ));
    };
    let quantity = match (&step.expect, hint) {
        (Some(e), h) if e.quantity.accepts(h) => e.quantity,
        (Some(e), _) => {
            return Err(format!(
                "This step expects a {} reading",
                e.quantity.label().to_lowercase()
            ))
        }
        (None, Some(h)) => h,
        (None, None) => return Err("Add a unit, e.g. 3.3 V or 1k ohm".into()),
    };
    Ok(Some(Reading::new(quantity, value)))
}

/// Pass or fail from a reading and the step's expected value.
pub fn judge(step: &Step, reading: Option<Reading>) -> Option<Outcome> {
    let (e, r) = (step.expect.as_ref()?, reading?);
    Some(if e.accepts(r.si()) {
        Outcome::Pass
    } else {
        Outcome::Fail
    })
}

fn outcome_text(ui: &egui::Ui, outcome: Outcome) -> RichText {
    let th = Theme::of(ui);
    let colour = match outcome {
        Outcome::Pass => th.ok,
        Outcome::Fail => th.danger,
        Outcome::Skip => ui.visuals().weak_text_color(),
    };
    RichText::new(outcome.label()).color(colour).strong()
}

/// The expected value, the reading box and Pass / Fail / Skip for the
/// current step. Returns a result to save when one was chosen.
pub fn step_controls(
    ui: &mut egui::Ui,
    step: &Step,
    result: Option<&StepResult>,
    state: &mut RunState,
) -> Option<Record> {
    if let Some(e) = &step.expect {
        ui.label(
            RichText::new(format!("Expected  {}", e.describe())).color(Theme::of(ui).expected),
        );
    }
    if let Some(r) = result {
        ui.horizontal(|ui| {
            ui.label("Recorded:");
            ui.label(outcome_text(ui, r.outcome));
            if let Some(v) = &r.value {
                ui.label(v.text());
            }
            if !r.note.is_empty() {
                ui.label(RichText::new(&r.note).weak());
            }
        });
    }
    let mut chosen = None;
    let hint = step
        .expect
        .as_ref()
        .map_or("reading, e.g. 3.3 V", |e| e.quantity.hint());
    ui.horizontal(|ui| {
        let edit = ui.add(
            egui::TextEdit::singleline(&mut state.reading)
                .hint_text(hint)
                .desired_width(110.0),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add(
            egui::TextEdit::singleline(&mut state.note)
                .hint_text("note")
                .desired_width(140.0),
        );
        let can_check = step.expect.is_some() && !state.reading.trim().is_empty();
        if ui
            .add_enabled(can_check, egui::Button::new("Check"))
            .on_hover_text("Pass or fail the step from the reading")
            .clicked()
            || (enter && can_check)
        {
            chosen = Some(None);
        }
    });
    ui.horizontal(|ui| {
        for outcome in [Outcome::Pass, Outcome::Fail, Outcome::Skip] {
            if ui.button(outcome_text(ui, outcome)).clicked() {
                chosen = Some(Some(outcome));
            }
        }
    });
    if let Some(p) = &state.problem {
        ui.colored_label(ui.visuals().error_fg_color, p);
    }
    let chosen = chosen?;
    let value = match typed_reading(step, &state.reading) {
        Ok(v) => v,
        // Skipping needs no reading; a bad one is simply left out.
        Err(_) if chosen == Some(Outcome::Skip) => None,
        Err(e) => {
            state.problem = Some(e);
            return None;
        }
    };
    let outcome = chosen.or_else(|| judge(step, value))?;
    Some(Record {
        outcome,
        value,
        note: state.note.clone(),
    })
}

/// What a button in the results view asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultsAct {
    /// To the list of guides.
    Back,
    StartAgain,
    Delete(u64),
}

/// The results of the current run, with buttons to copy them or start
/// again.
pub fn results(
    ui: &mut egui::Ui,
    guide: &Guide,
    runs: &Runs,
    state: &mut RunState,
    board: &str,
) -> Option<ResultsAct> {
    let mut act = None;
    ui.horizontal(|ui| {
        if ui.small_button("All guides").clicked() {
            act = Some(ResultsAct::Back);
        }
        ui.label(RichText::new(&guide.title).strong());
        if ui.small_button("Steps").clicked() {
            state.results = false;
        }
    });
    ui.separator();
    let past: Vec<(u64, String)> = (runs.of(&guide.title, board).into_iter())
        .map(|r| {
            let (p, f, s) = r.counts();
            let when = crate::jobs_ui::date(r.started);
            (r.id, format!("{when}: {p} passed, {f} failed, {s} skipped"))
        })
        .collect();
    if past.is_empty() {
        ui.label(RichText::new("No results yet for this board.").weak());
        return act;
    }
    let id = state
        .id
        .filter(|id| past.iter().any(|(p, _)| p == id))
        .unwrap_or(past[0].0);
    if past.len() > 1 {
        let current = past.iter().find(|(p, _)| *p == id).map(|(_, t)| t.clone());
        egui::ComboBox::from_id_salt("guide-run")
            .selected_text(current.unwrap_or_default())
            .show_ui(ui, |ui| {
                for (p, text) in &past {
                    if ui.selectable_label(*p == id, text).clicked() {
                        state.id = Some(*p);
                    }
                }
            });
    }
    let Some(run) = runs.get(id) else {
        return act;
    };
    egui::ScrollArea::vertical()
        .max_height(280.0)
        .show(ui, |ui| {
            egui::Grid::new("guide-results")
                .num_columns(3)
                .striped(true)
                .show(ui, |ui| {
                    for (i, step) in guide.steps.iter().enumerate() {
                        ui.label(format!("{}. {}", i + 1, step.title));
                        match run.result(i) {
                            Some(r) => {
                                ui.label(outcome_text(ui, r.outcome));
                                let mut detail = r.value.map(|v| v.text()).unwrap_or_default();
                                if !r.note.is_empty() {
                                    detail = format!("{detail}  {}", r.note).trim().to_string();
                                }
                                ui.label(detail);
                            }
                            None => {
                                ui.label(RichText::new("not done").weak());
                                ui.label("");
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    ui.separator();
    let report = run.report();
    ui.horizontal(|ui| {
        if ui
            .button("Copy report")
            .on_hover_text("For a repair job's notes or a message")
            .clicked()
        {
            ui.ctx().copy_text(report);
        }
        if ui.button("Start again").clicked() {
            act = Some(ResultsAct::StartAgain);
        }
        if ui.button("Delete these results").clicked() {
            act = Some(ResultsAct::Delete(id));
        }
    });
    act
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_store::guides::Expect;
    use freebv_store::Quantity;

    fn step(expect: Option<&str>) -> Step {
        Step {
            expect: expect.and_then(Expect::parse),
            ..Step::default()
        }
    }

    #[test]
    fn readings_are_judged_against_the_step() {
        let diode = step(Some("diode 0.3..0.6 V"));
        let r = typed_reading(&diode, "452m").unwrap().unwrap();
        assert_eq!(r.quantity, Quantity::Diode);
        assert_eq!(judge(&diode, Some(r)), Some(Outcome::Pass));
        let low = typed_reading(&diode, "0.05").unwrap();
        assert_eq!(judge(&diode, low), Some(Outcome::Fail));
        let ol = typed_reading(&diode, "OL").unwrap();
        assert_eq!(judge(&diode, ol), Some(Outcome::Fail));
        assert!(typed_reading(&diode, "10k ohm").is_err());
        assert!(typed_reading(&diode, "abc").is_err());
        assert_eq!(typed_reading(&diode, "  ").unwrap(), None);

        let free = step(None);
        assert!(typed_reading(&free, "3.3").is_err(), "no unit, no quantity");
        let v = typed_reading(&free, "3.3 V").unwrap().unwrap();
        assert_eq!(v.quantity, Quantity::Voltage);
        assert_eq!(judge(&free, Some(v)), None, "no expected value");
    }
}
