//! Reading the store's JSON files without losing one that can't be read.
//!
//! A file that is damaged, or written by a newer version, is moved aside
//! before the app starts with an empty one; otherwise the next save would
//! replace it and everything in it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;

static SET_ASIDE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Files moved aside since the last call, under their new names, so the
/// app can tell the user.
pub fn take_set_aside() -> Vec<PathBuf> {
    std::mem::take(&mut *SET_ASIDE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Reads and parses a file. `None` when it does not exist, or when it
/// can't be read or parsed; then it is moved aside.
pub fn read_with<T>(path: &Path, parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    match fs::read(path) {
        Ok(bytes) => {
            if let Some(v) = parse(&bytes) {
                return Some(v);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => {}
    }
    set_aside(path);
    None
}

/// [`read_with`] for a plain JSON file.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    read_with(path, |b| serde_json::from_slice(b).ok())
}

/// Renames `jobs.json` to `jobs.json.unreadable`, or `.unreadable-2` and
/// so on when that name is taken.
fn set_aside(path: &Path) {
    let to = (1..1000)
        .map(|n| {
            let mut name = path.as_os_str().to_owned();
            name.push(".unreadable");
            if n > 1 {
                name.push(format!("-{n}"));
            }
            PathBuf::from(name)
        })
        .find(|p| !p.exists());
    let Some(to) = to else { return };
    if fs::rename(path, &to).is_ok() {
        SET_ASIDE.lock().unwrap_or_else(|e| e.into_inner()).push(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::donors::Donors;
    use crate::jobs::Jobs;
    use crate::runs::Runs;

    #[test]
    fn unreadable_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("freebv-aside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("jobs.json");
        assert!(Jobs::load(&p).jobs.is_empty());
        assert!(!dir.join("jobs.json.unreadable").exists(), "nothing there");

        for (n, broken) in ["{\"jobs\": [", "not json"].iter().enumerate() {
            fs::write(&p, broken).unwrap();
            let mut jobs = Jobs::load(&p);
            jobs.add("New", None, "", "");
            jobs.save(&p).unwrap();
            let kept = match n {
                0 => dir.join("jobs.json.unreadable"),
                _ => dir.join("jobs.json.unreadable-2"),
            };
            assert_eq!(fs::read_to_string(&kept).unwrap(), *broken);
            assert!(take_set_aside().contains(&kept));
            assert_eq!(Jobs::load(&p).jobs.len(), 1);
        }

        for name in ["donors.json", "guide-runs.json"] {
            let p = dir.join(name);
            fs::write(&p, "[").unwrap();
            Donors::load(&p);
            Runs::load(&p);
            assert!(dir.join(format!("{name}.unreadable")).exists(), "{name}");
        }

        // A board's notes.
        let board = dir.join("a.brd");
        fs::write(&board, "board").unwrap();
        let store = crate::Store::at(dir.join("store"));
        let mut st = store.load(&board);
        st.add_note(crate::Target::Board, "Keep me");
        store.save(&board, &st).unwrap();
        let file = store.state_path_for(&st.records.board.unwrap());
        fs::write(&file, "{\"version\": 2, \"notes\": 7}").unwrap();
        assert_eq!(store.load(&board).live_notes().count(), 0);
        let mut kept = file.into_os_string();
        kept.push(".unreadable");
        assert!(PathBuf::from(kept).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
