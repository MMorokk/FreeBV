//! The Device window: the product a board belongs to, with all its
//! boardviews and PDFs; and `.fbvpack` export and import, which run in the
//! background so big files never freeze the window.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use egui::RichText;
use freebv_store::packs::{self, Export, Imported};
use freebv_store::{BoardState, Device, DeviceFile, FileKind, Licence, Store};

use crate::app::Action;
use crate::edited::{split_list, Edited};

/// A finished background job.
pub enum TaskResult {
    Exported(PathBuf),
    Imported(Box<Imported>),
    /// A device opened from a server.
    Downloaded(Box<crate::server_devices::Downloaded>),
    /// A device sent to a server; the message says where.
    Uploaded(String),
    Failed(String),
}

#[derive(Default)]
pub struct DeviceUi {
    pub open: bool,
    /// The open board's device.
    pub device: Option<Device>,
    /// Unsaved edits to the text fields.
    dirty: bool,
    pub error: Option<String>,
    task: Option<(String, Receiver<TaskResult>)>,
    /// Upload form: index into the signed-in servers, and who may see it.
    upload_to: usize,
    upload_public: bool,
}

impl DeviceUi {
    /// Loads the device of the board whose state is `st`.
    pub fn load_for(&mut self, store: Option<&Store>, st: &BoardState) {
        self.device = match (store, st.device) {
            (Some(s), Some(id)) => s.load_device(id),
            _ => None,
        };
        self.dirty = false;
        self.error = None;
    }

    /// A short line for the status bar while a job runs.
    pub fn busy(&self) -> Option<&str> {
        self.task.as_ref().map(|(l, _)| l.as_str())
    }

    /// Starts `work` on a thread; its result comes back from [`poll`].
    pub fn spawn(&mut self, label: &str, work: impl FnOnce() -> TaskResult + Send + 'static) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.task = Some((label.to_string(), rx));
    }

    /// The finished job, if any.
    pub fn poll(&mut self) -> Option<TaskResult> {
        let (_, rx) = self.task.as_ref()?;
        match rx.try_recv() {
            Ok(r) => {
                self.task = None;
                Some(r)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(_) => {
                self.task = None;
                Some(TaskResult::Failed("the background job stopped".into()))
            }
        }
    }

    fn save(&mut self, store: Option<&Store>) {
        if let (Some(s), Some(d)) = (store, &self.device) {
            self.error = s
                .save_device(d)
                .err()
                .map(|e| format!("Could not save the device: {e}"));
        }
        self.dirty = false;
    }

    /// A name typed and not saved yet.
    #[cfg(test)]
    pub fn type_name(&mut self, name: &str) {
        if let Some(d) = self.device.as_mut() {
            d.name = name.into();
            self.dirty = true;
        }
    }

    /// Saves what was typed into the fields, before the window or the
    /// board closes.
    pub fn save_edits(&mut self, store: Option<&Store>) {
        if !self.dirty {
            return;
        }
        if let Some(d) = self.device.as_mut() {
            d.meta.touch();
        }
        self.save(store);
    }

    /// Makes a device for the open board, with the board and its schematic.
    pub fn create(
        &mut self,
        store: Option<&Store>,
        board: &Path,
        state: &mut BoardState,
        schematic: Option<&Path>,
    ) {
        let Some(store) = store else {
            self.error = Some("FreeBV has no data folder to keep devices in".into());
            return;
        };
        let name = board
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "New device".into());
        let mut d = Device::new(&name);
        match store.describe_file(board, FileKind::Boardview) {
            Ok(f) => {
                d.add_file(f);
            }
            Err(e) => {
                self.error = Some(format!("Could not read {}: {e}", board.display()));
                return;
            }
        }
        if let Some(p) = schematic {
            if let Ok(f) = store.describe_file(p, FileKind::Schematic) {
                d.add_file(f);
            }
        }
        state.device = Some(d.id);
        self.device = Some(d);
        self.save(Some(store));
    }

