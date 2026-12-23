//! Drawing the AI help panel.

use egui::{RichText, ScrollArea, TextEdit};
use freebv_ai::anthropic::ApiKey;
use freebv_ai::MODELS;

use super::links::{self, Names};
use super::server;
use super::setup::{self, KeySource};
use super::{AiHelp, Entry};
use crate::app::Action;
use crate::ext::PanelCtx;
use crate::theme::Theme;

const KEYS_URL: &str = "https://console.anthropic.com/settings/keys";
const TERMS_URL: &str = "https://www.anthropic.com/legal/commercial-terms";

/// Past this many tokens in one chat, suggest starting a new one.
const LONG_CHAT_TOKENS: u64 = 150_000;

impl AiHelp {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, cx: &mut PanelCtx<'_>) {
        ui.set_min_width(340.0);
        if !self.config.enabled {
            self.intro(ui);
            return;
        }
        if self.uses_server() {
            let a = self.config.server.clone();
            let idle = !self.remote.busy() && self.remote.error.is_none();
            if self.remote.status_of(&a).is_none() && idle {
                self.remote.load(ctx, &a, false);
            }
        }
        self.header(ui);
        let has_key = self.ready();
        if self.show_settings || !has_key {
            ui.group(|ui| self.settings(ui));
        }
        ui.separator();
        let names = std::mem::take(&mut self.names);
        let height = (ui.available_height() - self.input_height).max(140.0);
        self.transcript_ui(ui, height, &names, cx);
        let top = ui.cursor().min.y;
        ui.separator();
        self.walk_card(ui, cx, &names);
        self.input_ui(ui, ctx, has_key);
        self.usage_line(ui);
        self.input_height = ui.cursor().min.y - top + ui.spacing().item_spacing.y;
        self.names = names;
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let current = self.model();
            let mut picked = None;
            egui::ComboBox::from_id_salt("ai-model")
                .selected_text(current.label)
                .show_ui(ui, |ui| {
                    let offered: Option<Vec<String>> = (self.remote)
                        .status_of(&self.config.server)
                        .map(|s| s.models.iter().map(|m| m.id.clone()).collect());
                    for m in &MODELS {
                        if offered
                            .as_ref()
                            .is_some_and(|o| !o.iter().any(|id| id == m.id))
                        {
                            continue;
                        }
                        let [i, o, ..] = m.price;
                        let text = format!("{}\n{}", m.label, m.purpose);
                        let r = ui.selectable_label(std::ptr::eq(m, current), text);
                        let r = r.on_hover_text(format!(
                            "List price ${i} per million tokens in, ${o} out"
                        ));
                        if r.clicked() {
                            picked = Some(m);
                        }
                    }
                })
                .response
                .on_hover_text(current.purpose);
            if let Some(m) = picked.filter(|m| !std::ptr::eq(*m, current)) {
                self.config.model = m.id.to_owned();
                self.save_config();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.show_settings, "Settings");
                let busy_or_empty = self.transcript.is_empty() && self.walk.is_none();
                if ui
                    .add_enabled(!busy_or_empty, egui::Button::new("New chat"))
                    .on_hover_text("Forget this conversation and clear the marks")
                    .clicked()
                {
                    self.new_chat();
                }
                let marked = !self.marks.borrow().list.is_empty();
                if marked
                    && ui
                        .button("Clear marks")
                        .on_hover_text("Remove what Claude drew on the board")
                        .clicked()
                {
                    self.marks.borrow_mut().list.clear();
                }
            });
        });
    }

    fn usage_line(&self, ui: &mut egui::Ui) {
        if self.uses_server() {
            if let Some((allowance, bonus)) = self.remote.left() {
                ui.label(
                    RichText::new(format!(
                        "Server credits: {} left this month, {} bonus",
                        server::credits(allowance as i64),
                        server::credits(bonus)
                    ))
                    .small()
                    .weak(),
                );
            }
            return;
        }
        let u = self.conv.usage;
        if u == Default::default() {
            return;
        }
        let tokens = u.input + u.output + u.cache_read + u.cache_write;
        ui.label(
            RichText::new(format!(
                "{:.1}k tokens this chat, about ${:.3} (estimate at list price)",
                tokens as f64 / 1000.0,
                self.model().cost(&u)
            ))
            .small()
            .weak(),
        );
        if tokens > LONG_CHAT_TOKENS {
            ui.label(
                RichText::new(
                    "This chat is long: every question resends it. Start a new chat for a \
                     new topic to save cost.",
                )
                .small()
                .color(Theme::of(ui).accent),
            );
        }
    }

    /// Shown while AI help is off.
    fn intro(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Ask Claude about this board").strong());
        ui.add_space(4.0);
        ui.label(
            "AI help uses Claude, an AI model made by Anthropic, with your own Anthropic \
             API key (billed to your Anthropic account), or paid for by a FreeBV server \
             you belong to, if it shares AI help with its members.",
        );
        ui.add_space(4.0);
        ui.label(
            "When you ask a question, it is sent to Anthropic together with the board \
             details Claude looks up (part and net names, values and connections) and \
             any photos you add. \
             With a server, it goes through that server. Nothing is sent while AI help \
             is off. Answers can be wrong: check before \
             you act on them.",
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to("Get an API key", KEYS_URL);
            ui.label("\u{00b7}");
            ui.hyperlink_to("Anthropic terms", TERMS_URL);
        });
        ui.add_space(8.0);
        if ui.button("Turn on AI help").clicked() {
            self.config.enabled = true;
            self.save_config();
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        self.source_ui(ui);
        if self.uses_server() {
            self.server_ui(ui);
        } else {
            self.key_ui(ui);
        }
        self.notes_ui(ui);
        ui.add_space(4.0);
        if ui.button("Turn off AI help").clicked() {
            self.new_chat();
            self.config.enabled = false;
            self.show_settings = false;
            self.save_config();
        }
    }

    /// Whether Claude may search the notes on the user's servers.
    fn notes_ui(&mut self, ui: &mut egui::Ui) {
        if self.remote.servers.is_empty() {
            return;
        }
        ui.add_space(4.0);
        let r = ui
            .checkbox(
                &mut self.config.community_notes,
                "Let Claude search community notes",
            )
            .on_hover_text(
                "Claude can look for notes that other people published on the servers you \
                 are signed in to. Its search words and the fingerprint of the open board \
                 file go to those servers, and the notes it finds go to Anthropic. Your own \
                 notes are never searched or sent. Takes effect in the next chat.",
            );
        if r.changed() {
            self.save_config();
        }
    }

    /// Who pays: the user's key or one of their servers.
    fn source_ui(&mut self, ui: &mut egui::Ui) {
        if self.remote.servers.is_empty() && !self.uses_server() {
            self.remote.refresh_list();
            if self.remote.servers.is_empty() {
                return;
            }
        }
        let current = if self.uses_server() {
            (self.remote.servers.iter())
                .find(|s| s.address == self.config.server)
                .map(server_label)
                .unwrap_or_else(|| self.config.server.clone())
        } else {
            "My Anthropic key".to_owned()
        };
        let mut pick: Option<String> = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Paid by").small());
            egui::ComboBox::from_id_salt("ai-source")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(!self.uses_server(), "My Anthropic key")
                        .clicked()
                    {
                        pick = Some(String::new());
                    }
                    for s in &self.remote.servers {
                        let on = s.address == self.config.server;
                        if ui.selectable_label(on, server_label(s)).clicked() {
                            pick = Some(s.address.clone());
                        }
                    }
                });
            if ui
                .small_button("Refresh")
                .on_hover_text("Look for signed-in servers and their credits again")
                .clicked()
            {
                self.remote.refresh_list();
                self.remote.error = None;
                self.remote.status = None;
            }
        });
        if let Some(p) = pick.filter(|p| *p != self.config.server) {
            self.new_chat();
            self.config.server = p;
            self.remote.error = None;
            self.save_config();
            if self.uses_server() {
                let a = self.config.server.clone();
                self.remote.load(ui.ctx(), &a, false);
            }
        }
    }

    /// The chosen server's AI status, credits and notices.
    fn server_ui(&mut self, ui: &mut egui::Ui) {
        let addr = self.config.server.clone();
        let theme = Theme::of(ui);
        if self.remote.busy() {
            ui.spinner();
        }
        if let Some(e) = &self.remote.error {
            ui.label(RichText::new(e).small().color(theme.danger));
        }
        let Some(st) = self.remote.status_of(&addr).cloned() else {
            return;
        };
        if !st.enabled {
            ui.label(RichText::new("This server doesn't share AI help.").small());
            return;
        }
        ui.label(
            RichText::new(format!(
                "Credits: {} of {} left this month, {} bonus. One credit is $0.001 of use.",
                server::credits(st.allowance_left as i64),
                server::credits(st.monthly_allowance as i64),
                server::credits(st.bonus)
            ))
            .small(),
        );
        if st.reward_board + st.reward_note + st.reward_reading_set > 0 {
            ui.label(
                RichText::new(format!(
                    "Earn more when moderators approve what you send in: {} for boards, {} \
                     per note, {} per reading set.",
                    st.reward_board, st.reward_note, st.reward_reading_set
                ))
                .small()
                .weak(),
            );
        }
        if st.stores_conversations {
            ui.label(
                RichText::new("This server keeps the text of AI conversations.")
                    .small()
                    .color(theme.accent),
            );
        }
        if let Some(t) = server::readers_notice(&st.read_by_plugins) {
            ui.label(RichText::new(t).small().color(theme.accent));
        }
        if st.needs_age_confirmation {
            ui.label(RichText::new("AI help on this server is for people 18 or older.").small());
            if ui
                .add_enabled(!self.remote.busy(), egui::Button::new("I am 18 or older"))
                .clicked()
            {
                self.remote.load(ui.ctx(), &addr, true);
            }
        } else if let Some(r) = st.reason.as_deref().filter(|_| !st.available) {
            ui.label(RichText::new(r).small().color(theme.danger));
        }
    }

    fn key_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Anthropic API key").small());

        let state = self.key_state();
        let shown = state.key.as_ref().map(|(k, src)| {
            let place = match src {
                KeySource::Keychain => "saved in the system keychain",
                KeySource::Environment => "from ANTHROPIC_API_KEY",
                KeySource::ThisRun => "kept until FreeBV closes",
            };
            (k.masked(), place, *src)
        });
        let problem = state.problem.clone();
        if let Some((masked, place, src)) = shown {
            ui.horizontal(|ui| {
                ui.monospace(masked);
                ui.label(RichText::new(place).small().weak());
                if src != KeySource::Environment && ui.small_button("Remove").clicked() {
                    let _ = self.store.delete();
                    self.key = Some(setup::load_key(self.store.as_ref()));
                }
            });
        }
        ui.horizontal(|ui| {
            let edit = TextEdit::singleline(&mut self.key_input)
                .password(true)
                .hint_text("sk-ant-...")
                .desired_width(200.0);
            let r = ui.add(edit);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Save key").clicked() || enter) && !self.key_input.trim().is_empty() {
                if let Some(k) = ApiKey::new(&self.key_input) {
                    self.key = Some(setup::save_key(self.store.as_ref(), k));
                }
                self.key_input.clear();
            }
        });
        ui.hyperlink_to(RichText::new("Get an API key").small(), KEYS_URL);
        if let Some(p) = problem {
            ui.label(RichText::new(p).small().color(Theme::of(ui).danger));
        }
    }

    fn transcript_ui(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        names: &Names,
        cx: &mut PanelCtx<'_>,
    ) {
        let th = Theme::of(ui);
        let v = ui.visuals().clone();
        let mut area = ScrollArea::vertical()
            .id_salt("ai-transcript")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        let jumping = self.jump.take();
        if let Some(end) = jumping {
            area = area.vertical_scroll_offset(end);
        }
        let out = area.show(ui, |ui| {
            if self.transcript.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Ask about the open board, for example: \u{201c}What powers \
                         U7100?\u{201d} or \u{201c}This board has no 3.3 V, where do \
                         I start?\u{201d} Names in answers are links: click one to see \
                         it on the board.",
                    )
                    .weak(),
                );
            }
            let mut i = 0;
            while i < self.transcript.len() {
                match &self.transcript[i] {
                    Entry::User(t) => {
                        ui.add_space(6.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            egui::Frame::new()
                                .fill(v.widgets.inactive.weak_bg_fill)
                                .corner_radius(10.0)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_max_width(ui.available_width() * 0.85);
                                    ui.with_layout(
                                        egui::Layout::top_down(egui::Align::Min),
                                        |ui| {
                                            ui.label(t.as_str());
                                        },
                                    );
                                });
                        });
                    }
                    Entry::Photo(_) => {
                        // Photos of one question side by side.
                        let start = i;
                        while matches!(self.transcript.get(i + 1), Some(Entry::Photo(_))) {
                            i += 1;
                        }
                        ui.add_space(6.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            for e in self.transcript[start..=i].iter().rev() {
                                if let Entry::Photo(t) = e {
                                    t.show(ui, 72.0);
                                }
                            }
                        });
                    }
                    Entry::Assistant(t) => answer(ui, t, names, cx, true),
                    Entry::Tool(_) => {
                        // Lookups in a row fold into one line.
                        let start = i;
                        while matches!(self.transcript.get(i + 1), Some(Entry::Tool(_))) {
                            i += 1;
                        }
                        let lines: Vec<&str> = (self.transcript[start..=i].iter())
                            .filter_map(|e| match e {
                                Entry::Tool(t) => Some(t.as_str()),
                                _ => None,
                            })
                            .collect();
                        tool_lines(ui, start, &lines);
                    }
                    Entry::Notice(t) => {
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(t).italics().weak());
                        });
                    }
                    Entry::Error(t) => {
                        egui::Frame::new()
                            .stroke(egui::Stroke::new(1.0, th.danger))
                            .corner_radius(8.0)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(t).color(th.danger));
                            });
                    }
                }
                i += 1;
            }
            if self.busy() {
                // The answer so far, then a sign that more is coming.
                let writing = !self.live.trim().is_empty();
                if writing {
                    answer(ui, &self.live, names, cx, false);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    let what = if self.waiting.is_some() {
                        "Searching community notes\u{2026}"
                    } else if writing {
                        "Claude is writing\u{2026}"
                    } else {
                        "Claude is thinking\u{2026}"
                    };
                    ui.label(RichText::new(what).weak());
                });
            }
        });
        // Scrolled up in a long chat: a way back to the newest message.
        // The end as measured, not a huge number: egui lays the text out at
        // the offset it is given, and far out its height comes to nothing.
        let end = out.content_size.y - out.inner_rect.height();
        let rest = end - out.state.clamped_offset().y;
        if jumping.is_some() && rest > 0.5 {
            // More text came while jumping.
            self.jump = Some(end);
            ui.ctx().request_repaint();
        } else if rest > 40.0 {
            let r = egui::Rect::from_min_size(
                out.inner_rect.right_bottom() - egui::vec2(120.0, 32.0),
                egui::vec2(110.0, 24.0),
            );
            if ui
                .put(r, egui::Button::new("Jump to latest"))
                .on_hover_text("Scroll to the newest message")
                .clicked()
            {
                self.jump = Some(end);
            }
        }
    }

    fn input_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, has_key: bool) {
        let id = egui::Id::unique("ai-help-input");
        // Enter sends, Shift+Enter starts a new line (taken before the
        // text box sees it).
        let focused = ui.memory(|m| m.has_focus(id));
        let send_key =
            focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let edit = TextEdit::multiline(&mut self.input)
            .id(id)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Ask about this board (Enter sends, Shift+Enter: new line)");
        let r = ui.add_enabled(has_key, edit);
        // Just opened (or shown again): ready to type.
        let frame = ctx.cumulative_frame_nr();
        if has_key && frame > self.last_frame + 1 {
            r.request_focus();
        }
        self.last_frame = frame;
        // A picture pasted into the question goes with it.
        if focused {
            let pasted = ui.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::PasteImage(img) => Some(img.clone()),
                    _ => None,
                })
            });
            if let Some(img) = pasted {
                let (room, why) = self.photo_room();
                self.photos.add_image(ctx, img, room, why);
            }
        }
        self.photos.ui(ui);
        ui.horizontal(|ui| {
            if self.busy() {
                if ui.button("Stop").clicked() {
                    self.stop();
                }
            } else {
                let can = has_key && !self.input.trim().is_empty() && !self.photos.loading();
                let b = egui::Button::new(RichText::new("Ask").strong());
                if ui.add_enabled(can, b).clicked() || (send_key && can) {
                    self.ask(ctx);
                }
            }
            let (room, why) = self.photo_room();
            let tip = "Send photos of the board with your question. You can also drop \
                       them here or paste one. Each is resized and stripped of its \
                       location and camera details first.";
            if ui
                .add_enabled(has_key && room > 0, egui::Button::new("Add photo\u{2026}"))
                .on_hover_text(tip)
                .on_disabled_hover_text(why)
                .clicked()
            {
                let picked = rfd::FileDialog::new()
                    .set_title("Photos of the board")
                    .add_filter("Photos", &super::PHOTO_TYPES)
                    .pick_files();
                self.photos
                    .add_files(ctx, &picked.unwrap_or_default(), room, why);
            }
            ui.label(RichText::new("AI answers can be wrong.").small().weak());
        });
    }
}

