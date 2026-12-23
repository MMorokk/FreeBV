//! The Plugins window, the install (consent) screen and the developer
//! mode banner.

use egui::RichText;
use freebv_plugin_host::{Kind, Permission, Risk};

use crate::settings::PluginSettings;
use crate::theme::Theme;

use super::{dev_folder, Consent, Plugins, Running};

/// What the user did in the Plugins window, applied by the app.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginAction {
    DeveloperMode(bool),
    LoadFolder,
    Enable(String, bool),
    Grant(String, String, bool),
    Reload(String),
    Uninstall(String),
    RemoveData(String),
    Install,
    CancelInstall,
    /// Pick a `.fbvp` file and install it.
    InstallFile,
    RefreshRegistries,
    /// Registry URL and plugin id.
    InstallFromRegistry(String, String),
    /// Update to the registry's latest (consent first if it asks for more).
    Update(String),
    AutoUpdate(String, bool),
    AddRegistry(String),
    RemoveRegistry(String),
}

fn risk_text(r: Risk) -> &'static str {
    match r {
        Risk::Low => "low risk",
        Risk::Medium => "medium risk",
        Risk::High => "high risk",
    }
}

fn kind_text(k: Kind) -> &'static str {
    match k {
        Kind::Viewer => "Viewer plugin",
        Kind::Format => "Format plugin",
        Kind::Server => "Server plugin",
    }
}

/// The red banner shown while developer mode is on.
pub fn dev_banner(ui: &mut egui::Ui, out: &mut Vec<PluginAction>) {
    let theme = Theme::of(ui);
    egui::Frame::new()
        .fill(theme.danger)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Developer mode: unsigned plugins can run.")
                        .strong()
                        .color(theme.on_danger),
                );
                if ui.small_button("Turn off").clicked() {
                    out.push(PluginAction::DeveloperMode(false));
                }
            });
        });
}

/// The Plugins window.
pub fn window(
    ctx: &egui::Context,
    p: &mut Plugins,
    s: &PluginSettings,
    out: &mut Vec<PluginAction>,
) {
    if p.consent.is_some() {
        consent_window(ctx, p.consent.as_mut(), out);
    }
    if !p.window {
        return;
    }
    let mut open = true;
    egui::Window::new("Plugins")
        .open(&mut open)
        .default_width(460.0)
        .show(ctx, |ui| {
            let theme = Theme::of(ui);
            let mut dev = s.developer_mode;
            if ui
                .checkbox(&mut dev, "Developer mode")
                .on_hover_text("Run unsigned plugins from a folder on this computer")
                .changed()
            {
                out.push(PluginAction::DeveloperMode(dev));
            }
            ui.label(
                RichText::new(
                    "Plugins run in a sandbox and can only do what you allow below. \
                     Install signed plugins from a registry or a .fbvp file; developer \
                     mode also runs unsigned ones from a folder.",
                )
                .small()
                .weak(),
            );
            ui.horizontal(|ui| {
                if ui
                    .button("Install from file…")
                    .on_hover_text("A signed .fbvp package")
                    .clicked()
                {
                    out.push(PluginAction::InstallFile);
                }
                if s.developer_mode && ui.button("Load plugin folder…").clicked() {
                    out.push(PluginAction::LoadFolder);
                }
            });
            if let Some(n) = &p.notice {
                ui.label(RichText::new(n).color(theme.danger));
            }
            ui.separator();
            if s.installed.is_empty() {
                ui.label(RichText::new("No plugins installed.").weak());
            }
            egui::ScrollArea::vertical()
                .max_height(ui.ctx().content_rect().height() * 0.6)
                .show(ui, |ui| {
                    for (id, entry) in &s.installed {
                        plugin_ui(ui, p, s, id, entry, &theme, out);
                        ui.separator();
                    }
                    super::browse::browse_ui(
                        ui,
                        &p.catalog,
                        !p.tasks.is_empty(),
                        s,
                        &mut p.new_registry,
                        out,
                    );
                });
        });
    p.window = open;
}