    /// Adds files to the device.
    pub fn add_files(&mut self, store: Option<&Store>, paths: &[PathBuf], kind: FileKind) {
        let (Some(s), Some(d)) = (store, self.device.as_mut()) else {
            return;
        };
        for p in paths {
            match s.describe_file(p, kind) {
                Ok(f) => {
                    d.add_file(f);
                }
                Err(e) => self.error = Some(format!("Could not read {}: {e}", p.display())),
            }
        }
        self.save(store);
    }

    pub fn window(
        &mut self,
        ctx: &egui::Context,
        store: Option<&Store>,
        board: Option<&Path>,
        sch: Option<&Path>,
        servers: &[(usize, String)],
        acts: &mut Vec<Action>,
    ) {
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Device")
            .open(&mut open)
            .default_width(560.0)
            .show(ctx, |ui| {
                if board.is_none() {
                    ui.label("Open a board to see or make its device.");
                    return;
                }
                let Some(d) = self.device.as_mut() else {
                    ui.label(
                        "A device groups everything for one product: every boardview \
                         (revisions, formats) and every PDF (schematics, boardview PDFs, \
                         datasheets). Notes and readings stay with each boardview.",
                    );
                    if ui.button("Make a device from this board").clicked() {
                        acts.push(Action::CreateDevice);
                    }
                    return;
                };
                let mut lost_focus = false;
                egui::Grid::new("device-fields").num_columns(2).show(ui, |ui| {
                    let mut field = |ui: &mut egui::Ui, label: &str, v: &mut String, hint: &str| {
                        ui.label(label);
                        let r = ui.add(
                            egui::TextEdit::singleline(v)
                                .hint_text(hint)
                                .desired_width(300.0),
                        );
                        if r.changed() {
                            self.dirty = true;
                        }
                        lost_focus |= r.lost_focus();
                        ui.end_row();
                    };
                    field(ui, "Name", &mut d.name, "MacBook Pro 13\" A2338");
                    field(ui, "Brand", &mut d.brand, "Apple");
                    field(ui, "Model", &mut d.model, "A2338");
                    field(ui, "Board number", &mut d.board_number, "820-02020");
                    ui.label("Tags");
                    let id = ui.make_persistent_id("device-tags");
                    let mut tags = Edited::start(ui, id, &d.tags.join(", "));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut tags.text)
                            .id(id)
                            .hint_text("m1, usb-c")
                            .desired_width(300.0),
                    );
                    lost_focus |= r.lost_focus();
                    if let Some(tags) = tags.finish(ui, &r) {
                        d.tags = split_list(&tags.to_lowercase());
                        d.tags.truncate(32);
                        self.dirty = true;
                    }
                    ui.end_row();
                });
                ui.separator();
                ui.strong("Files");
                let mut remove = None;
                let mut changed = false;
                egui::Grid::new("device-files")
                    .num_columns(5)
                    .striped(true)
                    .show(ui, |ui| {
                        for (i, f) in d.files.iter_mut().enumerate() {
                            egui::ComboBox::from_id_salt(("kind", i))
                                .selected_text(f.kind.label())
                                .width(110.0)
                                .show_ui(ui, |ui| {
                                    for k in FileKind::ALL {
                                        changed |= ui.selectable_value(&mut f.kind, k, k.label()).changed();
                                    }
                                });
                            let found = store.and_then(|s| s.locate(f));
                            let name = RichText::new(&f.name);
                            let r = ui.label(if found.is_some() { name } else { name.weak().strikethrough() });
                            match &found {
                                Some(p) => r.on_hover_text(format!("{}\n{}", p.display(), human_size(f.size))),
                                None => r.on_hover_text("Not on this computer (moved or deleted?)"),
                            };
                            egui::ComboBox::from_id_salt(("licence", i))
                                .selected_text(f.licence.label())
                                .width(100.0)
                                .show_ui(ui, |ui| {
                                    for l in Licence::ALL {
                                        changed |= ui.selectable_value(&mut f.licence, l, l.label()).changed();
                                    }
                                })
                                .response
                                .on_hover_text("Who may share this file. Servers can refuse files that are not openly licensed.");
                            if ui
                                .add_enabled(found.is_some(), egui::Button::new("Open").small())
                                .clicked()
                            {
                                acts.push(Action::OpenDeviceFile(f.clone()));
                            }
                            if ui.small_button("Remove").on_hover_text("Remove from the device (the file stays on disk)").clicked() {
                                remove = Some(f.blob);
                            }
                            ui.end_row();
                        }
                    });
                if let Some(b) = remove {
                    d.remove_file(&b);
                    changed = true;
                }
                if changed {
                    d.meta.touch();
                }
                ui.horizontal(|ui| {
                    if ui.button("Add PDFs…").clicked() {
                        acts.push(Action::AddDeviceFiles(FileKind::Schematic));
                    }
                    if ui.button("Add boardview…").clicked() {
                        acts.push(Action::AddDeviceFiles(FileKind::Boardview));
                    }
                    if let Some(p) = sch {
                        let have = store
                            .and_then(|s| s.file_index().files.iter().find(|(_, q)| q.as_path() == p).map(|(b, _)| *b))
                            .is_some_and(|b| d.file(&b).is_some());
                        if !have && ui.button("Add the open schematic").clicked() {
                            acts.push(Action::AddDeviceFile(p.to_path_buf(), FileKind::Schematic));
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Export pack…")
                        .on_hover_text("Save the device, its files, notes and readings as one .fbvpack file to share")
                        .clicked()
                    {
                        acts.push(Action::ExportPack);
                    }
                    if ui.button("Forget device").on_hover_text("Delete the device record; files, notes and readings stay").clicked() {
                        acts.push(Action::DeleteDevice);
                    }
                });
                ui.separator();
                ui.strong("Share on a server");
                if servers.is_empty() {
                    ui.label(
                        RichText::new("Sign in to a server (File > Servers…) to upload this device.")
                            .weak(),
                    );
                } else {
                    let pick = self.upload_to.min(servers.len() - 1);
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("upload-server")
                            .selected_text(&servers[pick].1)
                            .width(160.0)
                            .show_ui(ui, |ui| {
                                for (i, (_, name)) in servers.iter().enumerate() {
                                    ui.selectable_value(&mut self.upload_to, i, name);
                                }
                            });
                        ui.radio_value(&mut self.upload_public, false, "Private")
                            .on_hover_text("Only you can see it; counts toward your private space");
                        ui.radio_value(&mut self.upload_public, true, "Public")
                            .on_hover_text("Everyone on the server can find and open it. Where you can't publish directly, it is sent to the moderators for review, with its notes and readings.");
                        let busy = self.task.is_some();
                        if ui
                            .add_enabled(!busy, egui::Button::new("Upload"))
                            .on_hover_text("Sends only the files the server doesn't have yet. Notes and readings stay on this computer for now.")
                            .clicked()
                        {
                            acts.push(Action::UploadDevice {
                                server: servers[pick].0,
                                public: self.upload_public,
                            });
                        }
                    });
                }
                if changed || (self.dirty && lost_focus) {
                    if self.dirty {
                        d.meta.touch();
                    }
                    self.save(store);
                }
            });
        if !open {
            self.save_edits(store);
        }
        if let Some(e) = &self.error {
            let mut shown = true;
            egui::Window::new("Device error")
                .open(&mut shown)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                });
            if !shown {
                self.error = None;
            }
        }
        self.open = open;
    }
}

