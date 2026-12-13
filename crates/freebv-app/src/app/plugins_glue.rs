//! Plugins in the main window: starting them, handing them events, and
//! applying what they and the Plugins window ask for.

use super::*;

use crate::plugins::ui::PluginAction;
use crate::plugins::{navigate_action, note_target, target_name, Ext};
use freebv_plugin_host::{NoteInfo, Request};

impl FreeBv {
    fn plugin_ext(&mut self) -> (&mut crate::plugins::Plugins, Ext<'_>) {
        (
            &mut self.plugins,
            Ext {
                panels: &mut self.panels,
                overlays: &mut self.overlays,
                commands: &mut self.commands,
            },
        )
    }

    pub(super) fn start_plugins(&mut self, ctx: &egui::Context) {
        let settings = self.settings.plugins.clone();
        let (p, mut ext) = self.plugin_ext();
        p.start_all(&settings, ctx, &mut ext);
    }

    fn restart_plugin(&mut self, ctx: &egui::Context, id: &str) {
        let settings = self.settings.plugins.clone();
        let (p, mut ext) = self.plugin_ext();
        p.start(id, &settings, ctx, &mut ext);
    }

    /// Once a frame: new registrations, requests, and the Plugins window.
    pub(super) fn plugins_frame(&mut self, ctx: &egui::Context) {
        let (p, mut ext) = self.plugin_ext();
        for (id, r) in p.poll(&mut ext) {
            self.plugin_request(ctx, &id, r);
        }
        let mut acts = std::mem::take(&mut self.plugin_acts);
        crate::plugins::ui::window(ctx, &mut self.plugins, &self.settings.plugins, &mut acts);
        for a in acts {
            self.plugin_action(ctx, a);
        }
    }

    pub(super) fn plugins_dispatch(&mut self, events: &[crate::ext::AppEvent]) {
        if self.plugins.loaded.is_empty() {
            return;
        }
        self.plugins
            .dispatch(events, self.scene.as_ref().map(|s| &s.board));
        self.send_notes_to_plugins();
    }

    fn send_notes_to_plugins(&mut self) {
        let notes = if self.scene.is_some() {
            (self.notes.state.records.live_notes())
                .filter_map(|n| {
                    Some(NoteInfo {
                        target: target_name(&n.target)?,
                        text: n.text.clone(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        self.plugins.set_notes(notes);
    }

    fn plugin_request(&mut self, ctx: &egui::Context, id: &str, r: Request) {
        match r {
            Request::Navigate(to) => {
                if let Some(scene) = &self.scene {
                    let acts = navigate_action(&scene.board, &to);
                    self.actions.extend(acts);
                }
            }
            Request::Clipboard(text) => {
                ctx.copy_text(text);
                let name = (self.plugins.loaded.get(id))
                    .map_or(id.to_owned(), |l| l.manifest.name.clone());
                self.toast(ctx, format!("Copied by plugin {name}"));
            }
            Request::AddNote(n) => {
                let Some(scene) = &self.scene else { return };
                let Some(target) = note_target(&scene.board, &n.target) else {
                    return;
                };
                if self.notes.state.add_note(target, &n.text).is_some() {
                    self.notes.rebuild_marks(scene);
                    self.notes.save();
                    self.send_notes_to_plugins();
                }
            }
        }
    }

    fn plugin_action(&mut self, ctx: &egui::Context, a: PluginAction) {
        let s = &mut self.settings.plugins;
        match a {
            PluginAction::DeveloperMode(on) => {
                s.developer_mode = on;
                self.start_plugins(ctx);
            }
            PluginAction::LoadFolder => {
                if self.headless {
                    return;
                }
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Plugin folder (with plugin.toml)")
                    .pick_folder()
                {
                    self.plugins.begin_install(dir, &self.settings.plugins);
                }
            }
            PluginAction::Enable(id, on) => {
                if let Some(e) = s.installed.get_mut(&id) {
                    e.enabled = on;
                }
                self.restart_plugin(ctx, &id);
            }
            PluginAction::Grant(id, perm, on) => {
                let Some(e) = s.installed.get_mut(&id) else {
                    return;
                };
                e.granted.retain(|g| *g != perm);
                if on {
                    e.granted.push(perm.clone());
                }
                // What a plugin adds to the app is set when it starts, so
                // these restart it; everything else applies at once.
                let structural = ["ui.panel", "ui.command", "board.annotate", "format.parse"];
                if structural.contains(&perm.as_str()) {
                    self.restart_plugin(ctx, &id);
                } else {
                    self.plugins.regrant(&id, &self.settings.plugins);
                }
            }
            PluginAction::Reload(id) => self.restart_plugin(ctx, &id),
            PluginAction::Uninstall(id) => {
                s.installed.remove(&id);
                let (p, mut ext) = self.plugin_ext();
                p.stop(&id, &mut ext);
            }
            PluginAction::RemoveData(id) => {
                if let Some(st) = self.plugins.storage(&id) {
                    if let Err(e) = st.clear() {
                        self.toast_error(ctx, format!("Could not remove the plugin's data: {e}"));
                    }
                }
                self.restart_plugin(ctx, &id);
            }
            PluginAction::Install => {
                if let Some(c) = self.plugins.consent.take() {
                    let id = self.plugins.finish_install(c, &mut self.settings.plugins);
                    self.restart_plugin(ctx, &id);
                }
            }
            PluginAction::CancelInstall => self.plugins.consent = None,
        }
    }

    #[cfg(test)]
    pub(super) fn plugin_action_for_test(&mut self, ctx: &egui::Context, id: &str) {
        self.plugin_action(ctx, PluginAction::Uninstall(id.to_owned()));
    }
}
