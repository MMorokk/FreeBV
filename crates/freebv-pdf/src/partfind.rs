//! Part Find: search a folder of schematics for places where several
//! strings appear close together, such as a capacitor's `1uF`, `16V` and
//! `0201` printed next to its symbol.
//!
//! The first term anchors each match; every other term must have a match
//! whose centre lies within the radius of the anchor's centre.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use crate::geom::PRect;
use crate::search::{match_token, MatchMode};
use crate::text::{split_tokens, PageText};

#[derive(Debug, Clone, PartialEq)]
pub struct PartFindQuery {
    pub terms: Vec<String>,
    /// Points (1/72 inch) from the anchor's centre.
    pub radius: f32,
    pub mode: MatchMode,
    pub case_sensitive: bool,
}

/// A cluster of matches on one page.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    pub rect: PRect,
    /// The token that matched each term, in term order.
    pub texts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartFindHit {
    pub path: PathBuf,
    pub page: usize,
    pub cluster: Cluster,
}

fn fold(s: &str, cs: bool) -> String {
    if cs {
        s.to_string()
    } else {
        s.to_uppercase()
    }
}

/// Every token on the page matching `term`, with its box.
fn matches(page: &PageText, term: &str, q: &PartFindQuery) -> Vec<(PRect, String)> {
    let t = fold(term.trim(), q.case_sensitive);
    let mut out = Vec::new();
    if t.is_empty() {
        return out;
    }
    for w in &page.words {
        let text = fold(&w.text, q.case_sensitive);
        if text.chars().count() != w.text.chars().count() {
            continue;
        }
        for tok in split_tokens(&text) {
            if match_token(tok.text, &t, q.mode, false).is_some() {
                let orig: String = w
                    .text
                    .chars()
                    .skip(tok.start)
                    .take(tok.end - tok.start)
                    .collect();
                out.push((w.span_rect(tok.start, tok.end), orig));
            }
        }
    }
    out
}

/// Clusters on one page.
pub fn find_clusters(page: &PageText, q: &PartFindQuery) -> Vec<Cluster> {
    let terms: Vec<&String> = q.terms.iter().filter(|t| !t.trim().is_empty()).collect();
    let Some((first, rest)) = terms.split_first() else {
        return Vec::new();
    };
    let anchors = matches(page, first, q);
    if anchors.is_empty() {
        return Vec::new();
    }
    let others: Vec<Vec<(PRect, String)>> = rest.iter().map(|t| matches(page, t, q)).collect();
    if others.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let mut out = Vec::new();
    'anchor: for (ar, at) in anchors {
        let (ax, ay) = ar.center();
        let mut rect = ar;
        let mut texts = vec![at];
        for cands in &others {
            let best = cands
                .iter()
                .map(|(r, t)| {
                    let (x, y) = r.center();
                    (r, t, ((x - ax).powi(2) + (y - ay).powi(2)).sqrt())
                })
                .filter(|(_, _, d)| *d <= q.radius)
                .min_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
            match best {
                Some((r, t, _)) => {
                    rect = rect.union(r);
                    texts.push(t.clone());
                }
                None => continue 'anchor,
            }
        }
        out.push(Cluster { rect, texts });
    }
    out
}

/// PDF files under `root`, `depth` folders deep (0 = only `root`), sorted.
pub fn collect_pdfs(root: &Path, depth: usize, cancel: &AtomicBool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, d)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if d < depth {
                    stack.push((p, d + 1));
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[derive(Debug)]
pub enum PartFindEvent {
    /// Files done, of total, and the file being read.
    Progress {
        done: usize,
        total: usize,
        current: PathBuf,
    },
    Hit(PartFindHit),
    /// A file that could not be read, with the reason.
    Skipped(PathBuf, String),
    Finished {
        cancelled: bool,
    },
}

/// A running Part Find. Dropping it does not stop the search; call
/// [`PartFind::stop`].
pub struct PartFind {
    cancel: Arc<AtomicBool>,
    rx: Receiver<PartFindEvent>,
}

impl PartFind {
    pub fn start(
        root: PathBuf,
        depth: usize,
        query: PartFindQuery,
        wake: impl Fn() + Send + 'static,
    ) -> PartFind {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let c = cancel.clone();
        std::thread::Builder::new()
            .name("freebv-partfind".into())
            .spawn(move || {
                let send = |e| {
                    let _ = tx.send(e);
                    wake();
                };
                let files = collect_pdfs(&root, depth, &c);
                let total = files.len();
                for (i, f) in files.into_iter().enumerate() {
                    if c.load(Ordering::Relaxed) {
                        break;
                    }
                    send(PartFindEvent::Progress {
                        done: i,
                        total,
                        current: f.clone(),
                    });
                    match crate::doc::Document::open(&f) {
                        Ok(doc) => {
                            for p in 0..doc.pages.len() {
                                if c.load(Ordering::Relaxed) {
                                    break;
                                }
                                let Ok(text) = doc.page_text(p) else { continue };
                                for cluster in find_clusters(&text, &query) {
                                    send(PartFindEvent::Hit(PartFindHit {
                                        path: f.clone(),
                                        page: p,
                                        cluster,
                                    }));
                                }
                            }
                        }
                        Err(e) => send(PartFindEvent::Skipped(f.clone(), e.to_string())),
                    }
                }
                send(PartFindEvent::Finished {
                    cancelled: c.load(Ordering::Relaxed),
                });
            })
            .expect("spawn part find thread");
        PartFind { cancel, rx }
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn poll(&self) -> Vec<PartFindEvent> {
        self.rx.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::tests::line;

    fn q(terms: &[&str], radius: f32) -> PartFindQuery {
        PartFindQuery {
            terms: terms.iter().map(|s| s.to_string()).collect(),
            radius,
            mode: MatchMode::Whole,
            case_sensitive: false,
        }
    }

    #[test]
    fn clusters_need_every_term_nearby() {
        let mut chars = line("C12 1uF", 10.0, 10.0);
        chars.extend(line("16V 0201", 10.0, 22.0));
        chars.extend(line("C40 1uF 6V3 0402", 300.0, 300.0));
        let page = PageText::from_chars(chars);
        let found = find_clusters(&page, &q(&["1uf", "16V", "0201"], 40.0));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].texts, ["1uF", "16V", "0201"]);
        assert!(found[0].rect.y1 > 22.0);
        // Radius too small for the second line.
        assert!(find_clusters(&page, &q(&["1uF", "0201"], 5.0)).is_empty());
        // One term matches twice.
        assert_eq!(find_clusters(&page, &q(&["1uF"], 5.0)).len(), 2);
        assert!(find_clusters(&page, &q(&["", " "], 5.0)).is_empty());
    }

    #[test]
    fn collects_pdfs_to_depth() {
        let dir = std::env::temp_dir().join(format!("freebv-pf-{}", std::process::id()));
        let deep = dir.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        for p in [
            dir.join("x.PDF"),
            dir.join("a/y.pdf"),
            deep.join("z.pdf"),
            dir.join("n.txt"),
        ] {
            std::fs::write(p, b"").unwrap();
        }
        let none = AtomicBool::new(false);
        assert_eq!(collect_pdfs(&dir, 0, &none).len(), 1);
        assert_eq!(collect_pdfs(&dir, 1, &none).len(), 2);
        assert_eq!(collect_pdfs(&dir, 5, &none).len(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
