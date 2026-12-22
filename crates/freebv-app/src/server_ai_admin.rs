//! Shared AI help on a server (Admin window, AI tab).
//!
//! Admins (`ai.admin`) turn it on, set the server's Anthropic key, the
//! models, allowances, limits and rewards, and see who used how much.
//! Moderators (`ai.moderate`) block people from AI and give or take
//! credits. The key never comes back from the server; only a masked form.

use egui::RichText;
use freebv_client::api::ai::{AiAdmin, AiSettings, AiUserAction, LedgerEntry, LedgerKind};
use freebv_client::api::ErrorCode;
use freebv_client::{Client, ClientError};

use crate::servers_ui::{describe, poll, SavedServer, Task};

enum Reply {
    Admin(Result<AiAdmin, ClientError>, Option<String>),
    Ledger(String, Result<Vec<LedgerEntry>, ClientError>),
    Done(Result<(), ClientError>, String),
}

#[derive(Default)]
pub struct AiAdminTab {
    shown_for: Option<String>,
    task: Option<Task<Reply>>,
    error: Option<String>,
    notice: Option<String>,
    /// The server asked for a two-factor check first.
    needs_code: bool,
    data: Option<AiAdmin>,
    edit: Option<AiSettings>,
    key: String,
    code: String,
    /// Moderation form.
    who: String,
    amount: String,
    reason: String,
    ledger: Option<(String, Vec<LedgerEntry>)>,
}

impl AiAdminTab {
    pub fn reset(&mut self) {
        *self = AiAdminTab::default();
    }

    /// The admin window should ask for a two-factor code.
    pub fn take_needs_code(&mut self) -> bool {
        std::mem::take(&mut self.needs_code)
    }

    #[cfg(test)]
    pub(crate) fn test_busy(&self) -> bool {
        self.task.is_some()
    }

