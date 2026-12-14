//! Signed packages: installing from a file or a registry, registry
//! refreshes, updates and revocation. Network work runs on threads; the
//! results arrive through [`Task`]s polled once a frame.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use freebv_client::api::info::PluginRef;
use freebv_plugin_host::package::{key_id, sha256_hex, verify, Package, MAX_PACKAGE};
use freebv_plugin_host::registry::{Entry, Index, Version, MAX_INDEX};
use freebv_plugin_host::{Kind, Manifest};

use crate::settings::{PluginEntry, PluginSettings};

use super::{Consent, Plugins};

/// Settings `source` of plugins installed from a registry: `registry:<url>`.
pub const REGISTRY_PREFIX: &str = "registry:";
/// Settings `source` of plugins installed from a `.fbvp` file.
pub const FILE_SOURCE: &str = "file";
/// Settings `source` of plugins a server asked for: `server:<address>`.
/// Removing the server from the list removes them.
pub const SERVER_PREFIX: &str = "server:";

/// A registry as last fetched.
pub struct Fetched {
    pub url: String,
    pub index: Result<Index, String>,
    /// Entries left out because they failed a check.
    pub dropped: Vec<String>,
}

/// A package waiting on the install screen.
#[derive(Debug)]
pub struct PendingPackage {
    pub package: Package,
    /// Settings source to record.
    pub source: String,
    /// The key it was verified with.
    pub key: String,
}

/// Background work.
pub enum Done {
    Registries(Vec<Fetched>),
    /// A downloaded package for `entry` from registry `url`; `auto` when
    /// this is an update that needs no consent.
    Package {
        url: String,
        entry: Box<Entry>,
        version: Box<Version>,
        result: Result<Vec<u8>, String>,
        auto: bool,
    },
    /// A package a server offers, downloaded from that server.
    ServerPackage {
        address: String,
        server_name: String,
        plugin: Box<PluginRef>,
        result: Result<Vec<u8>, String>,
    },
}

pub type Task = Receiver<Done>;

fn get(url: &str, max: usize, download: bool) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err("only https is allowed".into());
    }
    let resp = crate::update::agent(download)
        .get(url)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let mut out = Vec::new();
    resp.into_body()
        .into_reader()
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("{url}: {e}"))?;
    if out.len() > max {
        return Err(format!("{url}: too large"));
    }
    Ok(out)
}

/// Fetches every registry on a thread.
pub fn fetch_registries(urls: Vec<String>, ctx: egui::Context) -> Task {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let out = (urls.into_iter())
            .map(|url| {
                let r = get(&url, MAX_INDEX, false).and_then(|b| {
                    String::from_utf8(b).map_err(|_| "registry index is not UTF-8".to_owned())
                });
                match r.and_then(|t| Index::parse(&t)) {
                    Ok((index, dropped)) => Fetched {
                        url,
                        index: Ok(index),
                        dropped,
                    },
                    Err(e) => Fetched {
                        url,
                        index: Err(e),
                        dropped: Vec::new(),
                    },
                }
            })
            .collect();
        let _ = tx.send(Done::Registries(out));
        ctx.request_repaint();
    });
    rx
}

/// Downloads one package on a thread.
pub fn download(
    url: String,
    entry: Entry,
    version: Version,
    auto: bool,
    ctx: egui::Context,
) -> Task {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let result = get(&version.url, MAX_PACKAGE, true);
        let _ = tx.send(Done::Package {
            url,
            entry: Box::new(entry),
            version: Box::new(version),
            result,
            auto,
        });
        ctx.request_repaint();
    });
    rx
}

/// Downloads a plugin a server offers, checked against the hash its
/// info gave.
pub fn download_from_server(
    server: &crate::servers_ui::SavedServer,
    plugin: PluginRef,
    ctx: egui::Context,
) -> Task {
    let (tx, rx) = channel();
    let client = server.client();
    let address = server.address.clone();
    let server_name = if server.name.is_empty() {
        server.address.clone()
    } else {
        server.name.clone()
    };
    std::thread::spawn(move || {
        let result = client
            .and_then(|c| c.plugin_package(&plugin.id, &plugin.hash))
            .map_err(|e| crate::servers_ui::describe(&e));
        let _ = tx.send(Done::ServerPackage {
            address,
            server_name,
            plugin: Box::new(plugin),
            result,
        });
        ctx.request_repaint();
    });
    rx
}

