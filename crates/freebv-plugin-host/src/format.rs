//! Format plugins (`freebv:plugin/format`): bytes in, board out.

use std::sync::Mutex;

use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Store, StoreLimits, StoreLimitsBuilder};

use crate::bindings::freebv::plugin::types::{self, Level};
use crate::engine::{compile, engine, Limits};
use crate::format_bindings::{Format, FormatImports, FormatPre};
use crate::manifest::{FormatDecl, Kind, Manifest};
use crate::Error;

/// Bytes of a file a plugin gets to sniff.
pub const SNIFF_BYTES: usize = 64 << 10;

struct State {
    limits: StoreLimits,
    logs: Vec<String>,
}

impl types::Host for State {}

impl FormatImports for State {
    fn log(&mut self, _level: Level, message: String) {
        if self.logs.len() < 100 {
            self.logs.push(message.chars().take(500).collect());
        }
    }
}

/// A loaded format plugin. Each call runs in a fresh instance, so one file
/// can never see anything left over from another.
pub struct FormatPlugin {
    id: String,
    formats: Vec<FormatDecl>,
    pre: FormatPre<State>,
    lock: Mutex<()>,
}

fn run<R>(
    pre: &FormatPre<State>,
    limits: Limits,
    f: impl FnOnce(&Format, &mut Store<State>) -> wasmtime::Result<R>,
) -> Result<R, Error> {
    let state = State {
        limits: StoreLimitsBuilder::new()
            .memory_size(limits.memory)
            .table_elements(100_000)
            .instances(32)
            .tables(32)
            .memories(4)
            .trap_on_grow_failure(true)
            .build(),
        logs: Vec::new(),
    };
    let mut store = Store::new(engine(), state);
    store.limiter(|s| &mut s.limits);
    store.epoch_deadline_trap();
    let _ = store.set_fuel(limits.fuel);
    store.set_epoch_deadline(limits.ticks());
    let inst = pre
        .instantiate(&mut store)
        .map_err(|e| Error::Fault(format!("{e:#}")))?;
    f(&inst, &mut store).map_err(|e| {
        Error::Fault(match e.downcast_ref::<wasmtime::Trap>() {
            Some(wasmtime::Trap::OutOfFuel) => "ran out of its instruction budget".to_owned(),
            Some(wasmtime::Trap::Interrupt) => "took too long".to_owned(),
            _ => format!("{e:#}"),
        })
    })
}

impl FormatPlugin {
    pub fn load(manifest: &Manifest, wasm: &[u8]) -> Result<FormatPlugin, Error> {
        Self::from_component(manifest, &compile(wasm)?)
    }

    pub fn from_component(manifest: &Manifest, c: &Component) -> Result<FormatPlugin, Error> {
        if manifest.kind != Kind::Format {
            return Err(Error::Load("not a format plugin".into()));
        }
        let mut l = Linker::new(engine());
        Format::add_to_linker::<State, HasSelf<State>>(&mut l, |s| s)
            .map_err(|e| Error::Load(format!("{e:#}")))?;
        let pre = l
            .instantiate_pre(c)
            .map_err(|e| Error::Load(format!("{e:#}")))?;
        let pre = FormatPre::new(pre).map_err(|e| Error::Load(format!("{e:#}")))?;
        Ok(FormatPlugin {
            id: manifest.id.clone(),
            formats: manifest.formats.clone(),
            pre,
            lock: Mutex::new(()),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn formats(&self) -> &[FormatDecl] {
        &self.formats
    }

    /// Whether the start of `bytes` looks like `format`. Faults count as no.
    pub fn sniff(&self, format: &str, bytes: &[u8]) -> bool {
        let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
        let _g = self.lock.lock();
        run(&self.pre, Limits::SNIFF, |i, s| {
            i.freebv_plugin_format_plugin().call_sniff(s, format, head)
        })
        .unwrap_or(false)
    }

    /// Reads a whole file as `format`; the board is checked before it is
    /// returned.
    pub fn parse(&self, format: &str, bytes: &[u8]) -> Result<freebv_core::Board, Error> {
        let _g = self.lock.lock();
        let board = run(&self.pre, Limits::PARSE, |i, s| {
            i.freebv_plugin_format_plugin().call_parse(s, format, bytes)
        })?
        .map_err(Error::Refused)?;
        crate::board::from_wit(&board).map_err(Error::Refused)
    }
}
