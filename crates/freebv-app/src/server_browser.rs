//! Browse servers: public FreeBV servers from signed server lists.
//!
//! Lists come from the official list (its key is built in) and from any
//! list the user imports by pasting a link; the key of an imported list is
//! shown once, remembered, and every later fetch must be signed with it.
//! Each listed server is asked for its info to show whether it is up and
//! how fast it answers. Adding one hands it to the Servers window, which
//! still shows the certificate before anything is sent.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::RichText;
use freebv_client::api::info::ServerInfo;
use freebv_client::api::server_list::{ListedServer, ServerList};
use freebv_client::api::settings::{AllowedContent, CommunityLink, JoinMode};
use freebv_client::FetchedList;
use serde::{Deserialize, Serialize};

use crate::app::Action;
use crate::ext::panels::{Panel, PanelCtx};
use crate::servers_ui::{describe, join_mode_text, poll, Task};

/// Panel id, for menus and [`Action::TogglePanel`].
pub const PANEL_ID: &str = "servers/browse";

/// The official community list: where it is and the key it is signed with.
pub struct Official {
    pub link: &'static str,
    pub key: &'static str,
}

/// The official community list, signed with this key. Mirrors and changed
/// copies are refused.
pub const OFFICIAL: Option<Official> = Some(Official {
    link: "https://github.com/MMorokk/FreeBV-servers",
    key: "RWTxif5T57Zsh18I+NUedgfOzaSidHPbhvngo32grwHuIxlweP3YOGi2",
});

/// A list the user imported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// What the user pasted.
    pub link: String,
    /// Where `servers.json` was found.
    pub url: String,
    /// The minisign key the user accepted.
    pub key: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// `server_lists.json` next to the other FreeBV data.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Sources {
    #[serde(default)]
    pub lists: Vec<Source>,
    /// Show the official list.
    #[serde(default = "yes")]
    pub official: bool,
}

impl Sources {
    pub fn load(path: &Path) -> Sources {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Sources {
                lists: Vec::new(),
                official: true,
            })
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, json)
    }
}

/// How a listed server answered just now.
#[derive(Debug, Clone)]
enum Ping {
    Up { ms: u128, info: Box<ServerInfo> },
    Down(String),
}

/// One fetched list, or why it could not be read.
type Fetched = Vec<(String, Result<FetchedList, String>)>;

/// A server row: the entry and the lists that name it.
struct Row<'a> {
    s: &'a ListedServer,
    from: Vec<&'a str>,
}

#[derive(Default)]
pub struct Browser {
    path: Option<PathBuf>,
    sources: Sources,
    loaded: bool,
    lists: Vec<(String, Result<ServerList, String>)>,
    fetching: Option<Task<Fetched>>,
    pings: HashMap<String, Ping>,
    pinging: Option<Task<Vec<(String, Ping)>>>,
    filter: String,
    open_only: bool,
    joinable_only: bool,
    import_link: String,
    importing: Option<Task<Result<FetchedList, String>>>,
    /// A first import waiting for the user to accept its key.
    pending: Option<(String, FetchedList)>,
    import_error: Option<String>,
    /// A community link waiting for "Open".
    confirm_link: Option<CommunityLink>,
    show_sources: bool,
}

impl Browser {
    pub fn new(path: Option<PathBuf>) -> Self {
        Browser {
            path,
            ..Default::default()
        }
    }

