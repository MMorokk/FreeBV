//! The Guides window: step-by-step diagnostic guides for the open board.
//! Each step can show a net, part or pin on the board; [ and ] move
//! between steps. Following a guide records a run: pass, fail or skip
//! for every step, from a typed reading checked against the step's
//! `expect:` value or by hand (see `guide_run_ui`).

use std::path::PathBuf;

use egui::RichText;
use freebv_store::guides::{self, Guide};
use freebv_store::runs::Runs;

use crate::app::Action;
use crate::guide_run_ui::{ResultsAct, RunState};

#[derive(Default)]
pub struct GuidesUi {
    pub open: bool,
    /// The guides folder; `None` when there is no data folder.
    pub dir: Option<PathBuf>,
    pub guides: Vec<Guide>,
    loaded: bool,
    show_all: bool,
    /// The guide being followed and its step.
    pub current: Option<(usize, usize)>,
    pub error: Option<String>,
    /// Where runs are saved; `None` when there is no data folder.
    pub runs_path: Option<PathBuf>,
    pub runs: Runs,
    /// The run being recorded and the step entry boxes.
    pub run: RunState,
    /// The open board's file name, for runs.
    pub board: String,
}

impl GuidesUi {
    pub fn show(&mut self) {
        self.open = true;
        if !self.loaded {
            self.reload();
        }
    }

    /// Reads the folder again. An empty or missing folder gets the example
    /// guide, so the format is easy to copy.
    pub fn reload(&mut self) {
        self.loaded = true;
        self.error = None;
        let Some(dir) = &self.dir else { return };
        let empty = std::fs::read_dir(dir).map_or(true, |mut d| d.next().is_none());
        if empty {
            let made = std::fs::create_dir_all(dir)
                .and_then(|_| std::fs::write(dir.join("example.txt"), guides::EXAMPLE));
            if let Err(e) = made {
                self.error = Some(format!("Could not create {}: {e}", dir.display()));
            }
        }
        self.guides = guides::load_dir(dir);
        self.current = self.current.filter(|&(g, _)| g < self.guides.len());
        if let Some(p) = &self.runs_path {
            self.runs = Runs::load(p);
        }
    }

    /// Moves `delta` steps in the current guide and shows the new step's
    /// first target on the board.
    pub fn step(&mut self, delta: i32, acts: &mut Vec<Action>) {
        let Some((g, s)) = self.current else { return };
        let n = self.guides[g].steps.len();
        if n == 0 {
            return;
        }
        let to = (s as i64 + delta as i64).clamp(0, n as i64 - 1) as usize;
        if to != s {
            // What was typed belongs to the step it was typed for.
            self.run.clear_inputs();
        }
        self.current = Some((g, to));
        self.open = true;
        if let Some(t) = self.guides[g].steps[to].targets.first() {
            acts.push(Action::GoToTarget(t.clone()));
        }
    }

    fn start(&mut self, g: usize, acts: &mut Vec<Action>) {
        self.run = self.open_run(g);
        let first = (self.run.id)
            .and_then(|id| self.runs.get(id)?.next_open(self.guides[g].steps.len()))
            .unwrap_or(0);
        self.current = Some((g, first));
        self.step(0, acts);
    }

    /// The unfinished run of a guide on this board, to pick up again, or
    /// a fresh state.
    fn open_run(&self, g: usize) -> RunState {
        RunState {
            id: (self.runs.of(&self.guides[g].title, &self.board).into_iter())
                .find(|r| !r.finished)
                .map(|r| r.id),
            ..RunState::default()
        }
    }

    /// Results are kept per board: with another board open, the guide's
    /// results go into that board's own run.
    fn set_board(&mut self, board: &str) {
        if self.board == board {
            return;
        }
        self.board = board.to_string();
        if let Some((g, _)) = self.current {
            self.run = self.open_run(g);
        }
    }

    fn save_runs(&mut self) {
        if let Some(p) = &self.runs_path {
            if let Err(e) = self.runs.save(p) {
                self.error = Some(format!("Could not save the results: {e}"));
            }
        }
    }

    /// Does what a button under the results asked for.
    fn results_action(&mut self, act: ResultsAct, acts: &mut Vec<Action>) {
        match act {
            ResultsAct::Back => {
                self.current = None;
                self.run = RunState::default();
            }
            ResultsAct::StartAgain => {
                self.run = RunState::default();
                if let Some((_, step)) = &mut self.current {
                    *step = 0;
                }
                self.step(0, acts);
            }
            ResultsAct::Delete(id) => {
                self.runs.remove(id);
                self.run.id = None;
                self.save_runs();
            }
        }
    }

