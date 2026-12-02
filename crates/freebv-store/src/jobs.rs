//! Repair jobs: one record per board on the bench, with the technician,
//! the customer's complaint, a status and running notes. Kept in
//! `jobs.json` in the store folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::now;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    #[default]
    Open,
    Waiting,
    Fixed,
    #[serde(rename = "not-fixed")]
    NotFixed,
}

impl JobStatus {
    pub const ALL: [JobStatus; 4] = [
        JobStatus::Open,
        JobStatus::Waiting,
        JobStatus::Fixed,
        JobStatus::NotFixed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            JobStatus::Open => "Open",
            JobStatus::Waiting => "Waiting for parts",
            JobStatus::Fixed => "Fixed",
            JobStatus::NotFixed => "Not fixed",
        }
    }

    pub fn is_closed(self) -> bool {
        matches!(self, JobStatus::Fixed | JobStatus::NotFixed)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: u64,
    /// Short name, e.g. a ticket number or "MacBook A2338, no power".
    pub title: String,
    pub board: Option<PathBuf>,
    pub technician: String,
    pub email: String,
    /// What the customer reported.
    pub complaint: String,
    pub notes: String,
    pub status: JobStatus,
    pub created: u64,
    pub updated: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Jobs {
    pub jobs: Vec<Job>,
    next_id: u64,
}

impl Jobs {
    /// Adds a job and returns its id.
    pub fn add(&mut self, title: &str, board: Option<&Path>, technician: &str, email: &str) -> u64 {
        self.next_id = self
            .next_id
            .max(self.jobs.iter().map(|j| j.id).max().unwrap_or(0))
            + 1;
        let t = now();
        self.jobs.push(Job {
            id: self.next_id,
            title: title.trim().to_string(),
            board: board.map(Path::to_path_buf),
            technician: technician.to_string(),
            email: email.to_string(),
            created: t,
            updated: t,
            ..Job::default()
        });
        self.next_id
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.jobs.retain(|j| j.id != id);
    }

    /// Jobs for a board file, newest first.
    pub fn for_board(&self, board: &Path) -> Vec<&Job> {
        let mut v: Vec<&Job> = self
            .jobs
            .iter()
            .filter(|j| j.board.as_deref() == Some(board))
            .collect();
        v.sort_by_key(|j| std::cmp::Reverse(j.created));
        v
    }

    /// Jobs matching every word of `query` in title, complaint, notes,
    /// technician or board name; open jobs first, then newest first.
    pub fn search(&self, query: &str, include_closed: bool) -> Vec<&Job> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut v: Vec<&Job> = self
            .jobs
            .iter()
            .filter(|j| include_closed || !j.status.is_closed())
            .filter(|j| {
                let hay = format!(
                    "{} {} {} {} {}",
                    j.title,
                    j.complaint,
                    j.notes,
                    j.technician,
                    j.board
                        .as_ref()
                        .and_then(|b| b.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                )
                .to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        v.sort_by(|a, b| {
            a.status
                .is_closed()
                .cmp(&b.status.is_closed())
                .then(b.created.cmp(&a.created))
        });
        v
    }

    pub fn load(path: &Path) -> Jobs {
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

    #[test]
    fn add_search_save() {
        let mut jobs = Jobs::default();
        let a = jobs.add(
            "A2338 no power",
            Some(Path::new("/b/820-02020.brd")),
            "Sam",
            "sam@example.com",
        );
        let b = jobs.add("T480 no display", None, "Sam", "");
        assert_ne!(a, b);
        jobs.get_mut(a).unwrap().complaint = "Dead after liquid spill".into();
        jobs.get_mut(b).unwrap().status = JobStatus::Fixed;

        assert_eq!(jobs.search("", false).len(), 1);
        assert_eq!(jobs.search("", true).len(), 2);
        assert_eq!(jobs.search("liquid", true)[0].id, a);
        assert_eq!(jobs.search("820-02020", true)[0].id, a);
        assert!(jobs.search("keyboard", true).is_empty());
        assert_eq!(jobs.for_board(Path::new("/b/820-02020.brd")).len(), 1);

        let dir = std::env::temp_dir().join(format!("freebv-jobs-{}", std::process::id()));
        let p = dir.join("jobs.json");
        jobs.save(&p).unwrap();
        let mut back = Jobs::load(&p);
        assert_eq!(back, jobs);
        // Ids keep counting after a reload and a delete.
        back.remove(b);
        let c = back.add("next", None, "", "");
        assert!(c > b);
        let _ = fs::remove_dir_all(&dir);
    }
}
