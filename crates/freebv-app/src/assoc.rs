//! Opening files from outside the app, and making FreeBV the default app
//! for boardview files and PDFs.
//!
//! - Which files are PDFs (they open in the schematic viewer, not as boards).
//! - "Set as default": per-user file associations, written on request only.
//!   Linux: a .desktop file, a shared-mime-info package and
//!   `~/.config/mimeapps.list` under the XDG data/config homes. Windows:
//!   ProgIDs and capabilities under `HKEY_CURRENT_USER\Software`. macOS:
//!   Launch Services handlers for the types the bundle's Info.plist declares.
//! - macOS hands double-clicked files to a running app as an "open URLs"
//!   event rather than on the command line; [`take_opened`] returns them.

use std::path::{Path, PathBuf};

/// One file type FreeBV can be registered for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileType {
    pub ext: &'static str,
    pub description: &'static str,
}

impl FileType {
    /// The MIME type FreeBV declares for this extension on Linux.
    pub fn mime(self) -> String {
        if self.ext == "pdf" {
            "application/pdf".into()
        } else {
            format!("application/x-freebv-{}", self.ext.replace('_', "-"))
        }
    }

    /// The uniform type identifier the macOS bundle declares.
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn uti(self) -> String {
        if self.ext == "pdf" {
            "com.adobe.pdf".into()
        } else {
            format!("io.github.mmorokk.freebv.{}", self.ext.replace('_', "-"))
        }
    }
}

/// Board extensions FreeBV offers to open by default. Generic extensions
/// some formats also use (.xml, .zip, .txt) are left out on purpose: taking
/// those over would break every other file of that kind.
pub const BOARD_TYPES: &[FileType] = &[
    FileType {
        ext: "brd",
        description: "Boardview / Eagle board",
    },
    FileType {
        ext: "bdv",
        description: "BDV boardview",
    },
    FileType {
        ext: "bvr",
        description: "BVR boardview",
    },
    FileType {
        ext: "fz",
        description: "ASUS FZ boardview",
    },
    FileType {
        ext: "cad",
        description: "GenCAD board",
    },
    FileType {
        ext: "gcd",
        description: "GenCAD board",
    },
    FileType {
        ext: "kicad_pcb",
        description: "KiCad board",
    },
    FileType {
        ext: "asc",
        description: "PADS ASCII board",
    },
    FileType {
        ext: "hyp",
        description: "HyperLynx board",
    },
    FileType {
        ext: "cvg",
        description: "IPC-2581 board",
    },
    FileType {
        ext: "alg",
        description: "Allegro extract",
    },
    FileType {
        ext: "epro",
        description: "EasyEDA Pro project",
    },
    FileType {
        ext: "tvw",
        description: "Teboview boardview",
    },
    FileType {
        ext: "cae",
        description: "ASUS CAE boardview",
    },
    FileType {
        ext: "cst",
        description: "CST boardview",
    },
    FileType {
        ext: "pcbdoc",
        description: "Altium board",
    },
];

pub const PDF_TYPE: FileType = FileType {
    ext: "pdf",
    description: "PDF document",
};

/// True for files that open in the PDF viewer rather than as a board.
pub fn is_pdf(path: &Path) -> bool {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return true;
    }
    // A PDF without the extension: look at the header.
    use std::io::Read;
    let mut head = [0u8; 5];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"%PDF-"
}

/// Files given to the app at once (command line, drop, Finder), split into
/// the first board and the first PDF. Folders and missing paths are skipped.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OpenRequest {
    pub board: Option<PathBuf>,
    pub pdf: Option<PathBuf>,
    /// A `.fbvpack` to import.
    pub pack: Option<PathBuf>,
}

impl OpenRequest {
    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> OpenRequest {
        let mut r = OpenRequest::default();
        for p in paths {
            if p.as_os_str().is_empty() || p.is_dir() {
                continue;
            }
            if is_pack(&p) {
                r.pack.get_or_insert(p);
            } else if is_pdf(&p) {
                r.pdf.get_or_insert(p);
            } else {
                r.board.get_or_insert(p);
            }
        }
        r
    }

