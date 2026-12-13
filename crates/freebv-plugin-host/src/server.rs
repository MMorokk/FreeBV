//! Server plugins (`freebv:plugin/server`): hooks FreeBV_SRV calls with one
//! item at a time. Each call runs in a fresh instance; anything a plugin
//! keeps goes through its key-value store, which the server provides.

use std::sync::Arc;

use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Store, StoreLimits, StoreLimitsBuilder};

use crate::bindings::freebv::plugin::types::{self, Level};
use crate::engine::{compile, engine, Limits};
use crate::manifest::{Kind, Manifest};
use crate::server_bindings::exports::freebv::plugin::server_plugin::{
    IndexItem, Review, Submission, Upload, Verdict,
};
use crate::server_bindings::freebv::plugin::server_host;
use crate::server_bindings::{Server, ServerPre};
use crate::{Error, Grants, Permission};

pub use crate::server_bindings::exports::freebv::plugin::server_plugin as wit;

/// Hook names, as plugins list them.
pub const HOOKS: &[&str] = &["upload.validate", "submission.review", "search.index"];
/// Bytes of an upload a validator sees.
pub const UPLOAD_HEAD: usize = 1 << 20;

/// The plugin's key-value store, kept by the server (per plugin id).
pub trait Kv: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String>;
    fn set(&self, key: &str, value: &[u8]) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
    fn keys(&self) -> Result<Vec<String>, String>;
}

struct State {
    grants: Grants,
    limits: StoreLimits,
    kv: Option<Arc<dyn Kv>>,
    logs: Vec<(Level, String)>,
}

impl types::Host for State {}

impl State {
    fn kv(&self) -> Result<&dyn Kv, String> {
        self.grants.check(&Permission::ServerKv)?;
        self.kv
            .as_deref()
            .ok_or_else(|| "storage is not available".to_owned())
    }
}

fn key_ok(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > 256 {
        Err("keys are 1 to 256 bytes".into())
    } else {
        Ok(())
    }
}

impl server_host::Host for State {
    fn log(&mut self, level: Level, message: String) {
        if self.logs.len() < 100 {
            self.logs
                .push((level, message.chars().take(1000).collect()));
        }
    }
    fn kv_get(&mut self, key: String) -> Result<Option<Vec<u8>>, String> {
        key_ok(&key)?;
        self.kv()?.get(&key)
    }
    fn kv_set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        key_ok(&key)?;
        if value.len() > 1 << 20 {
            return Err("values are at most 1 MiB".into());
        }
        self.kv()?.set(&key, &value)
    }
    fn kv_delete(&mut self, key: String) -> Result<(), String> {
        key_ok(&key)?;
        self.kv()?.delete(&key)
    }
    fn kv_keys(&mut self) -> Result<Vec<String>, String> {
        self.kv()?.keys()
    }
}

/// A loaded server plugin.
pub struct ServerPlugin {
    id: String,
    pre: ServerPre<State>,
    grants: Grants,
    kv: Option<Arc<dyn Kv>>,
    hooks: Vec<String>,
}

/// What one hook call returned, with the plugin's log lines.
pub struct Called<T> {
    pub value: T,
    pub logs: Vec<(Level, String)>,
}

impl ServerPlugin {
    pub fn load(
        manifest: &Manifest,
        wasm: &[u8],
        grants: Grants,
        kv: Option<Arc<dyn Kv>>,
    ) -> Result<ServerPlugin, Error> {
        Self::from_component(manifest, &compile(wasm)?, grants, kv)
    }

