//! Update check: asks GitHub Releases whether a newer FreeBV exists.
//!
//! The check runs on a worker thread, on startup (at most once a day, and
//! only when the user leaves it on) and from Help > Check for updates. A
//! newer release shows as a small notice with a link to its changelog.
//!
//! While the repository is private, unauthenticated API calls get a 404.
//! That is reported as "no public releases" instead of an error, and the
//! startup check stays silent about it. `FREEBV_GITHUB_TOKEN` (or
//! `GITHUB_TOKEN`) is sent when set, for testing against a private repo.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::install::{InstallKind, Progress, Staged};

/// Repository whose releases are checked.
pub const REPO: &str = "MMorokk/FreeBV";
/// The running version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Startup checks run at most this often.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Largest release list accepted from the API.
const MAX_LIST_BYTES: u64 = 4 << 20;

/// Set at build time by package managers (Nix, distro packages) whose
/// installs must not replace themselves. The app then only notifies.
pub const PACKAGED: Option<&str> = option_env!("FREEBV_PACKAGED");

/// Update preferences, part of [`crate::settings::Settings`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check for a newer version when FreeBV starts (at most once a day).
    pub check_on_startup: bool,
    /// Offer pre-releases (alpha, beta, rc), not only stable versions.
    pub include_prereleases: bool,
    /// Unix time of the last finished check.
    pub last_check: Option<u64>,
    /// A version the user chose to skip; the startup notice stays quiet
    /// about it (a manual check still shows it).
    pub skipped: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings {
            check_on_startup: true,
            // While FreeBV itself is a pre-release, pre-releases are all
            // there is to update to.
            include_prereleases: current().is_some_and(|v| !v.pre.is_empty()),
            last_check: None,
            skipped: None,
        }
    }
}

impl UpdateSettings {
    /// True when the startup check is due at `now` (unix seconds).
    pub fn due(&self, now: u64) -> bool {
        self.check_on_startup
            && self
                .last_check
                .is_none_or(|t| now.saturating_sub(t) >= CHECK_INTERVAL.as_secs() || t > now)
    }
}

pub fn current() -> Option<Version> {
    Version::parse(CURRENT).ok()
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A downloadable file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    /// Public download link.
    pub browser_download_url: String,
    /// API link; downloads with a token work for private repositories.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub size: u64,
}

/// One entry of the GitHub releases list.
#[derive(Debug, Clone, Deserialize)]
pub struct ApiRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// A release newer than the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub title: String,
    /// Release page, with the changelog.
    pub html_url: String,
    pub notes: String,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

/// Why a check found nothing to report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// 404: no such repository for this caller, i.e. it is still private.
    NoPublicReleases,
    /// 403/429 from the API rate limit.
    RateLimited,
    Network(String),
    BadResponse(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::NoPublicReleases => f.write_str(
                "No public releases were found. The FreeBV repository may still be private.",
            ),
            CheckError::RateLimited => {
                f.write_str("GitHub is limiting requests right now. Try again in an hour.")
            }
            CheckError::Network(e) => write!(f, "Could not reach GitHub: {e}"),
            CheckError::BadResponse(e) => write!(f, "GitHub sent an unexpected answer: {e}"),
        }
    }
}

/// Outcome of one check.
pub type CheckResult = Result<Option<Release>, CheckError>;

/// Parses a tag such as `v0.1.0-alpha.2`.
pub fn parse_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}