/// A package a server offers: hash, id, version and key match the server's
/// info. The install screen says which server asked for it; the server
/// grants nothing.
pub fn from_server(
    bytes: &[u8],
    address: &str,
    server_name: &str,
    r: &PluginRef,
    s: &PluginSettings,
) -> Result<(Consent, PendingPackage), String> {
    if sha256_hex(bytes) != r.hash.to_ascii_lowercase() {
        return Err(format!(
            "the download of {} does not match the server's list",
            r.name
        ));
    }
    let p = Package::read(bytes).map_err(|e| e.to_string())?;
    if p.manifest.id != r.id || p.manifest.version != r.version {
        return Err("the package is not the plugin the server lists".into());
    }
    if !Plugins::runs_here(p.manifest.kind) {
        return Err(format!(
            "{} runs on the server, not in FreeBV",
            p.manifest.name
        ));
    }
    p.verify(&r.key).map_err(|e| e.to_string())?;
    against_installed(&p, &r.key, s)?;
    let signature = format!(
        "Signed by {} (key {}), offered by the server {server_name}",
        p.manifest.publisher,
        key_id(&r.key)
    );
    let (mut c, pending) = consent(
        p,
        format!("{SERVER_PREFIX}{address}"),
        r.key.clone(),
        signature,
        s,
    );
    c.requested_by = format!("the server {server_name}");
    Ok((c, pending))
}

/// Checks a package against what is installed: same key as pinned, and
/// never an older version.
fn against_installed(p: &Package, key: &str, s: &PluginSettings) -> Result<(), String> {
    let Some(old) = s.installed.get(&p.manifest.id) else {
        return Ok(());
    };
    if old.source.starts_with(super::DEV_PREFIX) {
        return Ok(());
    }
    if !old.key.is_empty() && old.key != key {
        return Err(format!(
            "{} is signed by a different key ({}) than the installed version ({}). \
             It was refused: a publisher's key only changes with a signed handover.",
            p.manifest.name,
            key_id(key),
            key_id(&old.key)
        ));
    }
    let older = freebv_plugin_host::registry::version_key(&p.manifest.version)
        < freebv_plugin_host::registry::version_key(&old.version);
    if older {
        return Err(format!(
            "{} {} is older than the installed {}; downgrades are refused.",
            p.manifest.name, p.manifest.version, old.version
        ));
    }
    Ok(())
}

/// A `.fbvp` file the user picked: checked, then shown on the install
/// screen with its key.
pub fn from_file(bytes: &[u8], s: &PluginSettings) -> Result<(Consent, PendingPackage), String> {
    let p = Package::read(bytes).map_err(|e| e.to_string())?;
    let pinned = s
        .installed
        .get(&p.manifest.id)
        .map(|e| e.key.clone())
        .filter(|k| !k.is_empty());
    let key = match (&pinned, &p.public_key) {
        (Some(k), _) => k.clone(),
        (None, Some(k)) => k.clone(),
        (None, None) => {
            return Err("this package carries no key; install it from a registry".into())
        }
    };
    // A package that ships another key than the pinned one says so
    // plainly, rather than only failing its signature check.
    if let (Some(_), Some(inside)) = (&pinned, &p.public_key) {
        against_installed(&p, inside, s)?;
    }
    p.verify(&key).map_err(|e| e.to_string())?;
    against_installed(&p, &key, s)?;
    let signature = match pinned {
        Some(_) => format!(
            "Signed, by the same key as the installed version ({})",
            key_id(&key)
        ),
        None => format!(
            "Signed with key {}. Not from a registry: check this key with the publisher.",
            key_id(&key)
        ),
    };
    Ok(consent(p, FILE_SOURCE.into(), key, signature, s))
}

/// A package downloaded from a registry: hash, id, version and key all
/// match the registry entry.
pub fn from_registry(
    bytes: &[u8],
    url: &str,
    registry_name: &str,
    entry: &Entry,
    version: &Version,
    s: &PluginSettings,
) -> Result<(Consent, PendingPackage), String> {
    if sha256_hex(bytes) != version.sha256.to_ascii_lowercase() {
        return Err(format!(
            "the download of {} does not match the registry's hash",
            entry.name
        ));
    }
    let p = Package::read(bytes).map_err(|e| e.to_string())?;
    if p.manifest.id != entry.id || p.manifest.version != version.version {
        return Err("the package is not the plugin the registry lists".into());
    }
    p.verify(&entry.key).map_err(|e| e.to_string())?;
    against_installed(&p, &entry.key, s)?;
    let signature = format!(
        "Signed by {} (key {}), from {registry_name}",
        entry.publisher,
        key_id(&entry.key)
    );
    Ok(consent(
        p,
        format!("{REGISTRY_PREFIX}{url}"),
        entry.key.clone(),
        signature,
        s,
    ))
}