    pub fn from_component(
        manifest: &Manifest,
        c: &Component,
        grants: Grants,
        kv: Option<Arc<dyn Kv>>,
    ) -> Result<ServerPlugin, Error> {
        if manifest.kind != Kind::Server {
            return Err(Error::Load("not a server plugin".into()));
        }
        let mut l = Linker::new(engine());
        Server::add_to_linker::<State, HasSelf<State>>(&mut l, |s| s)
            .map_err(|e| Error::Load(format!("{e:#}")))?;
        let pre = l
            .instantiate_pre(c)
            .map_err(|e| Error::Load(format!("{e:#}")))?;
        let pre = ServerPre::new(pre).map_err(|e| Error::Load(format!("{e:#}")))?;
        let mut p = ServerPlugin {
            id: manifest.id.clone(),
            pre,
            grants,
            kv,
            hooks: Vec::new(),
        };
        let hooks = p
            .run(Limits::SNIFF, |i, s| {
                i.freebv_plugin_server_plugin().call_hooks(s)
            })?
            .value;
        p.hooks = hooks
            .into_iter()
            .filter(|h| HOOKS.contains(&h.as_str()))
            .collect();
        Ok(p)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Hooks it implements and may run with its grants.
    pub fn hooks(&self) -> impl Iterator<Item = &str> {
        self.hooks
            .iter()
            .map(String::as_str)
            .filter(|h| self.grants.has(&hook_permission(h)))
    }

    pub fn handles(&self, hook: &str) -> bool {
        self.hooks().any(|h| h == hook)
    }

    fn run<R>(
        &self,
        limits: Limits,
        f: impl FnOnce(&Server, &mut Store<State>) -> wasmtime::Result<R>,
    ) -> Result<Called<R>, Error> {
        let state = State {
            grants: self.grants.clone(),
            limits: StoreLimitsBuilder::new()
                .memory_size(limits.memory)
                .table_elements(100_000)
                .instances(32)
                .tables(32)
                .memories(4)
                .trap_on_grow_failure(true)
                .build(),
            kv: self.kv.clone(),
            logs: Vec::new(),
        };
        let mut store = Store::new(engine(), state);
        store.limiter(|s| &mut s.limits);
        store.epoch_deadline_trap();
        let _ = store.set_fuel(limits.fuel);
        store.set_epoch_deadline(limits.ticks());
        let inst = self
            .pre
            .instantiate(&mut store)
            .map_err(|e| Error::Fault(format!("{e:#}")))?;
        let value = f(&inst, &mut store).map_err(|e| {
            Error::Fault(match e.downcast_ref::<wasmtime::Trap>() {
                Some(wasmtime::Trap::OutOfFuel) => "ran out of its instruction budget".to_owned(),
                Some(wasmtime::Trap::Interrupt) => "took too long".to_owned(),
                _ => format!("{e:#}"),
            })
        })?;
        Ok(Called {
            value,
            logs: store.into_data().logs,
        })
    }

    fn check(&self, hook: &str) -> Result<(), Error> {
        if self.handles(hook) {
            Ok(())
        } else {
            Err(Error::Refused(format!("{} does not run {hook}", self.id)))
        }
    }

    pub fn validate_upload(&self, mut u: Upload) -> Result<Called<Verdict>, Error> {
        self.check("upload.validate")?;
        u.head.truncate(UPLOAD_HEAD);
        self.run(Limits::SERVER, |i, s| {
            i.freebv_plugin_server_plugin().call_validate_upload(s, &u)
        })
    }

    pub fn review_submission(&self, sub: &Submission) -> Result<Called<Review>, Error> {
        self.check("submission.review")?;
        self.run(Limits::SERVER, |i, s| {
            i.freebv_plugin_server_plugin()
                .call_review_submission(s, sub)
        })
    }

    pub fn index_terms(&self, item: &IndexItem) -> Result<Called<Vec<String>>, Error> {
        self.check("search.index")?;
        let mut r = self.run(Limits::SERVER, |i, s| {
            i.freebv_plugin_server_plugin().call_index_terms(s, item)
        })?;
        r.value.truncate(1000);
        r.value.retain(|t| !t.is_empty() && t.len() <= 100);
        Ok(r)
    }
}

/// The permission a hook needs.
pub fn hook_permission(hook: &str) -> Permission {
    match hook {
        "upload.validate" => Permission::UploadRead,
        "submission.review" => Permission::SubmissionRead,
        _ => Permission::SearchRead,
    }
}