    pub fn is_empty(&self) -> bool {
        self.board.is_none() && self.pdf.is_none() && self.pack.is_none()
    }
}

/// True for `.fbvpack` files.
pub fn is_pack(p: &std::path::Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(freebv_store::proto::pack::EXTENSION))
}

/// What to register in [`register`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub exts: Vec<&'static str>,
    pub pdf: bool,
}

impl Default for Selection {
    fn default() -> Self {
        Selection {
            exts: BOARD_TYPES.iter().map(|t| t.ext).collect(),
            pdf: false,
        }
    }
}

impl Selection {
    pub fn types(&self) -> Vec<FileType> {
        let mut v: Vec<FileType> = BOARD_TYPES
            .iter()
            .copied()
            .filter(|t| self.exts.contains(&t.ext))
            .collect();
        if self.pdf {
            v.push(PDF_TYPE);
        }
        v
    }
}

/// Every type FreeBV can open, for the packaged desktop file and plist.
pub fn all_types() -> Vec<FileType> {
    let mut v = BOARD_TYPES.to_vec();
    v.push(PDF_TYPE);
    v
}

// --------------------------------------------------------------- dispatch

/// Makes FreeBV the default app for `sel`. Returns a message for the user.
pub fn register(sel: &Selection) -> Result<String, String> {
    if sel.types().is_empty() {
        return Err("Pick at least one file type.".into());
    }
    #[cfg(target_os = "windows")]
    return windows::register(sel);
    #[cfg(target_os = "macos")]
    return macos::register(sel);
    #[cfg(all(unix, not(target_os = "macos")))]
    return linux::register(sel);
    #[allow(unreachable_code)]
    Err("Not supported on this system.".into())
}

/// Removes what [`register`] wrote.
pub fn unregister() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    return windows::unregister();
    #[cfg(target_os = "macos")]
    return macos::unregister();
    #[cfg(all(unix, not(target_os = "macos")))]
    return linux::unregister();
    #[allow(unreachable_code)]
    Err("Not supported on this system.".into())
}

/// The program file associations should start: the AppImage itself when
/// running from one (the mounted path changes every run), else this exe.
fn launch_exe() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
        if p.is_file() {
            return Ok(p);
        }
    }
    let exe = std::env::current_exe().map_err(|e| format!("can't find FreeBV's program: {e}"))?;
    Ok(exe.canonicalize().unwrap_or(exe))
}

// ------------------------------------------------------------------ Linux

