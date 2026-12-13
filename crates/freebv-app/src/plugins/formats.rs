//! Board formats from format plugins, next to the built-in ones.

use std::sync::{Arc, OnceLock, RwLock};

use freebv_core::Board;
use freebv_formats::{Error, FormatHandler, LoadOptions, Registry};
use freebv_plugin_host::{FormatDecl, FormatPlugin};

/// One format of a format plugin.
pub struct PluginFormat {
    plugin: Arc<FormatPlugin>,
    /// The plugin's own id for it.
    local: String,
    /// `<plugin>/<format>`.
    id: String,
    name: String,
    extensions: Vec<&'static str>,
    order: u32,
}

impl PluginFormat {
    pub fn new(plugin: Arc<FormatPlugin>, plugin_name: &str, d: &FormatDecl) -> PluginFormat {
        PluginFormat {
            id: format!("{}/{}", plugin.id(), d.id),
            name: format!("{} ({plugin_name})", d.name),
            local: d.id.clone(),
            // A handful of short strings per plugin load, kept for the
            // life of the app because the trait hands out `&[&str]`.
            extensions: (d.extensions.iter())
                .map(|e| &*Box::leak(e.clone().into_boxed_str()))
                .collect(),
            order: d.sniff_order.max(100),
            plugin,
        }
    }
}

impl FormatHandler for PluginFormat {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn extensions(&self) -> &[&str] {
        &self.extensions
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        self.plugin.sniff(&self.local, bytes)
    }
    fn parse(&self, bytes: &[u8], _options: &LoadOptions) -> Result<Board, Error> {
        self.plugin
            .parse(&self.local, bytes)
            .map_err(|e| Error::Handler {
                format: self.name.clone(),
                message: e.to_string(),
            })
    }
    fn sniff_order(&self) -> u32 {
        self.order
    }
}

fn cell() -> &'static RwLock<Arc<Registry>> {
    static R: OnceLock<RwLock<Arc<Registry>>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(Arc::new(Registry::with_builtins())))
}

/// Built-in formats plus those of the enabled format plugins.
pub fn registry() -> Arc<Registry> {
    cell().read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Rebuilds the registry from the built-ins and `handlers`.
pub fn set_plugin_formats(handlers: Vec<Arc<PluginFormat>>) {
    let mut r = Registry::with_builtins();
    for h in handlers {
        r.register(h);
    }
    *cell().write().unwrap_or_else(|e| e.into_inner()) = Arc::new(r);
}
