//! AI help settings, the API key store and the HTTPS transport.
//!
//! The key lives in the OS keychain (macOS Keychain, Windows Credential
//! Manager, Secret Service on Linux), never in FreeBV's own files. If
//! there is no keychain, the key is kept for this run only. A key in
//! `ANTHROPIC_API_KEY` is used when none is stored.

use std::path::{Path, PathBuf};
use std::time::Duration;

use freebv_ai::anthropic::ApiKey;
use freebv_ai::{HttpReply, Transport};
use serde::{Deserialize, Serialize};

/// Saved in `ai.json` next to the other FreeBV data.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// Off until the user turns it on; nothing is sent while off.
    pub enabled: bool,
    /// Model id; empty means the default.
    pub model: String,
    /// Address of the FreeBV server that pays for AI help; empty: the
    /// user's own Anthropic key.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server: String,
}

impl AiConfig {
    pub fn load(path: &Path) -> AiConfig {
        (std::fs::read(path).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, json)
    }
}

/// Where the key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Keychain,
    Environment,
    /// No keychain; forgotten when FreeBV closes.
    ThisRun,
}

/// Stores one secret.
pub trait KeyStore {
    fn get(&self) -> Result<Option<String>, String>;
    fn set(&self, key: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// The OS keychain.
pub struct Keychain;

const SERVICE: &str = "FreeBV";
const ACCOUNT: &str = "anthropic-api-key";

fn entry() -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, ACCOUNT).map_err(|e| e.to_string())
}

impl KeyStore for Keychain {
    fn get(&self) -> Result<Option<String>, String> {
        match entry()?.get_password() {
            Ok(k) => Ok(Some(k)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn set(&self, key: &str) -> Result<(), String> {
        entry()?.set_password(key).map_err(|e| e.to_string())
    }

    fn delete(&self) -> Result<(), String> {
        match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// A store in memory, for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore(pub std::sync::Mutex<Option<String>>);

#[cfg(test)]
impl KeyStore for MemoryStore {
    fn get(&self) -> Result<Option<String>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?.clone())
    }
    fn set(&self, key: &str) -> Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = Some(key.to_owned());
        Ok(())
    }
    fn delete(&self) -> Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = None;
        Ok(())
    }
}

/// The key now in use and where it came from.
pub struct KeyState {
    pub key: Option<(ApiKey, KeySource)>,
    /// Last keychain problem, shown in the panel.
    pub problem: Option<String>,
}

/// Finds the key: keychain first, then the environment.
pub fn load_key(store: &dyn KeyStore) -> KeyState {
    let (stored, problem) = match store.get() {
        Ok(k) => (k, None),
        Err(e) => (None, Some(format!("Could not read the keychain: {e}"))),
    };
    let key = (stored.as_deref().and_then(ApiKey::new))
        .map(|k| (k, KeySource::Keychain))
        .or_else(|| {
            (std::env::var("ANTHROPIC_API_KEY").ok())
                .and_then(|k| ApiKey::new(&k))
                .map(|k| (k, KeySource::Environment))
        });
    KeyState { key, problem }
}

/// Saves a key; if the keychain fails, keeps it for this run only.
pub fn save_key(store: &dyn KeyStore, key: ApiKey) -> KeyState {
    match store.set(key.expose()) {
        Ok(()) => KeyState {
            key: Some((key, KeySource::Keychain)),
            problem: None,
        },
        Err(e) => KeyState {
            key: Some((key, KeySource::ThisRun)),
            problem: Some(format!(
                "No keychain to save the key in ({e}). It is kept until FreeBV closes."
            )),
        },
    }
}

/// HTTPS through ureq, trusting the system certificate store.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            // Long answers with thinking can take minutes.
            .timeout_global(Some(Duration::from_secs(600)))
            .user_agent(format!("FreeBV/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        UreqTransport { agent }
    }
}

impl Transport for UreqTransport {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<HttpReply, String> {
        let mut req = self.agent.post(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut resp = req.send(body).map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let retry_after = (resp.headers().get("retry-after"))
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        let body = (resp.body_mut().read_to_string()).map_err(|e| e.to_string())?;
        Ok(HttpReply {
            status,
            body,
            retry_after,
        })
    }
}

/// `ai.json` in FreeBV's data folder.
pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("ai.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_starts_off() {
        let dir = std::env::temp_dir().join(format!("freebv-ai-{}", std::process::id()));
        let p = config_path(&dir);
        assert_eq!(AiConfig::load(&p), AiConfig::default());
        assert!(!AiConfig::default().enabled);
        let c = AiConfig {
            enabled: true,
            model: "claude-haiku-5-5".into(),
            server: String::new(),
        };
        c.save(&p).unwrap();
        assert_eq!(AiConfig::load(&p), c);
        // The key is never written to FreeBV's files.
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(!text.contains("key"));
        let _ = std::fs::remove_dir_all(dir);
    }

    struct Broken;
    impl KeyStore for Broken {
        fn get(&self) -> Result<Option<String>, String> {
            Err("no secret service".into())
        }
        fn set(&self, _: &str) -> Result<(), String> {
            Err("no secret service".into())
        }
        fn delete(&self) -> Result<(), String> {
            Err("no secret service".into())
        }
    }

    #[test]
    fn keys_fall_back_to_this_run() {
        let m = MemoryStore::default();
        let s = save_key(&m, ApiKey::new("sk-test-1").unwrap());
        assert_eq!(s.key.unwrap().1, KeySource::Keychain);
        let s = load_key(&m);
        assert_eq!(s.key.unwrap().0.expose(), "sk-test-1");
        let s = save_key(&Broken, ApiKey::new("sk-test-2").unwrap());
        assert_eq!(s.key.as_ref().unwrap().1, KeySource::ThisRun);
        assert!(s.problem.is_some());
        assert!(load_key(&Broken).problem.is_some());
    }
}
