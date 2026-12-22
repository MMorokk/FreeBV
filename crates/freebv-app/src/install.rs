//! Installing an update: picks the release file for this kind of install,
//! downloads it, checks it against the release's `SHA256SUMS` (and that
//! file's signature, see [`crate::release_sign`]), and puts it in place.
//!
//! | Install | Update |
//! |---|---|
//! | Linux AppImage (`$APPIMAGE`) | replace the AppImage file, restart |
//! | Windows, installed by setup (`unins000.exe` next to the exe) | run the new setup silently, then restart |
//! | Windows portable zip | unpack over the folder (running files are renamed to `*.freebv-old`), restart |
//! | macOS app | open the new disk image for the user to drag over |
//! | Package manager (`FREEBV_PACKAGED`), tarball, own build | notify only |

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::release_sign;
use crate::update::{agent, token, user_agent, Asset, Release, PACKAGED};

/// Largest file accepted as an update.
const MAX_DOWNLOAD: u64 = 1 << 30;
/// Suffix of files moved aside by a portable Windows update.
pub const OLD_SUFFIX: &str = ".freebv-old";

/// How this copy of FreeBV was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// Built by a package manager; it updates FreeBV, not FreeBV itself.
    Packaged(String),
    /// A Linux AppImage at this path.
    AppImage(PathBuf),
    /// Windows, installed by the setup program into this folder.
    WindowsSetup(PathBuf),
    /// Windows, unzipped into this folder.
    WindowsPortable(PathBuf),
    /// macOS app bundle.
    MacApp(PathBuf),
    /// Tarball, `cargo run` and anything else: notify only.
    Other,
}

impl InstallKind {
    /// Works out how the running FreeBV was installed.
    pub fn detect() -> InstallKind {
        if let Some(p) = PACKAGED {
            return InstallKind::Packaged(p.to_owned());
        }
        let exe = std::env::current_exe().ok();
        let dir = exe.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        if cfg!(target_os = "linux") {
            if let Some(a) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
                if a.is_file() {
                    return InstallKind::AppImage(a);
                }
            }
        }
        if cfg!(windows) {
            if let Some(dir) = dir {
                if dir.join("unins000.exe").is_file() {
                    return InstallKind::WindowsSetup(dir);
                }
                return InstallKind::WindowsPortable(dir);
            }
        }
        if cfg!(target_os = "macos") {
            // .../FreeBV.app/Contents/MacOS/freebv
            if let Some(app) = dir
                .as_deref()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .filter(|p| p.extension().is_some_and(|e| e == "app"))
            {
                return InstallKind::MacApp(app.to_path_buf());
            }
        }
        InstallKind::Other
    }

    /// End of the release file name this install updates from.
    pub fn asset_suffix(&self) -> Option<String> {
        let arch = std::env::consts::ARCH;
        match self {
            InstallKind::AppImage(_) => Some(format!("-{arch}.AppImage")),
            InstallKind::WindowsSetup(_) => Some(format!("-windows-{arch}-setup.exe")),
            InstallKind::WindowsPortable(_) => Some(format!("-windows-{arch}.zip")),
            InstallKind::MacApp(_) => Some("-macos-universal.dmg".into()),
            InstallKind::Packaged(_) | InstallKind::Other => None,
        }
    }

    /// The file of `release` this install updates from.
    pub fn asset<'a>(&self, release: &'a Release) -> Option<&'a Asset> {
        let suffix = self.asset_suffix()?;
        let version = release.version.to_string();
        let all: Vec<&Asset> = release
            .assets
            .iter()
            .filter(|a| a.name.ends_with(&suffix))
            .collect();
        // Prefer the file named for this version.
        all.iter()
            .find(|a| a.name.contains(&version))
            .or(all.first())
            .copied()
    }

    /// The folder the update writes into, when it must be writable.
    fn target_dir(&self) -> Option<&Path> {
        match self {
            InstallKind::AppImage(p) => p.parent(),
            InstallKind::WindowsSetup(d) | InstallKind::WindowsPortable(d) => Some(d),
            _ => None,
        }
    }

    /// Why this install can't update itself, if it can't.
    pub fn blocker(&self, release: &Release) -> Option<String> {
        self.blocker_with(release, !release_sign::keys().is_empty())
    }

    /// [`Self::blocker`], `signed`: releases must have a signature.
    fn blocker_with(&self, release: &Release, signed: bool) -> Option<String> {
        match self {
            InstallKind::Packaged(p) => {
                return Some(format!(
                    "This copy was installed by a package manager ({p}). Update it the same way."
                ))
            }
            InstallKind::Other => return Some(
                "This copy can't update itself. Download the new version from the release page."
                    .into(),
            ),
            _ => {}
        }
        if self.asset(release).is_none() {
            return Some("This release has no download for this system.".into());
        }
        if !release.assets.iter().any(|a| a.name == "SHA256SUMS") {
            return Some("This release has no checksums, so it can't be verified.".into());
        }
        if signed
            && !release
                .assets
                .iter()
                .any(|a| a.name == release_sign::SIG_NAME)
        {
            return Some("This release is not signed, so it can't be verified.".into());
        }
        if let (InstallKind::AppImage(_) | InstallKind::WindowsPortable(_), Some(dir)) =
            (self, self.target_dir())
        {
            if !writable(dir) {
                return Some(format!(
                    "FreeBV can't write to {}. Download the new version from the release page.",
                    dir.display()
                ));
            }
        }
        if let InstallKind::WindowsSetup(dir) = self {
            // An all-users install wants admin rights, which a silent
            // setup can't ask for.
            if !writable(dir) {
                return Some(
                    "FreeBV is installed for all users. Download and run the new setup \
                     from the release page."
                        .into(),
                );
            }
        }
        None
    }

    /// Label of the button that installs.
    pub fn action_label(&self) -> &'static str {
        match self {
            InstallKind::MacApp(_) => "Download",
            _ => "Update",
        }
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".freebv-write-test-{}", std::process::id()));
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Progress shared with the download thread.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

