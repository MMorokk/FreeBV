//! PDF schematics for FreeBV: rendering, text extraction with positions,
//! name search with fallbacks, and Part Find across a folder of PDFs.
//!
//! Rendering and text extraction use pdfium, loaded at run time (see
//! [`engine`]). Search, word grouping and Part Find clustering are plain
//! Rust over [`TextIndex`] and work without pdfium, which keeps them easy to
//! test.

pub mod doc;
pub mod engine;
pub mod geom;
pub mod partfind;
pub mod search;
pub mod text;
pub mod worker;

use std::path::{Path, PathBuf};

pub use doc::{Document, Image, RenderOptions};
pub use geom::{PRect, PageSize};
pub use search::{search, MatchMode, SearchHit, SearchOptions, SearchResult};
pub use text::{PageText, TextIndex, Word};

#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    #[error("{0}")]
    Engine(String),
    #[error("{0}")]
    Pdfium(#[from] pdfium_render::prelude::PdfiumError),
    #[error("no page {}", .0 + 1)]
    NoPage(usize),
    #[error("the region is outside the page")]
    EmptyRegion,
}

/// PDFs in the board's folder, best match for the board first.
///
/// A PDF whose name equals the board's (`board.pdf` for `board.brd`) comes
/// first, then names that start with it (`board-schematic.pdf`,
/// `board_sch.pdf`), then the rest of the folder by shared prefix length.
pub fn schematic_candidates(board: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (board.parent(), board.file_stem()) else {
        return Vec::new();
    };
    let stem = stem.to_string_lossy().to_lowercase();
    let Ok(rd) = std::fs::read_dir(if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    }) else {
        return Vec::new();
    };
    let mut found: Vec<(u8, usize, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
        })
        .map(|p| {
            let s = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let common = s
                .chars()
                .zip(stem.chars())
                .take_while(|(a, b)| a == b)
                .count();
            let rank = if s == stem {
                0
            } else if s.starts_with(&stem) {
                1
            } else {
                2
            };
            (rank, usize::MAX - common, p)
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, _, p)| p).collect()
}

/// The PDF to open automatically with a board: one whose name is the
/// board's, or starts with it.
pub fn auto_schematic(board: &Path) -> Option<PathBuf> {
    let stem = board.file_stem()?.to_string_lossy().to_lowercase();
    schematic_candidates(board).into_iter().find(|p| {
        p.file_stem()
            .is_some_and(|s| s.to_string_lossy().to_lowercase().starts_with(&stem))
    })
}

/// A board file next to `pdf` with a matching name, for Part Find hits.
/// `exts` lists board extensions to accept.
pub fn board_for_schematic(pdf: &Path, exts: &[&str]) -> Option<PathBuf> {
    let dir = pdf.parent()?;
    let stem = pdf.file_stem()?.to_string_lossy().to_lowercase();
    let mut best: Option<(usize, PathBuf)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        let ok_ext = p
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .is_some_and(|x| x != "pdf" && exts.iter().any(|e| e.eq_ignore_ascii_case(&x)));
        if !ok_ext || !p.is_file() {
            continue;
        }
        let s = p.file_stem()?.to_string_lossy().to_lowercase();
        if !stem.starts_with(&s) {
            continue;
        }
        if best.as_ref().map_or(true, |(n, _)| s.len() > *n) {
            best = Some((s.len(), p));
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_schematic_and_board_by_name() {
        let dir = std::env::temp_dir().join(format!("freebv-pdf-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in [
            "ALTIMET02.brd",
            "ALTIMET02-schematic.pdf",
            "ALTI.pdf",
            "other.pdf",
            "ALTIMET02.bvr",
        ] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let board = dir.join("ALTIMET02.brd");
        let c = schematic_candidates(&board);
        let names: Vec<String> = c
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["ALTIMET02-schematic.pdf", "ALTI.pdf", "other.pdf"]);
        assert_eq!(
            auto_schematic(&board).unwrap().file_name().unwrap(),
            "ALTIMET02-schematic.pdf"
        );
        let b = board_for_schematic(&dir.join("ALTIMET02-schematic.pdf"), &["brd"]).unwrap();
        assert_eq!(b.file_name().unwrap(), "ALTIMET02.brd");
        assert!(board_for_schematic(&dir.join("other.pdf"), &["brd"]).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
