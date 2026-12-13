//! The Admin window for a FreeBV_SRV server: settings, people, roles,
//! invites, join requests and the audit log. Every tab shows only what the
//! signed-in account may use; the server checks again on every call.
//!
//! Admin calls need a recent two-factor check. When the server asks for
//! one, the window asks for a code and the user repeats what they did.

use std::collections::BTreeMap;

use egui::RichText;
use freebv_client::api::admin::{AuditEntry, CreateUser, UpdateUser, UserSummary};
use freebv_client::api::auth::Me;
use freebv_client::api::join::{CreateInvite, Invite, InviteCreated, JoinRequest, JoinState};
use freebv_client::api::perm::{builtin, roles, Role};
use freebv_client::api::settings::{
    AllowedContent, CommunityLink, JoinMode, JoinQuestion, Settings, MIB,
};
use freebv_client::api::storage::{MoveState, StorageStatus, StorageTarget};
use freebv_client::api::ErrorCode;
use freebv_client::{Client, ClientError};

use crate::servers_ui::{describe, join_mode_text, poll, SavedServer, Task};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Settings,
    People,
    Roles,
    Invites,
    Joins,
    Submissions,
    Blocked,
    Ai,
    Plugins,
    Storage,
    Audit,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Settings => "Settings",
            Tab::People => "People",
            Tab::Roles => "Roles",
            Tab::Invites => "Invites",
            Tab::Joins => "Join requests",
            Tab::Submissions => "Submissions",
            Tab::Blocked => "Blocked files",
            Tab::Ai => "AI",
            Tab::Plugins => "Plugins",
            Tab::Storage => "Storage",
            Tab::Audit => "Audit log",
        }
    }
}

enum Reply {
    Settings(Result<Settings, ClientError>),
    Saved(Result<Settings, ClientError>),
    Users(Result<(Vec<UserSummary>, Vec<Role>), ClientError>),
    UserChanged(Result<UserSummary, ClientError>),
    Roles(Result<Vec<Role>, ClientError>),
    Invites(Result<(Vec<Invite>, Vec<Role>), ClientError>),
    InviteCreated(Result<InviteCreated, ClientError>),
    Joins(Result<(Vec<JoinRequest>, Vec<JoinQuestion>), ClientError>),
    Audit(Result<(Vec<AuditEntry>, bool), ClientError>),
    Checked(Result<(), ClientError>),
    Storage(Result<StorageStatus, ClientError>),
    StorageWorks(Result<(), ClientError>),
    Done(Result<(), ClientError>, Tab),
}

const AUDIT_PAGE: u32 = 100;

#[derive(Default)]
struct NewUser {
    username: String,
    password: String,
    role: String,
}

#[derive(Default)]
struct NewInvite {
    role: String,
    uses: u32,
    days: u32,
    note: String,
}

#[derive(Default)]
pub struct AdminUi {
    open: bool,
    me: Option<Me>,
    tab: Tab,
    task: Option<Task<Reply>>,
    error: Option<String>,
    notice: Option<String>,
    /// The server wants a two-factor code before admin work.
    need_code: bool,
    code: String,
    loaded: Option<Tab>,

    settings: Option<Settings>,
    edit: Option<Settings>,
    users: Vec<UserSummary>,
    roles: Vec<Role>,
    user_filter: String,
    new_user: NewUser,
    password_for: Option<(String, String)>,
    role_sel: Option<String>,
    role_edit: Vec<String>,
    new_role: String,
    invites: Vec<Invite>,
    new_invite: NewInvite,
    created: Option<String>,
    joins: Vec<JoinRequest>,
    questions: BTreeMap<String, String>,
    renamed: Option<String>,
    join_state: Option<JoinState>,
    join_msgs: BTreeMap<String, String>,
    audit: Vec<AuditEntry>,
    audit_more: bool,
    storage: Option<StorageStatus>,
    storage_form: StorageForm,
    /// The form's target passed a check and hasn't changed since.
    storage_checked: bool,
    storage_confirm: bool,
    storage_polled: f64,
    /// The review queue (it loads itself).
    review: crate::server_submissions::Submissions,
    blocked: crate::server_blocked::Blocked,
    ai: crate::server_ai_admin::AiAdminTab,
    plugins: crate::server_plugins_admin::PluginsTab,
}

#[derive(Default)]
struct StorageForm {
    s3: bool,
    folder: String,
    endpoint: String,
    bucket: String,
    region: String,
    key_id: String,
    secret: String,
    allow_http: bool,
    virtual_hosted: bool,
}

impl StorageForm {
    fn target(&self) -> StorageTarget {
        if self.s3 {
            StorageTarget::S3 {
                endpoint: self.endpoint.trim().to_owned(),
                bucket: self.bucket.trim().to_owned(),
                region: self.region.trim().to_owned(),
                access_key_id: self.key_id.trim().to_owned(),
                secret_access_key: self.secret.trim().to_owned(),
                allow_http: self.allow_http,
                virtual_hosted_style: self.virtual_hosted,
            }
        } else {
            StorageTarget::Local {
                folder: self.folder.trim().to_owned(),
            }
        }
    }
}

