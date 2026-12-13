//! Plugins on a server (Admin window, Plugins tab; `admin.plugins`).
//!
//! Admins upload signed `.fbvp` packages: server plugins run on the
//! server's hooks with the permissions ticked here; app plugins are offered
//! to members, or required to use the server. Members still see FreeBV's
//! own install screen for app plugins: a server grants them nothing.

use egui::RichText;
use freebv_client::api::plugin::{PluginInfo, PluginLogLine, PluginUpdate, PluginUpload};
use freebv_client::api::ErrorCode;
use freebv_client::{Client, ClientError};
use freebv_plugin_host::package::key_id;
use freebv_plugin_host::{Kind, Package, Permission};

use crate::servers_ui::{describe, poll, SavedServer, Task};

enum Reply {
    List(Result<Vec<PluginInfo>, ClientError>, Option<String>),
    Log(String, Result<Vec<PluginLogLine>, ClientError>),
    /// An upload was refused for its key; the admin may confirm it.
    KeyChanged(String),
}

/// A package picked for upload, shown before it is sent.
struct Picked {
    bytes: Vec<u8>,
    package: Package,
    required: bool,
}

#[derive(Default)]
pub struct PluginsTab {
    shown_for: Option<String>,
    task: Option<Task<Reply>>,
    error: Option<String>,
    notice: Option<String>,
    needs_code: bool,
    list: Vec<PluginInfo>,
    picked: Option<Picked>,
    /// The picked package's key differs from the installed one.
    key_changed: Option<String>,
    confirm_remove: Option<String>,
    log: Option<(String, Vec<PluginLogLine>)>,
    /// The picked package is being sent.
    uploading: bool,
}

fn perm_text(p: &str) -> String {
    Permission::parse(p).map_or_else(|| p.to_owned(), |p| p.describe())
}

impl PluginsTab {
    pub fn reset(&mut self) {
        *self = PluginsTab::default();
    }

    pub fn take_needs_code(&mut self) -> bool {
        std::mem::take(&mut self.needs_code)
    }

