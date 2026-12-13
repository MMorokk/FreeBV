//! The Servers window: FreeBV_SRV servers the user has added, signing in,
//! creating an account, two-factor sign-in, and the way into the Admin
//! window.
//!
//! Network calls never run on the UI thread: each one is a [`Task`] on its
//! own thread, polled every frame. Passwords are never saved; the session
//! token is, in `servers.json` next to the other FreeBV data, readable only
//! by the user on Unix.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use egui::{Color32, RichText};
use freebv_client::api::auth::{Me, TwoFactorSecret};
use freebv_client::api::info::ServerInfo;
use freebv_client::api::join::{JoinState, JoinStatus, SignupRequest, SignupResult};
use freebv_client::api::perm::builtin;
use freebv_client::api::settings::JoinMode;
use freebv_client::api::ErrorCode;
use freebv_client::{Client, ClientError, Probe, Trust};
use serde::{Deserialize, Serialize};

use crate::admin_ui::AdminUi;

/// A background call. Dropping it abandons the result.
pub struct Task<T>(Receiver<T>);

impl<T: Send + 'static> Task<T> {
    pub fn spawn(ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
        Task(rx)
    }
}

/// Takes the result of a finished task, leaving `None` behind.
pub fn poll<T>(t: &mut Option<Task<T>>) -> Option<T> {
    let r = t.as_ref()?.0.try_recv();
    match r {
        Ok(v) => {
            *t = None;
            Some(v)
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => None,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            *t = None;
            None
        }
    }
}

/// A short, human message for a failed call.
pub fn describe(e: &ClientError) -> String {
    match e {
        ClientError::Api(a) => match a.code {
            ErrorCode::Unauthenticated => {
                "You are signed out, or the session expired. Sign in again.".into()
            }
            ErrorCode::Forbidden => format!("Not allowed: {}", a.message),
            ErrorCode::RateLimited => "Too many tries. Wait a minute and try again.".into(),
            ErrorCode::TwoFactorRequired => "Enter a code from your authenticator app.".into(),
            _ => a.message.clone(),
        },
        ClientError::CertificateChanged => "The server's certificate changed since you added it. \
             This can mean someone is intercepting the connection. If the server's admin \
             replaced the certificate on purpose, remove the server and add it again."
            .into(),
        ClientError::Http(e) if e.is_connect() || e.is_timeout() => {
            "Can't reach the server. Check the address and that it is running.".into()
        }
        other => other.to_string(),
    }
}

fn is_code(e: &ClientError, code: ErrorCode) -> bool {
    e.code() == Some(code)
}

// ------------------------------------------------------------------ saved

/// A server in the user's list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedServer {
    /// `https://host:port`.
    pub address: String,
    /// The name the server gave when added; refreshed on every visit.
    pub name: String,
    /// SHA-256 of the certificate the user confirmed, for self-signed
    /// servers. `None` trusts the system's certificate authorities.
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub username: String,
    /// The session token while signed in.
    #[serde(default)]
    pub token: Option<String>,
    /// A join request waiting for review.
    #[serde(default)]
    pub pending: Option<PendingJoin>,
    /// Keep notes and readings in sync with this server.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingJoin {
    pub username: String,
    pub check_token: String,
}

impl SavedServer {
    pub fn trust(&self) -> Trust {
        match &self.fingerprint {
            Some(f) => Trust::Pinned(f.clone()),
            None => Trust::System,
        }
    }

