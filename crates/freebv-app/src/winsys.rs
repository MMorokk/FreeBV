//! Which window system FreeBV uses on Linux: Wayland or X11 (XWayland).
//!
//! winit 0.30 doesn't support drag and drop on Wayland, so a user who wants
//! to drop files onto the window on a Wayland desktop can switch to X11
//! here. The choice is read before the window exists, so it lives in its
//! own small file rather than in the egui settings.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WindowSystem {
    /// Wayland when available, otherwise X11.
    #[default]
    Auto,
    X11,
    Wayland,
}

impl WindowSystem {
    pub const ALL: [WindowSystem; 3] =
        [WindowSystem::Auto, WindowSystem::X11, WindowSystem::Wayland];

    pub fn label(self) -> &'static str {
        match self {
            WindowSystem::Auto => "Automatic (Wayland when available)",
            WindowSystem::X11 => "X11 (drag and drop works)",
            WindowSystem::Wayland => "Wayland",
        }
    }

    fn key(self) -> &'static str {
        match self {
            WindowSystem::Auto => "auto",
            WindowSystem::X11 => "x11",
            WindowSystem::Wayland => "wayland",
        }
    }

    fn parse(s: &str) -> Option<WindowSystem> {
        WindowSystem::ALL
            .into_iter()
            .find(|w| w.key().eq_ignore_ascii_case(s.trim()))
    }
}

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("freebv").join("window-system"))
}

/// The saved choice; `FREEBV_WINDOW_SYSTEM=x11|wayland` overrides it.
pub fn load() -> WindowSystem {
    if let Some(w) = std::env::var("FREEBV_WINDOW_SYSTEM")
        .ok()
        .and_then(|v| WindowSystem::parse(&v))
    {
        return w;
    }
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| WindowSystem::parse(&s))
        .unwrap_or_default()
}

pub fn save(w: WindowSystem) -> Result<(), String> {
    let f = file().ok_or("no config folder (HOME is not set)")?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&f, w.key()).map_err(|e| e.to_string())
}

/// True when this run ends up on Wayland, where drops don't arrive.
pub fn on_wayland(choice: WindowSystem) -> bool {
    if !cfg!(all(unix, not(target_os = "macos"))) {
        return false;
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    match choice {
        WindowSystem::Auto | WindowSystem::Wayland => wayland,
        WindowSystem::X11 => !x11 && wayland,
    }
}
