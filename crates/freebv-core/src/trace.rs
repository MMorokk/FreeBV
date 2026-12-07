//! Net tracing: following a net across "link" parts and ordering its pads.
//!
//! A *link part* joins two or more nets that a repairer thinks of as one
//! rail: a fuse, an inductor or ferrite bead, a jumper or a resistor of an
//! ohm or less (including four-pad current-sense shunts). [`trace_net`]
//! walks outward from one net across such parts, up to a chosen depth. The
//! viewer calls this Mycelium, after FlexBV's name for the same idea.
//!
//! [`constellation`] orders the pads of a net into one short open path, so a
//! power rail with dozens of pads reads as a single line instead of a star.

use std::collections::{HashMap, VecDeque};

use crate::{Board, NetId, PartId, Point};

/// Which kinds of part count as links when tracing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkRules {
    /// Fuses (`F`, `PF`, `FU`).
    pub fuses: bool,
    /// Inductors and ferrite beads (`L`, `PL`, `FB`, `PFB`).
    pub inductors: bool,
    /// Resistors (`R`, `PR`, `RS`) whose value is at most
    /// [`LinkRules::max_ohms`], two-pad or four-pad.
    pub resistors: bool,
    /// Largest resistor value, in ohms, that still counts as a link.
    pub max_ohms: f64,
    /// Jumpers, net ties and solder bridges (`JP`, `XW`, `SJ`, `NT`).
    pub jumpers: bool,
}

impl Default for LinkRules {
    fn default() -> Self {
        LinkRules {
            fuses: true,
            inductors: true,
            resistors: true,
            max_ohms: 1.0,
            jumpers: true,
        }
    }
}

/// Why a part counts as a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkKind {
    Fuse,
    Inductor,
    Resistor,
    Jumper,
}

impl LinkKind {
    pub fn label(self) -> &'static str {
        match self {
            LinkKind::Fuse => "fuse",
            LinkKind::Inductor => "inductor",
            LinkKind::Resistor => "low-ohm resistor",
            LinkKind::Jumper => "jumper",
        }
    }
}

