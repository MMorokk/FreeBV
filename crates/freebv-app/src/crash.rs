//! Crash reports: a panic writes a text file with the message, where it
//! happened and a backtrace into `crashes/` in the data folder. The next
//! start finds it and offers to show it.

use std::fs;
use std::path::{Path, PathBuf};

/// Marks the newest report the user has not seen yet; holds its path.
const NEW_MARK: &str = "NEW";

pub fn dir(data: &Path) -> PathBuf {
    data.join("crashes")
}

/// Installs the panic hook. The default hook still runs, so the message
/// also reaches the terminal.
pub fn install(data: PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let report = report(&info.to_string(), &bt.to_string(), freebv_store::now());
        let _ = write(&dir(&data), &report, freebv_store::now());
        default(info);
    }));
}

/// The report's text.
pub fn report(message: &str, backtrace: &str, secs: u64) -> String {
    format!(
        "FreeBV {} crashed\n\
         Time: {} (Unix {secs})\n\
         System: {} {}\n\
         Thread: {}\n\n\
         {message}\n\n\
         Backtrace:\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        crate::jobs_ui::date(secs),
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::thread::current().name().unwrap_or("unnamed"),
    )
}

/// Saves `report` as `crash-<secs>.txt` and marks it as new.
pub fn write(dir: &Path, report: &str, secs: u64) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("crash-{secs}.txt"));
    fs::write(&path, report)?;
    fs::write(dir.join(NEW_MARK), path.to_string_lossy().as_bytes())?;
    Ok(path)
}

/// The report from the last run, if there is an unseen one. Clears the mark,
/// so it is shown once.
pub fn take_new(dir: &Path) -> Option<PathBuf> {
    let mark = dir.join(NEW_MARK);
    let text = fs::read_to_string(&mark).ok()?;
    let _ = fs::remove_file(&mark);
    let path = PathBuf::from(text.trim());
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_then_found_once() {
        let d = std::env::temp_dir().join(format!("freebv-crash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        assert_eq!(take_new(&d), None);
        let r = report(
            "panicked at src/app.rs:1:1:\nboom",
            "0: main",
            1_796_083_200,
        );
        assert!(r.contains("2026-12-01"), "{r}");
        assert!(r.contains("boom"));
        let p = write(&d, &r, 1_796_083_200).unwrap();
        assert_eq!(take_new(&d), Some(p.clone()));
        assert_eq!(take_new(&d), None);
        assert!(p.is_file());
        let _ = fs::remove_dir_all(&d);
    }
}
