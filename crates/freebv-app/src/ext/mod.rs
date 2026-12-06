//! Extension points: open registries the app's own features use and that
//! plugins (planned, see `CLAUDE.md`) will hook into later.
//!
//! - [`commands`]: every command by string id, built-in or added.
//! - [`panels`]: dockable windows behind the [`panels::Panel`] trait.
//! - [`overlay`]: shapes drawn on the board, in board coordinates.
//! - [`events`]: what happened this frame, for panels and overlays.
//! - [`context`]: the board and selection as plain data, by name (for
//!   plugin `board.read` calls and the planned AI help tools).
//!
//! The AI help (planned) is meant to arrive as a [`panels::Panel`] that
//! reads [`context`] and changes the view only through `Action`s, like
//! any plugin.
//!
//! Nothing here is registered by default beyond the built-in commands, so
//! with no extras the app draws and behaves exactly as before.

// Most of this API is for features and plugins still to come; the app
// itself uses only part of it so far.
#![allow(dead_code)]

pub mod commands;
pub mod context;
pub mod events;
pub mod overlay;
pub mod panels;

pub use commands::CommandRegistry;
pub use events::{AppEvent, EventBus, SelectionInfo};
pub use overlay::Overlays;
pub use panels::{PanelCtx, Panels};
