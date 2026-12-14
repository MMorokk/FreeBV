//! ASUS-style boardviews delivered as loose text files in one folder:
//! `format.asc` (outline), `pins.asc` (parts and pins) and `nails.asc`
//! (test points). They are the sections of a Honhan BDV file, split out
//! and not encoded, so opening any one of them reads its siblings, joins
//! them under `<<name>>` markers and hands the result to the BDV reader.
//!
//! File names are matched without regard to case (`Pins.asc`). PADS
//! `.asc` boards have other names and are not affected.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The sections, in the order the BDV reader expects them.
pub const SECTIONS: [&str; 3] = ["format.asc", "pins.asc", "nails.asc"];

/// The file in `dir` called `name`, any case.
fn sibling(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
}

/// When `path` is one of the section files and its folder has a
/// `pins.asc`, the joined sections, ready for [`crate::load`]. `None` for
/// any other file.
pub fn bundle(path: &Path) -> Option<io::Result<Vec<u8>>> {
    let name = path.file_name()?.to_str()?;
    if !SECTIONS.iter().any(|s| s.eq_ignore_ascii_case(name)) {
        return None;
    }
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = dir.unwrap_or(Path::new("."));
    sibling(dir, "pins.asc")?;
    let mut out = Vec::new();
    for section in SECTIONS {
        out.extend_from_slice(format!("<<{section}>>\r\n").as_bytes());
        if let Some(p) = sibling(dir, section) {
            match fs::read(&p) {
                Ok(bytes) => out.extend_from_slice(&bytes),
                Err(e) => return Some(Err(e)),
            }
            out.extend_from_slice(b"\r\n");
        }
    }
    Some(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_loose_section_files() {
        let dir = std::env::temp_dir().join(format!("freebv-asc-set-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("Format.asc"),
            "Board Outline Contour\r\nX Y\r\n0 0\r\n2 0\r\n2 1\r\n0 1\r\n",
        )
        .unwrap();
        fs::write(
            dir.join("PINS.ASC"),
            "Part Pins List\r\nPart R1 (T)\r\n1 1 0.1 0.1 1 VCC 5\r\n2 2 0.2 0.1 1 GND 6\r\n",
        )
        .unwrap();
        fs::write(dir.join("board.asc"), "*PADS-PCB*\r\n").unwrap();

        // No nails file: parts, pins and outline still load.
        let bytes = bundle(&dir.join("Format.asc")).unwrap().unwrap();
        let loaded = crate::load(&bytes).unwrap();
        assert_eq!(loaded.format, Some(crate::Format::Bdv));
        let s = loaded.board.summary();
        assert_eq!((s.parts, s.pins), (1, 2));
        assert!(!loaded.board.outline_is_generated);
        let via_path = crate::load_path(dir.join("PINS.ASC")).unwrap();
        assert_eq!(via_path.board.summary().pins, 2);

        // Other .asc files are left alone.
        assert!(bundle(&dir.join("board.asc")).is_none());
        fs::remove_file(dir.join("PINS.ASC")).unwrap();
        assert!(bundle(&dir.join("Format.asc")).is_none(), "needs pins.asc");
        let _ = fs::remove_dir_all(&dir);
    }
}
