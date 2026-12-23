//! The board canvas, the start page, the loading overlay and the minimap.

use super::*;

/// How close (in points) a click must be to a hidden-side pad ring.
const DIVE_MARKER_PX: f32 = 7.0;

impl FreeBv {
    pub(super) fn viewports(&self, rect: ScreenRect) -> Vec<(ScreenRect, Side)> {
        if self.butterfly {
            let mid = rect.center().x;
            vec![
                (
                    ScreenRect::from_min_max(rect.min, Pos2::new(mid - 2.0, rect.max.y)),
                    Side::Top,
                ),
                (
                    ScreenRect::from_min_max(Pos2::new(mid + 2.0, rect.min.y), rect.max),
                    Side::Bottom,
                ),
            ]
        } else {
            vec![(rect, self.cam.side)]
        }
    }

    pub(super) fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let pal = Palette::for_settings(&self.settings);
        let painter = ui.painter_at(rect);
        self.canvas_rect = Some(rect);
        let Some(scene) = &self.scene else {
            painter.rect_filled(rect, 0.0, pal.background);
            self.pointer_board = None;
            self.main_vp = (rect, Side::Top);
            if self.loading.is_some() {
                self.loading_overlay(ui, rect);
            } else {
                self.welcome(ui, rect);
            }
            return;
        };
        let vps = self.viewports(rect);
        self.main_vp = vps[0];
        if self.pending_fit && rect.width() > 10.0 {
            self.cam.fit(scene.bounds, vps[0].0);
            self.pending_fit = false;
        }

        // Which half is under the pointer.
        let hover_pos = response.hover_pos();
        let interact_pos = hover_pos.or(ui.input(|i| i.pointer.interact_pos()));
        let active = interact_pos.and_then(|p| vps.iter().copied().find(|(r, _)| r.contains(p)));
        if response.dragged() || response.hovered() {
            self.active_vp = active.or(self.active_vp);
        }
        let (avp, aside) = active.unwrap_or(vps[0]);

