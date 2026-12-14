//! Guided repair runs: one record each time someone follows a guide on a
//! board, with pass, fail or skip (and the reading) for every step. Kept
//! in `guide-runs.json` in the store folder, so a run can be picked up
//! again later and its results copied into a job or a report.

use std::fs;
use std::io;
use std::path::Path;

use freebv_proto::Quantity;
use serde::{Deserialize, Serialize};

use crate::now;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Pass,
    Fail,
    Skip,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Pass => "Pass",
            Outcome::Fail => "Fail",
            Outcome::Skip => "Skipped",
        }
    }
}

/// The result of one step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    /// Step index in the guide, from 0.
    pub step: usize,
    /// The step's title when it was recorded (guides can change later).
    pub title: String,
    pub outcome: Outcome,
    /// The reading, in SI units, when one was typed or measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Reading>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub at: u64,
}

/// A reading kept with a step result. `OL` is stored as `null` value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub quantity: Quantity,
    /// `None` for open circuit (`OL`), which JSON cannot hold as a number.
    pub value: Option<f64>,
}

impl Reading {
    pub fn new(quantity: Quantity, value: f64) -> Reading {
        Reading {
            quantity,
            value: value.is_finite().then_some(value),
        }
    }

    pub fn si(&self) -> f64 {
        self.value.unwrap_or(f64::INFINITY)
    }

    pub fn text(&self) -> String {
        self.quantity.format(self.si())
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: u64,
    /// The guide's title.
    pub guide: String,
    /// The board file name the guide was followed on.
    pub board: String,
    /// The repair job this run belongs to, if any.
    pub job: Option<u64>,
    pub started: u64,
    pub updated: u64,
    /// One result per step that has one, in step order.
    pub results: Vec<StepResult>,
    pub finished: bool,
}

impl Run {
    /// Records (or replaces) the result of a step.
    pub fn record(&mut self, result: StepResult) {
        self.updated = result.at.max(self.updated);
        match self.results.iter().position(|r| r.step >= result.step) {
            Some(i) if self.results[i].step == result.step => self.results[i] = result,
            Some(i) => self.results.insert(i, result),
            None => self.results.push(result),
        }
    }

    pub fn result(&self, step: usize) -> Option<&StepResult> {
        self.results.iter().find(|r| r.step == step)
    }

    /// Passed, failed and skipped steps.
    pub fn counts(&self) -> (usize, usize, usize) {
        let n = |o| self.results.iter().filter(|r| r.outcome == o).count();
        (n(Outcome::Pass), n(Outcome::Fail), n(Outcome::Skip))
    }

    /// The first step with no result yet, out of `steps`.
    pub fn next_open(&self, steps: usize) -> Option<usize> {
        (0..steps).find(|&s| self.result(s).is_none())
    }

    /// Plain text for a job's notes or a message: one line per step.
    pub fn report(&self) -> String {
        let (p, f, s) = self.counts();
        let mut out = format!(
            "{} on {}: {p} passed, {f} failed, {s} skipped\n",
            self.guide, self.board
        );
        for r in &self.results {
            out.push_str(&format!(
                "{}. {}: {}",
                r.step + 1,
                r.title,
                r.outcome.label()
            ));
            if let Some(v) = &r.value {
                out.push_str(&format!(" ({})", v.text()));
            }
            if !r.note.is_empty() {
                out.push_str(&format!(" - {}", r.note));
            }
            out.push('\n');
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Runs {
    pub runs: Vec<Run>,
    next_id: u64,
}

impl Runs {
    /// Starts a run and returns its id.
    pub fn start(&mut self, guide: &str, board: &str, job: Option<u64>) -> u64 {
        self.next_id = self
            .next_id
            .max(self.runs.iter().map(|r| r.id).max().unwrap_or(0))
            + 1;
        let t = now();
        self.runs.push(Run {
            id: self.next_id,
            guide: guide.to_string(),
            board: board.to_string(),
            job,
            started: t,
            updated: t,
            ..Run::default()
        });
        self.next_id
    }

    pub fn get(&self, id: u64) -> Option<&Run> {
        self.runs.iter().find(|r| r.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Run> {
        self.runs.iter_mut().find(|r| r.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.runs.retain(|r| r.id != id);
    }

    /// Runs of `guide` on `board`, newest first.
    pub fn of(&self, guide: &str, board: &str) -> Vec<&Run> {
        let mut v: Vec<&Run> = (self.runs.iter())
            .filter(|r| r.guide == guide && r.board == board)
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse((r.started, r.id)));
        v
    }

    pub fn load(path: &Path) -> Runs {
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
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

    fn result(step: usize, outcome: Outcome, value: Option<Reading>) -> StepResult {
        StepResult {
            step,
            title: format!("Step {}", step + 1),
            outcome,
            value,
            note: String::new(),
            at: 10 + step as u64,
        }
    }

    #[test]
    fn records_and_reports() {
        let mut runs = Runs::default();
        let id = runs.start("No power", "820-02020.brd", Some(3));
        let run = runs.get_mut(id).unwrap();
        run.record(result(2, Outcome::Skip, None));
        run.record(result(0, Outcome::Fail, None));
        run.record(result(
            0,
            Outcome::Pass,
            Some(Reading::new(Quantity::Voltage, 12.4)),
        ));
        let mut ol = result(
            1,
            Outcome::Fail,
            Some(Reading::new(Quantity::Diode, f64::INFINITY)),
        );
        ol.note = "open".into();
        run.record(ol);
        let steps: Vec<usize> = run.results.iter().map(|r| r.step).collect();
        assert_eq!(steps, [0, 1, 2]);
        assert_eq!(run.counts(), (1, 1, 1));
        assert_eq!(run.next_open(3), None);
        assert_eq!(run.next_open(4), Some(3));
        assert_eq!(
            run.report(),
            "No power on 820-02020.brd: 1 passed, 1 failed, 1 skipped\n\
             1. Step 1: Pass (12.400 V)\n\
             2. Step 2: Fail (OL) - open\n\
             3. Step 3: Skipped\n"
        );

        let dir = std::env::temp_dir().join(format!("freebv-runs-{}", std::process::id()));
        let p = dir.join("guide-runs.json");
        runs.save(&p).unwrap();
        let mut back = Runs::load(&p);
        assert_eq!(back, runs);
        assert_eq!(
            back.get(id).unwrap().results[1].value.unwrap().si(),
            f64::INFINITY
        );
        let id2 = back.start("No power", "820-02020.brd", None);
        assert!(id2 > id);
        assert_eq!(back.of("No power", "820-02020.brd")[0].id, id2);
        assert!(back.of("No power", "other.brd").is_empty());
        back.remove(id);
        assert!(back.get(id).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
