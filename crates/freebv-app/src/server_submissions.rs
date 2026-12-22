//! Submissions on a server: what the user sent for review (Servers window,
//! Submissions page) and the review queue for moderators (Admin window).
//!
//! A submission is a device, its files and its notes and readings, sent by
//! someone who may not publish directly. A reviewer approves it (it becomes
//! a public device), sends it back with a message, or rejects it.

use egui::RichText;
use freebv_client::api::device::Id;
use freebv_client::api::submission::{
    Review, ReviewAction, Submission, SubmissionList, SubmissionQuery, SubmissionState,
    SubmissionSummary,
};
use freebv_client::{Client, ClientError};

use crate::device_ui::human_size;
use crate::servers_ui::{describe, poll, SavedServer, Task};

const PAGE: u32 = 50;

enum Reply {
    /// A page of the list; `true` adds it to what is shown.
    List(Result<SubmissionList, ClientError>, bool),
    /// One submission in full.
    One(Box<Result<Submission, ClientError>>),
    /// A change went through; the message says what happened.
    Changed(Result<String, ClientError>),
}

/// A list of submissions with one opened below it.
#[derive(Default)]
pub struct Submissions {
    /// Shows everyone's (the review queue) instead of the user's own.
    reviewer: bool,
    state: Option<SubmissionState>,
    list: Vec<SubmissionSummary>,
    next: Option<String>,
    /// Waiting for review, as the server counts them (reviewers only).
    pending: Option<u32>,
    shown_for: Option<String>,
    task: Option<Task<Reply>>,
    open: Option<Submission>,
    message: String,
    error: Option<String>,
    notice: Option<String>,
    /// A withdraw or reject waiting for a second click.
    confirm: Option<ReviewAction>,
    /// A submission to open in the viewer: taken by the app.
    preview: Option<(SavedServer, Submission)>,
}

impl Submissions {
    /// The review queue: everyone's submissions, waiting ones first.
    pub fn queue() -> Self {
        Submissions {
            reviewer: true,
            state: Some(SubmissionState::Pending),
            ..Default::default()
        }
    }

    pub fn reset(&mut self) {
        let reviewer = self.reviewer;
        *self = if reviewer {
            Self::queue()
        } else {
            Self::default()
        };
    }

    /// The submission the user asked to open, if any.
    pub fn take_preview(&mut self) -> Option<(SavedServer, Submission)> {
        self.preview.take()
    }

    #[cfg(test)]
    pub(crate) fn test_busy(&self) -> bool {
        self.task.is_some()
    }

    #[cfg(test)]
    pub(crate) fn test_names(&self) -> Vec<String> {
        self.list.iter().map(|s| s.name.clone()).collect()
    }

    /// Asks to open the submission shown below the list.
    #[cfg(test)]
    pub(crate) fn test_preview(&mut self, s: &SavedServer) {
        self.preview = self.open.clone().map(|o| (s.clone(), o));
    }

    /// Opens the listed submission called `name`.
    #[cfg(test)]
    pub(crate) fn test_pick(&mut self, ctx: &egui::Context, s: &SavedServer, name: &str) -> bool {
        let Some(id) = self.list.iter().find(|x| x.name == name).map(|x| x.id) else {
            return false;
        };
        self.spawn(ctx, s, move |c| Reply::One(Box::new(c.submission(&id))));
        true
    }