    pub fn client(&self) -> Result<Client, ClientError> {
        let c = Client::new(&self.address, self.trust())?;
        Ok(match &self.token {
            Some(t) => c.with_token(t.clone()),
            None => c,
        })
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ServerList {
    #[serde(default)]
    pub servers: Vec<SavedServer>,
}

impl ServerList {
    pub fn load(path: &Path) -> ServerList {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        freebv_store::write_atomic(path, &data)?;
        restrict(path)
    }
}

/// Session tokens are in the file: keep other users out.
#[cfg(unix)]
fn restrict(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict(_path: &Path) -> std::io::Result<()> {
    // %APPDATA% is per-user already.
    Ok(())
}

// ------------------------------------------------------------------ state

#[derive(Default)]
struct AddForm {
    address: String,
    probing: Option<Task<Result<Probe, ClientError>>>,
    probe: Option<Probe>,
    confirmed: bool,
    error: Option<String>,
    /// The fingerprint a signed server list gives for this server.
    listed_fp: Option<String>,
    /// Servers that announced themselves on this network.
    lan: Vec<freebv_client::LanServer>,
    lan_task: Option<Task<Result<Vec<freebv_client::LanServer>, ClientError>>>,
    lan_searched: bool,
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum AuthTab {
    #[default]
    SignIn,
    Join,
    Setup,
}

#[derive(Default)]
struct AuthForm {
    tab: AuthTab,
    username: String,
    password: String,
    password2: String,
    code: String,
    needs_code: bool,
    invite: String,
    note: String,
    answers: std::collections::BTreeMap<String, String>,
    setup_token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Probe,
    AddServer,
    SignIn,
    Setup,
    /// Continue without an account, to send things for review.
    Guest,
    TwoFactorBegin,
    TwoFactorEnable,
    TwoFactorDisable,
}

enum Reply {
    Info(Result<ServerInfo, ClientError>),
    Me(Result<Me, ClientError>),
    SignedIn(Result<(Me, String), ClientError>),
    SignedUp(Result<(SignupResult, Option<Me>), ClientError>),
    JoinStatus(Result<JoinStatus, ClientError>),
    SignedOut,
    TwoFactorBegun(Result<TwoFactorSecret, ClientError>),
    TwoFactorChanged(Result<Me, ClientError>),
}

/// Two-factor setup or removal on the account page.
#[derive(Default)]
struct TwoFactorForm {
    password: String,
    code: String,
    secret: Option<TwoFactorSecret>,
    qr: Option<egui::TextureHandle>,
}

#[derive(Default)]
pub struct ServersUi {
    pub open: bool,
    /// Where the list is saved; `None` keeps it for this session only.
    pub path: Option<PathBuf>,
    pub list: ServerList,
    loaded: bool,
    selected: Option<usize>,
    adding: bool,
    add: AddForm,
    auth: AuthForm,
    two_factor: TwoFactorForm,
    info: Option<ServerInfo>,
    me: Option<Me>,
    task: Option<Task<Reply>>,
    error: Option<String>,
    notice: Option<String>,
    confirm_remove: bool,
    pub admin: AdminUi,
    /// The selected server's devices.
    pub browse: crate::server_devices::Browse,
    /// The selected server's groups.
    pub groups: crate::server_groups::Groups,
    /// What the user sent for review on the selected server.
    pub submissions: crate::server_submissions::Submissions,
    page: Page,
    /// Notes sync state per server, kept up to date by the app.
    pub sync_status: std::collections::HashMap<String, crate::notes_sync::Status>,
    /// Servers the user asked to sync now; taken by the app.
    pub sync_now: Vec<SavedServer>,
    /// The user asked for the Browse servers window; taken by the app.
    pub want_browser: bool,
    /// Installed plugins (id, version), kept up to date by the app.
    pub installed_plugins: std::collections::BTreeMap<String, String>,
    /// A plugin the user wants from a server; taken by the app.
    pub want_plugin: Option<(SavedServer, freebv_client::api::info::PluginRef)>,
    /// Servers taken off the list; the app removes their plugins.
    pub removed: Vec<String>,
}

/// What the page of a signed-in server shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Devices,
    Groups,
    Submissions,
    Account,
}

impl ServersUi {
    pub fn show(&mut self) {
        self.open = true;
        self.ensure_loaded();
    }

    fn ensure_loaded(&mut self) {
        if !self.loaded {
            if let Some(p) = &self.path {
                self.list = ServerList::load(p);
            }
            self.loaded = true;
        }
    }

    fn save(&mut self) {
        if let Some(p) = &self.path {
            if let Err(e) = self.list.save(p) {
                self.error = Some(format!("Couldn't save the server list: {e}"));
            }
        }
    }

    fn current(&self) -> Option<&SavedServer> {
        self.selected.and_then(|i| self.list.servers.get(i))
    }

    fn current_mut(&mut self) -> Option<&mut SavedServer> {
        self.selected.and_then(|i| self.list.servers.get_mut(i))
    }

    fn busy(&self) -> bool {
        self.task.is_some() || self.add.probing.is_some()
    }

    /// Runs `f` with a client for the selected server.
    fn run(&mut self, ctx: &egui::Context, f: impl FnOnce(Client) -> Reply + Send + 'static) {
        let Some(s) = self.current() else { return };
        match s.client() {
            Ok(c) => {
                self.error = None;
                self.notice = None;
                self.task = Some(Task::spawn(ctx, move || f(c)));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    fn select(&mut self, ctx: &egui::Context, i: usize) {
        self.selected = Some(i);
        self.adding = false;
        self.info = None;
        self.me = None;
        self.error = None;
        self.notice = None;
        self.confirm_remove = false;
        self.auth = AuthForm::default();
        self.two_factor = TwoFactorForm::default();
        self.task = None;
        self.browse.reset();
        self.groups.reset();
        self.submissions.reset();
        if let Some(s) = self.current().cloned() {
            self.auth.username = s.username;
            let signed_in = s.token.is_some();
            let pending = s.pending;
            if signed_in {
                self.run(ctx, |c| Reply::Me(c.me()));
            } else if let Some(p) = pending {
                self.run(ctx, move |c| {
                    Reply::JoinStatus(c.join_status(&p.check_token))
                });
            } else {
                self.run(ctx, |c| Reply::Info(c.info()));
            }
        }
    }

    fn take_reply(&mut self, ctx: &egui::Context) {
        let Some(r) = poll(&mut self.task) else {
            return;
        };
        match r {
            Reply::Info(Ok(i)) => {
                if let Some(s) = self.current_mut() {
                    s.name.clone_from(&i.name);
                }
                if i.needs_setup {
                    self.auth.tab = AuthTab::Setup;
                }
                self.info = Some(i);
                self.save();
            }
            Reply::Me(Ok(m)) => {
                self.me = Some(m);
                // Also refresh the server's name and links.
                self.run(ctx, |c| Reply::Info(c.info()));
            }
            Reply::Me(Err(e)) if is_code(&e, ErrorCode::Unauthenticated) => {
                if let Some(s) = self.current_mut() {
                    s.token = None;
                }
                self.save();
                self.notice = Some("Your session ended. Sign in again.".into());
                self.run(ctx, |c| Reply::Info(c.info()));
            }
            Reply::SignedIn(Ok((me, token))) => {
                if let Some(s) = self.current_mut() {
                    s.username.clone_from(&me.username);
                    s.token = Some(token);
                    s.pending = None;
                }
                self.auth = AuthForm::default();
                self.me = Some(me);
                self.save();
            }
            Reply::SignedIn(Err(e)) if is_code(&e, ErrorCode::TwoFactorRequired) => {
                if self.auth.needs_code && !self.auth.code.is_empty() {
                    self.error = Some("That code didn't work. Try the newest one.".into());
                }
                self.auth.needs_code = true;
                self.auth.code.clear();
            }
            Reply::SignedUp(Ok((SignupResult::Account(s), me))) => {
                if let Some(cur) = self.current_mut() {
                    cur.username.clone_from(&s.user.username);
                    cur.token = Some(s.token);
                    cur.pending = None;
                }
                self.me = me.or(Some(s.user));
                self.auth = AuthForm::default();
                self.save();
            }
            Reply::SignedUp(Ok((SignupResult::Pending { check_token }, _))) => {
                let username = self.auth.username.clone();
                if let Some(cur) = self.current_mut() {
                    cur.username.clone_from(&username);
                    cur.pending = Some(PendingJoin {
                        username,
                        check_token,
                    });
                }
                self.auth = AuthForm::default();
                self.notice = Some(
                    "Your request was sent. A moderator will review it; check back here later."
                        .into(),
                );
                self.save();
            }
            Reply::JoinStatus(Ok(js)) => {
                let username = self
                    .current()
                    .and_then(|s| s.pending.as_ref())
                    .map(|p| p.username.clone())
                    .unwrap_or_default();
                match js.state {
                    JoinState::Pending => {
                        self.notice = Some("Your join request is still waiting for review.".into())
                    }
                    JoinState::Approved => {
                        if let Some(s) = self.current_mut() {
                            s.pending = None;
                        }
                        self.auth.username = username;
                        self.notice = Some(if js.message.is_empty() {
                            "Your request was approved. Sign in with the password you chose.".into()
                        } else {
                            format!(
                                "Your request was approved: “{}”. Sign in with the password you chose.",
                                js.message
                            )
                        });
                        self.save();
                    }
                    JoinState::Declined => {
                        if let Some(s) = self.current_mut() {
                            s.pending = None;
                        }
                        self.notice = Some(if js.message.is_empty() {
                            "Your join request was declined.".into()
                        } else {
                            format!("Your join request was declined: “{}”", js.message)
                        });
                        self.save();
                    }
                }
                self.run(ctx, |c| Reply::Info(c.info()));
            }
            Reply::SignedOut => {
                if let Some(s) = self.current_mut() {
                    s.token = None;
                }
                self.me = None;
                self.admin.close();
                self.browse.reset();
                self.groups.reset();
                self.submissions.reset();
                self.save();
                self.run(ctx, |c| Reply::Info(c.info()));
            }
            Reply::TwoFactorBegun(Ok(sec)) => {
                self.two_factor.qr = qr_texture(ctx, &sec.otpauth_url);
                self.two_factor.secret = Some(sec);
                self.two_factor.password.clear();
            }
            Reply::TwoFactorChanged(Ok(me)) => {
                self.notice = Some(if me.two_factor {
                    "Two-factor sign-in is on.".into()
                } else {
                    "Two-factor sign-in is off.".into()
                });
                self.two_factor = TwoFactorForm::default();
                self.me = Some(me);
            }
            Reply::Info(Err(e))
            | Reply::Me(Err(e))
            | Reply::SignedIn(Err(e))
            | Reply::SignedUp(Err(e))
            | Reply::JoinStatus(Err(e))
            | Reply::TwoFactorBegun(Err(e))
            | Reply::TwoFactorChanged(Err(e)) => self.error = Some(describe(&e)),
        }
    }

    fn take_probe(&mut self) {
        let Some(r) = poll(&mut self.add.probing) else {
            return;
        };
        match r {
            Ok(p) => {
                let listed = self
                    .add
                    .listed_fp
                    .as_deref()
                    .is_some_and(|f| f.eq_ignore_ascii_case(&p.fingerprint));
                self.add.confirmed = p.publicly_trusted || listed;
                self.add.probe = Some(p);
                self.add.error = None;
            }
            Err(e) => self.add.error = Some(describe(&e)),
        }
    }

    fn finish_add(&mut self, ctx: &egui::Context) {
        let Some(p) = self.add.probe.take() else {
            return;
        };
        let i = match self
            .list
            .servers
            .iter()
            .position(|s| s.address == p.address)
        {
            Some(i) => {
                let s = &mut self.list.servers[i];
                s.fingerprint = (!p.publicly_trusted).then(|| p.fingerprint.clone());
                s.name = p.info.name.clone();
                i
            }
            None => {
                self.list.servers.push(SavedServer {
                    address: p.address.clone(),
                    name: p.info.name.clone(),
                    fingerprint: (!p.publicly_trusted).then(|| p.fingerprint.clone()),
                    ..Default::default()
                });
                self.list.servers.len() - 1
            }
        };
        self.add = AddForm::default();
        self.save();
        self.select(ctx, i);
    }

    /// Opens the add form for a server picked in Browse servers and checks
    /// it straight away. A self-signed certificate is accepted without the
    /// manual check only if it is the one the signed list names.
    pub fn add_from_list(
        &mut self,
        ctx: &egui::Context,
        address: &str,
        fingerprint: Option<String>,
    ) {
        self.show();
        let known =
            self.list.servers.iter().position(|s| {
                freebv_client::normalise_address(address).is_ok_and(|a| a == s.address)
            });
        if let Some(i) = known {
            self.select(ctx, i);
            return;
        }
        self.adding = true;
        self.add = AddForm {
            address: address.to_owned(),
            listed_fp: fingerprint,
            lan_searched: true,
            ..Default::default()
        };
        self.act(ctx, Act::Probe);
    }

    /// Starts what a button asks for, with what the forms hold.
    pub(crate) fn act(&mut self, ctx: &egui::Context, a: Act) {
        match a {
            Act::Probe => {
                if self.add.probing.is_none() {
                    let addr = self.add.address.trim().to_owned();
                    self.add.probe = None;
                    self.add.error = None;
                    self.add.probing = Some(Task::spawn(ctx, move || freebv_client::probe(&addr)));
                }
            }
            Act::AddServer => self.finish_add(ctx),
            Act::SignIn => {
                let user = self.auth.username.trim().to_owned();
                let pw = self.auth.password.clone();
                let code = (self.auth.needs_code && !self.auth.code.trim().is_empty())
                    .then(|| self.auth.code.trim().to_owned());
                let device = device_name();
                self.run(ctx, move |mut c| {
                    Reply::SignedIn(
                        c.login(&user, &pw, code.as_deref(), &device)
                            .map(|me| (me, c.token().unwrap_or_default().to_owned())),
                    )
                });
            }
            Act::Guest => {
                self.run(ctx, move |mut c| {
                    Reply::SignedIn(
                        c.guest()
                            .map(|me| (me, c.token().unwrap_or_default().to_owned())),
                    )
                });
            }
            Act::Setup => {
                let tok = self.auth.setup_token.trim().to_owned();
                let user = self.auth.username.trim().to_owned();
                let pw = self.auth.password.clone();
                self.run(ctx, move |mut c| {
                    Reply::SignedIn(
                        c.setup(&tok, &user, &pw)
                            .map(|me| (me, c.token().unwrap_or_default().to_owned())),
                    )
                });
            }
            Act::TwoFactorBegin => {
                let pw = self.two_factor.password.clone();
                self.run(ctx, move |c| Reply::TwoFactorBegun(c.two_factor_begin(&pw)));
            }
            Act::TwoFactorEnable => {
                let code = self.two_factor.code.trim().to_owned();
                self.run(ctx, move |c| {
                    Reply::TwoFactorChanged(c.two_factor_enable(&code).and_then(|()| c.me()))
                });
            }
            Act::TwoFactorDisable => {
                let pw = self.two_factor.password.clone();
                let code = self.two_factor.code.trim().to_owned();
                self.run(ctx, move |c| {
                    Reply::TwoFactorChanged(c.two_factor_disable(&pw, &code).and_then(|()| c.me()))
                });
            }
        }
    }

    // ------------------------------------------------------------- window

    pub fn window(&mut self, ctx: &egui::Context) {
        self.take_reply(ctx);
        self.take_probe();
        let admin_target = self.admin.is_open();
        if admin_target {
            if let Some(s) = self.current() {
                let s = s.clone();
                self.admin.window(ctx, &s);
            }
            if let Some(name) = self.admin.take_renamed() {
                if let Some(s) = self.current_mut() {
                    s.name.clone_from(&name);
                }
                if let Some(i) = &mut self.info {
                    i.name = name;
                }
                self.save();
            }
        }
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new("Servers")
            .open(&mut open)
            .default_width(640.0)
            .default_height(560.0)
            .show(ctx, |ui| {
                egui::Panel::left("servers_list")
                    .resizable(true)
                    .default_size(190.0)
                    .show(ui, |ui| self.list_ui(ui));
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if self.adding || self.list.servers.is_empty() {
                            self.add_ui(ui);
                        } else if self.selected.is_some() {
                            self.server_ui(ui);
                        } else {
                            ui.label("Pick a server on the left, or add one.");
                        }
                    });
                });
            });
        if !open {
            self.open = false;
        }
    }

    fn list_ui(&mut self, ui: &mut egui::Ui) {
        let mut pick = None;
        for (i, s) in self.list.servers.iter().enumerate() {
            let name = if s.name.is_empty() {
                &s.address
            } else {
                &s.name
            };
            let mut text = RichText::new(name);
            if s.token.is_some() {
                text = text.strong();
            }
            let r = ui
                .selectable_label(self.selected == Some(i) && !self.adding, text)
                .on_hover_text(&s.address);
            if r.clicked() {
                pick = Some(i);
            }
        }
        if let Some(i) = pick {
            self.select(ui.ctx(), i);
        }
        ui.separator();
        if ui.button("Add a server…").clicked() {
            self.adding = true;
            self.add = AddForm::default();
        }
        if ui.button("Browse servers…").clicked() {
            self.want_browser = true;
        }
    }

    /// Servers announced on this network: looked for once when the form
    /// opens, and again on request. Clicking one fills in the address; its
    /// certificate is still checked as usual.
    fn lan_ui(&mut self, ui: &mut egui::Ui) {
        if let Some(r) = poll(&mut self.add.lan_task) {
            self.add.lan = r.unwrap_or_default();
        }
        if !self.add.lan_searched {
            self.add.lan_searched = true;
            self.add.lan_task = Some(Task::spawn(ui.ctx(), || {
                freebv_client::find_lan_servers(std::time::Duration::from_secs(3))
            }));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("On this network").strong());
            if self.add.lan_task.is_some() {
                ui.spinner();
            } else if ui.small_button("Look again").clicked() {
                self.add.lan_searched = false;
            }
        });
        if self.add.lan.is_empty() && self.add.lan_task.is_none() {
            ui.label(RichText::new("No servers announced themselves here.").weak());
        }
        let mut pick = None;
        for s in &self.add.lan {
            ui.horizontal(|ui| {
                if ui.button(&s.name).clicked() {
                    pick = Some(s.address.clone());
                }
                ui.label(RichText::new(&s.address).weak());
            });
        }
        if let Some(a) = pick {
            self.add.address = a;
            self.add.probe = None;
            self.add.error = None;
            self.act(ui.ctx(), Act::Probe);
        }
    }

