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
    /// Text on a `danger` fill (the developer mode banner).
    pub on_danger: Color32,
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
        on_danger: Color32::from_rgb(20, 20, 20),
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
        accent: Color32::from_rgb(154, 78, 0),
        part: Color32::from_rgb(160, 82, 0),
        net: Color32::from_rgb(20, 100, 200),
        pin: Color32::from_rgb(190, 40, 40),
        danger: Color32::from_rgb(190, 40, 30),
        on_danger: Color32::from_rgb(255, 255, 255),
        tag: Color32::from_rgb(20, 100, 200),
        expected: Color32::from_rgb(20, 100, 200),
        ok: Color32::from_rgb(16, 122, 52),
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
    v.weak_text_color = Some(DARK_WEAK_TEXT);
    disabled_look(&mut v);
    v
}

/// Secondary text: at least 4.5:1 on every panel and window background
/// (WCAG AA for body text; see the tests).
const DARK_WEAK_TEXT: Color32 = Color32::from_rgb(152, 157, 165);
const LIGHT_WEAK_TEXT: Color32 = Color32::from_rgb(96, 96, 94);

/// How much of a disabled widget shows. Low enough that its fill all but
/// disappears into the background and its text is clearly dimmer than
/// an enabled button's, so "can't click this" reads at a glance.
const DISABLED_ALPHA: f32 = 0.38;

/// Disabled widgets: lower contrast text and no visible fill.
fn disabled_look(v: &mut Visuals) {
    v.disabled_alpha = DISABLED_ALPHA;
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
    w.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(52, 52, 50));
    w.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(40, 40, 38));
    v.weak_text_color = Some(LIGHT_WEAK_TEXT);
    disabled_look(&mut v);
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

#[cfg(test)]
/// WCAG contrast ratio of two opaque colours (1 to 21).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    fn lum(c: Color32) -> f32 {
        let ch = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
/// `fg` painted at `alpha` over `bg`, as egui's disabled widgets are.
pub fn over(fg: Color32, alpha: f32, bg: Color32) -> Color32 {
    let mix = |f: u8, b: u8| (f as f32 * alpha + b as f32 * (1.0 - alpha)).round() as u8;
    Color32::from_rgb(
        mix(fg.r(), bg.r()),
        mix(fg.g(), bg.g()),
        mix(fg.b(), bg.b()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every background text sits on in a theme.
    fn backgrounds(v: &Visuals) -> [(&'static str, Color32); 4] {
        [
            ("panel", v.panel_fill),
            ("window", v.window_fill),
            ("faint", v.faint_bg_color),
            ("button", v.widgets.inactive.weak_bg_fill),
        ]
    }

    #[test]
    fn text_meets_wcag_aa() {
        for (name, v, t) in [
            ("dark", dark(), Theme::DARK),
            ("light", light(), Theme::LIGHT),
        ] {
            let body = [
                ("text", v.text_color()),
                ("weak text", v.weak_text_color()),
                ("button text", v.widgets.inactive.fg_stroke.color),
                ("accent", t.accent),
                ("part", t.part),
                ("net", t.net),
                ("pin", t.pin),
                ("danger", t.danger),
                ("tag", t.tag),
                ("expected", t.expected),
                ("ok", t.ok),
            ];
            for (bg_name, bg) in backgrounds(&v) {
                for (fg_name, fg) in body {
                    // Coloured tags are small text on panels and windows;
                    // buttons only carry the plain text colours.
                    if bg_name == "button" && !fg_name.contains("text") {
                        continue;
                    }
                    let c = contrast(fg, bg);
                    assert!(c >= 4.5, "{name}: {fg_name} on {bg_name} is {c:.2}:1");
                }
            }
        }
    }

    #[test]
    fn banner_text_is_readable() {
        for t in [Theme::DARK, Theme::LIGHT] {
            assert!(contrast(t.on_danger, t.danger) >= 4.5);
        }
    }

    #[test]
    fn disabled_buttons_look_disabled() {
        for (name, v) in [("dark", dark()), ("light", light())] {
            let bg = v.panel_fill;
            let a = v.disabled_alpha;
            let text = v.widgets.inactive.fg_stroke.color;
            let fill = v.widgets.inactive.weak_bg_fill;
            // An enabled button's fill stands out from the panel; a
            // disabled one's barely does.
            let on = contrast(fill, bg);
            let off = contrast(over(fill, a, bg), bg);
            assert!(off < 1.1, "{name}: disabled fill {off:.3}:1");
            assert!(on > off + 0.1, "{name}: fill {on:.2} vs {off:.2}");
            // Disabled text is clearly dimmer, yet still readable.
            let t_on = contrast(text, fill);
            let t_off = contrast(over(text, a, bg), bg);
            assert!(t_off < t_on * 0.5, "{name}: text {t_on:.2} vs {t_off:.2}");
            assert!(t_off >= 1.8, "{name}: disabled text {t_off:.2}:1");
        }
    }
}
