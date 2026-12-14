//! Donor-board stock: boards kept for parts. Each donor keeps a copy of
//! its parts list (name, value, package, pin count) taken from its
//! boardview when it was added, so searching every donor for a
//! replacement part needs no file to be opened. Parts already taken off
//! are remembered. Kept in `donors.json` in the store folder.
//!
//! Parts the app flags as unsafe to swap from a donor (RF, feedback and
//! sense, switching power stage) carry a reason and are never offered as
//! matches; [`Donors::search`] lists them apart.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::now;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DonorPart {
    /// Reference designator on the donor, e.g. `C7012`.
    pub name: String,
    pub value: Option<String>,
    pub package: Option<String>,
    pub pins: usize,
    /// Why this part should not come from a donor, e.g. "on a feedback net
    /// (VFB_1V8)". `None` when nothing is known against it.
    pub risk: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Donor {
    pub id: u64,
    /// What the board is, e.g. "A2338 logic board, liquid damage".
    pub name: String,
    /// Its boardview file, when there is one.
    pub board: Option<PathBuf>,
    pub notes: String,
    pub added: u64,
    pub parts: Vec<DonorPart>,
    /// Parts already taken off this board.
    pub taken: Vec<String>,
}

impl Donor {
    pub fn is_taken(&self, part: &str) -> bool {
        self.taken.iter().any(|t| t == part)
    }

    /// Parts still on the board.
    pub fn available(&self) -> usize {
        (self.parts.iter())
            .filter(|p| !self.is_taken(&p.name))
            .count()
    }
}

/// One part found on a donor.
#[derive(Debug, Clone, PartialEq)]
pub struct Match<'a> {
    pub donor: &'a Donor,
    pub part: &'a DonorPart,
}

/// What [`Donors::search`] found: parts to offer, and parts that match but
/// the safety filter holds back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found<'a> {
    pub offered: Vec<Match<'a>>,
    pub held_back: Vec<Match<'a>>,
}

/// What to look for.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Query {
    /// Every word must appear in the part's value, package or name.
    #[default]
    Empty,
    Words(String),
    /// The same value and package (and pin count) as a part on the open
    /// board. A missing value or package on either side does not match.
    Like {
        value: Option<String>,
        package: Option<String>,
        pins: usize,
    },
}

/// Lower case, no spaces, `µ` as `u`, `Ω` as `ohm`: `10 µF` and `10uf`
/// compare equal.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            c if c.is_whitespace() => {}
            'µ' | 'μ' => out.push('u'),
            'Ω' | '\u{2126}' => out.push_str("ohm"),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn same(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            let (a, b) = (normalize(a), normalize(b));
            !a.is_empty() && a == b
        }
        _ => false,
    }
}

