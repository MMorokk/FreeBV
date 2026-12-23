//! An open list of format handlers.
//!
//! Detection used to be one long `if`/`else` chain over a closed
//! [`Format`] enum. It now asks each [`FormatHandler`] in a [`Registry`] in
//! turn, so new readers (later: plugins) can be added without touching the
//! chain. The built-in handlers wrap [`Format`] and keep its detection
//! order.

use std::sync::{Arc, OnceLock};

use freebv_core::Board;

use crate::{Error, Format, LoadOptions};

/// One boardview format reader.
pub trait FormatHandler: Send + Sync {
    /// Stable string id, lower case, e.g. `"brd"` or `"kicad"`. Plugin
    /// handlers use `"<plugin id>/<format>"`.
    fn id(&self) -> &str;
    /// Name shown to people, e.g. `"Testlink BRD"`.
    fn name(&self) -> &str;
    /// Usual extensions, lower case without the dot. Only hints: files are
    /// always detected from their contents.
    fn extensions(&self) -> &[&str];
    /// Whether `bytes` look like this format. Must be cheap and must never
    /// panic, whatever the input.
    fn sniff(&self, bytes: &[u8]) -> bool;
    /// Parses `bytes`. Must return an error, never panic, on bad input.
    fn parse(&self, bytes: &[u8], options: &LoadOptions) -> Result<Board, Error>;
    /// Detection priority: lower is asked first. Formats with strong magic
    /// bytes go early, loose text formats late. Built-ins use 0..100.
    fn sniff_order(&self) -> u32 {
        1000
    }
    /// The built-in [`Format`] this handler reads, if it is one.
    fn builtin(&self) -> Option<Format> {
        None
    }
}

/// A content check.
type Sniff = fn(&[u8]) -> bool;

/// A built-in format.
struct Builtin {
    format: Format,
    id: &'static str,
    order: u32,
    sniff: Sniff,
}

impl FormatHandler for Builtin {
    fn id(&self) -> &str {
        self.id
    }
    fn name(&self) -> &str {
        self.format.name()
    }
    fn extensions(&self) -> &[&str] {
        self.format.extensions()
    }
    fn sniff(&self, bytes: &[u8]) -> bool {
        (self.sniff)(bytes)
    }
    fn parse(&self, bytes: &[u8], options: &LoadOptions) -> Result<Board, Error> {
        self.format.parse_with(bytes, options)
    }
    fn sniff_order(&self) -> u32 {
        self.order
    }
    fn builtin(&self) -> Option<Format> {
        Some(self.format)
    }
}

/// Format handlers. Listed in the order they were added; asked in
/// [`FormatHandler::sniff_order`] order.
#[derive(Clone, Default)]
pub struct Registry {
    handlers: Vec<Arc<dyn FormatHandler>>,
    /// Indices into `handlers`, by sniff order.
    sniffing: Vec<usize>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.handlers.iter().map(|h| h.id()))
            .finish()
    }
}

impl Registry {
    /// An empty registry.
    pub fn new() -> Registry {
        Registry::default()
    }

    /// The built-in formats, listed in [`Format::ALL`] order.
    pub fn with_builtins() -> Registry {
        use crate::*;
        // Same order as the detection chain this replaced.
        let sniff: [(Format, &str, Sniff); 20] = [
            (Format::Xzz, "xzz", xzz::is_xzz),
            (Format::Tvw, "tvw", tvw::is_tvw),
            (Format::Cst, "cst", cst::is_cst),
            (Format::Altium, "altium", altium::is_altium),
            (
                Format::AllegroBrd,
                "allegro-brd",
                allegro_brd::is_allegro_brd,
            ),
            (Format::Brd, "brd", brd::is_brd),
            (Format::Brd2, "brd2", brd2::is_brd2),
            (Format::Bvr3, "bvr3", bvr::is_v3),
            (Format::Bvr1, "bvr1", bvr::is_v1),
            (Format::KiCad, "kicad", kicad::is_kicad),
            (Format::Eagle, "eagle", eagle::is_eagle),
            (Format::Pads, "pads", pads::is_pads),
            (Format::Allegro, "allegro", allegro::is_allegro),
            (Format::EasyEdaPro, "easyeda-pro", easyeda::is_easyeda_pro),
            (Format::Ipc2581, "ipc2581", ipc2581::is_ipc2581),
            (Format::HyperLynx, "hyperlynx", hyperlynx::is_hyperlynx),
            (Format::GenCad, "gencad", gencad::is_gencad),
            (Format::Fz, "fz", fz::is_plain_fz),
            (Format::Bdv, "bdv", bdv::is_bdv),
            // Encrypted, so never sniffed: found by key or extension.
            (Format::Cae, "cae", |_| false),
        ];
        let mut r = Registry::new();
        for format in Format::ALL {
            let (order, &(_, id, sniff)) = (sniff.iter().enumerate())
                .find(|(_, (f, _, _))| *f == format)
                .expect("every format has a detector");
            r.register(Arc::new(Builtin {
                format,
                id,
                order: order as u32,
                sniff,
            }));
        }
        r
    }

