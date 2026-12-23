//! One frame of the app: layout of the panels, background polling and input.

use super::*;

impl FreeBv {
    /// Runs one frame of the whole UI.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.themed {
            crate::theme::install(&ctx);
            self.themed = true;
        }
        // Reduce Motion has a copy in the schematic's options; whichever
        // changed this frame wins.
        self.settings.schematic.reduce_motion = self.settings.reduce_motion;
        let reduce_motion = self.settings.reduce_motion;
        self.sch.gesture = self.settings.scroll_gesture;
        // The reading tolerance changed in settings: recolour the marks.
        let tol = self.settings.reading_tolerance();
        if self.notes.tolerance != tol {
            self.notes.tolerance = tol;
            if let Some(scene) = &self.scene {
                self.notes.rebuild_marks(scene);
            }
        }
        self.poll_background(&ctx);
        self.apply_theme(&ctx);
        self.handle_input(&ctx);

        if let Some(p) = self.pending_schematic.take() {
            self.sch.open(&ctx, p);
        }
        self.update_title(&ctx);
        self.sch.poll(&ctx, &self.settings.schematic);
        self.updates.poll(&mut self.settings.updates);
        self.sch.handle_keys(&ctx, &self.settings.schematic);

        self.refresh_trace();
        self.poll_meter(&ctx);
        self.menu_bar(ui);
        if self.settings.plugins.developer_mode {
            egui::Panel::top("dev-mode")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    crate::plugins::ui::dev_banner(ui, &mut self.plugin_acts)
                });
        }
        self.status_bar(ui);
        if self.settings.show_info_panel && self.scene.is_some() {
            egui::Panel::right("info")
                .resizable(true)
                .default_size(300.0)
                .min_size(220.0)
                .show(ui, |ui| self.info_panel(ui));
        } else {
            self.hover_panel = None;
            self.hover_panel_net = None;
        }
        if self.pdf_alone() {
            self.pdf_view(ui);
        } else {
            self.schematic_pane(ui);
            egui::CentralPanel::no_frame().show(ui, |ui| self.canvas(ui));
        }

        let mut sch_acts = Vec::new();
        self.sch.part_find_window(&ctx, &mut sch_acts);
        self.sch_actions(&ctx, sch_acts);
        self.search_window(&ctx);
        self.multisearch_window(&ctx);
        self.settings_window(&ctx);
        self.plugins_frame(&ctx);
        self.file_types_window(&ctx);
        self.about_window(&ctx);
        self.updates.show(&ctx, &mut self.settings.updates);
        self.shortcuts_window(&ctx);
        self.note_window(&ctx);
        let mut lib_acts = Vec::new();
        let board_path = self.scene.as_ref().map(|s| s.path.clone());
        self.library
            .window(&ctx, self.headless, board_path.as_deref(), &mut lib_acts);
        self.actions.extend(lib_acts);
        self.servers.window(&ctx);
        self.server_plugin_requests(&ctx);
        if std::mem::take(&mut self.servers.want_browser) {
            self.panels.set_open(crate::server_browser::PANEL_ID, true);
        }
        for s in std::mem::take(&mut self.servers.sync_now) {
            self.notes_sync.request(&s);
        }
        if !self.headless || cfg!(test) {
            self.notes_sync.tick(
                &ctx,
                &self.servers.list.servers,
                &mut self.notes,
                self.scene.as_ref(),
            );
        }
        self.servers.sync_status.clone_from(&self.notes_sync.status);
        if let Some((srv, id, name)) = self.servers.browse.take_open() {
            match (&self.notes.store, self.device.busy()) {
                (None, _) => {
                    self.toast_warn(&ctx, "FreeBV has no data folder to keep downloads in")
                }
                (Some(_), Some(b)) => self.toast_warn(&ctx, format!("Wait for: {b}")),
                (Some(store), None) => {
                    let job = crate::server_devices::download_job(store.clone(), srv, id);
                    self.device.spawn(&format!("Downloading {name}…"), job);
                }
            }
        }
        let preview = self
            .servers
            .submissions
            .take_preview()
            .or_else(|| self.servers.admin.take_preview());
        if let Some((srv, sub)) = preview {
            match (&self.notes.store, self.device.busy()) {
                (None, _) => {
                    self.toast_warn(&ctx, "FreeBV has no data folder to keep downloads in")
                }
                (Some(_), Some(b)) => self.toast_warn(&ctx, format!("Wait for: {b}")),
                (Some(store), None) => {
                    let name = sub.device.name.clone();
                    let job = crate::server_devices::preview_job(store.clone(), srv, sub);
                    self.device.spawn(&format!("Downloading {name}…"), job);
                }
            }
        }
        let mut job_acts = Vec::new();
        self.jobs.window(
            &ctx,
            board_path.as_deref(),
            &self.settings.technician,
            &self.settings.technician_email,
            &mut job_acts,
        );
        self.actions.extend(job_acts);
        let mut dev_acts = Vec::new();
        let sch_path = self.sch.path.clone();
        let signed_in: Vec<(usize, String)> = self
            .servers
            .list
            .servers
            .iter()
            .enumerate()
            .filter(|(_, s)| s.token.is_some())
            .map(|(i, s)| {
                let name = if s.name.is_empty() {
                    &s.address
                } else {
                    &s.name
                };
                (i, name.clone())
            })
            .collect();
        self.device.window(
            &ctx,
            self.notes.store.as_ref(),
            board_path.as_deref(),
            sch_path.as_deref(),
            &signed_in,
            &mut dev_acts,
        );
        self.actions.extend(dev_acts);
        self.device_task(&ctx);
        self.photo_cache.poll(&ctx);
        self.sch.regions = match self.sch.doc_blob {
            Some(doc) => crate::notes_ui::pdf_regions(self.notes.state.live_notes(), &doc),
            None => Vec::new(),
        };
        self.photo_cache.viewer(&ctx);
        let mut r_acts = Vec::new();
        if self.readings_ui.sets_open {
            self.jobs.ensure_loaded();
        }
        let jobs = std::mem::take(&mut self.jobs.jobs);
        self.readings_ui
            .sets_window(&ctx, &self.notes, &jobs, &mut r_acts);
        self.jobs.jobs = jobs;
        if let Some(scene) = &self.scene {
            self.readings_ui
                .walk_bar(&ctx, scene, &self.notes, &mut r_acts);
            self.readings_ui
                .quick_window(&ctx, scene, self.settings.meter.quantity, &mut r_acts);
        }
        self.actions.extend(r_acts);
        let mut guide_acts = Vec::new();
        let board_name = self.scene.as_ref().map(|s| s.file_name());
        self.guides
            .window(&ctx, self.headless, board_name.as_deref(), &mut guide_acts);
        self.actions.extend(guide_acts);
        self.error_window(&ctx);
        self.crash_window(&ctx);
        self.key_window(&ctx);
        let mut panel_acts = Vec::new();
        let selection = self.events.current_selection().clone();
        self.panels.show(
            &ctx,
            &mut crate::ext::PanelCtx {
                scene: self.scene.as_ref(),
                selection: &selection,
                actions: &mut panel_acts,
            },
        );
        self.actions.extend(panel_acts);

        let actions = std::mem::take(&mut self.actions);
        // A jump records the place before any of the frame's actions
        // (a search pick selects, then zooms).
        if actions.iter().any(Action::is_jump) {
            self.nav_begin();
        }
        for a in actions {
            self.apply(&ctx, a);
        }
        self.nav_commit();
        self.settings.sync_reduce_motion(reduce_motion);
        let toast_area = match (self.canvas_rect, self.pdf_alone()) {
            (Some(r), false) => r,
            _ => ctx.content_rect(),
        };
        self.draw_toast(&ctx, toast_area);
        self.dispatch_events();
        if let Some(scene) = &self.scene {
            if let Some(step) = self.text_warm.pop() {
                crate::render::warm_text_step(&ctx, &scene.label_chars, step);
                // The status bar's pointer readout first shows on the
                // first move or zoom; rasterise its characters now, or
                // they can drag a wide strip of the atlas into that
                // frame's upload.
                let mono = egui::TextStyle::Monospace.resolve(&ctx.global_style());
                ctx.fonts_mut(|f| {
                    f.layout_no_wrap(
                        "0123456789.,-() milmpx/in".into(),
                        mono,
                        egui::Color32::WHITE,
                    )
                });
                ctx.request_repaint();
            }
        }
        if self.zoom_ring.is_some() || self.loading.is_some() {
            animate(&ctx, self.settings.max_fps);
        }
        self.drop_hint(&ctx);
    }

    /// Hands this frame's events to panels and overlays.
    fn dispatch_events(&mut self) {
        if let Some(scene) = &self.scene {
            let s = &self.sel;
            let info = crate::ext::SelectionInfo::new(&scene.board, s.net, s.pin, &s.parts);
            self.events.selection(info);
        }
        let events = self.events.take();
        if !events.is_empty() {
            self.panels.dispatch(&events);
            self.overlays.dispatch(&events);
            self.plugins_dispatch(&events);
        }
    }

    /// A PDF is open and no board: the PDF gets the whole window.
    pub(super) fn pdf_alone(&self) -> bool {
        self.scene.is_none() && self.loading.is_none() && self.sch.path.is_some()
    }

    /// The PDF viewer on its own, without a board.
    pub(super) fn pdf_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut acts = Vec::new();
        self.sch.standalone = true;
        self.sch_pane_rect = None;
        let sch = &mut self.sch;
        let settings = &mut self.settings.schematic;
        egui::CentralPanel::default_margins().show(ui, |ui| {
            acts = sch.ui(ui, settings, false);
        });
        self.sch_actions(&ctx, acts);
    }

    /// While files are dragged over the window: say what dropping does.
    pub(super) fn drop_hint(&self, ctx: &egui::Context) {
        let hovered = ctx.input(|i| i.raw.hovered_files.clone());
        if hovered.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = hovered.iter().filter_map(|h| h.path.clone()).collect();
        let pdfs = paths.iter().filter(|p| crate::assoc::is_pdf(p)).count();
        let boards = paths.len() - pdfs;
        let text = match (boards > 0, pdfs > 0) {
            (true, true) => "Drop to open the board with this PDF as its schematic",
            (false, true) if self.scene.is_some() => {
                "Drop to open this PDF as the board's schematic"
            }
            (false, true) => "Drop to open this PDF",
            _ => "Drop to open",
        };
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop-hint"),
        ));
        // A dark veil in either theme, so the dark theme's accent reads.
        let theme = crate::theme::Theme::DARK;
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(140));
        let frame = rect.shrink(16.0);
        painter.rect_stroke(
            frame,
            12.0,
            egui::Stroke::new(3.0, theme.accent),
            egui::StrokeKind::Inside,
        );
        let galley = painter.layout_no_wrap(
            text.to_string(),
            egui::FontId::proportional(22.0),
            Color32::WHITE,
        );
        let card =
            ScreenRect::from_center_size(rect.center(), galley.size() + Vec2::new(48.0, 32.0));
        painter.rect_filled(card, 10.0, Color32::from_gray(24));
        painter.rect_stroke(
            card,
            10.0,
            egui::Stroke::new(1.5, theme.accent),
            egui::StrokeKind::Inside,
        );
        painter.galley(card.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }

    pub(super) fn poll_meter(&mut self, ctx: &egui::Context) {
        let m = &self.settings.meter;
        let Some(file) = m.file.as_ref().filter(|_| m.enabled) else {
            return;
        };
        let now = ctx.input(|i| i.time);
        self.meter.poll(file, now, m.window);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }

    /// Rebuilds the selected net's trace when the selection or the
    /// tracing settings changed.
    pub(super) fn refresh_trace(&mut self) {
        let (Some(scene), Some(net)) = (&self.scene, self.sel.net) else {
            self.trace = None;
            return;
        };
        let key = (net, self.settings.trace, self.settings.dark);
        if self.trace.as_ref().map(|t| &t.key) != Some(&key) {
            self.trace = Some(TraceView::build(
                scene,
                net,
                &self.settings.trace,
                self.settings.dark,
            ));
        }
    }

    /// The schematic pane, docked beside the board or in its own window.
    pub(super) fn schematic_pane(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.sch.standalone = false;
        self.sch_pane_rect = None;
        let s = &self.settings.schematic;
        // An empty pane only takes room from the board: show it once a PDF
        // is open (or opening). Schematic > Open PDF and the toolbar open one.
        if !s.show || self.sch.path.is_none() {
            return;
        }
        let mut acts = Vec::new();
        if s.popped_out {
            let mut dock_back = false;
            let sch = &mut self.sch;
            let settings = &mut self.settings.schematic;
            let title = if sch.path.is_some() {
                format!("{} - FreeBV", sch.file_name())
            } else {
                "Schematic - FreeBV".to_string()
            };
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of("freebv-schematic"),
                egui::ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([900.0, 700.0]),
                |ui, _class| {
                    egui::CentralPanel::default_margins().show(ui, |ui| {
                        acts = sch.ui(ui, settings, true);
                    });
                    if ui.input(|i| i.viewport().close_requested()) {
                        dock_back = true;
                    }
                },
            );
            if dock_back {
                self.settings.schematic.popped_out = false;
            }
        } else {
            let avail = ui.available_rect_before_wrap();
            let split = s.split.clamp(0.1, 0.9);
            let sch = &mut self.sch;
            let settings = &mut self.settings.schematic;
            let resp = match settings.dock {
                Dock::Right | Dock::Left => {
                    let panel = if settings.dock == Dock::Right {
                        egui::Panel::right("schematic")
                    } else {
                        egui::Panel::left("schematic")
                    };
                    panel
                        .resizable(true)
                        .default_size(avail.width() * split)
                        .min_size(200.0)
                        .max_size((avail.width() - 240.0).max(200.0))
                        .show(ui, |ui| acts = sch.ui(ui, settings, false))
                        .response
                }
                Dock::Bottom => {
                    egui::Panel::bottom("schematic-bottom")
                        .resizable(true)
                        .default_size(avail.height() * split)
                        .min_size(150.0)
                        .max_size((avail.height() - 160.0).max(150.0))
                        .show(ui, |ui| acts = sch.ui(ui, settings, false))
                        .response
                }
            };
            self.sch_pane_rect = Some(resp.rect);
            // Remember the split for the next run.
            let frac = match settings.dock {
                Dock::Bottom => resp.rect.height() / avail.height().max(1.0),
                _ => resp.rect.width() / avail.width().max(1.0),
            };
            if frac.is_finite() && frac > 0.05 {
                settings.split = frac;
            }
        }
        self.sch_actions(&ctx, acts);
    }

    pub(super) fn sch_actions(&mut self, ctx: &egui::Context, acts: Vec<SchAction>) {
        for a in acts {
            match a {
                SchAction::Pick(name) => self.actions.push(Action::PickFromSchematic(name)),
                SchAction::NoteRegion { page, rect } => match self.sch.doc_blob {
                    Some(doc) => self.actions.push(Action::AddNote(Target::Pdf {
                        doc,
                        page: page as u32,
                        rect,
                    })),
                    None => self.toast(ctx, "Could not read this PDF to attach a note"),
                },
                SchAction::EditNote(id) => self.actions.push(Action::EditNote(id)),
                SchAction::OpenDialog => self.actions.push(Action::OpenSchematicDialog),
                SchAction::PickFolder => {
                    if !self.headless {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.sch.part_find.folder = d.display().to_string();
                        }
                    }
                }
                SchAction::OpenHit(hit) => {
                    // Open the matching board too, if it is not the one shown.
                    let exts: Vec<&str> = freebv_formats::Registry::builtin().extensions();
                    if let Some(board) = freebv_pdf::board_for_schematic(&hit.path, &exts) {
                        let same = self.scene.as_ref().is_some_and(|s| s.path == board);
                        if !same {
                            self.settings
                                .schematic
                                .per_board
                                .insert(board.to_string_lossy().into_owned(), hit.path.clone());
                            self.open(board);
                        }
                    }
                    self.settings.schematic.show = true;
                    self.sch.open_at(ctx, hit.path, hit.page, hit.cluster.rect);
                }
            }
        }
    }

    /// "board.brd - FreeBV" in the title bar, so the task bar says which
    /// board is open.
    pub(super) fn update_title(&mut self, ctx: &egui::Context) {
        let title = match &self.scene {
            Some(s) => format!("{} - FreeBV", s.file_name()),
            None if self.sch.path.is_some() => format!("{} - FreeBV", self.sch.file_name()),
            None => "FreeBV".to_string(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    pub(super) fn apply_theme(&mut self, ctx: &egui::Context) {
        // Appearance > System follows the system's light or dark setting
        // as it changes; `dark` is what the board colours go by.
        let dark = self.settings.appearance.is_dark(ctx.system_theme());
        self.settings.dark = dark;
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        crate::theme::set_flavor(ctx, self.settings.board_theme.flavor());
        let delay = self.settings.tooltip_delay;
        ctx.global_style_mut(|s| s.interaction.tooltip_delay = delay);
        // Text size scales the whole window (egui's zoom). It is applied
        // relative to the zoom already there, so the system's own scaling
        // (or egui's zoom keys) stays.
        let scale = crate::settings::clamp_text_scale(self.settings.text_scale);
        if (scale - self.text_scale_applied).abs() > 1e-4 {
            let base = ctx.zoom_factor() / self.text_scale_applied;
            ctx.set_zoom_factor(base * scale);
            self.text_scale_applied = scale;
        }
    }

    pub(super) fn poll_background(&mut self, ctx: &egui::Context) {
        for p in freebv_store::file::take_set_aside() {
            self.toast_error(
                ctx,
                format!(
                    "A saved file could not be read, so FreeBV started a new one. The old one is kept as {}",
                    p.display()
                ),
            );
        }
        if let Some((path, rx)) = &self.loading {
            match rx.try_recv() {
                Ok(Ok((scene, photos))) => {
                    self.loading = None;
                    self.install(scene, photos);
                }
                Ok(Err(LoadError::Key { kind, rejected })) => {
                    let p = path.clone();
                    self.loading = None;
                    self.key_prompt = Some(KeyPrompt::new(kind, p, rejected));
                }
                Ok(Err(LoadError::Message(e))) => {
                    let p = path.clone();
                    self.loading = None;
                    let n = crate::paths::normalise(&p);
                    self.recent.retain(|r| (*r != p && *r != n) || r.is_file());
                    self.error = Some((p, e));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let p = path.clone();
                    self.loading = None;
                    self.error = Some((
                        p,
                        "the loader stopped unexpectedly (the file may be damaged)".into(),
                    ));
                }
            }
        }
        for (i, img) in self.pending_photos.iter_mut().enumerate() {
            if let Some(img) = img.take() {
                let name = if i == 0 { "photo-top" } else { "photo-bottom" };
                self.photos[i] = Some(ctx.load_texture(name, img, egui::TextureOptions::LINEAR));
            }
        }
        if let Some(rx) = &self.screenshot {
            if let Ok(img) = rx.try_recv() {
                self.screenshot = None;
                self.save_screenshot(ctx, &img);
            }
        }
        // Files dropped on the window, or opened from Finder on macOS.
        let mut paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        paths.extend(crate::assoc::take_opened());
        // Photos dropped while a note is open are attached to it; else an
        // open panel (AI help) may want them.
        let (photos, rest): (Vec<PathBuf>, Vec<PathBuf>) =
            paths.into_iter().partition(|p| is_photo(p));
        paths = rest;
        if !photos.is_empty() {
            if self.notes.editor.is_some() {
                self.attach_photos(ctx, &photos);
            } else if !self.panels.take_files(ctx, &photos) {
                paths.extend(photos);
            }
        }
        if !paths.is_empty() {
            let req = crate::assoc::OpenRequest::from_paths(paths);
            if req.is_empty() {
                self.toast_warn(ctx, "Nothing to open there (folders can't be opened)");
            } else {
                self.open_request(req);
            }
        }
    }

    /// Copies photos into the store and adds them to the note being edited.
    pub fn attach_photos(&mut self, ctx: &egui::Context, files: &[PathBuf]) {
        let Some(store) = self.notes.store.clone() else {
            self.toast_warn(ctx, "FreeBV has no data folder to keep photos in");
            return;
        };
        for f in files {
            match store.put_blob_file(f, crate::notes_ui::MAX_PHOTO_BYTES) {
                Ok((blob, _)) => {
                    if let Some(ed) = self.notes.editor.as_mut() {
                        if !ed.photos.iter().any(|p| p.blob == blob) {
                            ed.photos.push(freebv_store::Photo {
                                blob,
                                name: f
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                            });
                        }
                    }
                }
                Err(e) => self.toast(ctx, format!("Could not attach {}: {e}", f.display())),
            }
        }
    }

    /// Shows the PDF region a note is on, opening its PDF if needed.
    pub(super) fn goto_pdf_note(&mut self, ctx: &egui::Context, target: &Target) {
        let Target::Pdf { doc, page, rect } = target else {
            return;
        };
        let fr = rect.fractions();
        if self.sch.doc_blob == Some(*doc) {
            self.settings.schematic.show = true;
            self.sch.set_page(*page as usize);
            return;
        }
        let path = self
            .notes
            .store
            .as_ref()
            .and_then(|s| s.file_index().files.get(doc).cloned())
            .filter(|p| p.is_file());
        match path {
            Some(p) => {
                self.settings.schematic.show = true;
                // The page size is not known until the PDF opens: aim at
                // the page with a rectangle in A4 points as a hint.
                let r = freebv_pdf::PRect::new(
                    fr[0] * 595.0,
                    fr[1] * 842.0,
                    fr[2] * 595.0,
                    fr[3] * 842.0,
                );
                self.sch.open_at(ctx, p, *page as usize, r);
            }
            None => self.toast_warn(ctx, "The PDF this note is on is not on this computer"),
        }
    }

    /// Selects the walk's current net and centres a pin to probe.
    pub(super) fn walk_show(&mut self, ctx: &egui::Context) {
        let (Some(scene), Some(net)) = (
            &self.scene,
            self.readings_ui.walk.as_ref().and_then(|w| w.current()),
        ) else {
            return;
        };
        let pin = crate::readings_ui::probe_pin(scene, net);
        self.nav_begin();
        self.apply(ctx, Action::SelectNet(net));
        if let Some(p) = pin {
            self.apply(ctx, Action::CentrePin(p));
        }
    }

    /// After a reading on `net`: a warning when it is far off the
    /// reference, and a walk standing on it moves on.
    pub(super) fn walk_recorded(&mut self, ctx: &egui::Context, net: NetId) {
        if let (Some(scene), Some(mark)) = (&self.scene, self.notes.readings.get(&net)) {
            if mark.deviation == Some(freebv_store::Deviation::Bad) {
                let msg = format!(
                    "{} is far off the reference: {}",
                    scene.board.net(net).name,
                    mark.label
                );
                self.toast_warn(ctx, msg);
            }
        }
        let Some(w) = self.readings_ui.walk.as_mut() else {
            return;
        };
        if w.current() != Some(net) {
            return;
        }
        if w.pos + 1 >= w.nets.len() {
            self.readings_ui.walk = None;
            self.toast(ctx, "Walk finished: every net has a reading");
        } else {
            w.pos += 1;
            self.walk_show(ctx);
        }
    }

    /// The net under the pointer on the board, if clicking it would select
    /// it.
    pub(super) fn hovered_net(&self) -> Option<NetId> {
        let scene = self.scene.as_ref()?;
        let b = &scene.board;
        let net = match self.hover_board? {
            Item::Pin(p) => b.pin(p).net,
            Item::Nail(n) => b.nails[n].net,
            Item::Via(v) => b.vias[v].net,
            Item::Part(_) => None,
        }?;
        (!scene.is_ground(Some(net)) && !scene.is_nc(Some(net))).then_some(net)
    }

    /// Handles a finished pack import or export.
    pub(super) fn device_task(&mut self, ctx: &egui::Context) {
        if self.device.busy().is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let Some(r) = self.device.poll() else { return };
        match r {
            crate::device_ui::TaskResult::Exported(p) => {
                self.toast(ctx, format!("Saved {}", p.display()));
            }
            crate::device_ui::TaskResult::Failed(e) => self.toast_error(ctx, e),
            crate::device_ui::TaskResult::Uploaded(m) => self.toast(ctx, m),
            crate::device_ui::TaskResult::Downloaded(d) => {
                self.toast(ctx, format!("Opened {} from {}", d.device.name, d.server));
                let board = d.first(|k| k == freebv_store::FileKind::Boardview).cloned();
                let pdf = d
                    .first(|k| k == freebv_store::FileKind::Schematic)
                    .or_else(|| d.first(|k| k.is_pdf()))
                    .cloned();
                match (board, pdf) {
                    (Some(b), pdf) => {
                        self.open(b.clone());
                        self.pdf_for_board = pdf.map(|p| (b, p));
                    }
                    (None, Some(p)) => self.open_pdf(p),
                    (None, None) => {}
                }
            }
            crate::device_ui::TaskResult::Imported(i) => {
                let what = match &i.device {
                    Some(d) => format!("Imported {}", d.name),
                    None => "Imported the pack".to_string(),
                };
                self.toast(
                    ctx,
                    format!(
                        "{what}: {} files, {} notes and readings new or changed",
                        i.files.len(),
                        i.changed
                    ),
                );
                if let Some(b) = i.first_board() {
                    self.open(b.clone());
                } else if let Some(scene) = &self.scene {
                    // Records for the open board: reload them.
                    let scene_path = scene.path.clone();
                    if let Some(st) = self.notes.store.as_ref().map(|s| s.load(&scene_path)) {
                        self.notes.state = st;
                        if let Some(scene) = &self.scene {
                            self.notes.rebuild_marks(scene);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn save_screenshot(&mut self, ctx: &egui::Context, img: &ColorImage) {
        let bytes = match crate::export::png(img) {
            Ok(b) => b,
            Err(e) => {
                self.toast_error(ctx, format!("Screenshot failed: {e}"));
                return;
            }
        };
        let default_name = self
            .scene
            .as_ref()
            .map(|s| {
                format!(
                    "{}.png",
                    s.path.file_stem().unwrap_or_default().to_string_lossy()
                )
            })
            .unwrap_or_else(|| "freebv.png".into());
        let target = if self.headless {
            None
        } else {
            rfd::FileDialog::new()
                .set_file_name(&default_name)
                .add_filter("PNG", &["png"])
                .save_file()
        };
        if let Some(p) = target {
            let msg = match std::fs::write(&p, bytes) {
                Ok(()) => format!("Saved {}", p.display()),
                Err(e) => format!("Could not save {}: {e}", p.display()),
            };
            self.toast(ctx, msg);
        }
    }

    pub(super) fn handle_input(&mut self, ctx: &egui::Context) {
        if let Some(cmd) = self.key_capture {
            // The settings window is waiting for a key: nothing else gets it.
            match ctx.input_mut(crate::keys::capture) {
                Some(Ok(b)) => {
                    let taken = self.settings.keys.add(cmd, b);
                    self.key_note = (!taken.is_empty()).then(|| {
                        let names: Vec<&str> = taken.iter().map(|c| c.label()).collect();
                        format!("{} no longer does: {}", b.text(ctx), names.join(", "))
                    });
                    self.key_capture = None;
                }
                Some(Err(())) => self.key_capture = None,
                None => {}
            }
            return;
        }
        // Esc closes the frontmost thing only; what it does not close is
        // left for the key map (Clear selection).
        let esc_reserved = match self.escape(ctx) {
            Esc::NotPressed => false,
            Esc::Used => {
                ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
                false
            }
            Esc::Reserved => true,
        };
        let keys = &self.settings.keys;
        let mut pressed = ctx.input_mut(|i| keys.pressed(i, true));
        let typing = ctx.egui_wants_keyboard_input();
        if !typing {
            pressed.extend(ctx.input_mut(|i| keys.pressed(i, false)));
            let question = ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "?"))
            });
            if question {
                pressed.push((Command::Help, false));
            }
        }
        if esc_reserved {
            let esc = crate::keys::Binding::new(Modifiers::NONE, Key::Escape);
            pressed.retain(|(c, _)| !keys.bindings(*c).contains(&esc));
        }
        let loaded = self.scene.is_some();
        // A value typed with the pointer over a net opens the quick entry
        // box with that first character.
        if loaded && !typing && self.readings_ui.quick.is_none() {
            if let (Some(net), Some(text), Some(at)) = (
                self.hovered_net(),
                crate::readings_ui::typed_value_start(ctx),
                ctx.input(|i| i.pointer.hover_pos()),
            ) {
                self.readings_ui.quick = Some(crate::readings_ui::Quick {
                    net,
                    text,
                    at,
                    focus: true,
                });
            }
        }
        let s = &self.settings;
        let vp = self.active_vp.unwrap_or(self.main_vp).0;
        let hover = ctx.input(|i| i.pointer.hover_pos());
        // The docked schematic pane has its own Home, zoom and panning:
        // with the pointer over it, the board's view keys stay quiet.
        let over_schematic = hover
            .zip(self.sch_pane_rect)
            .is_some_and(|(p, r)| r.contains(p));
        let mut acts = Vec::new();
        // Arrow keys pan; they are not remappable.
        if loaded && !typing && !over_schematic {
            ctx.input(|i| {
                let mult = if i.modifiers.shift {
                    s.pan_shift_multiplier
                } else {
                    1.0
                };
                let step_x = vp.width() * s.pan_step * mult;
                let step_y = vp.height() * s.pan_step * mult;
                for (k, d) in [
                    (Key::ArrowLeft, Vec2::new(step_x, 0.0)),
                    (Key::ArrowRight, Vec2::new(-step_x, 0.0)),
                    (Key::ArrowUp, Vec2::new(0.0, step_y)),
                    (Key::ArrowDown, Vec2::new(0.0, -step_y)),
                ] {
                    if i.key_pressed(k) {
                        acts.push(Action::Pan(d));
                    }
                }
            });
        }
        for (cmd, shift) in pressed {
            if (!loaded && !cmd.without_board()) || (over_schematic && cmd.board_view()) {
                continue;
            }
            let zs = if shift {
                s.zoom_step_large
            } else {
                s.zoom_step
            };
            acts.push(builtin_action(cmd, zs, hover));
        }
        // The mouse's side buttons go back and forward, as in a browser.
        if loaded {
            let (back, fwd) = ctx.input(|i| {
                (
                    i.pointer.button_pressed(egui::PointerButton::Extra1),
                    i.pointer.button_pressed(egui::PointerButton::Extra2),
                )
            });
            if back {
                acts.push(Action::Navigate(-1));
            }
            if fwd {
                acts.push(Action::Navigate(1));
            }
        }
        self.actions.extend(acts);
    }

    /// The one place Esc is handled. It closes the frontmost thing: a
    /// modal prompt or error first, then the shortcuts sheet, then the
    /// topmost window that closes on Esc. An open menu or popup keeps it
    /// for egui. With nothing to close it is left for the key map.
    pub(super) fn escape(&mut self, ctx: &egui::Context) -> Esc {
        let pressed = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.is_none()
                )
            })
        });
        if !pressed {
            return Esc::NotPressed;
        }
        if egui::Popup::is_any_open(ctx) {
            return Esc::Reserved;
        }
        if self.notes.editor.is_some() {
            self.notes.editor = None;
        } else if self.readings_ui.quick.is_some() {
            self.readings_ui.quick = None;
        } else if self.key_prompt.is_some() {
            self.key_prompt = None;
        } else if self.error.is_some() {
            self.error = None;
        } else if self.crash_report.is_some() {
            self.crash_report = None;
        } else if self.show_shortcuts {
            self.show_shortcuts = false;
        } else {
            let open = [
                (self.search.open, SEARCH_WINDOW),
                (self.multi.open, MULTISEARCH_WINDOW),
                (self.show_about, ABOUT_WINDOW),
            ];
            let order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
            let rank = |id: &str| {
                let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(id));
                order.iter().position(|l| *l == layer)
            };
            let top = open
                .iter()
                .filter(|(o, _)| *o)
                .max_by_key(|(_, id)| rank(id))
                .map(|(_, id)| *id);
            match top {
                Some(SEARCH_WINDOW) => self.search.open = false,
                Some(MULTISEARCH_WINDOW) => {
                    self.multi.open = false;
                    self.extra_parts.clear();
                }
                Some(_) => self.show_about = false,
                None => return Esc::NotPressed,
            }
        }
        Esc::Used
    }

    // ------------------------------------------------------------- menu & bars
}