    fn add_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Add a server");
        ui.label(
            "Enter the address the server's admin gave you, such as shop.example.com or \
             192.168.1.20:8443.",
        );
        let mut check = false;
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.add.address)
                    .hint_text("host:port")
                    .desired_width(260.0),
            );
            if r.changed() {
                self.add.probe = None;
                self.add.error = None;
            }
            check = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            check |= ui
                .add_enabled(
                    self.add.probing.is_none() && !self.add.address.trim().is_empty(),
                    egui::Button::new("Check"),
                )
                .clicked();
            if self.add.probing.is_some() {
                ui.spinner();
            }
        });
        if check {
            self.act(ui.ctx(), Act::Probe);
        }
        self.lan_ui(ui);
        if let Some(e) = &self.add.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        let mut add = false;
        if let Some(p) = &self.add.probe {
            ui.add_space(8.0);
            ui.label(RichText::new(&p.info.name).heading());
            if !p.info.description.is_empty() {
                ui.label(&p.info.description);
            }
            ui.label(format!(
                "{}  ·  {}",
                p.address,
                join_mode_text(p.info.join_mode)
            ));
            ui.add_space(6.0);
            if p.publicly_trusted {
                ui.label("Its certificate is trusted by your system.");
            } else if self.add.confirmed && self.add.listed_fp.is_some() {
                ui.label(
                    "This server uses its own (self-signed) certificate, and it is the one the \
                     signed server list names:",
                );
                ui.add(egui::Label::new(RichText::new(&p.fingerprint).monospace()).wrap());
            } else {
                if self.add.listed_fp.is_some() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "This certificate is NOT the one the server list names. Don't add the \
                         server unless its admin confirms the change.",
                    );
                }
                ui.label(
                    "This server uses its own (self-signed) certificate. Ask its admin for the \
                     fingerprint they see at the server and check that it matches:",
                );
                ui.add(egui::Label::new(RichText::new(&p.fingerprint).monospace()).wrap());
                ui.checkbox(&mut self.add.confirmed, "The fingerprint matches");
                ui.label(
                    RichText::new(
                        "FreeBV will refuse any other certificate from this address from now on.",
                    )
                    .small()
                    .weak(),
                );
            }
            ui.add_space(6.0);
            add = ui
                .add_enabled(self.add.confirmed, egui::Button::new("Add server"))
                .clicked();
        }
        if add {
            self.act(ui.ctx(), Act::AddServer);
        }
    }

    fn server_ui(&mut self, ui: &mut egui::Ui) {
        let Some(s) = self.current().cloned() else {
            return;
        };
        ui.horizontal(|ui| {
            ui.heading(if s.name.is_empty() {
                &s.address
            } else {
                &s.name
            });
            if self.busy() {
                ui.spinner();
            }
        });
        ui.label(RichText::new(&s.address).weak());
        if let Some(i) = &self.info {
            if !i.description.is_empty() {
                ui.label(&i.description);
            }
            ui.label(format!(
                "{} · server version {}",
                join_mode_text(i.join_mode),
                i.version
            ));
            if !i.community_links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for l in &i.community_links {
                        // Validated by the server: https links only.
                        if l.url.starts_with("https://") {
                            ui.hyperlink_to(&l.label, &l.url);
                        }
                    }
                });
            }
            if let Some(p) =
                crate::server_plugins::plugins_ui(ui, &i.plugins, &self.installed_plugins)
            {
                self.want_plugin = Some((s.clone(), p));
            }
        }
        if let Some(n) = &self.notice {
            ui.add_space(4.0);
            ui.label(RichText::new(n).color(ui.visuals().warn_fg_color));
        }
        if let Some(e) = &self.error {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.separator();
        if s.token.is_some() {
            // Guests can only send things for review.
            let guest = self.me.as_ref().is_some_and(is_guest);
            if guest && matches!(self.page, Page::Devices | Page::Groups) {
                self.page = Page::Submissions;
            }
            ui.horizontal(|ui| {
                if !guest {
                    ui.selectable_value(&mut self.page, Page::Devices, "Devices");
                    ui.selectable_value(&mut self.page, Page::Groups, "Groups");
                }
                ui.selectable_value(&mut self.page, Page::Submissions, "Submissions");
                ui.selectable_value(&mut self.page, Page::Account, "Account");
            });
            ui.add_space(4.0);
            match self.page {
                Page::Devices => self.browse.ui(ui, &s),
                Page::Groups => self.groups.ui(ui, &s),
                Page::Submissions => self.submissions.ui(ui, &s),
                Page::Account => self.account_ui(ui),
            }
        } else if let Some(p) = &s.pending {
            ui.label(format!(
                "You asked to join as {}. A moderator needs to approve the request first.",
                p.username
            ));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.busy(), egui::Button::new("Check now"))
                    .clicked()
                {
                    let t = p.check_token.clone();
                    self.run(ui.ctx(), move |c| Reply::JoinStatus(c.join_status(&t)));
                }
                if ui.button("Forget this request").clicked() {
                    if let Some(s) = self.current_mut() {
                        s.pending = None;
                    }
                    self.save();
                }
            });
        } else {
            self.auth_ui(ui);
        }
        ui.add_space(12.0);
        ui.separator();
        if self.confirm_remove {
            ui.horizontal(|ui| {
                ui.label("Remove this server from your list?");
                if ui.button("Remove").clicked() {
                    if let Some(i) = self.selected.take() {
                        let s = self.list.servers.remove(i);
                        self.removed.push(s.address.clone());
                        if s.token.is_some() {
                            if let Ok(mut c) = s.client() {
                                // Best effort: end the session on the server too.
                                std::thread::spawn(move || {
                                    let _ = c.logout();
                                });
                            }
                        }
                        self.admin.close();
                        self.save();
                    }
                    self.confirm_remove = false;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_remove = false;
                }
            });
        } else if ui.button("Remove server…").clicked() {
            self.confirm_remove = true;
        }
    }

    fn auth_ui(&mut self, ui: &mut egui::Ui) {
        let info = self.info.clone();
        let needs_setup = info.as_ref().is_some_and(|i| i.needs_setup);
        ui.horizontal(|ui| {
            if needs_setup {
                ui.selectable_value(&mut self.auth.tab, AuthTab::Setup, "First setup");
            }
            ui.selectable_value(&mut self.auth.tab, AuthTab::SignIn, "Sign in");
            ui.selectable_value(&mut self.auth.tab, AuthTab::Join, "Create an account");
        });
        ui.add_space(6.0);
        let busy = self.busy();
        let ctx = ui.ctx().clone();
        match self.auth.tab {
            AuthTab::SignIn => {
                let mut go = false;
                egui::Grid::new("signin").num_columns(2).show(ui, |ui| {
                    ui.label("Username");
                    ui.text_edit_singleline(&mut self.auth.username);
                    ui.end_row();
                    ui.label("Password");
                    let r =
                        ui.add(egui::TextEdit::singleline(&mut self.auth.password).password(true));
                    go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.end_row();
                    if self.auth.needs_code {
                        ui.label("Code");
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.auth.code)
                                .hint_text("6 digits from your authenticator app")
                                .desired_width(120.0),
                        );
                        go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.end_row();
                    }
                });
                go |= ui
                    .add_enabled(!busy, egui::Button::new("Sign in"))
                    .clicked();
                if go && !busy {
                    self.act(&ctx, Act::SignIn);
                }
            }
            AuthTab::Join => self.join_ui(ui, info.as_ref(), busy),
            AuthTab::Setup => {
                ui.label(
                    "This server has no admin yet. Enter the setup token printed in the server's \
                     log when it first started, and choose your admin username and password.",
                );
                let mut go = false;
                egui::Grid::new("setup").num_columns(2).show(ui, |ui| {
                    ui.label("Setup token");
                    ui.add(egui::TextEdit::singleline(&mut self.auth.setup_token).password(true));
                    ui.end_row();
                    ui.label("Username");
                    ui.text_edit_singleline(&mut self.auth.username);
                    ui.end_row();
                    ui.label("Password");
                    ui.add(egui::TextEdit::singleline(&mut self.auth.password).password(true));
                    ui.end_row();
                    ui.label("Repeat password");
                    ui.add(egui::TextEdit::singleline(&mut self.auth.password2).password(true));
                    ui.end_row();
                });
                let same = self.auth.password == self.auth.password2;
                if !same && !self.auth.password2.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, "The passwords differ.");
                }
                go |= ui
                    .add_enabled(!busy && same, egui::Button::new("Become admin"))
                    .clicked();
                if go {
                    self.act(&ctx, Act::Setup);
                }
            }
        }
        if info.as_ref().is_some_and(|i| i.guest_submissions) && self.auth.tab != AuthTab::Setup {
            ui.add_space(10.0);
            ui.separator();
            ui.label("No account? You can still send a board, its files and notes for review.");
            if ui
                .add_enabled(!busy, egui::Button::new("Continue as a guest"))
                .clicked()
            {
                self.act(&ctx, Act::Guest);
            }
        }
    }

    fn join_ui(&mut self, ui: &mut egui::Ui, info: Option<&ServerInfo>, busy: bool) {
        let mode = info.map(|i| i.join_mode).unwrap_or_default();
        ui.label(match mode {
            JoinMode::Private | JoinMode::PublicInviteOnly => {
                "This server takes new people by invite only. Paste the invite you were sent."
            }
            JoinMode::PublicWithApproval => {
                "Ask to join: a moderator reads your answers and approves the account. \
                 With an invite you may get in straight away."
            }
            JoinMode::PublicOpen => "Anyone can create an account here.",
        });
        if let Some(i) = info {
            if !i.rules.is_empty() {
                ui.collapsing("Server rules", |ui| ui.label(&i.rules));
            }
        }
        egui::Grid::new("join").num_columns(2).show(ui, |ui| {
            ui.label("Username");
            ui.text_edit_singleline(&mut self.auth.username);
            ui.end_row();
            ui.label("Password");
            ui.add(egui::TextEdit::singleline(&mut self.auth.password).password(true));
            ui.end_row();
            ui.label("Repeat password");
            ui.add(egui::TextEdit::singleline(&mut self.auth.password2).password(true));
            ui.end_row();
            ui.label("Invite");
            ui.add(egui::TextEdit::singleline(&mut self.auth.invite).hint_text(
                if matches!(mode, JoinMode::Private | JoinMode::PublicInviteOnly) {
                    "required"
                } else {
                    "optional"
                },
            ));
            ui.end_row();
        });
        if mode == JoinMode::PublicWithApproval && self.auth.invite.trim().is_empty() {
            if let Some(i) = info {
                for q in &i.join_questions {
                    ui.add_space(4.0);
                    let label = if q.required {
                        format!("{} *", q.text)
                    } else {
                        q.text.clone()
                    };
                    ui.label(label);
                    let a = self.auth.answers.entry(q.id.clone()).or_default();
                    if q.choices.is_empty() {
                        ui.add(egui::TextEdit::multiline(a).desired_rows(2));
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for c in &q.choices {
                                ui.radio_value(a, c.clone(), c);
                            }
                        });
                    }
                }
            }
            ui.add_space(4.0);
            ui.label("Anything else the moderators should know");
            ui.add(egui::TextEdit::multiline(&mut self.auth.note).desired_rows(2));
        }
        let same = self.auth.password == self.auth.password2;
        if !same && !self.auth.password2.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, "The passwords differ.");
        }
        let missing = info.is_some_and(|i| {
            mode == JoinMode::PublicWithApproval
                && self.auth.invite.trim().is_empty()
                && i.join_questions.iter().any(|q| {
                    q.required
                        && self
                            .auth
                            .answers
                            .get(&q.id)
                            .is_none_or(|a| a.trim().is_empty())
                })
        });
        let needs_invite = matches!(mode, JoinMode::Private | JoinMode::PublicInviteOnly)
            && self.auth.invite.trim().is_empty();
        let label = if mode == JoinMode::PublicWithApproval && self.auth.invite.trim().is_empty() {
            "Send request"
        } else {
            "Create account"
        };
        let ok = !busy && same && !self.auth.password.is_empty() && !missing && !needs_invite;
        if ui.add_enabled(ok, egui::Button::new(label)).clicked() {
            let invite = self.auth.invite.trim();
            let req = SignupRequest {
                username: self.auth.username.trim().to_owned(),
                password: self.auth.password.clone(),
                invite: (!invite.is_empty()).then(|| invite_token(invite)),
                answers: self
                    .auth
                    .answers
                    .iter()
                    .filter(|(_, v)| !v.trim().is_empty())
                    .map(|(k, v)| (k.clone(), v.trim().to_owned()))
                    .collect(),
                note: self.auth.note.trim().to_owned(),
            };
            self.run(ui.ctx(), move |mut c| {
                Reply::SignedUp(c.signup(&req).map(|r| (r, None)))
            });
        }
    }

    /// Notes and readings sync for the selected server.
    fn sync_ui(&mut self, ui: &mut egui::Ui, me: &Me) {
        ui.label(RichText::new("Notes and readings").strong());
        if !me.permissions.iter().any(|p| p == builtin::PRIVATE_NOTES) {
            ui.label(
                RichText::new("This server doesn't keep notes and readings for your account.")
                    .weak(),
            );
            return;
        }
        let Some(s) = self.current().cloned() else {
            return;
        };
        let mut on = s.sync;
        if ui
            .checkbox(
                &mut on,
                "Keep my notes and readings in sync with this server",
            )
            .on_hover_text(
                "Every few minutes, notes, reading sets and readings changed on this computer \
                 go to the server, and changes from your other computers come back. \
                 They stay private to your account.",
            )
            .changed()
        {
            if let Some(cur) = self.current_mut() {
                cur.sync = on;
            }
            self.save();
            if on {
                if let Some(cur) = self.current().cloned() {
                    self.sync_now.push(cur);
                }
            }
        }
        if !on {
            return;
        }
        let st = self
            .sync_status
            .get(&crate::notes_sync::key(&s))
            .cloned()
            .unwrap_or_default();
        ui.horizontal(|ui| {
            if st.running {
                ui.spinner();
                ui.label("Syncing…");
            } else {
                if ui.button("Sync now").clicked() {
                    self.sync_now.push(s.clone());
                }
                if st.last_ms > 0 {
                    let ago = freebv_store::proto::now_ms().saturating_sub(st.last_ms) / 60_000;
                    let when = match ago {
                        0 => "just now".to_owned(),
                        1 => "a minute ago".to_owned(),
                        n => format!("{n} minutes ago"),
                    };
                    ui.label(
                        RichText::new(format!(
                            "Last synced {when}: {} sent, {} received",
                            st.sent, st.received
                        ))
                        .weak(),
                    );
                }
            }
        });
        let (used, quota) = st
            .used
            .unwrap_or((me.private_notes_used, me.private_notes_quota));
        if quota > 0 {
            ui.label(format!(
                "Space for notes and readings: {} of {}",
                crate::device_ui::human_size(used),
                crate::device_ui::human_size(quota)
            ));
        }
        if st.skipped > 0 {
            ui.label(
                RichText::new(format!(
                    "{} with photos stay on this computer: this account can't upload files.",
                    if st.skipped == 1 {
                        "1 note".to_owned()
                    } else {
                        format!("{} notes", st.skipped)
                    }
                ))
                .color(ui.visuals().warn_fg_color),
            );
        }
        if let Some(e) = &st.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }

    fn account_ui(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        let ctx = ui.ctx().clone();
        let Some(me) = self.me.clone() else {
            ui.label("Loading your account…");
            return;
        };
        let guest = is_guest(&me);
        if guest {
            ui.label(
                "You're a guest: you can send boards, files and notes for review, and see \
                 what happened to them on the Submissions page. Create an account to do more.",
            );
        } else {
            ui.label(format!("Signed in as {} ({})", me.username, me.role));
        }
        if me.private_files_quota > 0 {
            ui.label(format!(
                "Private files: {} of {}",
                crate::device_ui::human_size(me.private_files_used),
                crate::device_ui::human_size(me.private_files_quota)
            ));
        }
        ui.horizontal(|ui| {
            let label = if can_admin(&me) {
                Some("Admin…")
            } else if me.permissions.iter().any(|p| p == builtin::INVITE) {
                Some("Invite people…")
            } else {
                None
            };
            if let Some(l) = label {
                if ui
                    .button(l)
                    .on_hover_text("Server settings, people, roles, invites and join requests")
                    .clicked()
                {
                    self.admin.open_for(&me);
                }
            }
            let out = ui.add_enabled(!busy, egui::Button::new("Sign out"));
            let out = if guest {
                out.on_hover_text(
                    "A guest can't sign in again: you won't see your submissions here any more",
                )
            } else {
                out
            };
            if out.clicked() {
                self.run(&ctx, |mut c| {
                    let _ = c.logout();
                    Reply::SignedOut
                });
            }
        });

        if guest {
            return;
        }
        ui.add_space(10.0);
        self.sync_ui(ui, &me);

        ui.add_space(10.0);
        ui.label(RichText::new("Two-factor sign-in").strong());
        let mut act = None;
        let tf = &mut self.two_factor;
        if me.two_factor {
            ui.label("On. Signing in needs a code from your authenticator app.");
            ui.collapsing("Turn off two-factor sign-in", |ui| {
                egui::Grid::new("tf_off").num_columns(2).show(ui, |ui| {
                    ui.label("Password");
                    ui.add(egui::TextEdit::singleline(&mut tf.password).password(true));
                    ui.end_row();
                    ui.label("Code");
                    ui.add(egui::TextEdit::singleline(&mut tf.code).desired_width(120.0));
                    ui.end_row();
                });
                if ui
                    .add_enabled(!busy, egui::Button::new("Turn off"))
                    .clicked()
                {
                    act = Some(Act::TwoFactorDisable);
                }
            });
        } else if let Some(sec) = tf.secret.clone() {
            ui.label(
                "Scan this with an authenticator app (Aegis, 2FAS, Google Authenticator, …), \
                 or type the key in by hand. Then enter the code it shows.",
            );
            if let Some(t) = &tf.qr {
                ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(180.0, 180.0)));
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(&sec.secret).monospace());
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(sec.secret.clone());
                }
            });
            ui.horizontal(|ui| {
                ui.label("Code");
                ui.add(egui::TextEdit::singleline(&mut tf.code).desired_width(120.0));
                if ui
                    .add_enabled(!busy, egui::Button::new("Turn on"))
                    .clicked()
                {
                    act = Some(Act::TwoFactorEnable);
                }
            });
        } else {
            ui.label(if can_admin(&me) {
                "Off. Admin tools on this server may need it: turn it on to use them."
            } else {
                "Off. Turn it on so a stolen password alone can't get into your account."
            });
            ui.horizontal(|ui| {
                ui.label("Password");
                ui.add(egui::TextEdit::singleline(&mut tf.password).password(true));
                if ui
                    .add_enabled(!busy, egui::Button::new("Set up…"))
                    .clicked()
                {
                    act = Some(Act::TwoFactorBegin);
                }
            });
        }
        if let Some(a) = act {
            self.act(&ctx, a);
        }
    }
}

