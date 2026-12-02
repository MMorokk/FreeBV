//! Multimeter link: FreeBV polls a text file that a meter-logging program
//! keeps writing (by default `mmdata.txt`), reads the newest reading from
//! its last line, and averages the last few readings. A reading counts as
//! stable once the recent samples agree, so it can be recorded on the
//! selected net with one key.
//!
//! Any program that writes lines such as `0.452`, `452 mV`, `3.31 V`,
//! `1.2 kΩ` or `OL` works; see [`freebv_store::parse_reading`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use freebv_store::{parse_reading, Quantity};

/// How often the file is checked, in seconds.
const POLL_SECONDS: f64 = 0.2;
/// A reading older than this is stale (the meter stopped writing).
const STALE_SECONDS: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub value: f64,
    pub unit: Option<Quantity>,
    /// App time (seconds) when it was read.
    pub at: f64,
}

/// The averaged reading shown to the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Live {
    pub value: f64,
    pub unit: Option<Quantity>,
    pub stable: bool,
    pub stale: bool,
}

#[derive(Debug, Default)]
pub struct Meter {
    path: Option<PathBuf>,
    last_poll: f64,
    last_seen: Option<(SystemTime, u64, String)>,
    samples: VecDeque<Sample>,
    pub error: Option<String>,
    /// App time of the last recorded reading, for the flash.
    pub flash_at: Option<f64>,
}

impl Meter {
    /// Polls `path` when it is time. Returns true when a new sample came in.
    pub fn poll(&mut self, path: &Path, now: f64, window: usize) -> bool {
        if self.path.as_deref() != Some(path) {
            self.path = Some(path.to_path_buf());
            self.samples.clear();
            self.last_seen = None;
            self.error = None;
        }
        if now - self.last_poll < POLL_SECONDS {
            return false;
        }
        self.last_poll = now;
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) => {
                self.error = Some(format!("{}: {e}", path.display()));
                return false;
            }
        };
        let stamp = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let len = meta.len();
        let text = match read_tail(path) {
            Ok(t) => t,
            Err(e) => {
                self.error = Some(format!("{}: {e}", path.display()));
                return false;
            }
        };
        let line = last_line(&text).to_string();
        // A logger that rewrites the same value still counts as a new
        // sample when the file was touched.
        if self.last_seen.as_ref() == Some(&(stamp, len, line.clone())) {
            return false;
        }
        self.last_seen = Some((stamp, len, line.clone()));
        let Some((value, unit)) = parse_reading(&line) else {
            self.error = if line.is_empty() {
                None
            } else {
                Some(format!("Not a reading: {line}"))
            };
            return false;
        };
        self.error = None;
        // A change of unit (the meter's dial moved) starts a new average.
        if self.samples.back().is_some_and(|s| s.unit != unit) {
            self.samples.clear();
        }
        self.samples.push_back(Sample {
            value,
            unit,
            at: now,
        });
        while self.samples.len() > window.max(1) {
            self.samples.pop_front();
        }
        true
    }

    /// The average of the recent samples, if any.
    pub fn live(&self, now: f64, window: usize) -> Option<Live> {
        let last = self.samples.back()?;
        let stale = now - last.at > STALE_SECONDS;
        if last.value.is_infinite() {
            let all_open = self.samples.iter().all(|s| s.value.is_infinite());
            return Some(Live {
                value: f64::INFINITY,
                unit: last.unit,
                stable: all_open && self.samples.len() >= window.clamp(1, 3),
                stale,
            });
        }
        let vals: Vec<f64> = self
            .samples
            .iter()
            .filter(|s| s.value.is_finite())
            .map(|s| s.value)
            .collect();
        let avg = vals.iter().sum::<f64>() / vals.len() as f64;
        let (lo, hi) = vals
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        // Stable: a full window that agrees within 1 % (or 2 mV / 2 mΩ
        // near zero).
        let stable = vals.len() == self.samples.len()
            && vals.len() >= window.max(1)
            && hi - lo <= (avg.abs() * 0.01).max(0.002);
        Some(Live {
            value: avg,
            unit: last.unit,
            stable,
            stale,
        })
    }
}

/// The last 4 KiB of a file: logs can grow without bound.
fn read_tail(path: &Path) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    if len > 4096 {
        f.seek(SeekFrom::Start(len - 4096))?;
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn last_line(text: &str) -> &str {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn averages_and_settles() {
        let dir = std::env::temp_dir().join(format!("freebv-meter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("mmdata.txt");
        let mut m = Meter::default();
        let mut t = 0.0;
        let mut write = |text: &str, m: &mut Meter| {
            std::fs::write(&file, text).unwrap();
            t += 0.25;
            m.poll(&file, t, 4);
            t
        };
        write("0.300\n", &mut m);
        write("0.300\n0.452 V\n", &mut m);
        let now = write("0.453 V\n", &mut m);
        let live = m.live(now, 4).unwrap();
        assert!(!live.stable, "only two volt samples");
        assert_eq!(live.unit, Some(Quantity::Voltage));
        write("0.452 V\n", &mut m);
        let now = write("0.451 V\n\n", &mut m);
        let live = m.live(now, 4).unwrap();
        assert!(live.stable);
        assert!((live.value - 0.452).abs() < 1e-3);
        assert!(m.live(now + 10.0, 4).unwrap().stale);

        let now = write("2.000 V", &mut m);
        assert!(!m.live(now, 4).unwrap().stable);

        // Each write differs in length: a file's modified time can be too
        // coarse to tell quick rewrites apart (Windows).
        write("OL", &mut m);
        write("OL\n", &mut m);
        let now = write("OL\n\n", &mut m);
        let live = m.live(now, 4).unwrap();
        assert!(live.value.is_infinite() && live.stable);

        write("hello", &mut m);
        assert!(m.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