impl AdminUi {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        *self = AdminUi::default();
    }

    /// The server's new name, once, after the settings were saved.
    pub fn take_renamed(&mut self) -> Option<String> {
        self.renamed.take()
    }

    /// A submission a reviewer asked to open, if any.
    pub fn take_preview(
        &mut self,
    ) -> Option<(SavedServer, freebv_client::api::submission::Submission)> {
        self.review.take_preview()
    }

    pub fn open_for(&mut self, me: &Me) {
        let first = self.tabs_for(me).first().copied().unwrap_or_default();
        *self = AdminUi {
            open: true,
            me: Some(me.clone()),
            tab: first,
            review: crate::server_submissions::Submissions::queue(),
            new_invite: NewInvite {
                uses: 1,
                days: 7,
                ..Default::default()
            },
            ..Default::default()
        };
    }

    fn can(&self, p: &str) -> bool {
        self.me
            .as_ref()
            .is_some_and(|m| m.permissions.iter().any(|x| x == p))
    }

    fn tabs_for(&self, me: &Me) -> Vec<Tab> {
        let has = |p: &str| me.permissions.iter().any(|x| x == p);
        let mut v = Vec::new();
        if has(builtin::MANAGE_SETTINGS) {
            v.push(Tab::Settings);
        }
        if has(builtin::MANAGE_USERS) || has(builtin::MODERATE_USERS) {
            v.push(Tab::People);
        }
        if has(builtin::MANAGE_ROLES) {
            v.push(Tab::Roles);
        }
        if has(builtin::INVITE) || has(builtin::MANAGE_USERS) {
            v.push(Tab::Invites);
        }
        if has(builtin::REVIEW) {
            v.push(Tab::Joins);
            v.push(Tab::Submissions);
        }
        if has(builtin::MODERATE) {
            v.push(Tab::Blocked);
        }
        if has(builtin::AI_ADMIN) || has(builtin::AI_MODERATE) {
            v.push(Tab::Ai);
        }
        if has(builtin::MANAGE_PLUGINS) {
            v.push(Tab::Plugins);
        }
        if has(builtin::MANAGE_STORAGE) {
            v.push(Tab::Storage);
        }
        if has(builtin::AUDIT) {
            v.push(Tab::Audit);
        }
        v
    }

    fn run(
        &mut self,
        ctx: &egui::Context,
        server: &SavedServer,
        f: impl FnOnce(Client) -> Reply + Send + 'static,
    ) {
        match server.client() {
            Ok(c) => {
                self.error = None;
                self.notice = None;
                self.task = Some(Task::spawn(ctx, move || f(c)));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    fn load(&mut self, ctx: &egui::Context, server: &SavedServer, tab: Tab) {
        self.loaded = Some(tab);
        let state = self.join_state;
        let roles_too = self.can(builtin::MANAGE_ROLES) || self.can(builtin::MANAGE_USERS);
        match tab {
            Tab::Settings => self.run(ctx, server, |c| Reply::Settings(c.settings())),
            Tab::People => self.run(ctx, server, move |c| {
                Reply::Users(c.users().and_then(|u| {
                    // Moderators can't read roles; they can still suspend.
                    let r = if roles_too { c.roles()? } else { Vec::new() };
                    Ok((u, r))
                }))
            }),
            Tab::Roles => self.run(ctx, server, |c| Reply::Roles(c.roles())),
            Tab::Invites => self.run(ctx, server, move |c| {
                Reply::Invites(c.invites().map(|i| {
                    let r = if roles_too {
                        c.roles().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (i, r)
                }))
            }),
            Tab::Joins => self.run(ctx, server, move |c| {
                // The public info has the question texts; moderators can't
                // read the settings.
                Reply::Joins(
                    c.join_requests(state)
                        .map(|j| (j, c.info().map(|i| i.join_questions).unwrap_or_default())),
                )
            }),
            Tab::Storage => self.run(ctx, server, |c| Reply::Storage(c.storage())),
            Tab::Submissions => self.review.reset(),
            Tab::Blocked => self.blocked.reset(),
            Tab::Ai => self.ai.reset(),
            Tab::Plugins => self.plugins.reset(),
            Tab::Audit => self.run(ctx, server, |c| {
                Reply::Audit(c.audit(None, AUDIT_PAGE).map(|v| (v, false)))
            }),
        }
    }

    fn fail(&mut self, e: &ClientError) {
        if e.code() == Some(ErrorCode::TwoFactorRequired) {
            self.need_code = true;
            self.loaded = None;
        } else {
            self.error = Some(describe(e));
        }
    }

    fn take_reply(&mut self, ctx: &egui::Context, server: &SavedServer) {
        let Some(r) = poll(&mut self.task) else {
            return;
        };
        match r {
            Reply::Settings(Ok(s)) => {
                self.edit = Some(s.clone());
                self.settings = Some(s);
            }
            Reply::Saved(Ok(s)) => {
                self.renamed = Some(s.name.clone());
                self.edit = Some(s.clone());
                self.settings = Some(s);
                self.notice = Some("Saved.".into());
            }
            Reply::Users(Ok((u, r))) => {
                self.users = u;
                if !r.is_empty() {
                    self.roles = r;
                }
            }
            Reply::UserChanged(Ok(u)) => {
                if let Some(x) = self.users.iter_mut().find(|x| x.id == u.id) {
                    *x = u;
                } else {
                    self.users.push(u);
                }
                self.notice = Some("Saved.".into());
            }
            Reply::Roles(Ok(r)) => {
                self.roles = r;
                if let Some(sel) = self.role_sel.clone() {
                    self.pick_role(&sel);
                }
            }
            Reply::Invites(Ok((i, r))) => {
                self.invites = i;
                if !r.is_empty() {
                    self.roles = r;
                }
            }
            Reply::InviteCreated(Ok(c)) => {
                self.created = Some(c.token);
                self.invites.insert(0, c.invite);
                self.new_invite.note.clear();
            }
            Reply::Joins(Ok((j, q))) => {
                self.joins = j;
                self.questions = q.into_iter().map(|q| (q.id, q.text)).collect();
            }
            Reply::Audit(Ok((v, more))) => {
                self.audit_more = v.len() as u32 == AUDIT_PAGE;
                if more {
                    self.audit.extend(v);
                } else {
                    self.audit = v;
                }
            }
            Reply::Checked(Ok(())) => {
                self.need_code = false;
                self.code.clear();
                self.notice = Some("Thanks. Admin tools are unlocked for 12 hours.".into());
                let tab = self.tab;
                self.load(ctx, server, tab);
            }
            Reply::Done(Ok(()), tab) => self.load(ctx, server, tab),
            Reply::Storage(Ok(s)) => {
                self.storage_polled = ctx.input(|i| i.time);
                self.storage = Some(s);
            }
            Reply::StorageWorks(Ok(())) => {
                self.storage_checked = true;
                self.notice =
                    Some("It works: FreeBV could write, read and delete a file there.".into());
            }
            Reply::Checked(Err(e)) => {
                self.error = Some(if e.code() == Some(ErrorCode::Unauthenticated) {
                    describe(&e)
                } else {
                    "That code didn't work. Try the newest one.".into()
                });
            }
            Reply::Settings(Err(e))
            | Reply::Saved(Err(e))
            | Reply::Users(Err(e))
            | Reply::UserChanged(Err(e))
            | Reply::Roles(Err(e))
            | Reply::Invites(Err(e))
            | Reply::InviteCreated(Err(e))
            | Reply::Joins(Err(e))
            | Reply::Audit(Err(e))
            | Reply::Storage(Err(e))
            | Reply::StorageWorks(Err(e))
            | Reply::Done(Err(e), _) => self.fail(&e),
        }
    }

    fn pick_role(&mut self, name: &str) {
        self.role_sel = Some(name.to_owned());
        self.role_edit = self
            .roles
            .iter()
            .find(|r| r.name == name)
            .map(|r| {
                r.permissions
                    .iter()
                    .map(|p| p.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
    }

    pub fn window(&mut self, ctx: &egui::Context, server: &SavedServer) {
        self.take_reply(ctx, server);
        if !self.open {
            return;
        }
        let Some(me) = self.me.clone() else { return };
        let tabs = self.tabs_for(&me);
        if !self.need_code && self.loaded != Some(self.tab) && self.task.is_none() {
            let tab = self.tab;
            self.load(ctx, server, tab);
        }
        let title = format!(
            "Admin: {}",
            if server.name.is_empty() {
                &server.address
            } else {
                &server.name
            }
        );
        let mut open = true;
        egui::Window::new(title)
            .id(egui::Id::unique("server_admin"))
            .open(&mut open)
            .default_width(720.0)
            .default_height(640.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for t in &tabs {
                        if ui.selectable_label(self.tab == *t, t.label()).clicked()
                            && self.tab != *t
                        {
                            self.tab = *t;
                            self.error = None;
                            self.notice = None;
                        }
                    }
                    if self.task.is_some() {
                        ui.spinner();
                    } else if ui.small_button("Reload").clicked() {
                        self.loaded = None;
                    }
                });
                ui.separator();
                if let Some(n) = &self.notice {
                    ui.label(RichText::new(n).color(ui.visuals().warn_fg_color));
                }
                if let Some(e) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                if self.need_code {
                    self.code_ui(ui, server, me.two_factor);
                    return;
                }
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    Tab::Settings => self.settings_ui(ui, server),
                    Tab::People => self.people_ui(ui, server),
                    Tab::Roles => self.roles_ui(ui, server),
                    Tab::Invites => self.invites_ui(ui, server),
                    Tab::Joins => self.joins_ui(ui, server),
                    Tab::Submissions => self.review.ui(ui, server),
                    Tab::Blocked => self.blocked.ui(ui, server),
                    Tab::Ai => {
                        let admin = self.can(builtin::AI_ADMIN);
                        self.ai.ui(ui, server, admin);
                        if self.ai.take_needs_code() {
                            self.need_code = true;
                            self.loaded = None;
                        }
                    }
                    Tab::Plugins => {
                        self.plugins.ui(ui, server);
                        if self.plugins.take_needs_code() {
                            self.need_code = true;
                            self.loaded = None;
                        }
                    }
                    Tab::Storage => self.storage_ui(ui, server),
                    Tab::Audit => self.audit_ui(ui, server),
                });
            });
        if !open {
            self.close();
        }
    }

    fn code_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer, has_2fa: bool) {
        if !has_2fa {
            ui.label(
                "This server needs two-factor sign-in for admin work. Turn it on in the \
                 Servers window (under your account), then come back here.",
            );
            return;
        }
        ui.label("Enter a code from your authenticator app to use the admin tools.");
        let mut go = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.code).desired_width(120.0));
            go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            go |= ui
                .add_enabled(self.task.is_none(), egui::Button::new("Continue"))
                .clicked();
        });
        if go && self.task.is_none() {
            let code = self.code.trim().to_owned();
            self.run(ui.ctx(), server, move |c| {
                Reply::Checked(c.two_factor_check(&code))
            });
        }
    }

    // ------------------------------------------------------------ settings

    fn settings_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let role_names: Vec<String> = self.roles.iter().map(|r| r.name.clone()).collect();
        let Some(s) = self.edit.as_mut() else {
            ui.label("Loading…");
            return;
        };
        egui::Grid::new("srv_settings")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut s.name);
                ui.end_row();
                ui.label("Description");
                ui.add(egui::TextEdit::multiline(&mut s.description).desired_rows(2));
                ui.end_row();
                ui.label("Who can join");
                egui::ComboBox::from_id_salt("join_mode")
                    .selected_text(join_mode_text(s.join_mode))
                    .show_ui(ui, |ui| {
                        for m in [
                            JoinMode::Private,
                            JoinMode::PublicInviteOnly,
                            JoinMode::PublicWithApproval,
                            JoinMode::PublicOpen,
                        ] {
                            ui.selectable_value(&mut s.join_mode, m, join_mode_text(m));
                        }
                    });
                ui.end_row();
                if s.join_mode.is_public() {
                    ui.label("");
                    ui.checkbox(
                        &mut s.anonymous_read,
                        "People without an account can browse public files",
                    );
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(
                        &mut s.guest_submissions,
                        "People without an account can send boards for review",
                    );
                    ui.end_row();
                }
                ui.label("Allowed files");
                egui::ComboBox::from_id_salt("allowed")
                    .selected_text(match s.allowed_content {
                        AllowedContent::Everything => "Everything",
                        AllowedContent::OpenLicencesOnly => "Open licences only",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut s.allowed_content,
                            AllowedContent::Everything,
                            "Everything",
                        );
                        ui.selectable_value(
                            &mut s.allowed_content,
                            AllowedContent::OpenLicencesOnly,
                            "Open licences only",
                        );
                    });
                ui.end_row();
                ui.label("Rules");
                ui.add(
                    egui::TextEdit::multiline(&mut s.rules)
                        .desired_rows(3)
                        .hint_text("Optional. Shown before people join."),
                );
                ui.end_row();
                ui.label("New accounts get");
                egui::ComboBox::from_id_salt("default_role")
                    .selected_text(&s.default_role)
                    .show_ui(ui, |ui| {
                        for r in &role_names {
                            if r != roles::ADMIN {
                                ui.selectable_value(&mut s.default_role, r.clone(), r);
                            }
                        }
                    });
                ui.end_row();
                ui.label("Private files");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut s.private_files_enabled, "Allowed");
                    mb_drag(ui, &mut s.private_files_quota, 0, " MB each");
                });
                ui.end_row();
                ui.label("Private notes and readings");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut s.private_notes_enabled, "Allowed");
                    mb_drag(ui, &mut s.private_notes_quota, 0, " MB each");
                });
                ui.end_row();
                ui.label("Largest file");
                mb_drag(ui, &mut s.max_file_size, 1, " MB");
                ui.end_row();
                ui.label("Bonus space per approved submission");
                mb_drag(ui, &mut s.submission_bonus, 0, " MB");
                ui.end_row();
                ui.label("Submissions");
                ui.horizontal(|ui| {
                    mb_drag(ui, &mut s.submission_space, 0, " MB waiting each");
                    ui.add(
                        egui::DragValue::new(&mut s.open_submissions_per_user)
                            .range(0..=1000)
                            .suffix(" open at once"),
                    );
                });
                ui.end_row();
                ui.label("Keep rejected submissions");
                ui.add(
                    egui::DragValue::new(&mut s.rejected_keep_days)
                        .range(1..=3650)
                        .suffix(" days"),
                );
                ui.end_row();
                ui.label("Requests per address");
                ui.horizontal(|ui| {
                    let mut on = s.requests_per_minute > 0;
                    if ui.checkbox(&mut on, "Limited").changed() {
                        s.requests_per_minute = if on { 600 } else { 0 };
                    }
                    if on {
                        ui.add(
                            egui::DragValue::new(&mut s.requests_per_minute)
                                .range(30..=1_000_000)
                                .suffix(" per minute"),
                        );
                    }
                });
                ui.end_row();
                ui.label("Sign people out after");
                let mut days = s.session_idle_secs as f64 / 86_400.0;
                ui.add(
                    egui::DragValue::new(&mut days)
                        .range(0.05..=365.0)
                        .speed(0.1)
                        .suffix(" days unused"),
                );
                s.session_idle_secs = (days * 86_400.0).round() as u64;
                ui.end_row();
                ui.label("Members' invites");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.invites_per_month)
                            .range(0..=1000)
                            .suffix(" per month"),
                    );
                    ui.checkbox(
                        &mut s.user_invites_need_approval,
                        "need a moderator's approval",
                    );
                });
                ui.end_row();
                ui.label("Admin security");
                ui.checkbox(
                    &mut s.admin_two_factor,
                    "Admins and moderators must use two-factor sign-in",
                );
                ui.end_row();
            });

        if s.join_mode == JoinMode::PublicWithApproval {
            ui.add_space(8.0);
            ui.label(RichText::new("Join questions").strong());
            let mut remove = None;
            for (i, q) in s.join_questions.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut q.text)
                            .hint_text("Question")
                            .desired_width(280.0),
                    );
                    ui.checkbox(&mut q.required, "required");
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                let mut choices = q.choices.join(", ");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut choices)
                            .hint_text("Choices, separated by commas (empty: free text)")
                            .desired_width(400.0),
                    )
                    .changed()
                {
                    q.choices = choices
                        .split(',')
                        .map(|c| c.trim().to_owned())
                        .filter(|c| !c.is_empty())
                        .collect();
                }
            }
            if let Some(i) = remove {
                s.join_questions.remove(i);
            }
            if ui.button("Add a question").clicked() {
                let n = s.join_questions.len() + 1;
                s.join_questions.push(JoinQuestion {
                    id: format!("q{n}_{}", freebv_store::now()),
                    text: String::new(),
                    required: false,
                    choices: Vec::new(),
                });
            }
        }

        ui.add_space(8.0);
        ui.label(RichText::new("Community links").strong());
        ui.label(
            RichText::new(
                "Shown with the server, such as a Discord, Matrix room or forum. https only.",
            )
            .small()
            .weak(),
        );
        let mut remove = None;
        for (i, l) in s.community_links.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut l.label)
                        .hint_text("Label")
                        .desired_width(140.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut l.url)
                        .hint_text("https://…")
                        .desired_width(300.0),
                );
                if !l.is_valid() {
                    ui.colored_label(ui.visuals().warn_fg_color, "needs https://")
                        .on_hover_text("Needs a label and an https:// address");
                }
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            s.community_links.remove(i);
        }
        if ui.button("Add a link").clicked() {
            s.community_links.push(CommunityLink {
                label: String::new(),
                url: "https://".into(),
            });
        }

        ui.add_space(10.0);
        let changed = self.settings.as_ref() != Some(&*s);
        let invalid = s.validate().err();
        if let Some(e) = &invalid {
            ui.colored_label(ui.visuals().error_fg_color, e.to_string());
        }
        let mut save = false;
        let mut revert = false;
        ui.horizontal(|ui| {
            save = ui
                .add_enabled(
                    changed && invalid.is_none() && self.task.is_none(),
                    egui::Button::new("Save"),
                )
                .clicked();
            revert = ui
                .add_enabled(changed, egui::Button::new("Undo changes"))
                .clicked();
        });
        if save {
            let s = s.clone();
            self.run(ui.ctx(), server, move |c| Reply::Saved(c.set_settings(&s)));
        }
        if revert {
            self.edit = self.settings.clone();
        }
    }

    // -------------------------------------------------------------- people

    fn people_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let admin = self.can(builtin::MANAGE_USERS);
        let me_id = self.me.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label("Find");
            ui.text_edit_singleline(&mut self.user_filter);
            ui.label(format!("{} people", self.users.len()));
        });
        let filter = self.user_filter.trim().to_lowercase();
        let mut change: Option<(String, UpdateUser)> = None;
        let role_names: Vec<String> = self.roles.iter().map(|r| r.name.clone()).collect();
        egui::Grid::new("users")
            .striped(true)
            .num_columns(6)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Role");
                ui.strong("Two-factor");
                ui.strong("Last seen");
                ui.strong("Status");
                ui.strong("");
                ui.end_row();
                for u in &self.users {
                    if !filter.is_empty() && !u.username.to_lowercase().contains(&filter) {
                        continue;
                    }
                    ui.label(&u.username);
                    if admin && !role_names.is_empty() && u.id != me_id {
                        let mut role = u.role.clone();
                        egui::ComboBox::from_id_salt(("role", &u.id))
                            .selected_text(&role)
                            .show_ui(ui, |ui| {
                                for r in &role_names {
                                    ui.selectable_value(&mut role, r.clone(), r);
                                }
                            });
                        if role != u.role {
                            change = Some((
                                u.id.clone(),
                                UpdateUser {
                                    role: Some(role),
                                    ..Default::default()
                                },
                            ));
                        }
                    } else {
                        ui.label(&u.role);
                    }
                    ui.label(if u.two_factor { "on" } else { "off" });
                    ui.label(
                        u.last_seen
                            .map(|t| crate::jobs_ui::date(t.max(0) as u64))
                            .unwrap_or_else(|| "never".into()),
                    );
                    ui.label(if u.suspended { "suspended" } else { "active" });
                    ui.horizontal(|ui| {
                        if u.id == me_id {
                            ui.label(RichText::new("you").weak());
                            return;
                        }
                        let label = if u.suspended { "Unsuspend" } else { "Suspend" };
                        if ui.small_button(label).clicked() {
                            change = Some((
                                u.id.clone(),
                                UpdateUser {
                                    suspended: Some(!u.suspended),
                                    ..Default::default()
                                },
                            ));
                        }
                        if admin {
                            if u.two_factor
                                && ui
                                    .small_button("Reset two-factor")
                                    .on_hover_text("For someone who lost their authenticator")
                                    .clicked()
                            {
                                change = Some((
                                    u.id.clone(),
                                    UpdateUser {
                                        reset_two_factor: true,
                                        ..Default::default()
                                    },
                                ));
                            }
                            if ui.small_button("New password…").clicked() {
                                self.password_for = Some((u.id.clone(), String::new()));
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        if let Some((id, upd)) = change {
            self.run(ui.ctx(), server, move |c| {
                Reply::UserChanged(c.update_user(&id, &upd))
            });
        }

        if let Some((id, pw)) = &mut self.password_for {
            let name = self
                .users
                .iter()
                .find(|u| &u.id == id)
                .map(|u| u.username.clone())
                .unwrap_or_default();
            ui.add_space(8.0);
            let mut done = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.label(format!("New password for {name}"));
                ui.add(egui::TextEdit::singleline(pw).password(true));
                done = ui
                    .add_enabled(pw.len() >= 8, egui::Button::new("Set"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
            ui.label(
                RichText::new("This also signs them out everywhere.")
                    .small()
                    .weak(),
            );
            if done {
                let (id, pw) = (id.clone(), pw.clone());
                self.password_for = None;
                self.run(ui.ctx(), server, move |c| {
                    Reply::UserChanged(c.update_user(
                        &id,
                        &UpdateUser {
                            password: Some(pw),
                            ..Default::default()
                        },
                    ))
                });
            } else if cancel {
                self.password_for = None;
            }
        }

        if admin {
            ui.add_space(10.0);
            ui.label(RichText::new("Add a person").strong());
            let n = &mut self.new_user;
            let mut add = false;
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut n.username)
                        .hint_text("username")
                        .desired_width(140.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut n.password)
                        .hint_text("password")
                        .password(true)
                        .desired_width(140.0),
                );
                egui::ComboBox::from_id_salt("new_user_role")
                    .selected_text(if n.role.is_empty() {
                        "default role"
                    } else {
                        &n.role
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut n.role, String::new(), "default role");
                        for r in &role_names {
                            ui.selectable_value(&mut n.role, r.clone(), r);
                        }
                    });
                add = ui
                    .add_enabled(
                        !n.username.trim().is_empty() && n.password.len() >= 8,
                        egui::Button::new("Add"),
                    )
                    .clicked();
            });
            if add {
                let req = CreateUser {
                    username: n.username.trim().to_owned(),
                    password: n.password.clone(),
                    role: (!n.role.is_empty()).then(|| n.role.clone()),
                };
                *n = NewUser::default();
                self.run(ui.ctx(), server, move |c| {
                    Reply::UserChanged(c.create_user(&req))
                });
            }
        }
    }

    // --------------------------------------------------------------- roles

    fn roles_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            for r in &self.roles {
                let sel = self.role_sel.as_deref() == Some(r.name.as_str());
                if ui.selectable_label(sel, &r.name).clicked() {
                    pick = Some(r.name.clone());
                }
            }
        });
        if let Some(p) = pick {
            self.pick_role(&p);
        }
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_role)
                    .hint_text("new role name, e.g. trusted_uploader")
                    .desired_width(240.0),
            );
            let name = self.new_role.trim().to_lowercase();
            let ok = !name.is_empty() && !self.roles.iter().any(|r| r.name == name);
            if ui.add_enabled(ok, egui::Button::new("New role")).clicked() {
                self.role_sel = Some(name);
                self.role_edit = vec![builtin::READ.to_owned()];
                self.new_role.clear();
            }
        });
        ui.separator();
        let Some(name) = self.role_sel.clone() else {
            ui.label("Pick a role to see and change what it can do.");
            return;
        };
        let existing = self.roles.iter().find(|r| r.name == name).cloned();
        let locked = name == roles::ADMIN;
        ui.label(RichText::new(&name).heading());
        if locked {
            ui.label("The admin role always has every permission.");
        }
        let mut all: Vec<String> = builtin::ALL.iter().map(|s| (*s).to_owned()).collect();
        for p in &self.role_edit {
            if !all.contains(p) {
                // Permissions from plugins and newer servers.
                all.push(p.clone());
            }
        }
        for p in &all {
            let mut on = self.role_edit.contains(p);
            let r = ui.add_enabled(!locked, egui::Checkbox::new(&mut on, permission_text(p)));
            r.on_hover_text(p.as_str());
            if on != self.role_edit.contains(p) {
                if on {
                    self.role_edit.push(p.clone());
                } else {
                    self.role_edit.retain(|x| x != p);
                }
            }
        }
        if locked {
            return;
        }
        ui.add_space(8.0);
        let changed = existing.as_ref().is_none_or(|r| {
            let mut a: Vec<&str> = r.permissions.iter().map(|p| p.as_str()).collect();
            let mut b: Vec<&str> = self.role_edit.iter().map(String::as_str).collect();
            a.sort_unstable();
            b.sort_unstable();
            a != b
        });
        let mut save = false;
        let mut delete = false;
        ui.horizontal(|ui| {
            save = ui
                .add_enabled(
                    changed && self.task.is_none(),
                    egui::Button::new("Save role"),
                )
                .clicked();
            if existing.as_ref().is_some_and(|r| !r.builtin) {
                delete = ui.button("Delete role").clicked();
            }
        });
        if save {
            let perms = self.role_edit.clone();
            let n = name.clone();
            self.run(ui.ctx(), server, move |c| {
                Reply::Done(c.set_role(&n, perms).map(drop), Tab::Roles)
            });
        }
        if delete {
            self.role_sel = None;
            self.run(ui.ctx(), server, move |c| {
                Reply::Done(c.delete_role(&name), Tab::Roles)
            });
        }
    }

    // ------------------------------------------------------------- invites

    fn invites_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let unlimited = self.can(builtin::INVITE_UNLIMITED);
        let can_create = self.can(builtin::INVITE);
        if let Some(t) = self.created.clone() {
            ui.label(RichText::new("New invite").strong());
            ui.label(
                "Send this to the person you invite. It is shown only now; FreeBV and the \
                 server keep only a fingerprint of it.",
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new(&t).monospace());
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(t.clone());
                }
                if ui.button("Done").clicked() {
                    self.created = None;
                }
            });
            ui.label(
                RichText::new(format!(
                    "They add the server ({}) in FreeBV, choose Create an account and paste it.",
                    server.address
                ))
                .small()
                .weak(),
            );
            ui.separator();
        }
        if can_create {
            let n = &mut self.new_invite;
            let role_names: Vec<String> = self
                .roles
                .iter()
                .map(|r| r.name.clone())
                .filter(|r| r != roles::ADMIN)
                .collect();
            let mut create = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("Invite for");
                ui.add(
                    egui::DragValue::new(&mut n.uses)
                        .range(1..=100)
                        .suffix(" people"),
                );
                ui.label("valid");
                ui.add(
                    egui::DragValue::new(&mut n.days)
                        .range(1..=90)
                        .suffix(" days"),
                );
                if unlimited && !role_names.is_empty() {
                    ui.label("as");
                    egui::ComboBox::from_id_salt("invite_role")
                        .selected_text(if n.role.is_empty() {
                            "default role"
                        } else {
                            &n.role
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut n.role, String::new(), "default role");
                            for r in &role_names {
                                ui.selectable_value(&mut n.role, r.clone(), r);
                            }
                        });
                }
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut n.note)
                        .hint_text("Note for yourself, e.g. who it's for")
                        .desired_width(280.0),
                );
                create = ui
                    .add_enabled(self.task.is_none(), egui::Button::new("Create invite"))
                    .clicked();
            });
            if create {
                let req = CreateInvite {
                    role: (unlimited && !n.role.is_empty()).then(|| n.role.clone()),
                    uses: Some(n.uses.max(1)),
                    expires_in: Some(u64::from(n.days.max(1)) * 86_400),
                    note: n.note.trim().to_owned(),
                };
                self.run(ui.ctx(), server, move |c| {
                    Reply::InviteCreated(c.create_invite(&req))
                });
            }
            ui.separator();
        }
        let now = freebv_store::now() as i64;
        let mut delete = None;
        if self.invites.is_empty() {
            ui.label("No invites yet.");
        }
        egui::Grid::new("invites")
            .striped(true)
            .num_columns(6)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                if !self.invites.is_empty() {
                    ui.strong("Note");
                    ui.strong("Role");
                    ui.strong("Uses left");
                    ui.strong("Expires");
                    ui.strong("By");
                    ui.strong("");
                    ui.end_row();
                }
                for i in &self.invites {
                    let dead = i.uses_left == 0 || i.expires <= now;
                    let t = |s: &str| {
                        if dead {
                            RichText::new(s).weak()
                        } else {
                            RichText::new(s)
                        }
                    };
                    ui.label(t(if i.note.is_empty() { "—" } else { &i.note }));
                    ui.label(t(&if i.needs_approval {
                        format!("{} (reviewed)", i.role)
                    } else {
                        i.role.clone()
                    }));
                    ui.label(t(&i.uses_left.to_string()));
                    ui.label(t(&if i.expires <= now {
                        "expired".to_owned()
                    } else {
                        crate::jobs_ui::date(i.expires.max(0) as u64)
                    }));
                    ui.label(t(&i.created_by));
                    if ui.small_button("Delete").clicked() {
                        delete = Some(i.id.clone());
                    }
                    ui.end_row();
                }
            });
        if let Some(id) = delete {
            self.run(ui.ctx(), server, move |c| {
                Reply::Done(c.delete_invite(&id), Tab::Invites)
            });
        }
    }

    // --------------------------------------------------------------- joins

    fn joins_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let before = self.join_state;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.join_state, None, "Waiting");
            ui.selectable_value(&mut self.join_state, Some(JoinState::Approved), "Approved");
            ui.selectable_value(&mut self.join_state, Some(JoinState::Declined), "Declined");
        });
        if before != self.join_state {
            self.loaded = None;
            return;
        }
        ui.separator();
        if self.joins.is_empty() {
            ui.label(if self.join_state.is_none() {
                "No one is waiting."
            } else {
                "Nothing here."
            });
            return;
        }
        let questions = &self.questions;
        let mut decide = None;
        for j in &self.joins {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.strong(&j.username);
                    ui.label(RichText::new(crate::jobs_ui::date(j.created.max(0) as u64)).weak());
                    if let Some(by) = &j.invited_by {
                        ui.label(format!("invited by {by}"));
                    }
                });
                for (k, v) in &j.answers {
                    let q = questions.get(k).map_or(k.as_str(), String::as_str);
                    ui.label(RichText::new(q).weak());
                    ui.label(v);
                }
                if !j.note.is_empty() {
                    ui.label(RichText::new("Note").weak());
                    ui.label(&j.note);
                }
                if j.state == JoinState::Pending {
                    let msg = self.join_msgs.entry(j.id.clone()).or_default();
                    ui.add(
                        egui::TextEdit::singleline(msg)
                            .hint_text("Message to them (optional)")
                            .desired_width(320.0),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Approve").clicked() {
                            decide = Some((j.id.clone(), true, msg.clone()));
                        }
                        if ui.button("Decline").clicked() {
                            decide = Some((j.id.clone(), false, msg.clone()));
                        }
                    });
                }
            });
        }
        if let Some((id, ok, msg)) = decide {
            self.join_msgs.remove(&id);
            self.run(ui.ctx(), server, move |c| {
                Reply::Done(c.review_join(&id, ok, &msg).map(drop), Tab::Joins)
            });
        }
    }

    // ------------------------------------------------------------- storage

    fn storage_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let Some(st) = self.storage.clone() else {
            ui.label("Loading…");
            return;
        };
        let copying = st
            .last_move
            .as_ref()
            .is_some_and(|m| m.state == MoveState::Copying);
        if copying {
            // Follow the progress.
            let now = ui.input(|i| i.time);
            if self.task.is_none() && now - self.storage_polled > 1.0 {
                self.loaded = None;
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        ui.label(RichText::new("Files are kept in").strong());
        ui.label(format!(
            "{}: {}",
            if st.current.kind == "s3" {
                "S3 bucket"
            } else {
                "Folder on the server"
            },
            st.current.location
        ));
        ui.label(format!(
            "{} files, {} stored{}",
            st.blobs,
            crate::device_ui::human_size(st.stored_bytes),
            if st.chosen_in_app {
                " · chosen here (overrides the config file)"
            } else {
                ""
            }
        ));

        if let Some(m) = &st.last_move {
            ui.add_space(8.0);
            let head = if m.state == MoveState::Copying {
                "Moving files to"
            } else {
                "Last move, to"
            };
            ui.label(RichText::new(format!("{head} {}", m.target.location)).strong());
            let frac = if m.total == 0 {
                if m.state == MoveState::Copying {
                    0.0
                } else {
                    1.0
                }
            } else {
                m.copied as f32 / m.total as f32
            };
            ui.add(egui::ProgressBar::new(frac).text(format!(
                "{} of {} files, {}",
                m.copied,
                m.total,
                crate::device_ui::human_size(m.bytes_copied)
            )));
            match m.state {
                MoveState::Copying => {
                    ui.label(
                        "Copying and checking every file. The server keeps working meanwhile.",
                    );
                    if ui.button("Cancel").clicked() {
                        self.run(ui.ctx(), server, |c| {
                            Reply::Done(c.storage_cancel(), Tab::Storage)
                        });
                    }
                }
                MoveState::Done => {
                    ui.label(
                        "Done: every file was copied and checked, and the server now uses the \
                         new place. The old copies are still there; delete them when you are \
                         happy.",
                    );
                }
                MoveState::Cancelled => {
                    ui.label("Cancelled. The server still uses the old place.");
                }
                MoveState::Failed => {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("Failed: {}. The server still uses the old place.", m.error),
                    );
                }
            }
        }
        if copying {
            return;
        }

        ui.add_space(12.0);
        ui.label(RichText::new("Move files to another place").strong());
        let f = &mut self.storage_form;
        let before = (f.s3, f.target());
        ui.horizontal(|ui| {
            ui.radio_value(&mut f.s3, false, "A folder on the server");
            ui.radio_value(&mut f.s3, true, "An S3-compatible bucket");
        });
        if f.s3 {
            egui::Grid::new("s3_form").num_columns(2).show(ui, |ui| {
                ui.label("Endpoint");
                ui.add(
                    egui::TextEdit::singleline(&mut f.endpoint)
                        .hint_text("https://fsn1.your-objectstorage.com (empty for AWS)")
                        .desired_width(340.0),
                );
                ui.end_row();
                ui.label("Bucket");
                ui.text_edit_singleline(&mut f.bucket);
                ui.end_row();
                ui.label("Region");
                ui.add(
                    egui::TextEdit::singleline(&mut f.region)
                        .hint_text("fsn1, auto, eu-central-1…"),
                );
                ui.end_row();
                ui.label("Access key id");
                ui.text_edit_singleline(&mut f.key_id);
                ui.end_row();
                ui.label("Secret key");
                ui.add(egui::TextEdit::singleline(&mut f.secret).password(true));
                ui.end_row();
            });
            ui.checkbox(
                &mut f.virtual_hosted,
                "Bucket in the host name (some providers need it)",
            );
            ui.checkbox(
                &mut f.allow_http,
                "Allow plain http (only for a bucket on the server's own network)",
            );
            ui.label(
                RichText::new(
                    "Use a private bucket. The key is sent to the server over its encrypted \
                     connection and stored there; FreeBV never shows it again.",
                )
                .small()
                .weak(),
            );
        } else {
            ui.horizontal(|ui| {
                ui.label("Folder name");
                ui.add(
                    egui::TextEdit::singleline(&mut f.folder)
                        .hint_text("blobs-2027")
                        .desired_width(200.0),
                );
            });
            ui.label(
                RichText::new("Inside the server's data folder. Letters, digits, - and _ only.")
                    .small()
                    .weak(),
            );
        }
        let target = f.target();
        if (f.s3, target.clone()) != before {
            self.storage_checked = false;
            self.storage_confirm = false;
        }
        let invalid = target.validate().err();
        let untouched = if f.s3 {
            f.bucket.is_empty() && f.key_id.is_empty() && f.secret.is_empty()
        } else {
            f.folder.is_empty()
        };
        if let (Some(e), false) = (invalid, untouched) {
            ui.label(RichText::new(e).small().color(ui.visuals().warn_fg_color));
        }
        let busy = self.task.is_some();
        let mut check = false;
        let mut go = false;
        ui.horizontal(|ui| {
            check = ui
                .add_enabled(invalid.is_none() && !busy, egui::Button::new("Check"))
                .on_hover_text("Write, read back and delete a small test file there")
                .clicked();
            if self.storage_confirm {
                ui.label(format!(
                    "Copy {} files ({}) there and switch?",
                    st.blobs,
                    crate::device_ui::human_size(st.stored_bytes)
                ));
                go = ui.add_enabled(!busy, egui::Button::new("Move")).clicked();
                if ui.button("Not now").clicked() {
                    self.storage_confirm = false;
                }
            } else if ui
                .add_enabled(
                    invalid.is_none() && self.storage_checked && !busy,
                    egui::Button::new("Move files…"),
                )
                .on_disabled_hover_text("Check the place first")
                .clicked()
            {
                self.storage_confirm = true;
            }
        });
        if check {
            let t = target.clone();
            self.run(ui.ctx(), server, move |c| {
                Reply::StorageWorks(c.storage_test(&t))
            });
        }
        if go {
            self.storage_confirm = false;
            self.storage_checked = false;
            self.run(ui.ctx(), server, move |c| {
                Reply::Done(c.storage_move(&target).map(drop), Tab::Storage)
            });
        }
    }

    // --------------------------------------------------------------- audit

    fn audit_ui(&mut self, ui: &mut egui::Ui, server: &SavedServer) {
        let names: BTreeMap<&str, &str> = self
            .users
            .iter()
            .map(|u| (u.id.as_str(), u.username.as_str()))
            .collect();
        egui::Grid::new("audit")
            .striped(true)
            .num_columns(4)
            .spacing([10.0, 3.0])
            .show(ui, |ui| {
                ui.strong("When");
                ui.strong("Who");
                ui.strong("What");
                ui.strong("Details");
                ui.end_row();
                for e in &self.audit {
                    ui.label(crate::jobs_ui::date(e.at.max(0) as u64));
                    ui.label(
                        e.actor
                            .as_deref()
                            .map(|a| names.get(a).copied().unwrap_or(a))
                            .unwrap_or("server"),
                    );
                    ui.label(&e.action);
                    let d = if e.target.is_empty() {
                        e.detail.clone()
                    } else if e.detail.is_empty() {
                        e.target.clone()
                    } else {
                        format!("{} {}", e.target, e.detail)
                    };
                    ui.label(d);
                    ui.end_row();
                }
            });
        if self.audit_more
            && ui
                .add_enabled(self.task.is_none(), egui::Button::new("Older…"))
                .clicked()
        {
            let before = self.audit.last().map(|e| e.id);
            self.run(ui.ctx(), server, move |c| {
                Reply::Audit(c.audit(before, AUDIT_PAGE).map(|v| (v, true)))
            });
        }
    }
}

