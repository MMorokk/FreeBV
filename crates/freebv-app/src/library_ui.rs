//! The Library window: folders of boards and schematics, indexed in the
//! background and searched by words as you type.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use egui::{Key, RichText};
use freebv_store::library::{self, EntryKind, Library, ScanResult};

use crate::app::Action;

const MAX_RESULTS: usize = 500;

#[derive(Default)]
pub struct LibraryUi {
    pub open: bool,
    pub lib: Library,
    /// Where the index is saved; `None` keeps it for this session only.
    pub index: Option<PathBuf>,
    loaded: bool,
    pub query: String,
    focus: bool,
    scanning: Option<(Receiver<ScanResult>, Arc<AtomicBool>)>,
    pub errors: Vec<(PathBuf, String)>,
}

/// Board extensions FreeBV can open, lower case.
fn board_extensions() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = freebv_formats::Format::ALL
        .iter()
        .flat_map(|f| f.extensions().iter().copied())
        .collect();
    v.sort();
    v.dedup();
    v
}

impl LibraryUi {
    pub fn show(&mut self) {
        self.open = true;
        self.focus = true;
        self.ensure_loaded();
    }

    fn ensure_loaded(&mut self) {
        if !self.loaded {
            if let Some(p) = &self.index {
                self.lib = Library::load(p);
            }
            self.loaded = true;
        }
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.is_some()
    }

    /// Starts a background scan of every root.
    pub fn rescan(&mut self) {
        if let Some((_, cancel)) = self.scanning.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        let roots = self.lib.roots.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let exts = board_extensions();
            let res = library::scan(&roots, &exts, &|| c2.load(Ordering::Relaxed));
            let _ = tx.send(res);
        });
        self.scanning = Some((rx, cancel));
    }

    /// Takes a finished scan. Returns true when one finished.
    pub fn poll(&mut self) -> bool {
        let Some((rx, _)) = &self.scanning else {
            return false;
        };
        let Ok(res) = rx.try_recv() else {
            return false;
        };
        self.scanning = None;
        self.lib.entries = res.entries;
        self.lib.truncated = res.truncated;
        self.lib.scanned = Some(freebv_store::now());
        self.errors = res.errors;
        self.save();
        true
    }

    fn save(&mut self) {
        if let Some(p) = &self.index {
            if let Err(e) = self.lib.save(p) {
                self.errors.push((p.clone(), e.to_string()));
            }
        }
    }

    pub fn add_root(&mut self, dir: PathBuf) {
        self.ensure_loaded();
        if !self.lib.roots.contains(&dir) {
            self.lib.roots.push(dir);
            self.save();
            self.rescan();
        }
    }

    /// The window. `board` is the open board, for schematic suggestions.
    pub fn window(
        &mut self,
        ctx: &egui::Context,
        headless: bool,
        board: Option<&std::path::Path>,
        acts: &mut Vec<Action>,
    ) {
        if self.poll() {
            ctx.request_repaint();
        }
        if !self.open {
            return;
        }
        if self.is_scanning() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let mut open = true;
        let mut remove: Option<usize> = None;
        let mut add = false;
        let mut rescan = false;
        egui::Window::new("Library")
            .open(&mut open)
            .default_width(520.0)
            .default_height(480.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Folders of boards and schematics. FreeBV indexes their file names so you can find a board by any word in its name or folder.",
                    )
                    .small(),
                );
                egui::CollapsingHeader::new(format!("Folders ({})", self.lib.roots.len()))
                    .default_open(self.lib.roots.is_empty())
                    .show(ui, |ui| {
                        for (i, r) in self.lib.roots.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                                ui.label(r.display().to_string());
                            });
                        }
                        ui.horizontal(|ui| {
                            add = ui
                                .add_enabled(!headless, egui::Button::new("Add folder…"))
                                .clicked();
                            rescan = ui
                                .add_enabled(
                                    !self.lib.roots.is_empty(),
                                    egui::Button::new("Rescan"),
                                )
                                .clicked();
                        });
                    });
                ui.horizontal(|ui| {
                    if self.scanning.is_some() {
                        ui.spinner();
                        ui.label("Scanning…");
                    } else {
                        ui.label(format!(
                            "{} boards, {} schematics{}",
                            self.lib.count(EntryKind::Board),
                            self.lib.count(EntryKind::Schematic),
                            if self.lib.truncated {
                                " (stopped at the file limit)"
                            } else {
                                ""
                            }
                        ));
                    }
                });
                for (p, e) in &self.errors {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("{}: {e}", p.display()),
                    );
                }
                ui.separator();
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Board code, model or part of a name, e.g. 820-00165")
                        .desired_width(f32::INFINITY),
                );
                if self.focus {
                    r.request_focus();
                    self.focus = false;
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                if let Some(board) = board.filter(|_| self.query.trim().is_empty()) {
                    let sch = self.lib.schematics_for(board);
                    if !sch.is_empty() {
                        ui.label(RichText::new("Schematics next to the open board").strong());
                        for e in sch.into_iter().take(10) {
                            if ui
                                .selectable_label(false, format!("PDF  {}", e.file_name()))
                                .on_hover_text(e.path.display().to_string())
                                .clicked()
                            {
                                acts.push(Action::OpenSchematic(e.path.clone()));
                            }
                        }
                    }
                }

                let hits = self.lib.search(&self.query, MAX_RESULTS);
                if enter {
                    if let Some(e) = hits.first() {
                        acts.push(open_action(e));
                    }
                }
                if !self.query.trim().is_empty() {
                    ui.label(
                        RichText::new(match hits.len() {
                            0 => "No match".to_string(),
                            n if n >= MAX_RESULTS => format!("First {n} matches"),
                            n => format!("{n} matches"),
                        })
                        .small()
                        .weak(),
                    );
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show_rows(ui, 20.0, hits.len(), |ui, range| {
                        for e in &hits[range] {
                            let tag = match e.kind {
                                EntryKind::Board => "Board",
                                EntryKind::Schematic => "PDF  ",
                            };
                            let folder = e
                                .path
                                .parent()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(tag).monospace().weak());
                                let r = ui
                                    .selectable_label(false, e.file_name())
                                    .on_hover_text(e.path.display().to_string());
                                ui.label(RichText::new(folder).small().weak());
                                if r.clicked() {
                                    acts.push(open_action(e));
                                }
                            });
                        }
                    });
            });
        if let Some(i) = remove {
            self.lib.roots.remove(i);
            self.save();
            self.rescan();
        }
        if add {
            if let Some(dir) = rfd::FileDialog::new()
                .set_title("Add a folder to the library")
                .pick_folder()
            {
                self.add_root(dir);
            }
        }
        if rescan {
            self.rescan();
        }
        self.open = open;
    }
}

fn open_action(e: &library::Entry) -> Action {
    match e.kind {
        EntryKind::Board => Action::Open(e.path.clone()),
        EntryKind::Schematic => Action::OpenSchematic(e.path.clone()),
    }
}
