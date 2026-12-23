//! The settings window and its editors (keys, custom theme, file types).

use super::*;

/// The settings window's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Navigation,
    Appearance,
    Schematic,
    Keyboard,
    Advanced,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [
        SettingsTab::General,
        SettingsTab::Navigation,
        SettingsTab::Appearance,
        SettingsTab::Schematic,
        SettingsTab::Keyboard,
        SettingsTab::Advanced,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Navigation => "Navigation",
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Schematic => "Schematic",
            SettingsTab::Keyboard => "Keyboard",
            SettingsTab::Advanced => "Advanced",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            SettingsTab::General => "Hidden parts, pins, repair jobs and updates",
            SettingsTab::Navigation => "Zoom, pan, flips and net tracing",
            SettingsTab::Appearance => "Light or dark, colours, text size and labels",
            SettingsTab::Schematic => "The schematic pane's search and display",
            SettingsTab::Keyboard => "Keyboard shortcuts",
            SettingsTab::Advanced => "Multimeter, file types, decryption keys, performance",
        }
    }
}

/// A heading inside a settings tab.
fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong());
    ui.add_space(2.0);
}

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
        let tab = &mut self.settings_tab;
        let system_theme = ctx.system_theme();
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(460.0)
            .min_width(460.0)
            .collapsible(false)
            .show(ctx, |ui| {
                let items: Vec<(SettingsTab, &str, String)> = (SettingsTab::ALL.iter())
                    .map(|t| (*t, t.label(), t.hint().to_string()))
                    .collect();
                ui.vertical_centered(|ui| {
                    if let Some(t) = toolbar::segmented(ui, Some(*tab), &items) {
                        *tab = t;
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(ui.ctx().content_rect().height() * 0.6)
                    .auto_shrink([false, true])
                    .show(ui, |ui| match *tab {
                        SettingsTab::General => general_tab(ui, s),
                        SettingsTab::Navigation => navigation_tab(ui, s),
                        SettingsTab::Appearance => appearance_tab(ui, s, system_theme),
                        SettingsTab::Schematic => {
                            section(ui, "Pane");
                            ui.checkbox(&mut s.schematic.popped_out, "In its own window");
                            ui.horizontal(|ui| {
                                ui.label("Dock");
                                for d in Dock::ALL {
                                    ui.radio_value(&mut s.schematic.dock, d, d.label());
                                }
                            });
                            section(ui, "Search and display");
                            crate::schematic::settings_ui(ui, &mut s.schematic);
                        }
                        SettingsTab::Keyboard => keys_editor(ui, &mut s.keys, capture, key_note),
                        SettingsTab::Advanced => advanced_tab(ui, s, assoc, running_ws, headless),
                    });
                ui.separator();
                restore_defaults(ui, s, confirm);
            });
        self.show_settings = open;
        if !open {
            self.key_capture = None;
            self.confirm_restore = false;
        }
    }
}

/// Settings > General.
fn general_tab(ui: &mut egui::Ui, s: &mut Settings) {
    section(ui, "Hidden parts");
    ui.checkbox(
        &mut s.hide_mechanical,
        "Mechanical parts (heatsinks, shields, holes)",
    );
    ui.checkbox(&mut s.hide_unconnected, "Parts with no connected pin");
    ui.checkbox(&mut s.hide_ground, "Parts where every pin is ground");
    ui.checkbox(
        &mut s.hide_not_fitted,
        "Not fitted parts (DNP in the file, or a value like DNP or NC)",
    );
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.hide_large, "Parts larger than");
        ui.add(
            egui::DragValue::new(&mut s.hide_large_percent)
                .range(1.0..=100.0)
                .suffix(" % of board"),
        );
    });
    egui::ComboBox::from_label("Matching parts")
        .selected_text(s.hidden_mode.label())
        .show_ui(ui, |ui| {
            for m in HiddenMode::ALL {
                ui.selectable_value(&mut s.hidden_mode, m, m.label())
                    .on_hover_text(m.hint());
            }
        });
    section(ui, "Pins");
    ui.checkbox(
        &mut s.muted_ground,
        "Grey ground pins; clicking them doesn't select the ground net",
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
         unconnected-*, ... are drawn as grey rings and ignore clicks.",
    );
    section(ui, "Repair jobs");
    egui::Grid::new("tech").num_columns(2).show(ui, |ui| {
        ui.label("Technician");
        ui.text_edit_singleline(&mut s.technician);
        ui.end_row();
        ui.label("Email");
        ui.text_edit_singleline(&mut s.technician_email);
        ui.end_row();
    });
    ui.label(RichText::new("Filled in on new jobs.").small().weak());
    section(ui, "Updates");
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
}