#[cfg(test)]
impl ServersUi {
    pub(crate) fn test_address(&mut self, a: &str) {
        self.open = true;
        self.adding = true;
        self.add.address = a.to_owned();
    }
    pub(crate) fn test_confirm(&mut self) {
        self.add.confirmed = true;
    }
    pub(crate) fn test_auth(&mut self, user: &str, pw: &str, setup_token: &str) {
        self.auth.username = user.to_owned();
        self.auth.password = pw.to_owned();
        self.auth.password2 = pw.to_owned();
        self.auth.setup_token = setup_token.to_owned();
    }
    pub(crate) fn test_two_factor(&mut self, pw: &str, code: &str) {
        self.two_factor.password = pw.to_owned();
        self.two_factor.code = code.to_owned();
    }
    pub(crate) fn test_secret(&self) -> Option<String> {
        self.two_factor.secret.as_ref().map(|s| s.secret.clone())
    }
    pub(crate) fn test_busy(&self) -> bool {
        self.busy()
            || self.admin.test_busy()
            || self.browse.test_busy()
            || self.groups.test_busy()
            || self.submissions.test_busy()
    }
    pub(crate) fn test_lan(&self) -> Option<Vec<String>> {
        self.add
            .lan_task
            .is_none()
            .then(|| self.add.lan.iter().map(|s| s.address.clone()).collect())
    }
    pub(crate) fn test_page_groups(&mut self) {
        self.page = Page::Groups;
    }
    pub(crate) fn test_page(&mut self, devices: bool) {
        self.page = if devices {
            Page::Devices
        } else {
            Page::Account
        };
    }
    pub(crate) fn test_open_device(&mut self, name: &str) -> bool {
        match self.current().cloned() {
            Some(s) => self.browse.test_open(&s, name),
            None => false,
        }
    }
    pub(crate) fn test_error(&self) -> Option<String> {
        self.error.clone().or_else(|| self.add.error.clone())
    }
    pub(crate) fn test_me(&self) -> Option<Me> {
        self.me.clone()
    }
    pub(crate) fn test_open_admin(&mut self, tab: crate::admin_ui::Tab) {
        if let Some(me) = self.me.clone() {
            self.admin.open_for(&me);
            self.admin.test_tab(tab);
        }
    }
}