        // Mouse navigation.
        if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Secondary)
        {
            self.cam.pan_pixels(aside, avp, response.drag_delta());
        }
        if let Some(p) = hover_pos {
            // A trackpad pans and a pinch zooms at the pointer; a mouse
            // wheel zooms (Settings > Navigation > Scroll gesture).
            let line_px = ui.ctx().options(|o| o.input_options.line_scroll_speed);
            let gesture = self.settings.scroll_gesture;
            let sc = ui.input(|i| scroll_input(i, line_px, gesture, |m| !m.shift));
            if sc.pan != Vec2::ZERO {
                self.cam.pan_pixels(aside, avp, sc.pan);
            }
            let mut factor = sc.pinch as f64;
            if sc.zoom != 0.0 {
                factor *= self.settings.zoom_step.powf(sc.zoom as f64 / 50.0);
            }
            if (factor - 1.0).abs() > 1e-6 {
                self.cam.zoom_at(factor, aside, avp, p);
            }
        }
        if response.middle_clicked() {
            self.actions.push(Action::FlipSide(hover_pos));
        }

        // Hit test.
        let xf_active = Xf::new(self.cam, aside, avp);
        // In the gap between the butterfly halves the pointer is over
        // neither side: nothing to hit there.
        let board_pt = hover_pos
            .filter(|_| active.is_some())
            .map(|p| xf_active.to_board(p));
        self.pointer_board = board_pt;
        let hit = board_pt.and_then(|bp| {
            let slack = 3.0 / self.cam.scale;
            let accept_part = |id: PartId| self.part_active(scene, id);
            scene
                .pin_at(bp, aside, slack, |pin| {
                    accept_part(scene.board.pin(pin).part)
                })
                .map(Item::Pin)
                .or_else(|| scene.nail_at(bp, aside, slack).map(Item::Nail))
                .or_else(|| {
                    self.settings
                        .layers
                        .vias
                        .then(|| {
                            scene
                                .via_at(bp, aside, slack, self.settings.layers.buried_vias())
                                .map(Item::Via)
                        })
                        .flatten()
                })
                .or_else(|| scene.part_at(bp, aside, accept_part).map(Item::Part))
        });
        // The ring on a pad of the selected net on the hidden side (drawn
        // with the net lines) can be clicked to flip there.
        let dive = hover_pos
            .filter(|_| active.is_some() && vps.len() == 1 && self.settings.layers.net_web)
            .and_then(|p| {
                let net = self.sel.net?;
                if scene.ground[net.index()] || scene.nc[net.index()] {
                    return None;
                }
                let b = &scene.board;
                b.net(net)
                    .pins
                    .iter()
                    .copied()
                    .filter(|&pin| {
                        let pn = b.pin(pin);
                        !pn.side.visible_from(aside) && self.part_active(scene, pn.part)
                    })
                    .map(|pin| (pin, xf_active.to_screen(b.pin(pin).position)))
                    .filter(|(_, at)| at.distance(p) <= DIVE_MARKER_PX)
                    .min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)))
            });
        let hit = if dive.is_some() { None } else { hit };
        self.hover_board = hit;
        let response = match dive {
            Some((pin, _)) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                let pn = scene.board.pin(pin);
                let side = if aside == Side::Top { "bottom" } else { "top" };
                response.on_hover_text(format!(
                    "{}.{} is on the {side}: click to flip there",
                    scene.board.part(pn.part).name,
                    pn.number
                ))
            }
            None => response,
        };

        // Alt+click (Option-click) on a part or pin searches the
        // schematic for it.
        let alt_search = response.clicked()
            && self.settings.schematic.option_click_search
            && ui.input(|i| i.modifiers.alt);
        let alt_query = hit
            .filter(|_| alt_search)
            .and_then(|h| schematic_query(scene, h));
        if let (true, Some((pin, at))) = (response.clicked(), dive) {
            self.actions.push(Action::DiveTo(pin, at));
        } else if let Some(a) = alt_query {
            self.actions.push(a);
        } else if response.clicked() {
            let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            // With muted ground on, a click on ground never selects the
            // ground net: a ground pin selects its part instead, and ground
            // test points and vias do nothing.
            //
            // With NC pins muted, a click on a not connected pin (or an NC
            // test point or via) does nothing: there is no net to show.
            let nc = |net: Option<NetId>| self.settings.muted_nc && scene.is_nc(net);
            let muted = |net: Option<NetId>| {
                (self.settings.muted_ground && scene.is_ground(net)) || nc(net)
            };
            match hit {
                Some(Item::Pin(pin)) => {
                    let p = scene.board.pin(pin);
                    if nc(p.net) {
                        // Unclickable.
                    } else if muted(p.net) || add {
                        // Ctrl/Shift+click adds (or removes) the pin's
                        // part, as on the part itself.
                        self.actions.push(Action::SelectPart { part: p.part, add });
                    } else {
                        self.actions.push(Action::SelectPin(pin));
                    }
                }
                Some(Item::Part(part)) => self.actions.push(Action::SelectPart { part, add }),
                Some(Item::Nail(n)) => {
                    if let Some(net) = scene.board.nails[n].net.filter(|&n| !muted(Some(n))) {
                        self.actions.push(Action::SelectNet(net));
                    }
                }
                Some(Item::Via(v)) => {
                    if let Some(net) = scene.board.vias[v].net.filter(|&n| !muted(Some(n))) {
                        self.actions.push(Action::SelectNet(net));
                    }
                }
                None => {
                    if !add {
                        self.actions.push(Action::ClearSelection);
                    }
                }
            }
        }
        // Right click always opens the menu, for what is under it.
        if response.secondary_clicked() {
            self.context_target = hit;
        }

        // Draw each side.
        let (search_item, search_net) = match self.hover_search {
            Some(Hit::Part(p)) => (Some(Item::Part(p)), None),
            Some(Hit::Pin(p)) => (Some(Item::Pin(p)), None),
            Some(Hit::Net(n)) => (None, Some(n)),
            None => (None, None),
        };
        let hover = self.hover_panel.or(search_item).or(hit);
        let hl = Highlight {
            net: self.sel.net,
            pin: self.sel.pin,
            parts: &self.sel.parts,
            extra_parts: &self.extra_parts,
            hover,
            hover_net: self.hover_panel_net.or(search_net),
            trace: self.trace.as_ref(),
            notes: Some(&self.notes.marks),
            readings: Some(&self.notes.readings),
            butterfly: self.butterfly,
        };
        let now = ui.input(|i| i.time);
        let draw_start = std::time::Instant::now();
        let overlay = self.overlays.build(scene, &pal);
        for &(vp, side) in &vps {
            let xf = Xf::new(self.cam, side, vp);
            let photo = self.photos[if side == Side::Bottom { 1 } else { 0 }].as_ref();
            render::draw_board(&painter, &xf, scene, &self.settings, &hl, &pal, photo);
            let p = painter.with_clip_rect(vp);
            if let Some(o) = &overlay {
                o.paint(&p, &xf, side);
            }
            // Each half of the butterfly view says which side it is.
            if self.settings.layers.side_label || self.butterfly {
                render::side_label(&p, &xf, &pal);
            }
            if let Some((c, r, t0)) = self.zoom_ring {
                let t = ((now - t0) / ZOOM_RING_SECONDS) as f32;
                if t <= 1.0 {
                    render::zoom_ring(&p, xf.to_screen(c), xf.px(r), t, &pal);
                }
            }
            if self.butterfly && self.settings.layers.ghost_cursor && side != aside {
                if let Some(bp) = board_pt {
                    render::ghost_cursor(&p, xf.to_screen(bp), &pal);
                }
            }
        }
        self.last_board_draw = draw_start.elapsed();
        if let Some((_, _, t0)) = self.zoom_ring {
            if now - t0 > ZOOM_RING_SECONDS {
                self.zoom_ring = None;
            }
        }
        if let (true, true, Some(net), [(tv, _), (bv, _)]) = (
            self.butterfly,
            self.settings.trace.butterfly_links,
            self.sel.net,
            vps.as_slice(),
        ) {
            if !scene.ground[net.index()] && !scene.nc[net.index()] {
                let xt = Xf::new(self.cam, Side::Top, *tv);
                let xb = Xf::new(self.cam, Side::Bottom, *bv);
                let base = self.settings.trace.line_width;
                // One quiet link for the net, and a clear one from the pad
                // under the pointer to the closest pad on the other side.
                let net_link = crate::tracing::butterfly_link(&scene.board, net);
                let pad_link = match hover {
                    Some(Item::Pin(pin)) if scene.board.pin(pin).net == Some(net) => {
                        crate::tracing::butterfly_pad_link(&scene.board, pin)
                    }
                    _ => None,
                };
                let links = [
                    net_link.filter(|l| Some(*l) != pad_link).map(|l| {
                        (
                            l,
                            (base * 0.8).clamp(0.5, 4.0),
                            pal.net_web.gamma_multiply(0.55),
                        )
                    }),
                    pad_link.map(|l| (l, base.clamp(0.5, 6.0), pal.net_web)),
                ];
                for ((a, b), width, color) in links.into_iter().flatten() {
                    let (a, b) = (xt.to_screen(a), xb.to_screen(b));
                    // Each end stays in its own half; the dash pattern is
                    // anchored at `a` so it runs on across the divider.
                    let pieces = crate::netlines::butterfly_link_pieces(a, b, *tv, *bv);
                    if pieces.is_empty() {
                        continue;
                    }
                    if self.settings.trace.dashed {
                        let style = crate::netlines::DashStyle::for_width(width, false);
                        for half in [*tv, *bv] {
                            let mut batch = crate::netlines::DashBatch::new();
                            batch.segment(a, b, color, &style, half);
                            batch.paint(&painter.with_clip_rect(half));
                        }
                    } else {
                        for (pa, pb) in pieces {
                            painter.line_segment([pa, pb], egui::Stroke::new(width, color));
                        }
                    }
                }
            }
        }
        if self.butterfly {
            let mid = rect.center().x;
            painter.line_segment(
                [Pos2::new(mid, rect.min.y), Pos2::new(mid, rect.max.y)],
                egui::Stroke::new(2.0, pal.part_outline),
            );
        }

        // Tooltip after the configured delay.
        let delay = self.settings.tooltip_delay as f64;
        match (hit, self.hover_since) {
            (Some(h), Some((prev, _))) if prev == h => {}
            (Some(h), _) => self.hover_since = Some((h, now)),
            (None, _) => self.hover_since = None,
        }
        let show_tip =
            self.hover_since.is_some_and(|(_, t)| now - t >= delay) && !response.dragged();
        if let (Some(h), false) = (hit, show_tip) {
            let _ = h;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(delay.max(0.05)));
        }
        let mut response = response;
        if show_tip {
            if let Some(h) = hit {
                response =
                    response.on_hover_ui_at_pointer(|ui| item_tooltip(ui, scene, h, &self.notes));
            }
        }

        // Context menu.
        let target = self.context_target;
        let mut acts = Vec::new();
        let has_sch = self.sch.is_open();
        let alt_hint = self
            .settings
            .schematic
            .option_click_search
            .then(crate::keys::alt_click);
        response.context_menu(|ui| {
            context_menu(ui, scene, target, has_sch, alt_hint, &mut acts);
        });
        self.actions.extend(acts);

        if self.settings.layers.legend {
            // Bottom left, or top left when the minimap is down there.
            let minimap_left = self.settings.show_minimap
                && self.settings.minimap_place == MinimapPlace::BottomLeft;
            let p = painter.with_clip_rect(rect);
            let (at, anchor) = if minimap_left {
                let label = if self.settings.layers.side_label || self.butterfly {
                    34.0
                } else {
                    0.0
                };
                (
                    rect.left_top() + Vec2::new(8.0, 8.0 + label),
                    egui::Align2::LEFT_TOP,
                )
            } else {
                (
                    rect.left_bottom() + Vec2::new(8.0, -8.0),
                    egui::Align2::LEFT_BOTTOM,
                )
            };
            render::pin_legend(&p, at, anchor, &self.settings, &pal);
        }
        if self.settings.show_minimap {
            self.minimap(ui, rect, &pal);
        }
        if self.loading.is_some() {
            self.loading_overlay(ui, rect);
        }
    }

    /// A card over the canvas while a board loads.
    pub(super) fn loading_overlay(&self, ui: &mut egui::Ui, rect: ScreenRect) {
        let Some((path, _)) = &self.loading else {
            return;
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let card = ScreenRect::from_center_size(rect.center(), Vec2::new(320.0, 64.0));
        let v = ui.visuals();
        ui.painter()
            .rect_filled(card, 8.0, v.window_fill.gamma_multiply(0.96));
        ui.painter()
            .rect_stroke(card, 8.0, v.window_stroke, egui::StrokeKind::Inside);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(card.shrink(14.0))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.add(egui::Spinner::new().size(24.0));
        child.vertical(|ui| {
            ui.label(RichText::new(format!("Opening {name}")).strong());
            ui.label(
                RichText::new("Reading parts, pins and nets…")
                    .small()
                    .weak(),
            );
        });
    }

    /// The start page: open a board, pick a recent one, or drop a file.
    pub(super) fn welcome(&mut self, ui: &mut egui::Ui, rect: ScreenRect) {
        let theme = crate::theme::Theme::of(ui);
        let width = 460.0_f32.min(rect.width() - 32.0);
        let recent: Vec<PathBuf> = self.recent.iter().take(8).cloned().collect();
        let height = 230.0 + recent.len() as f32 * 42.0;
        let top = (rect.center().y - height / 2.0).max(rect.top() + 24.0);
        let area = ScreenRect::from_min_size(
            Pos2::new(rect.center().x - width / 2.0, top),
            Vec2::new(width, height),
        );
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("FreeBV")
                    .size(30.0)
                    .strong()
                    .color(theme.accent),
            );
            ui.label(RichText::new(env!("CARGO_PKG_VERSION")).small().weak());
        });
        ui.label(RichText::new("Open boardview viewer for board repair").weak());
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let open = egui::Button::new(RichText::new("Open…").size(15.0).strong())
                .min_size(Vec2::new(150.0, 32.0))
                .fill(ui.visuals().selection.bg_fill);
            if ui.add(open).clicked() {
                self.actions.push(Action::OpenDialog);
            }
            if ui
                .add(egui::Button::new("Library…").min_size(Vec2::new(0.0, 32.0)))
                .on_hover_text("Find a board in your folders by name or board code")
                .clicked()
            {
                self.actions.push(Action::ShowLibrary);
            }
            ui.label(
                RichText::new(format!(
                    "{}  ·  or drop a file anywhere",
                    self.settings.keys.first_text(ui.ctx(), Command::Open)
                ))
                .weak(),
            );
        });
        ui.add_space(16.0);
        if !recent.is_empty() {
            ui.label(RichText::new("Recent files").strong());
            ui.add_space(2.0);
            for (i, p) in recent.iter().enumerate() {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dir = p.parent().map(crate::paths::display).unwrap_or_default();
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    &name,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(14.0),
                        color: ui.visuals().strong_text_color(),
                        ..Default::default()
                    },
                );
                job.append(
                    &format!("\n{dir}"),
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::proportional(11.0),
                        color: ui.visuals().weak_text_color(),
                        ..Default::default()
                    },
                );
                // Name and folder, one line each; a long folder ends in "…".
                job.wrap = egui::text::TextWrapping {
                    max_rows: 2,
                    break_anywhere: true,
                    ..egui::text::TextWrapping::truncate_at_width(width - 20.0)
                };
                let r = ui
                    .add(
                        egui::Button::new(job)
                            .frame_when_inactive(false)
                            .min_size(Vec2::new(width, 36.0)),
                    )
                    .on_hover_text(crate::paths::display(p));
                if r.clicked() {
                    self.actions.push(Action::Open(p.clone()));
                }
                r.context_menu(|ui| {
                    if ui.button("Remove from Recents").clicked() {
                        self.actions.push(Action::RemoveRecent(p.clone()));
                    }
                    if ui.button(crate::paths::reveal_label()).clicked() {
                        self.actions.push(Action::RevealInFolder(p.clone()));
                    }
                });
                let _ = i;
            }
            ui.add_space(12.0);
        }
        let formats: Vec<&str> = freebv_formats::Registry::builtin()
            .handlers()
            .map(|h| h.name())
            .collect();
        ui.label(
            RichText::new(format!(
                "Reads {}, and PDFs (schematics, layouts) on their own or beside the board.",
                formats.join(", ")
            ))
            .small()
            .weak(),
        );
        if crate::winsys::on_wayland(self.window_system) {
            ui.label(
                RichText::new(
                    "Dropping files onto the window doesn't work on Wayland yet. \
                     Settings > Advanced > Files can switch FreeBV to X11, where it does.",
                )
                .small()
                .weak(),
            );
        }
        ui.label(
            RichText::new("Press F1 for keyboard shortcuts.")
                .small()
                .weak(),
        );
    }

    pub(super) fn minimap(&mut self, ui: &mut egui::Ui, canvas: ScreenRect, pal: &Palette) {
        let Some(scene) = &self.scene else { return };
        let place = self.settings.minimap_place;
        let size = Vec2::new(200.0, 140.0);
        let mut collapsed = self.settings.minimap_collapsed;
        let mut jump = None;
        let mut draw = |ui: &mut egui::Ui, rect: ScreenRect| {
            let resp = ui.allocate_rect(rect, Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 4.0, pal.background.gamma_multiply(0.92));
            painter.rect_stroke(
                rect,
                4.0,
                egui::Stroke::new(1.0, pal.part_outline),
                egui::StrokeKind::Inside,
            );
            let mut cam = Camera {
                side: self.cam.side,
                mirror: self.cam.mirror,
                rotation: self.cam.rotation,
                ..Camera::default()
            };
            let side = if self.butterfly {
                Side::Top
            } else {
                self.cam.side
            };
            cam.side = side;
            let inner = rect.shrink(6.0);
            cam.fit(scene.bounds, inner);
            let xf = Xf::new(cam, side, inner);
            for path in &scene.board.outline {
                let pts: Vec<Pos2> = path.iter().map(|p| xf.to_screen(*p)).collect();
                if pts.len() >= 2 {
                    painter.add(egui::Shape::line(
                        pts,
                        egui::Stroke::new(1.0, pal.board_outline),
                    ));
                }
            }
            for (i, info) in scene.parts.iter().enumerate() {
                let part = &scene.board.parts[i];
                if !part.side.visible_from(side) {
                    continue;
                }
                let a = xf.to_screen(info.bounds.min);
                let b = xf.to_screen(info.bounds.max);
                let r = ScreenRect::from_two_pos(a, b);
                let id = PartId(i as u32);
                let color = if self.sel.parts.contains(&id) {
                    pal.part_selected
                } else if Some(Item::Part(id)) == self.hover_board
                    || Some(Item::Part(id)) == self.hover_panel
                {
                    pal.pin_hover
                } else {
                    pal.part_outline.gamma_multiply(0.35)
                };
                painter.rect_filled(r, 0.0, color);
            }
            if let Some(net) = self.sel.net {
                for &p in &scene.board.net(net).pins {
                    painter.circle_filled(
                        xf.to_screen(scene.board.pin(p).position),
                        1.5,
                        pal.pin_selected,
                    );
                }
            }
            if let Some(Item::Pin(p)) = self.hover_board.or(self.hover_panel) {
                painter.circle_stroke(
                    xf.to_screen(scene.board.pin(p).position),
                    3.0,
                    egui::Stroke::new(1.5, pal.pin_hover),
                );
            }
            // Current view rectangle.
            let main = Xf::new(self.cam, side, self.main_vp.0);
            let vis = main.visible_board_rect();
            let vr = ScreenRect::from_two_pos(xf.to_screen(vis.min), xf.to_screen(vis.max));
            painter.rect_stroke(
                vr,
                0.0,
                egui::Stroke::new(1.5, pal.part_selected),
                egui::StrokeKind::Middle,
            );
            if let Some(p) = resp.interact_pointer_pos() {
                if resp.clicked() || resp.dragged() {
                    jump = Some(xf.to_board(p));
                }
            }
        };
        if place == MinimapPlace::Floating {
            egui::Window::new("Minimap")
                .default_size(size)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    draw(ui, rect);
                });
        } else {
            let margin = 8.0;
            // Collapsed, it is a small chip in the same corner.
            let full = if collapsed {
                Vec2::new(76.0, 22.0)
            } else {
                size
            };
            let top_gap = if self.settings.layers.side_label || self.butterfly {
                34.0
            } else {
                0.0
            };
            let min = match place {
                MinimapPlace::TopLeft => canvas.left_top() + Vec2::new(margin, margin + top_gap),
                MinimapPlace::TopRight => {
                    Pos2::new(canvas.right() - full.x - margin, canvas.top() + margin)
                }
                MinimapPlace::BottomLeft => {
                    Pos2::new(canvas.left() + margin, canvas.bottom() - full.y - margin)
                }
                _ => Pos2::new(
                    canvas.right() - full.x - margin,
                    canvas.bottom() - full.y - margin,
                ),
            };
            let area = ScreenRect::from_min_size(min, full);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
            if collapsed {
                let chip = egui::Button::new(RichText::new("Minimap").small())
                    .min_size(full)
                    .fill(pal.background.gamma_multiply(0.92))
                    .stroke(egui::Stroke::new(1.0, pal.part_outline));
                if child
                    .put(area, chip)
                    .on_hover_text("Show minimap")
                    .clicked()
                {
                    collapsed = false;
                }
            } else {
                draw(&mut child, area);
                // A small collapse control in the frame's corner.
                let b = ScreenRect::from_min_size(
                    Pos2::new(area.right() - 20.0, area.top() + 2.0),
                    Vec2::splat(18.0),
                );
                let r = child
                    .interact(b, child.scope_id().with("minimap-hide"), Sense::click())
                    .on_hover_text("Hide minimap");
                let fg = if r.hovered() {
                    (child.painter()).rect_filled(b, 4.0, pal.part_outline.gamma_multiply(0.35));
                    pal.text
                } else {
                    pal.part_outline
                };
                let c = b.center();
                child.painter().line_segment(
                    [c - Vec2::new(4.5, 0.0), c + Vec2::new(4.5, 0.0)],
                    egui::Stroke::new(1.5, fg),
                );
                if r.clicked() {
                    collapsed = true;
                }
            }
        }
        self.settings.minimap_collapsed = collapsed;
        if let Some(p) = jump {
            self.actions.push(Action::JumpTo(p));
        }
    }

    // -------------------------------------------------------------- info panel
}