/// Settings > Navigation.
fn navigation_tab(ui: &mut egui::Ui, s: &mut Settings) {
    section(ui, "Moving around");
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
            ui.radio_value(&mut s.flip_anchor, FlipAnchor::ViewCentre, "View centre");
        });
        ui.end_row();
    });
    ui.checkbox(
        &mut s.auto_rotate,
        "Rotate on load so the long edge is horizontal",
    );
    ui.checkbox(&mut s.auto_flip, "Show the side with more pins on load");
    section(ui, "Net tracing");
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
        ui.add(egui::Slider::new(
            &mut t.depth,
            0..=TraceSettings::MAX_DEPTH,
        ));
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
        "Butterfly view: join the net across the two halves",
    );
    ui.label("Look:");
    ui.checkbox(&mut t.dashed, "Dashed net lines");
    ui.add_enabled(
        t.dashed,
        egui::Checkbox::new(&mut t.glow, "Glow under the lines (dark themes)"),
    );
    ui.checkbox(
        &mut t.pins_match_lines,
        "Colour the net's pads like its lines",
    );
    ui.checkbox(
        &mut t.dim_others,
        "Fade pads that are not on the selected net",
    );
    ui.checkbox(
        &mut t.lit_tracks,
        "Light up the net's copper tracks and pours on every layer (files that have them)",
    );
    ui.checkbox(
        &mut t.kind_colors,
        "Colour power rails, clocks and resets apart (guessed from net names)",
    );
}

/// Settings > Appearance.
fn appearance_tab(ui: &mut egui::Ui, s: &mut Settings, system: Option<egui::Theme>) {
    section(ui, "Window");
    egui::Grid::new("look").num_columns(2).show(ui, |ui| {
        ui.label("Appearance");
        ui.horizontal(|ui| {
            for a in crate::settings::Appearance::ALL {
                if ui.radio(s.appearance == a, a.label()).clicked() {
                    s.set_appearance(a, system);
                }
            }
        });
        ui.end_row();
        ui.label("Text size");
        let (lo, hi) = (
            *crate::settings::TEXT_SCALE_RANGE.start(),
            *crate::settings::TEXT_SCALE_RANGE.end(),
        );
        let mut pct = (s.text_scale * 100.0).round();
        let r = ui
            .add(
                egui::Slider::new(&mut pct, lo * 100.0..=hi * 100.0)
                    .step_by(10.0)
                    .suffix("%"),
            )
            .on_hover_text("Text and controls of every window; 100% is the standard size");
        if r.changed() {
            s.text_scale = pct / 100.0;
        }
        ui.end_row();
    });
    ui.checkbox(&mut s.toolbar_labels, "Show toolbar labels")
        .on_hover_text("Small text under the toolbar's icons; off shows icons only");
    ui.checkbox(&mut s.reduce_motion, "Reduce motion")
        .on_hover_text(
            "Messages go away without fading; a name picked in the \
         schematic gets a steady highlight instead of a blink",
        );
    ui.horizontal(|ui| {
        ui.label("Tooltip delay (s)");
        ui.add(egui::Slider::new(&mut s.tooltip_delay, 0.0..=2.0));
    });
    section(ui, "Board colours");
    ui.horizontal_wrapped(|ui| {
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
    ui.checkbox(&mut s.layers.legend, "Pin colour legend on the board");
    section(ui, "Board labels");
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
                    t.trim_end_matches('%')
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .map(|v| v / 100.0)
                }),
        )
        .on_hover_text("100% fits pin labels inside the pad");
        ui.end_row();
    });
    section(ui, "Minimap");
    ui.checkbox(&mut s.show_minimap, "Show the minimap");
    egui::ComboBox::from_label("Position")
        .selected_text(s.minimap_place.label())
        .show_ui(ui, |ui| {
            for p in MinimapPlace::ALL {
                ui.selectable_value(&mut s.minimap_place, p, p.label());
            }
        });
}