/// A guest session (no account; can only submit).
pub fn is_guest(me: &Me) -> bool {
    me.role == freebv_client::api::perm::roles::GUEST
}

/// Anything in the Admin window this account can use.
pub fn can_admin(me: &Me) -> bool {
    me.permissions
        .iter()
        .any(|p| p.starts_with("admin.") || p == builtin::REVIEW || p == builtin::MODERATE_USERS)
}

pub fn join_mode_text(m: JoinMode) -> &'static str {
    match m {
        JoinMode::Private => "Private",
        JoinMode::PublicInviteOnly => "Public, invite only",
        JoinMode::PublicWithApproval => "Public, join requests reviewed",
        JoinMode::PublicOpen => "Public, open to everyone",
    }
}

/// Accepts a bare invite token or a pasted `freebv://…?invite=` style text.
fn invite_token(s: &str) -> String {
    let s = s.trim();
    match s.rsplit_once("invite=") {
        Some((_, t)) => t.split(['&', ' ']).next().unwrap_or(t).to_owned(),
        None => s.to_owned(),
    }
}

/// Shown in the server's list of sessions.
fn device_name() -> String {
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|h| !h.trim().is_empty())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|h| h.trim().to_owned())
                .filter(|h| !h.is_empty())
        });
    let os = std::env::consts::OS;
    match host {
        Some(h) => format!("FreeBV on {h} ({os})"),
        None => format!("FreeBV ({os})"),
    }
}

