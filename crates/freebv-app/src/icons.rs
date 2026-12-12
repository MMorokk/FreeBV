//! Toolbar icons drawn with the painter, so they do not depend on which
//! glyphs the bundled fonts happen to include.

use egui::{pos2, vec2, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Open,
    Search,
    Fit,
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    FlipVertical,
    Mirror,
    /// The Inspector: a window with a side bar.
    Panel,
    /// A schematic page.
    Schematic,
    /// Chevrons for Back and Forward.
    Back,
    Forward,
    /// A question mark in a circle: keyboard shortcuts.
    Help,
    /// A speech bubble with a spark: AI help.
    Ai,
}

/// The size of a toolbar icon's cell, without a label.
const CELL: egui::Vec2 = vec2(28.0, 26.0);

/// A toolbar button that shows whether its mode is on, with `label`
/// under the icon when given.
pub fn toggle(ui: &mut Ui, icon: Icon, label: Option<&str>, tip: &str, on: bool) -> Response {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let text_color = ui.visuals().text_color();
    let galley = label.map(|l| ui.painter().layout_no_wrap(l.to_owned(), font, text_color));
    let size = match &galley {
        Some(g) => vec2((g.size().x + 8.0).max(CELL.x + 4.0), CELL.y + g.size().y),
        None => CELL,
    };
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_text(tip);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    // The icon's own square at the top; the whole cell reacts.
    let icon_rect = Rect::from_center_size(pos2(rect.center().x, rect.top() + CELL.y / 2.0), CELL);
    let v = ui.style().interact(&resp);
    let sel = ui.visuals().selection;
    let fg = if on {
        ui.painter().rect(
            icon_rect,
            5.0,
            sel.bg_fill,
            Stroke::new(1.0, sel.stroke.color.gamma_multiply(0.5)),
            egui::StrokeKind::Inside,
        );
        sel.stroke.color
    } else {
        if resp.hovered() || resp.is_pointer_button_down_on() {
            let r = if galley.is_some() { rect } else { icon_rect };
            ui.painter().rect(
                r,
                4.0,
                v.weak_bg_fill,
                v.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        v.fg_stroke.color
    };
    paint(
        ui.painter(),
        icon_rect.shrink(6.0),
        icon,
        Stroke::new(1.5, fg),
    );
    if let Some(g) = galley {
        let at = pos2(rect.center().x - g.size().x / 2.0, icon_rect.bottom() - 1.0);
        ui.painter().galley(at, g, text_color);
    }
    resp
}

fn arc(c: Pos2, r: f32, from: f32, to: f32) -> Vec<Pos2> {
    let n = 14;
    (0..=n)
        .map(|i| {
            let a = from + (to - from) * i as f32 / n as f32;
            c + vec2(a.cos(), -a.sin()) * r
        })
        .collect()
}

fn arrow_head(p: &Painter, tip: Pos2, dir: egui::Vec2, s: Stroke) {
    let d = dir.normalized() * 4.0;
    let n = vec2(-d.y, d.x);
    p.add(Shape::convex_polygon(
        vec![tip, tip - d + n, tip - d - n],
        s.color,
        Stroke::NONE,
    ));
}

fn magnifier(p: &Painter, r: Rect, s: Stroke) -> (Pos2, f32) {
    let c = r.min + vec2(r.width() * 0.42, r.height() * 0.42);
    let rad = r.width() * 0.32;
    p.circle_stroke(c, rad, s);
    let a = c + vec2(rad, rad) * 0.72;
    p.line_segment([a, r.max], Stroke::new(s.width + 0.8, s.color));
    (c, rad)
}

fn paint(p: &Painter, r: Rect, icon: Icon, s: Stroke) {
    let c = r.center();
    match icon {
        Icon::Open => {
            let pts = vec![
                pos2(r.left(), r.top() + 2.0),
                pos2(r.left() + 5.0, r.top() + 2.0),
                pos2(r.left() + 7.0, r.top() + 4.0),
                pos2(r.right(), r.top() + 4.0),
                pos2(r.right(), r.bottom()),
                pos2(r.left(), r.bottom()),
            ];
            p.add(Shape::closed_line(pts, s));
            p.line_segment(
                [
                    pos2(r.left(), r.top() + 7.0),
                    pos2(r.right(), r.top() + 7.0),
                ],
                s,
            );
        }
        Icon::Search => {
            magnifier(p, r, s);
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            let (mc, rad) = magnifier(p, r, s);
            let h = rad * 0.55;
            p.line_segment([mc - vec2(h, 0.0), mc + vec2(h, 0.0)], s);
            if icon == Icon::ZoomIn {
                p.line_segment([mc - vec2(0.0, h), mc + vec2(0.0, h)], s);
            }
        }
        Icon::Fit => {
            let l = 4.0;
            for (corner, dx, dy) in [
                (r.left_top(), 1.0, 1.0),
                (r.right_top(), -1.0, 1.0),
                (r.left_bottom(), 1.0, -1.0),
                (r.right_bottom(), -1.0, -1.0),
            ] {
                p.add(Shape::line(
                    vec![
                        corner + vec2(dx * l, 0.0),
                        corner,
                        corner + vec2(0.0, dy * l),
                    ],
                    s,
                ));
            }
            p.rect_stroke(r.shrink(4.0), 1.0, s, egui::StrokeKind::Middle);
        }
        Icon::RotateLeft | Icon::RotateRight => {
            let rad = r.width() * 0.45;
            let pi = std::f32::consts::PI;
            let pts = arc(c, rad, 0.35 * pi, 1.85 * pi);
            let (tip, prev) = if icon == Icon::RotateLeft {
                (pts[pts.len() - 1], pts[pts.len() - 2])
            } else {
                (pts[0], pts[1])
            };
            p.add(Shape::line(pts, s));
            arrow_head(p, tip + (tip - prev) * 1.5, tip - prev, s);
        }
        Icon::FlipVertical => {
            // Two arrows, up and down: turned over top to bottom.
            let (a, b, d) = (pos2(c.x, r.top()), pos2(c.x, r.bottom()), vec2(3.5, 0.0));
            p.line_segment([a - d, b - d], s);
            arrow_head(p, b - d, b - a, s);
            p.line_segment([a + d, b + d], s);
            arrow_head(p, a + d, a - b, s);
        }
        Icon::Mirror => {
            p.add(Shape::dashed_line(
                &[pos2(c.x, r.top()), pos2(c.x, r.bottom())],
                s,
                2.0,
                2.0,
            ));
            p.add(Shape::closed_line(
                vec![
                    pos2(c.x - 2.0, r.top() + 2.0),
                    pos2(r.left(), r.bottom()),
                    pos2(c.x - 2.0, r.bottom()),
                ],
                s,
            ));
            p.add(Shape::convex_polygon(
                vec![
                    pos2(c.x + 2.0, r.top() + 2.0),
                    pos2(c.x + 2.0, r.bottom()),
                    pos2(r.right(), r.bottom()),
                ],
                s.color.gamma_multiply(0.5),
                s,
            ));
        }
        Icon::Panel => {
            p.rect_stroke(r, 1.5, s, egui::StrokeKind::Middle);
            let x = r.right() - r.width() * 0.38;
            p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], s);
            for i in 0..3 {
                let y = r.top() + 3.5 + i as f32 * 3.0;
                p.line_segment(
                    [pos2(x + 2.0, y), pos2(r.right() - 2.0, y)],
                    Stroke::new(1.0, s.color),
                );
            }
        }
        Icon::Back | Icon::Forward => {
            let dx = r.width() * 0.22;
            let dy = r.height() * 0.4;
            let x = if icon == Icon::Back {
                c.x - dx
            } else {
                c.x + dx
            };
            let back = if icon == Icon::Back { 1.0 } else { -1.0 };
            p.add(Shape::line(
                vec![
                    pos2(x + back * dx * 2.0, c.y - dy),
                    pos2(x, c.y),
                    pos2(x + back * dx * 2.0, c.y + dy),
                ],
                Stroke::new(s.width + 0.3, s.color),
            ));
        }
        Icon::Schematic => {
            let page = Rect::from_min_max(
                pos2(r.left() + 1.5, r.top()),
                pos2(r.right() - 1.5, r.bottom()),
            );
            p.rect_stroke(page, 1.0, s, egui::StrokeKind::Middle);
            // A resistor zigzag between two leads.
            let y = c.y;
            let x0 = page.left() + 2.0;
            let x1 = page.right() - 2.0;
            let w = (x1 - x0) / 6.0;
            let mut pts = vec![pos2(x0, y), pos2(x0 + w, y)];
            for i in 0..4 {
                let dy = if i % 2 == 0 { -2.5 } else { 2.5 };
                pts.push(pos2(x0 + w * (1.5 + i as f32), y + dy));
            }
            pts.push(pos2(x1 - w, y));
            pts.push(pos2(x1, y));
            p.add(Shape::line(pts, Stroke::new(1.2, s.color)));
        }
        Icon::Ai => {
            // A rounded speech bubble with a tail at the bottom left...
            let b = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 3.5));
            p.rect_stroke(b, 3.5, s, egui::StrokeKind::Middle);
            p.add(Shape::line(
                vec![
                    pos2(b.left() + 3.0, b.bottom()),
                    pos2(b.left() + 2.0, r.bottom()),
                    pos2(b.left() + 7.0, b.bottom()),
                ],
                s,
            ));
            // ...holding a four-pointed spark.
            let k = b.center();
            let (l, w) = (b.height() * 0.36, 1.3);
            p.add(Shape::convex_polygon(
                vec![
                    k + vec2(0.0, -l),
                    k + vec2(w, -w),
                    k + vec2(l, 0.0),
                    k + vec2(w, w),
                    k + vec2(0.0, l),
                    k + vec2(-w, w),
                    k + vec2(-l, 0.0),
                    k + vec2(-w, -w),
                ],
                s.color,
                Stroke::NONE,
            ));
        }
        Icon::Help => {
            p.circle_stroke(c, r.width() * 0.5, s);
            p.text(
                c + vec2(0.0, 0.5),
                egui::Align2::CENTER_CENTER,
                "?",
                egui::FontId::proportional(r.height() * 0.85),
                s.color,
            );
        }
    }
}
