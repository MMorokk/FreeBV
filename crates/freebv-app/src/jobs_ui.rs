//! The Repair jobs window: a list of jobs on the left, the chosen job's
//! details on the right. Every edit is saved straight away.

use std::path::{Path, PathBuf};

use egui::RichText;
use freebv_store::jobs::{JobStatus, Jobs};

use crate::app::Action;

#[derive(Default)]
pub struct JobsUi {
    pub open: bool,
    pub jobs: Jobs,
    /// Where jobs are saved; `None` keeps them for this session only.
    pub path: Option<PathBuf>,
    loaded: bool,
    pub selected: Option<u64>,
    query: String,
    show_closed: bool,
    pub error: Option<String>,
}

impl JobsUi {
    pub fn show(&mut self) {
        self.open = true;
        self.ensure_loaded();
    }

    /// Reads the saved jobs, once.
    pub fn ensure_loaded(&mut self) {
        if !self.loaded {
            if let Some(p) = &self.path {
                self.jobs = Jobs::load(p);
            }
            self.loaded = true;
        }
    }

    fn save(&mut self) {
        if let Some(p) = &self.path {
            self.error = self
                .jobs
                .save(p)
                .err()
                .map(|e| format!("Could not save jobs: {e}"));
        }
    }

    /// Starts a job for `board` and selects it.
    pub fn new_job(&mut self, board: Option<&Path>, technician: &str, email: &str) -> u64 {
        self.ensure_loaded();
        let title = board
            .and_then(|b| b.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "New job".into());
        let id = self.jobs.add(&title, board, technician, email);
        self.selected = Some(id);
        self.save();
        id
    }

    pub fn window(
        &mut self,
        ctx: &egui::Context,
        board: Option<&Path>,
        technician: &str,
        email: &str,
        acts: &mut Vec<Action>,
    ) {
        if !self.open {
            return;
        }
        let mut open = true;
        let mut changed = false;
        let mut new = false;
        let mut delete: Option<u64> = None;
        egui::Window::new("Repair jobs")
            .open(&mut open)
            .default_width(720.0)
            .default_height(460.0)
            .show(ctx, |ui| {
                egui::Panel::left("jobs-list")
                    .resizable(true)
                    .default_size(240.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            new = ui
                                .button("New job")
                                .on_hover_text("A job for the open board")
                                .clicked();
                            ui.checkbox(&mut self.show_closed, "Closed too");
                        });
                        ui.add(
                            egui::TextEdit::singleline(&mut self.query)
                                .hint_text("Search jobs")
                                .desired_width(f32::INFINITY),
                        );
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            let list = self.jobs.search(&self.query, self.show_closed);
                            if list.is_empty() {
                                ui.label(RichText::new("No jobs").weak());
                            }
                            for j in list {
                                let sel = self.selected == Some(j.id);
                                let title = if j.title.is_empty() {
                                    "(untitled)"
                                } else {
                                    &j.title
                                };
                                let text = RichText::new(format!("#{}  {title}", j.id));
                                let text = if j.status.is_closed() {
                                    text.weak()
                                } else {
                                    text
                                };
                                if ui
                                    .selectable_label(sel, text)
                                    .on_hover_text(j.status.label())
                                    .clicked()
                                {
                                    self.selected = Some(j.id);
                                }
                            }
                        });
                    });
                let Some(id) = self.selected else {
                    ui.label("Pick a job, or start one with New job.");
                    return;
                };
                let Some(job) = self.jobs.get_mut(id) else {
                    ui.label("Pick a job, or start one with New job.");
                    return;
                };
                egui::ScrollArea::vertical().show(ui, |ui| {
                    egui::Grid::new("job").num_columns(2).show(ui, |ui| {
                        ui.label("Job");
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut job.title)
                                    .desired_width(f32::INFINITY),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("Status");
                        egui::ComboBox::from_id_salt("job-status")
                            .selected_text(job.status.label())
                            .show_ui(ui, |ui| {
                                for s in JobStatus::ALL {
                                    changed |= ui
                                        .selectable_value(&mut job.status, s, s.label())
                                        .changed();
                                }
                            });
                        ui.end_row();
                        ui.label("Technician");
                        changed |= ui.text_edit_singleline(&mut job.technician).changed();
                        ui.end_row();
                        ui.label("Email");
                        changed |= ui.text_edit_singleline(&mut job.email).changed();
                        ui.end_row();
                        ui.label("Board");
                        ui.horizontal(|ui| {
                            match &job.board {
                                Some(b) => {
                                    let name = b
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    if ui
                                        .link(name)
                                        .on_hover_text(format!("Open {}", b.display()))
                                        .clicked()
                                    {
                                        acts.push(Action::Open(b.clone()));
                                    }
                                }
                                None => {
                                    ui.label(RichText::new("none").weak());
                                }
                            }
                            if let Some(b) = board.filter(|b| job.board.as_deref() != Some(*b)) {
                                if ui.small_button("Use open board").clicked() {
                                    job.board = Some(b.to_path_buf());
                                    changed = true;
                                }
                            }
                        });
                        ui.end_row();
                    });
                    ui.label(RichText::new("Complaint").strong());
                    changed |= ui
                        .add(
                            egui::TextEdit::multiline(&mut job.complaint)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .hint_text("What the customer reported"),
                        )
                        .changed();
                    ui.label(RichText::new("Notes").strong());
                    changed |= ui
                        .add(
                            egui::TextEdit::multiline(&mut job.notes)
                                .desired_rows(6)
                                .desired_width(f32::INFINITY)
                                .hint_text("Measurements, parts replaced, next steps"),
                        )
                        .changed();
                    ui.horizontal(|ui| {
                        let created = job.created;
                        ui.label(
                            RichText::new(format!("Started {}", date(created)))
                                .small()
                                .weak(),
                        );
                        if ui.small_button("Delete job").clicked() {
                            delete = Some(job.id);
                        }
                    });
                    if changed {
                        job.updated = freebv_store::now();
                    }
                });
                if let Some(e) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            });
        if new {
            self.new_job(board, technician, email);
        }
        if let Some(id) = delete {
            self.jobs.remove(id);
            self.selected = None;
            changed = true;
        }
        if changed {
            self.save();
        }
        self.open = open;
    }
}

/// `YYYY-MM-DD` (UTC) from Unix seconds.
pub fn date(secs: u64) -> String {
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::date(0), "1970-01-01");
        assert_eq!(super::date(1_796_083_200), "2026-12-01");
        assert_eq!(super::date(951_782_400), "2000-02-29");
    }
}
