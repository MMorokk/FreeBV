//! A plugin's panels and overlay inside the app: its declarative widgets
//! drawn with egui inside a frame that names the plugin, and its shapes
//! drawn over the board in theme colours.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use egui::RichText;
use freebv_core::{Point, Side};
use freebv_plugin_host::wit::{self, Input, Tone, Widget};

use crate::ext::overlay::{DrawList, Overlay, Shape};
use crate::ext::panels::{Panel, PanelCtx};
use crate::render::Palette;
use crate::scene::Scene;
use crate::theme::Theme;

use super::runner::{Msg, Shared};

/// Rows of a table shown at most.
const MAX_ROWS: usize = 1000;

fn lock(m: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One panel of a plugin, as a window.
pub struct PluginPanel {
    /// `<plugin>/<panel>`.
    pub id: String,
    /// The plugin's own panel id.
    pub panel: String,
    /// `<panel title> (<plugin name>)`: a plugin cannot pass as FreeBV.
    pub title: String,
    pub plugin_name: String,
    pub shared: Arc<Mutex<Shared>>,
    pub tx: Sender<Msg>,
    /// Text being typed, by widget id, so typing never waits on the plugin.
    edits: HashMap<String, Typed>,
}

/// A text box: what is in it, and the value the plugin last gave it.
struct Typed {
    text: String,
    given: String,
}

impl PluginPanel {
    pub fn new(
        plugin: &str,
        plugin_name: &str,
        panel: &wit::PanelInfo,
        shared: Arc<Mutex<Shared>>,
        tx: Sender<Msg>,
    ) -> PluginPanel {
        PluginPanel {
            id: format!("{plugin}/{}", panel.id),
            panel: panel.id.clone(),
            title: format!("{} ({plugin_name})", panel.title),
            plugin_name: plugin_name.to_owned(),
            shared,
            tx,
            edits: HashMap::new(),
        }
    }
}

impl Panel for PluginPanel {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn default_size(&self) -> Option<egui::Vec2> {
        Some(egui::vec2(340.0, 420.0))
    }

    fn ui(&mut self, ui: &mut egui::Ui, _cx: &mut PanelCtx<'_>) {
        let theme = Theme::of(ui);
        let (widgets, error) = {
            let s = lock(&self.shared);
            let w = s.panels.get(&self.panel).cloned().unwrap_or_default();
            let err = if s.disabled {
                Some("Turned off after repeated faults. Reload it from Plugins.".to_owned())
            } else {
                s.last_error.clone()
            };
            (w, err)
        };
        ui.label(
            RichText::new(format!("Plugin: {}", self.plugin_name))
                .small()
                .color(theme.accent),
        );
        if let Some(e) = error {
            ui.label(RichText::new(e).small().color(theme.danger));
        }
        ui.separator();
        let mut inputs = Vec::new();
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut i = 0;
                widgets_ui(ui, &widgets, &mut i, &mut self.edits, &mut inputs, 0);
            });
        for input in inputs {
            let _ = self.tx.send(Msg::Input(self.panel.clone(), input));
        }
    }
}

