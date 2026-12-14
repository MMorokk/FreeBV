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
use crate::guide_run_ui::RunState;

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
        self.current = Some((g, to));
        self.open = true;
        if let Some(t) = self.guides[g].steps[to].targets.first() {
            acts.push(Action::GoToTarget(t.clone()));
        }
    }

    fn start(&mut self, g: usize, acts: &mut Vec<Action>) {
        // Pick up an unfinished run of this guide on this board.
        let guide = &self.guides[g];
        let open = (self.runs.of(&guide.title, &self.board).into_iter())
            .find(|r| !r.finished)
            .map(|r| (r.id, r.next_open(guide.steps.len()).unwrap_or(0)));
        self.run = RunState::default();
        let first = match open {
            Some((id, step)) => {
                self.run.id = Some(id);
                step
            }
            None => 0,
        };
        self.current = Some((g, first));
        self.step(0, acts);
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
        self.board = board.unwrap_or_default().to_string();
        let mut open = true;
        let mut start: Option<usize> = None;
        let mut delta: Option<i32> = None;
        let mut back = false;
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
                        back = crate::guide_run_ui::results(
                            ui,
                            &self.guides[gi],
                            &mut self.runs,
                            &mut self.run,
                            &self.board,
                        );
                    }
                    Some((gi, si)) => {
                        let g = &self.guides[gi];
                        ui.horizontal(|ui| {
                            back = ui.small_button("All guides").clicked();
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
        if back {
            self.current = None;
            self.run = RunState::default();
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
        if let Some(p) = &self.runs_path {
            if let Err(e) = self.runs.save(p) {
                self.error = Some(format!("Could not save the results: {e}"));
            }
        }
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
