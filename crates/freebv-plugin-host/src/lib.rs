//! The FreeBV plugin host: runs plugins as WebAssembly components on
//! Wasmtime, in a sandbox that starts with no access at all.
//!
//! A plugin gets only FreeBV's own host functions (no WASI: no files,
//! network, clock or environment), and each of those checks a
//! [`Permission`] the user granted before it acts. Every call runs with a
//! memory cap, an instruction budget and a wall-clock timeout
//! ([`Limits`]); a plugin that faults three times is turned off until it is
//! loaded again.
//!
//! The interface is written in WIT, in the repository's `wit/` folder:
//! `freebv:plugin/viewer` (panels, commands, overlays) and
//! `freebv:plugin/format` (board file formats).

mod board;
mod engine;
mod format;
mod manifest;
pub mod package;
mod permission;
pub mod registry;
pub mod server;
mod storage;
mod viewer;

pub use engine::{compile, componentize, engine, is_component, Limits};
pub use format::FormatPlugin;
pub use manifest::{valid_id, FormatDecl, Kind, Manifest, ManifestError, API_VERSIONS};
pub use package::Package;
pub use permission::{valid_host, Grants, Permission, Risk};
pub use storage::{Storage, DEFAULT_CAP};
pub use viewer::{
    Header, HttpRequest, HttpResponse, LogLine, Net, NoteInfo, Request, ViewerPlugin, ViewerSetup,
};

/// Types of the plugin interface, as Rust types.
pub mod wit {
    pub use crate::bindings::exports::freebv::plugin::viewer_plugin::{
        CommandInfo, Event, PanelInfo, Registration,
    };
    pub use crate::bindings::freebv::plugin::host::NavigateTo;
    pub use crate::bindings::freebv::plugin::types::{Level, Point, Selection, Side};
    pub use crate::bindings::freebv::plugin::ui::{
        Button, Checkbox, Draw, Input, KeyValue, Shape, Table, TextInput, Tone, Widget,
    };
}

pub(crate) mod bindings {
    wasmtime::component::bindgen!({
        path: "../../wit",
        world: "viewer",
        additional_derives: [PartialEq],
    });
}

pub(crate) mod server_bindings {
    wasmtime::component::bindgen!({
        path: "../../wit",
        world: "server",
        with: {
            "freebv:plugin/types": crate::bindings::freebv::plugin::types,
        },
        additional_derives: [PartialEq],
    });
}

/// The AI hooks alone: they are optional, so they are looked up apart from
/// the `server` world every server plugin has.
pub(crate) mod server_ai_bindings {
    wasmtime::component::bindgen!({
        inline: "
            package freebv:host-side;
            world ai-hooks {
                export freebv:plugin/server-ai@0.1.0;
            }
        ",
        path: "../../wit",
        world: "freebv:host-side/ai-hooks",
        additional_derives: [PartialEq],
    });
}

pub(crate) mod format_bindings {
    wasmtime::component::bindgen!({
        path: "../../wit",
        world: "format",
        with: {
            "freebv:plugin/types": crate::bindings::freebv::plugin::types,
        },
    });
}

/// Something went wrong loading or calling a plugin.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Error {
    #[error("cannot load plugin: {0}")]
    Load(String),
    /// The plugin trapped, ran out of fuel or time, or hit its memory cap.
    #[error("plugin stopped: {0}")]
    Fault(String),
    #[error("plugin is turned off after repeated faults")]
    Disabled,
    /// The plugin asked for something it does not hold or did something
    /// the host does not allow.
    #[error("{0}")]
    Refused(String),
}
