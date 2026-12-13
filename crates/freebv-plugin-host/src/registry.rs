//! Plugin registries: a git repository of index files, read over HTTPS as
//! one `index.json`. Each entry pins its publisher's key and every
//! version's package hash, and can mark a version revoked.
//!
//! ```json
//! { "registry": 1, "name": "FreeBV plugins",
//!   "plugins": [ { "id": "hello", "name": "Hello board", "publisher": "...",
//!     "key": "<minisign public key, base64>", "source": "https://...",
//!     "description": "...", "kind": "viewer",
//!     "versions": [ { "version": "0.1.0", "api": "0.1",
//!       "url": "https://.../hello-0.1.0.fbvp", "sha256": "<package hash>",
//!       "permissions": ["board.read"], "revoked": null } ] } ] }
//! ```

use serde::Deserialize;

use crate::manifest::{valid_id, Kind, API_VERSIONS};
use crate::package::parse_key;
use crate::permission::Permission;

/// The official registry (a separate repository, like the server list).
pub const OFFICIAL: &str =
    "https://raw.githubusercontent.com/MMorokk/FreeBV-plugins/main/index.json";
/// Largest index read.
pub const MAX_INDEX: usize = 8 << 20;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Version {
    pub version: String,
    pub api: String,
    pub url: String,
    /// SHA-256 of the `.fbvp` file.
    pub sha256: String,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Why this version must not run, if it was pulled.
    #[serde(default)]
    pub revoked: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub publisher: String,
    /// The publisher's minisign public key (base64).
    pub key: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub description: String,
    pub kind: Kind,
    pub versions: Vec<Version>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Index {
    pub registry: u32,
    pub name: String,
    #[serde(default)]
    pub plugins: Vec<Entry>,
}

/// `1.2.3-x` as numbers, for ordering; pre-releases sort before releases.
pub fn version_key(v: &str) -> Option<(u64, u64, u64, bool)> {
    let (core, pre) = match v.split_once(['-', '+']) {
        Some((c, rest)) => (c, !v[c.len()..].starts_with('+') || rest.is_empty()),
        None => (v, false),
    };
    let mut it = core.split('.').map(|n| n.parse::<u64>().ok());
    let k = (it.next()??, it.next()??, it.next()??, !pre);
    it.next().is_none().then_some(k)
}

impl Index {
    /// Parses and checks an index. Entries that fail a check are dropped
    /// (listed in the second value), so one bad entry cannot hide the rest.
    pub fn parse(text: &str) -> Result<(Index, Vec<String>), String> {
        if text.len() > MAX_INDEX {
            return Err("registry index is too large".into());
        }
        let mut idx: Index =
            serde_json::from_str(text).map_err(|e| format!("not a plugin registry: {e}"))?;
        if idx.registry != 1 {
            return Err(format!(
                "registry format {} is newer than this FreeBV",
                idx.registry
            ));
        }
        let mut dropped = Vec::new();
        idx.plugins.retain(|e| match check(e) {
            Ok(()) => true,
            Err(m) => {
                dropped.push(format!("{}: {m}", e.id));
                false
            }
        });
        let mut seen = Vec::new();
        idx.plugins.retain(|e| {
            let dup = seen.contains(&e.id);
            seen.push(e.id.clone());
            if dup {
                dropped.push(format!("{}: listed twice", e.id));
            }
            !dup
        });
        Ok((idx, dropped))
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.plugins.iter().find(|e| e.id == id)
    }
}

fn check(e: &Entry) -> Result<(), String> {
    if !valid_id(&e.id) {
        return Err("bad id".into());
    }
    parse_key(&e.key).map_err(|e| e.to_string())?;
    if e.source
        .as_deref()
        .is_some_and(|s| !s.starts_with("https://"))
    {
        return Err("source must be https".into());
    }
    for v in &e.versions {
        if version_key(&v.version).is_none() {
            return Err(format!("bad version {:?}", v.version));
        }
        if !v.url.starts_with("https://") {
            return Err("package URLs must be https".into());
        }
        if v.sha256.len() != 64 || !v.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("bad sha256".into());
        }
        if let Some(p) = v
            .permissions
            .iter()
            .find(|p| Permission::parse(p).is_none())
        {
            return Err(format!("unknown permission {p}"));
        }
    }
    Ok(())
}