/// Draws `ws` from `*i` until the matching end marker (or the end).
fn widgets_ui(
    ui: &mut egui::Ui,
    ws: &[Widget],
    i: &mut usize,
    edits: &mut HashMap<String, Typed>,
    out: &mut Vec<Input>,
    depth: usize,
) {
    while let Some(w) = ws.get(*i) {
        *i += 1;
        match w {
            Widget::EndRow | Widget::EndGroup if depth > 0 => return,
            Widget::EndRow | Widget::EndGroup => {}
            Widget::BeginRow => {
                ui.horizontal_wrapped(|ui| widgets_ui(ui, ws, i, edits, out, depth + 1));
            }
            Widget::BeginGroup(title) => {
                let start = *i;
                let r = egui::CollapsingHeader::new(title.as_str())
                    .id_salt(("plugin-group", start))
                    .default_open(true)
                    .show(ui, |ui| widgets_ui(ui, ws, i, edits, out, depth + 1));
                if r.body_returned.is_none() {
                    // Collapsed: skip to the end of the group.
                    skip_group(ws, i);
                }
            }
            Widget::Heading(t) => {
                ui.label(RichText::new(t).strong());
            }
            Widget::Label(t) => {
                ui.label(t);
            }
            Widget::Monospace(t) => {
                ui.monospace(t);
            }
            Widget::Hint(t) => {
                ui.label(RichText::new(t).small().weak());
            }
            Widget::Value(kv) => {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&kv.key).weak());
                    ui.label(&kv.value);
                });
            }
            Widget::Separator => {
                ui.separator();
            }
            Widget::Button(b) => {
                if ui.button(&b.label).clicked() {
                    out.push(Input::Clicked(b.id.clone()));
                }
            }
            Widget::TextInput(t) => {
                let e = edits.entry(t.id.clone()).or_insert_with(|| Typed {
                    text: t.value.clone(),
                    given: t.value.clone(),
                });
                let r = ui.add(egui::TextEdit::singleline(&mut e.text).hint_text(&t.hint));
                if r.changed() {
                    out.push(Input::Text((t.id.clone(), e.text.clone())));
                }
                // A new value from the plugin (it cleared the box, say)
                // shows once the user is no longer typing in it.
                if !r.has_focus() && e.given != t.value {
                    e.text.clone_from(&t.value);
                    e.given.clone_from(&t.value);
                }
            }
            Widget::Checkbox(c) => {
                let mut v = c.checked;
                if ui.checkbox(&mut v, &c.label).changed() {
                    out.push(Input::Checked((c.id.clone(), v)));
                }
            }
            Widget::Progress(p) => {
                ui.add(egui::ProgressBar::new(p.clamp(0.0, 1.0)));
            }
            Widget::Table(t) => table_ui(ui, t, out),
        }
    }
}

