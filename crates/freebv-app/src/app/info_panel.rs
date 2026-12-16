//! The Inspector beside the board: selection details, nets, notes.

use super::*;
use freebv_core::NetKind;

impl FreeBv {
    pub(super) fn info_panel(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &self.scene else { return };
        if let Some(net) = self.sel.net {
            if self.net_lists.as_ref().map(|l| l.net) != Some(net) {
                self.net_lists = Some(NetLists {
                    net,
                    associated: scene.associated_nets(net),
                    links: scene.links_on_net(net),
                });
            }
        }
        let net_lists = self.net_lists.as_ref();
        let board = &scene.board;
        let mut acts: Vec<Action> = Vec::new();
        let mut hover_item: Option<Item> = None;
        let mut hover_net: Option<NetId> = None;
        let board_hover = self.hover_board;
        let has_sch = self.sch.is_open();
        // The start hint names the keys as the key map and platform have them.
        let start_hint = {
            let ctx = ui.ctx();
            let keys = &self.settings.keys;
            let mut t = "Click a pin to select its net, or a part to see its details.".to_string();
            let find = keys.hint(ctx, Command::Search);
            if !find.is_empty() {
                t += &format!(" {find} finds a part, net or pin.");
            }
            let help = keys.first_text(ctx, Command::Help);
            if !help.is_empty() {
                t += &format!(" {help} lists every shortcut.");
            }
            t
        };

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading(scene.file_name());
            let s = board.summary();
            ui.label(format!(
                "{} · {} parts ({} top, {} bottom) · {} pins · {} nets",
                scene.format, s.parts, s.parts_top, s.parts_bottom, s.pins, s.nets
            ));
            if let Some(line) = crate::diode::board_line(scene.diode_pins) {
                ui.label(RichText::new(line).small())
                    .on_hover_text("Diode-mode values that came with the board file (not your own readings). View > Diode values (file) shows them by the pins.");
            }
            if board.outline_is_generated {
                ui.label(RichText::new("No outline in file: showing the pin bounding box.").small().italics());
            }
            ui.separator();

            // Selected net.
            if let Some(net) = self.sel.net {
                let n = board.net(net);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Net").strong());
                    copy_label(ui, &n.name, &mut acts);
                });
                let kind = scene.kinds[net.index()];
                if matches!(kind, NetKind::Power | NetKind::Clock | NetKind::Reset) {
                    let pal = crate::render::Palette::for_settings(&self.settings);
                    let color = crate::render::net_line_color(scene, &self.settings, &pal, net);
                    ui.label(RichText::new(format!("{} (guessed from the name)", kind.label())).small().color(color));
                }
                if let Some(line) = crate::diode::net_summary(board, net) {
                    ui.label(RichText::new(line).small());
                }
                action_row(ui, |ui| {
                    if ui.small_button("Zoom").on_hover_text("Zoom to the net's pads").clicked() {
                        acts.push(Action::ZoomNet(net));
                    }
                    if schematic_button(ui, has_sch, "net") {
                        acts.push(Action::FindInSchematic {
                            text: n.name.clone(),
                            source: format!("Net {}", n.name),
                        });
                    }
                    if ui.small_button("Add Note…").on_hover_text("Write a note on this net").clicked() {
                        acts.push(Action::AddNote(Target::net(&n.name)));
                    }
                });
                notes_block(ui, &self.notes, &mut self.photo_cache, Target::net(&n.name), &mut acts);
                self.readings_ui.panel(ui, &self.notes, &mut self.settings.meter.quantity, net, &n.name, &mut acts);
                if let Some(pin) = self.sel.pin.filter(|p| board.pin(*p).net == Some(net)) {
                    let pn = board.pin(pin);
                    let t = Target::pin(&board.part(pn.part).name, &pn.number);
                    if let Some(d) = pn.diode {
                        ui.label(format!("Pin {} diode (file): {}", t.label(), crate::diode::text(d)));
                    }
                    if !self.notes.on(&t).is_empty() {
                        ui.label(RichText::new(format!("Pin {}", t.label())).strong());
                        action_row(ui, |ui| {
                            if ui.small_button("Add Note…").on_hover_text("Write a note on this pin").clicked() {
                                acts.push(Action::AddNote(t.clone()));
                            }
                        });
                        notes_block(ui, &self.notes, &mut self.photo_cache, t, &mut acts);
                    }
                }
                if scene.ground[net.index()] {
                    ui.label(RichText::new("Ground net: no net lines or tracing.").small().italics());
                } else if scene.nc[net.index()] {
                    ui.label(RichText::new("Not connected: no net lines or tracing.").small().italics());
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Trace")
                            .on_hover_text("Follow the net across fuses, inductors, jumpers and low-ohm resistors (T)");
                        for d in 0..=TraceSettings::MAX_DEPTH {
                            let label = if d == 0 { "off".to_string() } else { d.to_string() };
                            if ui.selectable_label(self.settings.trace.depth == d, label).clicked() {
                                acts.push(Action::SetTraceDepth(d));
                            }
                        }
                    });
                }
                if let Some(t) = self.trace.as_ref().filter(|t| t.start == net && t.trace.nets.len() > 1) {
                    let traced = &t.trace.nets[1..];
                    egui::CollapsingHeader::new(format!("Traced nets ({})", traced.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            for tn in traced {
                                ui.horizontal(|ui| {
                                    let color = t.colors.get(&tn.net).copied().unwrap_or(Color32::GRAY);
                                    swatch(ui, color);
                                    let via = tn.via.map(|p| board.part(p).name.as_str()).unwrap_or("");
                                    let r = ui.selectable_label(false, &board.net(tn.net).name)
                                        .on_hover_text(format!("{} link{} away, through {via}", tn.depth, if tn.depth == 1 { "" } else { "s" }));
                                    if r.hovered() {
                                        hover_net = Some(tn.net);
                                    }
                                    if r.clicked() {
                                        acts.push(Action::NavMark);
                                        acts.push(Action::SelectNet(tn.net));
                                    }
                                    let vr = ui.selectable_label(tn.via.is_some_and(|p| board_hover == Some(Item::Part(p))), RichText::new(format!("via {via}")).small());
                                    if let Some(p) = tn.via {
                                        if vr.hovered() {
                                            hover_item = Some(Item::Part(p));
                                        }
                                        if vr.clicked() {
                                            acts.push(Action::ViewPart(p));
                                        }
                                    }
                                });
                            }
                        });
                }
                let lists = net_lists.filter(|l| l.net == net);
                let assoc = lists.map_or(&[][..], |l| &l.associated[..]);
                if !assoc.is_empty() {
                    egui::CollapsingHeader::new(format!("Associated nets ({})", assoc.len()))
                        .default_open(true)
                        .show(ui, |ui| {
                            lazy_rows(ui, assoc.len(), |ui, i| {
                                let a = assoc[i];
                                let name = &board.net(a).name;
                                let r = ui.horizontal(|ui| {
                                    swatch(ui, crate::tracing::net_color(name, ui.visuals().dark_mode));
                                    ui.selectable_label(false, name)
                                }).inner;
                                if r.hovered() {
                                    hover_net = Some(a);
                                }
                                if r.clicked() {
                                    acts.push(Action::NavMark);
                                    acts.push(Action::SelectNet(a));
                                }
                            });
                        });
                }
                let links = lists.map_or(&[][..], |l| &l.links[..]);
                if !links.is_empty() {
                    egui::CollapsingHeader::new(format!("Links on the net ({})", links.len()))
                        .default_open(false)
                        .show(ui, |ui| {
                            lazy_rows(ui, links.len(), |ui, i| {
                                let (part, other) = links[i];
                                let other = other.map(|o| board.net(o).name.as_str()).unwrap_or("not connected");
                                let txt = format!("{}  ->  {}", board.part(part).name, other);
                                let r = ui.selectable_label(board_hover == Some(Item::Part(part)), txt);
                                if r.hovered() {
                                    hover_item = Some(Item::Part(part));
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectPart { part, add: false });
                                    acts.push(Action::ViewPart(part));
                                }
                            });
                        });
                }
                if n.pins.len() > 2 && !scene.ground[net.index()] && !scene.nc[net.index()] {
                    const PROBES: usize = 5;
                    egui::CollapsingHeader::new("Where to probe")
                        .default_open(true)
                        .show(ui, |ui| {
                            for pin in crate::tracing::probe_points(scene, net, PROBES) {
                                let p = board.pin(pin);
                                let side = if p.side == Side::Bottom { "Bottom" } else { "Top" };
                                let txt = format!("{}.{}", board.part(p.part).name, p.number);
                                let r = ui
                                    .horizontal(|ui| {
                                        let r = ui.selectable_label(board_hover == Some(Item::Pin(pin)) || self.sel.pin == Some(pin), txt);
                                        ui.label(
                                            RichText::new(format!("{}, {side}", crate::tracing::probe_hint(scene, pin)))
                                                .small()
                                                .weak(),
                                        );
                                        r
                                    })
                                    .inner;
                                if r.hovered() {
                                    hover_item = Some(Item::Pin(pin));
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectPin(pin));
                                    acts.push(Action::CentrePin(pin));
                                }
                            }
                            if n.pins.len() > PROBES {
                                ui.label(RichText::new(format!("{} more pads in the list below", n.pins.len() - PROBES)).small().weak());
                            }
                        })
                        .header_response
                        .on_hover_text("Pads of this net ranked by how easy they are to reach with a probe: test points, then passives, top side first, bigger pads first.");
                }
                egui::CollapsingHeader::new(format!("Pins on the net ({})", n.pins.len()))
                    .default_open(true)
                    .show(ui, |ui| {
                        lazy_rows(ui, n.pins.len().min(2000), |ui, i| {
                            let pin = n.pins[i];
                            let p = board.pin(pin);
                            let mut txt = format!("{}.{}", board.part(p.part).name, p.number);
                            if let Some(name) = p.name.as_ref().filter(|n| **n != p.number) {
                                txt.push_str(&format!("  ({name})"));
                            }
                            if p.side == Side::Bottom {
                                txt.push_str("  [B]");
                            }
                            if let Some(d) = p.diode {
                                txt.push_str(&format!("  diode {}", crate::diode::text(d)));
                            }
                            let r = ui.selectable_label(board_hover == Some(Item::Pin(pin)) || self.sel.pin == Some(pin), txt);
                            if r.hovered() {
                                hover_item = Some(Item::Pin(pin));
                            }
                            if r.clicked() {
                                acts.push(Action::SelectPin(pin));
                                acts.push(Action::CentrePin(pin));
                            }
                        });
                        if n.pins.len() > 2000 {
                            ui.label(format!("… and {} more", n.pins.len() - 2000));
                        }
                    });
                ui.separator();
            }

            // Selected parts.
            for &part in &self.sel.parts {
                let p = board.part(part);
                let info = &scene.parts[part.index()];
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Part").strong());
                    copy_label(ui, &p.name, &mut acts);
                });
                action_row(ui, |ui| {
                    if ui.small_button("View").on_hover_text("Centre on this part").clicked() {
                        acts.push(Action::ViewPart(part));
                    }
                    if ui.small_button("Zoom").on_hover_text("Zoom to this part").clicked() {
                        acts.push(Action::ZoomPart(part));
                    }
                    if schematic_button(ui, has_sch, "part") {
                        acts.push(Action::FindInSchematic {
                            text: p.name.clone(),
                            source: format!("Part {}", p.name),
                        });
                    }
                    if ui.small_button("Prefix").on_hover_text(format!("Highlight every {} part", info.prefix)).clicked() {
                        acts.push(Action::PrefixGroup(part));
                    }
                    if ui.small_button("Add Note…").on_hover_text("Write a note on this part").clicked() {
                        acts.push(Action::AddNote(Target::part(&p.name)));
                    }
                });
                egui::Grid::new(("part-details", part.0)).num_columns(2).show(ui, |ui| {
                    ui.label("Side");
                    ui.label(format!("{:?}", p.side));
                    ui.end_row();
                    ui.label("Pins");
                    ui.label(info.pin_count.to_string());
                    ui.end_row();
                    if let Some(v) = &p.value {
                        ui.label("Value");
                        copy_label(ui, v, &mut acts);
                        ui.end_row();
                    }
                    if let Some(pk) = &p.package {
                        ui.label("Package");
                        copy_label(ui, pk, &mut acts);
                        ui.end_row();
                    }
                    if let Some(nf) = info.not_fitted {
                        ui.label("Fitted");
                        ui.label(match nf {
                            freebv_core::NotFitted::File => "no: marked do-not-populate in the file",
                            freebv_core::NotFitted::Value => "no, going by its value",
                        });
                        ui.end_row();
                    }
                    if let Some(reason) = info.hide_reason(&self.settings.hide_rules()) {
                        ui.label("Hidden");
                        ui.label(reason.label());
                        ui.end_row();
                    }
                });
                notes_block(ui, &self.notes, &mut self.photo_cache, Target::part(&p.name), &mut acts);
                egui::CollapsingHeader::new(format!("Pins of {}", p.name))
                    .id_salt(("pins-of", part.0))
                    .default_open(p.pins.len() <= 16)
                    .show(ui, |ui| {
                        lazy_rows(ui, p.pins.len(), |ui, i| {
                            let pin = p.pins[i];
                            let pn = board.pin(pin);
                            let net = board.pin_net_name(pin).unwrap_or("—");
                            let mut txt = format!("{}  {}", pn.number, net);
                            if let Some(d) = pn.diode {
                                txt.push_str(&format!("  diode {}", crate::diode::text(d)));
                            }
                            let r = ui.selectable_label(board_hover == Some(Item::Pin(pin)) || self.sel.pin == Some(pin), txt);
                            if r.hovered() {
                                hover_item = Some(Item::Pin(pin));
                            }
                            if r.clicked() {
                                acts.push(Action::SelectPin(pin));
                            }
                        });
                    });
                ui.separator();
            }

            if self.sel.net.is_none() && self.sel.parts.is_empty() {
                ui.label(RichText::new(&start_hint).italics());
                ui.separator();
            }

            // Every note on the board.
            let total = self.notes.state.live_notes().count();
            let tags = self.notes.state.tags();
            let all: Vec<&freebv_store::Note> = self
                .notes
                .state
                .live_notes()
                .filter(|n| self.notes_list.matches(n))
                .collect();
            let first_note = total > 0 && self.notes_shown == 0;
            self.notes_shown = total;
            egui::CollapsingHeader::new(if total == 0 {
                "Notes on this board".to_string()
            } else if all.len() == total {
                format!("Notes on this board ({total})")
            } else {
                format!("Notes on this board ({} of {total})", all.len())
            })
                .id_salt("board-notes")
                .default_open(total > 0)
                // The first note on a board opens the list.
                .open(first_note.then_some(true))
                .show(ui, |ui| {
                        if total > 3 || !tags.is_empty() {
                            self.notes_list.filters(ui, &tags);
                        }
                        crate::notes_ui::add_board_note(ui, &mut acts);
                        for note in all {
                            let found = match &note.target {
                                // PDF regions open their PDF.
                                Target::Pdf { .. } => Some(Resolved::Board),
                                t => crate::notes::resolve(scene, t),
                            };
                            ui.horizontal(|ui| {
                                let label = crate::notes_ui::target_title(&note.target);
                                let r = ui.add_enabled(found.is_some(), egui::Button::selectable(false, RichText::new(label).strong()))
                                    .on_disabled_hover_text("Not on this board (the file changed?)");
                                if r.hovered() {
                                    match found {
                                        Some(Resolved::Item(it)) => hover_item = Some(it),
                                        Some(Resolved::Net(n)) => hover_net = Some(n),
                                        Some(Resolved::Board) | None => {}
                                    }
                                }
                                if r.clicked() {
                                    acts.push(Action::GoToTarget(note.target.clone()));
                                }
                                if ui.small_button("Edit").clicked() {
                                    acts.push(Action::EditNote(note.id));
                                }
                            });
                            let first = note.text.lines().next().unwrap_or("");
                            let more = note.text.lines().count() > 1 || first.chars().count() > 80;
                            let short: String = first.chars().take(80).collect();
                            let mut line = if more { format!("{short}…") } else { short };
                            if !note.photos.is_empty() {
                                line.push_str(&match note.photos.len() {
                                    1 => "  · 1 photo".to_string(),
                                    n => format!("  · {n} photos"),
                                });
                            }
                            ui.label(RichText::new(line).small())
                                .on_hover_text(&note.text);
                        }
                    });
            if let Some(e) = &self.notes.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }

            // Inspection history.
            if !self.history.is_empty() {
                egui::CollapsingHeader::new("History").default_open(false).show(ui, |ui| {
                    for h in &self.history {
                        match *h {
                            HistoryItem::Part(p) => {
                                let r = ui.selectable_label(false, format!("Part {}", board.part(p).name));
                                if r.hovered() {
                                    hover_item = Some(Item::Part(p));
                                }
                                if r.clicked() {
                                    acts.push(Action::SelectPart { part: p, add: false });
                                    acts.push(Action::ViewPart(p));
                                }
                            }
                            HistoryItem::Net(n) => {
                                let r = ui.selectable_label(false, format!("Net {}", board.net(n).name));
                                if r.hovered() {
                                    hover_net = Some(n);
                                }
                                if r.clicked() {
                                    acts.push(Action::NavMark);
                                    acts.push(Action::SelectNet(n));
                                }
                            }
                        }
                    }
                });
            }
        });
        self.hover_panel = hover_item;
        self.hover_panel_net = hover_net;
        self.actions.extend(acts);
    }

    // ----------------------------------------------------------------- windows
}
