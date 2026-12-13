//! Plugins a server lists in its info: what runs on the server, and app
//! plugins it offers or requires. Installing one goes through FreeBV's own
//! install screen; the server never grants anything.

use std::collections::BTreeMap;

use egui::RichText;
use freebv_client::api::info::PluginRef;
use freebv_plugin_host::Permission;

/// What a permission means, in the words the install screen uses.
fn describe(p: &str) -> String {
    Permission::parse(p).map_or_else(|| p.to_owned(), |p| p.describe())
}

/// Whether `installed` (id → version) already has this version or newer.
pub fn is_installed(p: &PluginRef, installed: &BTreeMap<String, String>) -> bool {
    use freebv_plugin_host::registry::version_key;
    installed
        .get(&p.id)
        .is_some_and(|v| version_key(v) >= version_key(&p.version))
}

/// Required app plugins not installed yet.
pub fn missing_required<'a>(
    list: &'a [PluginRef],
    installed: &BTreeMap<String, String>,
) -> Vec<&'a PluginRef> {
    list.iter()
        .filter(|p| p.required && p.kind != "server" && !is_installed(p, installed))
        .collect()
}

/// The plugins section of a server's page. Returns the plugin the user
/// asked to install.
pub fn plugins_ui(
    ui: &mut egui::Ui,
    list: &[PluginRef],
    installed: &BTreeMap<String, String>,
) -> Option<PluginRef> {
    if list.is_empty() {
        return None;
    }
    let mut want = None;
    let missing = missing_required(list, installed);
    if !missing.is_empty() {
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "This server needs {} plugin{} in FreeBV. You choose what each may do before \
                 it is installed.",
                missing.len(),
                if missing.len() == 1 { "" } else { "s" }
            ))
            .color(ui.visuals().warn_fg_color),
        );
    }
    egui::CollapsingHeader::new(format!("Plugins ({})", list.len()))
        .id_salt("server-plugins")
        .default_open(!missing.is_empty())
        .show(ui, |ui| {
            for p in list {
                let name = if p.name.is_empty() { &p.id } else { &p.name };
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(name).strong());
                    ui.label(RichText::new(&p.version).weak());
                    if p.kind == "server" {
                        ui.label(RichText::new("runs on the server").weak());
                    } else {
                        if p.required {
                            ui.label(RichText::new("required").color(ui.visuals().warn_fg_color));
                        }
                        if is_installed(p, installed) {
                            ui.label(RichText::new("installed").weak());
                        } else if ui
                            .button(if installed.contains_key(&p.id) {
                                "Update…"
                            } else {
                                "Review and install…"
                            })
                            .clicked()
                        {
                            want = Some(p.clone());
                        }
                    }
                    if p.source.starts_with("https://") {
                        ui.hyperlink_to("source", &p.source);
                    }
                });
                let what = if p.kind == "server" {
                    "On this server it may:"
                } else {
                    "It asks to:"
                };
                if !p.permissions.is_empty() {
                    ui.label(RichText::new(what).small().weak());
                    for perm in &p.permissions {
                        ui.label(RichText::new(format!("  • {}", describe(perm))).small());
                    }
                }
                ui.add_space(2.0);
            }
        });
    want
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: &str, version: &str, kind: &str, required: bool) -> PluginRef {
        PluginRef {
            id: id.into(),
            version: version.into(),
            hash: String::new(),
            required,
            name: id.into(),
            kind: kind.into(),
            key: String::new(),
            source: String::new(),
            permissions: vec!["board.read".into()],
        }
    }

    #[test]
    fn required_plugins_count_until_installed() {
        let list = [
            r("hello", "0.2.0", "viewer", true),
            r("guard", "0.1.0", "server", false),
            r("extra", "1.0.0", "viewer", false),
        ];
        let mut have = BTreeMap::new();
        assert_eq!(missing_required(&list, &have).len(), 1);
        have.insert("hello".to_owned(), "0.1.0".to_owned());
        assert_eq!(missing_required(&list, &have).len(), 1, "older version");
        have.insert("hello".to_owned(), "0.2.0".to_owned());
        assert!(missing_required(&list, &have).is_empty());
    }
}
