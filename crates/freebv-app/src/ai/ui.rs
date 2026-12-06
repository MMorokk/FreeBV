//! Drawing the AI help panel.

use egui::{RichText, ScrollArea, TextEdit};
use freebv_ai::anthropic::ApiKey;
use freebv_ai::MODELS;

use super::setup::{self, KeySource};
use super::{AiHelp, Entry};
use crate::theme::Theme;

const KEYS_URL: &str = "https://console.anthropic.com/settings/keys";
const TERMS_URL: &str = "https://www.anthropic.com/legal/commercial-terms";

impl AiHelp {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.set_min_width(340.0);
        if !self.config.enabled {
            self.intro(ui);
            return;
        }
        ui.horizontal(|ui| {
            let m = self.model();
            ui.label(RichText::new(m.label).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.show_settings, "Settings");
                if ui
                    .add_enabled(!self.transcript.is_empty(), egui::Button::new("New chat"))
                    .clicked()
                {
                    self.new_chat();
                }
            });
        });
        let has_key = self.key_state().key.is_some();
        if self.show_settings || !has_key {
            ui.group(|ui| self.settings(ui));
        }
        ui.separator();
        self.transcript_ui(ui);
        ui.separator();
        self.input_ui(ui, ctx, has_key);
        let u = self.conv.usage;
        if u != Default::default() {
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
        }
    }

    /// Shown while AI help is off.
    fn intro(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Ask Claude about this board").strong());
        ui.add_space(4.0);
        ui.label(
            "AI help uses Claude, an AI model made by Anthropic, with your own Anthropic \
             API key. Usage is billed to your Anthropic account.",
        );
        ui.add_space(4.0);
        ui.label(
            "When you ask a question, it is sent to Anthropic together with the board \
             details Claude looks up: part and net names, values and connections. \
             Nothing is sent while AI help is off. Answers can be wrong: check before \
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
        ui.label(RichText::new("Model").small());
        let current = self.model();
        for m in &MODELS {
            let r = ui.radio(std::ptr::eq(m, current), m.label);
            let r = r.on_hover_text(m.purpose);
            if r.clicked() && !std::ptr::eq(m, current) {
                self.config.model = m.id.to_owned();
                self.save_config();
            }
        }
        ui.label(RichText::new(current.purpose).small().weak());
        ui.add_space(6.0);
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
        ui.add_space(4.0);
        if ui.button("Turn off AI help").clicked() {
            self.new_chat();
            self.config.enabled = false;
            self.show_settings = false;
            self.save_config();
        }
    }

    fn transcript_ui(&mut self, ui: &mut egui::Ui) {
        let th = Theme::of(ui);
        let height = (ui.available_height() - 90.0).max(160.0);
        ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, true])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.transcript.is_empty() {
                    ui.label(
                        RichText::new(
                            "Ask about the open board, for example: \u{201c}What powers \
                             U7100?\u{201d} or \u{201c}This board has no 3.3 V, where do \
                             I start?\u{201d}",
                        )
                        .weak(),
                    );
                }
                for e in &self.transcript {
                    match e {
                        Entry::User(t) => {
                            ui.add_space(6.0);
                            ui.label(RichText::new(t).strong().color(th.accent));
                        }
                        Entry::Assistant(t) => {
                            ui.add(egui::Label::new(t.as_str()).selectable(true));
                        }
                        Entry::Tool(t) => {
                            ui.label(RichText::new(format!("\u{2022} {t}")).small().weak());
                        }
                        Entry::Notice(t) => {
                            ui.label(RichText::new(t).italics().weak());
                        }
                        Entry::Error(t) => {
                            ui.label(RichText::new(t).color(th.danger));
                        }
                    }
                }
                if self.busy() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Claude is thinking\u{2026}").weak());
                    });
                }
            });
    }

    fn input_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, has_key: bool) {
        let edit = TextEdit::multiline(&mut self.input)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text("Ask about this board (Ctrl+Enter to send)");
        let r = ui.add_enabled(has_key, edit);
        let send_key =
            r.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            if self.busy() {
                if ui.button("Stop").clicked() {
                    self.stop();
                }
            } else {
                let can = has_key && !self.input.trim().is_empty();
                if ui.add_enabled(can, egui::Button::new("Ask")).clicked() || (send_key && can) {
                    self.ask(ctx);
                }
            }
            ui.label(RichText::new("AI answers can be wrong.").small().weak());
        });
    }
}
