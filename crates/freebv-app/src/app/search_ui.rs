//! The search and multi-search windows.

use super::*;

impl FreeBv {
    pub(super) fn search_window(&mut self, ctx: &egui::Context) {
        self.hover_search = None;
        if !self.search.open {
            return;
        }
        let Some(scene) = &self.scene else {
            self.search.open = false;
            return;
        };
        let board = &scene.board;
        let mut open = true;
        let mut acts = Vec::new();
        let mut preview: Option<Hit> = None;
        let st = &mut self.search;
        // Up, Down and Enter belong to the search only while one of its
        // boxes has the keyboard: taken here so nothing else sees them.
        // (Esc is handled in `escape`.)
        let focused = ctx.memory(|m| m.focused());
        let typing_in = (0..st.columns).find(|&c| focused == Some(query_id(c)));
        let (up, down, enter) = match typing_in {
            Some(c) => {
                if st.active != c {
                    st.active = c;
                    st.cursor = 0;
                }
                ctx.input_mut(|i| {
                    (
                        i.consume_key(Modifiers::NONE, Key::ArrowUp),
                        i.consume_key(Modifiers::NONE, Key::ArrowDown),
                        i.consume_key(Modifiers::NONE, Key::Enter),
                    )
                })
            }
            None => (false, false, false),
        };
        // Top left of the board, away from where a result is zoomed to.
        let at = self.main_vp.0.left_top() + Vec2::new(12.0, 12.0);
        egui::Window::new("Find part, net or pin")
            .id(egui::Id::unique(frame::SEARCH_WINDOW))
            .open(&mut open)
            .default_pos(at)
            .default_width(400.0)
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.columns(st.columns, |cols| {
                    for (c, ui) in cols.iter_mut().enumerate() {
                        let edit = egui::TextEdit::singleline(&mut st.queries[c])
                            .id(query_id(c))
                            .hint_text("R12, PP3V3, U4.37 …")
                            .font(egui::TextStyle::Heading)
                            .desired_width(f32::INFINITY);
                        let r = ui.add(edit);
                        if c == 0 && st.focus {
                            r.request_focus();
                            st.focus = false;
                        }
                        if r.has_focus() && st.active != c {
                            st.active = c;
                            st.cursor = 0;
                        }
                        if r.changed() {
                            st.cursor = 0;
                        }
                        let key = (st.queries[c].clone(), st.mode, st.parts, st.nets);
                        if st.cache[c].as_ref().is_none_or(|(k, _, _)| *k != key) {
                            let hits = search::search(
                                board,
                                &st.queries[c],
                                st.mode,
                                st.parts,
                                st.nets,
                                SEARCH_LIMIT + 1,
                            );
                            let near = if hits.is_empty() {
                                search::did_you_mean(board, &st.queries[c], st.parts, st.nets, 5)
                            } else {
                                Vec::new()
                            };
                            st.cache[c] = Some((key, hits, near));
                        }
                        let (mut hits, near) = st.cache[c]
                            .as_ref()
                            .map(|(_, h, n)| (h.clone(), n.clone()))
                            .unwrap_or_default();
                        // One more than shown was asked for, to tell
                        // "exactly the limit" from "more than that".
                        let more = hits.len() > SEARCH_LIMIT;
                        hits.truncate(SEARCH_LIMIT);
                        if st.active == c && !hits.is_empty() {
                            if down {
                                st.cursor = (st.cursor + 1).min(hits.len() - 1);
                            }
                            if up {
                                st.cursor = st.cursor.saturating_sub(1);
                            }
                            let cur = hits[st.cursor.min(hits.len() - 1)];
                            preview = Some(cur);
                            if enter {
                                pick(cur, &mut acts);
                                r.request_focus();
                            }
                        }
                        if !st.queries[c].trim().is_empty() {
                            ui.label(RichText::new(match_count(hits.len(), more)).small().weak());
                        }
                        if !near.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Did you mean").small());
                                for h in &near {
                                    if ui.small_button(h.name(board)).clicked() {
                                        st.queries[c] = h.name(board);
                                        st.cursor = 0;
                                        pick(*h, &mut acts);
                                    }
                                }
                            });
                        }
                        let mut hovered = None;
                        egui::ScrollArea::vertical()
                            .id_salt(("results", c))
                            .max_height(360.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (i, h) in hits.iter().enumerate() {
                                    let current = st.active == c && st.cursor == i;
                                    let resp = result_row(ui, board, *h, current);
                                    if current && (up || down) {
                                        resp.scroll_to_me(None);
                                    }
                                    if resp.hovered() {
                                        hovered = Some(*h);
                                    }
                                    if resp.clicked() {
                                        st.active = c;
                                        st.cursor = i;
                                        pick(*h, &mut acts);
                                    }
                                }
                            });
                        if hovered.is_some() {
                            preview = hovered;
                        }
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.toggle_value(&mut st.parts, "Parts")
                        .on_hover_text("Search part names (and PART.PIN)");
                    ui.toggle_value(&mut st.nets, "Nets")
                        .on_hover_text("Search net names");
                    egui::ComboBox::from_id_salt("match-mode")
                        .selected_text(st.mode.label())
                        .show_ui(ui, |ui| {
                            for m in MatchMode::ALL {
                                ui.selectable_value(&mut st.mode, m, m.label());
                            }
                        });
                    ui.toggle_value(&mut self.settings.search_zoom, "Zoom to result")
                        .on_hover_text("Off: centre on the result without zooming");
                    ui.add(
                        egui::DragValue::new(&mut st.columns)
                            .range(1..=3)
                            .prefix("Columns: "),
                    )
                    .on_hover_text("Search up to three names side by side");
                });
                ui.label(
                    RichText::new("Up / Down to choose · Enter jumps · Esc closes")
                        .small()
                        .weak(),
                );
            });
        st.open = open;
        self.hover_search = preview.filter(|_| open);
        self.actions.extend(acts);

        fn pick(h: Hit, acts: &mut Vec<Action>) {
            match h {
                Hit::Part(p) => {
                    acts.push(Action::SelectPart {
                        part: p,
                        add: false,
                    });
                    acts.push(Action::ZoomPart(p));
                }
                Hit::Net(n) => {
                    acts.push(Action::SelectNet(n));
                    acts.push(Action::ZoomNet(n));
                }
                Hit::Pin(p) => {
                    acts.push(Action::SelectPin(p));
                    acts.push(Action::ZoomPin(p));
                }
            }
        }
    }

    pub(super) fn multisearch_window(&mut self, ctx: &egui::Context) {
        if !self.multi.open {
            return;
        }
        let Some(scene) = &self.scene else {
            self.multi.open = false;
            return;
        };
        let board = &scene.board;
        let mut open = true;
        let mut acts = Vec::new();
        let mut new_extra = None;
        let m = &mut self.multi;
        egui::Window::new("Multisearch")
            .id(egui::Id::unique(frame::MULTISEARCH_WINDOW))
            .open(&mut open)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.label("Part names, separated by spaces or commas:");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut m.text)
                        .hint_text("U1 C12 R7")
                        .desired_width(f32::INFINITY),
                );
                if m.focus {
                    r.request_focus();
                    m.focus = false;
                }
                ui.checkbox(&mut m.include_ground, "Include ground nets");
                let (parts, missing) = search::parse_part_list(board, &m.text);
                if r.changed() {
                    new_extra = Some(parts.clone());
                }
                if !missing.is_empty() {
                    ui.colored_label(
                        crate::theme::Theme::of(ui).danger,
                        format!("Not found: {}", missing.join(", ")),
                    );
                }
                ui.separator();
                if parts.len() < 2 {
                    ui.label(
                        RichText::new("Enter two or more parts to list the nets they share.")
                            .italics(),
                    );
                    return;
                }
                let shared = search::shared_nets(board, &parts, m.include_ground);
                ui.label(format!("{} shared nets", shared.len()));
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (net, count) in shared {
                            let txt =
                                format!("{}  ({count} of {})", board.net(net).name, parts.len());
                            if ui.selectable_label(false, txt).clicked() {
                                acts.push(Action::NavMark);
                                acts.push(Action::SelectNet(net));
                            }
                        }
                    });
            });
        m.open = open;
        if let Some(e) = new_extra {
            self.extra_parts = e;
        }
        if !open {
            self.extra_parts.clear();
        }
        self.actions.extend(acts);
    }
}