/// The newest release above `current`, skipping drafts, unparsable tags
/// and (unless `include_pre`) pre-releases.
pub fn newest(releases: Vec<ApiRelease>, current: &Version, include_pre: bool) -> Option<Release> {
    releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter_map(|r| {
            let version = parse_tag(&r.tag_name)?;
            let pre = r.prerelease || !version.pre.is_empty();
            if pre && !include_pre {
                return None;
            }
            if version <= *current {
                return None;
            }
            Some(Release {
                title: r
                    .name
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| format!("FreeBV {version}")),
                version,
                tag: r.tag_name,
                html_url: r.html_url,
                notes: r.body.unwrap_or_default(),
                prerelease: pre,
                assets: r.assets,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// A token for the GitHub API, if the environment has one.
pub fn token() -> Option<String> {
    ["FREEBV_GITHUB_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|t| !t.trim().is_empty())
}

pub fn user_agent() -> String {
    format!("FreeBV/{CURRENT} (+https://github.com/{REPO})")
}

/// HTTP client. `download` drops the overall time limit, which a large
/// file on a slow line would exceed, and keeps the connect and response
/// limits.
pub fn agent(download: bool) -> ureq::Agent {
    let b = ureq::Agent::config_builder().tls_config(
        ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build(),
    );
    let b = if download {
        b.timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
    } else {
        b.timeout_global(Some(Duration::from_secs(30)))
    };
    b.build().into()
}

fn map_err(e: ureq::Error) -> CheckError {
    match e {
        ureq::Error::StatusCode(404) => CheckError::NoPublicReleases,
        ureq::Error::StatusCode(403 | 429) => CheckError::RateLimited,
        ureq::Error::StatusCode(c) => CheckError::BadResponse(format!("HTTP {c}")),
        e => CheckError::Network(e.to_string()),
    }
}

/// Fetches the release list (blocking).
pub fn fetch_releases() -> Result<Vec<ApiRelease>, CheckError> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let mut req = agent(false)
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", &user_agent());
    if let Some(t) = token() {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    let text = req
        .call()
        .map_err(map_err)?
        .body_mut()
        .with_config()
        .limit(MAX_LIST_BYTES)
        .read_to_string()
        .map_err(|e| CheckError::Network(e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| CheckError::BadResponse(e.to_string()))
}

/// Runs a check (blocking).
pub fn check(include_pre: bool) -> CheckResult {
    let current = current().ok_or_else(|| CheckError::BadResponse("bad own version".into()))?;
    Ok(newest(fetch_releases()?, &current, include_pre))
}

/// What the update window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    Failed(String),
    Available,
}

/// Update check state and its notice and window.
pub struct UpdateUi {
    pending: Option<(bool, Receiver<CheckResult>)>,
    /// The newest release found, if newer than this build.
    pub available: Option<Release>,
    pub status: Status,
    /// The update window is open.
    pub window: bool,
    /// The small notice is showing.
    pub notice: bool,
    kind: Option<InstallKind>,
    job: Option<(Arc<Progress>, Receiver<InstallResult>)>,
    install: Install,
}

type InstallResult = Result<Staged, String>;

/// Where installing the available update stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Install {
    #[default]
    None,
    Running,
    Failed(String),
    Ready(Staged),
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            pending: None,
            available: None,
            status: Status::Idle,
            window: false,
            notice: false,
            kind: None,
            job: None,
            install: Install::None,
        }
    }
}

/// Startup checks are off in tests, headless runs and when
/// `FREEBV_NO_UPDATE_CHECK` is set.
pub fn startup_allowed() -> bool {
    std::env::var_os("FREEBV_NO_UPDATE_CHECK").is_none()
}

impl UpdateUi {
    /// Starts the daily startup check if it is due.
    pub fn startup(&mut self, ctx: &egui::Context, s: &UpdateSettings) {
        if !startup_allowed() {
            return;
        }
        crate::install::startup_cleanup();
        if s.due(now_secs()) {
            self.start(ctx, s, false);
        }
    }

    /// Starts a check on a worker thread. `manual` opens the window and
    /// reports every outcome; a startup check only speaks up for news.
    pub fn start(&mut self, ctx: &egui::Context, s: &UpdateSettings, manual: bool) {
        if manual {
            self.window = true;
            self.notice = false;
        }
        if let Some((m, _)) = &mut self.pending {
            *m |= manual;
            return;
        }
        self.status = Status::Checking;
        let (tx, rx) = channel();
        let include_pre = s.include_prereleases;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(check(include_pre));
            ctx.request_repaint();
        });
        self.pending = Some((manual, rx));
    }

    /// How this copy was installed (worked out once).
    pub fn kind(&mut self) -> &InstallKind {
        self.kind.get_or_insert_with(InstallKind::detect)
    }

    /// Downloads and stages the available update on a worker thread.
    pub fn start_install(&mut self, ctx: &egui::Context) {
        let Some(release) = self.available.clone() else {
            return;
        };
        if self.job.is_some() {
            return;
        }
        let kind = self.kind().clone();
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p = progress.clone();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::install::install(&kind, &release, &p));
            ctx2.request_repaint();
        });
        self.job = Some((progress, rx));
        self.install = Install::Running;
    }

    fn poll_install(&mut self, ctx: &egui::Context) {
        let Some((_, rx)) = &self.job else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(staged)) => self.install = Install::Ready(staged),
            Ok(Err(e)) => self.install = Install::Failed(e),
            Err(TryRecvError::Empty) => {
                // Keep the progress bar moving.
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => {
                self.install = Install::Failed("the download stopped".into())
            }
        }
        self.job = None;
    }

    /// Starts the new version (or its setup) and closes this window.
    fn restart(&mut self, ctx: &egui::Context, staged: &Staged) {
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        match crate::install::finish(staged, &args) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.install = Install::Failed(e),
        }
    }

    /// Picks up a finished check.
    pub fn poll(&mut self, s: &mut UpdateSettings) {
        let Some((manual, rx)) = &self.pending else {
            return;
        };
        let manual = *manual;
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(CheckError::Network("check stopped".into())),
        };
        self.pending = None;
        self.apply(result, manual, s);
    }

    /// Records a check's outcome.
    pub fn apply(&mut self, result: CheckResult, manual: bool, s: &mut UpdateSettings) {
        match result {
            Ok(Some(r)) => {
                s.last_check = Some(now_secs());
                let skipped = s.skipped.as_deref() == Some(&r.version.to_string());
                self.notice = !manual && !skipped;
                self.available = Some(r);
                self.status = Status::Available;
            }
            Ok(None) => {
                s.last_check = Some(now_secs());
                self.available = None;
                self.status = Status::UpToDate;
            }
            Err(e) => {
                // A private repository is not going to change by retrying
                // every start, so it counts as a finished check.
                if e == CheckError::NoPublicReleases {
                    s.last_check = Some(now_secs());
                }
                self.status = Status::Failed(e.to_string());
            }
        }
    }

    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }

    /// Draws the notice and the window.
    pub fn show(&mut self, ctx: &egui::Context, s: &mut UpdateSettings) {
        self.poll_install(ctx);
        self.notice_ui(ctx, s);
        self.window_ui(ctx, s);
    }

    fn notice_ui(&mut self, ctx: &egui::Context, s: &mut UpdateSettings) {
        if !self.notice || self.window {
            return;
        }
        let Some(r) = self.available.clone() else {
            self.notice = false;
            return;
        };
        egui::Area::new(egui::Id::unique("update_notice"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -36.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("FreeBV {} is available.", r.version));
                        if !r.html_url.is_empty() {
                            ui.hyperlink_to("What's new", &r.html_url);
                        }
                        if ui.button("Details…").clicked() {
                            self.window = true;
                            self.notice = false;
                        }
                        if ui.button("Skip this version").clicked() {
                            s.skipped = Some(r.version.to_string());
                            self.notice = false;
                        }
                        if ui.small_button("×").on_hover_text("Later").clicked() {
                            self.notice = false;
                        }
                    });
                });
            });
    }

    fn window_ui(&mut self, ctx: &egui::Context, s: &mut UpdateSettings) {
        if !self.window {
            return;
        }
        let mut open = true;
        let mut recheck = false;
        egui::Window::new("Updates")
            .open(&mut open)
            .collapsible(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label(format!("This is FreeBV {CURRENT}."));
                ui.add_space(4.0);
                match &self.status {
                    Status::Idle | Status::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking GitHub for a newer version…");
                        });
                    }
                    Status::UpToDate => {
                        ui.label("You have the newest version.");
                    }
                    Status::Failed(e) => {
                        ui.label(e);
                    }
                    Status::Available => {
                        if let Some(r) = &self.available {
                            ui.heading(&r.title);
                            if r.prerelease {
                                ui.weak("Pre-release");
                            }
                            if !r.html_url.is_empty() {
                                ui.hyperlink_to("Changelog and downloads", &r.html_url);
                            }
                            if !r.notes.trim().is_empty() {
                                ui.add_space(4.0);
                                egui::ScrollArea::vertical()
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        ui.label(r.notes.trim());
                                    });
                            }
                        }
                    }
                }
                if self.status == Status::Available && self.available.is_some() {
                    ui.add_space(6.0);
                    self.install_ui(ui);
                }
                ui.separator();
                ui.checkbox(
                    &mut s.check_on_startup,
                    "Check when FreeBV starts (once a day)",
                );
                ui.checkbox(&mut s.include_prereleases, "Include pre-releases");
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.checking(), egui::Button::new("Check again"))
                        .clicked()
                    {
                        recheck = true;
                    }
                });
            });
        if recheck {
            self.start(ctx, s, true);
        }
        self.window = open;
    }

    fn install_ui(&mut self, ui: &mut egui::Ui) {
        let Some(r) = self.available.clone() else {
            return;
        };
        let kind = self.kind().clone();
        let ctx = ui.ctx().clone();
        match self.install.clone() {
            Install::None | Install::Failed(_) => {
                if let Install::Failed(e) = &self.install {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                if let Some(why) = kind.blocker(&r) {
                    ui.weak(why);
                } else {
                    let size = kind.asset(&r).map(|a| a.size).unwrap_or(0);
                    let label = format!("{} to {}", kind.action_label(), r.version);
                    if ui
                        .button(label)
                        .on_hover_text(format!(
                            "Downloads {:.1} MB and checks that it is the file FreeBV released.",
                            size as f64 / 1e6
                        ))
                        .clicked()
                    {
                        self.start_install(&ctx);
                    }
                }
            }
            Install::Running => {
                if let Some((p, _)) = &self.job {
                    let done = p.done.load(Ordering::Relaxed);
                    let total = p.total.load(Ordering::Relaxed).max(1);
                    ui.add(
                        egui::ProgressBar::new((done as f32 / total as f32).min(1.0))
                            .show_percentage()
                            .text(format!(
                                "Downloading {:.1} of {:.1} MB",
                                done as f64 / 1e6,
                                total as f64 / 1e6
                            )),
                    );
                    if ui.button("Cancel").clicked() {
                        p.cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
            Install::Ready(staged) => match &staged {
                Staged::Replaced { .. } => {
                    ui.label(format!(
                        "FreeBV {} is installed. It starts the next time you open FreeBV.",
                        r.version
                    ));
                    if ui.button("Restart now").clicked() {
                        self.restart(&ctx, &staged);
                    }
                }
                Staged::Setup { .. } => {
                    ui.label(format!(
                        "The FreeBV {} setup is downloaded and checked. Installing closes \
                         FreeBV and opens it again when done.",
                        r.version
                    ));
                    if ui.button("Install and restart").clicked() {
                        self.restart(&ctx, &staged);
                    }
                }
                Staged::DiskImage(_) => {
                    ui.label(
                        "The disk image is open. Drag FreeBV into Applications, replacing \
                         the old copy, then open it again.",
                    );
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, pre: bool, draft: bool) -> ApiRelease {
        ApiRelease {
            tag_name: tag.into(),
            name: None,
            html_url: format!("https://example.invalid/{tag}"),
            draft,
            prerelease: pre,
            body: None,
            assets: vec![],
        }
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn picks_newest_prerelease_when_allowed() {
        let list = vec![
            rel("v0.1.0-alpha.1", true, false),
            rel("v0.1.0-alpha.10", true, false),
            rel("v0.1.0-alpha.2", true, false),
            rel("v0.1.0-alpha.11", true, true),
        ];
        let r = newest(list, &v("0.1.0-alpha.1"), true).unwrap();
        assert_eq!(r.version, v("0.1.0-alpha.10"));
        assert_eq!(r.tag, "v0.1.0-alpha.10");
        assert!(r.prerelease);
    }

    #[test]
    fn nothing_newer() {
        let list = vec![
            rel("v0.1.0-alpha.1", true, false),
            rel("junk", false, false),
        ];
        assert!(newest(list, &v("0.1.0-alpha.1"), true).is_none());
    }

    #[test]
    fn stable_only_skips_prereleases() {
        let list = vec![
            rel("v0.2.0-beta.1", true, false),
            rel("v0.1.1", false, false),
        ];
        let r = newest(list.clone(), &v("0.1.0"), false).unwrap();
        assert_eq!(r.version, v("0.1.1"));
        // A tag with a pre-release suffix counts as one even if GitHub's
        // flag was left off.
        let list = vec![rel("v0.2.0-beta.1", false, false)];
        assert!(newest(list, &v("0.1.0"), false).is_none());
    }

    #[test]
    fn stable_beats_its_prereleases() {
        let list = vec![rel("v0.1.0", false, false), rel("v0.1.0-rc.1", true, false)];
        let r = newest(list, &v("0.1.0-alpha.3"), true).unwrap();
        assert_eq!(r.version, v("0.1.0"));
    }

    #[test]
    fn parses_api_json() {
        let json = r#"[{"tag_name":"v0.1.0-alpha.2","name":"FreeBV 0.1.0-alpha.2",
            "html_url":"https://github.com/MMorokk/FreeBV/releases/tag/v0.1.0-alpha.2",
            "draft":false,"prerelease":true,"body":"Notes","extra":1,
            "assets":[{"name":"SHA256SUMS","size":10,
              "url":"https://api.github.com/repos/MMorokk/FreeBV/releases/assets/1",
              "browser_download_url":"https://github.com/MMorokk/FreeBV/releases/download/v0.1.0-alpha.2/SHA256SUMS"}]}]"#;
        let list: Vec<ApiRelease> = serde_json::from_str(json).unwrap();
        let r = newest(list, &v("0.1.0-alpha.1"), true).unwrap();
        assert_eq!(r.title, "FreeBV 0.1.0-alpha.2");
        assert_eq!(r.assets[0].name, "SHA256SUMS");
        assert_eq!(r.notes, "Notes");
    }

    #[test]
    fn due_once_a_day() {
        let mut s = UpdateSettings {
            last_check: None,
            ..Default::default()
        };
        assert!(s.due(1_000_000));
        s.last_check = Some(1_000_000);
        assert!(!s.due(1_000_000 + 3600));
        assert!(s.due(1_000_000 + 24 * 3600));
        // A clock that went backwards doesn't block checks forever.
        assert!(s.due(10));
        s.check_on_startup = false;
        assert!(!s.due(1_000_000 + 48 * 3600));
    }

    #[test]
    fn outcomes() {
        let mut s = UpdateSettings::default();
        let mut ui = UpdateUi::default();
        let r = newest(vec![rel("v99.0.0", false, false)], &v("0.1.0"), true);
        ui.apply(Ok(r.clone()), false, &mut s);
        assert!(ui.notice);
        assert!(s.last_check.is_some());

        // A skipped version doesn't raise the startup notice again...
        s.skipped = Some("99.0.0".into());
        let mut ui = UpdateUi::default();
        ui.apply(Ok(r.clone()), false, &mut s);
        assert!(!ui.notice);
        assert_eq!(ui.status, Status::Available);

        // ...and a private repository is a quiet, finished check.
        let mut s = UpdateSettings::default();
        let mut ui = UpdateUi::default();
        ui.apply(Err(CheckError::NoPublicReleases), false, &mut s);
        assert!(!ui.notice);
        assert!(s.last_check.is_some());
        assert!(matches!(ui.status, Status::Failed(_)));
        ui.apply(Err(CheckError::RateLimited), false, &mut s);
        assert!(matches!(ui.status, Status::Failed(_)));
    }
}
