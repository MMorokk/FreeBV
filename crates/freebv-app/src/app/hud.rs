//! Short messages after an action, shown as a card over the bottom of the
//! board (a HUD), near where the user is looking.

use super::*;

/// How long a message stays up, fade included.
pub(super) const TOAST_SECONDS: f64 = 2.5;
/// The fade at the end, skipped with Reduce Motion.
const FADE_SECONDS: f64 = 0.35;

/// What kind of message it is: errors and warnings take the theme's
/// danger and warning colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Toast {
    pub text: String,
    pub level: ToastLevel,
    /// `InputState::time` when it was posted.
    pub at: f64,
}

impl Toast {
    /// How opaque it is `now`: 1 until the fade, then down to 0; `None`
    /// once it has gone.
    pub fn opacity(&self, now: f64, reduce_motion: bool) -> Option<f32> {
        let age = now - self.at;
        if !(0.0..TOAST_SECONDS).contains(&age) {
            return None;
        }
        let left = TOAST_SECONDS - age;
        if reduce_motion || left >= FADE_SECONDS {
            Some(1.0)
        } else {
            Some((left / FADE_SECONDS) as f32)
        }
    }
}

impl FreeBv {
    /// Shows a message over the board for a moment. A "Could not …"
    /// message (a save or open that failed) is shown as an error.
    pub(super) fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        let msg = msg.into();
        let level = if msg.starts_with("Could not") {
            ToastLevel::Error
        } else {
            ToastLevel::Info
        };
        self.toast_as(ctx, level, msg);
    }

    /// A message about something that did not work as asked.
    pub(super) fn toast_warn(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast_as(ctx, ToastLevel::Warning, msg);
    }

    /// A message about something that failed.
    pub(super) fn toast_error(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast_as(ctx, ToastLevel::Error, msg);
    }

    fn toast_as(&mut self, ctx: &egui::Context, level: ToastLevel, msg: impl Into<String>) {
        let text = msg.into();
        if text.is_empty() {
            return;
        }
        self.toast = Some(Toast {
            text,
            level,
            at: ctx.input(|i| i.time),
        });
        ctx.request_repaint();
    }

    /// Draws the message, if any, centred near the bottom of `area` (the
    /// board canvas, or the window without one).
    pub(super) fn draw_toast(&mut self, ctx: &egui::Context, area: ScreenRect) {
        let Some(t) = &self.toast else { return };
        let now = ctx.input(|i| i.time);
        let reduce = self.settings.reduce_motion;
        let Some(alpha) = t.opacity(now, reduce) else {
            self.toast = None;
            return;
        };
        // Come back for the fade, or for the moment it goes.
        let left = TOAST_SECONDS - (now - t.at);
        if alpha < 1.0 {
            animate(ctx, self.settings.max_fps);
        } else {
            let until = if reduce { left } else { left - FADE_SECONDS };
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(until.max(0.0) + 0.01));
        }

        let dark = ctx.global_style().visuals.dark_mode;
        let theme = if dark {
            crate::theme::Theme::DARK
        } else {
            crate::theme::Theme::LIGHT
        };
        let visuals = ctx.global_style().visuals.clone();
        let (text_color, edge) = match t.level {
            ToastLevel::Info => (visuals.strong_text_color(), visuals.window_stroke.color),
            ToastLevel::Warning => (visuals.warn_fg_color, visuals.warn_fg_color),
            ToastLevel::Error => (theme.danger, theme.danger),
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("freebv-toast"),
        ));
        let max_w = (area.width() - 48.0).clamp(120.0, 560.0);
        let galley = painter.layout(
            t.text.clone(),
            egui::FontId::proportional(15.0),
            text_color.gamma_multiply(alpha),
            max_w,
        );
        let pad = Vec2::new(20.0, 12.0);
        let size = galley.size() + pad * 2.0;
        let centre = Pos2::new(area.center().x, area.bottom() - 32.0 - size.y / 2.0);
        let card = ScreenRect::from_center_size(centre, size);
        painter.rect(
            card,
            12.0,
            visuals.window_fill.gamma_multiply(0.88 * alpha),
            egui::Stroke::new(1.0, edge.gamma_multiply(0.6 * alpha)),
            egui::StrokeKind::Inside,
        );
        painter.galley(card.min + pad, galley, text_color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_fades_unless_motion_is_reduced() {
        let t = Toast {
            text: "x".into(),
            level: ToastLevel::Info,
            at: 10.0,
        };
        assert_eq!(t.opacity(10.5, false), Some(1.0));
        let fading = t.opacity(10.0 + TOAST_SECONDS - 0.1, false).unwrap();
        assert!(fading > 0.0 && fading < 1.0);
        assert_eq!(t.opacity(10.0 + TOAST_SECONDS - 0.1, true), Some(1.0));
        assert_eq!(t.opacity(10.0 + TOAST_SECONDS + 0.1, false), None);
    }
}
