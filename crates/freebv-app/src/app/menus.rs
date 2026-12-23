//! Menu bar, toolbar and status bar.

use super::*;

impl FreeBv {
    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui
                        .add(
                            egui::Button::new("Open…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Open)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::OpenDialog);
                    }
                    if ui
                        .add(
                            egui::Button::new("Library…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Library)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowLibrary);
                    }
                    if ui
                        .add(
                            egui::Button::new("Repair jobs…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Jobs)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowJobs);
                    }
                    if ui
                        .button("Servers…")
                        .on_hover_text("FreeBV servers: sign in, share and administer")
                        .clicked()
                    {
                        self.actions.push(Action::ShowServers);
                    }
                    if ui
                        .add(
                            egui::Button::new("Diagnostic guides…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Guides)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowGuides);
                    }
                    // The list is pruned of missing files at start and when
                    // one fails to open, not on every frame the menu shows.
                    ui.menu_button("Open recent", |ui| {
                        if self.recent.is_empty() {
                            ui.label("No recent files");
                        }
                        for p in self.recent.clone() {
                            let name = p
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            if ui
                                .button(name)
                                .on_hover_text(crate::paths::display(&p))
                                .clicked()
                            {
                                self.actions.push(Action::Open(p));
                            }
                        }
                        if !self.recent.is_empty() {
                            ui.separator();
                            if ui.button("Clear list").clicked() {
                                self.recent.clear();
                            }
                        }
                    });
                    if ui.button("Import pack…").on_hover_text("Open a .fbvpack: a device, its files, notes and readings").clicked() {
                        self.actions.push(Action::ImportPackDialog);
                    }
                    let loaded = self.scene.is_some();
                    let close_label = if loaded || !self.sch.is_open() { "Close board" } else { "Close PDF" };
                    if ui
                        .add_enabled(
                            loaded || self.sch.is_open(),
                            egui::Button::new(close_label)
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::CloseBoard)),
                        )
                        .on_hover_text("Close the board and its schematic, back to the start page")
                        .clicked()
                    {
                        self.actions.push(Action::CloseBoard);
                    }
                    ui.separator();
                    if ui.add_enabled(loaded, egui::Button::new("Device…")).on_hover_text("Every boardview and PDF of this product").clicked() {
                        self.actions.push(Action::ShowDevice);
                    }
                    if ui.add_enabled(loaded && self.device.busy().is_none(), egui::Button::new("Export pack…")).on_hover_text("Save this board (or its whole device) with notes and readings as one .fbvpack file").clicked() {
                        self.actions.push(Action::ExportPack);
                    }
                    let has_readings = self.notes.state.records.live_readings().next().is_some();
                    if ui.add_enabled(loaded && has_readings, egui::Button::new("Export readings (CSV)…")).clicked() {
                        self.actions.push(Action::ExportCsv);
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Export SVG…"))
                        .clicked()
                    {
                        self.actions.push(Action::ExportSvg);
                    }
                    if ui
                        .add_enabled(loaded, egui::Button::new("Export BVR…"))
                        .clicked()
                    {
                        self.actions.push(Action::ExportBvr);
                    }
                    if ui
                        .add(
                            egui::Button::new("Screenshot…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Screenshot)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::Screenshot);
                    }
                    ui.separator();
                    if ui
                        .button("Default app for file types…")
                        .on_hover_text("Open boards and PDFs in FreeBV when you double-click them")
                        .clicked()
                    {
                        self.actions.push(Action::ShowFileTypes);
                    }
                    if ui
                        .add(
                            egui::Button::new("Settings…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Settings)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowSettings);
                    }
                    if ui
                        .button("Plugins…")
                        .on_hover_text("Add-ons that run in a sandbox, with only the permissions you give them")
                        .clicked()
                    {
                        self.plugins.window = true;
                    }
                    let plugin_cmds: Vec<(String, String, bool)> = (self.commands.iter())
                        .filter(|c| c.builtin.is_none())
                        .map(|c| (c.id.to_string(), c.label.to_string(), c.without_board))
                        .collect();
                    if !plugin_cmds.is_empty() {
                        ui.menu_button("Plugin commands", |ui| {
                            for (id, label, without_board) in plugin_cmds {
                                let enabled = without_board || self.scene.is_some();
                                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                    self.actions.push(Action::RunCommand(id));
                                }
                            }
                        });
                    }
                    ui.separator();
                    // On a Mac the system's app menu has Quit on Cmd+Q
                    // already (it closes the window the same way), so the
                    // key is only named here, not handled twice.
                    let quit_key = if cfg!(target_os = "macos") {
                        ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(Modifiers::COMMAND, Key::Q))
                    } else {
                        String::new()
                    };
                    if ui.add(egui::Button::new("Quit FreeBV").shortcut_text(quit_key)).clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("View", |ui| {
                    let mut nav_acts = Vec::new();
                    let mut acts = Vec::new();
                    let mut a = |ui: &mut egui::Ui, label: &str, key: &str, act: Action| {
                        if ui
                            .add(egui::Button::new(label).shortcut_text(key))
                            .clicked()
                        {
                            acts.push(act);
                        }
                    };
                    // Shortcut labels come from the key map, so they are
                    // the keys that really do it.
                    let keys = &self.settings.keys;
                    let ctx = ui.ctx().clone();
                    let k = |c: Command| keys.first_text(&ctx, c);
                    let zs = self.settings.zoom_step;
                    let zl = self.settings.zoom_step_large;
                    let (can_back, can_fwd) = (self.nav.can_back(), self.nav.can_forward());
                    if ui
                        .add_enabled(can_back, egui::Button::new("Back").shortcut_text(k(Command::Back)))
                        .on_hover_text("The place before the last jump")
                        .clicked()
                    {
                        nav_acts.push(Action::Navigate(-1));
                    }
                    if ui
                        .add_enabled(can_fwd, egui::Button::new("Forward").shortcut_text(k(Command::Forward)))
                        .clicked()
                    {
                        nav_acts.push(Action::Navigate(1));
                    }
                    ui.separator();
                    a(ui, "Fit board", &keys.hint(&ctx, Command::Fit), Action::Fit);
                    a(ui, "Zoom in", &k(Command::ZoomIn), Action::Zoom(zs));
                    a(ui, "Zoom out", &k(Command::ZoomOut), Action::Zoom(1.0 / zs));
                    a(
                        ui,
                        "Zoom in (large)",
                        &keys.first_text_shifted(&ctx, Command::ZoomIn),
                        Action::Zoom(zl),
                    );
                    a(
                        ui,
                        "Zoom out (large)",
                        &keys.first_text_shifted(&ctx, Command::ZoomOut),
                        Action::Zoom(1.0 / zl),
                    );
                    ui.separator();
                    a(ui, "Rotate left", &k(Command::RotateLeft), Action::Rotate(1));
                    a(ui, "Rotate right", &k(Command::RotateRight), Action::Rotate(-1));
                    a(
                        ui,
                        "Flip side (horizontal)",
                        &k(Command::Flip),
                        Action::FlipSide(None),
                    );
                    a(ui, "Flip vertical", &k(Command::FlipVertical), Action::FlipVertical);
                    a(ui, "Mirror", &k(Command::Mirror), Action::Mirror);
                    let hidden_label = keys.tip(&ctx, "Hidden parts", Command::Hidden);
                    let butterfly_label = keys.tip(&ctx, "Butterfly view", Command::Butterfly);
                    let trace_label =
                        keys.tip(&ctx, "Follow the net across links", Command::TraceDepth);
                    let lines_label = keys.tip(&ctx, "Net lines", Command::Constellation);
                    self.actions.extend(acts);
                    self.actions.extend(nav_acts);
                    ui.separator();
                    let mut b = self.butterfly;
                    if ui.checkbox(&mut b, butterfly_label).changed() {
                        self.actions.push(Action::ToggleButterfly);
                    }
                    ui.menu_button(hidden_label, |ui| {
                        for m in HiddenMode::ALL {
                            ui.radio_value(&mut self.settings.hidden_mode, m, m.short())
                                .on_hover_text(m.hint());
                        }
                    });
                    ui.menu_button("Net tracing", |ui| {
                        let t = &mut self.settings.trace;
                        ui.label(RichText::new(&trace_label).small());
                        for (d, label) in [
                            (0, "Off: just the net"),
                            (1, "1 link"),
                            (2, "2 links"),
                            (3, "3 links"),
                        ] {
                            ui.radio_value(&mut t.depth, d, label);
                        }
                        ui.separator();
                        ui.label(RichText::new(&lines_label).small());
                        for m in NetLines::ALL {
                            ui.radio_value(&mut t.lines, m, m.label());
                        }
                        ui.checkbox(&mut t.dashed, "Dashed");
                        ui.checkbox(&mut t.dim_others, "Fade other pads");
                        ui.checkbox(&mut t.lit_tracks, "Light up copper");
                        ui.checkbox(&mut t.kind_colors, "Colour by net kind")
                            .on_hover_text("Power rails amber, clocks violet, resets peach (guessed from net names)");
                    });
                    let mut inspector = self.settings.show_info_panel;
                    if ui
                        .add(
                            egui::Checkbox::new(&mut inspector, "Inspector"),
                        )
                        .on_hover_text(self.settings.keys.tip(ui.ctx(), "Details of the selection beside the board", Command::Inspector))
                        .changed()
                    {
                        self.actions.push(Action::ToggleInspector);
                    }
                    ui.checkbox(&mut self.settings.show_minimap, "Minimap");
                    let mut diode = self.settings.layers.diode_values;
                    let diode_pins = self.scene.as_ref().map_or(0, |s| s.diode_pins);
                    let diode_tip = format!(
                        "{}\n{}",
                        self.settings.keys.tip(ui.ctx(), "Diode values shipped in the board file, above each pin when zoomed in", Command::DiodeValues),
                        crate::diode::board_line(diode_pins).unwrap_or_else(|| "This board has none.".into()),
                    );
                    if ui
                        .checkbox(&mut diode, "Diode values (file)")
                        .on_hover_text(diode_tip)
                        .changed()
                    {
                        self.actions.push(Action::ToggleDiodeValues);
                    }
                    ui.checkbox(&mut self.settings.layers.legend, "Pin colour legend")
                        .on_hover_text("A key to the pin colours in the board's corner");
                    ui.checkbox(&mut self.settings.toolbar_labels, "Toolbar labels")
                        .on_hover_text("Small text under the toolbar's icons");
                    // Registered panels (AI help, later plugins).
                    for (id, title, open) in self.panels.list() {
                        let mut r = ui.selectable_label(open, title);
                        if id == crate::ai::PANEL_ID {
                            let t = self.settings.keys.tip(ui.ctx(), "Ask Claude about this board", Command::AiHelp);
                            r = r.on_hover_text(t);
                        }
                        if r.clicked() {
                            self.actions.push(Action::TogglePanel(id.to_owned()));
                        }
                    }
                    ui.menu_button("Appearance", |ui| {
                        let system = ui.ctx().system_theme();
                        for a in crate::settings::Appearance::ALL {
                            if ui.radio(self.settings.appearance == a, a.label()).clicked() {
                                self.settings.set_appearance(a, system);
                            }
                        }
                    });
                    ui.menu_button("Board colours", |ui| {
                        let cur = self.settings.theme();
                        for t in ThemeChoice::ALL {
                            if ui.radio(cur == t, t.label()).clicked() {
                                self.settings.set_theme(t);
                            }
                        }
                    });
                    ui.separator();
                    let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    let label = if full { "Exit Full Screen" } else { "Enter Full Screen" };
                    if ui
                        .add(egui::Button::new(label).shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::FullScreen)))
                        .clicked()
                    {
                        self.actions.push(Action::ToggleFullScreen);
                    }
                });
                ui.menu_button("Layers", |ui| layers_menu(ui, &mut self.settings.layers));
                ui.menu_button("Search", |ui| {
                    if ui
                        .add(
                            egui::Button::new("Find part or net…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Search)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowSearch);
                    }
                    if ui
                        .add(
                            egui::Button::new("Multisearch…")
                                .shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Multisearch)),
                        )
                        .clicked()
                    {
                        self.actions.push(Action::ShowMultisearch);
                    }
                    ui.separator();
                    let a = self.search.active;
                    let can_step = !self.sch.hits.is_empty()
                        || self.search.cache[a].as_ref().is_some_and(|(_, h, _)| !h.is_empty());
                    let step_tip = if self.sch.hits.is_empty() {
                        "Step through the board search's results"
                    } else {
                        "Step through the schematic's hits"
                    };
                    if ui
                        .add_enabled(can_step, egui::Button::new("Find next").shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::FindNext)))
                        .on_hover_text(step_tip)
                        .on_disabled_hover_text("Search the board or the schematic first")
                        .clicked()
                    {
                        self.actions.push(Action::FindStep(1));
                    }
                    if ui
                        .add_enabled(can_step, egui::Button::new("Find previous").shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::FindPrevious)))
                        .on_hover_text(step_tip)
                        .on_disabled_hover_text("Search the board or the schematic first")
                        .clicked()
                    {
                        self.actions.push(Action::FindStep(-1));
                    }
                    ui.separator();
                    if ui
                        .add(egui::Button::new("Clear selection").shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::ClearSelection)))
                        .clicked()
                    {
                        self.actions.push(Action::ClearSelection);
                    }
                });
                ui.menu_button("Readings", |ui| {
                    let loaded = self.scene.is_some();
                    if ui.add_enabled(loaded, egui::Button::new("Reading sets…")).clicked() {
                        self.actions.push(Action::ShowReadingSets);
                    }
                    ui.separator();
                    ui.label(RichText::new("Walk: step through nets, N for next").small().weak());
                    if ui.add_enabled(loaded, egui::Button::new("Walk power rails")).clicked() {
                        self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::PowerRails));
                    }
                    let part = self.sel.parts.first().copied();
                    let label = match (&self.scene, part) {
                        (Some(sc), Some(p)) => format!("Walk pins of {}", sc.board.part(p).name),
                        _ => "Walk pins of the selected part".to_string(),
                    };
                    if ui.add_enabled(part.is_some(), egui::Button::new(label)).clicked() {
                        if let Some(p) = part {
                            self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::PartPins(p)));
                        }
                    }
                    if ui
                        .add_enabled(loaded && self.notes.state.reference().is_some(), egui::Button::new("Walk nets still to measure"))
                        .on_hover_text("Nets the reference set has and this set does not yet")
                        .clicked()
                    {
                        self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::Unmeasured));
                    }
                    let off = match &self.scene {
                        Some(sc) => crate::readings_ui::off_reference(sc, &self.notes).len(),
                        None => 0,
                    };
                    if ui
                        .add_enabled(off > 0, egui::Button::new(format!("Walk readings off the reference ({off})")))
                        .on_hover_text("Measured nets outside the tolerance of the reference set, far off first (Settings > Advanced sets the tolerance)")
                        .clicked()
                    {
                        self.actions.push(Action::WalkStart(crate::readings_ui::WalkKind::OffReference));
                    }
                    if ui.add_enabled(self.readings_ui.walk.is_some(), egui::Button::new("Stop walking")).clicked() {
                        self.actions.push(Action::WalkStop);
                    }
                    ui.separator();
                    let has = self.notes.state.records.live_readings().next().is_some();
                    if ui.add_enabled(loaded && has, egui::Button::new("Export readings (CSV)…")).clicked() {
                        self.actions.push(Action::ExportCsv);
                    }
                });
                ui.menu_button("Schematic", |ui| {
                    if ui.button("Open PDF…").clicked() {
                        self.actions.push(Action::OpenSchematicDialog);
                    }
                    let dev_pdfs: Vec<freebv_store::DeviceFile> = self
                        .device
                        .device
                        .as_ref()
                        .map(|d| d.pdfs().cloned().collect())
                        .unwrap_or_default();
                    if !dev_pdfs.is_empty() {
                        ui.menu_button("This device's PDFs", |ui| {
                            for f in dev_pdfs {
                                let label = format!("{} ({})", f.name, f.kind.label().to_lowercase());
                                if ui.button(label).clicked() {
                                    self.actions.push(Action::OpenDeviceFile(f));
                                    ui.close();
                                }
                            }
                        });
                    }
                    let board = self.scene.as_ref().map(|s| s.path.clone());
                    ui.add_enabled_ui(board.is_some(), |ui| {
                        ui.menu_button("PDFs next to this board", |ui| {
                            let list = board
                                .as_deref()
                                .map(freebv_pdf::schematic_candidates)
                                .unwrap_or_default();
                            if list.is_empty() {
                                ui.label("No PDFs in the board's folder");
                            }
                            for p in list.into_iter().take(30) {
                                let name = p
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                let cur = self.sch.path.as_ref() == Some(&p);
                                if ui.selectable_label(cur, name).clicked() {
                                    self.actions.push(Action::OpenSchematic(p));
                                    ui.close();
                                }
                            }
                        });
                    });
                    if ui
                        .add_enabled(self.sch.is_open(), egui::Button::new("Close schematic"))
                        .clicked()
                    {
                        self.actions.push(Action::CloseSchematic);
                    }
                    ui.separator();
                    let mut show = self.settings.schematic.show;
                    if ui.checkbox(&mut show, "Show schematic pane").changed() {
                        self.actions.push(Action::ToggleSchematic);
                    }
                    ui.checkbox(&mut self.settings.schematic.popped_out, "In its own window");
                    ui.menu_button("Dock", |ui| {
                        for d in Dock::ALL {
                            ui.radio_value(&mut self.settings.schematic.dock, d, d.label());
                        }
                    });
                    ui.separator();
                    if ui.button("Search schematic").clicked() {
                        self.settings.schematic.show = true;
                        self.sch.focus_search();
                    }
                    if ui.button("Part Find…").clicked() {
                        self.actions.push(Action::ShowPartFind);
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui
                        .add(egui::Button::new("Keyboard shortcuts").shortcut_text(self.settings.keys.first_text(ui.ctx(), Command::Help)))
                        .clicked()
                    {
                        self.actions.push(Action::ShowShortcuts);
                    }
                    ui.separator();
                    if ui.button("Check for updates…").clicked() {
                        self.updates.start(ui.ctx(), &self.settings.updates, true);
                    }
                    if ui.button("About FreeBV").clicked() {
                        self.show_about = true;
                    }
                });
            });
            ui.horizontal(|ui| self.toolbar(ui));
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some((p, _)) = &self.loading {
                    ui.spinner();
                    ui.label(format!("Loading {}…", p.display()));
                } else if let Some(scene) = &self.scene {
                    let r = ui
                        .add(
                            egui::Label::new(RichText::new(scene.file_name()).strong())
                                .sense(Sense::click()),
                        )
                        .on_hover_text(format!(
                            "{}\nClick to open the folder",
                            scene.path.display()
                        ));
                    if r.clicked() {
                        self.actions.push(Action::OpenFolder);
                    }
                    ui.label(scene.format.as_str());
                    ui.separator();
                    ui.label(self.selection_summary(scene));
                    if let Some(h) = self.hover_board {
                        ui.separator();
                        let theme = crate::theme::Theme::of(ui);
                        ui.label(RichText::new(hover_summary(scene, h)).color(theme.accent));
                    }
                } else {
                    ui.label("No board open");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(p) = self.pointer_board {
                        ui.monospace(format!(
                            "{:>8.1}, {:>8.1} mil  ({:.2}, {:.2} mm)",
                            p.x,
                            p.y,
                            p.x * 0.0254,
                            p.y * 0.0254
                        ));
                    }
                    if self.scene.is_some() {
                        ui.separator();
                        ui.monospace(format!("{:.0} px/in", self.cam.scale * 1000.0));
                    }
                    if self.settings.meter.enabled {
                        let now = ui.input(|i| i.time);
                        let theme = crate::theme::Theme::of(ui);
                        let live = self.meter.live(now, self.settings.meter.window);
                        let flash = self.meter.flash_at.is_some_and(|t| now - t < 0.6);
                        let (text, color, tip) = match (live, &self.meter.error) {
                            (_, Some(e)) => (
                                "Meter: error".to_string(),
                                ui.visuals().error_fg_color,
                                e.clone(),
                            ),
                            (None, None) => (
                                "Meter: waiting".to_string(),
                                ui.visuals().weak_text_color(),
                                "No reading in the meter file yet".to_string(),
                            ),
                            (Some(l), None) => {
                                let q = l.unit.unwrap_or(Quantity::Voltage);
                                let (c, state) = if l.stale {
                                    (
                                        ui.visuals().weak_text_color(),
                                        "stale: the file stopped changing",
                                    )
                                } else if l.stable {
                                    (theme.ok, "stable: R records it on the selected net")
                                } else {
                                    (theme.accent, "settling")
                                };
                                (
                                    format!("Meter: {}", q.format(l.value)),
                                    c,
                                    state.to_string(),
                                )
                            }
                        };
                        let mut rt = RichText::new(text).monospace().color(color);
                        if flash {
                            rt = rt.background_color(color.gamma_multiply(0.35));
                        }
                        ui.label(rt).on_hover_text(tip);
                        ui.separator();
                    }
                });
            });
        });
    }

    pub(super) fn selection_summary(&self, scene: &Scene) -> String {
        let b = &scene.board;
        let mut parts: Vec<String> = Vec::new();
        if let Some(pin) = self.sel.pin {
            let p = b.pin(pin);
            parts.push(format!("Pin {}.{}", b.part(p.part).name, p.number));
        } else if !self.sel.parts.is_empty() {
            let names: Vec<&str> = self
                .sel
                .parts
                .iter()
                .take(4)
                .map(|&p| b.part(p).name.as_str())
                .collect();
            let more = self.sel.parts.len().saturating_sub(4);
            parts.push(if more > 0 {
                format!("{} +{more}", names.join(", "))
            } else {
                names.join(", ")
            });
        }
        if let Some(n) = self.sel.net {
            parts.push(format!(
                "Net {} ({} pins)",
                b.net(n).name,
                b.net(n).pins.len()
            ));
        }
        if parts.is_empty() {
            "Nothing selected".into()
        } else {
            parts.join("  ·  ")
        }
    }

    // ------------------------------------------------------------------ canvas
}