/// Linux and other freedesktop systems. Pure text builders are public so the
/// packaged files can be checked against them.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub mod linux {
    use super::*;

    pub const DESKTOP_ID: &str = "freebv.desktop";
    const MIME_PACKAGE: &str = "freebv.xml";
    const ICON: &str = include_str!("../../../packaging/freebv.svg");

    /// Quotes a path for a desktop entry's Exec key.
    pub fn exec_quote(path: &str) -> String {
        let mut s = String::from("\"");
        for c in path.chars() {
            match c {
                '"' | '`' | '$' | '\\' => {
                    s.push('\\');
                    s.push(c);
                }
                '%' => s.push_str("%%"),
                c => s.push(c),
            }
        }
        s.push('"');
        s
    }

    /// The desktop entry. `exec` is the program (`freebv` in packages, an
    /// absolute path when registered from the app).
    pub fn desktop_entry(exec: &str) -> String {
        let mimes: Vec<String> = all_types().iter().map(|t| t.mime()).collect();
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=FreeBV\n\
             GenericName=Boardview Viewer\n\
             Comment=Free and open source PCB boardview viewer\n\
             Exec={exec} %F\n\
             Icon=freebv\n\
             Terminal=false\n\
             Categories=Development;Electronics;\n\
             MimeType={};\n\
             StartupWMClass=freebv\n",
            mimes.join(";")
        )
    }

    /// A shared-mime-info package declaring a type for each board extension.
    pub fn mime_xml() -> String {
        let mut s = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n",
        );
        for t in BOARD_TYPES {
            s.push_str(&format!(
                "  <mime-type type=\"{}\">\n    <comment>{}</comment>\n    \
                 <icon name=\"freebv\"/>\n    <glob pattern=\"*.{}\"/>\n  </mime-type>\n",
                t.mime(),
                t.description,
                t.ext
            ));
        }
        s.push_str("</mime-info>\n");
        s
    }

    /// `text` (a mimeapps.list) with `desktop` made the default for `mimes`,
    /// and listed first among the added associations.
    pub fn with_defaults(text: &str, desktop: &str, mimes: &[String]) -> String {
        let mut doc = Ini::parse(text);
        for m in mimes {
            doc.set("Default Applications", m, &format!("{desktop};"));
            let added = doc.get("Added Associations", m).unwrap_or_default();
            let mut list: Vec<&str> = added
                .split(';')
                .filter(|s| !s.is_empty() && *s != desktop)
                .collect();
            list.insert(0, desktop);
            doc.set("Added Associations", m, &format!("{};", list.join(";")));
        }
        doc.to_string()
    }

    /// `text` with `desktop` taken out of every default and association.
    pub fn without(text: &str, desktop: &str) -> String {
        let mut doc = Ini::parse(text);
        for section in ["Default Applications", "Added Associations"] {
            for key in doc.keys(section) {
                let v = doc.get(section, &key).unwrap_or_default();
                let rest: Vec<&str> = v
                    .split(';')
                    .filter(|s| !s.is_empty() && *s != desktop)
                    .collect();
                if rest.is_empty() {
                    doc.remove(section, &key);
                } else {
                    doc.set(section, &key, &format!("{};", rest.join(";")));
                }
            }
        }
        doc.to_string()
    }

    /// A small order-keeping INI editor: enough for mimeapps.list, and keeps
    /// comments and sections it doesn't touch as they were.
    struct Ini {
        /// (section name, lines in it). The first entry is the preamble.
        sections: Vec<(String, Vec<String>)>,
    }

    impl Ini {
        fn parse(text: &str) -> Ini {
            let mut sections = vec![(String::new(), Vec::new())];
            for line in text.lines() {
                let t = line.trim();
                if t.starts_with('[') && t.ends_with(']') {
                    sections.push((t[1..t.len() - 1].to_string(), Vec::new()));
                } else {
                    sections.last_mut().unwrap().1.push(line.to_string());
                }
            }
            Ini { sections }
        }

        fn split(line: &str) -> Option<(&str, &str)> {
            let t = line.trim_start();
            if t.starts_with('#') {
                return None;
            }
            let (k, v) = t.split_once('=')?;
            Some((k.trim(), v.trim()))
        }

        fn get(&self, section: &str, key: &str) -> Option<String> {
            let (_, lines) = self.sections.iter().find(|(n, _)| n == section)?;
            lines
                .iter()
                .filter_map(|l| Self::split(l))
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        }

        fn keys(&self, section: &str) -> Vec<String> {
            self.sections
                .iter()
                .filter(|(n, _)| n == section)
                .flat_map(|(_, lines)| lines.iter().filter_map(|l| Self::split(l)))
                .map(|(k, _)| k.to_string())
                .collect()
        }

        fn set(&mut self, section: &str, key: &str, value: &str) {
            let line = format!("{key}={value}");
            let idx = match self.sections.iter().position(|(n, _)| n == section) {
                Some(i) => i,
                None => {
                    self.sections.push((section.to_string(), Vec::new()));
                    self.sections.len() - 1
                }
            };
            let lines = &mut self.sections[idx].1;
            if let Some(l) = lines
                .iter_mut()
                .find(|l| Self::split(l).is_some_and(|(k, _)| k == key))
            {
                *l = line;
            } else {
                // Before any trailing blank lines, so sections stay tidy.
                let at = lines
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .map_or(0, |i| i + 1);
                lines.insert(at, line);
            }
        }

        fn remove(&mut self, section: &str, key: &str) {
            for (n, lines) in &mut self.sections {
                if n == section {
                    lines.retain(|l| Self::split(l).is_none_or(|(k, _)| k != key));
                }
            }
        }
    }

    impl std::fmt::Display for Ini {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            for (i, (name, lines)) in self.sections.iter().enumerate() {
                if i > 0 {
                    writeln!(f, "[{name}]")?;
                }
                for l in lines {
                    writeln!(f, "{l}")?;
                }
            }
            Ok(())
        }
    }

    fn home_dir(var: &str, fallback: &str) -> Result<PathBuf, String> {
        if let Some(p) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(p));
        }
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        Ok(PathBuf::from(home).join(fallback))
    }

    /// Where the files go: (data home, config home).
    pub fn dirs() -> Result<(PathBuf, PathBuf), String> {
        Ok((
            home_dir("XDG_DATA_HOME", ".local/share")?,
            home_dir("XDG_CONFIG_HOME", ".config")?,
        ))
    }

    fn write(path: &Path, text: &str) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Runs a cache refresh tool if it is installed. Missing tools are fine:
    /// desktops rebuild these caches themselves, just later.
    fn refresh(cmd: &str, dir: &Path) {
        let _ = std::process::Command::new(cmd)
            .arg(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    /// Writes the files under `data`/`config` (separate so tests can use a
    /// temporary folder).
    pub fn install(data: &Path, config: &Path, exe: &Path, sel: &Selection) -> Result<(), String> {
        let apps = data.join("applications");
        let mime = data.join("mime");
        let entry = desktop_entry(&exec_quote(&exe.to_string_lossy()));
        write(&apps.join(DESKTOP_ID), &entry)?;
        write(&mime.join("packages").join(MIME_PACKAGE), &mime_xml())?;
        write(&data.join("icons/hicolor/scalable/apps/freebv.svg"), ICON)?;
        let list = config.join("mimeapps.list");
        let old = std::fs::read_to_string(&list).unwrap_or_default();
        let mut mimes: Vec<String> = sel.types().iter().map(|t| t.mime()).collect();
        // KiCad registers its own type for .kicad_pcb; whichever glob wins,
        // FreeBV should be the default for it.
        if sel.exts.contains(&"kicad_pcb") {
            mimes.push("application/x-kicad-pcb".into());
        }
        write(&list, &with_defaults(&old, DESKTOP_ID, &mimes))?;
        Ok(())
    }

    /// Takes out what [`install`] wrote.
    pub fn uninstall(data: &Path, config: &Path) -> Result<(), String> {
        let _ = std::fs::remove_file(data.join("applications").join(DESKTOP_ID));
        let _ = std::fs::remove_file(data.join("mime/packages").join(MIME_PACKAGE));
        let _ = std::fs::remove_file(data.join("icons/hicolor/scalable/apps/freebv.svg"));
        let list = config.join("mimeapps.list");
        if let Ok(old) = std::fs::read_to_string(&list) {
            write(&list, &without(&old, DESKTOP_ID))?;
        }
        Ok(())
    }

    pub fn register(sel: &Selection) -> Result<String, String> {
        let (data, config) = dirs()?;
        let exe = launch_exe()?;
        install(&data, &config, &exe, sel)?;
        refresh("update-mime-database", &data.join("mime"));
        refresh("update-desktop-database", &data.join("applications"));
        let n = sel.types().len();
        Ok(format!(
            "FreeBV now opens {n} file type{} by default. It starts {}; if you move it, set it as default again.",
            if n == 1 { "" } else { "s" },
            exe.display()
        ))
    }

    pub fn unregister() -> Result<String, String> {
        let (data, config) = dirs()?;
        uninstall(&data, &config)?;
        refresh("update-mime-database", &data.join("mime"));
        refresh("update-desktop-database", &data.join("applications"));
        Ok("FreeBV is no longer the default app for any file type.".into())
    }
}

// ---------------------------------------------------------------- Windows

/// Windows: everything under HKEY_CURRENT_USER, so no admin rights needed.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub mod windows {
    use super::*;

    pub const PROGID_BOARD: &str = "FreeBV.Board";
    pub const PROGID_PDF: &str = "FreeBV.Pdf";
    const CLASSES: &str = r"HKEY_CURRENT_USER\Software\Classes";
    const CAPS: &str = r"HKEY_CURRENT_USER\Software\FreeBV\Capabilities";

    fn progid(t: FileType) -> &'static str {
        if t.ext == "pdf" {
            PROGID_PDF
        } else {
            PROGID_BOARD
        }
    }

    /// A .reg string value, escaped.
    fn s(v: &str) -> String {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    }

    /// The registry file that registers FreeBV at `exe` for `sel`. Board
    /// extensions also get FreeBV as their per-user default; Windows still
    /// lets a choice the user made in "Open with" win. PDFs only get FreeBV
    /// added to "Open with", since Windows protects the PDF default; the
    /// Settings page FreeBV opens afterwards is where it is picked.
    pub fn reg_file(exe: &Path, sel: &Selection) -> String {
        let exe = exe.to_string_lossy();
        let command = format!("\"{exe}\" \"%1\"");
        let mut r = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
        let mut key = |path: String, values: &[(&str, String)]| {
            r.push_str(&format!("[{path}]\r\n"));
            for (name, v) in values {
                if name.is_empty() {
                    r.push_str(&format!("@={v}\r\n"));
                } else {
                    r.push_str(&format!("{}={v}\r\n", s(name)));
                }
            }
            r.push_str("\r\n");
        };
        for (id, desc) in [
            (PROGID_BOARD, "Boardview file"),
            (PROGID_PDF, "PDF document"),
        ] {
            key(format!(r"{CLASSES}\{id}"), &[("", s(desc))]);
            key(
                format!(r"{CLASSES}\{id}\DefaultIcon"),
                &[("", s(&format!("{exe},0")))],
            );
            key(
                format!(r"{CLASSES}\{id}\shell\open\command"),
                &[("", s(&command))],
            );
        }
        key(
            format!(r"{CLASSES}\Applications\freebv.exe"),
            &[("FriendlyAppName", s("FreeBV"))],
        );
        key(
            format!(r"{CLASSES}\Applications\freebv.exe\shell\open\command"),
            &[("", s(&command))],
        );
        let types = sel.types();
        let supported: Vec<(String, String)> = types
            .iter()
            .map(|t| (format!(".{}", t.ext), s("")))
            .collect();
        let supported: Vec<(&str, String)> = supported
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        key(
            format!(r"{CLASSES}\Applications\freebv.exe\SupportedTypes"),
            &supported,
        );
        key(
            CAPS.to_string(),
            &[
                ("ApplicationName", s("FreeBV")),
                (
                    "ApplicationDescription",
                    s("Free and open source PCB boardview viewer"),
                ),
            ],
        );
        let assoc: Vec<(String, String)> = types
            .iter()
            .map(|t| (format!(".{}", t.ext), s(progid(*t))))
            .collect();
        let assoc: Vec<(&str, String)> =
            assoc.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        key(format!(r"{CAPS}\FileAssociations"), &assoc);
        key(
            r"HKEY_CURRENT_USER\Software\RegisteredApplications".to_string(),
            &[("FreeBV", s(r"Software\FreeBV\Capabilities"))],
        );
        for t in &types {
            if t.ext == "pdf" {
                key(
                    format!(r"{CLASSES}\.pdf\OpenWithProgids"),
                    &[(PROGID_PDF, s(""))],
                );
            } else {
                key(format!(r"{CLASSES}\.{}", t.ext), &[("", s(PROGID_BOARD))]);
                key(
                    format!(r"{CLASSES}\.{}\OpenWithProgids", t.ext),
                    &[(PROGID_BOARD, s(""))],
                );
            }
        }
        r
    }

    /// The registry file that undoes [`reg_file`]. `ours` lists the board
    /// extensions whose per-user default is FreeBV now (only those are
    /// reset; another app's choice is left alone).
    pub fn unreg_file(ours: &[&str]) -> String {
        let mut r = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
        for k in [
            format!(r"{CLASSES}\{PROGID_BOARD}"),
            format!(r"{CLASSES}\{PROGID_PDF}"),
            format!(r"{CLASSES}\Applications\freebv.exe"),
            r"HKEY_CURRENT_USER\Software\FreeBV".to_string(),
        ] {
            r.push_str(&format!("[-{k}]\r\n\r\n"));
        }
        r.push_str("[HKEY_CURRENT_USER\\Software\\RegisteredApplications]\r\n\"FreeBV\"=-\r\n\r\n");
        for ext in ours {
            r.push_str(&format!("[{CLASSES}\\.{ext}]\r\n@=-\r\n\r\n"));
            r.push_str(&format!(
                "[{CLASSES}\\.{ext}\\OpenWithProgids]\r\n\"{PROGID_BOARD}\"=-\r\n\r\n"
            ));
        }
        r
    }

    #[cfg(target_os = "windows")]
    fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW)
    }

    /// Imports a .reg text with reg.exe (one call, all or nothing).
    #[cfg(target_os = "windows")]
    fn import(text: &str) -> Result<(), String> {
        let path = std::env::temp_dir().join(format!("freebv-assoc-{}.reg", std::process::id()));
        // reg.exe wants UTF-16 LE with a byte order mark.
        let mut bytes = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        let out = hidden(std::process::Command::new("reg").arg("import").arg(&path)).output();
        let _ = std::fs::remove_file(&path);
        let out = out.map_err(|e| format!("can't run reg.exe: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "reg.exe failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    #[cfg(target_os = "windows")]
    fn notify_shell() {
        freebv_os::notify_associations_changed();
    }

    #[cfg(target_os = "windows")]
    pub fn register(sel: &Selection) -> Result<String, String> {
        let exe = launch_exe()?;
        import(&reg_file(&exe, sel))?;
        notify_shell();
        let mut msg = format!(
            "FreeBV now opens {} board file type(s) by default.",
            sel.types().iter().filter(|t| t.ext != "pdf").count()
        );
        if sel.pdf {
            // Windows only lets the user pick the PDF default, in Settings.
            let _ = hidden(std::process::Command::new("cmd").args([
                "/C",
                "start",
                "",
                "ms-settings:defaultapps?registeredAppUser=FreeBV",
            ]))
            .status();
            msg.push_str(" For PDFs, pick FreeBV in the Default apps page Windows just opened.");
        }
        msg.push_str(" If you move freebv.exe, set it as default again.");
        Ok(msg)
    }

    /// Board extensions whose per-user default is FreeBV's ProgID.
    #[cfg(target_os = "windows")]
    fn ours() -> Vec<&'static str> {
        BOARD_TYPES
            .iter()
            .map(|t| t.ext)
            .filter(|ext| {
                hidden(std::process::Command::new("reg").args([
                    "query",
                    &format!(r"HKCU\Software\Classes\.{ext}"),
                    "/ve",
                ]))
                .output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(PROGID_BOARD))
            })
            .collect()
    }

    #[cfg(target_os = "windows")]
    pub fn unregister() -> Result<String, String> {
        import(&unreg_file(&ours()))?;
        notify_shell();
        Ok("FreeBV is no longer registered for any file type.".into())
    }
}