#[cfg(test)]
impl AdminUi {
    pub(crate) fn test_tab(&mut self, t: Tab) {
        self.tab = t;
    }
    pub(crate) fn test_ai_busy(&self) -> bool {
        self.ai.test_busy()
    }

    pub(crate) fn test_busy(&self) -> bool {
        self.task.is_some() || self.review.test_busy() || self.blocked.test_busy()
    }
    pub(crate) fn test_review_names(&self) -> Vec<String> {
        self.review.test_names()
    }
    pub(crate) fn test_review_preview(&mut self, s: &SavedServer) {
        self.review.test_preview(s);
    }
    pub(crate) fn test_review_pick(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        name: &str,
    ) -> bool {
        self.review.test_pick(ctx, s, name)
    }
    pub(crate) fn test_error(&self) -> Option<String> {
        self.error.clone()
    }
}

/// A size in bytes edited in whole MB. Leaves sizes that aren't whole MB
/// alone until the user changes them.
fn mb_drag(ui: &mut egui::Ui, bytes: &mut u64, min_mb: u64, suffix: &str) {
    let mut m = *bytes / MIB;
    if ui
        .add(
            egui::DragValue::new(&mut m)
                .range(min_mb..=10_000_000)
                .suffix(suffix),
        )
        .changed()
    {
        *bytes = m.max(min_mb) * MIB;
    }
}

