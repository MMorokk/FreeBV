//! Diagnostic and repair guides: step-by-step checks written as plain text
//! files, so anyone can write and share one.
//!
//! ```text
//! # No power, 820-00165
//! boards: 820-00165, J680
//! A short introduction.
//!
//! ## Check the 5V rail
//! Measure PPBUS_G3H to ground. It should read about 12.5 V.
//! net: PPBUS_G3H
//! link: https://example.com/ppbus-explained
//!
//! ## Check the charger chip
//! part: U7000
//! pin: U7000.3
//! ```
//!
//! `# ` starts the guide, `## ` each step. `boards:` lists words that
//! match board file names (an empty list fits every board). In a step,
//! `net:`, `part:` and `pin:` (part, dot, pin) name what to show on the
//! board and `link:` adds a web link. Every other line is text.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Target;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Guide {
    pub title: String,
    /// Words that match board file names; empty fits every board.
    pub boards: Vec<String>,
    pub intro: String,
    pub steps: Vec<Step>,
    /// The file it came from.
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Step {
    pub title: String,
    pub text: String,
    pub targets: Vec<Target>,
    pub links: Vec<String>,
}

fn push_line(text: &mut String, line: &str) {
    if text.is_empty() && line.trim().is_empty() {
        return;
    }
    text.push_str(line);
    text.push('\n');
}

impl Guide {
    /// Parses a guide. Returns `None` when there is no `# ` title.
    pub fn parse(src: &str) -> Option<Guide> {
        let mut g = Guide::default();
        let mut started = false;
        for raw in src.lines() {
            let line = raw.trim_end();
            if let Some(t) = line.strip_prefix("## ") {
                g.steps.push(Step {
                    title: t.trim().to_string(),
                    ..Step::default()
                });
                continue;
            }
            if let Some(t) = line.strip_prefix("# ") {
                if !started {
                    g.title = t.trim().to_string();
                    started = true;
                    continue;
                }
            }
            if !started {
                continue;
            }
            let field = line
                .split_once(':')
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim()));
            match (g.steps.last_mut(), field) {
                (None, Some((k, v))) if k == "boards" || k == "board" => {
                    g.boards.extend(
                        v.split(',')
                            .map(|w| w.trim().to_lowercase())
                            .filter(|w| !w.is_empty()),
                    );
                }
                (Some(s), Some((k, v))) if k == "net" && !v.is_empty() => {
                    s.targets.push(Target::net(v));
                }
                (Some(s), Some((k, v))) if k == "part" && !v.is_empty() => {
                    s.targets.push(Target::part(v));
                }
                (Some(s), Some((k, v))) if k == "pin" => {
                    if let Some((part, pin)) = v.rsplit_once('.') {
                        s.targets.push(Target::pin(part.trim(), pin.trim()));
                    }
                }
                (Some(s), Some((k, v))) if k == "link" && !v.is_empty() => {
                    s.links.push(v.to_string());
                }
                (Some(s), _) => push_line(&mut s.text, line),
                (None, _) => push_line(&mut g.intro, line),
            }
        }
        if !started {
            return None;
        }
        g.intro = g.intro.trim_end().to_string();
        for s in &mut g.steps {
            s.text = s.text.trim_end().to_string();
        }
        Some(g)
    }

    /// True when the guide fits a board file named `file_name`.
    pub fn fits(&self, file_name: &str) -> bool {
        let name = file_name.to_lowercase();
        let squashed: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
        self.boards.is_empty()
            || self.boards.iter().any(|w| {
                let ws: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
                name.contains(w.as_str()) || (!ws.is_empty() && squashed.contains(&ws))
            })
    }
}

/// Every guide (`.txt` or `.md`) in `dir`, sorted by title. Files that
/// are not guides are skipped.
pub fn load_dir(dir: &Path) -> Vec<Guide> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Guide> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("md"))
        })
        .filter_map(|p| {
            let src = fs::read_to_string(&p).ok()?;
            let mut g = Guide::parse(&src)?;
            g.path = p;
            Some(g)
        })
        .collect();
    out.sort_by_key(|g| g.title.to_lowercase());
    out
}

/// A starter guide written into an empty guides folder, to show the format.
pub const EXAMPLE: &str = "# Example: no power
boards:
A guide is a text file in this folder. Each step can point at a net,
part or pin, which FreeBV selects when you reach the step.
Use [ and ] to move between steps.

## Find the input power
Look for the connector or fuse where power comes in and measure it.
link: https://en.wikipedia.org/wiki/Fuse_(electrical)

## Check for a short
Measure the main rail to ground in diode mode. A reading near 0 means
a short.

## Note what you found
Record the reading with R (when a meter is linked) or add a note.
";

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "Ignored before the title.
# No power, 820-00165
boards: 820-00165, J680
Start with the charger.

## Check PPBUS
Measure it.
It should read 12.5 V.
net: PPBUS_G3H
link: https://example.com/a

## Check the charger
part: U7000
pin: U7000.3
pin: nonsense
";

    #[test]
    fn parses_steps_and_targets() {
        let g = Guide::parse(SRC).unwrap();
        assert_eq!(g.title, "No power, 820-00165");
        assert_eq!(g.boards, ["820-00165", "j680"]);
        assert_eq!(g.intro, "Start with the charger.");
        assert_eq!(g.steps.len(), 2);
        assert_eq!(g.steps[0].text, "Measure it.\nIt should read 12.5 V.");
        assert_eq!(g.steps[0].targets, [Target::net("PPBUS_G3H")]);
        assert_eq!(g.steps[0].links, ["https://example.com/a"]);
        assert_eq!(
            g.steps[1].targets,
            [Target::part("U7000"), Target::pin("U7000", "3")]
        );
        assert!(Guide::parse("no title here").is_none());
        assert_eq!(Guide::parse(EXAMPLE).unwrap().steps.len(), 3);
    }

    #[test]
    fn fits_boards() {
        let g = Guide::parse(SRC).unwrap();
        assert!(g.fits("820-00165_MLB.brd"));
        assert!(g.fits("82000165.bvr"));
        assert!(g.fits("J680 board.brd"));
        assert!(!g.fits("820-01700.brd"));
        assert!(Guide::parse("# Any").unwrap().fits("whatever.brd"));
    }

    #[test]
    fn loads_a_folder() {
        let d = std::env::temp_dir().join(format!("freebv-guides-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("b.md"), SRC).unwrap();
        fs::write(d.join("a.txt"), EXAMPLE).unwrap();
        fs::write(d.join("notes.txt"), "not a guide").unwrap();
        fs::write(d.join("c.pdf"), "# Not read").unwrap();
        let all = load_dir(&d);
        let titles: Vec<&str> = all.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Example: no power", "No power, 820-00165"]);
        assert_eq!(all[1].path, d.join("b.md"));
        let _ = fs::remove_dir_all(&d);
    }
}