/// `1.2 MB`.
pub fn human_size(n: u64) -> String {
    if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1u64 << 20) as f64)
    } else {
        format!("{:.0} KB", (n as f64 / 1024.0).ceil())
    }
}

/// Writes a pack in the background to a temporary file next to `dest`,
/// renamed into place when complete.
pub fn export_job(spec: Export, dest: PathBuf) -> impl FnOnce() -> TaskResult + Send + 'static {
    move || {
        let mut tmp = dest.clone().into_os_string();
        tmp.push(".part");
        let tmp = PathBuf::from(tmp);
        let res = (|| -> Result<(), String> {
            let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
            let w = std::io::BufWriter::new(f);
            let app = format!("FreeBV {}", env!("CARGO_PKG_VERSION"));
            packs::export(&spec, &app, 9, w).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())
        })();
        match res {
            Ok(()) => TaskResult::Exported(dest),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                TaskResult::Failed(format!("Could not export: {e}"))
            }
        }
    }
}

/// Imports a pack in the background.
pub fn import_job(store: Store, src: PathBuf) -> impl FnOnce() -> TaskResult + Send + 'static {
    move || {
        let f = match std::fs::File::open(&src) {
            Ok(f) => f,
            Err(e) => return TaskResult::Failed(format!("Could not open {}: {e}", src.display())),
        };
        match packs::import(&store, std::io::BufReader::new(f), &Default::default()) {
            Ok(i) => TaskResult::Imported(Box::new(i)),
            Err(e) => TaskResult::Failed(format!("Could not import {}: {e}", src.display())),
        }
    }
}