fn plugin_ui(
    ui: &mut egui::Ui,
    p: &Plugins,
    s: &PluginSettings,
    id: &str,
    entry: &crate::settings::PluginEntry,
    theme: &Theme,
    out: &mut Vec<PluginAction>,
) {
    let l = p.loaded.get(id);
    let name = l.map_or(id, |l| l.manifest.name.as_str());
    ui.horizontal(|ui| {
        let mut on = entry.enabled;
        if ui.checkbox(&mut on, RichText::new(name).strong()).changed() {
            out.push(PluginAction::Enable(id.to_owned(), on));
        }
        ui.label(RichText::new(format!("{} · {id}", entry.version)).weak());
    });
    if let Some(l) = l {
        let m = &l.manifest;
        if !m.publisher.is_empty() {
            ui.label(
                RichText::new(format!(
                    "{} by {}, {} licence",
                    kind_text(m.kind),
                    m.publisher,
                    m.licence
                ))
                .small(),
            );
        }
        if !m.description.is_empty() {
            ui.label(RichText::new(&m.description).small().weak());
        }
    }
    if !entry.key.is_empty() {
        let from = match Plugins::registry_of(entry) {
            Some(url) => format!("from {url}"),
            None => "installed from a file".into(),
        };
        ui.label(
            RichText::new(format!(
                "Signed (key {}), {from}",
                freebv_plugin_host::package::key_id(&entry.key)
            ))
            .small()
            .weak(),
        );
    }
    if let Some(f) = dev_folder(entry) {
        ui.label(
            RichText::new(format!("Unsigned, from {}", f.display()))
                .small()
                .color(theme.danger),
        );
    }
    let status = match l.and_then(|l| l.running.as_ref()) {
        Some(Running::Viewer(r)) => {
            let sh = r.shared();
            if sh.disabled {
                format!(
                    "Turned off after {} faults: {}",
                    sh.faults,
                    sh.last_error.clone().unwrap_or_default()
                )
            } else if sh.loaded.is_none() {
                "Starting…".into()
            } else if let Some(Err(e)) = &sh.loaded {
                format!("Did not start: {e}")
            } else if let Some(e) = &sh.last_error {
                format!("Running; last problem: {e}")
            } else {
                "Running".into()
            }
        }
        Some(Running::Format(f)) => format!("Reads {} format(s)", f.formats().len()),
        None => match l.and_then(|l| l.error.as_ref()) {
            Some(e) => e.clone(),
            None if !entry.enabled => "Off".into(),
            None => "Not loaded".into(),
        },
    };
    ui.label(RichText::new(status).small());
    let asked: Vec<Permission> = l
        .map(|l| l.manifest.permissions.clone())
        .unwrap_or_default();
    if !asked.is_empty() {
        ui.label(RichText::new("May:").small());
        for perm in asked {
            let key = perm.to_string();
            let mut on = entry.granted.contains(&key);
            let label = format!("{} ({})", perm.describe(), risk_text(perm.risk()));
            if ui
                .checkbox(&mut on, RichText::new(label).small())
                .on_hover_text(&key)
                .changed()
            {
                out.push(PluginAction::Grant(id.to_owned(), key, on));
            }
        }
    }
    if let Some(Some(Running::Viewer(r))) = l.map(|l| l.running.as_ref()) {
        let logs = r.shared().logs.clone();
        if !logs.is_empty() {
            egui::CollapsingHeader::new(RichText::new("Log").small())
                .id_salt(("plugin-log", id))
                .show(ui, |ui| {
                    for line in logs.iter().rev().take(20) {
                        ui.label(RichText::new(&line.text).small().monospace());
                    }
                });
        }
    }
    if Plugins::registry_of(entry).is_some() {
        ui.horizontal(|ui| {
            if let Some(u) = p.updates.get(id) {
                use freebv_plugin_host::registry::UpdateState;
                match u {
                    UpdateState::Update(v) => {
                        if ui
                            .small_button(format!("Update to {}", v.version))
                            .clicked()
                        {
                            out.push(PluginAction::Update(id.to_owned()));
                        }
                    }
                    UpdateState::NeedsConsent(v, new) => {
                        if ui
                            .small_button(format!("Update to {}…", v.version))
                            .on_hover_text(format!("Asks for more: {}", new.join(", ")))
                            .clicked()
                        {
                            out.push(PluginAction::Update(id.to_owned()));
                        }
                    }
                    UpdateState::Revoked(why) => {
                        ui.label(
                            RichText::new(format!("Pulled from the registry: {why}"))
                                .small()
                                .color(theme.danger),
                        );
                    }
                    UpdateState::UpToDate => {
                        ui.label(RichText::new("Up to date").small().weak());
                    }
                }
            }
            let mut auto = entry.auto_update;
            if ui
                .checkbox(&mut auto, RichText::new("Update on its own").small())
                .on_hover_text("Only when the new version asks for nothing new")
                .changed()
            {
                out.push(PluginAction::AutoUpdate(id.to_owned(), auto));
            }
        });
    }
    ui.horizontal(|ui| {
        // A plugin turned off after faults says to reload it here.
        let stopped = matches!(
            l.and_then(|l| l.running.as_ref()),
            Some(Running::Viewer(r)) if r.shared().disabled
        );
        if (s.developer_mode || stopped) && ui.small_button("Reload").clicked() {
            out.push(PluginAction::Reload(id.to_owned()));
        }
        let used = p.storage(id).map_or(0, |st| st.used());
        if used > 0
            && ui
                .small_button(format!("Remove its data ({} KiB)", used.div_ceil(1024)))
                .clicked()
        {
            out.push(PluginAction::RemoveData(id.to_owned()));
        }
        if ui.small_button("Uninstall").clicked() {
            out.push(PluginAction::Uninstall(id.to_owned()));
        }
    });
}

