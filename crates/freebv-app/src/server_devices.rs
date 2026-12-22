//! Devices on a server: browse and search them in the Servers window,
//! download one and open it, and upload the open board's device.
//!
//! Downloads land in the local blob cache, checked against their hash, and
//! the device is merged into the local devices, so it opens offline next
//! time.

use std::collections::HashMap;
use std::path::PathBuf;

use egui::RichText;
use freebv_client::api::device::{DeviceList, DeviceQuery, DeviceSummary, SaveDevice, Visibility};
use freebv_client::api::perm::builtin;
use freebv_client::api::search::{SearchHit, SearchQuery, SearchResults};
use freebv_client::api::ErrorCode;
use freebv_client::ClientError;
use freebv_store::{Device, DeviceFile, FileKind, Id, Store};

use crate::device_ui::{human_size, TaskResult};
use crate::servers_ui::{describe, poll, SavedServer, Task};

/// A page of devices, or full-search hits with what matched in them.
enum Found {
    List(DeviceList),
    Hits(SearchResults),
}

/// Servers before the search index answer `/search` with "not found".
fn no_search(e: &ClientError) -> bool {
    e.code() == Some(ErrorCode::NotFound)
        || matches!(e, ClientError::Protocol(m) if m.contains("404"))
}

/// The device list of the selected server.
#[derive(Default)]
pub struct Browse {
    query: String,
    mine: bool,
    list: Vec<DeviceSummary>,
    next: Option<String>,
    /// The server address the list is for.
    shown_for: Option<String>,
    task: Option<Task<Result<Found, ClientError>>>,
    /// What matched inside each listed device, from a full search.
    hits: HashMap<Id, SearchHit>,
    /// Files the server has not read yet (they are not searchable yet).
    pending: u32,
    /// The running search adds a page instead of starting over.
    more: bool,
    error: Option<String>,
    /// A device picked to open: taken by the app, which downloads it.
    open: Option<(SavedServer, Id, String)>,
    /// The share dialog of one of the user's devices.
    share: Option<crate::server_groups::ShareDialog>,
}

impl Browse {
    /// The device the user asked to open, if any.
    pub fn take_open(&mut self) -> Option<(SavedServer, Id, String)> {
        self.open.take()
    }

