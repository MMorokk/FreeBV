//! The Guides window: step-by-step diagnostic guides for the open board.
//! Each step can show a net, part or pin on the board; [ and ] move
//! between steps.

use std::path::PathBuf;

use egui::RichText;
use freebv_store::guides::{self, Guide};

use crate::app::Action;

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
        self.current = Some((g, 0));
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
        let mut open = true;
        let mut start: Option<usize> = None;
        let mut delta: Option<i32> = None;
        let mut back = false;
        let mut reload = false;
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
                    Some((gi, si)) => {
                        let g = &self.guides[gi];
                        ui.horizontal(|ui| {
                            back = ui.small_button("All guides").clicked();
                            ui.label(RichText::new(&g.title).strong());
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
        }
        if let Some(i) = start {
            self.start(i, acts);
        }
        if let Some(d) = delta {
            self.step(d, acts);
        }
        self.open = open;
    }
}
