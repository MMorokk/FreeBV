//! Groups on a server (Servers window, Groups page): make a group for a
//! shop, add people, and share devices with it from the Devices page.

use std::collections::HashMap;

use egui::RichText;
use freebv_client::api::device::Id;
use freebv_client::api::group::{DeviceShare, Group, GroupList};
use freebv_client::{Client, ClientError};

use crate::servers_ui::{describe, poll, SavedServer, Task};

/// A change to run on the server before the list is reloaded.
type Act = Box<dyn FnOnce(&Client) -> Result<(), ClientError> + Send>;
/// The user's groups and the device's current shares.
type Loaded = Result<(Vec<Group>, Vec<DeviceShare>), ClientError>;

/// The Groups page of the selected server.
#[derive(Default)]
pub struct Groups {
    list: Vec<Group>,
    shown_for: Option<String>,
    task: Option<Task<Result<GroupList, ClientError>>>,
    error: Option<String>,
    new_name: String,
    /// The username typed under each group, by group id.
    add_name: HashMap<String, String>,
    /// A delete or leave waiting for a second click, by group id.
    confirm: Option<String>,
}

impl Groups {
    #[cfg(test)]
    pub(crate) fn test_busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn reset(&mut self) {
        *self = Groups::default();
    }

    /// Runs `f` and then reloads the list.
    fn run(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        f: impl FnOnce(&Client) -> Result<(), ClientError> + Send + 'static,
    ) {
        let c = match s.client() {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(describe(&e));
                return;
            }
        };
        self.error = None;
        self.shown_for = Some(s.address.clone());
        self.task = Some(Task::spawn(ctx, move || {
            f(&c)?;
            c.groups()
        }));
    }

    /// Loads the list for `s` if it isn't loaded yet.
    pub fn ensure(&mut self, ctx: &egui::Context, s: &SavedServer) {
        if self.shown_for.as_deref() != Some(s.address.as_str()) && self.task.is_none() {
            self.list.clear();
            self.run(ctx, s, |_| Ok(()));
        }
    }

    fn take(&mut self) {
        if let Some(r) = poll(&mut self.task) {
            match r {
                Ok(l) => self.list = l.groups,
                Err(e) => self.error = Some(describe(&e)),
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        self.take();
        let ctx = ui.ctx().clone();
        self.ensure(&ctx, s);
        let busy = self.task.is_some();
        ui.label(
            RichText::new(
                "A group shares devices with the people in it, like the technicians of a shop. \
                 Only members see a group.",
            )
            .weak(),
        );
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.new_name)
                    .hint_text("new group name")
                    .desired_width(200.0),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let name = self.new_name.trim().to_owned();
            if (ui
                .add_enabled(!busy && !name.is_empty(), egui::Button::new("Create group"))
                .clicked()
                || (enter && !name.is_empty()))
                && !busy
            {
                self.new_name.clear();
                self.run(&ctx, s, move |c| c.create_group(&name).map(drop));
            }
            if busy {
                ui.spinner();
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if self.list.is_empty() && !busy {
            ui.label(RichText::new("You are not in any group yet.").weak());
        }
        let me = s.username.clone();
        let mut act: Option<Act> = None;
        for g in &self.list {
            ui.add_space(6.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&g.name).strong());
                    ui.label(RichText::new(format!("owner {}", g.owner)).weak());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let owner = g.owner == me;
                        let label = if owner { "Delete group" } else { "Leave" };
                        let confirming = self.confirm.as_deref() == Some(g.id.as_str());
                        let text = if confirming {
                            format!("{label}: click again")
                        } else {
                            label.to_owned()
                        };
                        if ui.add_enabled(!busy, egui::Button::new(text)).clicked() {
                            if confirming {
                                let id = g.id.clone();
                                let me = me.clone();
                                act = Some(if owner {
                                    Box::new(move |c: &Client| c.delete_group(&id))
                                } else {
                                    Box::new(move |c: &Client| c.remove_member(&id, &me))
                                });
                                self.confirm = None;
                            } else {
                                self.confirm = Some(g.id.clone());
                            }
                        }
                    });
                });
                for m in &g.members {
                    ui.horizontal(|ui| {
                        let mut role = m.username.clone();
                        if m.username == g.owner {
                            role.push_str(" (owner)");
                        } else if m.manager {
                            role.push_str(" (manager)");
                        }
                        ui.label(role);
                        if g.you_manage && m.username != g.owner {
                            let (id, who) = (g.id.clone(), m.username.clone());
                            let flip = !m.manager;
                            let label = if m.manager {
                                "Not a manager"
                            } else {
                                "Make manager"
                            };
                            if ui
                                .add_enabled(!busy, egui::Button::new(label).small())
                                .clicked()
                            {
                                act = Some(Box::new(move |c: &Client| {
                                    c.set_member(&id, &who, flip).map(drop)
                                }));
                            }
                            let (id, who) = (g.id.clone(), m.username.clone());
                            if m.username != me
                                && ui
                                    .add_enabled(!busy, egui::Button::new("Remove").small())
                                    .clicked()
                            {
                                act = Some(Box::new(move |c: &Client| c.remove_member(&id, &who)));
                            }
                        }
                    });
                }
                if g.you_manage {
                    ui.horizontal(|ui| {
                        let name = self.add_name.entry(g.id.clone()).or_default();
                        ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("username")
                                .desired_width(160.0),
                        );
                        let who = name.trim().to_owned();
                        if ui
                            .add_enabled(!busy && !who.is_empty(), egui::Button::new("Add"))
                            .clicked()
                        {
                            name.clear();
                            let id = g.id.clone();
                            act = Some(Box::new(move |c: &Client| {
                                c.set_member(&id, &who, false).map(drop)
                            }));
                        }
                    });
                }
            });
        }
        if let Some(f) = act {
            self.run(&ctx, s, f);
        }
    }
}

