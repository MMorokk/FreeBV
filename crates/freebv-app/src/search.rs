//! Part and net search, kept free of UI code so it can be tested.

use std::borrow::Cow;

use freebv_core::{Board, NetId, PartId, PinId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MatchMode {
    /// Exact, then prefix, then contains, then names that match once
    /// separators are ignored (`pp3v3s5` finds `PP3V3_S5`), then fuzzy
    /// (the letters in order, `u4vc` finds `U4_VCC`).
    #[default]
    Smart,
    Substring,
    Prefix,
    Exact,
}

impl MatchMode {
    pub const ALL: [MatchMode; 4] = [
        MatchMode::Smart,
        MatchMode::Substring,
        MatchMode::Prefix,
        MatchMode::Exact,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MatchMode::Smart => "Smart (fuzzy)",
            MatchMode::Substring => "Contains",
            MatchMode::Prefix => "Starts with",
            MatchMode::Exact => "Exact",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hit {
    Part(PartId),
    Net(NetId),
    /// A pin typed as `PART.PIN` (also `PART-PIN` or `PART PIN`).
    Pin(PinId),
}

impl Hit {
    pub fn name(self, board: &Board) -> String {
        match self {
            Hit::Part(p) => board.part(p).name.clone(),
            Hit::Net(n) => board.net(n).name.clone(),
            Hit::Pin(p) => {
                let pin = board.pin(p);
                format!("{}.{}", board.part(pin.part).name, pin.number)
            }
        }
    }
}

/// Lowercase with `_ - / . space` removed, for separator-blind matching.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '_' | '-' | '/' | '.' | ' ' | '\\'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Fuzzy score: every query character appears in order. Lower is better;
/// tight, early matches score best. `None` if it does not match.
fn fuzzy(name: &str, query: &str) -> Option<u32> {
    let mut score = 0u32;
    let mut last: Option<usize> = None;
    let mut chars = name.char_indices();
    for q in query.chars() {
        let (i, _) = chars.by_ref().find(|(_, c)| *c == q)?;
        score += match last {
            None => i as u32,
            Some(l) => (i - l - 1) as u32 * 2,
        };
        last = Some(i);
    }
    Some(score)
}

/// Rank of `name` for `query` (already lowercased). Lower is better.
fn matches(name: &str, query: &str, squashed: &str, mode: MatchMode) -> Option<u32> {
    let n = name.to_lowercase();
    if n == query {
        return Some(0);
    }
    let prefix = n.starts_with(query);
    match mode {
        MatchMode::Exact => None,
        MatchMode::Prefix => prefix.then_some(1),
        MatchMode::Substring => {
            if prefix {
                Some(1)
            } else if n.contains(query) {
                Some(2)
            } else {
                None
            }
        }
        MatchMode::Smart => {
            if prefix {
                return Some(1);
            }
            if n.contains(query) {
                return Some(2);
            }
            if squashed.is_empty() {
                return None;
            }
            let sn = squash(name);
            if sn == squashed {
                return Some(3);
            }
            if sn.contains(squashed) {
                return Some(4);
            }
            // Fuzzy matches need a few characters, or everything matches.
            if squashed.chars().count() < 3 {
                return None;
            }
            fuzzy(&sn, squashed).map(|f| 10 + f.min(10_000))
        }
    }
}

/// `U4.37`, `U4-37` or `U4 37` as a pin, when the part and pin exist.
fn pin_query(board: &Board, query: &str) -> Option<PinId> {
    let q = query.trim();
    for sep in ['.', '-', ' ', ':'] {
        let Some((part, pin)) = q.rsplit_once(sep) else {
            continue;
        };
        let (part, pin) = (part.trim(), pin.trim());
        if part.is_empty() || pin.is_empty() {
            continue;
        }
        let Some(p) = board
            .parts
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(part))
        else {
            continue;
        };
        let found = board.parts[p].pins.iter().copied().find(|&id| {
            let pn = board.pin(id);
            pn.number.eq_ignore_ascii_case(pin)
                || pn
                    .name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(pin))
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Case-insensitive search. Results come exact match first, then prefix
/// matches, then the rest, shorter names before longer ones. A query naming
/// a pin (`U4.37`) puts that pin first.
pub fn search(
    board: &Board,
    query: &str,
    mode: MatchMode,
    parts: bool,
    nets: bool,
    limit: usize,
) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let squashed = squash(&q);
    // Each hit carries its sort key (rank, length, name), the name borrowed
    // from the board: sorting thousands of hits allocates nothing.
    let mut ranked: Vec<(u32, usize, Cow<'_, str>, Hit)> = Vec::new();
    if parts {
        if let Some(pin) = pin_query(board, &q) {
            let hit = Hit::Pin(pin);
            ranked.push((0, 0, Cow::Owned(hit.name(board)), hit));
        }
        for (i, p) in board.parts.iter().enumerate() {
            if let Some(rank) = matches(&p.name, &q, &squashed, mode) {
                let hit = Hit::Part(PartId(i as u32));
                ranked.push((rank, p.name.len(), Cow::Borrowed(&p.name), hit));
            }
        }
    }
    if nets {
        for (i, n) in board.nets.iter().enumerate() {
            if let Some(rank) = matches(&n.name, &q, &squashed, mode) {
                let hit = Hit::Net(NetId(i as u32));
                ranked.push((rank, n.name.len(), Cow::Borrowed(&n.name), hit));
            }
        }
    }
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, _, _, h)| h).collect()
}

/// Edit distance between two short strings (insert, delete, substitute,
/// and swapping two neighbours counts as one edit).
fn edit_distance(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    d[0] = (0..=m).collect();
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    d[n][m]
}

/// Names close to a query that found nothing, for a "Did you mean"
/// line: a typo (`U1O`, `PP3V3_S6`) or swapped characters. Never
/// invents a name: every suggestion is a real part or net on the board.
pub fn did_you_mean(board: &Board, query: &str, parts: bool, nets: bool, limit: usize) -> Vec<Hit> {
    let q: Vec<char> = squash(query.trim()).chars().collect();
    if q.len() < 2 {
        return Vec::new();
    }
    // One edit for short names, two from 6 characters, three from 12.
    let max = 1 + q.len() / 6;
    let mut ranked: Vec<((usize, usize, usize), Hit)> = Vec::new();
    let mut consider = |name: &str, hit: Hit| {
        let n: Vec<char> = squash(name).chars().collect();
        if n.len().abs_diff(q.len()) > max {
            return;
        }
        let d = edit_distance(&q, &n);
        if d <= max {
            ranked.push(((d, n.len().abs_diff(q.len()), name.len()), hit));
        }
    };
    if parts {
        for (i, p) in board.parts.iter().enumerate() {
            consider(&p.name, Hit::Part(PartId(i as u32)));
        }
    }
    if nets {
        for (i, n) in board.nets.iter().enumerate() {
            consider(&n.name, Hit::Net(NetId(i as u32)));
        }
    }
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.name(board).cmp(&b.1.name(board)))
    });
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, h)| h).collect()
}