impl Entry {
    /// The newest version this FreeBV can run and nobody revoked.
    pub fn latest(&self) -> Option<&Version> {
        (self.versions.iter())
            .filter(|v| v.revoked.is_none() && API_VERSIONS.contains(&v.api.as_str()))
            .max_by_key(|v| version_key(&v.version))
    }

    pub fn version(&self, v: &str) -> Option<&Version> {
        self.versions.iter().find(|x| x.version == v)
    }
}

/// What to do about one installed plugin, given its registry entry.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    UpToDate,
    /// A newer version that asks for nothing new.
    Update(Version),
    /// A newer version that asks for more: needs the install screen again.
    NeedsConsent(Version, Vec<String>),
    /// The installed version was pulled from the registry.
    Revoked(String),
}

/// Compares the installed version with the registry.
pub fn update_state(entry: &Entry, installed: &str, granted_or_asked: &[String]) -> UpdateState {
    if let Some(reason) = entry.version(installed).and_then(|v| v.revoked.clone()) {
        return UpdateState::Revoked(reason);
    }
    let Some(latest) = entry.latest() else {
        return UpdateState::UpToDate;
    };
    if version_key(&latest.version) <= version_key(installed) {
        return UpdateState::UpToDate;
    }
    let new: Vec<String> = (latest.permissions.iter())
        .filter(|p| !granted_or_asked.contains(p))
        .cloned()
        .collect();
    if new.is_empty() {
        UpdateState::Update(latest.clone())
    } else {
        UpdateState::NeedsConsent(latest.clone(), new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(key: &str) -> String {
        format!(
            r#"{{"registry":1,"name":"Test","plugins":[
            {{"id":"hello","name":"Hello","publisher":"P","key":"{key}","kind":"viewer",
              "versions":[
                {{"version":"0.1.0","api":"0.1","url":"https://x.org/a.fbvp","sha256":"{h}","permissions":["board.read"]}},
                {{"version":"0.2.0","api":"0.1","url":"https://x.org/b.fbvp","sha256":"{h}","permissions":["board.read","ui.panel"]}},
                {{"version":"0.3.0","api":"0.1","url":"https://x.org/c.fbvp","sha256":"{h}","revoked":"malware"}},
                {{"version":"9.0.0","api":"9.9","url":"https://x.org/d.fbvp","sha256":"{h}"}}]}},
            {{"id":"bad","name":"Bad","publisher":"P","key":"nope","kind":"viewer","versions":[]}},
            {{"id":"http","name":"H","publisher":"P","key":"{key}","kind":"viewer",
              "versions":[{{"version":"1.0.0","api":"0.1","url":"http://x.org/a.fbvp","sha256":"{h}"}}]}}
            ]}}"#,
            h = "a".repeat(64)
        )
    }

    #[test]
    fn parse_and_updates() {
        let (_, key) = crate::package::generate_key().unwrap();
        let (idx, dropped) = Index::parse(&index(&key)).unwrap();
        assert_eq!(idx.plugins.len(), 1);
        assert_eq!(dropped.len(), 2);
        let e = idx.get("hello").unwrap();
        assert_eq!(e.latest().unwrap().version, "0.2.0");
        let granted = vec!["board.read".to_string()];
        assert!(
            matches!(update_state(e, "0.1.0", &granted), UpdateState::NeedsConsent(v, p) if v.version == "0.2.0" && p == vec!["ui.panel"])
        );
        let both = vec!["board.read".to_string(), "ui.panel".to_string()];
        assert!(matches!(
            update_state(e, "0.1.0", &both),
            UpdateState::Update(_)
        ));
        assert_eq!(update_state(e, "0.2.0", &both), UpdateState::UpToDate);
        assert_eq!(
            update_state(e, "0.3.0", &both),
            UpdateState::Revoked("malware".into())
        );
    }

    #[test]
    fn versions_order() {
        assert!(version_key("1.0.0-rc.1") < version_key("1.0.0"));
        assert!(version_key("1.10.0") > version_key("1.9.9"));
        assert_eq!(version_key("1.0"), None);
    }
}
