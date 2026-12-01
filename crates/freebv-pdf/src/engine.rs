//! Finding and loading the pdfium library.
//!
//! pdfium (BSD-3-Clause / Apache-2.0) is the PDF engine Chromium uses. It is
//! loaded at run time, so FreeBV builds without it and the board viewer
//! works when it is missing; only the schematic pane needs it.
//!
//! Search order:
//! 1. `FREEBV_PDFIUM`: the library file itself, or a folder holding it.
//! 2. The folder of the running executable, then `../lib` and
//!    `../Frameworks` next to it (Linux and macOS packages).
//! 3. The current folder.
//! 4. The system library path.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pdfium_render::prelude::Pdfium;

use crate::PdfError;

static ENGINE: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// The platform's file name for the library (`libpdfium.so`, `pdfium.dll`,
/// `libpdfium.dylib`).
pub fn library_file_name() -> PathBuf {
    PathBuf::from(Pdfium::pdfium_platform_library_name())
}

/// Folders and files tried before the system library, in order.
pub fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let name = library_file_name();
    if let Some(p) = std::env::var_os("FREEBV_PDFIUM").map(PathBuf::from) {
        if p.is_dir() {
            out.push(p.join(&name));
        } else {
            out.push(p);
        }
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        out.push(dir.join(&name));
        out.push(dir.join("..").join("lib").join(&name));
        out.push(dir.join("..").join("Frameworks").join(&name));
    }
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join(&name));
    }
    out
}

fn load() -> Result<Pdfium, String> {
    let mut tried = Vec::new();
    for p in candidate_paths() {
        if !p.is_file() {
            continue;
        }
        match Pdfium::bind_to_library(&p) {
            Ok(b) => return Ok(Pdfium::new(b)),
            Err(e) => tried.push(format!("{}: {e}", p.display())),
        }
    }
    match Pdfium::bind_to_system_library() {
        Ok(b) => Ok(Pdfium::new(b)),
        Err(e) => {
            tried.push(format!("system library: {e}"));
            Err(format!(
                "could not load the pdfium library ({}). Put {} next to the FreeBV \
                 executable or set FREEBV_PDFIUM to its path. Tried: {}",
                e,
                library_file_name().display(),
                tried.join("; ")
            ))
        }
    }
}

/// The process-wide pdfium instance, loaded on first use.
pub fn engine() -> Result<&'static Pdfium, PdfError> {
    ENGINE
        .get_or_init(load)
        .as_ref()
        .map_err(|e| PdfError::Engine(e.clone()))
}

/// Whether pdfium can be loaded. Loads it if it was not yet.
pub fn available() -> bool {
    engine().is_ok()
}