    fn run(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        f: impl FnOnce(Client) -> Reply + Send + 'static,
    ) {
        match s.client() {
            Ok(c) => {
                self.error = None;
                self.notice = None;
                self.shown_for = Some(s.address.clone());
                self.task = Some(Task::spawn(ctx, move || f(c)));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    fn fail(&mut self, e: &ClientError) {
        if e.code() == Some(ErrorCode::TwoFactorRequired) && self.code.is_empty() {
            self.needs_code = true;
            self.shown_for = None;
        } else {
            self.error = Some(describe(e));
        }
    }

    fn take(&mut self) {
        let Some(r) = poll(&mut self.task) else {
            return;
        };
        match r {
            Reply::Admin(Ok(a), note) => {
                self.edit = Some(a.settings.clone());
                self.data = Some(a);
                self.notice = note;
            }
            Reply::Admin(Err(e), _) => self.fail(&e),
            Reply::Ledger(who, Ok(l)) => self.ledger = Some((who, l)),
            Reply::Ledger(_, Err(e)) => self.fail(&e),
            Reply::Done(Ok(()), note) => self.notice = Some(note),
            Reply::Done(Err(e), _) => self.fail(&e),
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, s: &SavedServer, admin: bool) {
        let ctx = ui.ctx().clone();
        self.take();
        if admin && self.shown_for.as_deref() != Some(s.address.as_str()) && self.task.is_none() {
            self.run(&ctx, s, |c| Reply::Admin(c.ai_admin(), None));
        }
        if let Some(n) = &self.notice {
            ui.label(RichText::new(n).color(ui.visuals().warn_fg_color));
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        if admin {
            self.key_ui(ui, s);
            ui.separator();
            self.settings_ui(ui, s);
            ui.separator();
            self.usage_ui(ui);
            ui.separator();
        }
        self.moderate_ui(ui, s);
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let known = data.known_models.clone();
        let spent = data.spent_this_month_usd;
        let Some(e) = self.edit.as_mut() else { return };
        ui.label(
            RichText::new(
                "Share AI help with members on this server's Anthropic key. One credit is \
                 $0.001 of real use. Credits can't be sold: Anthropic's terms forbid \
                 reselling without its approval.",
            )
            .small()
            .weak(),
        );
        ui.checkbox(&mut e.enabled, "AI help on");
        ui.label(format!(
            "Spent this month: ${spent:.2} of ${}",
            e.monthly_budget_usd
        ));
        ui.label(RichText::new("Models members may use (the first is the default)").small());
        for m in &known {
            let mut on = e.models.contains(&m.id);
            let text = format!(
                "{}: ${}/${} per million tokens in/out",
                m.label, m.input_usd_per_mtok, m.output_usd_per_mtok
            );
            if ui
                .checkbox(&mut on, text)
                .on_hover_text(&m.purpose)
                .changed()
            {
                if on {
                    e.models.push(m.id.clone());
                } else {
                    e.models.retain(|x| *x != m.id);
                }
            }
        }
        egui::Grid::new("ai_settings")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let num = |ui: &mut egui::Ui, label: &str, v: &mut u64, hint: &str| {
                    ui.label(label).on_hover_text(hint);
                    ui.add(egui::DragValue::new(v).range(0..=100_000_000));
                    ui.end_row();
                };
                num(
                    ui,
                    "Credits per member per month",
                    &mut e.monthly_allowance,
                    "Spent before bonus credits",
                );
                num(
                    ui,
                    "Credits per member per day",
                    &mut e.daily_limit,
                    "0: no daily limit",
                );
                num(
                    ui,
                    "Reward: submission with files",
                    &mut e.reward_board,
                    "Granted when a moderator approves it",
                );
                num(ui, "Reward: each note", &mut e.reward_note, "");
                num(
                    ui,
                    "Reward: each reading set",
                    &mut e.reward_reading_set,
                    "",
                );
                num(
                    ui,
                    "Most reward credits per month",
                    &mut e.monthly_reward_cap,
                    "Per member",
                );
                let small = |ui: &mut egui::Ui, label: &str, v: &mut u32, lo: u32, hi: u32| {
                    ui.label(label);
                    ui.add(egui::DragValue::new(v).range(lo..=hi));
                    ui.end_row();
                };
                small(
                    ui,
                    "Whole server per month, $",
                    &mut e.monthly_budget_usd,
                    1,
                    1_000_000,
                );
                small(
                    ui,
                    "Largest request, tokens",
                    &mut e.max_input_tokens,
                    1000,
                    1_000_000,
                );
                small(
                    ui,
                    "Longest conversation, messages",
                    &mut e.max_messages,
                    2,
                    1000,
                );
                small(
                    ui,
                    "Photos per conversation (0: none)",
                    &mut e.max_photos,
                    0,
                    freebv_client::api::ai::MAX_PHOTOS_LIMIT,
                );
                small(
                    ui,
                    "Questions per member per minute",
                    &mut e.turns_per_minute,
                    1,
                    600,
                );
                small(
                    ui,
                    "Questions running at once",
                    &mut e.concurrent_turns,
                    1,
                    10,
                );
                small(
                    ui,
                    "Days before new accounts may use it",
                    &mut e.min_account_days,
                    0,
                    3650,
                );
            });
        ui.checkbox(
            &mut e.adults_only,
            "Only for people 18 or older (they confirm once)",
        )
        .on_hover_text("Anthropic has extra rules for products used by minors");
        ui.checkbox(
            &mut e.store_conversations,
            "Keep the text of conversations on the server",
        )
        .on_hover_text("Members are told. Usage (tokens, cost) is always logged.");
        let changed = self
            .data
            .as_ref()
            .is_some_and(|d| Some(&d.settings) != self.edit.as_ref());
        if ui
            .add_enabled(changed && self.task.is_none(), egui::Button::new("Save"))
            .clicked()
        {
            if let Some(e) = self.edit.clone() {
                self.run(ui.ctx(), s, move |c| {
                    Reply::Admin(c.set_ai_settings(&e), Some("Saved.".into()))
                });
            }
        }
    }

    fn key_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let current = self.data.as_ref().and_then(|d| d.key.clone());
        ui.horizontal(|ui| {
            ui.label("Anthropic API key:");
            match &current {
                Some(k) => ui.monospace(k),
                None => ui.label(RichText::new("none").weak()),
            };
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.key)
                    .password(true)
                    .hint_text("sk-ant-...")
                    .desired_width(220.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.code)
                    .hint_text("Authenticator code")
                    .desired_width(130.0),
            );
            let idle = self.task.is_none();
            if ui
                .add_enabled(
                    idle && !self.key.trim().is_empty(),
                    egui::Button::new("Set key"),
                )
                .clicked()
            {
                let (k, code) = (self.key.trim().to_owned(), self.code.trim().to_owned());
                self.key.clear();
                self.code.clear();
                self.run(ui.ctx(), s, move |c| {
                    Reply::Admin(c.set_ai_key(Some(&k), &code), Some("Key saved.".into()))
                });
            }
            if current.is_some()
                && ui
                    .add_enabled(idle, egui::Button::new("Remove key"))
                    .clicked()
            {
                let code = self.code.trim().to_owned();
                self.code.clear();
                self.run(ui.ctx(), s, move |c| {
                    Reply::Admin(c.set_ai_key(None, &code), Some("Key removed.".into()))
                });
            }
        });
        ui.label(
            RichText::new(
                "Changing the key needs a fresh code from your authenticator app. Set a \
                 spending limit in the Anthropic Console too.",
            )
            .small()
            .weak(),
        );
    }