fn consent(
    p: Package,
    source: String,
    key: String,
    signature: String,
    s: &PluginSettings,
) -> (Consent, PendingPackage) {
    let old = s.installed.get(&p.manifest.id);
    let ticks = (p.manifest.permissions.iter())
        .map(|perm| {
            let was = old.is_some_and(|e| e.granted.contains(&perm.to_string()));
            let on = was || !matches!(perm, freebv_plugin_host::Permission::Net(_));
            (perm.clone(), on)
        })
        .collect();
    let c = Consent {
        manifest: p.manifest.clone(),
        folder: PathBuf::new(),
        ticks,
        signature,
        requested_by: "you".into(),
        replaces: old.map(|e| e.version.clone()),
    };
    (
        c,
        PendingPackage {
            package: p,
            source,
            key,
        },
    )
}

/// Writes an accepted package to `<dir>/<id>/`, replacing what was there.
pub fn write_installed(dir: &Path, p: &Package) -> Result<(), String> {
    let id = &p.manifest.id;
    let tmp = dir.join(format!(".{id}.new"));
    let _ = std::fs::remove_dir_all(&tmp);
    let w = || -> std::io::Result<()> {
        std::fs::create_dir_all(&tmp)?;
        std::fs::write(tmp.join("plugin.toml"), &p.manifest_text)?;
        std::fs::write(tmp.join(&p.manifest.wasm), &p.wasm)?;
        std::fs::write(tmp.join("plugin.sig"), &p.signature)?;
        let dest = dir.join(id);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&tmp, &dest)
    };
    w().map_err(|e| format!("could not save the plugin: {e}"))
}

/// Reads an installed package back and checks it again: signature with
/// the pinned key, and the component's hash.
pub fn read_installed(dir: &Path, entry: &PluginEntry) -> Result<(Manifest, Vec<u8>), String> {
    let text = std::fs::read_to_string(dir.join("plugin.toml")).map_err(|e| e.to_string())?;
    let sig = std::fs::read_to_string(dir.join("plugin.sig")).map_err(|e| e.to_string())?;
    verify(&text, &sig, &entry.key).map_err(|e| e.to_string())?;
    let m = Manifest::parse(&text).map_err(|e| e.to_string())?;
    let wasm = std::fs::read(dir.join(&m.wasm)).map_err(|e| e.to_string())?;
    if Some(sha256_hex(&wasm)) != m.sha256 {
        return Err(format!("{} was changed on disk", m.wasm));
    }
    Ok((m, wasm))
}

/// Records an accepted package in the settings.
pub fn record(s: &mut PluginSettings, c: &Consent, pending: &PendingPackage) {
    let granted = (c.ticks.iter())
        .filter(|(_, on)| *on)
        .map(|(p, _)| p.to_string())
        .collect();
    let auto_update = s
        .installed
        .get(&c.manifest.id)
        .is_some_and(|e| e.auto_update);
    s.installed.insert(
        c.manifest.id.clone(),
        PluginEntry {
            version: c.manifest.version.clone(),
            enabled: true,
            granted,
            auto_update,
            source: pending.source.clone(),
            key: pending.key.clone(),
        },
    );
}

impl Plugins {
    /// The registry an installed plugin came from.
    pub fn registry_of(entry: &PluginEntry) -> Option<&str> {
        entry.source.strip_prefix(REGISTRY_PREFIX)
    }

    /// The registry entry for an installed plugin, from the last fetch.
    pub fn catalog_entry(&self, id: &str, url: &str) -> Option<(&str, &Entry)> {
        (self.catalog.iter())
            .find(|f| f.url == url)
            .and_then(|f| f.index.as_ref().ok())
            .and_then(|i| Some((i.name.as_str(), i.get(id)?)))
    }