/// Results shown per search column.
pub(super) const SEARCH_LIMIT: usize = 300;

/// The search box's text edit in column `c`.
pub(super) fn query_id(c: usize) -> egui::Id {
    egui::Id::unique(("search-query", c))
}

/// "12 matches", or "300+ matches" when there were more than shown.
pub(super) fn match_count(n: usize, more: bool) -> String {
    match (n, more) {
        (0, _) => "No matches".to_string(),
        (1, false) => "1 match".to_string(),
        (n, true) => format!("{n}+ matches"),
        (n, false) => format!("{n} matches"),
    }
}

/// One search result: a coloured kind tag, the name, and a detail.
pub(super) fn result_row(
    ui: &mut egui::Ui,
    board: &freebv_core::Board,
    h: Hit,
    current: bool,
) -> egui::Response {
    let theme = crate::theme::Theme::of(ui);
    let (tag, color, name, detail) = match h {
        Hit::Part(p) => {
            let part = board.part(p);
            let mut d = Vec::new();
            if let Some(v) = &part.value {
                d.push(v.clone());
            }
            d.push(format!("{} pins", part.pins.len()));
            if part.side == Side::Bottom {
                d.push("bottom".into());
            }
            ("PART", theme.part, part.name.clone(), d.join(" · "))
        }
        Hit::Net(n) => {
            let net = board.net(n);
            (
                "NET",
                theme.net,
                net.name.clone(),
                format!("{} pins", net.pins.len()),
            )
        }
        Hit::Pin(p) => {
            let net = board.pin_net_name(p).unwrap_or("not connected").to_string();
            ("PIN", theme.pin, h.name(board), net)
        }
    };
    let mut job = egui::text::LayoutJob::default();
    let body = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    job.append(
        tag,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::monospace(small.size),
            color,
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.append(
        &name,
        8.0,
        egui::TextFormat {
            font_id: body,
            color: ui.visuals().strong_text_color(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    job.append(
        &detail,
        10.0,
        egui::TextFormat {
            font_id: small,
            color: ui.visuals().weak_text_color(),
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    ui.add(egui::Button::selectable(current, job).min_size(Vec2::new(ui.available_width(), 0.0)))
}