    fn usage_ui(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.data else { return };
        ui.label(RichText::new("This month").strong());
        if d.usage.is_empty() {
            ui.label(RichText::new("Nobody has used AI help or earned credits yet.").weak());
            return;
        }
        let mut pick = None;
        egui::Grid::new("ai_usage")
            .striped(true)
            .num_columns(6)
            .show(ui, |ui| {
                for h in ["Member", "Questions", "Credits", "Cost", "Bonus", ""] {
                    ui.label(RichText::new(h).small().weak());
                }
                ui.end_row();
                for u in &d.usage {
                    ui.label(&u.username);
                    ui.label(u.turns_this_month.to_string());
                    ui.label(crate::ai::credits(u.credits_this_month as i64));
                    ui.label(format!("${:.2}", u.usd_this_month));
                    ui.label(crate::ai::credits(u.bonus));
                    ui.horizontal(|ui| {
                        if u.blocked {
                            ui.label(RichText::new("blocked").color(ui.visuals().warn_fg_color));
                        }
                        if ui.small_button("Pick").clicked() {
                            pick = Some(u.username.clone());
                        }
                    });
                    ui.end_row();
                }
            });
        if let Some(p) = pick {
            self.who = p;
        }
    }

    fn moderate_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        ui.label(RichText::new("A member").strong());
        let idle = self.task.is_none();
        egui::Grid::new("ai_moderate")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Username");
                ui.add(egui::TextEdit::singleline(&mut self.who).desired_width(200.0));
                ui.end_row();
                ui.label("Credits (below zero takes)");
                ui.add(egui::TextEdit::singleline(&mut self.amount).desired_width(100.0));
                ui.end_row();
                ui.label("Reason");
                ui.add(
                    egui::TextEdit::singleline(&mut self.reason)
                        .hint_text("Shown in their ledger and the audit log")
                        .desired_width(300.0),
                );
                ui.end_row();
            });
        let who = self.who.trim().to_owned();
        let reason = self.reason.trim().to_owned();
        let amount: Option<i64> = self.amount.trim().parse().ok().filter(|a| *a != 0);
        let mut act: Option<(AiUserAction, String)> = None;
        ui.horizontal(|ui| {
            let named = idle && !who.is_empty();
            let why = named && !reason.is_empty();
            if ui
                .add_enabled(why && amount.is_some(), egui::Button::new("Give credits"))
                .clicked()
            {
                if let Some(a) = amount {
                    act = Some((
                        AiUserAction::Credits {
                            amount: a,
                            reason: reason.clone(),
                        },
                        format!("{} credits for {who}.", crate::ai::credits(a)),
                    ));
                }
            }
            if ui
                .add_enabled(why, egui::Button::new("Block from AI"))
                .clicked()
            {
                act = Some((
                    AiUserAction::Block {
                        reason: reason.clone(),
                    },
                    format!("{who} can't use AI now."),
                ));
            }
            if ui
                .add_enabled(named, egui::Button::new("Unblock"))
                .clicked()
            {
                act = Some((AiUserAction::Unblock, format!("{who} can use AI again.")));
            }
            if ui
                .add_enabled(named, egui::Button::new("Show ledger"))
                .clicked()
            {
                let w = who.clone();
                self.run(ui.ctx(), s, move |c| {
                    let r = c.ai_ledger(Some(&w));
                    Reply::Ledger(w, r)
                });
            }
        });
        if let Some((a, note)) = act {
            self.amount.clear();
            self.reason.clear();
            let reload = self.data.is_some();
            self.run(ui.ctx(), s, move |c| {
                let r = c.ai_user(&who, &a);
                match (r, reload) {
                    (Ok(()), true) => Reply::Admin(c.ai_admin(), Some(note)),
                    (r, _) => Reply::Done(r, note),
                }
            });
        }
        if let Some((who, l)) = &self.ledger {
            ui.label(RichText::new(format!("Ledger of {who}")).strong());
            if l.is_empty() {
                ui.label(RichText::new("No credit changes.").weak());
            }
            for e in l.iter().take(50) {
                ui.label(
                    RichText::new(format!(
                        "{}  {:>8}  {}  {}{}",
                        crate::jobs_ui::date(e.at.max(0) as u64),
                        crate::ai::credits(e.amount),
                        kind_text(e.kind),
                        e.reason,
                        if e.by.is_empty() {
                            String::new()
                        } else {
                            format!(" (by {})", e.by)
                        }
                    ))
                    .small(),
                );
            }
        }
    }
}

fn kind_text(k: LedgerKind) -> &'static str {
    match k {
        LedgerKind::Reward => "reward",
        LedgerKind::RewardReversed => "reward taken back",
        LedgerKind::Adjust => "change",
        LedgerKind::Spend => "spent",
        LedgerKind::Other => "other",
    }
}