impl Query {
    fn matches(&self, p: &DonorPart) -> bool {
        match self {
            Query::Empty => false,
            Query::Words(q) => {
                let hay = normalize(&format!(
                    "{} {} {}",
                    p.name,
                    p.value.as_deref().unwrap_or(""),
                    p.package.as_deref().unwrap_or("")
                ));
                let mut any = false;
                for w in q.split_whitespace().map(normalize) {
                    any = true;
                    if !hay.contains(&w) {
                        return false;
                    }
                }
                any
            }
            Query::Like {
                value,
                package,
                pins,
            } => same(value, &p.value) && same(package, &p.package) && *pins == p.pins,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Donors {
    pub donors: Vec<Donor>,
    next_id: u64,
}

impl Donors {
    /// Adds a donor and returns its id.
    pub fn add(&mut self, name: &str, board: Option<&Path>, parts: Vec<DonorPart>) -> u64 {
        self.next_id = self
            .next_id
            .max(self.donors.iter().map(|d| d.id).max().unwrap_or(0))
            + 1;
        self.donors.push(Donor {
            id: self.next_id,
            name: name.trim().to_string(),
            board: board.map(Path::to_path_buf),
            added: now(),
            parts,
            ..Donor::default()
        });
        self.next_id
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Donor> {
        self.donors.iter_mut().find(|d| d.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.donors.retain(|d| d.id != id);
    }

    /// Marks a part as taken off (or back on) a donor.
    pub fn set_taken(&mut self, id: u64, part: &str, taken: bool) {
        if let Some(d) = self.get_mut(id) {
            d.taken.retain(|t| t != part);
            if taken {
                d.taken.push(part.to_string());
            }
        }
    }

    /// Parts still on a donor that match `query`, donors in the order
    /// they were added and parts by name.
    pub fn search(&self, query: &Query) -> Found<'_> {
        let mut found = Found::default();
        for donor in &self.donors {
            let mut hits: Vec<&DonorPart> = (donor.parts.iter())
                .filter(|p| !donor.is_taken(&p.name) && query.matches(p))
                .collect();
            hits.sort_by(|a, b| a.name.cmp(&b.name));
            for part in hits {
                let m = Match { donor, part };
                if part.risk.is_some() {
                    found.held_back.push(m);
                } else {
                    found.offered.push(m);
                }
            }
        }
        found
    }

    pub fn load(path: &Path) -> Donors {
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

    fn part(name: &str, value: &str, package: &str, pins: usize) -> DonorPart {
        DonorPart {
            name: name.into(),
            value: Some(value.into()).filter(|v: &String| !v.is_empty()),
            package: Some(package.into()).filter(|v: &String| !v.is_empty()),
            pins,
            risk: None,
        }
    }

    #[test]
    fn finds_parts_on_donors() {
        let mut d = Donors::default();
        let mut fb = part("R7", "10K", "0402", 2);
        fb.risk = Some("on a feedback net (VFB)".into());
        let a = d.add(
            "Dead A2338",
            Some(Path::new("/b/a.brd")),
            vec![
                part("C1", "10 µF 6.3V", "0603", 2),
                part("C2", "10uF 6.3v", "0402", 2),
                part("R1", "10K", "0402", 2),
                fb,
            ],
        );
        let b = d.add("Spare", None, vec![part("C9", "10uF 6.3V", "0603", 2)]);

        let words = |q: &str| Query::Words(q.into());
        let names = |f: &Found| -> Vec<String> {
            f.offered
                .iter()
                .map(|m| format!("{}:{}", m.donor.id, m.part.name))
                .collect()
        };
        let f = d.search(&words("10uf 0603"));
        assert_eq!(names(&f), [format!("{a}:C1"), format!("{b}:C9")]);
        let f = d.search(&words("10k"));
        assert_eq!(names(&f), [format!("{a}:R1")]);
        assert_eq!(f.held_back.len(), 1);
        assert_eq!(f.held_back[0].part.name, "R7");
        assert!(d.search(&words("  ")).offered.is_empty());
        assert!(d.search(&Query::Empty).offered.is_empty());

        let like = Query::Like {
            value: Some("10uF 6.3V".into()),
            package: Some("0603".into()),
            pins: 2,
        };
        assert_eq!(
            names(&d.search(&like)),
            [format!("{a}:C1"), format!("{b}:C9")]
        );
        let no_value = Query::Like {
            value: None,
            package: Some("0603".into()),
            pins: 2,
        };
        assert!(d.search(&no_value).offered.is_empty(), "no guessing");

        d.set_taken(a, "C1", true);
        assert_eq!(names(&d.search(&like)), [format!("{b}:C9")]);
        assert_eq!(d.donors[0].available(), 3);
        d.set_taken(a, "C1", false);
        assert_eq!(d.donors[0].available(), 4);

        let dir = std::env::temp_dir().join(format!("freebv-donors-{}", std::process::id()));
        let p = dir.join("donors.json");
        d.save(&p).unwrap();
        let mut back = Donors::load(&p);
        assert_eq!(back, d);
        back.remove(a);
        assert!(back.add("next", None, vec![]) > b);
        let _ = fs::remove_dir_all(&dir);
    }
}