/// A downloaded and verified update, ready for the last step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Staged {
    /// Already in place; restarting runs the new version.
    Replaced { relaunch: PathBuf },
    /// Run this setup, then start FreeBV again from `exe`.
    Setup { setup: PathBuf, exe: PathBuf },
    /// The disk image was opened for the user.
    DiskImage(PathBuf),
}

fn get(url_public: &str, url_api: &str) -> Result<ureq::Body, String> {
    // With a token (private repository), assets come from the API.
    let (url, tok) = match token() {
        Some(t) if !url_api.is_empty() => (url_api, Some(t)),
        _ => (url_public, None),
    };
    let mut req = agent(true)
        .get(url)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/octet-stream");
    if let Some(t) = tok {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    req.call()
        .map(|r| r.into_body())
        .map_err(|e| format!("download failed: {e}"))
}

/// Downloads a text file of `release`.
fn small_file(release: &Release, name: &str, limit: u64) -> Result<String, String> {
    let a = release
        .assets
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("the release has no {name}"))?;
    let mut text = String::new();
    get(&a.browser_download_url, &a.url)?
        .with_config()
        .limit(limit)
        .reader()
        .read_to_string(&mut text)
        .map_err(|e| format!("download failed: {e}"))?;
    Ok(text)
}

/// Finds `name` in a `sha256sum` listing.
pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, file) = l.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