    /// The shared registry of built-in formats.
    pub fn builtin() -> &'static Registry {
        static R: OnceLock<Registry> = OnceLock::new();
        R.get_or_init(Registry::with_builtins)
    }

    /// Adds a handler after the existing ones. A handler whose id is
    /// already registered replaces the old one in place.
    pub fn register(&mut self, handler: Arc<dyn FormatHandler>) {
        match self.handlers.iter().position(|h| h.id() == handler.id()) {
            Some(i) => self.handlers[i] = handler,
            None => self.handlers.push(handler),
        }
        let h = &self.handlers;
        self.sniffing = (0..h.len()).collect();
        // Stable: equal orders keep registration order.
        self.sniffing.sort_by_key(|&i| h[i].sniff_order());
    }

    /// Every handler, in the order they were added.
    pub fn handlers(&self) -> impl Iterator<Item = &dyn FormatHandler> {
        self.handlers.iter().map(|h| h.as_ref())
    }

    /// The handler with this id.
    pub fn get(&self, id: &str) -> Option<&dyn FormatHandler> {
        self.handlers().find(|h| h.id() == id)
    }

    /// The handler for a built-in format.
    pub fn for_format(&self, format: Format) -> Option<&dyn FormatHandler> {
        self.handlers().find(|h| h.builtin() == Some(format))
    }

    /// The first handler, by sniff order, that recognises `bytes`.
    pub fn detect(&self, bytes: &[u8]) -> Option<&dyn FormatHandler> {
        (self.sniffing.iter())
            .map(|&i| self.handlers[i].as_ref())
            .find(|h| h.sniff(bytes))
    }

    /// Every extension any handler uses, sorted, without repeats.
    pub fn extensions(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .handlers()
            .flat_map(|h| h.extensions().iter().copied())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_cover_every_format_once() {
        let r = Registry::builtin();
        for f in Format::ALL {
            let h = r.for_format(f).expect("handler");
            assert_eq!(h.name(), f.name());
            assert_eq!(r.get(h.id()).map(|h| h.builtin()), Some(Some(f)));
        }
        assert_eq!(r.handlers().count(), Format::ALL.len());
        let listed: Vec<_> = r.handlers().filter_map(|h| h.builtin()).collect();
        assert_eq!(listed, Format::ALL);
    }

    struct Fake;
    impl FormatHandler for Fake {
        fn id(&self) -> &str {
            "test/fake"
        }
        fn name(&self) -> &str {
            "Fake"
        }
        fn extensions(&self) -> &[&str] {
            &["fake"]
        }
        fn sniff(&self, bytes: &[u8]) -> bool {
            bytes.starts_with(b"FAKE")
        }
        fn parse(&self, _: &[u8], _: &LoadOptions) -> Result<Board, Error> {
            let mut b = freebv_core::BoardBuilder::new();
            b.add_part(freebv_core::PartSpec::new("R1", freebv_core::Side::Top));
            Ok(b.finish())
        }
    }

    #[test]
    fn extra_handlers_are_detected() {
        let mut r = Registry::with_builtins();
        r.register(Arc::new(Fake));
        assert_eq!(r.detect(b"FAKE board").map(|h| h.id()), Some("test/fake"));
        assert!(r.extensions().contains(&"fake"));
        let loaded = crate::load_from(&r, b"FAKE", None, &LoadOptions::default()).unwrap();
        assert_eq!(loaded.format_id, "test/fake");
        assert_eq!(loaded.format, None);
        assert!(crate::load(b"FAKE").is_err());
    }
}
