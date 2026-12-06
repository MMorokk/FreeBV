//! Blocked files on a server (Admin window, Blocked files tab): moderators
//! block a file by its hash so nobody can upload, submit or download it
//! again, and can take it out of every device at once.

use egui::RichText;
use freebv_client::api::moderation::{BlockRequest, BlockedFile};
use freebv_client::api::BlobHash;
use freebv_client::{Client, ClientError};

use crate::servers_ui::{describe, poll, SavedServer, Task};

/// The list after a change, and what the change did.
type Loaded = Result<(Vec<BlockedFile>, Option<String>), ClientError>;

#[derive(Default)]
pub struct Blocked {
    list: Vec<BlockedFile>,
    shown_for: Option<String>,
    task: Option<Task<Loaded>>,
    error: Option<String>,
    notice: Option<String>,
    hash: String,
    reason: String,
    remove: bool,
}

impl Blocked {
    pub fn reset(&mut self) {
        *self = Blocked::default();
    }

    #[cfg(test)]
    pub(crate) fn test_busy(&self) -> bool {
        self.task.is_some()
    }

    /// Runs `f`, then reloads the list.
    fn run(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        f: impl FnOnce(&Client) -> Result<Option<String>, ClientError> + Send + 'static,
    ) {
        match s.client() {
            Ok(c) => {
                self.error = None;
                self.notice = None;
                self.shown_for = Some(s.address.clone());
                self.task = Some(Task::spawn(ctx, move || {
                    let note = f(&c)?;
                    Ok((c.blocked_files()?, note))
                }));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let ctx = ui.ctx().clone();
        if let Some(r) = poll(&mut self.task) {
            match r {
                Ok((l, note)) => {
                    self.list = l;
                    self.notice = note;
                }
                Err(e) => self.error = Some(describe(&e)),
            }
        }
        if self.shown_for.as_deref() != Some(s.address.as_str()) && self.task.is_none() {
            self.run(&ctx, s, |_| Ok(None));
        }
        ui.label(
            RichText::new(
                "A blocked file can't be uploaded, submitted or downloaded on this server. \
                 Find a file's hash in its device's details.",
            )
            .small()
            .weak(),
        );
        let parsed: Option<BlobHash> = self.hash.trim().parse().ok();
        egui::Grid::new("block_form")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("File hash");
                ui.add(
                    egui::TextEdit::singleline(&mut self.hash)
                        .hint_text("64 hex characters (BLAKE3)")
                        .desired_width(440.0),
                );
                ui.end_row();
                ui.label("Reason");
                ui.add(
                    egui::TextEdit::singleline(&mut self.reason)
                        .hint_text("Shown to moderators and in the audit log")
                        .desired_width(440.0),
                );
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut self.remove, "Also take it out of every device");
                ui.end_row();
            });
        if !self.hash.trim().is_empty() && parsed.is_none() {
            ui.colored_label(ui.visuals().warn_fg_color, "That isn't a file hash.");
        }
        let ok = parsed.is_some() && !self.reason.trim().is_empty() && self.task.is_none();
        if ui.add_enabled(ok, egui::Button::new("Block")).clicked() {
            if let Some(hash) = parsed {
                let req = BlockRequest {
                    hash,
                    reason: self.reason.trim().to_owned(),
                    remove_from_devices: self.remove,
                };
                self.hash.clear();
                self.reason.clear();
                self.remove = false;
                self.run(&ctx, s, move |c| {
                    let b = c.block_file(&req)?;
                    Ok(Some(match b.devices_changed {
                        0 => "Blocked.".to_owned(),
                        1 => "Blocked and taken out of 1 device.".to_owned(),
                        n => format!("Blocked and taken out of {n} devices."),
                    }))
                });
            }
        }
        if let Some(n) = &self.notice {
            ui.label(RichText::new(n).color(ui.visuals().warn_fg_color));
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.separator();
        if self.list.is_empty() {
            ui.label(RichText::new("No files are blocked.").weak());
            return;
        }
        let mut unblock = None;
        for b in &self.list {
            ui.horizontal(|ui| {
                let h = b.hash.to_string();
                ui.monospace(&h[..16.min(h.len())]).on_hover_text(&h);
                ui.label(&b.reason);
                ui.label(
                    RichText::new(format!(
                        "by {}, {}",
                        b.blocked_by,
                        crate::jobs_ui::date(b.at.max(0) as u64)
                    ))
                    .weak(),
                );
                if ui
                    .add_enabled(self.task.is_none(), egui::Button::new("Unblock").small())
                    .clicked()
                {
                    unblock = Some(b.hash);
                }
            });
        }
        if let Some(h) = unblock {
            self.run(&ctx, s, move |c| {
                c.unblock_file(&h)?;
                Ok(Some(
                    "Unblocked. Files taken out of devices stay out.".into(),
                ))
            });
        }
    }
}