/// The letters of a reference designator before its first digit,
/// upper-cased (`PR1203` gives `PR`).
fn prefix_upper(name: &str) -> String {
    name.chars()
        .take_while(|c| !c.is_ascii_digit())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Classifies a part as a link, if it is one under `rules`.
pub fn link_kind(board: &Board, part: PartId, rules: &LinkRules) -> Option<LinkKind> {
    let p = board.part(part);
    let n = p.pins.len();
    if !(2..=4).contains(&n) {
        return None;
    }
    let prefix = prefix_upper(&p.name);
    let kind = match prefix.as_str() {
        "F" | "PF" | "FU" | "FUSE" if n == 2 => LinkKind::Fuse,
        "L" | "PL" | "FB" | "PFB" | "FL" if n == 2 => LinkKind::Inductor,
        "JP" | "PJP" | "XW" | "SJ" | "NT" | "J" | "PJ" if n == 2 => LinkKind::Jumper,
        "R" | "PR" | "RS" | "PRS" => {
            let ohms = p.value.as_deref().and_then(parse_ohms)?;
            if !rules.resistors || ohms > rules.max_ohms {
                return None;
            }
            // Four pads only for shunts; any other four-pin R is a resistor
            // array of four separate resistors.
            if n == 3 {
                return None;
            }
            LinkKind::Resistor
        }
        _ => return None,
    };
    // A two-pin J is a connector far more often than a jumper; only count
    // it when its value says so.
    if matches!(prefix.as_str(), "J" | "PJ") {
        let v = p.value.as_deref().unwrap_or("").to_ascii_uppercase();
        if !(v.contains("JUMP") || v.contains("SHORT") || v.contains("0R") || v == "0") {
            return None;
        }
    }
    let on = match kind {
        LinkKind::Fuse => rules.fuses,
        LinkKind::Inductor => rules.inductors,
        LinkKind::Resistor => rules.resistors,
        LinkKind::Jumper => rules.jumpers,
    };
    on.then_some(kind)
}

/// Parses a resistor value such as `0`, `0R`, `0R005`, `10mR`, `4.7K`,
/// `1 ohm`, `0.01Ω 1%` or `100K_0402` into ohms. Returns `None` when the
/// text does not start with a resistance.
pub fn parse_ohms(value: &str) -> Option<f64> {
    let v = value.trim();
    // Only the first token: values often carry tolerance, size or power.
    let tok: String = v
        .split(|c: char| c.is_whitespace() || c == '/' || c == '_' || c == ',')
        .next()?
        .to_string();
    let t = tok
        .trim_end_matches(['\u{2126}', '\u{3a9}'])
        .trim_end_matches("OHMS")
        .trim_end_matches("OHM")
        .trim_end_matches("ohms")
        .trim_end_matches("ohm")
        .trim_end_matches("Ohm");
    // "10mR", "4K7R": a trailing R after a multiplier letter is just a unit.
    let t = match t.strip_suffix(['R', 'r']) {
        Some(rest) if rest.ends_with(['m', 'k', 'K', 'M', 'G']) => rest,
        _ => t,
    };
    if t.is_empty() {
        return None;
    }
    // Digits with a multiplier letter in place of the decimal point
    // (4K7, 0R005, 2M2) or at the end (10K, 5m).
    let mut digits = String::new();
    let mut mult: Option<f64> = None;
    for c in t.chars() {
        match c {
            '0'..='9' => digits.push(c),
            '.' if mult.is_none() => digits.push('.'),
            'R' | 'r' | 'E' if mult.is_none() => {
                mult = Some(1.0);
                digits.push('.');
            }
            'm' if mult.is_none() => {
                mult = Some(1e-3);
                digits.push('.');
            }
            'k' | 'K' if mult.is_none() => {
                mult = Some(1e3);
                digits.push('.');
            }
            'M' if mult.is_none() => {
                mult = Some(1e6);
                digits.push('.');
            }
            'G' if mult.is_none() => {
                mult = Some(1e9);
                digits.push('.');
            }
            _ => return None,
        }
    }
    let digits = digits.trim_end_matches('.');
    if digits.is_empty() || !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // "0R" leaves "0." trimmed to "0"; "R005" is not a value.
    let x: f64 = digits.parse().ok()?;
    Some(x * mult.unwrap_or(1.0))
}

/// One net reached by [`trace_net`].
#[derive(Debug, Clone, PartialEq)]
pub struct TracedNet {
    pub net: NetId,
    /// Link hops from the start net (0 for the start net itself).
    pub depth: u8,
    /// The link part crossed to reach this net (`None` for the start net).
    pub via: Option<PartId>,
}

/// The result of following a net across link parts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Trace {
    /// Nets in the order they were reached; the start net comes first.
    pub nets: Vec<TracedNet>,
    /// Every link part crossed, with its kind.
    pub links: Vec<(PartId, LinkKind)>,
}

impl Trace {
    pub fn contains(&self, net: NetId) -> bool {
        self.nets.iter().any(|t| t.net == net)
    }
}

/// Follows `start` across link parts up to `depth` hops (0 returns just the
/// start net). Ground nets are never entered; `is_ground` says which those
/// are.
pub fn trace_net(
    board: &Board,
    start: NetId,
    depth: u8,
    rules: &LinkRules,
    is_ground: impl Fn(NetId) -> bool,
) -> Trace {
    let mut trace = Trace::default();
    let mut seen: HashMap<NetId, ()> = HashMap::new();
    let mut seen_parts: HashMap<PartId, ()> = HashMap::new();
    seen.insert(start, ());
    trace.nets.push(TracedNet {
        net: start,
        depth: 0,
        via: None,
    });
    let mut queue = VecDeque::from([(start, 0u8)]);
    let mut kinds: HashMap<PartId, Option<LinkKind>> = HashMap::new();
    while let Some((net, d)) = queue.pop_front() {
        if d >= depth {
            continue;
        }
        for &pin in &board.net(net).pins {
            let part = board.pin(pin).part;
            let kind = *kinds
                .entry(part)
                .or_insert_with(|| link_kind(board, part, rules));
            let Some(kind) = kind else { continue };
            let mut crossed = false;
            for &other in &board.part(part).pins {
                let Some(n) = board.pin(other).net else {
                    continue;
                };
                if n == net || is_ground(n) || seen.contains_key(&n) {
                    continue;
                }
                seen.insert(n, ());
                crossed = true;
                trace.nets.push(TracedNet {
                    net: n,
                    depth: d + 1,
                    via: Some(part),
                });
                queue.push_back((n, d + 1));
            }
            if crossed && seen_parts.insert(part, ()).is_none() {
                trace.links.push((part, kind));
            }
        }
    }
    trace
}

