//! The settings window and its editors (keys, custom theme, file types).

use super::*;

impl FreeBv {
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        let headless = self.headless;
        let capture = &mut self.key_capture;
        let key_note = &mut self.key_note;
        let s = &mut self.settings;
        let confirm = &mut self.confirm_restore;
        let assoc = &mut self.assoc;
        let running_ws = self.window_system;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(360.0)
            .show(ctx, |ui| {
                egui::CollapsingHeader::new("Navigation")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("nav").num_columns(2).show(ui, |ui| {
                            ui.label("Scroll gesture");
                            egui::ComboBox::from_id_salt("scroll-gesture")
                                .selected_text(s.scroll_gesture.label())
                                .show_ui(ui, |ui| {
                                    for g in ScrollGesture::ALL {
                                        ui.selectable_value(&mut s.scroll_gesture, g, g.label())
                                            .on_hover_text(g.hint());
                                    }
                                })
                                .response
                                .on_hover_text(s.scroll_gesture.hint());
                            ui.end_row();
                            ui.label("Zoom step");
                            ui.add(egui::Slider::new(&mut s.zoom_step, 1.05..=2.0));
                            ui.end_row();
                            ui.label("Large zoom step");
                            ui.add(egui::Slider::new(&mut s.zoom_step_large, 1.2..=5.0));
                            ui.end_row();
                            ui.label("Pan step (of view)");
                            ui.add(egui::Slider::new(&mut s.pan_step, 0.02..=0.5));
                            ui.end_row();
                            ui.label("Shift pan multiplier");
                            ui.add(egui::Slider::new(&mut s.pan_shift_multiplier, 1.0..=10.0));
                            ui.end_row();
                            ui.label("Flip around");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut s.flip_anchor, FlipAnchor::Pointer, "Pointer");
                                ui.radio_value(
                                    &mut s.flip_anchor,
                                    FlipAnchor::ViewCentre,
                                    "View centre",
                                );
                            });
                            ui.end_row();
                        });
                        ui.checkbox(
                            &mut s.auto_rotate,
                            "Rotate on load so the long edge is horizontal",
                        );
                        ui.checkbox(&mut s.auto_flip, "Show the side with more pins on load");
                        ui.checkbox(
                            &mut s.muted_ground,
                            "Gray ground pins; clicking them doesn't select the ground net",
                        )
                        .on_hover_text(
                            "Clicking a ground pin selects its part instead. \
                             Search can still select a ground net.",
                        );
                        ui.checkbox(
                            &mut s.muted_nc,
                            "Blue not connected (NC) pins; clicking them does nothing",
                        )
                        .on_hover_text(
                            "Pins with no net or a net named NC, N/C, NC_*, \
                             unconnected-*, ... are drawn blue and ignore clicks.",
                        );
                    });
                egui::CollapsingHeader::new("Labels and tooltips")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("labels").num_columns(2).show(ui, |ui| {
                            ui.label("Pin labels from (px radius)");
                            ui.add(egui::Slider::new(&mut s.pin_label_px, 3.0..=40.0));
                            ui.end_row();
                            ui.label("Net names from (px radius)");
                            ui.add(egui::Slider::new(&mut s.net_label_px, 5.0..=80.0));
                            ui.end_row();
                            ui.label("Pin text size");
                            ui.add(
                                egui::Slider::new(&mut s.pin_text_scale, 0.5..=1.5)
                                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                                    .custom_parser(|t| {
                                        t.trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0)
                                    }),
                            )
                            .on_hover_text("100% fits pin labels inside the pad");
                            ui.end_row();
                            ui.label("Tooltip delay (s)");
                            ui.add(egui::Slider::new(&mut s.tooltip_delay, 0.0..=2.0));
                            ui.end_row();
                        });
                    });
                egui::CollapsingHeader::new("Hidden parts")
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.checkbox(
                            &mut s.hide_mechanical,
                            "Mechanical parts (heatsinks, shields, holes)",
                        );
                        ui.checkbox(&mut s.hide_unconnected, "Parts with no connected pin");
                        ui.checkbox(&mut s.hide_ground, "Parts where every pin is ground");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut s.hide_large, "Parts larger than");
                            ui.add(
                                egui::DragValue::new(&mut s.hide_large_percent)
                                    .range(1.0..=100.0)
                                    .suffix(" % of board"),
                            );
                        });
                        egui::ComboBox::from_label("Matching parts are")
                            .selected_text(s.hidden_mode.label())
                            .show_ui(ui, |ui| {
                                for m in [
                                    HiddenMode::Hidden,
                                    HiddenMode::ShownInactive,
                                    HiddenMode::ShownActive,
                                ] {
                                    ui.selectable_value(&mut s.hidden_mode, m, m.label());
                                }
                            });
                    });
                egui::CollapsingHeader::new("Net tracing")
                    .default_open(false)
                    .show(ui, |ui| {
                        let t = &mut s.trace;
                        egui::Grid::new("trace").num_columns(2).show(ui, |ui| {
                            ui.label("Net lines");
                            egui::ComboBox::from_id_salt("net_lines")
                                .selected_text(t.lines.label())
                                .show_ui(ui, |ui| {
                                    for m in NetLines::ALL {
                                        ui.selectable_value(&mut t.lines, m, m.label());
                                    }
                                });
                            ui.end_row();
                            ui.label("Line thickness");
                            ui.add(egui::Slider::new(&mut t.line_width, 0.5..=6.0));
                            ui.end_row();
                            ui.label("Links to follow");
                            ui.add(egui::Slider::new(&mut t.depth, 0..=TraceSettings::MAX_DEPTH));
                            ui.end_row();
                        });
                        ui.label("Parts that count as links:");
                        ui.checkbox(&mut t.fuses, "Fuses (F, PF)");
                        ui.checkbox(&mut t.inductors, "Inductors and ferrite beads (L, FB)");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut t.resistors, "Resistors up to");
                            ui.add(
                                egui::DragValue::new(&mut t.max_ohms)
                                    .range(0.0..=100.0)
                                    .speed(0.05)
                                    .suffix(" Ω"),
                            );
                        });
                        ui.checkbox(&mut t.jumpers, "Jumpers and net ties (JP, XW, SJ)");
                        ui.checkbox(
                            &mut t.butterfly_links,
                            "Butterfly view: join the net's pads across the two halves",
                        );
                        ui.label("Look:");
                        ui.checkbox(&mut t.dashed, "Dashed net lines");
                        ui.add_enabled(t.dashed, egui::Checkbox::new(&mut t.glow, "Glow under the lines (dark themes)"));
                        ui.checkbox(&mut t.pins_match_lines, "Colour the net's pads like its lines");
                        ui.checkbox(&mut t.dim_others, "Fade pads that are not on the selected net");
                    });
                egui::CollapsingHeader::new("Repair jobs")
                    .default_open(false)
                    .show(ui, |ui| {
                        egui::Grid::new("tech").num_columns(2).show(ui, |ui| {
                            ui.label("Technician");
                            ui.text_edit_singleline(&mut s.technician);
                            ui.end_row();
                            ui.label("Email");
                            ui.text_edit_singleline(&mut s.technician_email);
                            ui.end_row();
                        });
                        ui.label(RichText::new("Filled in on new jobs.").small().weak());
                    });
                egui::CollapsingHeader::new("Multimeter")
                    .default_open(false)
                    .show(ui, |ui| {
                        let m = &mut s.meter;
                        ui.label("FreeBV reads the last line of a text file that a meter-logging program keeps writing, for example mmdata.txt.");
                        ui.checkbox(&mut m.enabled, "Read the meter file");
                        ui.horizontal(|ui| {
                            let mut text = m.file.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                            if ui.add(egui::TextEdit::singleline(&mut text).hint_text("path to mmdata.txt").desired_width(220.0)).changed() {
                                m.file = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
                            }
                            if !headless && ui.button("Browse…").clicked() {
                                if let Some(p) = rfd::FileDialog::new().set_title("Meter file").pick_file() {
                                    m.file = Some(p);
                                    m.enabled = true;
                                }
                            }
                        });
                        egui::Grid::new("meter").num_columns(2).show(ui, |ui| {
                            ui.label("Readings that must agree");
                            ui.add(egui::Slider::new(&mut m.window, 1..=20));
                            ui.end_row();
                            ui.label("Record volts as");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut m.quantity, Quantity::Diode, "Diode");
                                ui.radio_value(&mut m.quantity, Quantity::Voltage, "Voltage");
                            });
                            ui.end_row();
                            ui.label("Value labels from (px radius)");
                            ui.add(egui::Slider::new(&mut s.reading_label_px, 3.0..=60.0));
                            ui.end_row();
                        });
                    });
                egui::CollapsingHeader::new("Look")
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Theme");
                            let cur = s.theme();
                            for t in ThemeChoice::ALL {
                                if ui.selectable_label(cur == t, t.label()).clicked() {
                                    s.set_theme(t);
                                }
                            }
                        });
                        if s.board_theme == BoardTheme::Custom {
                            custom_theme_editor(ui, s);
                        }
                        ui.horizontal(|ui| {
                            ui.label("Board photo opacity");
                            ui.add(egui::Slider::new(&mut s.photo_opacity, 0.0..=1.0));
                        });
                        ui.checkbox(&mut s.reduce_motion, "Reduce motion").on_hover_text(
                            "Messages go away without fading; a name picked in the \
                             schematic gets a steady highlight instead of a blink",
                        );
                        ui.checkbox(&mut s.show_minimap, "Minimap");
                        egui::ComboBox::from_label("Minimap position")
                            .selected_text(s.minimap_place.label())
                            .show_ui(ui, |ui| {
                                for p in MinimapPlace::ALL {
                                    ui.selectable_value(&mut s.minimap_place, p, p.label());
                                }
                            });
                    });
                egui::CollapsingHeader::new("Files")
                    .default_open(false)
                    .show(ui, |ui| files_settings(ui, assoc, running_ws));
                egui::CollapsingHeader::new("Keys")
                    .default_open(false)
                    .show(ui, |ui| keys_editor(ui, &mut s.keys, capture, key_note));
                egui::CollapsingHeader::new("Performance")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Frame cap while animating");
                            ui.add(
                                egui::Slider::new(&mut s.max_fps, 0..=240)
                                    .suffix(" fps")
                                    .custom_formatter(|v, _| {
                                        if v == 0.0 { "none".into() } else { format!("{v:.0}") }
                                    }),
                            );
                        });
                        ui.label(
                            RichText::new("FreeBV only draws when something changes, so an idle window uses no CPU.")
                                .small()
                                .weak(),
                        );
                    });
                egui::CollapsingHeader::new("ASUS FZ key")
                    .default_open(false)
                    .show(ui, |ui| {
                        if s.fz_key.is_some() {
                            ui.label("A key is saved. Encrypted FZ files open with it.");
                            if ui.button("Forget key").clicked() {
                                s.fz_key = None;
                            }
                        } else {
                            ui.label("No key saved. FreeBV asks for one when you open an encrypted FZ file.");
                        }
                    });
                egui::CollapsingHeader::new("XZZ PCB key")
                    .default_open(false)
                    .show(ui, |ui| {
                        if s.xzz_key.is_some() {
                            ui.label("A key is saved. XZZ files open with it.");
                            if ui.button("Forget key").clicked() {
                                s.xzz_key = None;
                            }
                        } else {
                            ui.label("No key saved. FreeBV asks for one when you open an XZZ file.");
                        }
                    });
                egui::CollapsingHeader::new("Updates")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.checkbox(
                            &mut s.updates.check_on_startup,
                            "Check for a newer version on start (once a day)",
                        );
                        ui.checkbox(&mut s.updates.include_prereleases, "Include pre-releases");
                        if let Some(v) = s.updates.skipped.clone() {
                            ui.horizontal(|ui| {
                                ui.label(format!("Skipping {v}."));
                                if ui.small_button("Stop skipping").clicked() {
                                    s.updates.skipped = None;
                                }
                            });
                        }
                    });
                ui.separator();
                let mut restore = false;
                if !*confirm {
                    if ui.button("Restore defaults…").clicked() {
                        *confirm = true;
                    }
                } else {
                    ui.label(
                        "Reset every setting above (view, layers, theme, schematic, \
                         meter, updates and more) to its default?",
                    );
                    ui.label(
                        RichText::new(
                            "Kept: the FZ and XZZ decryption keys, your keyboard \
                             shortcuts, your own board colours and the schematic \
                             chosen for each board.",
                        )
                        .small()
                        .weak(),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Restore defaults").clicked() {
                            restore = true;
                            *confirm = false;
                        }
                        if ui.button("Cancel").clicked() {
                            *confirm = false;
                        }
                    });
                }
                if restore {
                    // Keep the user's own data: the keys and the schematic
                    // chosen for each board are not preferences.
                    let key = s.fz_key.take();
                    let xzz_key = s.xzz_key.take();
                    let per_board = std::mem::take(&mut s.schematic.per_board);
                    let custom = s.custom_palette.take();
                    let keys = std::mem::take(&mut s.keys);
                    *s = Settings { fz_key: key, xzz_key, custom_palette: custom, keys, ..Settings::default() };
                    s.schematic.per_board = per_board;
                }
            });
        self.show_settings = open;
        if !open {
            self.key_capture = None;
            self.confirm_restore = false;
        }
    }
}