    fn ensure_loaded(&mut self, ctx: &egui::Context) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.sources = match &self.path {
            Some(p) => Sources::load(p),
            None => Sources {
                lists: Vec::new(),
                official: true,
            },
        };
        self.refresh(ctx);
    }

    fn save(&mut self) {
        if let Some(p) = &self.path {
            if let Err(e) = self.sources.save(p) {
                self.import_error = Some(format!("Couldn't save the lists: {e}"));
            }
        }
    }

    /// The lists to fetch: (link, pinned key).
    fn wanted(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        if let (Some(o), true) = (&OFFICIAL, self.sources.official) {
            v.push((o.link.to_owned(), o.key.to_owned()));
        }
        for s in self.sources.lists.iter().filter(|s| s.enabled) {
            v.push((s.url.clone(), s.key.clone()));
        }
        v
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        let wanted = self.wanted();
        if wanted.is_empty() {
            self.lists.clear();
            return;
        }
        self.fetching = Some(Task::spawn(ctx, move || {
            wanted
                .into_iter()
                .map(|(link, key)| {
                    let r = freebv_client::fetch_server_list(&link, Some(&key))
                        .map_err(|e| describe(&e));
                    (link, r)
                })
                .collect()
        }));
    }

    fn ping_all(&mut self, ctx: &egui::Context) {
        let addrs: Vec<String> = self.rows().iter().map(|r| r.s.address.clone()).collect();
        if addrs.is_empty() {
            return;
        }
        self.pinging = Some(Task::spawn(ctx, move || {
            let mut out = Vec::with_capacity(addrs.len());
            for chunk in addrs.chunks(8) {
                let got: Vec<(String, Ping)> = std::thread::scope(|s| {
                    let hs: Vec<_> = chunk
                        .iter()
                        .map(|a| {
                            s.spawn(move || {
                                let t = Instant::now();
                                let p = match freebv_client::probe(a) {
                                    Ok(p) => Ping::Up {
                                        ms: t.elapsed().as_millis(),
                                        info: Box::new(p.info),
                                    },
                                    Err(e) => Ping::Down(describe(&e)),
                                };
                                (a.clone(), p)
                            })
                        })
                        .collect();
                    hs.into_iter().filter_map(|h| h.join().ok()).collect()
                });
                out.extend(got);
            }
            out
        }));
    }

    fn take(&mut self, ctx: &egui::Context) {
        if let Some(r) = poll(&mut self.fetching) {
            self.lists = r
                .into_iter()
                .map(|(link, r)| (link, r.map(|f| f.list)))
                .collect();
            self.ping_all(ctx);
        }
        if let Some(r) = poll(&mut self.pinging) {
            self.pings.extend(r);
        }
        if let Some(r) = poll(&mut self.importing) {
            match r {
                Ok(f) => {
                    let link = self.import_link.trim().to_owned();
                    self.pending = Some((link, f));
                    self.import_error = None;
                }
                Err(e) => self.import_error = Some(e),
            }
        }
    }

    /// Every listed server once, merged across lists, filtered.
    fn rows(&self) -> Vec<Row<'_>> {
        let mut rows: Vec<Row<'_>> = Vec::new();
        for (_, l) in &self.lists {
            let Ok(l) = l else { continue };
            for s in &l.servers {
                match rows
                    .iter_mut()
                    .find(|r| r.s.address.eq_ignore_ascii_case(&s.address))
                {
                    Some(r) => r.from.push(&l.name),
                    None => rows.push(Row {
                        s,
                        from: vec![&l.name],
                    }),
                }
            }
        }
        let words: Vec<String> = self
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        rows.retain(|r| {
            let text = format!(
                "{} {} {} {}",
                r.s.name,
                r.s.description,
                r.s.address,
                r.s.tags.join(" ")
            )
            .to_lowercase();
            words.iter().all(|w| text.contains(w))
                && (!self.open_only || r.s.allowed_content == AllowedContent::OpenLicencesOnly)
                && (!self.joinable_only
                    || matches!(
                        r.s.join_mode,
                        JoinMode::PublicOpen | JoinMode::PublicWithApproval
                    ))
        });
        rows
    }

    fn sources_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut changed = false;
        if OFFICIAL.is_some() {
            changed |= ui
                .checkbox(&mut self.sources.official, "Official FreeBV community list")
                .changed();
        } else {
            ui.label(RichText::new("The official community list is not published yet.").weak());
        }
        let mut remove = None;
        for (i, s) in self.sources.lists.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut s.enabled, &s.name).changed();
                ui.label(RichText::new(&s.link).weak().small());
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.sources.lists.remove(i);
            changed = true;
        }
        ui.add_space(4.0);
        ui.label("Add a list: paste a link to its repository or to its servers.json.");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.import_link)
                    .hint_text("https://codeberg.org/someone/freebv-servers")
                    .desired_width(320.0),
            );
            let link = self.import_link.trim().to_owned();
            let busy = self.importing.is_some();
            if ui
                .add_enabled(!busy && !link.is_empty(), egui::Button::new("Fetch"))
                .clicked()
            {
                self.pending = None;
                self.import_error = None;
                self.importing = Some(Task::spawn(&ctx, move || {
                    freebv_client::fetch_server_list(&link, None).map_err(|e| describe(&e))
                }));
            }
            if busy {
                ui.spinner();
            }
        });
        if let Some(e) = &self.import_error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        let mut accept = false;
        let mut reject = false;
        if let Some((_, f)) = &self.pending {
            ui.group(|ui| {
                ui.label(RichText::new(&f.list.name).strong());
                if !f.list.description.is_empty() {
                    ui.label(&f.list.description);
                }
                ui.label(format!("{} servers.", f.list.servers.len()));
                ui.label(
                    "It is signed with this key. If the list's maintainers published their key \
                     somewhere else too, check that it matches. FreeBV will refuse this list if \
                     it is ever signed with another key.",
                );
                ui.add(egui::Label::new(RichText::new(&f.key).monospace()).wrap());
                ui.horizontal(|ui| {
                    accept = ui.button("Trust this key and add the list").clicked();
                    reject = ui.button("Cancel").clicked();
                });
            });
        }
        if accept {
            if let Some((link, f)) = self.pending.take() {
                self.sources.lists.retain(|s| s.url != f.url);
                self.sources.lists.push(Source {
                    link,
                    url: f.url.clone(),
                    key: f.key.clone(),
                    name: f.list.name.clone(),
                    enabled: true,
                });
                self.import_link.clear();
                changed = true;
            }
        }
        if reject {
            self.pending = None;
        }
        if changed {
            self.save();
            self.refresh(&ctx);
        }
    }

    fn row_ui(ui: &mut egui::Ui, r: &Row<'_>, ping: Option<&Ping>, cx: &mut RowOut) {
        let s = r.s;
        // Live info wins over the list's copy, which can be a day old.
        let live = match ping {
            Some(Ping::Up { info, .. }) => Some(&**info),
            _ => None,
        };
        let name = live.map_or(s.name.as_str(), |i| i.name.as_str());
        let mode = live.map_or(s.join_mode, |i| i.join_mode);
        let links = live.map_or(&s.community_links, |i| &i.community_links);
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = match mode {
                    JoinMode::PublicWithApproval => "Add and ask to join",
                    _ => "Add",
                };
                if ui.button(text).clicked() {
                    cx.add = Some((
                        s.address.clone(),
                        (!s.fingerprint.is_empty()).then(|| s.fingerprint.clone()),
                    ));
                }
            });
        });
        let desc = live.map_or(s.description.as_str(), |i| i.description.as_str());
        if !desc.is_empty() {
            ui.label(desc);
        }
        let mut facts = vec![join_mode_text(mode).to_owned()];
        if s.allowed_content == AllowedContent::OpenLicencesOnly {
            facts.push("open licences only".into());
        }
        if s.anonymous_read {
            facts.push("browse without an account".into());
        }
        let stats = live.and_then(|i| i.stats).or(s.stats);
        if let Some(st) = stats {
            facts.push(format!(
                "{} public devices, {} contributors",
                st.public_devices, st.contributors
            ));
        }
        match ping {
            Some(Ping::Up { ms, .. }) => facts.push(format!("{ms} ms")),
            Some(Ping::Down(e)) => facts.push(format!("not answering ({e})")),
            None => {}
        }
        ui.label(RichText::new(facts.join(" · ")).small());
        ui.horizontal_wrapped(|ui| {
            for t in &s.tags {
                ui.label(RichText::new(format!("#{t}")).small().weak());
            }
            for l in links.iter().filter(|l| l.is_valid()) {
                if ui.small_button(&l.label).on_hover_text(&l.url).clicked() {
                    cx.link = Some(l.clone());
                }
            }
            ui.label(
                RichText::new(format!("{} · from {}", s.address, r.from.join(", ")))
                    .small()
                    .weak(),
            );
        });
    }
}