/// Settings > Advanced.
fn advanced_tab(
    ui: &mut egui::Ui,
    s: &mut Settings,
    assoc: &mut AssocUi,
    running_ws: crate::winsys::WindowSystem,
    headless: bool,
) {
    section(ui, "Multimeter");
    let m = &mut s.meter;
    ui.label(
        "FreeBV reads the last line of a text file that a meter-logging \
         program keeps writing, for example mmdata.txt.",
    );
    ui.checkbox(&mut m.enabled, "Read the meter file");
    ui.horizontal(|ui| {
        let mut text = (m.file.as_ref())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let edit = egui::TextEdit::singleline(&mut text)
            .hint_text("path to mmdata.txt")
            .desired_width(220.0);
        if ui.add(edit).changed() {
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
        ui.label("Near the reference within")
            .on_hover_text("Readings this close to the reference set are good (green)");
        ui.add(
            egui::DragValue::new(&mut s.reading_good_pct)
                .range(0.0..=100.0)
                .suffix(" %"),
        );
        ui.end_row();
        ui.label("Far off beyond").on_hover_text(
            "Readings further than this from the reference are flagged far off (red)",
        );
        ui.add(
            egui::DragValue::new(&mut s.reading_off_pct)
                .range(s.reading_good_pct..=1000.0)
                .suffix(" %"),
        );
        ui.end_row();
    });
    section(ui, "Files");
    files_settings(ui, assoc, running_ws);
    section(ui, "Decryption keys");
    if s.fz_key.is_some() {
        ui.horizontal(|ui| {
            ui.label("ASUS FZ: a key is saved.");
            if ui.small_button("Forget key").clicked() {
                s.fz_key = None;
            }
        });
    } else {
        ui.label("ASUS FZ: no key saved. FreeBV asks for one when you open an encrypted FZ file.");
    }
    if s.cae_key.is_some() {
        ui.horizontal(|ui| {
            ui.label("ASUS CAE: a key is saved.");
            if ui.small_button("Forget key").clicked() {
                s.cae_key = None;
            }
        });
    }
    if s.xzz_key.is_some() {
        ui.horizontal(|ui| {
            ui.label("XZZ PCB: a key is saved.");
            if ui.small_button("Forget key").clicked() {
                s.xzz_key = None;
            }
        });
    } else {
        ui.label("XZZ PCB: no key saved. FreeBV asks for one when you open an XZZ file.");
    }
    section(ui, "Performance");
    ui.horizontal(|ui| {
        ui.label("Frame cap while animating");
        ui.add(
            egui::Slider::new(&mut s.max_fps, 0..=240)
                .suffix(" fps")
                .custom_formatter(|v, _| {
                    if v == 0.0 {
                        "none".into()
                    } else {
                        format!("{v:.0}")
                    }
                }),
        );
    });
    ui.label(
        RichText::new("FreeBV only draws when something changes, so an idle window uses no CPU.")
            .small()
            .weak(),
    );
}

/// The Restore defaults button, and its confirmation.
fn restore_defaults(ui: &mut egui::Ui, s: &mut Settings, confirm: &mut bool) {
    let mut restore = false;
    if !*confirm {
        if ui.button("Restore defaults…").clicked() {
            *confirm = true;
        }
    } else {
        ui.label(
            "Reset every setting (view, layers, theme, schematic, \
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
        // Keep the user's own data: the keys and the schematic chosen for
        // each board are not preferences.
        let key = s.fz_key.take();
        let xzz_key = s.xzz_key.take();
        let cae_key = s.cae_key.take();
        let per_board = std::mem::take(&mut s.schematic.per_board);
        let custom = s.custom_palette.take();
        let keys = std::mem::take(&mut s.keys);
        *s = Settings {
            fz_key: key,
            cae_key,
            xzz_key,
            custom_palette: custom,
            keys,
            ..Settings::default()
        };
        s.schematic.per_board = per_board;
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
    pal.fill_unset();
    egui::Grid::new("custom-theme")
        .num_columns(4)
        .show(ui, |ui| {
            let rows: [(&str, &mut Color32); 25] = [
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
                ("Power rail lines", &mut pal.net_power),
                ("Clock lines", &mut pal.net_clock),
                ("Reset lines", &mut pal.net_reset),
                ("Text", &mut pal.text),
                ("Pin text", &mut pal.pin_text),
                ("Silkscreen", &mut pal.silk),
                ("Vias", &mut pal.via),
                ("Copper tracks", &mut pal.track),
                ("Test points", &mut pal.nail),
                ("Readings", &mut pal.reading),
                ("Reading near reference", &mut pal.reading_good),
                ("Reading somewhat off", &mut pal.reading_off),
                ("Reading far off", &mut pal.reading_bad),
                ("Diode values (file)", &mut pal.diode),
                ("AI help marks", &mut pal.marker),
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
