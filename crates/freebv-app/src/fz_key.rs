//! The prompt for an ASUS FZ decryption key.
//!
//! FreeBV ships no FZ key and never fetches one by itself. When an encrypted
//! FZ file opens without a working key, this window asks the user for one:
//! pasted as text, read from a file they pick, or downloaded from a URL they
//! type. The key is then saved in the local settings.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use freebv_formats::FzKey;

/// Largest key file or download accepted, in bytes.
const MAX_KEY_TEXT: u64 = 64 * 1024;

/// What the user did in the prompt this frame.
pub enum PromptOutcome {
    Open,
    Cancel,
    UseKey(FzKey),
}

/// State of an open key prompt.
pub struct FzPrompt {
    /// The file that needs the key; reopened once a key is given.
    pub path: PathBuf,
    /// True when a saved key did not decrypt the file.
    pub rejected: bool,
    text: String,
    url: String,
    status: Option<String>,
    fetch: Option<Receiver<Result<String, String>>>,
}

impl FzPrompt {
    pub fn new(path: PathBuf, rejected: bool) -> Self {
        FzPrompt {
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
    pub fn parsed(&self) -> Result<FzKey, String> {
        FzKey::parse(&self.text).map_err(|e| e.to_string())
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
        egui::Window::new("FZ decryption key")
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
                        "{name} is an encrypted ASUS FZ file and needs a decryption key."
                    ));
                }
                ui.label(
                    "FreeBV does not include this key. If you have one, paste it below \
                     (44 hexadecimal words), load it from a file, or download it from an \
                     address you trust. It is saved in your local settings.",
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::multiline(&mut self.text)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY)
                        .hint_text("0x........ 0x........ ..."),
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!headless, egui::Button::new("Load from file..."))
                        .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new().set_title("Load FZ key").pick_file()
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