    fn spawn(
        &mut self,
        ctx: &egui::Context,
        s: &SavedServer,
        f: impl FnOnce(Client) -> Reply + Send + 'static,
    ) {
        match s.client() {
            Ok(c) => {
                self.error = None;
                self.shown_for = Some(s.address.clone());
                self.task = Some(Task::spawn(ctx, move || f(c)));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    fn load(&mut self, ctx: &egui::Context, s: &SavedServer, more: bool) {
        let q = SubmissionQuery {
            state: self.state,
            mine: !self.reviewer,
            cursor: if more { self.next.clone() } else { None },
            limit: Some(PAGE),
        };
        if !more {
            self.list.clear();
            self.next = None;
        }
        self.spawn(ctx, s, move |c| Reply::List(c.submissions(&q), more));
    }

    fn take(&mut self, ctx: &egui::Context, s: &SavedServer) {
        let Some(r) = poll(&mut self.task) else {
            return;
        };
        match r {
            Reply::List(Ok(l), more) => {
                if !more {
                    self.list.clear();
                }
                self.list.extend(l.submissions);
                self.next = l.next;
                self.pending = l.pending;
            }
            Reply::One(r) => match *r {
                Ok(sub) => {
                    self.message.clear();
                    self.confirm = None;
                    self.open = Some(sub);
                }
                Err(e) => self.error = Some(describe(&e)),
            },
            Reply::Changed(Ok(m)) => {
                self.notice = Some(m);
                self.open = None;
                self.load(ctx, s, false);
            }
            Reply::List(Err(e), _) | Reply::Changed(Err(e)) => {
                self.error = Some(describe(&e));
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let ctx = ui.ctx().clone();
        self.take(&ctx, s);
        if self.shown_for.as_deref() != Some(s.address.as_str()) && self.task.is_none() {
            self.open = None;
            self.load(&ctx, s, false);
        }
        let before = self.state;
        ui.horizontal(|ui| {
            if !self.reviewer {
                ui.selectable_value(&mut self.state, None, "All");
            }
            let waiting = match self.pending {
                Some(n) if self.reviewer && n > 0 => format!("Waiting ({n})"),
                _ => "Waiting".to_owned(),
            };
            ui.selectable_value(&mut self.state, Some(SubmissionState::Pending), waiting);
            ui.selectable_value(
                &mut self.state,
                Some(SubmissionState::ChangesRequested),
                "Sent back",
            );
            ui.selectable_value(&mut self.state, Some(SubmissionState::Approved), "Approved");
            ui.selectable_value(&mut self.state, Some(SubmissionState::Rejected), "Rejected");
            if self.task.is_some() {
                ui.spinner();
            } else if ui.small_button("Reload").clicked() {
                self.load(&ctx, s, false);
            }
        });
        if before != self.state && self.task.is_none() {
            self.open = None;
            self.load(&ctx, s, false);
        }
        if let Some(n) = &self.notice {
            ui.label(RichText::new(n).color(ui.visuals().warn_fg_color));
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.separator();
        if self.list.is_empty() && self.task.is_none() {
            ui.label(RichText::new(self.empty_text()).weak());
        }
        let mut pick = None;
        for sub in &self.list {
            let open = self.open.as_ref().is_some_and(|o| o.id == sub.id);
            ui.horizontal(|ui| {
                if ui.selectable_label(open, &sub.name).clicked() && !open {
                    pick = Some(sub.id);
                }
                ui.label(RichText::new(summary_text(sub, self.reviewer)).weak());
            });
        }
        if self.next.is_some()
            && ui
                .add_enabled(self.task.is_none(), egui::Button::new("More"))
                .clicked()
        {
            self.load(&ctx, s, true);
        }
        if let Some(id) = pick {
            if self.task.is_none() {
                self.spawn(&ctx, s, move |c| Reply::One(Box::new(c.submission(&id))));
            }
        }
        if self.open.is_some() {
            ui.separator();
            self.detail_ui(ui, s);
        }
    }

    fn empty_text(&self) -> &'static str {
        match (self.reviewer, self.state) {
            (true, Some(SubmissionState::Pending)) => "Nothing is waiting for review.",
            (false, None) => {
                "You haven't sent anything yet. Upload a device as Public from the \
                 Device window; on servers where you can't publish directly it is sent \
                 here for review."
            }
            _ => "Nothing here.",
        }
    }

    fn detail_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer) {
        let Some(sub) = self.open.clone() else { return };
        ui.horizontal(|ui| {
            ui.strong(&sub.device.name);
            ui.label(RichText::new(state_text(sub.state)).weak());
        });
        let mut who = format!(
            "From {}, {}",
            sub.submitter,
            crate::jobs_ui::date(sub.created.max(0) as u64)
        );
        if sub.target.is_some() {
            let to = if sub.target_name.is_empty() {
                "an existing device"
            } else {
                &sub.target_name
            };
            who.push_str(&format!("; adds to {to}"));
        }
        ui.label(who);
        let d = &sub.device;
        let what: Vec<&str> = [d.brand.as_str(), d.model.as_str(), d.board_number.as_str()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect();
        if !what.is_empty() {
            ui.label(what.join(" · "));
        }
        for f in &d.files {
            let check = sub.checks.iter().find(|c| c.blob == f.blob);
            ui.horizontal(|ui| {
                ui.label(&f.name);
                ui.label(
                    RichText::new(format!(
                        "{}, {}, {}",
                        f.kind.label(),
                        human_size(f.size),
                        f.licence.label()
                    ))
                    .weak(),
                );
                if let Some(c) = check {
                    if c.error.is_empty() {
                        ui.label(RichText::new(check_text(&c.state)).weak());
                    } else {
                        ui.colored_label(ui.visuals().warn_fg_color, "could not be read")
                            .on_hover_text(&c.error);
                    }
                }
            });
        }
        let viewable = d
            .files
            .iter()
            .any(|f| f.kind == freebv_client::api::device::FileKind::Boardview || f.kind.is_pdf());
        if viewable
            && ui
                .button("Open in FreeBV")
                .on_hover_text(
                    "Download its board and schematic and open them here, without saving \
                     the device",
                )
                .clicked()
        {
            self.preview = Some((s.clone(), sub.clone()));
        }
        if !sub.records.is_empty() {
            ui.label(records_text(sub.records.len() as u32));
        }
        if !sub.message.is_empty() {
            ui.label(RichText::new("Message").weak());
            ui.label(&sub.message);
        }
        if !sub.review_message.is_empty() {
            let by = if sub.reviewer.is_empty() {
                "Reviewer".to_owned()
            } else {
                format!("Reviewer ({})", sub.reviewer)
            };
            ui.label(RichText::new(by).weak());
            ui.label(&sub.review_message);
        }
        if !sub.state.is_open() || self.task.is_some() {
            return;
        }
        let id = sub.id;
        if self.reviewer {
            self.review_ui(ui, s, id, sub.updated);
        } else {
            let sure = self.confirm == Some(ReviewAction::Reject);
            let label = if sure {
                "Withdraw: are you sure?"
            } else {
                "Withdraw"
            };
            if ui
                .button(label)
                .on_hover_text("Take it back; its files are removed from the server")
                .clicked()
            {
                if sure {
                    self.spawn(&ui.ctx().clone(), s, move |c| {
                        Reply::Changed(c.withdraw_submission(&id).map(|()| "Withdrawn.".into()))
                    });
                } else {
                    self.confirm = Some(ReviewAction::Reject);
                }
            }
        }
    }

    fn review_ui(&mut self, ui: &mut egui::Ui, s: &SavedServer, id: Id, seen: i64) {
        ui.add(
            egui::TextEdit::multiline(&mut self.message)
                .hint_text("Message to the sender (needed to send it back or reject it)")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        let has_msg = !self.message.trim().is_empty();
        let mut act = None;
        ui.horizontal(|ui| {
            if ui
                .button("Approve")
                .on_hover_text("Publish it as a public device credited to the sender")
                .clicked()
            {
                act = Some(ReviewAction::Approve);
            }
            if ui
                .add_enabled(has_msg, egui::Button::new("Send back"))
                .on_hover_text("Ask the sender to change something and send it again")
                .clicked()
            {
                act = Some(ReviewAction::RequestChanges);
            }
            let sure = self.confirm == Some(ReviewAction::Reject);
            if ui
                .add_enabled(
                    has_msg,
                    egui::Button::new(if sure {
                        "Reject: are you sure?"
                    } else {
                        "Reject"
                    }),
                )
                .on_hover_text("Refuse it; its files are removed after a while")
                .clicked()
            {
                if sure {
                    act = Some(ReviewAction::Reject);
                } else {
                    self.confirm = Some(ReviewAction::Reject);
                }
            }
        });
        if let Some(action) = act {
            let r = Review {
                action,
                message: self.message.trim().to_owned(),
                // Refused if the sender changed it after it was opened here.
                updated: Some(seen),
            };
            self.spawn(&ui.ctx().clone(), s, move |c| {
                Reply::Changed(
                    c.review_submission(&id, &r)
                        .map(|sub| done_text(action, &sub)),
                )
            });
        }
    }
}

fn summary_text(s: &SubmissionSummary, reviewer: bool) -> String {
    let mut parts = Vec::new();
    if reviewer {
        parts.push(format!("by {}", s.submitter));
    } else {
        parts.push(state_text(s.state).to_owned());
    }
    if s.target.is_some() {
        parts.push("addition".to_owned());
    }
    if s.files > 0 {
        parts.push(format!("{} files, {}", s.files, human_size(s.size)));
    }
    if s.records > 0 {
        parts.push(records_text(s.records));
    }
    parts.push(crate::jobs_ui::date(s.updated.max(0) as u64));
    parts.join(" · ")
}

fn records_text(n: u32) -> String {
    if n == 1 {
        "1 note or reading".to_owned()
    } else {
        format!("{n} notes and readings")
    }
}

fn state_text(s: SubmissionState) -> &'static str {
    match s {
        SubmissionState::Pending => "waiting for review",
        SubmissionState::ChangesRequested => "sent back for changes",
        SubmissionState::Approved => "approved",
        SubmissionState::Rejected => "rejected",
    }
}

fn check_text(state: &str) -> &str {
    match state {
        "done" => "read fine",
        "pending" => "not read yet",
        "failed" => "could not be read",
        other => other,
    }
}

fn done_text(a: ReviewAction, s: &Submission) -> String {
    match a {
        ReviewAction::Approve => format!("Approved {}; it is public now.", s.device.name),
        ReviewAction::RequestChanges => format!("Sent {} back to {}.", s.device.name, s.submitter),
        ReviewAction::Reject => format!("Rejected {}.", s.device.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_read_well() {
        let s = SubmissionSummary {
            id: Id::new(),
            submitter: "ann".into(),
            state: SubmissionState::ChangesRequested,
            target: None,
            name: "X1".into(),
            files: 2,
            records: 3,
            size: 2048,
            created: 0,
            updated: 0,
        };
        let mine = summary_text(&s, false);
        assert!(mine.starts_with("sent back for changes"), "{mine}");
        assert!(mine.contains("2 files"), "{mine}");
        assert!(summary_text(&s, true).starts_with("by ann"));
    }
}
