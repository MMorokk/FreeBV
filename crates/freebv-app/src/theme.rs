//! FreeBV's own look for the egui widgets: a neutral graphite (or paper)
//! base with an amber accent that matches the board's selection colour.

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};

/// Accent and tag colours for one theme.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub accent: Color32,
    /// Kind tags in search results and the info panel.
    pub part: Color32,
    pub net: Color32,
    pub pin: Color32,
    pub danger: Color32,
    /// `#tags` in notes and the note editor.
    pub tag: Color32,
    /// Expected values from a reference reading set.
    pub expected: Color32,
    /// Good state, e.g. a stable meter reading.
    pub ok: Color32,
    /// Behind the schematic page.
    pub sch_backdrop: Color32,
    /// Schematic search hits, and the current one.
    pub sch_hit: Color32,
    pub sch_hit_current: Color32,
    /// Schematic region notes.
    pub sch_note: Color32,
    /// Underline under the schematic word the pointer is on.
    pub sch_hover: Color32,
    /// Blink on the schematic word just sent to the board.
    pub sch_flash: Color32,
    /// Error text over the schematic.
    pub sch_error: Color32,
}

impl Theme {
    pub const DARK: Theme = Theme {
        accent: Color32::from_rgb(255, 176, 64),
        part: Color32::from_rgb(255, 176, 64),
        net: Color32::from_rgb(110, 190, 255),
        pin: Color32::from_rgb(255, 120, 110),
        danger: Color32::from_rgb(255, 120, 100),
        tag: Color32::from_rgb(100, 170, 255),
        expected: Color32::from_rgb(120, 180, 255),
        ok: Color32::from_rgb(80, 200, 120),
        sch_backdrop: Color32::from_gray(40),
        sch_hit: Color32::from_rgb(255, 170, 0),
        sch_hit_current: Color32::from_rgb(255, 60, 40),
        sch_note: Color32::from_rgb(255, 210, 60),
        sch_hover: Color32::from_rgb(60, 140, 255),
        sch_flash: Color32::from_rgb(40, 200, 255),
        sch_error: Color32::from_rgb(230, 80, 60),
    };

    pub const LIGHT: Theme = Theme {
        accent: Color32::from_rgb(196, 104, 0),
        part: Color32::from_rgb(176, 92, 0),
        net: Color32::from_rgb(20, 100, 200),
        pin: Color32::from_rgb(190, 40, 40),
        danger: Color32::from_rgb(190, 40, 30),
        tag: Color32::from_rgb(20, 100, 200),
        expected: Color32::from_rgb(20, 100, 200),
        ok: Color32::from_rgb(20, 140, 60),
        sch_backdrop: Color32::from_gray(200),
        sch_hit: Color32::from_rgb(255, 170, 0),
        sch_hit_current: Color32::from_rgb(255, 60, 40),
        sch_note: Color32::from_rgb(255, 210, 60),
        sch_hover: Color32::from_rgb(60, 140, 255),
        sch_flash: Color32::from_rgb(40, 200, 255),
        sch_error: Color32::from_rgb(200, 50, 30),
    };

    pub fn of(ui: &egui::Ui) -> Theme {
        if ui.visuals().dark_mode {
            Theme::DARK
        } else {
            Theme::LIGHT
        }
    }
}

fn dark() -> Visuals {
    let mut v = Visuals::dark();
    let t = Theme::DARK;
    v.panel_fill = Color32::from_rgb(28, 30, 35);
    v.window_fill = Color32::from_rgb(34, 37, 43);
    v.faint_bg_color = Color32::from_rgb(33, 36, 42);
    v.extreme_bg_color = Color32::from_rgb(16, 17, 20);
    v.code_bg_color = Color32::from_rgb(40, 43, 50);
    v.window_stroke = Stroke::new(1.0, Color32::from_rgb(56, 60, 68));
    v.selection.bg_fill = Color32::from_rgb(112, 72, 16);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(255, 214, 150));
    v.hyperlink_color = t.accent;
    v.warn_fg_color = t.accent;
    v.error_fg_color = t.danger;
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(48, 52, 60));
    w.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(196, 200, 206));
    w.inactive.weak_bg_fill = Color32::from_rgb(44, 48, 56);
    w.inactive.bg_fill = Color32::from_rgb(44, 48, 56);
    w.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(214, 218, 224));
    w.hovered.weak_bg_fill = Color32::from_rgb(58, 63, 73);
    w.hovered.bg_fill = Color32::from_rgb(58, 63, 73);
    w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(120, 96, 56));
    w.active.weak_bg_fill = Color32::from_rgb(76, 62, 40);
    w.active.bg_fill = Color32::from_rgb(76, 62, 40);
    w.active.bg_stroke = Stroke::new(1.0, t.accent);
    w.open.weak_bg_fill = Color32::from_rgb(52, 56, 65);
    v
}

fn light() -> Visuals {
    let mut v = Visuals::light();
    let t = Theme::LIGHT;
    v.panel_fill = Color32::from_rgb(244, 243, 239);
    v.window_fill = Color32::from_rgb(250, 249, 246);
    v.faint_bg_color = Color32::from_rgb(236, 234, 228);
    v.extreme_bg_color = Color32::from_rgb(255, 255, 255);
    v.window_stroke = Stroke::new(1.0, Color32::from_rgb(208, 205, 196));
    v.selection.bg_fill = Color32::from_rgb(252, 214, 160);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(90, 50, 0));
    v.hyperlink_color = t.accent;
    v.warn_fg_color = t.accent;
    v.error_fg_color = t.danger;
    let w = &mut v.widgets;
    w.inactive.weak_bg_fill = Color32::from_rgb(228, 226, 220);
    w.inactive.bg_fill = Color32::from_rgb(228, 226, 220);
    w.hovered.weak_bg_fill = Color32::from_rgb(216, 213, 205);
    w.hovered.bg_fill = Color32::from_rgb(216, 213, 205);
    w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(200, 150, 80));
    w.active.weak_bg_fill = Color32::from_rgb(246, 210, 160);
    w.active.bg_fill = Color32::from_rgb(246, 210, 160);
    w.active.bg_stroke = Stroke::new(1.0, t.accent);
    v
}

/// Installs FreeBV's visuals, spacing and text sizes for both themes.
pub fn install(ctx: &egui::Context) {
    crate::render::install_board_font(ctx);
    ctx.set_visuals_of(egui::Theme::Dark, dark());
    ctx.set_visuals_of(egui::Theme::Light, light());
    ctx.all_styles_mut(|s| {
        let r = CornerRadius::same(5);
        let w = &mut s.visuals.widgets;
        for wv in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            wv.corner_radius = r;
        }
        s.visuals.window_corner_radius = CornerRadius::same(8);
        s.visuals.menu_corner_radius = CornerRadius::same(6);
        s.visuals.collapsing_header_frame = false;
        s.visuals.indent_has_left_vline = false;
        s.spacing.item_spacing = egui::vec2(8.0, 5.0);
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
        s.spacing.interact_size.y = 22.0;
        s.spacing.window_margin = egui::Margin::same(10);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(18.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(13.5, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(12.5, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}