/// The "Share…" dialog for one of the user's devices on a server.
pub struct ShareDialog {
    pub device: Id,
    pub name: String,
    server: SavedServer,
    /// Group id to `None` (not shared), `Some(false)` view, `Some(true)` edit.
    want: HashMap<String, Option<bool>>,
    have: HashMap<String, Option<bool>>,
    groups: Vec<Group>,
    task: Option<Task<Loaded>>,
    saving: Option<Task<Result<(), ClientError>>>,
    error: Option<String>,
    pub done: bool,
}

impl ShareDialog {
    pub fn new(ctx: &egui::Context, server: SavedServer, device: Id, name: String) -> Self {
        let mut d = ShareDialog {
            device,
            name,
            server,
            want: HashMap::new(),
            have: HashMap::new(),
            groups: Vec::new(),
            task: None,
            saving: None,
            error: None,
            done: false,
        };
        match d.server.client() {
            Ok(c) => {
                d.task = Some(Task::spawn(ctx, move || {
                    let g = c.groups()?.groups;
                    let info = c.device(&device)?;
                    Ok((g, info.shares))
                }));
            }
            Err(e) => d.error = Some(describe(&e)),
        }
        d
    }

    pub fn window(&mut self, ctx: &egui::Context) {
        if let Some(r) = poll(&mut self.task) {
            match r {
                Ok((groups, shares)) => {
                    self.groups = groups;
                    self.have = self
                        .groups
                        .iter()
                        .map(|g| {
                            let s = shares.iter().find(|s| s.group == g.id).map(|s| s.can_edit);
                            (g.id.clone(), s)
                        })
                        .collect();
                    self.want = self.have.clone();
                }
                Err(e) => self.error = Some(describe(&e)),
            }
        }
        if let Some(r) = poll(&mut self.saving) {
            match r {
                Ok(()) => self.done = true,
                Err(e) => self.error = Some(describe(&e)),
            }
        }
        let mut open = true;
        egui::Window::new(format!("Share {}", self.name))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                if self.task.is_some() {
                    ui.spinner();
                    return;
                }
                if self.groups.is_empty() && self.error.is_none() {
                    ui.label("You are not in any group. Make one on the Groups page first.");
                }
                for g in &self.groups {
                    let w = self.want.entry(g.id.clone()).or_default();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&g.name).strong());
                        ui.radio_value(w, None, "Not shared");
                        ui.radio_value(w, Some(false), "Can view")
                            .on_hover_text("Members can find, open and download it");
                        ui.radio_value(w, Some(true), "Can edit")
                            .on_hover_text("Members can also change its details and files");
                    });
                }
                if let Some(e) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                let changed = self.want != self.have;
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(changed && self.saving.is_none(), egui::Button::new("Save"))
                        .clicked()
                    {
                        self.save(ctx);
                    }
                    if self.saving.is_some() {
                        ui.spinner();
                    }
                });
            });
        if !open {
            self.done = true;
        }
    }

    fn save(&mut self, ctx: &egui::Context) {
        let c = match self.server.client() {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(describe(&e));
                return;
            }
        };
        let changes: Vec<(String, Option<bool>)> = self
            .want
            .iter()
            .filter(|(g, w)| self.have.get(*g) != Some(*w))
            .map(|(g, w)| (g.clone(), *w))
            .collect();
        let device = self.device;
        self.error = None;
        self.saving = Some(Task::spawn(ctx, move || {
            for (g, w) in changes {
                match w {
                    Some(edit) => c.share_device(&device, &g, edit)?,
                    None => c.unshare_device(&device, &g)?,
                }
            }
            Ok(())
        }));
    }
}