// ------------------------------------------------------------------ macOS

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    pub fn register(sel: &Selection) -> Result<String, String> {
        let id = freebv_os::bundle_id().ok_or(
            "FreeBV isn't running from FreeBV.app, so macOS can't use it as a default app.",
        )?;
        let mut failed = Vec::new();
        for t in sel.types() {
            // Another app may already own the extension's type; set
            // FreeBV as the handler for whichever type macOS uses.
            let uti = freebv_os::uti_for_extension(t.ext).unwrap_or_else(|| t.uti());
            if freebv_os::set_default_handler(&uti, &id).is_err() {
                failed.push(format!(".{}", t.ext));
            }
        }
        if failed.is_empty() {
            Ok(format!(
                "FreeBV now opens {} file type(s) by default.",
                sel.types().len()
            ))
        } else {
            Err(format!(
                "macOS refused {}. Use Finder's Get Info > Open with > Change All instead.",
                failed.join(", ")
            ))
        }
    }

    pub fn unregister() -> Result<String, String> {
        // Launch Services has no "unset": give PDFs back to Preview, and
        // leave board files to whichever app the user picks next.
        let id = freebv_os::bundle_id().unwrap_or_default();
        let pdf = freebv_os::uti_for_extension("pdf").unwrap_or_else(|| PDF_TYPE.uti());
        if freebv_os::default_handler(&pdf).is_some_and(|h| h.eq_ignore_ascii_case(&id)) {
            let _ = freebv_os::set_default_handler(&pdf, "com.apple.Preview");
        }
        Ok(
            "PDFs open in Preview again. For board files, pick another app with Finder's \
            Get Info > Open with > Change All."
                .into(),
        )
    }
}

