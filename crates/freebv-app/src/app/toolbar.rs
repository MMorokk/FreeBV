//! The toolbar under the menus: file and navigation, search, view,
//! side and orientation, hidden parts, and on the right the panes.

use super::*;
use crate::icons::{toggle, Icon};

impl FreeBv {
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        let loaded = self.scene.is_some();
        let labels = self.settings.toolbar_labels;
        let mut acts = Vec::new();
        // Tooltips name the keys the key map really has, as the platform
        // writes them (Ctrl+O, ⌘O).
        let ctx = ui.ctx().clone();
        let keys = &self.settings.keys.clone();
        let tip = |label: &str, cmd: Command| keys.tip(&ctx, label, cmd);
        let label = |l: &'static str| labels.then_some(l);
        let tool = |acts: &mut Vec<Action>,
                    ui: &mut egui::Ui,
                    icon: Icon,
                    l: &'static str,
                    tip: &str,
                    act: Action| {
            if toggle(ui, icon, label(l), tip, false).clicked() {
                acts.push(act);
            }
        };
        ui.spacing_mut().item_spacing.x = 3.0;

        // File and navigation.
        tool(
            &mut acts,
            ui,
            Icon::Open,
            "Open",
            &tip("Open board", Command::Open),
            Action::OpenDialog,
        );
        let (can_back, can_fwd) = (self.nav.can_back(), self.nav.can_forward());
        ui.add_enabled_ui(loaded && can_back, |ui| {
            tool(
                &mut acts,
                ui,
                Icon::Back,
                "Back",
                &tip("Back", Command::Back),
                Action::Navigate(-1),
            );
        });
        ui.add_enabled_ui(loaded && can_fwd, |ui| {
            let t = tip("Forward", Command::Forward);
            tool(
                &mut acts,
                ui,
                Icon::Forward,
                "Forward",
                &t,
                Action::Navigate(1),
            );
        });
        ui.separator();
        let zs = self.settings.zoom_step;
        ui.add_enabled_ui(loaded, |ui| {
            // Search.
            let t = tip("Find part, net or pin", Command::Search);
            tool(
                &mut acts,
                ui,
                Icon::Search,
                "Search",
                &t,
                Action::ShowSearch,
            );
            ui.separator();
            // View.
            tool(
                &mut acts,
                ui,
                Icon::Fit,
                "Fit",
                &tip("Fit board", Command::Fit),
                Action::Fit,
            );
            let t = tip("Zoom in", Command::ZoomIn);
            tool(&mut acts, ui, Icon::ZoomIn, "Zoom In", &t, Action::Zoom(zs));
            let t = tip("Zoom out", Command::ZoomOut);
            tool(
                &mut acts,
                ui,
                Icon::ZoomOut,
                "Zoom Out",
                &t,
                Action::Zoom(1.0 / zs),
            );
            let t = tip("Rotate left", Command::RotateLeft);
            tool(
                &mut acts,
                ui,
                Icon::RotateLeft,
                "Rotate Left",
                &t,
                Action::Rotate(1),
            );
            let t = tip("Rotate right", Command::RotateRight);
            tool(
                &mut acts,
                ui,
                Icon::RotateRight,
                "Rotate Right",
                &t,
                Action::Rotate(-1),
            );
        });
        ui.separator();
        ui.add_enabled_ui(loaded, |ui| {
            // Side and orientation.
            let flip_keys = match keys.hint(&ctx, Command::Flip) {
                k if k.is_empty() => "middle click".to_string(),
                k => format!("{k} or middle click"),
            };
            let items = [
                (
                    SideView::Top,
                    SideView::Top.label(),
                    format!("Show the top side ({flip_keys} flips)"),
                ),
                (
                    SideView::Bottom,
                    SideView::Bottom.label(),
                    format!("Show the bottom side ({flip_keys} flips)"),
                ),
                (
                    SideView::Both,
                    SideView::Both.label(),
                    tip("Both sides side by side (butterfly)", Command::Butterfly),
                ),
            ];
            let current = if loaded { Some(self.side_view()) } else { None };
            if let Some(v) = segmented(ui, current, &items) {
                acts.push(Action::ShowView(v));
            }
            let t = tip(
                "Flip vertical: turn the board over top to bottom",
                Command::FlipVertical,
            );
            tool(
                &mut acts,
                ui,
                Icon::FlipVertical,
                "Flip Vertical",
                &t,
                Action::FlipVertical,
            );
            let t = tip("Mirror left and right", Command::Mirror);
            if toggle(
                ui,
                Icon::Mirror,
                label("Mirror"),
                &t,
                self.cam.mirror && loaded,
            )
            .clicked()
            {
                acts.push(Action::Mirror);
            }
        });
        ui.separator();
        // Display: what hidden parts do, in words.
        ui.add_enabled_ui(loaded, |ui| {
            let mode = &mut self.settings.hidden_mode;
            let key = keys.first_text(&ctx, Command::Hidden);
            let hint = if key.is_empty() {
                "Parts the Settings > General rules hide (mechanical, too large…)".to_string()
            } else {
                format!(
                    "Parts the Settings > General rules hide (mechanical, too large…). \
                     {key} cycles."
                )
            };
            egui::ComboBox::from_id_salt("hidden-parts")
                .selected_text(mode.label())
                .show_ui(ui, |ui| {
                    for m in HiddenMode::ALL {
                        ui.selectable_value(mode, m, m.short())
                            .on_hover_text(m.hint());
                    }
                })
                .response
                .on_hover_text(hint);
        });