/// What a row asked for.
#[derive(Default)]
struct RowOut {
    add: Option<(String, Option<String>)>,
    link: Option<CommunityLink>,
}

impl Panel for Browser {
    fn id(&self) -> &str {
        PANEL_ID
    }

    fn title(&self) -> &str {
        "Browse servers"
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>) {
        let ctx = ui.ctx().clone();
        self.ensure_loaded(&ctx);
        self.take(&ctx);
        ui.set_min_width(420.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("search servers")
                    .desired_width(180.0),
            );
            ui.checkbox(&mut self.open_only, "Open licences only");
            ui.checkbox(&mut self.joinable_only, "Can join");
        });
        ui.horizontal(|ui| {
            let busy = self.fetching.is_some() || self.pinging.is_some();
            if ui
                .add_enabled(!busy, egui::Button::new("Refresh"))
                .clicked()
            {
                self.refresh(&ctx);
            }
            if busy {
                ui.spinner();
            }
            ui.toggle_value(&mut self.show_sources, "Lists…");
        });
        if self.show_sources {
            ui.group(|ui| self.sources_ui(ui));
        }
        for (link, l) in &self.lists {
            if let Err(e) = l {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("Couldn't read the list at {link}: {e}"),
                );
            }
        }
        if let Some(l) = &self.confirm_link {
            let mut done = false;
            ui.group(|ui| {
                ui.label(format!("Open {} in your browser?", l.label));
                ui.add(egui::Label::new(RichText::new(&l.url).monospace()).wrap());
                ui.horizontal(|ui| {
                    if ui.button("Open").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&l.url));
                        done = true;
                    }
                    done |= ui.button("Cancel").clicked();
                });
            });
            if done {
                self.confirm_link = None;
            }
        }
        ui.separator();
        let mut out = RowOut::default();
        let rows = self.rows();
        if rows.is_empty() && self.fetching.is_none() {
            ui.label(
                RichText::new(if self.wanted().is_empty() {
                    "No server lists yet. Add one with Lists…, or add a server by its address in \
                     the Servers window."
                } else {
                    "No servers match."
                })
                .weak(),
            );
        }
        egui::ScrollArea::vertical()
            .max_height(460.0)
            .show(ui, |ui| {
                for r in &rows {
                    Self::row_ui(ui, r, self.pings.get(&r.s.address), &mut out);
                    ui.separator();
                }
            });
        drop(rows);
        if let Some((address, fingerprint)) = out.add {
            cx.actions.push(Action::AddListedServer {
                address,
                fingerprint,
            });
        }
        if let Some(l) = out.link {
            self.confirm_link = Some(l);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_key_is_a_minisign_key() {
        let o = OFFICIAL.expect("official list");
        assert_eq!(freebv_client::key_line(o.key).as_deref(), Some(o.key));
    }

    /// Fetches the published official list and checks its signature.
    #[test]
    #[ignore = "network"]
    fn official_list_verifies() {
        let o = OFFICIAL.expect("official list");
        let got = freebv_client::fetch_server_list(o.link, Some(o.key)).unwrap();
        assert_eq!(got.list.name, "FreeBV community servers");
    }

    fn entry(addr: &str, name: &str, open: bool) -> ListedServer {
        ListedServer {
            address: addr.into(),
            fingerprint: String::new(),
            name: name.into(),
            description: String::new(),
            join_mode: JoinMode::PublicOpen,
            anonymous_read: false,
            allowed_content: if open {
                AllowedContent::OpenLicencesOnly
            } else {
                AllowedContent::Everything
            },
            community_links: Vec::new(),
            stats: None,
            version: String::new(),
            tags: vec!["eu".into()],
            last_seen: 0,
        }
    }

    fn list(name: &str, servers: Vec<ListedServer>) -> ServerList {
        ServerList {
            format: 1,
            name: name.into(),
            description: String::new(),
            homepage: String::new(),
            generated: 0,
            servers,
        }
    }

    #[test]
    fn rows_merge_lists_and_filter() {
        let mut b = Browser {
            lists: vec![
                (
                    "a".into(),
                    Ok(list(
                        "Official",
                        vec![
                            entry("https://one.example:8443", "Repair Commons", false),
                            entry("https://two.example:8443", "OSHW Boards", true),
                        ],
                    )),
                ),
                (
                    "b".into(),
                    Ok(list(
                        "EU list",
                        vec![entry("https://ONE.example:8443", "Repair Commons", false)],
                    )),
                ),
                ("c".into(), Err("offline".into())),
            ],
            ..Default::default()
        };
        let rows = b.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].from, ["Official", "EU list"]);
        b.open_only = true;
        assert_eq!(b.rows().len(), 1);
        b.open_only = false;
        b.filter = "commons EU".into();
        assert_eq!(b.rows().len(), 1, "tags are searched too");
    }

    #[test]
    fn sources_round_trip() {
        let p =
            std::env::temp_dir().join(format!("freebv-server-lists-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let fresh = Sources::load(&p);
        assert!(fresh.official, "the official list is on by default");
        let s = Sources {
            lists: vec![Source {
                link: "https://codeberg.org/x/y".into(),
                url: "https://codeberg.org/x/y/raw/branch/main/servers.json".into(),
                key: "RWQ".into(),
                name: "Y".into(),
                enabled: false,
            }],
            official: false,
        };
        s.save(&p).unwrap();
        let back = Sources::load(&p);
        assert_eq!(back.lists, s.lists);
        assert!(!back.official);
        let _ = std::fs::remove_file(&p);
    }
}