/// Orders `points` into one short open path that visits each once, and
/// returns the visiting order (indices into `points`). Uses nearest
/// neighbour from an end of the longest axis, then 2-opt improvement while
/// the net is small enough for it to be quick.
pub fn constellation(points: &[Point]) -> Vec<usize> {
    let n = points.len();
    if n <= 2 {
        return (0..n).collect();
    }
    // Start at the point furthest along the longer axis, so the path tends
    // to run end to end rather than start in the middle.
    let (min_x, max_x, min_y, max_y) = points.iter().fold(
        (f64::MAX, f64::MIN, f64::MAX, f64::MIN),
        |(a, b, c, d), p| (a.min(p.x), b.max(p.x), c.min(p.y), d.max(p.y)),
    );
    let wide = max_x - min_x >= max_y - min_y;
    let start = (0..n)
        .min_by(|&a, &b| {
            let k = |i: usize| if wide { points[i].x } else { points[i].y };
            k(a).total_cmp(&k(b))
        })
        .unwrap_or(0);

    let mut used = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut cur = start;
    used[cur] = true;
    order.push(cur);
    for _ in 1..n {
        let next = (0..n)
            .filter(|&i| !used[i])
            .min_by(|&a, &b| {
                points[cur]
                    .distance(points[a])
                    .total_cmp(&points[cur].distance(points[b]))
            })
            .unwrap_or(0);
        used[next] = true;
        order.push(next);
        cur = next;
    }

    // 2-opt for an open path: reversing order[i..=j] swaps edges
    // (i-1,i)+(j,j+1) for (i-1,j)+(i,j+1); a missing neighbour costs 0.
    if n <= 600 {
        let d = |a: usize, b: usize| points[a].distance(points[b]);
        let mut improved = true;
        let mut rounds = 0;
        while improved && rounds < 50 {
            improved = false;
            rounds += 1;
            for i in 0..n - 1 {
                for j in i + 1..n {
                    let before = if i > 0 {
                        d(order[i - 1], order[i])
                    } else {
                        0.0
                    } + if j + 1 < n {
                        d(order[j], order[j + 1])
                    } else {
                        0.0
                    };
                    let after = if i > 0 {
                        d(order[i - 1], order[j])
                    } else {
                        0.0
                    } + if j + 1 < n {
                        d(order[i], order[j + 1])
                    } else {
                        0.0
                    };
                    if after + 1e-9 < before {
                        order[i..=j].reverse();
                        improved = true;
                    }
                }
            }
        }
    }
    order
}

/// Joins `points` into a tree of the shortest total length (a minimum
/// spanning tree), so each point links to a near neighbour and the lines
/// spread like a spider web instead of fanning out from one point.
/// Returns the edges as index pairs. Prim's algorithm, O(n²) time and
/// O(n) memory, fine for the few thousand pads of a big rail.
pub fn spanning_tree(points: &[Point]) -> Vec<(usize, usize)> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let mut in_tree = vec![false; n];
    // Distance from each point to the tree so far, and the tree point it
    // is closest to.
    let mut best = vec![f64::INFINITY; n];
    let mut link = vec![0usize; n];
    let mut edges = Vec::with_capacity(n - 1);
    let mut cur = 0;
    in_tree[0] = true;
    for _ in 1..n {
        let mut next = usize::MAX;
        let mut next_d = f64::INFINITY;
        for i in 0..n {
            if in_tree[i] {
                continue;
            }
            let d = points[cur].distance(points[i]);
            if d < best[i] {
                best[i] = d;
                link[i] = cur;
            }
            if best[i] < next_d {
                next_d = best[i];
                next = i;
            }
        }
        in_tree[next] = true;
        edges.push((link[next], next));
        cur = next;
    }
    edges
}