/// The Layers menu: presets first, then every layer in groups.
pub(super) fn layers_menu(ui: &mut egui::Ui, l: &mut crate::settings::Layers) {
    use crate::settings::LayerPreset;
    let current = LayerPreset::matching(l);
    ui.label(RichText::new("Presets").small().weak());
    for p in LayerPreset::ALL {
        if ui.radio(current == Some(p), p.label()).clicked() {
            *l = p.layers();
        }
    }
    ui.add_enabled(false, egui::RadioButton::new(current.is_none(), "Custom"))
        .on_disabled_hover_text("The layers below don't match a preset");
    ui.separator();
    let heading = |ui: &mut egui::Ui, t: &str| {
        ui.label(RichText::new(t).small().strong());
    };
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            heading(ui, "Copper and pads");
            ui.checkbox(&mut l.pins, "Pins");
            ui.checkbox(&mut l.pin_fill, "Pin fill");
            ui.checkbox(&mut l.pad_shapes, "Pad shapes");
            ui.checkbox(&mut l.pin1_marker, "Pin 1 marker")
                .on_hover_text(
                    "A small dot on the corner of each part's pin 1 (or A1), to show orientation.",
                );
            ui.checkbox(&mut l.drills, "Drill holes");
            ui.checkbox(&mut l.vias, "Vias");
            ui.checkbox(&mut l.tracks, "Copper tracks")
                .on_hover_text("Tracks of the side in view, when the file has them");
            ui.add_enabled(
                l.tracks,
                egui::Checkbox::new(&mut l.inner_tracks, "Inner layer tracks"),
            )
            .on_hover_text("Also shows buried vias");
            ui.checkbox(&mut l.pours, "Copper pours")
                .on_hover_text("Filled copper of the side in view, when the file has it");
            ui.checkbox(&mut l.test_points, "Test points");
            ui.add_space(4.0);
            heading(ui, "Parts");
            ui.checkbox(&mut l.part_fill, "Part fill");
            ui.checkbox(&mut l.part_outline, "Part outline");
            ui.checkbox(&mut l.part_hull, "Part hull (pad outline)");
        });
        ui.separator();
        ui.vertical(|ui| {
            heading(ui, "Board");
            ui.checkbox(&mut l.board_fill, "Board fill");
            ui.checkbox(&mut l.board_outline, "Board outline");
            ui.checkbox(&mut l.photo, "Board photo");
            ui.checkbox(&mut l.silkscreen, "Silkscreen");
            ui.checkbox(&mut l.silk_values, "Silkscreen value texts");
            ui.add_space(4.0);
            heading(ui, "Labels");
            ui.checkbox(&mut l.part_names, "Part names");
            ui.checkbox(&mut l.part_values, "Part values");
            ui.checkbox(&mut l.pin_numbers, "Pin numbers");
            ui.checkbox(&mut l.pin_names, "Pin names");
            ui.checkbox(&mut l.net_names, "Pin net names");
            ui.checkbox(&mut l.readings, "Measured values");
            ui.checkbox(&mut l.diode_values, "Diode values (file)")
                .on_hover_text("Diode values shipped in the board file, not your own readings");
        });
        ui.separator();
        ui.vertical(|ui| {
            heading(ui, "Guides and overlays");
            ui.checkbox(&mut l.net_web, "Net lines");
            ui.checkbox(&mut l.legend, "Pin colour legend");
            ui.checkbox(&mut l.grid, "Grid");
            ui.checkbox(&mut l.centrelines, "Centrelines");
            ui.checkbox(&mut l.origin, "Origin");
            ui.checkbox(&mut l.side_label, "Side label").on_hover_text(
                "TOP or BOTTOM in the board's corner (always shown in butterfly view)",
            );
            ui.checkbox(&mut l.ghost_cursor, "Ghost cursor")
                .on_hover_text("In butterfly view, where the pointer is on the other side");
        });
    });
}
