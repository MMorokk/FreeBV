//! Paths as the user should see them: normalised when stored, with the
//! home folder written `~` when shown.

use std::path::{Component, Path, PathBuf};

/// `path` without `.` and `..` parts or symlinks: the real path when the
/// file exists, else the path cleaned up as text.
pub fn normalise(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(p) => strip_verbatim(p),
        Err(_) => lexical(path),
    }
}

/// Windows writes canonical paths as `\\?\C:\...`; the plain form reads
/// better and works everywhere. UNC shares keep their prefix.
fn strip_verbatim(p: PathBuf) -> PathBuf {
    if cfg!(windows) {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if !rest.starts_with("UNC\\") {
                return PathBuf::from(rest);
            }
        }
    }
    p
}

/// Drops `.` parts and folds `..` into the part before it, without
/// looking at the disk. A `..` past the root (or at the start of a
/// relative path) is kept.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out: Vec<Component<'_>> = Vec::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => match out.last() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => out.push(c),
            },
            c => out.push(c),
        }
    }
    if out.is_empty() {
        return PathBuf::from(".");
    }
    out.iter().collect()
}

/// The user's home folder, if the environment says.
pub fn home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// `path` for display, with `home` written `~`.
pub fn display_with_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(rest) = home.and_then(|h| path.strip_prefix(h).ok()) {
        let sep = std::path::MAIN_SEPARATOR;
        return if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~{sep}{}", rest.display())
        };
    }
    path.display().to_string()
}

/// `path` for display, with the user's home folder written `~`.
pub fn display(path: &Path) -> String {
    display_with_home(path, home().as_deref())
}

/// The menu item that opens a file's folder, as the platform names it.
pub fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Folder"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_cleanup() {
        let p = Path::new("/home/x/Projects/FreeBV/crates/freebv-app/../../tests/fixtures/gencad");
        assert_eq!(
            lexical(p),
            PathBuf::from("/home/x/Projects/FreeBV/tests/fixtures/gencad")
        );
        assert_eq!(lexical(Path::new("/a/./b/../c")), PathBuf::from("/a/c"));
        assert_eq!(lexical(Path::new("/../a")), PathBuf::from("/a"));
        assert_eq!(lexical(Path::new("../a/b/..")), PathBuf::from("../a"));
        assert_eq!(lexical(Path::new("a/..")), PathBuf::from("."));
    }

    #[test]
    fn normalise_uses_the_disk_when_it_can() {
        let dir = std::env::temp_dir().join(format!("freebv-paths-{}", std::process::id()));
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let file = dir.join("board.brd");
        std::fs::write(&file, b"x").unwrap();
        let roundabout = sub.join("..").join(".").join("board.brd");
        assert_eq!(normalise(&roundabout), normalise(&file));
        assert!(!normalise(&roundabout).to_string_lossy().contains(".."));
        // A missing file is cleaned up as text.
        let gone = sub.join("..").join("gone.brd");
        assert_eq!(normalise(&gone), lexical(&dir.join("gone.brd")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn home_is_a_tilde() {
        let home = Path::new("/home/x");
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            display_with_home(Path::new("/home/x/boards/a.brd"), Some(home)),
            format!("~{sep}{}", Path::new("boards/a.brd").display())
        );
        assert_eq!(display_with_home(home, Some(home)), "~");
        // Only whole folder names match.
        assert_eq!(
            display_with_home(Path::new("/home/xy/a.brd"), Some(home)),
            "/home/xy/a.brd"
        );
        assert_eq!(
            display_with_home(Path::new("/srv/a.brd"), None),
            "/srv/a.brd"
        );
    }
}
