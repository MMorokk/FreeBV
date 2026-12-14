//! The prompt for a decryption key (ASUS FZ, ASUS CAE or XZZ PCB).
//!
//! FreeBV ships no keys and never fetches one by itself. When an encrypted
//! file opens without a working key, this window asks the user for one:
//! pasted as text, read from a file they pick, or downloaded from a URL they
//! type. The key is then saved in the local settings.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use freebv_formats::{FzKey, XzzKey};

/// Largest key file or download accepted, in bytes.
const MAX_KEY_TEXT: u64 = 64 * 1024;

/// Which kind of key a file needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Fz,
    Cae,
    Xzz,
}

impl KeyKind {
    fn format(self) -> &'static str {
        match self {
            KeyKind::Fz => "ASUS FZ",
            KeyKind::Cae => "ASUS CAE",
            KeyKind::Xzz => "XZZ PCB",
        }
    }

    fn short(self) -> &'static str {
        match self {
            KeyKind::Fz => "FZ",
            KeyKind::Cae => "CAE",
            KeyKind::Xzz => "XZZ",
        }
    }

    fn shape(self) -> &'static str {
        match self {
            KeyKind::Fz | KeyKind::Cae => "44 hexadecimal words",
            KeyKind::Xzz => "16 hexadecimal digits",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            KeyKind::Fz | KeyKind::Cae => "0x........ 0x........ ...",
            KeyKind::Xzz => "0x................",
        }
    }
}

/// A key the user entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileKey {
    Fz(FzKey),
    Cae(FzKey),
    Xzz(XzzKey),
}

impl FileKey {
    pub fn to_text(&self) -> String {
        match self {
            FileKey::Fz(k) | FileKey::Cae(k) => k.to_text(),
            FileKey::Xzz(k) => k.to_text(),
        }
    }
}

/// What the user did in the prompt this frame.
pub enum PromptOutcome {
    Open,
    Cancel,
    UseKey(FileKey),
}

/// State of an open key prompt.
pub struct KeyPrompt {
    pub kind: KeyKind,
    /// The file that needs the key; reopened once a key is given.
    pub path: PathBuf,
    /// True when a saved key did not decrypt the file.
    pub rejected: bool,
    text: String,
    url: String,
    status: Option<String>,
    fetch: Option<Receiver<Result<String, String>>>,
}

impl KeyPrompt {
    pub fn new(kind: KeyKind, path: PathBuf, rejected: bool) -> Self {
        KeyPrompt {
            kind,
            path,
            rejected,
            text: String::new(),
            url: String::new(),
            status: None,
            fetch: None,
        }
    }

    /// Sets the key text, as if pasted. Used by tests.
    #[cfg(test)]
    pub fn set_text(&mut self, text: &str) {
        self.text = text.to_owned();
    }

    /// Parses the current text, as the "Use key" button does.
    pub fn parsed(&self) -> Result<FileKey, String> {
        match self.kind {
            KeyKind::Fz => FzKey::parse(&self.text)
                .map(FileKey::Fz)
                .map_err(|e| e.to_string()),
            KeyKind::Cae => FzKey::parse(&self.text)
                .map(FileKey::Cae)
                .map_err(|e| e.to_string().replace("an FZ key", "a CAE key")),
            KeyKind::Xzz => XzzKey::parse(&self.text)
                .map(FileKey::Xzz)
                .map_err(|e| e.to_string()),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, headless: bool) -> PromptOutcome {
        if let Some(rx) = &self.fetch {
            if let Ok(result) = rx.try_recv() {
                self.fetch = None;
                match result {
                    Ok(text) => {
                        self.text = text;
                        self.status = Some(match self.parsed() {
                            Ok(_) => "Downloaded a key. Check it, then press Use key.".into(),
                            Err(e) => format!("Downloaded, but {e}."),
                        });
                    }
                    Err(e) => self.status = Some(format!("Download failed: {e}")),
                }
            } else {
                ctx.request_repaint();
            }
        }

        let mut outcome = PromptOutcome::Open;
        let mut open = true;
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kind = self.kind;
        egui::Window::new(format!("{} decryption key", kind.short()))
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .show(ctx, |ui| {
                if self.rejected {
                    ui.label(format!(
                        "The saved key does not decrypt {name}. Enter a different key."
                    ));
                } else {
                    ui.label(format!(
                        "{name} is an encrypted {} file and needs a decryption key.",
                        kind.format()
                    ));
                }
                ui.label(format!(
                    "FreeBV does not include this key. If you have one, paste it below \
                     ({}), load it from a file, or download it from an \
                     address you trust. It is saved in your local settings.",
                    kind.shape()
                ));
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.text)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY)
                        .hint_text(kind.hint()),
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!headless, egui::Button::new("Load from file..."))
                        .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new()
                            .set_title(format!("Load {} key", kind.short()))
                            .pick_file()
                        {
                            match read_key_file(&p) {
                                Ok(text) => {
                                    self.text = text;
                                    self.status = None;
                                }
                                Err(e) => self.status = Some(e),
                            }
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("URL");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.url)
                            .hint_text("https://...")
                            .desired_width(300.0),
                    );
                    let busy = self.fetch.is_some();
                    let ok = self.url.trim().starts_with("https://")
                        || self.url.trim().starts_with("http://");
                    if ui
                        .add_enabled(ok && !busy, egui::Button::new("Download"))
                        .clicked()
                    {
                        self.fetch = Some(spawn_fetch(self.url.trim().to_owned()));
                        self.status = Some("Downloading...".into());
                    }
                    if busy {
                        ui.spinner();
                    }
                });
                if let Some(s) = &self.status {
                    ui.label(s);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let parsed = self.parsed();
                    let use_key = ui.add_enabled(parsed.is_ok(), egui::Button::new("Use key"));
                    if let Ok(key) = parsed {
                        if use_key.clicked() {
                            outcome = PromptOutcome::UseKey(key);
                        }
                    } else if !self.text.trim().is_empty() {
                        use_key.on_disabled_hover_text(parsed.err().unwrap_or_default());
                    }
                    if ui.button("Cancel").clicked() {
                        outcome = PromptOutcome::Cancel;
                    }
                });
            });
        if !open {
            outcome = PromptOutcome::Cancel;
        }
        outcome
    }
}

fn read_key_file(path: &std::path::Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_KEY_TEXT {
        return Err("That file is too large to be a key.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Downloads `url` on a worker thread. Only ever called for an address the
/// user typed and asked to download.
fn spawn_fetch(url: String) -> Receiver<Result<String, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let result = ureq::get(&url)
            .call()
            .map_err(|e| e.to_string())
            .and_then(|mut r| {
                r.body_mut()
                    .with_config()
                    .limit(MAX_KEY_TEXT)
                    .read_to_string()
                    .map_err(|e| e.to_string())
            });
        let _ = tx.send(result);
    });
    rx
}