/// Streams `body` into `dest`, returning its SHA-256 as hex.
fn save(mut body: ureq::Body, dest: &Path, progress: &Progress) -> Result<String, String> {
    let mut out = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut reader = body.with_config().limit(MAX_DOWNLOAD).reader();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("download failed: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .map_err(|e| format!("{}: {e}", dest.display()))?;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    out.sync_all().map_err(|e| e.to_string())?;
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads, verifies and stages the update (blocking; run it on a
/// worker thread).
pub fn install(
    kind: &InstallKind,
    release: &Release,
    progress: &Progress,
) -> Result<Staged, String> {
    if let Some(why) = kind.blocker(release) {
        return Err(why);
    }
    let asset = kind.asset(release).ok_or("no download for this system")?;
    let sums = small_file(release, "SHA256SUMS", 1 << 20)?;
    let keys = release_sign::keys();
    if !keys.is_empty() {
        let sig = small_file(release, release_sign::SIG_NAME, release_sign::MAX_SIG)?;
        release_sign::verify(&keys, sums.as_bytes(), &sig, &release.tag)?;
    }
    let want = checksum_for(&sums, &asset.name)
        .ok_or_else(|| format!("{} is not in the release's checksums", asset.name))?;

    // Download next to where it goes (same filesystem, so the final move is
    // a rename), or into a temporary folder.
    let dir = match kind {
        InstallKind::AppImage(p) => p
            .parent()
            .map(Path::to_path_buf)
            .ok_or("bad AppImage path")?,
        _ => {
            let d = std::env::temp_dir().join("freebv-update");
            std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
            d
        }
    };
    let file = dir.join(format!(".{}.download", asset.name));
    progress.total.store(asset.size, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    let got =
        get(&asset.browser_download_url, &asset.url).and_then(|body| save(body, &file, progress));
    let got = match got {
        Ok(h) => h,
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            return Err(e);
        }
    };
    if got != want {
        let _ = std::fs::remove_file(&file);
        return Err(format!(
            "The download of {} does not match its checksum and was deleted.",
            asset.name
        ));
    }

    match kind {
        InstallKind::AppImage(target) => {
            set_executable(&file)?;
            std::fs::rename(&file, target).map_err(|e| format!("{}: {e}", target.display()))?;
            Ok(Staged::Replaced {
                relaunch: target.clone(),
            })
        }
        InstallKind::WindowsSetup(dir) => {
            let setup = file.with_file_name(&asset.name);
            let _ = std::fs::remove_file(&setup);
            std::fs::rename(&file, &setup).map_err(|e| e.to_string())?;
            Ok(Staged::Setup {
                setup,
                exe: dir.join("freebv.exe"),
            })
        }
        InstallKind::WindowsPortable(target) => {
            let unpacked = file.with_file_name(format!("unpacked-{}", release.version));
            let _ = std::fs::remove_dir_all(&unpacked);
            unzip(&file, &unpacked)?;
            let _ = std::fs::remove_file(&file);
            let root = single_child_dir(&unpacked).unwrap_or(unpacked.clone());
            replace_tree(&root, target)?;
            let _ = std::fs::remove_dir_all(&unpacked);
            Ok(Staged::Replaced {
                relaunch: target.join("freebv.exe"),
            })
        }
        InstallKind::MacApp(_) => {
            let dmg = file.with_file_name(&asset.name);
            let _ = std::fs::remove_file(&dmg);
            std::fs::rename(&file, &dmg).map_err(|e| e.to_string())?;
            std::process::Command::new("open")
                .arg(&dmg)
                .spawn()
                .map_err(|e| format!("could not open {}: {e}", dmg.display()))?;
            Ok(Staged::DiskImage(dmg))
        }
        InstallKind::Packaged(_) | InstallKind::Other => Err("can't update this install".into()),
    }
}

#[cfg(unix)]
fn set_executable(p: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn set_executable(_: &Path) -> Result<(), String> {
    Ok(())
}

/// Unpacks a zip with the tools Windows ships (PowerShell). Paths go in
/// through the environment, so no quoting is involved.
fn unzip(zip: &Path, dest: &Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new("powershell");
    // FreeBV is a GUI program, so a console child would get a window of
    // its own; keep it hidden.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let status = cmd
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Expand-Archive -LiteralPath $env:FREEBV_ZIP -DestinationPath $env:FREEBV_DEST -Force",
        ])
        .env("FREEBV_ZIP", zip)
        .env("FREEBV_DEST", dest)
        .status()
        .map_err(|e| format!("could not unpack the update: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("could not unpack the update ({status})"))
    }
}

/// The only entry of `dir`, if it is a folder (zips have a top folder).
fn single_child_dir(dir: &Path) -> Option<PathBuf> {
    let mut it = std::fs::read_dir(dir).ok()?.flatten();
    let first = it.next()?.path();
    (it.next().is_none() && first.is_dir()).then_some(first)
}

/// Moves every file under `from` into `to`. Existing files are renamed to
/// `*.freebv-old` first, which works even for the running exe and loaded
/// DLLs on Windows; [`cleanup_old`] removes them on the next start.
pub fn replace_tree(from: &Path, to: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(from)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
            replace_tree(&src, &dst)?;
            continue;
        }
        if dst.exists() {
            let mut old = dst.clone().into_os_string();
            old.push(OLD_SUFFIX);
            let old = PathBuf::from(old);
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&dst, &old).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
        std::fs::rename(&src, &dst)
            .or_else(|_| std::fs::copy(&src, &dst).map(|_| ()))
            .map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    Ok(())
}

/// Removes files a portable update moved aside.
pub fn cleanup_old(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            cleanup_old(&p);
        } else if p.to_string_lossy().ends_with(OLD_SUFFIX) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Starts the updated FreeBV (or the setup, which starts it afterwards).
/// The caller closes this window right after.
pub fn finish(staged: &Staged, args: &[std::ffi::OsString]) -> Result<(), String> {
    match staged {
        Staged::Replaced { relaunch } => std::process::Command::new(relaunch)
            .args(args)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not start {}: {e}", relaunch.display())),
        Staged::Setup { setup, exe } => run_setup(setup, exe),
        Staged::DiskImage(_) => Ok(()),
    }
}

#[cfg(windows)]
fn run_setup(setup: &Path, exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // PowerShell waits for the setup (which closes FreeBV if it's still
    // running), then starts the new FreeBV. Paths go in through the
    // environment, so no quoting is involved.
    std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Start-Sleep -Seconds 1; \
             Start-Process -Wait -FilePath $env:FREEBV_SETUP \
               -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART'; \
             Start-Process -FilePath $env:FREEBV_EXE",
        ])
        .env("FREEBV_SETUP", setup)
        .env("FREEBV_EXE", exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start the setup: {e}"))
}

#[cfg(not(windows))]
fn run_setup(setup: &Path, _exe: &Path) -> Result<(), String> {
    Err(format!("{} only runs on Windows", setup.display()))
}

/// Startup housekeeping after an update.
pub fn startup_cleanup() {
    if let InstallKind::WindowsPortable(dir) = InstallKind::detect() {
        cleanup_old(&dir);
    }
    let tmp = std::env::temp_dir().join("freebv-update");
    if tmp.is_dir() {
        let _ = std::fs::remove_dir_all(tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use semver::Version;

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.into(),
            browser_download_url: format!("https://example.invalid/{name}"),
            url: String::new(),
            size: 1,
        }
    }

    fn release() -> Release {
        let v = "0.1.0-alpha.2";
        Release {
            version: Version::parse(v).unwrap(),
            tag: format!("v{v}"),
            title: String::new(),
            html_url: String::new(),
            notes: String::new(),
            prerelease: true,
            assets: [
                format!("FreeBV-{v}-x86_64.AppImage"),
                format!("freebv-{v}-linux-x86_64.tar.gz"),
                format!("freebv-{v}-windows-x86_64.zip"),
                format!("freebv-{v}-windows-x86_64-setup.exe"),
                format!("freebv-{v}-macos-universal.dmg"),
                format!("freebv-{v}-macos-universal.zip"),
                "SHA256SUMS".into(),
            ]
            .iter()
            .map(|n| asset(n))
            .collect(),
        }
    }

    #[test]
    fn picks_asset_per_install() {
        let r = release();
        let name = |k: InstallKind| k.asset(&r).map(|a| a.name.clone());
        if std::env::consts::ARCH == "x86_64" {
            assert_eq!(
                name(InstallKind::AppImage("/a".into())).as_deref(),
                Some("FreeBV-0.1.0-alpha.2-x86_64.AppImage")
            );
            assert_eq!(
                name(InstallKind::WindowsSetup("/a".into())).as_deref(),
                Some("freebv-0.1.0-alpha.2-windows-x86_64-setup.exe")
            );
            assert_eq!(
                name(InstallKind::WindowsPortable("/a".into())).as_deref(),
                Some("freebv-0.1.0-alpha.2-windows-x86_64.zip")
            );
        }
        assert_eq!(
            name(InstallKind::MacApp("/a".into())).as_deref(),
            Some("freebv-0.1.0-alpha.2-macos-universal.dmg")
        );
        assert_eq!(name(InstallKind::Other), None);
        assert_eq!(name(InstallKind::Packaged("nix".into())), None);
        assert!(InstallKind::Packaged("nix".into())
            .blocker(&r)
            .unwrap()
            .contains("nix"));
    }

    #[test]
    fn no_checksums_no_update() {
        let mut r = release();
        r.assets.retain(|a| a.name != "SHA256SUMS");
        assert!(InstallKind::MacApp("/a".into()).blocker(&r).is_some());
    }

    #[test]
    fn unsigned_releases_are_refused_once_there_is_a_key() {
        let mac = InstallKind::MacApp("/a".into());
        let mut r = release();
        assert_eq!(mac.blocker_with(&r, false), None);
        assert!(mac.blocker_with(&r, true).unwrap().contains("signed"));
        r.assets.push(asset("SHA256SUMS.minisig"));
        assert_eq!(mac.blocker_with(&r, true), None);
    }

    #[test]
    fn reads_sha256sums() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{a}  FreeBV-1-x86_64.AppImage\n{b} *freebv-1.zip\nbad line\n");
        assert_eq!(checksum_for(&sums, "FreeBV-1-x86_64.AppImage"), Some(a));
        assert_eq!(checksum_for(&sums, "freebv-1.zip"), Some("b".repeat(64)));
        assert_eq!(checksum_for(&sums, "missing"), None);
        assert_eq!(checksum_for("abc  x", "x"), None);
    }

    #[test]
    fn hashes() {
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            hex(&h.finalize()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn replaces_and_cleans_up() {
        let base = std::env::temp_dir().join(format!("freebv-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let new = base.join("new");
        let app = base.join("app");
        std::fs::create_dir_all(new.join("sub")).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(new.join("freebv.exe"), "new").unwrap();
        std::fs::write(new.join("sub/x.txt"), "new").unwrap();
        std::fs::write(app.join("freebv.exe"), "old").unwrap();
        std::fs::write(app.join("keep.txt"), "mine").unwrap();
        replace_tree(&new, &app).unwrap();
        assert_eq!(
            std::fs::read_to_string(app.join("freebv.exe")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(app.join("sub/x.txt")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(app.join("keep.txt")).unwrap(),
            "mine"
        );
        let old = app.join(format!("freebv.exe{OLD_SUFFIX}"));
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
        cleanup_old(&app);
        assert!(!old.exists());
        assert!(app.join("freebv.exe").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}

/// Downloads the real AppImage of the newest release over a scratch file,
/// checksum included. Needs the network:
/// `cargo test -p freebv-app live_appimage -- --ignored`
#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore]
fn live_appimage_update() {
    let list = crate::update::fetch_releases().expect("release list");
    let r = crate::update::newest(list, &semver::Version::new(0, 0, 0), true).expect("a release");
    let dir = std::env::temp_dir().join(format!("freebv-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("FreeBV.AppImage");
    std::fs::write(&target, "old").unwrap();
    let kind = InstallKind::AppImage(target.clone());
    let staged = install(&kind, &r, &Progress::default()).expect("install");
    assert_eq!(
        staged,
        Staged::Replaced {
            relaunch: target.clone()
        }
    );
    let meta = std::fs::metadata(&target).unwrap();
    assert!(meta.len() > 1_000_000);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(meta.permissions().mode() & 0o111, 0o111);
    let out = std::process::Command::new(&target)
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .arg("--help")
        .output()
        .unwrap();
    eprintln!("{}", String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}