    /// Whether a plugin of this kind can run in the app.
    pub fn runs_here(kind: Kind) -> bool {
        kind != Kind::Server
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\npublisher = \"T\"\nlicence = \"MIT\"\nkind = \"viewer\"\napi = \"0.1\"\nwasm = \"demo.wasm\"\npermissions = [\"board.read\", \"net:api.example.com\"]\n";
    const COMPONENT: [u8; 8] = [0, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00];

    fn pkg(version: &str, sk: &str) -> Vec<u8> {
        let m = MANIFEST.replace("1.0.0", version);
        freebv_plugin_host::package::pack(&m, &COMPONENT, sk).unwrap()
    }

    #[test]
    fn file_install_pins_the_key_and_refuses_swaps_and_downgrades() {
        let (sk, pk) = freebv_plugin_host::package::generate_key().unwrap();
        let mut s = PluginSettings::default();
        let (c, p) = from_file(&pkg("1.0.0", &sk), &s).unwrap();
        assert!(c.signature.contains("check this key"));
        // Network starts unticked.
        assert_eq!(c.ticks.iter().filter(|(_, on)| *on).count(), 1);
        record(&mut s, &c, &p);
        assert_eq!(s.installed["demo"].key, pk);

        let dir = std::env::temp_dir().join(format!("freebv-pkg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_installed(&dir, &p.package).unwrap();
        read_installed(&dir.join("demo"), &s.installed["demo"]).unwrap();
        // A changed file on disk is caught at the next start.
        std::fs::write(dir.join("demo/demo.wasm"), b"\0asm\x0d\0\x01\0\0").unwrap();
        assert!(read_installed(&dir.join("demo"), &s.installed["demo"]).is_err());
        std::fs::remove_dir_all(&dir).ok();

        // Same key, newer: fine, and says so.
        let (c, _) = from_file(&pkg("1.1.0", &sk), &s).unwrap();
        assert!(c.signature.contains("same key"));
        // Older: refused.
        assert!(from_file(&pkg("0.9.0", &sk), &s)
            .unwrap_err()
            .contains("downgrade"));
        // Another key: refused, even for a newer version.
        let (sk2, _) = freebv_plugin_host::package::generate_key().unwrap();
        assert!(from_file(&pkg("2.0.0", &sk2), &s)
            .unwrap_err()
            .contains("different key"));
    }

    #[test]
    fn registry_downloads_must_match_the_entry() {
        let (sk, pk) = freebv_plugin_host::package::generate_key().unwrap();
        let bytes = pkg("1.0.0", &sk);
        let version = Version {
            version: "1.0.0".into(),
            api: "0.1".into(),
            url: "https://x.org/demo.fbvp".into(),
            sha256: sha256_hex(&bytes),
            permissions: vec!["board.read".into()],
            revoked: None,
        };
        let entry = Entry {
            id: "demo".into(),
            name: "Demo".into(),
            publisher: "T".into(),
            key: pk,
            source: None,
            description: String::new(),
            kind: Kind::Viewer,
            versions: vec![version.clone()],
        };
        let s = PluginSettings::default();
        let (c, p) = from_registry(&bytes, "https://r", "Test", &entry, &version, &s).unwrap();
        assert!(c.signature.contains("from Test"));
        assert_eq!(p.source, "registry:https://r");
        let mut tampered = bytes.clone();
        tampered[20] ^= 1;
        assert!(from_registry(&tampered, "https://r", "Test", &entry, &version, &s).is_err());
        let (sk2, _) = freebv_plugin_host::package::generate_key().unwrap();
        let other = pkg("1.0.0", &sk2);
        let v2 = Version {
            sha256: sha256_hex(&other),
            ..version
        };
        assert!(from_registry(&other, "https://r", "Test", &entry, &v2, &s)
            .unwrap_err()
            .contains("signature"));
    }

    #[test]
    fn server_offers_are_checked_against_its_list() {
        let (sk, pk) = freebv_plugin_host::package::generate_key().unwrap();
        let s = PluginSettings::default();
        let bytes = pkg("1.0.0", &sk);
        let r = PluginRef {
            id: "demo".into(),
            version: "1.0.0".into(),
            hash: sha256_hex(&bytes),
            required: true,
            name: "Demo".into(),
            kind: "viewer".into(),
            key: pk.clone(),
            source: String::new(),
            permissions: Vec::new(),
        };
        let (c, p) = from_server(&bytes, "https://srv.example:8443", "Shop", &r, &s).unwrap();
        assert_eq!(c.requested_by, "the server Shop");
        assert_eq!(p.source, "server:https://srv.example:8443");
        // Network still starts unticked: the server grants nothing.
        assert_eq!(c.ticks.iter().filter(|(_, on)| *on).count(), 1);

        let wrong_hash = PluginRef {
            hash: "00".repeat(32),
            ..r.clone()
        };
        assert!(from_server(&bytes, "a", "Shop", &wrong_hash, &s).is_err());
        let (_, other) = freebv_plugin_host::package::generate_key().unwrap();
        let wrong_key = PluginRef {
            key: other,
            ..r.clone()
        };
        assert!(from_server(&bytes, "a", "Shop", &wrong_key, &s).is_err());
        let wrong_version = PluginRef {
            version: "1.0.1".into(),
            ..r
        };
        assert!(from_server(&bytes, "a", "Shop", &wrong_version, &s).is_err());
    }

    /// Fetches the published official registry and checks every entry.
    #[test]
    #[ignore = "network"]
    fn official_registry_parses() {
        let text = get(freebv_plugin_host::registry::OFFICIAL, MAX_INDEX, false).unwrap();
        let (idx, dropped) = Index::parse(&String::from_utf8(text).unwrap()).unwrap();
        assert_eq!(idx.name, "FreeBV plugins");
        assert!(dropped.is_empty(), "{dropped:?}");
    }
}