/// Ids of the windows Esc closes, to find the topmost.
pub(super) const SEARCH_WINDOW: &str = "search-window";
pub(super) const MULTISEARCH_WINDOW: &str = "multisearch-window";
pub(super) const ABOUT_WINDOW: &str = "about-window";

/// What [`FreeBv::escape`] did with this frame's Esc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Esc {
    /// No Esc, or nothing for it to close: the key map gets it.
    NotPressed,
    /// It closed something and is consumed.
    Used,
    /// A menu or popup is open: egui closes it, and nothing else reacts.
    Reserved,
}

/// What a built-in command does. `zoom` is the zoom factor per step and
/// `hover` the pointer, for flips that keep the point under it.
pub(super) fn builtin_action(cmd: Command, zoom: f64, hover: Option<Pos2>) -> Action {
    let zs = zoom;
    match cmd {
        Command::Open => Action::OpenDialog,
        Command::Search => Action::ShowSearch,
        Command::Multisearch => Action::ShowMultisearch,
        Command::Library => Action::ShowLibrary,
        Command::Jobs => Action::ShowJobs,
        Command::Guides => Action::ShowGuides,
        Command::GuidePrevious => Action::GuideStep(-1),
        Command::GuideNext => Action::GuideStep(1),
        Command::Settings => Action::ShowSettings,
        Command::Screenshot => Action::Screenshot,
        Command::Help => Action::ShowShortcuts,
        Command::Fit => Action::Fit,
        Command::ZoomIn => Action::Zoom(zs),
        Command::ZoomOut => Action::Zoom(1.0 / zs),
        Command::RotateLeft => Action::Rotate(1),
        Command::RotateRight => Action::Rotate(-1),
        Command::Flip => Action::FlipSide(hover),
        Command::FlipVertical => Action::FlipVertical,
        Command::Mirror => Action::Mirror,
        Command::Butterfly => Action::ToggleButterfly,
        Command::Hidden => Action::CycleHidden,
        Command::TraceDepth => Action::CycleTraceDepth,
        Command::Constellation => Action::ToggleConstellation,
        Command::DiodeValues => Action::ToggleDiodeValues,
        Command::RecordMeter => Action::RecordMeter,
        Command::WalkNext => Action::WalkStep(1),
        Command::WalkPrevious => Action::WalkStep(-1),
        Command::ClearSelection => Action::ClearSelection,
        Command::CloseBoard => Action::CloseBoard,
        Command::FindNext => Action::FindStep(1),
        Command::FindPrevious => Action::FindStep(-1),
        Command::FullScreen => Action::ToggleFullScreen,
        Command::Back => Action::Navigate(-1),
        Command::Forward => Action::Navigate(1),
        Command::Inspector => Action::ToggleInspector,
        Command::AiHelp => Action::TogglePanel(crate::ai::PANEL_ID.into()),
    }
}

/// A picture FreeBV can attach, by its extension.
fn is_photo(p: &std::path::Path) -> bool {
    (p.extension().and_then(|e| e.to_str()))
        .is_some_and(|e| crate::ai::PHOTO_TYPES.contains(&e.to_ascii_lowercase().as_str()))
}