/// Total length of a path through `points` in `order`.
pub fn path_length(points: &[Point], order: &[usize]) -> f64 {
    order
        .windows(2)
        .map(|w| points[w[0]].distance(points[w[1]]))
        .sum()
}

/// A stable colour hue (0..1) for a net name, so a net keeps its colour
/// between sessions and boards.
pub fn net_hue(name: &str) -> f32 {
    // FNV-1a.
    let mut h: u32 = 0x811c_9dc5;
    for b in name.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    // Golden-ratio scramble spreads similar names (PP3V3_S0, PP3V3_S5).
    let x = (h as f64 * 0.618_033_988_749_895).fract();
    x as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoardBuilder, PartSpec, PinSpec, Side};

    #[test]
    fn ohms() {
        assert_eq!(parse_ohms("0"), Some(0.0));
        assert_eq!(parse_ohms("0R"), Some(0.0));
        assert_eq!(parse_ohms("0R005"), Some(0.005));
        assert_eq!(parse_ohms("10mR"), Some(0.01));
        assert_eq!(parse_ohms("5m"), Some(0.005));
        assert_eq!(parse_ohms("4K7"), Some(4700.0));
        assert_eq!(parse_ohms("4.7K 1%"), Some(4700.0));
        assert_eq!(parse_ohms("100K_0402"), Some(100_000.0));
        assert_eq!(parse_ohms("1 ohm"), Some(1.0));
        assert_eq!(parse_ohms("0.01Ω"), Some(0.01));
        assert_eq!(parse_ohms("2M2"), Some(2_200_000.0));
        assert_eq!(parse_ohms("1uF"), None);
        assert_eq!(parse_ohms("R005"), None);
        assert_eq!(parse_ohms(""), None);
        assert_eq!(parse_ohms("NC"), None);
    }

    fn two_pin(b: &mut BoardBuilder, name: &str, value: Option<&str>, a: &str, c: &str, x: f64) {
        let mut spec = PartSpec::new(name, Side::Top);
        spec.value = value.map(str::to_string);
        let id = b.add_part(spec);
        for (i, net) in [a, c].into_iter().enumerate() {
            let mut pin = PinSpec::at(Point::new(x + i as f64 * 10.0, 0.0)).net(net);
            pin.number = (i + 1).to_string();
            b.add_pin(id, pin);
        }
    }

    fn board() -> Board {
        let mut b = BoardBuilder::new();
        // VIN -F1- VIN_F -L1- VBUS -R1(0R005)- VBUS_S -R2(10K)- FB
        two_pin(&mut b, "F1", None, "VIN", "VIN_F", 0.0);
        two_pin(&mut b, "L1", Some("1uH"), "VIN_F", "VBUS", 100.0);
        two_pin(&mut b, "R1", Some("0R005"), "VBUS", "VBUS_S", 200.0);
        two_pin(&mut b, "R2", Some("10K"), "VBUS_S", "FB", 300.0);
        two_pin(&mut b, "C1", Some("10uF"), "VBUS", "GND", 400.0);
        two_pin(&mut b, "FB1", None, "GND", "AGND2", 500.0);
        b.finish()
    }

    #[test]
    fn traces_across_links_by_depth() {
        let board = board();
        let rules = LinkRules::default();
        let gnd = |n: NetId| board.net(n).is_ground();
        let vin = board.find_net("VIN").unwrap();
        let names = |t: &Trace| -> Vec<String> {
            t.nets
                .iter()
                .map(|n| board.net(n.net).name.clone())
                .collect()
        };
        assert_eq!(names(&trace_net(&board, vin, 0, &rules, gnd)), ["VIN"]);
        assert_eq!(
            names(&trace_net(&board, vin, 1, &rules, gnd)),
            ["VIN", "VIN_F"]
        );
        let t3 = trace_net(&board, vin, 3, &rules, gnd);
        assert_eq!(names(&t3), ["VIN", "VIN_F", "VBUS", "VBUS_S"]);
        assert_eq!(t3.links.len(), 3);
        // 10K is not a link; C1 is not a link; ground is never entered.
        let t9 = trace_net(&board, vin, 9, &rules, gnd);
        assert_eq!(names(&t9), names(&t3));

        let no_res = LinkRules {
            resistors: false,
            ..rules
        };
        assert_eq!(
            names(&trace_net(&board, vin, 3, &no_res, gnd)),
            ["VIN", "VIN_F", "VBUS"]
        );
    }

    #[test]
    fn four_pad_shunt_is_a_link() {
        let mut b = BoardBuilder::new();
        let mut spec = PartSpec::new("PR5", Side::Top);
        spec.value = Some("0.002".into());
        let id = b.add_part(spec);
        for (i, net) in ["PPBUS", "PPBUS", "ISNS_P", "ISNS_N"].iter().enumerate() {
            let mut pin = PinSpec::at(Point::new(i as f64 * 10.0, 0.0)).net(*net);
            pin.number = (i + 1).to_string();
            b.add_pin(id, pin);
        }
        let board = b.finish();
        let part = board.find_part("PR5").unwrap();
        assert_eq!(
            link_kind(&board, part, &LinkRules::default()),
            Some(LinkKind::Resistor)
        );
        let start = board.find_net("PPBUS").unwrap();
        let t = trace_net(&board, start, 1, &LinkRules::default(), |_| false);
        assert_eq!(t.nets.len(), 3);
    }

    #[test]
    fn constellation_is_short() {
        // Points on a line given in shuffled order: the path must be the
        // line itself.
        let xs = [5.0, 1.0, 9.0, 3.0, 7.0, 0.0, 2.0, 8.0, 4.0, 6.0];
        let pts: Vec<Point> = xs.iter().map(|&x| Point::new(x * 10.0, 0.0)).collect();
        let order = constellation(&pts);
        assert_eq!(order.len(), pts.len());
        assert!((path_length(&pts, &order) - 90.0).abs() < 1e-9);

        // A grid: 2-opt must not be worse than the snake path.
        let mut grid = Vec::new();
        for y in 0..6 {
            for x in 0..6 {
                grid.push(Point::new(
                    x as f64 * 10.0 + (y % 2) as f64,
                    y as f64 * 10.0,
                ));
            }
        }
        let order = constellation(&grid);
        let mut seen = order.clone();
        seen.sort();
        assert_eq!(seen, (0..36).collect::<Vec<_>>());
        assert!(path_length(&grid, &order) <= 36.0 * 10.0 + 10.0);
    }

    #[test]
    fn hues_are_stable_and_spread() {
        assert_eq!(net_hue("PP3V3_S5"), net_hue("PP3V3_S5"));
        assert!((net_hue("PP3V3_S5") - net_hue("PP3V3_S0")).abs() > 0.01);
        let h = net_hue("VBUS");
        assert!((0.0..1.0).contains(&h));
    }

    #[test]
    fn spanning_tree_links_neighbours() {
        // Two clusters far apart: one long edge between them, the rest
        // short, and every point reached.
        let mut pts = Vec::new();
        for i in 0..5 {
            pts.push(Point::new(i as f64 * 10.0, 0.0));
            pts.push(Point::new(1000.0 + i as f64 * 10.0, 0.0));
        }
        let edges = spanning_tree(&pts);
        assert_eq!(edges.len(), pts.len() - 1);
        let long = edges
            .iter()
            .filter(|&&(a, b)| pts[a].distance(pts[b]) > 100.0)
            .count();
        assert_eq!(long, 1);
        let total: f64 = edges.iter().map(|&(a, b)| pts[a].distance(pts[b])).sum();
        assert!((total - (8.0 * 10.0 + 960.0)).abs() < 1e-9, "{total}");
        let mut seen = vec![false; pts.len()];
        for (a, b) in edges {
            seen[a] = true;
            seen[b] = true;
        }
        assert!(seen.iter().all(|&s| s));
        assert!(spanning_tree(&pts[..1]).is_empty());
    }
}