    fn search(&mut self, ctx: &egui::Context, s: &SavedServer, more: bool) {
        let c = match s.client() {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(describe(&e));
                return;
            }
        };
        let text = self.query.trim().to_owned();
        let q = DeviceQuery {
            q: Some(text.clone()).filter(|q| !q.is_empty()),
            mine: self.mine,
            cursor: if more { self.next.clone() } else { None },
            limit: Some(50),
        };
        self.error = None;
        self.shown_for = Some(s.address.clone());
        self.more = more;
        // Words typed and not just my devices: look inside the files too.
        let full = !text.is_empty() && !self.mine && !more;
        self.task = Some(Task::spawn(ctx, move || {
            if full {
                let sq = SearchQuery {
                    q: text,
                    limit: Some(50),
                };
                match c.search(&sq) {
                    Ok(r) => return Ok(Found::Hits(r)),
                    Err(e) if no_search(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            c.devices(&q).map(Found::List)
        }));
    }

    fn take(&mut self) {
        let Some(r) = poll(&mut self.task) else {
            return;
        };
        match r {
            Ok(Found::List(l)) => {
                if !self.more {
                    self.list.clear();
                    self.hits.clear();
                    self.pending = 0;
                }
                self.list.extend(l.devices);
                self.next = l.next;
            }
            Ok(Found::Hits(r)) => {
                self.list = r.hits.iter().map(|h| h.device.clone()).collect();
                self.hits = r.hits.into_iter().map(|h| (h.device.id, h)).collect();
                self.pending = r.pending;
                self.next = None;
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    /// Forgets the list (another server was picked, or signed out).
    pub fn reset(&mut self) {
        *self = Browse {
            query: std::mem::take(&mut self.query),
            ..Browse::default()
        };
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        self.take();
        let ctx = ui.ctx().clone();
        if self.shown_for.as_deref() != Some(s.address.as_str()) && self.task.is_none() {
            self.list.clear();
            self.next = None;
            self.search(&ctx, s, false);
        }
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("name, board number, part, net, schematic text…")
                    .desired_width(240.0),
            );
            go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            go |= ui.checkbox(&mut self.mine, "Only mine").changed();
            go |= ui
                .add_enabled(self.task.is_none(), egui::Button::new("Search"))
                .clicked();
            if self.task.is_some() {
                ui.spinner();
            }
        });
        if go {
            self.search(&ctx, s, false);
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if self.pending > 0 {
            ui.label(
                RichText::new(format!(
                    "The server is still reading {}; they will show up in searches soon.",
                    plural(self.pending, "file")
                ))
                .small()
                .weak(),
            );
        }
        if self.list.is_empty() {
            if self.task.is_none() && self.error.is_none() {
                ui.label(RichText::new("No devices found.").weak());
            }
            return;
        }
        let mut open = None;
        let mut share = None;
        egui::Grid::new("server_devices")
            .num_columns(4)
            .striped(true)
            .show(ui, |ui| {
                for d in &self.list {
                    ui.vertical(|ui| {
                        ui.set_min_width(240.0);
                        ui.set_max_width(320.0);
                        ui.add(egui::Label::new(RichText::new(&d.name).strong()).truncate())
                            .on_hover_text(&d.name);
                        let sub: Vec<&str> = [&d.brand, &d.model, &d.board_number]
                            .into_iter()
                            .map(String::as_str)
                            .filter(|x| !x.is_empty())
                            .collect();
                        if !sub.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(sub.join(" · ")).small().weak())
                                    .truncate(),
                            );
                        }
                        if let Some(h) = self.hits.get(&d.id) {
                            matches_ui(ui, h);
                        }
                    });
                    ui.label(files_text(d));
                    let who = match d.visibility {
                        Visibility::Private => "private".to_owned(),
                        Visibility::Unlisted => format!("{} · unlisted", d.owner),
                        Visibility::Public => d.owner.clone(),
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(who).weak());
                        if d.owner == s.username
                            && ui
                                .small_button("Share…")
                                .on_hover_text("Share with a group you are in")
                                .clicked()
                        {
                            share = Some((d.id, d.name.clone()));
                        }
                    });
                    if ui
                        .button("Open")
                        .on_hover_text("Download its files and open the first boardview")
                        .clicked()
                    {
                        open = Some((d.id, d.name.clone()));
                    }
                    ui.end_row();
                }
            });
        if let Some((id, name)) = open {
            self.open = Some((s.clone(), id, name));
        }
        if let Some((id, name)) = share {
            self.share = Some(crate::server_groups::ShareDialog::new(
                &ctx,
                s.clone(),
                id,
                name,
            ));
        }
        if let Some(d) = &mut self.share {
            d.window(&ctx);
            if d.done {
                self.share = None;
            }
        }
        if self.next.is_some()
            && ui
                .add_enabled(self.task.is_none(), egui::Button::new("Show more"))
                .clicked()
        {
            self.search(&ctx, s, true);
        }
    }
}