/// Plain words for a permission.
fn permission_text(p: &str) -> String {
    let s = match p {
        builtin::READ => "Read and download files",
        builtin::SUBMIT => "Submit files and notes for review",
        builtin::UPLOAD => "Publish files without review",
        builtin::PRIVATE_FILES => "Keep private files",
        builtin::PRIVATE_NOTES => "Keep private notes and readings",
        builtin::REVIEW => "Review submissions and join requests",
        builtin::MODERATE => "Edit and remove anyone's content",
        builtin::MODERATE_USERS => "Suspend people",
        builtin::INVITE => "Invite people (monthly limit)",
        builtin::INVITE_UNLIMITED => "Invite without limit, choose their role",
        builtin::MANAGE_USERS => "Manage people and their roles",
        builtin::MANAGE_ROLES => "Create and change roles",
        builtin::MANAGE_SETTINGS => "Change server settings",
        builtin::MANAGE_STORAGE => "Move stored files to another place",
        builtin::AUDIT => "Read the audit log",
        builtin::AI_USE => "Use AI help paid for by this server",
        builtin::AI_MODERATE => "Block people from AI help and give or take their credits",
        builtin::AI_ADMIN => "Change AI help settings and the server's API key",
        builtin::MANAGE_PLUGINS => "Install, set up and remove plugins",
        other => return other.to_owned(),
    };
    s.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(perms: &[&str]) -> Me {
        Me {
            id: "1".into(),
            username: "m".into(),
            role: "x".into(),
            permissions: perms.iter().map(|s| (*s).to_owned()).collect(),
            private_files_used: 0,
            private_files_quota: 0,
            private_notes_used: 0,
            private_notes_quota: 0,
            two_factor: true,
        }
    }

    #[test]
    fn tabs_follow_permissions() {
        let a = AdminUi::default();
        assert_eq!(
            a.tabs_for(&me(builtin::ALL)),
            vec![
                Tab::Settings,
                Tab::People,
                Tab::Roles,
                Tab::Invites,
                Tab::Joins,
                Tab::Submissions,
                Tab::Blocked,
                Tab::Ai,
                Tab::Plugins,
                Tab::Storage,
                Tab::Audit
            ]
        );
        assert_eq!(
            a.tabs_for(&me(&[builtin::REVIEW, builtin::MODERATE_USERS])),
            vec![Tab::People, Tab::Joins, Tab::Submissions]
        );
        assert_eq!(a.tabs_for(&me(&[builtin::INVITE])), vec![Tab::Invites]);
        assert_eq!(a.tabs_for(&me(&[builtin::AI_MODERATE])), vec![Tab::Ai]);
        assert!(a.tabs_for(&me(&[builtin::AI_USE])).is_empty());
    }

    #[test]
    fn every_builtin_permission_has_words() {
        for p in builtin::ALL {
            assert_ne!(permission_text(p), *p, "{p}");
        }
        assert_eq!(permission_text("plugin.x.run"), "plugin.x.run");
    }
}