    fn run(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        f: impl FnOnce(Client) -> Reply + Send + 'static,
    ) {
        match s.client() {
            Ok(c) => {
                self.error = None;
                self.notice = None;
                self.shown_for = Some(s.address.clone());
                self.task = Some(Task::spawn(ctx, move || f(c)));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    fn fail(&mut self, e: &ClientError) {
        if e.code() == Some(ErrorCode::TwoFactorRequired) {
            self.needs_code = true;
            self.shown_for = None;
        } else {
            self.error = Some(describe(e));
        }
    }

    fn take(&mut self) {
        let Some(r) = poll(&mut self.task) else {
            return;
        };
        match r {
            Reply::List(Ok(l), note) => {
                self.list = l;
                self.notice = note;
                if std::mem::take(&mut self.uploading) {
                    self.picked = None;
                }
            }
            Reply::List(Err(e), _) => {
                self.uploading = false;
                self.fail(&e);
            }
            Reply::Log(id, Ok(l)) => self.log = Some((id, l)),
            Reply::Log(_, Err(e)) => self.fail(&e),
            Reply::KeyChanged(msg) => {
                self.uploading = false;
                self.key_changed = Some(msg);
            }
        }
    }

    /// Runs `f`, then reloads the list with `note`.
    fn change(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        note: String,
        f: impl FnOnce(&Client) -> Result<(), ClientError> + Send + 'static,
    ) {
        self.run(ctx, s, move |c| match f(&c) {
            Ok(()) => Reply::List(c.plugins(), Some(note)),
            Err(e) => Reply::List(Err(e), None),
        });
    }

    /// Reads a package the admin picked (also used by tests).
    pub fn pick(&mut self, bytes: Vec<u8>) {
        self.key_changed = None;
        match Package::read(&bytes) {
            Ok(package) => {
                self.picked = Some(Picked {
                    bytes,
                    package,
                    required: false,
                });
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let ctx = ui.ctx().clone();
        self.take();
        if self.shown_for.as_deref() != Some(s.address.as_str()) && self.task.is_none() {
            self.run(&ctx, s, |c| Reply::List(c.plugins(), None));
        }
        ui.label(
            RichText::new(
                "Server plugins check uploads and submissions and add search words, with the \
                 permissions you tick. App plugins are offered to members, who decide what \
                 each may do in FreeBV.",
            )
            .small()
            .weak(),
        );
        if let Some(n) = &self.notice {
            ui.label(RichText::new(n).color(ui.visuals().warn_fg_color));
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if self.picked.is_some() {
            self.picked_ui(ui, s);
        } else if ui
            .add_enabled(self.task.is_none(), egui::Button::new("Upload package…"))
            .clicked()
        {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Plugin package")
                .add_filter("FreeBV plugin", &["fbvp"])
                .pick_file()
            {
                match std::fs::read(&p) {
                    Ok(b) => self.pick(b),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }
        ui.separator();
        if self.list.is_empty() && self.task.is_none() {
            ui.label(RichText::new("No plugins on this server.").weak());
        }
        let list = self.list.clone();
        for p in &list {
            self.plugin_ui(ui, s, p);
            ui.separator();
        }
        if let Some((id, lines)) = &self.log {
            ui.label(RichText::new(format!("Log of {id}")).strong());
            if lines.is_empty() {
                ui.label(RichText::new("Nothing logged since the server started.").weak());
            }
            for l in lines.iter().rev().take(100) {
                ui.label(
                    RichText::new(format!("{} {}", l.level, l.message))
                        .small()
                        .monospace(),
                );
            }
        }
    }

    fn picked_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let ctx = ui.ctx().clone();
        let Some(pk) = self.picked.as_mut() else {
            return;
        };
        let m = &pk.package.manifest;
        ui.label(RichText::new(format!("{} {}", m.name, m.version)).strong());
        ui.label(format!("By {} · {}", m.publisher, m.kind.as_str()));
        if let Some(k) = &pk.package.public_key {
            ui.label(RichText::new(format!("Signed with key {}", key_id(k))).weak());
        }
        let server = m.kind == Kind::Server;
        ui.label(if server {
            "It will run on this server and may:"
        } else {
            "Members who install it are asked to let it:"
        });
        for p in &m.permissions {
            ui.label(format!("  • {}", p.describe()));
        }
        if !server {
            ui.add_enabled(
                m.source.is_some(),
                egui::Checkbox::new(
                    &mut pk.required,
                    "Members must install it to use this server",
                ),
            )
            .on_disabled_hover_text("Only plugins with public source can be required.");
        }
        let required = pk.required;
        let bytes = pk.bytes.clone();
        let name = m.name.clone();
        if let Some(k) = self.key_changed.clone() {
            ui.colored_label(ui.visuals().warn_fg_color, k);
        }
        ui.horizontal(|ui| {
            let busy = self.task.is_some();
            let label = if self.key_changed.is_some() {
                "Install with the new key"
            } else {
                "Install on this server"
            };
            if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                // The package stays picked until the server took it, in case
                // its key needs confirming.
                let new_key = self.key_changed.is_some();
                self.key_changed = None;
                self.uploading = true;
                self.run(&ctx, s, move |c| {
                    let opts = PluginUpload { required, new_key };
                    match c.install_plugin(bytes.clone(), &opts) {
                        Ok(_) => Reply::List(c.plugins(), Some(format!("{name} installed."))),
                        Err(e)
                            if !new_key
                                && e.code() == Some(ErrorCode::Conflict)
                                && describe(&e).contains("different key") =>
                        {
                            Reply::KeyChanged(format!(
                                "{} Only go on if the publisher told you their key changed.",
                                describe(&e)
                            ))
                        }
                        Err(e) => Reply::List(Err(e), None),
                    }
                });
            }
            if ui.button("Cancel").clicked() {
                self.picked = None;
                self.key_changed = None;
            }
        });
    }

    fn plugin_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer, p: &PluginInfo) {
        let ctx = ui.ctx().clone();
        let server = p.kind == "server";
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&p.name).strong());
            ui.label(RichText::new(&p.version).weak());
            ui.label(
                RichText::new(if server {
                    "server plugin"
                } else {
                    "app plugin"
                })
                .weak(),
            );
            if p.source.starts_with("https://") {
                ui.hyperlink_to("source", &p.source);
            }
        });
        ui.label(
            RichText::new(format!("By {} · key {}", p.publisher, key_id(&p.key)))
                .small()
                .weak(),
        );
        if let Some(e) = &p.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        let id = p.id.clone();
        let mut update: Option<(PluginUpdate, String)> = None;
        ui.horizontal(|ui| {
            let mut on = p.enabled;
            if ui.checkbox(&mut on, "On").changed() {
                update = Some((
                    PluginUpdate {
                        enabled: Some(on),
                        ..PluginUpdate::default()
                    },
                    format!("{} turned {}.", p.name, if on { "on" } else { "off" }),
                ));
            }
            if !server {
                let mut req = p.required;
                if ui
                    .add_enabled(
                        p.source.starts_with("https://"),
                        egui::Checkbox::new(&mut req, "Required"),
                    )
                    .changed()
                {
                    update = Some((
                        PluginUpdate {
                            required: Some(req),
                            ..PluginUpdate::default()
                        },
                        format!("{} saved.", p.name),
                    ));
                }
            }
        });
        if server {
            ui.label(RichText::new("May:").small().weak());
            for r in &p.requested {
                let mut on = p.granted.contains(r);
                if ui.checkbox(&mut on, perm_text(r)).changed() {
                    let mut g: Vec<String> =
                        p.granted.iter().filter(|x| *x != r).cloned().collect();
                    if on {
                        g.push(r.clone());
                    }
                    update = Some((
                        PluginUpdate {
                            granted: Some(g),
                            ..PluginUpdate::default()
                        },
                        format!("{} saved.", p.name),
                    ));
                }
            }
            let hooks = if p.hooks.is_empty() {
                "none".to_owned()
            } else {
                p.hooks.join(", ")
            };
            ui.label(
                RichText::new(format!(
                    "Runs: {hooks} · failures since start: {}",
                    p.faults
                ))
                .small()
                .weak(),
            );
        } else {
            ui.label(RichText::new("Asks members to let it:").small().weak());
            for r in &p.requested {
                ui.label(RichText::new(format!("  • {}", perm_text(r))).small());
            }
        }
        if let Some((u, note)) = update {
            let id = id.clone();
            self.change(&ctx, s, note, move |c| c.update_plugin(&id, &u).map(drop));
        }
        ui.horizontal(|ui| {
            if server && ui.button("Log").clicked() {
                let id = id.clone();
                self.run(&ctx, s, move |c| {
                    let l = c.plugin_log(&id);
                    Reply::Log(id, l)
                });
            }
            if self.confirm_remove.as_deref() == Some(id.as_str()) {
                ui.label("Remove it and everything it kept?");
                if ui.button("Remove").clicked() {
                    self.confirm_remove = None;
                    let id = id.clone();
                    let note = format!("{} removed.", p.name);
                    self.change(&ctx, s, note, move |c| c.remove_plugin(&id));
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_remove = None;
                }
            } else if ui.button("Remove…").clicked() {
                self.confirm_remove = Some(id.clone());
            }
        });
    }
}