/// The install screen: everything about the plugin, and each permission
/// with a tick box. Network permissions start unticked.
fn consent_window(ctx: &egui::Context, c: Option<&mut Consent>, out: &mut Vec<PluginAction>) {
    let Some(c) = c else { return };
    let m = &c.manifest;
    egui::Window::new("Install plugin")
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let theme = Theme::of(ui);
            ui.label(RichText::new(&m.name).heading());
            ui.label(format!(
                "{} {} by {}",
                kind_text(m.kind),
                m.version,
                m.publisher
            ));
            if let Some(old) = &c.replaces {
                ui.label(format!("Replaces version {old}"));
            }
            ui.label(format!("Licence: {}", m.licence));
            match &m.source {
                Some(src) => ui.label(format!("Source: {src}")),
                None => ui.label(RichText::new("No public source").weak()),
            };
            ui.label(RichText::new(&c.signature).color(theme.danger));
            ui.label(format!("Asked for by: {}", c.requested_by));
            if !m.description.is_empty() {
                ui.label(RichText::new(&m.description).weak());
            }
            ui.separator();
            if c.ticks.is_empty() {
                ui.label("It asks for no permissions.");
            } else {
                ui.label("It may:");
                for (perm, on) in &mut c.ticks {
                    let mut text =
                        RichText::new(format!("{} ({})", perm.describe(), risk_text(perm.risk())));
                    if perm.risk() == Risk::High {
                        text = text.color(theme.danger);
                    }
                    ui.checkbox(on, text).on_hover_text(perm.to_string());
                }
                ui.label(
                    RichText::new(
                        "You can change these later in Plugins. Anything unticked is refused.",
                    )
                    .small()
                    .weak(),
                );
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Install").clicked() {
                    out.push(PluginAction::Install);
                }
                if ui.button("Cancel").clicked() {
                    out.push(PluginAction::CancelInstall);
                }
            });
        });
}