/// The Keys section of the settings window: every command with its keys.
/// Click a key to remove it, + to add one (the next key pressed).
pub(super) fn keys_editor(
    ui: &mut egui::Ui,
    keys: &mut crate::keys::KeyMap,
    capture: &mut Option<Command>,
    note: &mut Option<String>,
) {
    ui.label(
        RichText::new("Click a key to remove it. Click + and press a key to add one; Esc cancels.")
            .small()
            .weak(),
    );
    if let Some(n) = note.as_ref() {
        ui.colored_label(ui.visuals().warn_fg_color, n);
    }
    egui::Grid::new("keys-edit")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for cmd in Command::ALL {
                ui.label(cmd.label());
                ui.horizontal_wrapped(|ui| {
                    for b in keys.bindings(cmd) {
                        if ui
                            .small_button(RichText::new(b.text(ui.ctx())).monospace())
                            .on_hover_text("Remove this key")
                            .clicked()
                        {
                            keys.remove(cmd, b);
                            *note = None;
                        }
                    }
                    if *capture == Some(cmd) {
                        ui.label(RichText::new("press a key…").italics());
                    } else if ui.small_button("+").on_hover_text("Add a key").clicked() {
                        *capture = Some(cmd);
                        *note = None;
                    }
                    if !keys.is_default(cmd) && ui.small_button("Reset").clicked() {
                        keys.reset(cmd);
                    }
                });
                ui.end_row();
            }
        });
    if ui.button("Reset all keys").clicked() {
        keys.reset_all();
        *note = None;
    }
}