    pub fn window(
        &mut self,
        ctx: &egui::Context,
        headless: bool,
        board: Option<&str>,
        acts: &mut Vec<Action>,
    ) {
        if !self.open {
            return;
        }
        self.set_board(board.unwrap_or_default());
        let mut open = true;
        let mut start: Option<usize> = None;
        let mut delta: Option<i32> = None;
        let mut act = None;
        let mut reload = false;
        let mut record = None;
        egui::Window::new("Guides")
            .open(&mut open)
            .default_width(420.0)
            .default_height(420.0)
            .show(ctx, |ui| {
                if let Some(e) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                match self.current {
                    None => {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.show_all, "Guides for other boards too");
                            reload = ui.small_button("Reload").clicked();
                            if let Some(d) = self.dir.as_ref().filter(|_| !headless) {
                                if ui.small_button("Open folder").clicked() {
                                    let _ = crate::app::open_in_file_manager(d);
                                }
                            }
                        });
                        ui.separator();
                        let mut any = false;
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for (i, g) in self.guides.iter().enumerate() {
                                let fits = board.is_none_or(|b| g.fits(b));
                                if !fits && !self.show_all {
                                    continue;
                                }
                                any = true;
                                let text = format!("{}  ({} steps)", g.title, g.steps.len());
                                let text = if fits {
                                    RichText::new(text)
                                } else {
                                    RichText::new(text).weak()
                                };
                                if ui
                                    .selectable_label(false, text)
                                    .on_hover_text(g.path.display().to_string())
                                    .clicked()
                                {
                                    start = Some(i);
                                }
                            }
                        });
                        if !any {
                            ui.label(RichText::new("No guides for this board.").weak());
                        }
                        ui.label(
                            RichText::new(
                                "A guide is a text file in the guides folder: a # title, then a ## heading per step, with net:, part:, pin: and link: lines.",
                            )
                            .small()
                            .weak(),
                        );
                    }
                    Some((gi, _)) if self.run.results => {
                        act = crate::guide_run_ui::results(
                            ui,
                            &self.guides[gi],
                            &self.runs,
                            &mut self.run,
                            &self.board,
                        );
                    }
                    Some((gi, si)) => {
                        let g = &self.guides[gi];
                        ui.horizontal(|ui| {
                            if ui.small_button("All guides").clicked() {
                                act = Some(ResultsAct::Back);
                            }
                            ui.label(RichText::new(&g.title).strong());
                            if ui.small_button("Results").clicked() {
                                self.run.results = true;
                            }
                        });
                        if si == 0 && !g.intro.is_empty() {
                            ui.label(&g.intro);
                        }
                        ui.separator();
                        let Some(step) = g.steps.get(si) else {
                            ui.label(RichText::new("This guide has no steps.").weak());
                            return;
                        };
                        ui.label(
                            RichText::new(format!("Step {} of {}", si + 1, g.steps.len()))
                                .small()
                                .weak(),
                        );
                        ui.heading(&step.title);
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                if !step.text.is_empty() {
                                    ui.label(&step.text);
                                }
                                if !step.targets.is_empty() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label("Show:");
                                        for t in &step.targets {
                                            if ui.small_button(t.label()).clicked() {
                                                acts.push(Action::GoToTarget(t.clone()));
                                            }
                                        }
                                    });
                                }
                                for l in &step.links {
                                    ui.hyperlink(l);
                                }
                            });
                        ui.separator();
                        let run = (self.run.id).and_then(|id| self.runs.get(id));
                        let result = run.and_then(|r| r.result(si)).cloned();
                        if let Some(outcome) = crate::guide_run_ui::step_controls(
                            ui,
                            step,
                            result.as_ref(),
                            &mut self.run,
                        ) {
                            record = Some(outcome);
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(si > 0, egui::Button::new("Previous  ["))
                                .clicked()
                            {
                                delta = Some(-1);
                            }
                            if ui
                                .add_enabled(si + 1 < g.steps.len(), egui::Button::new("Next  ]"))
                                .clicked()
                            {
                                delta = Some(1);
                            }
                        });
                    }
                }
            });
        if reload {
            self.reload();
        }
        if let Some(a) = act {
            self.results_action(a, acts);
        }
        if let Some(rec) = record {
            self.record(rec, acts);
        }
        if let Some(i) = start {
            self.start(i, acts);
        }
        if let Some(d) = delta {
            self.step(d, acts);
        }
        self.open = open;
    }

    /// Saves a step result in the current run (starting one if needed) and
    /// moves to the next step without a result, or to the results when
    /// every step has one.
    pub fn record(&mut self, rec: crate::guide_run_ui::Record, acts: &mut Vec<Action>) {
        let Some((gi, si)) = self.current else { return };
        let g = &self.guides[gi];
        let id = match self.run.id.filter(|&id| self.runs.get(id).is_some()) {
            Some(id) => id,
            None => self.runs.start(&g.title, &self.board, None),
        };
        self.run.id = Some(id);
        let steps = g.steps.len();
        let title = g.steps.get(si).map(|s| s.title.clone()).unwrap_or_default();
        let run = self.runs.get_mut(id).expect("just made");
        run.record(rec.into_result(si, title));
        let next = run.next_open(steps);
        run.finished = next.is_none();
        self.run.clear_inputs();
        self.save_runs();
        match next {
            None => self.run.results = true,
            Some(n) => {
                // The next open step after this one, else the first one.
                let after = (si + 1..steps)
                    .find(|&s| self.runs.get(id).is_some_and(|r| r.result(s).is_none()))
                    .unwrap_or(n);
                self.step(after as i32 - si as i32, acts);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guide_run_ui::Record;
    use freebv_store::runs::Outcome;

    fn ui(name: &str) -> GuidesUi {
        let dir = std::env::temp_dir().join(format!("freebv-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = Guide::parse("# Rails\n## A\n## B\n## C\n").unwrap();
        GuidesUi {
            guides: vec![g],
            loaded: true,
            runs_path: Some(dir.join("runs.json")),
            board: "one.brd".into(),
            ..GuidesUi::default()
        }
    }

    fn pass() -> Record {
        Record {
            outcome: Outcome::Pass,
            value: None,
            note: String::new(),
        }
    }

    fn saved(g: &GuidesUi) -> Runs {
        Runs::load(g.runs_path.as_ref().unwrap())
    }

    #[test]
    fn deleted_results_stay_deleted() {
        let (mut g, mut acts) = (ui("delete"), Vec::new());
        g.start(0, &mut acts);
        g.record(pass(), &mut acts);
        let id = g.run.id.unwrap();
        assert_eq!(saved(&g).runs.len(), 1);
        g.results_action(ResultsAct::Delete(id), &mut acts);
        assert!(saved(&g).runs.is_empty());
    }

    #[test]
    fn starting_again_goes_to_the_first_step() {
        let (mut g, mut acts) = (ui("again"), Vec::new());
        g.start(0, &mut acts);
        for _ in 0..3 {
            g.record(pass(), &mut acts);
        }
        assert!(g.run.results);
        g.results_action(ResultsAct::StartAgain, &mut acts);
        assert_eq!(g.current, Some((0, 0)));
        assert!(!g.run.results);
        g.record(pass(), &mut acts);
        assert_eq!(saved(&g).runs.len(), 2);
    }

    #[test]
    fn a_typed_reading_stays_with_its_step() {
        let (mut g, mut acts) = (ui("typed"), Vec::new());
        g.start(0, &mut acts);
        g.run.reading = "3.3 V".into();
        g.run.note = "hot".into();
        g.step(1, &mut acts);
        assert_eq!((g.run.reading.as_str(), g.run.note.as_str()), ("", ""));
        // Already at the end: nothing moved, nothing is lost.
        g.step(1, &mut acts);
        g.run.reading = "1 V".into();
        g.step(1, &mut acts);
        assert_eq!(g.run.reading, "1 V");
    }

    #[test]
    fn another_board_gets_its_own_results() {
        let (mut g, mut acts) = (ui("boards"), Vec::new());
        g.start(0, &mut acts);
        g.record(pass(), &mut acts);
        let first = g.run.id;
        g.set_board("two.brd");
        g.record(pass(), &mut acts);
        let runs = saved(&g);
        assert_eq!(runs.of("Rails", "one.brd")[0].results.len(), 1);
        assert_eq!(runs.of("Rails", "two.brd")[0].results.len(), 1);
        // Back on the first board its run goes on.
        g.set_board("one.brd");
        assert_eq!(g.run.id, first);
    }
}
