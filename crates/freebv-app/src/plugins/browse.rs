//! The registry part of the Plugins window: what each registry offers,
//! and the list of registries.

use egui::RichText;

use crate::settings::PluginSettings;
use crate::theme::Theme;

use super::install::Fetched;
use super::ui::PluginAction;

pub fn browse_ui(
    ui: &mut egui::Ui,
    catalog: &[Fetched],
    busy: bool,
    s: &PluginSettings,
    new_registry: &mut String,
    out: &mut Vec<PluginAction>,
) {
    let theme = Theme::of(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Available").strong());
        if busy {
            ui.spinner();
        } else if ui.small_button("Refresh").clicked() {
            out.push(PluginAction::RefreshRegistries);
        }
    });
    if catalog.is_empty() && !busy {
        ui.label(
            RichText::new("Refresh to see the plugins your registries offer.")
                .small()
                .weak(),
        );
    }
    for f in catalog {
        let index = match &f.index {
            Ok(i) => i,
            Err(e) => {
                ui.label(
                    RichText::new(format!("{}: {e}", f.url))
                        .small()
                        .color(theme.danger),
                );
                continue;
            }
        };
        ui.label(RichText::new(&index.name).small().strong());
        for d in &f.dropped {
            ui.label(RichText::new(format!("Left out: {d}")).small().weak());
        }
        if index.plugins.is_empty() {
            ui.label(RichText::new("No plugins yet.").small().weak());
        }
        for e in &index.plugins {
            let Some(latest) = e.latest() else { continue };
            ui.horizontal(|ui| {
                ui.label(RichText::new(&e.name).strong());
                ui.label(RichText::new(format!("{} by {}", latest.version, e.publisher)).small());
                if !super::Plugins::runs_here(e.kind) {
                    ui.label(RichText::new("server plugin").small().weak());
                } else if s.installed.contains_key(&e.id) {
                    ui.label(RichText::new("installed").small().weak());
                } else if ui.small_button("Install…").clicked() {
                    out.push(PluginAction::InstallFromRegistry(
                        f.url.clone(),
                        e.id.clone(),
                    ));
                }
            });
            if !e.description.is_empty() {
                ui.label(RichText::new(&e.description).small().weak());
            }
        }
    }
    ui.separator();
    egui::CollapsingHeader::new(RichText::new("Registries").small())
        .id_salt("plugin-registries")
        .show(ui, |ui| {
            for url in &s.registries {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(url).small().monospace());
                    if ui.small_button("Remove").clicked() {
                        out.push(PluginAction::RemoveRegistry(url.clone()));
                    }
                });
            }
            ui.label(
                RichText::new(
                    "Add only registries you trust. Every plugin still shows its install screen.",
                )
                .small()
                .weak(),
            );
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(new_registry).hint_text("https://…/index.json"));
                let ok = new_registry.starts_with("https://") && new_registry.len() > 12;
                if ui.add_enabled(ok, egui::Button::new("Add")).clicked() {
                    out.push(PluginAction::AddRegistry(std::mem::take(new_registry)));
                }
            });
        });
}