/// Colour pickers for the custom board theme.
pub(super) fn custom_theme_editor(ui: &mut egui::Ui, s: &mut Settings) {
    let pal = s.custom_palette.get_or_insert_with(Palette::dark);
    egui::Grid::new("custom-theme")
        .num_columns(4)
        .show(ui, |ui| {
            let rows: [(&str, &mut Color32); 16] = [
                ("Background", &mut pal.background),
                ("Board", &mut pal.board_fill),
                ("Board outline", &mut pal.board_outline),
                ("Part fill", &mut pal.part_fill),
                ("Part outline", &mut pal.part_outline),
                ("Selected part", &mut pal.part_selected),
                ("Pins", &mut pal.pin),
                ("Ground pins", &mut pal.pin_ground),
                ("Selected net", &mut pal.pin_selected),
                ("Net lines", &mut pal.net_web),
                ("Text", &mut pal.text),
                ("Pin text", &mut pal.pin_text),
                ("Silkscreen", &mut pal.silk),
                ("Vias", &mut pal.via),
                ("Test points", &mut pal.nail),
                ("Readings", &mut pal.reading),
            ];
            for (i, (label, c)) in rows.into_iter().enumerate() {
                ui.color_edit_button_srgba(c);
                ui.label(label);
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.dark, "Dark window");
        ui.label("Start from:");
        for (label, p) in [
            ("Dark", Palette::dark()),
            ("Light", Palette::light()),
            ("Olive", Palette::olive()),
            ("Retro", Palette::retro()),
        ] {
            if ui.small_button(label).clicked() {
                s.custom_palette = Some(p);
            }
        }
    });
}

