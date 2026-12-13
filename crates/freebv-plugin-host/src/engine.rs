//! The shared Wasmtime engine, resource limits and component loading.

use std::sync::OnceLock;
use std::time::Duration;

use wasmtime::component::Component;
use wasmtime::{Config, Engine};

use crate::Error;

/// How often the engine's clock ticks; timeouts are counted in ticks.
const TICK: Duration = Duration::from_millis(10);

/// Resource limits for one call into a plugin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Linear memory, in bytes, for the whole plugin.
    pub memory: usize,
    /// Instruction budget (Wasmtime fuel) per call.
    pub fuel: u64,
    /// Wall-clock time per call. Time spent in host calls (such as network
    /// requests) counts too.
    pub timeout: Duration,
}

impl Limits {
    /// Panels, overlays and events: they run often, so they must be quick.
    pub const UI: Limits = Limits {
        memory: 64 << 20,
        fuel: 1_000_000_000,
        timeout: Duration::from_secs(2),
    };
    /// Commands, which may do real work or wait on the network.
    pub const COMMAND: Limits = Limits {
        memory: 64 << 20,
        fuel: 10_000_000_000,
        timeout: Duration::from_secs(30),
    };
    /// One server hook call (an upload, a submission, a file to index).
    /// Servers run these on request paths, so they stay short.
    pub const SERVER: Limits = Limits {
        memory: 64 << 20,
        fuel: 2_000_000_000,
        timeout: Duration::from_secs(2),
    };
    /// Parsing a whole board file.
    pub const PARSE: Limits = Limits {
        memory: 512 << 20,
        fuel: 50_000_000_000,
        timeout: Duration::from_secs(20),
    };
    /// Sniffing the start of a file.
    pub const SNIFF: Limits = Limits {
        memory: 64 << 20,
        fuel: 50_000_000,
        timeout: Duration::from_millis(500),
    };

    pub(crate) fn ticks(&self) -> u64 {
        (self.timeout.as_millis() / TICK.as_millis()).max(1) as u64
    }
}

/// The process-wide engine, with fuel and epoch interruption on and a
/// thread that ticks its clock.
pub fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.wasm_component_model(true)
            .consume_fuel(true)
            .epoch_interruption(true)
            .max_wasm_stack(1 << 20);
        // Only fails for settings this build does not support; the ones
        // above are all compiled in.
        #[allow(clippy::expect_used)]
        let engine = Engine::new(&c).expect("Wasmtime engine");
        let ticker = engine.weak();
        std::thread::Builder::new()
            .name("plugin-clock".into())
            .spawn(move || {
                while let Some(e) = ticker.upgrade() {
                    e.increment_epoch();
                    drop(e);
                    std::thread::sleep(TICK);
                }
            })
            .ok();
        engine
    })
}

/// Whether `bytes` is a WebAssembly component (not a core module).
pub fn is_component(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && bytes[..4] == *b"\0asm" && bytes[4..8] == [0x0d, 0x00, 0x01, 0x00]
}

/// Turns a core module built with `wit-bindgen` (for
/// `wasm32-unknown-unknown`) into a component; components pass through.
pub fn componentize(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    if is_component(bytes) {
        return Ok(bytes.to_vec());
    }
    if bytes.len() < 8 || bytes[..4] != *b"\0asm" {
        return Err(Error::Load("not a WebAssembly file".into()));
    }
    wit_component::ComponentEncoder::default()
        .module(bytes)
        .and_then(|e| e.validate(true).encode())
        .map_err(|e| Error::Load(format!("cannot make a component: {e:#}")))
}

/// Compiles a component (or a core module, see [`componentize`]).
pub fn compile(bytes: &[u8]) -> Result<Component, Error> {
    let bytes = componentize(bytes)?;
    Component::new(engine(), &bytes).map_err(|e| Error::Load(format!("{e:#}")))
}