fn skip_group(ws: &[Widget], i: &mut usize) {
    let mut depth = 1;
    while let Some(w) = ws.get(*i) {
        *i += 1;
        match w {
            Widget::BeginGroup(_) | Widget::BeginRow => depth += 1,
            Widget::EndGroup | Widget::EndRow => {
                depth -= 1;
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

fn table_ui(ui: &mut egui::Ui, t: &wit::Table, out: &mut Vec<Input>) {
    egui::Grid::new(("plugin-table", t.id.as_str()))
        .striped(true)
        .show(ui, |ui| {
            for c in &t.columns {
                ui.label(RichText::new(c).strong());
            }
            ui.end_row();
            for (n, row) in t.rows.iter().take(MAX_ROWS).enumerate() {
                for cell in row.iter().take(t.columns.len().max(1)) {
                    if t.clickable {
                        if ui.selectable_label(false, cell).clicked() {
                            out.push(Input::Row((t.id.clone(), n as u32)));
                        }
                    } else {
                        ui.label(cell);
                    }
                }
                ui.end_row();
            }
        });
    if t.rows.len() > MAX_ROWS {
        ui.label(RichText::new(format!("{} more rows not shown", t.rows.len() - MAX_ROWS)).small());
    }
}

/// A plugin's overlay.
pub struct PluginOverlay {
    pub id: String,
    pub shared: Arc<Mutex<Shared>>,
}

pub fn tone(t: Tone, pal: &Palette) -> egui::Color32 {
    match t {
        Tone::Accent => pal.marker,
        Tone::Highlight => pal.part_highlight,
        Tone::Ok => pal.reading_good,
        Tone::Warn => pal.reading_off,
        Tone::Error => pal.reading_bad,
        Tone::Info => pal.net_web,
        Tone::Muted => pal.silk,
    }
}

fn pt(p: wit::Point) -> Option<Point> {
    (p.x.is_finite() && p.y.is_finite()).then(|| Point::new(p.x, p.y))
}

fn side(s: Option<wit::Side>) -> Option<Side> {
    s.map(|s| match s {
        wit::Side::Top => Side::Top,
        wit::Side::Bottom => Side::Bottom,
        wit::Side::Both => Side::Both,
    })
}

/// Turns a plugin's shapes into the app's draw list; non-finite points and
/// sizes are dropped, widths and text kept to sane sizes.
pub fn draw_list(draws: &[wit::Draw], pal: &Palette, out: &mut DrawList) {
    for d in draws {
        let color = tone(d.tone, pal);
        let shape = match &d.shape {
            wit::Shape::Line((a, b, w)) => match (pt(*a), pt(*b)) {
                (Some(a), Some(b)) => Shape::Line {
                    a,
                    b,
                    width_px: if w.is_finite() {
                        w.clamp(0.5, 8.0)
                    } else {
                        1.0
                    },
                    color,
                },
                _ => continue,
            },
            wit::Shape::Circle((c, r, filled)) => match pt(*c) {
                Some(center) if r.is_finite() && *r > 0.0 => Shape::Circle {
                    center,
                    radius: *r,
                    fill: if *filled {
                        color.gamma_multiply(0.35)
                    } else {
                        egui::Color32::TRANSPARENT
                    },
                    stroke: color,
                },
                _ => continue,
            },
            wit::Shape::Polygon(p) => {
                let points: Option<Vec<Point>> = p.iter().map(|p| pt(*p)).collect();
                match points {
                    Some(points) if points.len() >= 2 => Shape::Polygon {
                        points,
                        width_px: 1.5,
                        color,
                    },
                    _ => continue,
                }
            }
            wit::Shape::Text((at, text)) => match pt(*at) {
                Some(at) => Shape::Text {
                    at,
                    text: text.chars().take(200).collect(),
                    size_px: 13.0,
                    color,
                },
                None => continue,
            },
            wit::Shape::Badge((at, text)) => match pt(*at) {
                Some(at) => Shape::Badge {
                    at,
                    text: text.chars().take(80).collect(),
                    size_px: 12.0,
                    lift_px: 10.0,
                    fill: color,
                    color: pal.background,
                },
                None => continue,
            },
        };
        out.push(side(d.side), shape);
    }
}

impl Overlay for PluginOverlay {
    fn id(&self) -> &str {
        &self.id
    }

    fn draw(&self, _scene: &Scene, pal: &Palette, out: &mut DrawList) {
        draw_list(&lock(&self.shared).overlay, pal, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_rows_and_inputs() {
        use wit::{Button, KeyValue, TextInput};
        let ws = vec![
            Widget::Heading("H".into()),
            Widget::BeginGroup("G".into()),
            Widget::BeginRow,
            Widget::Button(Button {
                id: "b".into(),
                label: "B".into(),
            }),
            Widget::EndRow,
            Widget::Value(KeyValue {
                key: "k".into(),
                value: "v".into(),
            }),
            Widget::EndGroup,
            // Stray end markers are ignored.
            Widget::EndRow,
            Widget::TextInput(TextInput {
                id: "t".into(),
                value: "x".into(),
                hint: String::new(),
            }),
        ];
        let ctx = egui::Context::default();
        let mut edits = HashMap::new();
        let mut out = Vec::new();
        let mut o = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut i = 0;
            widgets_ui(ui, &ws, &mut i, &mut edits, &mut out, 0);
            assert_eq!(i, ws.len());
        });
        o.textures_delta.clear();
        assert_eq!(edits["t"].text, "x");

        // Typed text stays while the plugin says nothing new, and gives
        // way to a new value, such as a box cleared after "Add".
        let mut show = |value: &str, edits: &mut HashMap<String, Typed>| {
            let ws = [Widget::TextInput(TextInput {
                id: "t".into(),
                value: value.into(),
                hint: String::new(),
            })];
            let mut o = ctx.run_ui(egui::RawInput::default(), |ui| {
                widgets_ui(ui, &ws, &mut 0, edits, &mut out, 0);
            });
            o.textures_delta.clear();
        };
        edits.get_mut("t").unwrap().text = "typed".into();
        show("x", &mut edits);
        assert_eq!(edits["t"].text, "typed");
        show("", &mut edits);
        assert_eq!(edits["t"].text, "");
    }

    #[test]
    fn bad_shapes_are_dropped() {
        let pal = Palette::dark();
        let p = |x| wit::Point { x, y: 0.0 };
        let draws = vec![
            wit::Draw {
                side: None,
                tone: Tone::Accent,
                shape: wit::Shape::Line((p(0.0), p(f64::NAN), 1.0)),
            },
            wit::Draw {
                side: Some(wit::Side::Top),
                tone: Tone::Error,
                shape: wit::Shape::Circle((p(1.0), -3.0, true)),
            },
            wit::Draw {
                side: None,
                tone: Tone::Ok,
                shape: wit::Shape::Badge((p(1.0), "ok".into())),
            },
        ];
        let mut out = DrawList::default();
        draw_list(&draws, &pal, &mut out);
        assert_eq!(out.shapes.len(), 1);
    }
}