/// A small square of a net's colour.
pub(super) fn swatch(ui: &mut egui::Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, color);
}

/// Settings > Files: make FreeBV the default app, and (Linux) pick the
/// window system.
pub(super) fn files_settings(
    ui: &mut egui::Ui,
    a: &mut AssocUi,
    running_ws: crate::winsys::WindowSystem,
) {
    use crate::assoc::{BOARD_TYPES, PDF_TYPE};
    ui.label("Open these files with FreeBV when you double-click them:");
    egui::Grid::new("assoc-types")
        .num_columns(3)
        .show(ui, |ui| {
            for (i, t) in BOARD_TYPES.iter().enumerate() {
                let mut on = a.sel.exts.contains(&t.ext);
                if ui
                    .checkbox(&mut on, format!(".{}", t.ext))
                    .on_hover_text(t.description)
                    .changed()
                {
                    if on {
                        a.sel.exts.push(t.ext);
                    } else {
                        a.sel.exts.retain(|e| *e != t.ext);
                    }
                }
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
    ui.checkbox(&mut a.sel.pdf, format!(".{} (all PDF files)", PDF_TYPE.ext))
        .on_hover_text("PDFs then open in FreeBV instead of your usual PDF viewer");
    ui.horizontal(|ui| {
        if ui
            .button("Set as default")
            .on_hover_text("For your user account only; no admin rights needed")
            .clicked()
        {
            a.result = Some(match crate::assoc::register(&a.sel) {
                Ok(m) => (true, m),
                Err(e) => (false, e),
            });
        }
        if ui
            .button("Remove")
            .on_hover_text("Undo \"Set as default\"")
            .clicked()
        {
            a.result = Some(match crate::assoc::unregister() {
                Ok(m) => (true, m),
                Err(e) => (false, e),
            });
        }
    });
    if let Some((ok, msg)) = &a.result {
        let text = RichText::new(msg.as_str()).small();
        ui.label(if *ok {
            text
        } else {
            text.color(ui.visuals().error_fg_color)
        });
    }
    if cfg!(all(unix, not(target_os = "macos"))) {
        ui.add_space(6.0);
        ui.label("Window system (takes effect after a restart):");
        let current = a.window_system.unwrap_or(running_ws);
        let mut pick = current;
        for w in crate::winsys::WindowSystem::ALL {
            ui.radio_value(&mut pick, w, w.label());
        }
        if pick != current {
            a.window_system = Some(pick);
            if let Err(e) = crate::winsys::save(pick) {
                a.result = Some((false, format!("Couldn't save the window system: {e}")));
            }
        }
        if crate::winsys::on_wayland(running_ws) {
            ui.label(
                RichText::new(
                    "On Wayland, files can't be dropped onto the window yet. \
                     X11 (XWayland) supports dropping.",
                )
                .small()
                .weak(),
            );
        }
    }
}