        // The panes, on the right.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let t = keys.tip(&ctx, "Keyboard shortcuts", Command::Help);
            if toggle(ui, Icon::Help, label("Shortcuts"), &t, false).clicked() {
                acts.push(Action::ShowShortcuts);
            }
            ui.separator();
            ui.add_enabled_ui(loaded, |ui| {
                let on = self.settings.show_info_panel && loaded;
                let t = keys.tip(
                    &ctx,
                    "Inspector: details of the selection",
                    Command::Inspector,
                );
                if toggle(ui, Icon::Panel, label("Inspector"), &t, on).clicked() {
                    acts.push(Action::ToggleInspector);
                }
            });
            let sch_on = self.settings.schematic.show && self.sch.path.is_some();
            let t = if self.sch.path.is_some() {
                format!("Schematic pane: {}", self.sch.file_name())
            } else {
                "Open a PDF schematic".to_string()
            };
            if toggle(ui, Icon::Schematic, label("Schematic"), &t, sch_on).clicked() {
                if self.sch.path.is_some() {
                    acts.push(Action::ToggleSchematic);
                } else {
                    acts.push(Action::OpenSchematicDialog);
                }
            }
            let ai = crate::ai::PANEL_ID;
            let t = keys.tip(
                &ctx,
                "AI help: ask Claude about this board",
                Command::AiHelp,
            );
            if toggle(ui, Icon::Ai, label("AI Help"), &t, self.panels.is_open(ai)).clicked() {
                acts.push(Action::TogglePanel(ai.into()));
            }
        });
        self.actions.extend(acts);
    }
}

/// A segmented control: one choice of a few side by side in one frame,
/// the current one filled (`None`: none is). Returns the choice clicked.
pub(super) fn segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: Option<T>,
    items: &[(T, &str, String)],
) -> Option<T> {
    let mut picked = None;
    let v = ui.visuals().clone();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let pad = Vec2::new(10.0, 3.0);
    let galleys: Vec<_> = (items.iter())
        .map(|(_, l, _)| {
            ui.painter()
                .layout_no_wrap((*l).to_owned(), font.clone(), Color32::PLACEHOLDER)
        })
        .collect();
    let text_h = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max);
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + pad.x * 2.0).collect();
    let total = Vec2::new(widths.iter().sum(), (text_h + pad.y * 2.0).max(24.0));
    let (outer, _) = ui.allocate_exact_size(total, Sense::hover());
    let edge = egui::Stroke::new(1.0, v.widgets.inactive.fg_stroke.color.gamma_multiply(0.3));
    ui.painter().rect(
        outer,
        6.0,
        v.widgets.inactive.weak_bg_fill,
        edge,
        egui::StrokeKind::Inside,
    );
    let mut x = outer.left();
    for (i, ((value, _, tip), g)) in items.iter().zip(galleys).enumerate() {
        let r = ScreenRect::from_min_size(Pos2::new(x, outer.top()), Vec2::new(widths[i], total.y));
        x += widths[i];
        let resp = ui
            .interact(r, ui.scope_id().with(("segment", i)), Sense::click())
            .on_hover_text(tip.as_str());
        let on = current == Some(*value);
        let color = if on {
            ui.painter().rect(
                r.shrink(2.0),
                4.0,
                v.selection.bg_fill,
                egui::Stroke::new(1.0, v.selection.stroke.color.gamma_multiply(0.5)),
                egui::StrokeKind::Inside,
            );
            v.selection.stroke.color
        } else {
            if resp.hovered() {
                (ui.painter()).rect_filled(r.shrink(2.0), 4.0, v.widgets.hovered.weak_bg_fill);
            }
            v.widgets.inactive.fg_stroke.color
        };
        // A thin divider between two segments that are both off.
        let prev_on = i > 0 && current == Some(items[i - 1].0);
        if i > 0 && !on && !prev_on {
            let (t, b) = (r.top() + 6.0, r.bottom() - 6.0);
            (ui.painter()).line_segment([Pos2::new(r.left(), t), Pos2::new(r.left(), b)], edge);
        }
        ui.painter().galley(r.center() - g.size() / 2.0, g, color);
        if resp.clicked() && !on {
            picked = Some(*value);
        }
    }
    picked
}
