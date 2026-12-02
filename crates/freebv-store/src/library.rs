//! Library cache: an index of the boards and schematics in folders the user
//! picks, for fast word search without walking the disk each time.
//!
//! The index is a JSON file in the store folder. A scan walks every root
//! folder (following no symlinks, skipping hidden folders) and records each
//! file whose extension is a board or schematic extension.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Stop a scan after this many files, so pointing the library at `/` does
/// not hang the app.
pub const MAX_FILES: usize = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Board,
    Schematic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
}

impl Entry {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// The library index.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub roots: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    /// Seconds since the Unix epoch of the last finished scan.
    pub scanned: Option<u64>,
    /// True when the last scan stopped at [`MAX_FILES`].
    pub truncated: bool,
}

/// What a scan found, ready to swap into a [`Library`].
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub entries: Vec<Entry>,
    pub truncated: bool,
    /// Roots that could not be read, with the reason.
    pub errors: Vec<(PathBuf, String)>,
}

/// Walks `roots` for files with a board extension (lower case, no dot) or
/// `.pdf`.
pub fn scan(roots: &[PathBuf], board_exts: &[&str], cancel: &dyn Fn() -> bool) -> ScanResult {
    let mut out = ScanResult::default();
    let mut stack: Vec<PathBuf> = Vec::new();
    for root in roots {
        match fs::metadata(root) {
            Ok(m) if m.is_dir() => stack.push(root.clone()),
            Ok(_) => out.errors.push((root.clone(), "not a folder".into())),
            Err(e) => out.errors.push((root.clone(), e.to_string())),
        }
    }
    while let Some(dir) = stack.pop() {
        if cancel() {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            let name = ent.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            // file_type does not follow symlinks: no loops.
            let Ok(ft) = ent.file_type() else { continue };
            let path = ent.path();
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let kind = if ext == "pdf" {
                EntryKind::Schematic
            } else if board_exts.contains(&ext.as_str()) {
                EntryKind::Board
            } else {
                continue;
            };
            let size = ent.metadata().map(|m| m.len()).unwrap_or(0);
            out.entries.push(Entry { path, kind, size });
            if out.entries.len() >= MAX_FILES {
                out.truncated = true;
                return finish(out);
            }
        }
    }
    finish(out)
}

fn finish(mut out: ScanResult) -> ScanResult {
    out.entries.sort_by(|a, b| a.path.cmp(&b.path));
    out.entries.dedup_by(|a, b| a.path == b.path);
    out
}

/// Splits a name into lower-case words at anything that is not a letter or
/// digit: `820-00165_MLB-schematic.pdf` gives `820`, `00165`, `mlb`, ...
fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

impl Library {
    /// Entries whose path (file name and parent folder names inside the
    /// root) contains every query word, file-name matches first. Each query
    /// word matches as a substring, so `82000165` and `00165` both work.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Entry> {
        let q: Vec<String> = words(query).collect();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u8, &Entry)> = Vec::new();
        for e in &self.entries {
            let name = e.file_name().to_lowercase();
            let squashed: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
            let parent = e
                .path
                .parent()
                .map(|p| p.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let mut in_name = true;
            let mut all = true;
            for w in &q {
                if name.contains(w.as_str()) || squashed.contains(w.as_str()) {
                    continue;
                }
                in_name = false;
                if !parent.contains(w.as_str()) {
                    all = false;
                    break;
                }
            }
            if all {
                hits.push((if in_name { 0 } else { 1 }, e));
            }
        }
        hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.path.cmp(&b.1.path)));
        hits.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    /// Schematics in the same folder as `board` whose name shares a word
    /// of three or more characters with it, best first.
    pub fn schematics_for(&self, board: &Path) -> Vec<&Entry> {
        let Some(dir) = board.parent() else {
            return Vec::new();
        };
        let stem = board
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bw: Vec<String> = words(&stem).filter(|w| w.len() >= 3).collect();
        let mut out: Vec<(usize, &Entry)> = self
            .entries
            .iter()
            .filter(|e| e.kind == EntryKind::Schematic && e.path.parent() == Some(dir))
            .map(|e| {
                let n = e.file_name();
                let shared = words(&n).filter(|w| bw.contains(w)).count();
                (shared, e)
            })
            .filter(|(s, _)| *s > 0)
            .collect();
        out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        out.into_iter().map(|(_, e)| e).collect()
    }

    pub fn count(&self, kind: EntryKind) -> usize {
        self.entries.iter().filter(|e| e.kind == kind).count()
    }

    /// Loads the index from `path`; missing or broken gives an empty one.
    pub fn load(path: &Path) -> Library {
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec(self).map_err(io::Error::other)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_and_search() {
        let root = std::env::temp_dir().join(format!("freebv-lib-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let files = [
            "apple/820-00165/820-00165_MLB.brd",
            "apple/820-00165/820-00165 schematic.pdf",
            "apple/820-01700/J152 820-01700.bvr",
            "lenovo/T480/NM-B501.tvw",
            "lenovo/T480/NM-B501_r1.0.pdf",
            "lenovo/T480/readme.txt",
            ".hidden/secret.brd",
        ];
        for f in files {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, b"x").unwrap();
        }
        let res = scan(
            &[root.clone(), root.join("missing")],
            &["brd", "bvr", "tvw"],
            &|| false,
        );
        assert_eq!(res.entries.len(), 5, "{:?}", res.entries);
        assert_eq!(res.errors.len(), 1);
        let lib = Library {
            roots: vec![root.clone()],
            entries: res.entries,
            ..Default::default()
        };
        assert_eq!(lib.count(EntryKind::Board), 3);
        assert_eq!(lib.count(EntryKind::Schematic), 2);

        let names =
            |q: &str| -> Vec<String> { lib.search(q, 50).iter().map(|e| e.file_name()).collect() };
        assert_eq!(names("00165").len(), 2);
        assert_eq!(names("820-00165 mlb"), ["820-00165_MLB.brd"]);
        assert_eq!(names("82000165 sch"), ["820-00165 schematic.pdf"]);
        // Folder names count too, after file-name matches.
        assert_eq!(names("t480 pdf"), ["NM-B501_r1.0.pdf"]);
        assert!(names("nothing").is_empty());
        assert!(names("  ").is_empty());

        let sch = lib.schematics_for(&root.join("lenovo/T480/NM-B501.tvw"));
        assert_eq!(sch.len(), 1);

        let idx = root.join("data/library.json");
        lib.save(&idx).unwrap();
        assert_eq!(Library::load(&idx), lib);
        assert_eq!(Library::load(&root.join("nope.json")), Library::default());
        let _ = fs::remove_dir_all(&root);
    }
}