/// One answer in its bubble; `done` when it is complete and can be copied.
fn answer(ui: &mut egui::Ui, t: &str, names: &Names, cx: &mut PanelCtx<'_>, done: bool) {
    ui.add_space(2.0);
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let accent = Theme::of(ui).accent;
                ui.label(RichText::new("Claude").small().strong().color(accent));
                if !done {
                    return;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Copy")
                        .on_hover_text("Copy this answer")
                        .clicked()
                    {
                        cx.actions.push(Action::Copy(t.to_owned()));
                    }
                });
            });
            links::rich(ui, t, names, cx.actions, None);
        });
}

/// Board lookups: one line, or a folded list when there are several.
fn tool_lines(ui: &mut egui::Ui, at: usize, lines: &[&str]) {
    let line = |ui: &mut egui::Ui, t: &str| {
        ui.label(RichText::new(format!("\u{2022} {t}")).small().weak());
    };
    match lines {
        [one] => line(ui, one),
        _ => {
            let title = format!("{} board lookups: {}, \u{2026}", lines.len(), lines[0]);
            egui::CollapsingHeader::new(RichText::new(title).small().weak())
                .id_salt(("ai-tools", at))
                .default_open(false)
                .show(ui, |ui| {
                    for t in lines {
                        line(ui, t);
                    }
                });
        }
    }
}

fn server_label(s: &crate::servers_ui::SavedServer) -> String {
    if s.name.is_empty() {
        s.address.clone()
    } else {
        s.name.clone()
    }
}