/// Call once before the event loop starts.
pub fn install_open_handler() {
    freebv_os::install_open_handler();
}

/// Lets OS file-open events repaint the window.
pub fn set_context(ctx: &egui::Context) {
    let ctx = ctx.clone();
    freebv_os::set_waker(move || ctx.request_repaint());
}

/// Files the OS asked the running app to open since the last call.
pub fn take_opened() -> Vec<PathBuf> {
    freebv_os::take_opened()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Git on Windows may check text files out with CRLF line endings.
    fn lf(s: &str) -> String {
        s.replace("\r\n", "\n")
    }

    #[test]
    fn packaged_desktop_file_matches() {
        let packaged = include_str!("../../../packaging/linux/freebv.desktop");
        assert_eq!(lf(packaged), linux::desktop_entry("freebv"));
    }

    #[test]
    fn packaged_mime_package_matches() {
        let packaged = include_str!("../../../packaging/linux/freebv-mime.xml");
        assert_eq!(lf(packaged), linux::mime_xml());
    }

    #[test]
    fn info_plist_declares_every_type() {
        let plist = include_str!("../../../packaging/macos/Info.plist");
        for t in all_types() {
            assert!(
                plist.contains(&format!("<string>{}</string>", t.uti())),
                "{}",
                t.uti()
            );
            if t.ext != "pdf" {
                assert!(
                    plist.contains(&format!("<string>{}</string>", t.ext)),
                    "{}",
                    t.ext
                );
            }
        }
    }

    #[test]
    fn board_types_cover_format_extensions() {
        // Every distinctive extension a parser accepts is offered.
        for f in freebv_formats::Format::ALL {
            for e in f.extensions() {
                // Generic extensions other programs own (".pcb" is also
                // PADS, Protel and more) are not offered.
                if matches!(*e, "xml" | "zip" | "txt" | "pcb") {
                    continue;
                }
                assert!(BOARD_TYPES.iter().any(|t| t.ext == *e), "missing .{e}");
            }
        }
    }

    #[test]
    fn exec_quoting() {
        assert_eq!(
            linux::exec_quote("/opt/My Apps/free\"bv$1%"),
            "\"/opt/My Apps/free\\\"bv\\$1%%\""
        );
    }

    #[test]
    fn mimeapps_list_edits() {
        let before = "# mine\n[Default Applications]\napplication/pdf=org.gnome.Evince.desktop;\ntext/plain=gedit.desktop;\n\n[Added Associations]\napplication/pdf=org.gnome.Evince.desktop;\n";
        let mimes = vec![
            "application/pdf".to_string(),
            "application/x-freebv-brd".to_string(),
        ];
        let after = linux::with_defaults(before, "freebv.desktop", &mimes);
        assert!(after.starts_with("# mine\n"));
        assert!(after.contains("application/pdf=freebv.desktop;\n"));
        assert!(after.contains("text/plain=gedit.desktop;\n"));
        assert!(after.contains("application/x-freebv-brd=freebv.desktop;\n"));
        assert!(after.contains("application/pdf=freebv.desktop;org.gnome.Evince.desktop;\n"));
        // Again: no duplicates.
        assert_eq!(
            linux::with_defaults(&after, "freebv.desktop", &mimes),
            after
        );
        let removed = linux::without(&after, "freebv.desktop");
        assert!(!removed.contains("freebv.desktop"));
        assert!(removed.contains("application/pdf=org.gnome.Evince.desktop;"));
        assert!(removed.contains("text/plain=gedit.desktop;"));
        // An empty file gets both sections.
        let fresh = linux::with_defaults("", "freebv.desktop", &mimes[1..]);
        assert_eq!(
            fresh,
            "[Default Applications]\napplication/x-freebv-brd=freebv.desktop;\n[Added Associations]\napplication/x-freebv-brd=freebv.desktop;\n"
        );
    }

    #[test]
    fn linux_install_and_uninstall() {
        let dir = std::env::temp_dir().join(format!("freebv-assoc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (data, config) = (dir.join("data"), dir.join("config"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=gedit.desktop;\n",
        )
        .unwrap();
        let sel = Selection {
            exts: vec!["brd", "kicad_pcb"],
            pdf: true,
        };
        linux::install(&data, &config, Path::new("/opt/FreeBV.AppImage"), &sel).unwrap();
        let entry = std::fs::read_to_string(data.join("applications/freebv.desktop")).unwrap();
        assert!(entry.contains("Exec=\"/opt/FreeBV.AppImage\" %F\n"));
        assert!(data.join("mime/packages/freebv.xml").is_file());
        let list = std::fs::read_to_string(config.join("mimeapps.list")).unwrap();
        for m in [
            "application/x-freebv-brd",
            "application/x-freebv-kicad-pcb",
            "application/x-kicad-pcb",
            "application/pdf",
        ] {
            assert!(list.contains(&format!("{m}=freebv.desktop;")), "{m}");
        }
        assert!(!list.contains("x-freebv-bvr"));
        linux::uninstall(&data, &config).unwrap();
        assert!(!data.join("applications/freebv.desktop").exists());
        let list = std::fs::read_to_string(config.join("mimeapps.list")).unwrap();
        assert_eq!(
            list,
            "[Default Applications]\ntext/plain=gedit.desktop;\n[Added Associations]\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_reg_file() {
        let sel = Selection {
            exts: vec!["brd", "fz"],
            pdf: true,
        };
        let r = windows::reg_file(Path::new(r"C:\Tools\Free BV\freebv.exe"), &sel);
        assert!(r.starts_with("Windows Registry Editor Version 5.00\r\n"));
        assert!(r.contains(
            "[HKEY_CURRENT_USER\\Software\\Classes\\FreeBV.Board\\shell\\open\\command]\r\n@=\"\\\"C:\\\\Tools\\\\Free BV\\\\freebv.exe\\\" \\\"%1\\\"\"\r\n"
        ));
        assert!(
            r.contains("[HKEY_CURRENT_USER\\Software\\Classes\\.brd]\r\n@=\"FreeBV.Board\"\r\n")
        );
        assert!(r.contains("[HKEY_CURRENT_USER\\Software\\Classes\\.fz\\OpenWithProgids]\r\n\"FreeBV.Board\"=\"\"\r\n"));
        // The PDF default is the user's to pick: only "Open with".
        assert!(!r.contains("[HKEY_CURRENT_USER\\Software\\Classes\\.pdf]\r\n"));
        assert!(r.contains("[HKEY_CURRENT_USER\\Software\\Classes\\.pdf\\OpenWithProgids]\r\n\"FreeBV.Pdf\"=\"\"\r\n"));
        assert!(r.contains("\".pdf\"=\"FreeBV.Pdf\"\r\n"));
        assert!(!r.contains(".bvr"));
        let u = windows::unreg_file(&["brd"]);
        assert!(u.contains("[-HKEY_CURRENT_USER\\Software\\Classes\\FreeBV.Board]"));
        assert!(u.contains("[HKEY_CURRENT_USER\\Software\\Classes\\.brd]\r\n@=-\r\n"));
        assert!(!u.contains(".fz"));
    }

    #[test]
    fn open_request_splits_boards_and_pdfs() {
        let fx =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/brd");
        let r = OpenRequest::from_paths([
            fx.clone(),
            fx.join("mlab-ALTIMET02-schematic.pdf"),
            fx.join("mlab-ALTIMET02.brd"),
            fx.join("thunderfly-TFRPM01.brd"),
        ]);
        assert_eq!(r.board, Some(fx.join("mlab-ALTIMET02.brd")));
        assert_eq!(r.pdf, Some(fx.join("mlab-ALTIMET02-schematic.pdf")));
        assert!(OpenRequest::from_paths([fx]).is_empty());
    }
}