/// A QR code image for an `otpauth://` link.
fn qr_texture(ctx: &egui::Context, text: &str) -> Option<egui::TextureHandle> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let w = code.width();
    let quiet = 2;
    let side = w + 2 * quiet;
    let colors = code.to_colors();
    let mut px = vec![Color32::WHITE; side * side];
    for y in 0..w {
        for x in 0..w {
            if colors[y * w + x] == qrcode::Color::Dark {
                px[(y + quiet) * side + x + quiet] = Color32::BLACK;
            }
        }
    }
    let img = egui::ColorImage::new([side, side], px);
    Some(ctx.load_texture("totp-qr", img, egui::TextureOptions::NEAREST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_tokens_are_found_in_pasted_text() {
        assert_eq!(invite_token("  abc123 "), "abc123");
        assert_eq!(
            invite_token("freebv://join?server=x&invite=abc123"),
            "abc123"
        );
        assert_eq!(invite_token("https://h/join?invite=abc&x=1"), "abc");
    }

    #[test]
    fn server_list_round_trips_and_is_private() {
        let dir = std::env::temp_dir().join(format!("freebv-servers-{}", std::process::id()));
        let p = dir.join("servers.json");
        let l = ServerList {
            servers: vec![SavedServer {
                address: "https://shop.example:8443".into(),
                name: "Shop".into(),
                fingerprint: Some("AB:CD".into()),
                username: "morok".into(),
                token: Some("secret".into()),
                pending: None,
                sync: true,
            }],
        };
        l.save(&p).unwrap();
        assert_eq!(ServerList::load(&p).servers, l.servers);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only the user can read session tokens");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn qr_codes_render() {
        let ctx = egui::Context::default();
        let t = qr_texture(&ctx, "otpauth://totp/FreeBV:morok?secret=JBSWY3DPEHPK3PXP");
        assert!(t.is_some());
    }

    #[test]
    fn admin_entry_follows_permissions() {
        let mut me = Me {
            id: "1".into(),
            username: "a".into(),
            role: "reader".into(),
            permissions: vec![builtin::READ.into()],
            private_files_used: 0,
            private_files_quota: 0,
            private_notes_used: 0,
            private_notes_quota: 0,
            two_factor: false,
        };
        assert!(!can_admin(&me));
        me.permissions.push(builtin::REVIEW.into());
        assert!(can_admin(&me));
    }
}
