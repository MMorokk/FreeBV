//! Part and net search, kept free of UI code so it can be tested.

use freebv_core::{Board, NetId, PartId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MatchMode {
    #[default]
    Substring,
    Prefix,
    Exact,
}

impl MatchMode {
    pub const ALL: [MatchMode; 3] = [MatchMode::Substring, MatchMode::Prefix, MatchMode::Exact];

    pub fn label(self) -> &'static str {
        match self {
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
}

impl Hit {
    pub fn name(self, board: &Board) -> &str {
        match self {
            Hit::Part(p) => &board.part(p).name,
            Hit::Net(n) => &board.net(n).name,
        }
    }
}

fn matches(name: &str, query: &str, mode: MatchMode) -> Option<u8> {
    let n = name.to_lowercase();
    if n == query {
        return Some(0);
    }
    match mode {
        MatchMode::Exact => None,
        MatchMode::Prefix => n.starts_with(query).then_some(1),
        MatchMode::Substring => {
            if n.starts_with(query) {
                Some(1)
            } else if n.contains(query) {
                Some(2)
            } else {
                None
            }
        }
    }
}

/// Case-insensitive search. Results come exact match first, then prefix
/// matches, then the rest, shorter names before longer ones.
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
    let mut ranked: Vec<(u8, usize, Hit)> = Vec::new();
    if parts {
        for (i, p) in board.parts.iter().enumerate() {
            if let Some(rank) = matches(&p.name, &q, mode) {
                ranked.push((rank, p.name.len(), Hit::Part(PartId(i as u32))));
            }
        }
    }
    if nets {
        for (i, n) in board.nets.iter().enumerate() {
            if let Some(rank) = matches(&n.name, &q, mode) {
                ranked.push((rank, n.name.len(), Hit::Net(NetId(i as u32))));
            }
        }
    }
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then_with(|| a.2.name(board).cmp(b.2.name(board)))
    });
    ranked.truncate(limit);
    ranked.into_iter().map(|(_, _, h)| h).collect()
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
}