/// Parses a multisearch line: part names separated by spaces or commas.
/// Unknown names are returned separately.
pub fn parse_part_list(board: &Board, text: &str) -> (Vec<PartId>, Vec<String>) {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if word.is_empty() {
            continue;
        }
        let id = board.find_part(word).or_else(|| {
            board
                .parts
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(word))
                .map(|i| PartId(i as u32))
        });
        match id {
            Some(id) if !found.contains(&id) => found.push(id),
            Some(_) => {}
            None => missing.push(word.to_string()),
        }
    }
    (found, missing)
}

/// Nets touched by at least two of `parts`, with how many of them touch
/// each, most shared first.
pub fn shared_nets(board: &Board, parts: &[PartId], include_ground: bool) -> Vec<(NetId, usize)> {
    let mut counts = vec![0usize; board.nets.len()];
    for &part in parts {
        let mut nets: Vec<NetId> = board
            .part(part)
            .pins
            .iter()
            .filter_map(|&p| board.pin(p).net)
            .collect();
        nets.sort_unstable();
        nets.dedup();
        for n in nets {
            counts[n.index()] += 1;
        }
    }
    let mut out: Vec<(NetId, usize)> = counts
        .into_iter()
        .enumerate()
        .filter(|&(i, c)| c >= 2 && (include_ground || !board.nets[i].is_ground()))
        .map(|(i, c)| (NetId(i as u32), c))
        .collect();
    out.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| board.net(a.0).name.cmp(&board.net(b.0).name))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec, Point, Side};

    fn board() -> Board {
        let mut b = BoardBuilder::new();
        let r1 = b.add_part(PartSpec::new("R1", Side::Top));
        b.add_pin(r1, PinSpec::at(Point::new(0.0, 0.0)).net("VCC"));
        b.add_pin(r1, PinSpec::at(Point::new(50.0, 0.0)).net("SDA"));
        let r10 = b.add_part(PartSpec::new("R10", Side::Top));
        b.add_pin(r10, PinSpec::at(Point::new(0.0, 100.0)).net("SDA"));
        b.add_pin(r10, PinSpec::at(Point::new(50.0, 100.0)).net("GND"));
        let u1 = b.add_part(PartSpec::new("U1", Side::Bottom));
        b.add_pin(u1, PinSpec::at(Point::new(0.0, 200.0)).net("VCC"));
        b.add_pin(u1, PinSpec::at(Point::new(50.0, 200.0)).net("GND"));
        b.add_pin(u1, PinSpec::at(Point::new(100.0, 200.0)).net("SDA"));
        b.finish()
    }

    #[test]
    fn ranking_and_modes() {
        let b = board();
        let names = |hits: Vec<Hit>| {
            hits.iter()
                .map(|h| h.name(&b).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(search(&b, "r1", MatchMode::Substring, true, true, 10)),
            ["R1", "R10"]
        );
        assert_eq!(
            names(search(&b, "r1", MatchMode::Exact, true, true, 10)),
            ["R1"]
        );
        assert_eq!(
            names(search(&b, "d", MatchMode::Substring, true, true, 10)),
            ["GND", "SDA"]
        );
        assert!(search(&b, "d", MatchMode::Prefix, true, true, 10).is_empty());
        assert_eq!(
            names(search(&b, "s", MatchMode::Prefix, false, true, 10)),
            ["SDA"]
        );
        assert!(search(&b, "  ", MatchMode::Substring, true, true, 10).is_empty());
    }

    #[test]
    fn smart_mode_ignores_separators_and_is_fuzzy() {
        let mut bb = BoardBuilder::new();
        let u = bb.add_part(PartSpec::new("U4", Side::Top));
        bb.add_pin(
            u,
            PinSpec::at(Point::new(0.0, 0.0))
                .net("PP3V3_S5")
                .number("37"),
        );
        bb.add_pin(
            u,
            PinSpec::at(Point::new(10.0, 0.0))
                .net("/power/VCC_CORE")
                .number("A1"),
        );
        bb.add_pin(u, PinSpec::at(Point::new(20.0, 0.0)).net("GND").number("2"));
        let b = bb.finish();
        let names = |q: &str| {
            search(&b, q, MatchMode::Smart, true, true, 10)
                .iter()
                .map(|h| h.name(&b))
                .collect::<Vec<_>>()
        };
        assert_eq!(names("pp3v3s5"), ["PP3V3_S5"]);
        assert_eq!(names("vcccore"), ["/power/VCC_CORE"]);
        assert_eq!(names("vccr"), ["/power/VCC_CORE"]);
        // Plain substring hits still come before fuzzy ones.
        assert_eq!(names("gnd"), ["GND"]);
        // Two letters are too few for fuzzy matching.
        assert!(names("zq").is_empty());
        // Part.pin jumps to the pin.
        assert_eq!(names("u4.37")[0], "U4.37");
        assert_eq!(names("U4-a1")[0], "U4.A1");
        assert_eq!(names("U4 2")[0], "U4.2");
        assert!(!names("U4.99").contains(&"U4.99".to_string()));
    }

    #[test]
    fn multisearch() {
        let b = board();
        let (parts, missing) = parse_part_list(&b, "r1, u1 R10 Q9");
        assert_eq!(parts.len(), 3);
        assert_eq!(missing, ["Q9"]);
        let shared = shared_nets(&b, &parts, false);
        let named: Vec<_> = shared
            .iter()
            .map(|(n, c)| (b.net(*n).name.as_str(), *c))
            .collect();
        assert_eq!(named, [("SDA", 3), ("VCC", 2)]);
        assert_eq!(shared_nets(&b, &parts, true).len(), 3);
    }

    #[test]
    fn did_you_mean_finds_typos_only_on_the_board() {
        let mut b = freebv_core::BoardBuilder::new();
        for name in ["U10", "U1", "R12", "C7"] {
            let p = b.add_part(freebv_core::PartSpec::new(name, freebv_core::Side::Top));
            b.add_pin(
                p,
                freebv_core::PinSpec::at(freebv_core::Point::new(0.0, 0.0)).net("PP3V3_S5"),
            );
        }
        let board = b.finish();
        let names = |q: &str| -> Vec<String> {
            did_you_mean(&board, q, true, true, 5)
                .into_iter()
                .map(|h| h.name(&board))
                .collect()
        };
        assert_eq!(names("U1O")[0], "U10");
        assert_eq!(names("pp3v3_s6"), ["PP3V3_S5"]);
        assert_eq!(names("pp3v3s5"), ["PP3V3_S5"]);
        assert_eq!(names("R21"), ["R12"]);
        assert!(names("XYZ999").is_empty());
    }
}