#[cfg(test)]
impl Browse {
    pub(crate) fn test_busy(&self) -> bool {
        self.task.is_some()
    }
    /// Types `q` in the search box; the next frame searches.
    pub(crate) fn test_search(&mut self, q: &str) {
        self.query = q.into();
        self.shown_for = None;
    }
    pub(crate) fn test_pending(&self) -> u32 {
        self.pending
    }
    /// Matching part and net names shown for the device called `name`.
    pub(crate) fn test_matches(&self, name: &str) -> Vec<String> {
        self.list
            .iter()
            .find(|d| d.name == name)
            .and_then(|d| self.hits.get(&d.id))
            .map(|h| {
                h.parts
                    .iter()
                    .chain(&h.values)
                    .chain(&h.nets)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
    pub(crate) fn test_names(&self) -> Vec<String> {
        self.list.iter().map(|d| d.name.clone()).collect()
    }
    /// Acts like pressing Open on the device called `name`.
    pub(crate) fn test_open(&mut self, s: &SavedServer, name: &str) -> bool {
        let Some(d) = self.list.iter().find(|d| d.name == name) else {
            return false;
        };
        self.open = Some((s.clone(), d.id, d.name.clone()));
        true
    }
}

/// What matched inside a device: parts, values, nets, then PDF snippets.
fn matches_ui(ui: &mut egui::Ui, h: &SearchHit) {
    let accent = ui.visuals().selection.stroke.color;
    for (what, names) in [
        ("Parts", &h.parts),
        ("Values", &h.values),
        ("Nets", &h.nets),
    ] {
        if names.is_empty() {
            continue;
        }
        ui.add(
            egui::Label::new(
                RichText::new(format!("{what}: {}", names.join(", ")))
                    .small()
                    .color(accent),
            )
            .truncate(),
        )
        .on_hover_text(names.join("\n"));
    }
    for t in &h.text {
        ui.add(
            egui::Label::new(
                RichText::new(format!("{}: {}", t.file, t.snippet))
                    .small()
                    .weak(),
            )
            .wrap(),
        );
    }
}

fn files_text(d: &DeviceSummary) -> String {
    let mut parts = Vec::new();
    if d.boardviews > 0 {
        parts.push(plural(d.boardviews, "boardview"));
    }
    if d.pdfs > 0 {
        parts.push(plural(d.pdfs, "PDF"));
    }
    let other = d.files.saturating_sub(d.boardviews + d.pdfs);
    if other > 0 {
        parts.push(plural(other, "other file"));
    }
    if parts.is_empty() {
        return "no files".into();
    }
    format!("{} · {}", parts.join(", "), human_size(d.size))
}

fn plural(n: u32, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// A device downloaded from a server.
pub struct Downloaded {
    pub device: Device,
    pub server: String,
    /// Every file of the device and where it is now.
    pub files: Vec<(DeviceFile, PathBuf)>,
}

impl Downloaded {
    pub fn first(&self, pred: impl Fn(FileKind) -> bool) -> Option<&PathBuf> {
        self.files
            .iter()
            .find(|(f, _)| pred(f.kind))
            .map(|(_, p)| p)
    }
}

/// A downloaded device is merged into the one of the same id on this
/// computer, so a server may only answer with the id that was asked for.
fn check_id(asked: &Id, got: &Id) -> Result<(), String> {
    if asked == got {
        Ok(())
    } else {
        Err("the server sent another device than the one asked for".into())
    }
}

/// Downloads a device's files that are not on this computer yet, then
/// saves the device locally.
pub fn download_job(
    store: Store,
    server: SavedServer,
    id: Id,
) -> impl FnOnce() -> TaskResult + Send + 'static {
    move || {
        let res = (|| -> Result<Downloaded, String> {
            let c = server.client().map_err(|e| describe(&e))?;
            let info = c.device(&id).map_err(|e| describe(&e))?;
            check_id(&id, &info.device.id)?;
            let mut files = Vec::new();
            for f in &info.device.files {
                let path = match store.locate(f) {
                    Some(p) => p,
                    None => {
                        let dest = store.blob_path(&f.blob, &f.name);
                        if let Some(dir) = dest.parent() {
                            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                        }
                        c.download_from(&f.blob, Some(&id), &dest, f.size)
                            .map_err(|e| format!("{}: {}", f.name, describe(&e)))?;
                        dest
                    }
                };
                files.push((f.clone(), path));
            }
            let device = store
                .merge_device(info.device)
                .map_err(|e| format!("Could not save the device: {e}"))?;
            store
                .link_boards(&device)
                .map_err(|e| format!("Could not save the device: {e}"))?;
            Ok(Downloaded {
                device,
                server: server_name(&server),
                files,
            })
        })();
        match res {
            Ok(d) => TaskResult::Downloaded(Box::new(d)),
            Err(e) => TaskResult::Failed(format!("Could not open the device: {e}")),
        }
    }
}

/// Downloads a submission's files (sender and reviewers only) into the
/// local file cache, checked against their hashes, to open them. The
/// device is not saved here: it isn't published yet.
pub fn preview_job(
    store: Store,
    server: SavedServer,
    sub: freebv_client::api::submission::Submission,
) -> impl FnOnce() -> TaskResult + Send + 'static {
    move || {
        let res = (|| -> Result<Downloaded, String> {
            let c = server.client().map_err(|e| describe(&e))?;
            let mut files = Vec::new();
            for f in &sub.device.files {
                if f.kind != FileKind::Boardview && !f.kind.is_pdf() {
                    continue;
                }
                let path = match store.locate(f) {
                    Some(p) => p,
                    None => {
                        let dest = store.blob_path(&f.blob, &f.name);
                        if let Some(dir) = dest.parent() {
                            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                        }
                        c.download_submitted(&f.blob, &sub.id, &dest, f.size)
                            .map_err(|e| format!("{}: {}", f.name, describe(&e)))?;
                        dest
                    }
                };
                files.push((f.clone(), path));
            }
            Ok(Downloaded {
                device: sub.device.clone(),
                server: format!("{} (for review)", server_name(&server)),
                files,
            })
        })();
        match res {
            Ok(d) => TaskResult::Downloaded(Box::new(d)),
            Err(e) => TaskResult::Failed(format!("Could not open the submission: {e}")),
        }
    }
}

fn server_name(s: &SavedServer) -> String {
    if s.name.is_empty() {
        s.address.clone()
    } else {
        s.name.clone()
    }
}

/// Uploads the files the server lacks, then adds the device there (or
/// updates it if it is already there).
pub fn upload_job(
    store: Store,
    device: Device,
    server: SavedServer,
    visibility: Visibility,
) -> impl FnOnce() -> TaskResult + Send + 'static {
    move || {
        let res = (|| -> Result<String, String> {
            let c = server.client().map_err(|e| describe(&e))?;
            if visibility == Visibility::Public {
                // People who may only submit send it for review instead.
                let me = c.me().map_err(|e| describe(&e))?;
                let has = |p: &str| me.permissions.iter().any(|x| x == p);
                if !has(builtin::UPLOAD) && has(builtin::SUBMIT) {
                    return crate::server_submit::submit(
                        &c,
                        &store,
                        &device,
                        &server_name(&server),
                    );
                }
            }
            let mut paths = Vec::new();
            for f in &device.files {
                let p = store
                    .locate(f)
                    .ok_or_else(|| format!("{} is not on this computer", f.name))?;
                paths.push(p);
            }
            let hashes: Vec<_> = device.files.iter().map(|f| f.blob).collect();
            let missing = c.missing(&hashes).map_err(|e| describe(&e))?;
            let private = visibility == Visibility::Private;
            let mut sent = 0;
            for (f, p) in device.files.iter().zip(&paths) {
                if !missing.contains(&f.blob) {
                    continue;
                }
                let stored = c
                    .upload_file(p, private)
                    .map_err(|e| format!("{}: {}", f.name, describe(&e)))?;
                if stored.hash != f.blob {
                    return Err(format!(
                        "{} changed on disk since it was added to the device; add it again",
                        f.name
                    ));
                }
                sent += 1;
            }
            let save = SaveDevice {
                device: device.clone(),
                visibility,
            };
            match c.create_device(&save) {
                Ok(_) => {}
                Err(e) if e.code() == Some(ErrorCode::Conflict) => {
                    c.update_device(&save).map_err(|e| describe(&e))?;
                }
                Err(e) => return Err(describe(&e)),
            }
            let total = device.files.len();
            let detail = if sent == total {
                format!("{total} files sent")
            } else {
                format!("{sent} of {total} files sent; the server had the rest")
            };
            Ok(format!(
                "Uploaded {} to {} ({detail})",
                device.name,
                server_name(&server)
            ))
        })();
        match res {
            Ok(m) => TaskResult::Uploaded(m),
            Err(e) => TaskResult::Failed(format!("Could not upload the device: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_cannot_answer_with_another_device() {
        let id = Id::new();
        assert!(check_id(&id, &id).is_ok());
        assert!(check_id(&id, &Id::new()).is_err());
    }

    #[test]
    fn file_counts_read_well() {
        let mut d = DeviceSummary {
            id: Id::new(),
            name: "X".into(),
            brand: String::new(),
            model: String::new(),
            board_number: String::new(),
            tags: Vec::new(),
            visibility: Visibility::Public,
            owner: "ana".into(),
            boardviews: 1,
            pdfs: 2,
            files: 4,
            size: 3 << 20,
            updated_ms: 0,
        };
        assert_eq!(files_text(&d), "1 boardview, 2 PDFs, 1 other file · 3.0 MB");
        d.files = 0;
        d.boardviews = 0;
        d.pdfs = 0;
        assert_eq!(files_text(&d), "no files");
    }
}
