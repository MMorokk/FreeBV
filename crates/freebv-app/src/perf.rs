//! Frame-time log for finding stutters in the real app: set
//! `FREEBV_PERF_LOG=1` and FreeBV prints, once a second while it draws,
//! how many frames it drew and how long the slowest took.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();

/// Notes when the process started; call first thing in `main`.
pub fn start() {
    START.get_or_init(Instant::now);
}

/// With `FREEBV_PERF_LOG` set, prints how long after start `what` happened.
pub fn mark(what: &str) {
    if std::env::var_os("FREEBV_PERF_LOG").is_some() {
        let t = START.get_or_init(Instant::now).elapsed();
        eprintln!("perf: {what} at {t:.2?}");
    }
}

pub struct PerfLog {
    since: Instant,
    last: Option<Instant>,
    frames: u32,
    ui_total: Duration,
    ui_max: Duration,
    gap_max: Duration,
    cpu_max: f32,
    first_done: bool,
}

impl PerfLog {
    /// A log when `FREEBV_PERF_LOG` is set.
    pub fn from_env() -> Option<PerfLog> {
        std::env::var_os("FREEBV_PERF_LOG").map(|_| PerfLog {
            since: Instant::now(),
            last: None,
            frames: 0,
            ui_total: Duration::ZERO,
            ui_max: Duration::ZERO,
            gap_max: Duration::ZERO,
            cpu_max: 0.0,
            first_done: false,
        })
    }

    /// Records one frame: `ui` is this frame's UI time, `cpu` eframe's
    /// figure for the whole previous frame (UI, tessellation, painting).
    pub fn frame(&mut self, ui: Duration, cpu: Option<f32>) {
        let now = Instant::now();
        if self.last.is_none() && self.frames == 0 && !self.first_done {
            self.first_done = true;
            mark("first frame drawn");
        }
        if let Some(l) = self.last {
            let gap = now - l;
            // A long gap is idle time, not a slow frame.
            if gap < Duration::from_millis(250) {
                self.gap_max = self.gap_max.max(gap);
            }
        }
        self.last = Some(now);
        self.frames += 1;
        self.ui_total += ui;
        self.ui_max = self.ui_max.max(ui);
        self.cpu_max = self.cpu_max.max(cpu.unwrap_or(0.0));
        if now - self.since >= Duration::from_secs(1) {
            eprintln!(
                "perf: {} frames  ui avg {:.2?} max {:.2?}  frame cpu max {:.2}ms  longest gap {:.2?}",
                self.frames,
                self.ui_total / self.frames,
                self.ui_max,
                self.cpu_max * 1000.0,
                self.gap_max,
            );
            *self = PerfLog {
                since: now,
                last: Some(now),
                first_done: true,
                ..PerfLog::from_env().expect("still set")
            };
        }
    }
}
