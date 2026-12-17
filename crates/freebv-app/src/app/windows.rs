//! Smaller windows: file types, note, about, key prompt, crash, error, shortcuts.

use super::*;

impl FreeBv {
    /// File > Default app for file types…: Settings > Files on its own.
    pub(super) fn file_types_window(&mut self, ctx: &egui::Context) {
        if !self.assoc.window {
            return;
        }
        let mut open = true;
        let running_ws = self.window_system;
        let assoc = &mut self.assoc;
        egui::Window::new("Default app for file types")
            .open(&mut open)
            .default_width(360.0)
            .collapsible(false)
            .show(ctx, |ui| files_settings(ui, assoc, running_ws));
        self.assoc.window = open;
    }

    pub(super) fn note_window(&mut self, ctx: &egui::Context) {
        let Some(ed) = self.notes.editor.as_mut() else {
            return;
        };
        let mut open = true;
        let (mut save, mut delete, mut cancel) = (false, false, false);
        // Before the text box sees it: Ctrl+Enter saves. (Esc cancels, in
        // `escape`.)
        let ctrl_enter = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let save_tip =
            ctx.format_shortcut(&egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter));
        let title = match &ed.target {
            Target::Board => "Note on the board".to_string(),
            t => format!(
                "Note on {}",
                crate::notes_ui::target_title(t).to_lowercase()
            ),
        };
        let mut attach = false;
        let mut remove_photo = None;
        let store = self.notes.store.clone();
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .default_width(360.0)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::multiline(&mut ed.text)
                        .desired_rows(5)
                        .desired_width(f32::INFINITY)
                        .hint_text("What you found, measured or replaced. #tags like #reflowed or #replaced make notes easy to find; **bold**, - lists."),
                );
                if ed.focus {
                    r.request_focus();
                    ed.focus = false;
                }
                let tags = freebv_store::proto::extract_tags(&ed.text);
                if !tags.is_empty() {
                    ui.label(
                        RichText::new(tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join("  "))
                            .small()
                            .color(crate::theme::Theme::of(ui).tag),
                    );
                }
                if !ed.photos.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for (i, p) in ed.photos.iter().enumerate() {
                            ui.vertical(|ui| {
                                crate::notes_ui::thumbnails(ui, &mut self.photo_cache, store.as_ref(), std::slice::from_ref(p));
                                if ui.small_button("Remove").clicked() {
                                    remove_photo = Some(i);
                                }
                            });
                        }
                    });
                }
                ui.horizontal(|ui| {
                    save = ui.button("Save").on_hover_text(&save_tip).clicked();
                    cancel = ui.button("Cancel").clicked();
                    attach = ui
                        .button("Attach photo…")
                        .on_hover_text("A photo from a microscope or camera (JPEG or PNG); dropping image files here works too")
                        .clicked();
                    if ed.id.is_some() {
                        delete = ui.button("Delete").clicked();
                    }
                });
                ui.label(
                    RichText::new("Notes are saved for this board in FreeBV's data folder.")
                        .small()
                        .weak(),
                );
            });
        if let (Some(i), Some(ed)) = (remove_photo, self.notes.editor.as_mut()) {
            ed.photos.remove(i);
        }
        if attach {
            self.actions.push(Action::AttachPhoto);
        }
        let Some(scene) = &self.scene else {
            self.notes.editor = None;
            return;
        };
        if save || ctrl_enter {
            self.notes.commit(scene);
        } else if delete {
            if let Some(id) = self.notes.editor.as_ref().and_then(|e| e.id) {
                self.notes.delete(scene, id);
            }
        } else if cancel || !open {
            self.notes.editor = None;
        }
    }

    pub(super) fn about_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_about;
        egui::Window::new("About FreeBV")
            .id(egui::Id::unique(frame::ABOUT_WINDOW))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.heading(format!("FreeBV {}", env!("CARGO_PKG_VERSION")));
                ui.label("A free and open source boardview viewer.");
                ui.label("Licensed under the GNU GPL, version 3 or later.");
                ui.hyperlink("https://github.com/MMorokk/FreeBV");
            });
        self.show_about = open;
    }

    pub(super) fn key_window(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.key_prompt.as_mut() else {
            return;
        };
        match prompt.show(ctx, self.headless) {
            PromptOutcome::Open => {}
            PromptOutcome::Cancel => self.key_prompt = None,
            PromptOutcome::UseKey(key) => self.use_key(key),
        }
    }

    /// Saves `key` and reopens the file the key prompt was for.
    pub(super) fn use_key(&mut self, key: FileKey) {
        match &key {
            FileKey::Fz(_) => self.settings.fz_key = Some(key.to_text()),
            FileKey::Cae(_) => self.settings.cae_key = Some(key.to_text()),
            FileKey::Xzz(_) => self.settings.xzz_key = Some(key.to_text()),
        }
        if let Some(prompt) = self.key_prompt.take() {
            self.open(prompt.path);
        }
    }

    pub(super) fn crash_window(&mut self, ctx: &egui::Context) {
        let Some(path) = self.crash_report.clone() else {
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new("FreeBV closed unexpectedly")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label("FreeBV crashed the last time it ran. A report was saved:");
                ui.label(RichText::new(path.display().to_string()).small().monospace());
                ui.label(
                    "Attaching it to a bug report helps fix the problem. It holds no board data, only where the program stopped.",
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !self.headless && ui.button("Show the folder").clicked() {
                        if let Some(dir) = path.parent() {
                            let _ = open_in_file_manager(dir);
                        }
                    }
                    if ui.button("Copy the report").clicked() {
                        if let Ok(text) = std::fs::read_to_string(&path) {
                            ctx.copy_text(text);
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            self.crash_report = None;
        }
    }

    pub(super) fn error_window(&mut self, ctx: &egui::Context) {
        let Some((path, err)) = self.error.clone() else {
            return;
        };
        // The newest recent board that is neither the one that failed nor
        // the one already open.
        let open_board = self.scene.as_ref().map(|s| s.path.as_path());
        let last = self
            .recent
            .iter()
            .find(|r| {
                **r != path
                    && Some(r.as_path()) != open_board
                    && !r.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            })
            .cloned();
        let mut close = false;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        // A modal sheet over the whole window: the one thing to answer.
        // Esc closes it (see `escape`).
        egui::Modal::new(egui::Id::unique("open-error"))
            .frame(egui::Frame::window(&ctx.global_style()))
            .show(ctx, |ui| {
                ui.set_width(420.0);
                let theme = crate::theme::Theme::of(ui);
                ui.label(RichText::new("Could not open the file").small().weak());
                ui.label(RichText::new(&name).heading().strong());
                ui.label(RichText::new(crate::paths::display(&path)).small().weak());
                ui.add_space(6.0);
                ui.label(RichText::new(capitalise(&err)).color(theme.danger));
                ui.add_space(4.0);
                ui.label(error_hint(&path, &err));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Open another file…").clicked() {
                        self.actions.push(Action::OpenDialog);
                        close = true;
                    }
                    if let Some(last) = &last {
                        if ui
                            .button("Open the last board")
                            .on_hover_text(last.display().to_string())
                            .clicked()
                        {
                            self.actions.push(Action::Open(last.clone()));
                            close = true;
                        }
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.error = None;
        }
    }

    pub(super) fn shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = true;
        let keys = &self.settings.keys;
        let k = |c: Command| (keys.text(ctx, c), c.label());
        // What scrolling does follows Settings > Navigation.
        let (scroll_keys, scroll_what) = match self.settings.scroll_gesture {
            ScrollGesture::Automatic => (
                "Scroll".to_string(),
                "Trackpad: pan; mouse wheel: zoom at the pointer",
            ),
            ScrollGesture::AlwaysZoom => ("Scroll".to_string(), "Zoom at the pointer"),
            ScrollGesture::AlwaysPan => (
                format!(
                    "Scroll  /  {}+scroll",
                    ctx.format_modifiers(Modifiers::COMMAND)
                ),
                "Pan  /  zoom at the pointer",
            ),
        };
        let groups: [(&str, Vec<(String, &str)>); 4] = [
            (
                "Files and windows",
                vec![
                    k(Command::Open),
                    k(Command::Search),
                    k(Command::Multisearch),
                    k(Command::Library),
                    k(Command::Jobs),
                    k(Command::Guides),
                    k(Command::Settings),
                    k(Command::Screenshot),
                    k(Command::CloseBoard),
                    k(Command::FullScreen),
                    (
                        format!(
                            "{}  /  {}",
                            keys.text(ctx, Command::Back),
                            keys.text(ctx, Command::Forward)
                        ),
                        "Back / forward through places jumped to",
                    ),
                    (
                        format!("{}  /  ?", keys.text(ctx, Command::Help)),
                        "This list",
                    ),
                ],
            ),
            (
                "View",
                vec![
                    k(Command::Fit),
                    k(Command::ZoomIn),
                    k(Command::ZoomOut),
                    (scroll_keys, scroll_what),
                    ("Pinch".into(), "Zoom at the pointer"),
                    ("Drag".into(), "Pan (left or right button)"),
                    ("Arrows".into(), "Pan (Shift: faster)"),
                    k(Command::RotateLeft),
                    k(Command::RotateRight),
                    (
                        format!("{}  /  middle click", keys.text(ctx, Command::Flip)),
                        Command::Flip.label(),
                    ),
                    k(Command::FlipVertical),
                    k(Command::Mirror),
                    k(Command::Butterfly),
                    k(Command::Hidden),
                    k(Command::TraceDepth),
                    k(Command::Constellation),
                    k(Command::DiodeValues),
                    k(Command::RecordMeter),
                    k(Command::GuidePrevious),
                    k(Command::GuideNext),
                ],
            ),
            (
                "Selecting",
                vec![
                    ("Click pin".into(), "Select its net"),
                    ("Click part".into(), "Select the part"),
                    (
                        format!(
                            "{}/{}+click",
                            ctx.format_modifiers(Modifiers::COMMAND),
                            ctx.format_modifiers(Modifiers::SHIFT)
                        ),
                        "Add a part to the selection",
                    ),
                    ("Right click".into(), "Menu: find in schematic, notes, copy"),
                    (
                        crate::keys::alt_click().into(),
                        "Find a part or pin in the schematic",
                    ),
                    k(Command::ClearSelection),
                    ("Up Down Enter".into(), "Pick a search result and jump"),
                ],
            ),
            (
                "Schematic",
                vec![
                    ("Right click a name".into(), "Select it on the board"),
                    (
                        format!(
                            "F3  /  {}  /  Shift+F3  /  {}",
                            keys.first_text(ctx, Command::FindNext),
                            keys.first_text(ctx, Command::FindPrevious)
                        ),
                        "Next / previous hit",
                    ),
                    ("PgUp  PgDn".into(), "Previous / next page"),
                ],
            ),
        ];
        egui::Window::new("Keyboard shortcuts")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                // View in the right column; the rest, shorter lists, left,
                // so the sheet fits a laptop screen.
                ui.columns(2, |cols| {
                    for (i, (title, rows)) in groups.iter().enumerate() {
                        let ui = &mut cols[if i == 1 { 1 } else { 0 }];
                        ui.label(RichText::new(*title).strong());
                        egui::Grid::new(("keys", i))
                            .num_columns(2)
                            .spacing([16.0, 3.0])
                            .show(ui, |ui| {
                                for (k, what) in rows {
                                    ui.label(
                                        RichText::new(k)
                                            .monospace()
                                            .background_color(ui.visuals().code_bg_color),
                                    );
                                    ui.label(*what);
                                    ui.end_row();
                                }
                            });
                        ui.add_space(8.0);
                    }
                });
            });
        if !open {
            self.show_shortcuts = false;
        }
    }
}
