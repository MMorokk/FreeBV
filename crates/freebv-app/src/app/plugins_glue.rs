//! Plugins in the main window: starting them, handing them events, and
//! applying what they and the Plugins window ask for.

use super::*;

use crate::plugins::install;
use crate::plugins::ui::PluginAction;
use crate::plugins::{navigate_action, note_target, target_name, Ext};
use freebv_plugin_host::registry::{update_state, UpdateState};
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

    /// Tells plugins about to start what is on screen.
    fn plugins_catch_up(&mut self) {
        let Some(scene) = &self.scene else { return };
        let s = &self.sel;
        let sel = crate::ext::SelectionInfo::new(&scene.board, s.net, s.pin, &s.parts);
        let notes = self.plugin_notes();
        (self.plugins).catch_up(&scene.board, &scene.format, &sel, notes);
    }

    pub(super) fn start_plugins(&mut self, ctx: &egui::Context) {
        self.plugins_catch_up();
        let settings = self.settings.plugins.clone();
        let (p, mut ext) = self.plugin_ext();
        p.start_all(&settings, ctx, &mut ext);
    }

    fn restart_plugin(&mut self, ctx: &egui::Context, id: &str) {
        self.plugins_catch_up();
        let settings = self.settings.plugins.clone();
        let (p, mut ext) = self.plugin_ext();
        p.start(id, &settings, ctx, &mut ext);
    }

    /// Once a frame: new registrations, requests, and the Plugins window.
    pub(super) fn plugins_frame(&mut self, ctx: &egui::Context) {
        self.poll_plugin_tasks(ctx);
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

    /// Registry fetches and downloads that finished.
    fn poll_plugin_tasks(&mut self, ctx: &egui::Context) {
        let mut done = Vec::new();
        self.plugins.tasks.retain(|t| match t.try_recv() {
            Ok(d) => {
                done.push(d);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for d in done {
            match d {
                install::Done::Registries(list) => {
                    self.plugins.catalog = list;
                    self.check_plugin_updates(ctx);
                }
                install::Done::Package {
                    url,
                    entry,
                    version,
                    result,
                    auto,
                } => {
                    let name = (self.plugins.catalog.iter())
                        .find(|f| f.url == url)
                        .and_then(|f| f.index.as_ref().ok())
                        .map_or(url.clone(), |i| i.name.clone());
                    let r = result.and_then(|bytes| {
                        install::from_registry(
                            &bytes,
                            &url,
                            &name,
                            &entry,
                            &version,
                            &self.settings.plugins,
                        )
                    });
                    match r {
                        // Same permissions as before: no new consent needed.
                        Ok((c, pending)) if auto => self.accept_package(ctx, &c, &pending),
                        Ok((c, pending)) => {
                            self.plugins.consent = Some(c);
                            self.plugins.pending = Some(pending);
                            self.plugins.notice = None;
                        }
                        Err(e) => self.plugins.notice = Some(e),
                    }
                }
                install::Done::ServerPackage {
                    address,
                    server_name,
                    plugin,
                    result,
                } => {
                    let r = result.and_then(|bytes| {
                        install::from_server(
                            &bytes,
                            &address,
                            &server_name,
                            &plugin,
                            &self.settings.plugins,
                        )
                    });
                    match r {
                        Ok((c, pending)) => {
                            self.plugins.consent = Some(c);
                            self.plugins.pending = Some(pending);
                            self.plugins.notice = None;
                        }
                        Err(e) => self.plugins.notice = Some(e),
                    }
                    self.plugins.window = true;
                }
            }
        }
    }

    /// Plugins the Servers window asked for, and plugins of servers taken
    /// off the list (they go with the server).
    pub(super) fn server_plugin_requests(&mut self, ctx: &egui::Context) {
        self.servers.installed_plugins = (self.settings.plugins.installed.iter())
            .map(|(id, e)| (id.clone(), e.version.clone()))
            .collect();
        if let Some((server, plugin)) = self.servers.want_plugin.take() {
            let t = install::download_from_server(&server, plugin, ctx.clone());
            self.plugins.tasks.push(t);
        }
        for address in std::mem::take(&mut self.servers.removed) {
            let source = format!("{}{address}", install::SERVER_PREFIX);
            let ids: Vec<String> = (self.settings.plugins.installed.iter())
                .filter(|(_, e)| e.source == source)
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                self.plugin_action(ctx, PluginAction::Uninstall(id));
            }
        }
    }

    fn refresh_registries(&mut self, ctx: &egui::Context) {
        let urls = self.settings.plugins.registries.clone();
        if !urls.is_empty() && !self.headless {
            let t = install::fetch_registries(urls, ctx.clone());
            self.plugins.tasks.push(t);
        }
    }

    /// Fetches the registries at start when a plugin came from one and
    /// update checks are on.
    pub(super) fn plugins_startup_check(&mut self, ctx: &egui::Context) {
        let any = (self.settings.plugins.installed.values())
            .any(|e| crate::plugins::Plugins::registry_of(e).is_some());
        if any && self.settings.updates.check_on_startup {
            self.refresh_registries(ctx);
        }
    }

    /// After a refresh: revoked versions are turned off, updates offered
    /// (or installed, for plugins set to update on their own).
    fn check_plugin_updates(&mut self, ctx: &egui::Context) {
        let mut states = std::collections::BTreeMap::new();
        for (id, e) in &self.settings.plugins.installed {
            let Some(url) = crate::plugins::Plugins::registry_of(e) else {
                continue;
            };
            let Some((_, entry)) = self.plugins.catalog_entry(id, url) else {
                continue;
            };
            let mut known = e.granted.clone();
            if let Some(l) = self.plugins.loaded.get(id) {
                known.extend(l.manifest.permissions.iter().map(|p| p.to_string()));
            }
            states.insert(id.clone(), update_state(entry, &e.version, &known));
        }
        for (id, st) in &states {
            match st {
                UpdateState::Revoked(why) => {
                    let name = (self.plugins.loaded.get(id))
                        .map_or(id.clone(), |l| l.manifest.name.clone());
                    if let Some(e) = self.settings.plugins.installed.get_mut(id) {
                        if e.enabled {
                            e.enabled = false;
                            self.plugins.notice = Some(format!(
                                "{name} was turned off: the registry pulled it ({why})."
                            ));
                        }
                    }
                    self.restart_plugin(ctx, id);
                }
                UpdateState::Update(_)
                    if self
                        .settings
                        .plugins
                        .installed
                        .get(id)
                        .is_some_and(|e| e.auto_update) =>
                {
                    self.start_update(ctx, id, true);
                }
                _ => {}
            }
        }
        self.plugins.updates = states;
    }

    fn start_update(&mut self, ctx: &egui::Context, id: &str, auto: bool) {
        let Some(e) = self.settings.plugins.installed.get(id) else {
            return;
        };
        let Some(url) = crate::plugins::Plugins::registry_of(e) else {
            return;
        };
        let url = url.to_owned();
        let Some((_, entry)) = self.plugins.catalog_entry(id, &url) else {
            return;
        };
        let entry = entry.clone();
        let auto = auto && matches!(self.plugins.updates.get(id), Some(UpdateState::Update(_)));
        if let Some(v) = entry.latest().cloned() {
            let t = install::download(url, entry, v, auto, ctx.clone());
            self.plugins.tasks.push(t);
        }
    }

    fn install_file(&mut self, path: &std::path::Path) {
        let r = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|b| install::from_file(&b, &self.settings.plugins));
        match r {
            Ok((c, pending)) => {
                self.plugins.consent = Some(c);
                self.plugins.pending = Some(pending);
                self.plugins.notice = None;
            }
            Err(e) => self.plugins.notice = Some(e),
        }
        self.plugins.window = true;
    }

    fn accept_package(
        &mut self,
        ctx: &egui::Context,
        c: &crate::plugins::Consent,
        pending: &install::PendingPackage,
    ) {
        let Some(dir) = self.plugins.pkg_dir.clone() else {
            self.plugins.notice = Some("no place to keep plugins on this computer".into());
            return;
        };
        let id = c.manifest.id.clone();
        {
            let (p, mut ext) = self.plugin_ext();
            p.stop(&id, &mut ext);
        }
        if let Err(e) = install::write_installed(&dir, &pending.package) {
            self.plugins.notice = Some(e);
            return;
        }
        install::record(&mut self.settings.plugins, c, pending);
        self.plugins.updates.remove(&id);
        self.restart_plugin(ctx, &id);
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
        let notes = self.plugin_notes();
        self.plugins.set_notes(notes);
    }

    fn plugin_notes(&self) -> Vec<NoteInfo> {
        if self.scene.is_some() {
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
        }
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
                let Some(c) = self.plugins.consent.take() else {
                    return;
                };
                match self.plugins.pending.take() {
                    Some(pending) => self.accept_package(ctx, &c, &pending),
                    None => {
                        let id = self.plugins.finish_install(c, &mut self.settings.plugins);
                        self.restart_plugin(ctx, &id);
                    }
                }
            }
            PluginAction::CancelInstall => {
                self.plugins.consent = None;
                self.plugins.pending = None;
            }
            PluginAction::InstallFile => {
                if self.headless {
                    return;
                }
                let Some(path) = rfd::FileDialog::new()
                    .set_title("Install a plugin")
                    .add_filter("FreeBV plugins", &[freebv_plugin_host::package::EXTENSION])
                    .pick_file()
                else {
                    return;
                };
                self.install_file(&path);
            }
            PluginAction::RefreshRegistries => self.refresh_registries(ctx),
            PluginAction::InstallFromRegistry(url, id) => {
                let entry = self
                    .plugins
                    .catalog_entry(&id, &url)
                    .map(|(_, e)| e.clone());
                if let Some(e) = entry {
                    if let Some(v) = e.latest().cloned() {
                        let t = install::download(url, e, v, false, ctx.clone());
                        self.plugins.tasks.push(t);
                    }
                }
            }
            PluginAction::Update(id) => self.start_update(ctx, &id, false),
            PluginAction::AutoUpdate(id, on) => {
                if let Some(e) = s.installed.get_mut(&id) {
                    e.auto_update = on;
                }
            }
            PluginAction::AddRegistry(url) => {
                if !s.registries.contains(&url) {
                    s.registries.push(url);
                }
            }
            PluginAction::RemoveRegistry(url) => {
                s.registries.retain(|u| *u != url);
                self.plugins.catalog.retain(|f| f.url != url);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn install_file_for_test(&mut self, path: &std::path::Path) {
        self.install_file(path);
    }

    #[cfg(test)]
    pub(super) fn plugin_action_install_for_test(&mut self, ctx: &egui::Context) {
        self.plugin_action(ctx, PluginAction::Install);
    }

    #[cfg(test)]
    pub(super) fn plugin_action_for_test(&mut self, ctx: &egui::Context, id: &str) {
        self.plugin_action(ctx, PluginAction::Uninstall(id.to_owned()));
    }
}