/// What to put in a pack for the open board: its device's files and every
/// device board's notes and readings, or without a device the board, its
/// schematic and its records. Returns the export and the names of files
/// that are missing here.
pub fn export_spec(
    store: &Store,
    device: Option<&Device>,
    board: &Path,
    state: &BoardState,
    sch: Option<&Path>,
) -> (Export, Vec<String>) {
    let mut spec = Export {
        device: device.cloned(),
        ..Export::default()
    };
    let mut missing = Vec::new();
    let mut files: Vec<DeviceFile> = match device {
        Some(d) => d.files.clone(),
        None => {
            let mut v = Vec::new();
            if let Ok(f) = store.describe_file(board, FileKind::Boardview) {
                v.push(f);
            }
            if let Some(p) = sch {
                if let Ok(f) = store.describe_file(p, FileKind::Schematic) {
                    v.push(f);
                }
            }
            v
        }
    };
    files.dedup_by_key(|f| f.blob);
    for f in files {
        match store.locate(&f) {
            Some(p) => {
                if f.kind == FileKind::Boardview {
                    let rec = if Some(f.blob) == state.records.board {
                        state.records.clone()
                    } else {
                        store.load_with_id(&p, Some(f.blob)).records
                    };
                    if !rec.is_empty() {
                        spec.boards.push((f.blob, rec));
                    }
                }
                spec.files.push((f, p));
            }
            None => missing.push(f.name.clone()),
        }
    }
    if let (Some(b), false) = (
        state.records.board,
        spec.boards
            .iter()
            .any(|(x, _)| Some(*x) == state.records.board),
    ) {
        if !state.records.is_empty() {
            spec.boards.push((b, state.records.clone()));
        }
    }
    // Photos on the included notes travel with them.
    let photos: Vec<freebv_store::Photo> = spec
        .boards
        .iter()
        .flat_map(|(_, r)| r.live_notes().flat_map(|n| n.photos.iter().cloned()))
        .collect();
    for p in photos {
        if spec.files.iter().any(|(f, _)| f.blob == p.blob) {
            continue;
        }
        match store.cached_blob(&p.blob, &p.name) {
            Some(path) => {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                spec.files.push((
                    DeviceFile {
                        blob: p.blob,
                        name: p.name.clone(),
                        size,
                        kind: FileKind::Photo,
                        licence: Licence::Unknown,
                        label: String::new(),
                    },
                    path,
                ));
            }
            None => missing.push(p.name.clone()),
        }
    }
    (spec, missing)
}
