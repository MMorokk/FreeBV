//! Puts the two halves of an XZZ drawing on top of each other.
//!
//! XZZ files draw the top and the bottom of a board next to each other and
//! do not say so. This module looks for two board outlines of the same size
//! that lie side by side (or one above the other), works out how one maps
//! onto the other, and moves the bottom half onto the top one, in the
//! see-through-from-the-top coordinates the board model uses. The things to
//! look for come from the public description in BoardRipper's XZZ_FORMAT.md;
//! no code was copied.
//!
//! A wrong fold is worse than none, so every step wants evidence from the
//! file, and a drawing that lacks it is left alone:
//!
//! - Same board? The halves share nets and do not repeat each other's part
//!   names (a panel of two equal boards does).
//! - Drawn from below, or through the board? The bottom outline fits the top
//!   one mirrored or only moved. When both fit, vias seen in both halves
//!   decide, then the pin order: chips count their pins counter-clockwise
//!   seen from their own side.
//! - Which half is the top? The one whose surface pads end tracks of the
//!   lower copper layer. Without tracks: the half with counter-clockwise
//!   chips if the other is drawn through the board, else the left or upper
//!   half, which is how these files are laid out.
//!
//! Halves that share an edge form one outline. That is split in the middle
//! only if the copper, the vias or a line drawn there show two sides.

use std::collections::{HashMap, HashSet};

use freebv_core::{is_ground_name, is_nc_name, CopperLayer, Point, Rect, Side, Silk, SilkKind};

use crate::xzz::Part;

/// A via as the file draws it. `net` is the file's net index, 0 for none.
#[derive(Debug, Clone)]
pub(crate) struct RawVia {
    pub pos: Point,
    pub pad: f64,
    pub drill: f64,
    pub net: u32,
}

/// A test pad.
#[derive(Debug, Clone)]
pub(crate) struct RawNail {
    pub probe: u32,
    pub pos: Point,
    pub side: Side,
    pub net: u32,
}

/// A straight piece of a line or arc on layers 1 to 16.
#[derive(Debug, Clone)]
pub(crate) struct RawTrack {
    pub a: Point,
    pub b: Point,
    pub width: f64,
    /// Layer number in the file.
    pub layer: u32,
    pub net: u32,
    /// Filled in by [`fold`]; stays `None` for layers that are not copper.
    pub copper: Option<CopperLayer>,
}

/// Everything the file draws, before it becomes a board.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawing {
    pub outline: Vec<(Point, Point)>,
    pub parts: Vec<Part>,
    pub vias: Vec<RawVia>,
    pub nails: Vec<RawNail>,
    pub tracks: Vec<RawTrack>,
    pub silk: Vec<Silk>,
}

/// Largest difference in size between two halves, in mils.
const SIZE_TOLERANCE: f64 = 3.0;
/// How far apart an outline point and its counterpart may be, in mils.
const OUTLINE_TOLERANCE: f64 = 3.0;
/// Share of the outline that has to fit.
const OUTLINE_FIT: f64 = 0.9;
/// Outline points compared per direction, at most.
const OUTLINE_SAMPLES: usize = 400;
/// Fewest vias, chips and pads that count as evidence.
const MIN_VIAS: usize = 10;
const MIN_CHIPS: i32 = 3;
const MIN_PADS: usize = 8;
/// Outlines looked at, and outline pieces, at most. Keeps odd files cheap.
const MAX_SHAPES: usize = 8;
const MAX_OUTLINE: usize = 50_000;
/// Points kept per square mil when looking things up by position.
const MAX_PER_CELL: usize = 32;

/// The direction in which two halves lie next to each other.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Axis {
    X,
    Y,
}

/// A move with an optional mirror: `x * sx + dx`, `y * sy + dy`.
#[derive(Debug, Clone, Copy)]
struct Placement {
    sx: f64,
    sy: f64,
    dx: f64,
    dy: f64,
}

impl Placement {
    /// Moves box `from` onto box `to`.
    fn moved(from: &Rect, to: &Rect) -> Placement {
        Placement {
            sx: 1.0,
            sy: 1.0,
            dx: to.min.x - from.min.x,
            dy: to.min.y - from.min.y,
        }
    }

    /// Mirrors box `from` along `axis` onto box `to`.
    fn mirrored(from: &Rect, to: &Rect, axis: Axis) -> Placement {
        let m = Placement::moved(from, to);
        match axis {
            Axis::X => Placement {
                sx: -1.0,
                dx: to.min.x + from.max.x,
                ..m
            },
            Axis::Y => Placement {
                sy: -1.0,
                dy: to.min.y + from.max.y,
                ..m
            },
        }
    }

    fn apply(&self, p: Point) -> Point {
        Point::new(p.x * self.sx + self.dx, p.y * self.sy + self.dy)
    }

    /// This placement, then `next`.
    fn then(&self, next: &Placement) -> Placement {
        Placement {
            sx: self.sx * next.sx,
            sy: self.sy * next.sy,
            dx: self.dx * next.sx + next.dx,
            dy: self.dy * next.sy + next.dy,
        }
    }

    fn mirrors(&self) -> bool {
        self.sx * self.sy < 0.0
    }

    /// The angle of a pad after the move. Pads look the same turned half
    /// round, so either mirror just reverses the angle.
    fn pad_angle(&self, degrees: f64) -> f64 {
        if self.mirrors() {
            -degrees
        } else {
            degrees
        }
    }

    fn silk(&self, silk: &mut Silk) {
        match &mut silk.kind {
            SilkKind::Path(pts) => pts.iter_mut().for_each(|p| *p = self.apply(*p)),
            SilkKind::Circle { center, .. } => *center = self.apply(*center),
            SilkKind::Text(t) => {
                t.position = self.apply(t.position);
                if self.mirrors() {
                    // Mirrored text is mirrored left to right, then turned.
                    let turn = if self.sy < 0.0 { 180.0 } else { 0.0 };
                    t.rotation = (turn - t.rotation).rem_euclid(360.0);
                    t.mirrored = !t.mirrored;
                }
            }
        }
    }
}

/// Two halves of one board and how they come together.
#[derive(Debug, Clone)]
struct Pair {
    /// Bounding boxes of the halves; `boxes[0]` is the left or upper one.
    boxes: [Rect; 2],
    axis: Axis,
    /// Index of the top half in `boxes`.
    top: usize,
    /// Where each half goes.
    place: [Placement; 2],
    /// Outer copper layer of each half, where the pads show it.
    outer: [Option<u32>; 2],
    /// Vias that have their counterpart in the other half.
    shared_vias: usize,
}

impl Pair {
    fn span(&self) -> Rect {
        union(&self.boxes[0], &self.boxes[1])
    }

    /// The half that `p` is in, going by the middle between the two.
    fn half(&self, p: Point) -> usize {
        half_of(&self.boxes, self.axis, p)
    }

    fn side(&self, half: usize) -> Side {
        if half == self.top {
            Side::Top
        } else {
            Side::Bottom
        }
    }
}

fn half_of(boxes: &[Rect; 2], axis: Axis, p: Point) -> usize {
    match axis {
        Axis::X => usize::from(p.x > (boxes[0].max.x + boxes[1].min.x) / 2.0),
        Axis::Y => usize::from(p.y < (boxes[0].min.y + boxes[1].max.y) / 2.0),
    }
}

/// Lays the bottom half onto the top one, for each board in the file that
/// clearly has two, and sorts out the copper layers. Returns how many boards
/// were folded.
pub(crate) fn fold(d: &mut Drawing, nets: &HashMap<u32, String>) -> usize {
    let copper = copper_layers(&d.tracks);
    let pairs = find_pairs(d, nets, &copper);
    if pairs.is_empty() {
        let pads = Pads::new(d);
        let shown = pads.layers(d, &copper, |_| true);
        let total: usize = shown.values().sum();
        for t in d.tracks.iter_mut().filter(|t| copper.contains(&t.layer)) {
            // Everything is shown as the top side here, so the tracks that
            // meet the pads have to be too.
            let hits = shown.get(&t.layer).copied().unwrap_or(0);
            let with_pads = hits >= MIN_PADS && hits * 5 >= total;
            t.copper = Some(if with_pads {
                CopperLayer::Top
            } else {
                by_number(t.layer, &copper, true)
            });
        }
        return 0;
    }
    apply(d, &pairs, &copper);
    pairs.len()
}

/// Layers 1 to 16 hold copper and masks. Only copper belongs to nets.
fn copper_layers(tracks: &[RawTrack]) -> HashSet<u32> {
    tracks
        .iter()
        .filter(|t| t.net != 0)
        .map(|t| t.layer)
        .collect()
}

/// Copper layer from its number alone: 1 is the top and, unless the bottom
/// is already known, the last one used is the bottom.
fn by_number(layer: u32, copper: &HashSet<u32>, last_is_bottom: bool) -> CopperLayer {
    if layer == 1 {
        CopperLayer::Top
    } else if last_is_bottom && copper.iter().max() == Some(&layer) {
        CopperLayer::Bottom
    } else {
        CopperLayer::Inner(layer as u16)
    }
}

fn union(a: &Rect, b: &Rect) -> Rect {
    Rect {
        min: Point::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
        max: Point::new(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
    }
}

/// Distance from `p` to the box, 0 inside.
fn distance_to(r: &Rect, p: Point) -> f64 {
    let dx = (r.min.x - p.x).max(p.x - r.max.x).max(0.0);
    let dy = (r.min.y - p.y).max(p.y - r.max.y).max(0.0);
    dx.hypot(dy)
}

fn encloses(outer: &Rect, inner: &Rect) -> bool {
    outer.contains(inner.min) && outer.contains(inner.max)
}

/// Mean pin position, or the origin of a part without pins.
fn part_center(p: &Part) -> Option<Point> {
    if p.pins.is_empty() {
        return p.spec.origin;
    }
    let n = p.pins.len() as f64;
    let (x, y) = p
        .pins
        .iter()
        .fold((0.0, 0.0), |(x, y), q| (x + q.pos.x, y + q.pos.y));
    Some(Point::new(x / n, y / n))
}

fn silk_anchor(s: &Silk) -> Option<Point> {
    match &s.kind {
        SilkKind::Path(pts) => Rect::from_points(pts.iter().copied()).map(|r| r.center()),
        SilkKind::Circle { center, .. } => Some(*center),
        SilkKind::Text(t) => Some(t.position),
    }
}

/// Finds points by position. Cells are 1 mil, so [`Near::at`] sees
/// everything within that of a point.
struct Near<T>(HashMap<(i64, i64), Vec<(Point, T)>>);

impl<T: Copy> Near<T> {
    fn new(items: impl IntoIterator<Item = (Point, T)>) -> Near<T> {
        let mut map: HashMap<_, Vec<_>> = HashMap::new();
        for (p, t) in items {
            let cell = map.entry(Self::cell(p)).or_default();
            if cell.len() < MAX_PER_CELL {
                cell.push((p, t));
            }
        }
        Near(map)
    }

    fn cell(p: Point) -> (i64, i64) {
        (p.x.floor() as i64, p.y.floor() as i64)
    }

    fn at(&self, p: Point) -> impl Iterator<Item = T> + '_ {
        let (cx, cy) = Self::cell(p);
        (-1..=1)
            .flat_map(move |dx| (-1..=1).map(move |dy| (cx + dx, cy + dy)))
            .filter_map(|c| self.0.get(&c))
            .flatten()
            .filter(move |(q, _)| q.distance(p) <= 1.0)
            .map(|(_, t)| *t)
    }
}

/// Track ends by position, to see which layer a pad connects on.
struct Pads(HashMap<(i64, i64), HashSet<u32>>);

impl Pads {
    fn new(d: &Drawing) -> Pads {
        let mut map: HashMap<_, HashSet<u32>> = HashMap::new();
        for t in &d.tracks {
            for p in [t.a, t.b] {
                map.entry(Near::<u32>::cell(p)).or_default().insert(t.layer);
            }
        }
        Pads(map)
    }

    /// How many surface pads, of the parts whose centre passes `keep`, end a
    /// track on each copper layer.
    fn layers(
        &self,
        d: &Drawing,
        copper: &HashSet<u32>,
        keep: impl Fn(Point) -> bool,
    ) -> HashMap<u32, usize> {
        let mut hits = HashMap::new();
        if copper.is_empty() {
            return hits;
        }
        for part in &d.parts {
            if !part_center(part).is_some_and(&keep) {
                continue;
            }
            for pin in part.pins.iter().filter(|p| p.drill <= 0.0) {
                let (cx, cy) = Near::<u32>::cell(pin.pos);
                let found: HashSet<u32> = (-1..=1)
                    .flat_map(|dx| (-1..=1).map(move |dy| (cx + dx, cy + dy)))
                    .filter_map(|c| self.0.get(&c))
                    .flatten()
                    .copied()
                    .filter(|l| copper.contains(l))
                    .collect();
                for l in found {
                    *hits.entry(l).or_insert(0) += 1;
                }
            }
        }
        hits
    }
}

/// The layer that far more pads connect on than on any other.
fn outer_layer(hits: &HashMap<u32, usize>) -> Option<u32> {
    let (&layer, &n) = hits.iter().max_by_key(|&(&l, &n)| (n, l))?;
    let next = hits
        .iter()
        .filter(|(l, _)| **l != layer)
        .map(|(_, n)| *n)
        .max()
        .unwrap_or(0);
    (n >= MIN_PADS && n >= 4 * next).then_some(layer)
}

/// 1 if the part's pins count counter-clockwise around it, -1 if clockwise,
/// 0 if they do not run around it at all (connectors, BGAs, two-pin parts).
fn winding(part: &Part) -> i32 {
    let Some(center) = part_center(part) else {
        return 0;
    };
    let mut pins: Vec<(u32, Point)> = Vec::new();
    for p in &part.pins {
        let Ok(n) = p.name.parse() else { return 0 };
        pins.push((n, p.pos - center));
    }
    // A thermal pad in the middle has a number too, but no direction.
    let reach = pins.iter().map(|(_, p)| p.length()).fold(0.0, f64::max);
    pins.retain(|(_, p)| p.length() > reach * 0.25);
    if pins.len() < 4 {
        return 0;
    }
    pins.sort_by_key(|(n, _)| *n);
    let (mut total, mut ccw, mut cw) = (0.0, 0, 0);
    for (i, (_, a)) in pins.iter().enumerate() {
        let b = pins[(i + 1) % pins.len()].1;
        let turn = (a.x * b.y - a.y * b.x)
            .atan2(a.x * b.x + a.y * b.y)
            .to_degrees();
        if turn.abs() > 170.0 {
            return 0;
        }
        total += turn;
        if turn > 0.01 {
            ccw += 1;
        } else if turn < -0.01 {
            cw += 1;
        }
    }
    if (total - 360.0).abs() < 1.0 && cw * 10 <= ccw {
        1
    } else if (total + 360.0).abs() < 1.0 && ccw * 10 <= cw {
        -1
    } else {
        0
    }
}

/// An outline: pieces that touch, by index into the drawing's outline.
struct Shape {
    pieces: Vec<usize>,
    bounds: Rect,
}

fn shapes(outline: &[(Point, Point)]) -> Vec<Shape> {
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut up: Vec<usize> = (0..outline.len()).collect();
    let mut seen: HashMap<(i64, i64), Vec<(Point, usize)>> = HashMap::new();
    for (i, (a, b)) in outline.iter().enumerate() {
        for p in [*a, *b] {
            let (cx, cy) = Near::<usize>::cell(p);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for &(q, j) in seen.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                        if q.distance(p) <= 0.5 {
                            let (ri, rj) = (root(&mut up, i), root(&mut up, j));
                            up[ri] = rj;
                        }
                    }
                }
            }
            let cell = seen.entry((cx, cy)).or_default();
            // Pieces that meet in one point need only one entry there.
            if !cell.iter().any(|(q, _)| q.distance(p) <= 0.2) {
                cell.push((p, i));
            }
        }
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..outline.len() {
        let r = root(&mut up, i);
        by_root.entry(r).or_default().push(i);
    }
    let mut out: Vec<Shape> = by_root
        .into_values()
        .filter_map(|pieces| {
            let pts = pieces.iter().flat_map(|&i| [outline[i].0, outline[i].1]);
            let bounds = Rect::from_points(pts)?;
            Some(Shape { pieces, bounds })
        })
        .collect();
    // Biggest first; the first piece breaks ties so results never vary.
    out.sort_by(|a, b| {
        let area = |s: &Shape| s.bounds.width() * s.bounds.height();
        area(b)
            .total_cmp(&area(a))
            .then(a.pieces[0].cmp(&b.pieces[0]))
    });
    out
}

/// Whether two boxes could be the halves of a board, and how they lie.
fn side_by_side(a: &Rect, b: &Rect) -> Option<(Axis, [Rect; 2])> {
    let close = |x: f64, y: f64| (x - y).abs() <= SIZE_TOLERANCE.max(0.002 * x.max(y));
    if !close(a.width(), b.width()) || !close(a.height(), b.height()) {
        return None;
    }
    let max_gap = 300f64.max(0.3 * a.width().min(a.height()));
    let gap = |lo: f64, hi: f64| (-1.0..=max_gap).contains(&(hi - lo));
    let overlap = |a0: f64, a1: f64, b0: f64, b1: f64| a1.min(b1) - a0.max(b0) >= 0.8 * (a1 - a0);
    let (l, r) = if a.min.x <= b.min.x { (a, b) } else { (b, a) };
    if gap(l.max.x, r.min.x) && overlap(l.min.y, l.max.y, r.min.y, r.max.y) {
        return Some((Axis::X, [*l, *r]));
    }
    let (u, d) = if a.max.y >= b.max.y { (a, b) } else { (b, a) };
    if gap(d.max.y, u.min.y) && overlap(u.min.x, u.max.x, d.min.x, d.max.x) {
        return Some((Axis::Y, [*u, *d]));
    }
    None
}

/// Share of the outline pieces `from` that lie on `onto` once placed.
fn outline_fit(from: &[(Point, Point)], onto: &[(Point, Point)], place: &Placement) -> f64 {
    let step = from.len().div_ceil(OUTLINE_SAMPLES / 2).max(1);
    let (mut fits, mut n) = (0, 0);
    for (a, b) in from.iter().step_by(step) {
        let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        for p in [*a, mid] {
            let p = place.apply(p);
            n += 1;
            if onto
                .iter()
                .any(|(a, b)| segment_distance(p, *a, *b) <= OUTLINE_TOLERANCE)
            {
                fits += 1;
            }
        }
    }
    if n == 0 {
        0.0
    } else {
        f64::from(fits) / f64::from(n)
    }
}

fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let d = b - a;
    let len2 = d.x * d.x + d.y * d.y;
    if len2 <= 0.0 {
        return p.distance(a);
    }
    let q = p - a;
    let t = ((q.x * d.x + q.y * d.y) / len2).clamp(0.0, 1.0);
    p.distance(Point::new(a.x + d.x * t, a.y + d.y * t))
}

/// What one half of a possible pair holds.
#[derive(Default)]
struct Half {
    names: HashSet<String>,
    /// Signal nets on its pins and test pads.
    nets: HashSet<u32>,
    vias: Vec<(Point, u32)>,
    outline: Vec<(Point, Point)>,
    outer: Option<u32>,
    /// Pin order most chips agree on, as in [`winding`].
    winding: i32,
}

/// Looks at everything near `boxes`.
fn read_halves(
    d: &Drawing,
    nets: &HashMap<u32, String>,
    copper: &HashSet<u32>,
    pads: &Pads,
    boxes: &[Rect; 2],
    axis: Axis,
) -> [Half; 2] {
    // Connectors may stick out over the edge.
    let area = union(&boxes[0], &boxes[1]).expanded(100.0);
    let half = |p: Point| area.contains(p).then(|| half_of(boxes, axis, p));
    let signal = |net: u32| {
        nets.get(&net)
            .is_some_and(|n| !is_ground_name(n) && !is_nc_name(n))
    };
    let mut out = [Half::default(), Half::default()];
    let mut votes = [[0i32; 2]; 2];
    for part in &d.parts {
        let Some(h) = part_center(part).and_then(half) else {
            continue;
        };
        out[h].names.insert(part.spec.name.clone());
        out[h]
            .nets
            .extend(part.pins.iter().map(|p| p.net).filter(|&n| signal(n)));
        match winding(part) {
            1 => votes[h][0] += 1,
            -1 => votes[h][1] += 1,
            _ => {}
        }
    }
    for n in d.nails.iter().filter(|n| signal(n.net)) {
        if let Some(h) = half(n.pos) {
            out[h].nets.insert(n.net);
        }
    }
    for v in &d.vias {
        if let Some(h) = half(v.pos) {
            out[h].vias.push((v.pos, v.net));
        }
    }
    for (h, o) in out.iter_mut().enumerate() {
        let b = boxes[h].expanded(1.0);
        o.outline = d
            .outline
            .iter()
            .filter(|(p, q)| b.contains(*p) && b.contains(*q))
            .copied()
            .collect();
        o.outer = outer_layer(&pads.layers(d, copper, |p| half(p) == Some(h)));
        let [ccw, cw] = votes[h];
        o.winding = if ccw >= MIN_CHIPS && ccw >= 4 * cw {
            1
        } else if cw >= MIN_CHIPS && cw >= 4 * ccw {
            -1
        } else {
            0
        };
    }
    out
}

/// Vias of `from` that land on one of the same net in `onto`.
fn vias_landing(from: &[(Point, u32)], onto: &[(Point, u32)], place: &Placement) -> usize {
    let near = Near::new(onto.iter().copied());
    from.iter()
        .filter(|(p, net)| near.at(place.apply(*p)).any(|n| n == *net))
        .count()
}

/// Decides whether two halves belong together, and how. `split` is for
/// halves cut out of one outline, which need more proof; `seam` says that a
/// line is drawn between them.
fn judge(
    boxes: [Rect; 2],
    axis: Axis,
    halves: &[Half; 2],
    split: bool,
    seam: bool,
) -> Option<Pair> {
    let [a, b] = halves;
    let fewer = |x: usize, y: usize| x.min(y).max(1);
    if a.names.is_empty() || b.names.is_empty() {
        return None;
    }
    let repeated = a.names.intersection(&b.names).count();
    if repeated * 2 >= fewer(a.names.len(), b.names.len()) {
        return None;
    }
    let shared = a.nets.intersection(&b.nets).count();
    if shared == 0 || shared * 10 < fewer(a.nets.len(), b.nets.len()) {
        return None;
    }

    // Second half onto the first, mirrored and moved.
    let mirrored = Placement::mirrored(&boxes[1], &boxes[0], axis);
    let moved = Placement::moved(&boxes[1], &boxes[0]);
    let back = |m: bool| {
        if m {
            Placement::mirrored(&boxes[0], &boxes[1], axis)
        } else {
            Placement::moved(&boxes[0], &boxes[1])
        }
    };
    let enough_vias = a.vias.len() >= MIN_VIAS && b.vias.len() >= MIN_VIAS;
    let landing = |place: &Placement| {
        if enough_vias {
            vias_landing(&b.vias, &a.vias, place)
        } else {
            0
        }
    };
    let (via_mirror, via_move) = (landing(&mirrored), landing(&moved));
    let half_of_vias = fewer(a.vias.len(), b.vias.len()).div_ceil(2);
    let vias_say_mirror = via_mirror >= half_of_vias.max(1) && via_mirror >= 2 * via_move;
    let vias_say_move = via_move >= half_of_vias.max(1) && via_move >= 2 * via_mirror;
    let copper_differs = matches!((a.outer, b.outer), (Some(x), Some(y)) if x != y);

    let mirror = if split {
        let no_copper = a.outer.is_none() && b.outer.is_none() && !enough_vias;
        let proof = copper_differs || vias_say_mirror || (seam && no_copper);
        // Seen from their own sides, both halves count the same way round.
        if !proof || a.winding * b.winding < 0 {
            return None;
        }
        true
    } else {
        let fits = |m: bool, place: &Placement| {
            outline_fit(&b.outline, &a.outline, place) >= OUTLINE_FIT
                && outline_fit(&a.outline, &b.outline, &back(m)) >= OUTLINE_FIT
        };
        match (fits(true, &mirrored), fits(false, &moved)) {
            (true, false) => true,
            (false, true) => false,
            (false, false) => return None,
            (true, true) if vias_say_mirror => true,
            (true, true) if vias_say_move => false,
            (true, true) => match a.winding * b.winding {
                1 => true,
                -1 => false,
                _ => return None,
            },
        }
    };

    let top = match (a.outer, b.outer) {
        (Some(x), Some(y)) if x != y => usize::from(y < x),
        // Drawn through the board, the bottom half counts clockwise.
        _ if !mirror && a.winding * b.winding < 0 => usize::from(b.winding > 0),
        _ => 0,
    };
    let mut place = [Placement::moved(&boxes[0], &boxes[0]); 2];
    let bottom = 1 - top;
    place[bottom] = match (bottom, mirror) {
        (1, true) => mirrored,
        (1, false) => moved,
        (_, m) => back(m),
    };
    // A top half with clockwise chips means the whole sheet is mirrored.
    // Both halves have to agree on that.
    let expected = if mirror { 1 } else { -1 };
    if halves[top].winding == -1 && halves[bottom].winding == -expected {
        let turn = Placement::mirrored(&boxes[top], &boxes[top], axis);
        place = place.map(|p| p.then(&turn));
    }
    Some(Pair {
        boxes,
        axis,
        top,
        place,
        outer: [a.outer, b.outer],
        shared_vias: via_mirror.max(via_move),
    })
}

fn find_pairs(d: &mut Drawing, nets: &HashMap<u32, String>, copper: &HashSet<u32>) -> Vec<Pair> {
    if d.outline.len() > MAX_OUTLINE {
        return Vec::new();
    }
    let all = shapes(&d.outline);
    // Only outlines with parts in them; that leaves out holes and cutouts.
    let centers: Vec<Point> = d.parts.iter().filter_map(part_center).collect();
    let boards: Vec<Rect> = all
        .iter()
        .map(|s| s.bounds)
        .filter(|b| centers.iter().any(|&c| b.contains(c)))
        .take(MAX_SHAPES)
        .collect();
    let pads = Pads::new(d);

    let mut found: Vec<(usize, usize, Pair)> = Vec::new();
    for i in 0..boards.len() {
        for j in i + 1..boards.len() {
            let Some((axis, boxes)) = side_by_side(&boards[i], &boards[j]) else {
                continue;
            };
            let halves = read_halves(d, nets, copper, &pads, &boxes, axis);
            if let Some(pair) = judge(boxes, axis, &halves, false, false) {
                found.push((i, j, pair));
            }
        }
    }
    // A half that fits several others goes with the one it shares the most
    // vias with, if that settles it.
    let clear: Vec<Pair> = found
        .iter()
        .enumerate()
        .filter(|(n, (i, j, pair))| {
            !found.iter().enumerate().any(|(m, (k, l, other))| {
                m != *n
                    && (i == k || i == l || j == k || j == l)
                    && other.shared_vias >= pair.shared_vias
            })
        })
        .map(|(_, (_, _, pair))| pair.clone())
        .collect();
    if !found.is_empty() {
        // A frame round the sheet is not a board edge.
        let framed: HashSet<usize> = all
            .iter()
            .filter(|s| clear.iter().any(|p| encloses(&s.bounds, &p.span())))
            .flat_map(|s| s.pieces.iter().copied())
            .collect();
        let mut i = 0;
        d.outline.retain(|_| {
            i += 1;
            !framed.contains(&(i - 1))
        });
        return clear;
    }

    // Halves that share an edge.
    for whole in &boards {
        for axis in [Axis::X, Axis::Y] {
            if let Some(pair) = split(d, nets, copper, &pads, whole, axis) {
                return vec![pair];
            }
        }
    }
    Vec::new()
}

/// Tries to cut one outline in two halves that mirror each other, and cuts
/// the drawing's outline too if they turn out to be the sides of a board.
fn split(
    d: &mut Drawing,
    nets: &HashMap<u32, String>,
    copper: &HashSet<u32>,
    pads: &Pads,
    whole: &Rect,
    axis: Axis,
) -> Option<Pair> {
    let mid = whole.center();
    let (mut first, mut second) = (*whole, *whole);
    match axis {
        Axis::X => (first.max.x, second.min.x) = (mid.x, mid.x),
        Axis::Y => (first.min.y, second.max.y) = (mid.y, mid.y),
    }
    let boxes = [first, second];
    let inside = whole.expanded(1.0);
    let own: Vec<(Point, Point)> = d
        .outline
        .iter()
        .filter(|(p, q)| inside.contains(*p) && inside.contains(*q))
        .copied()
        .collect();
    let mirror = Placement::mirrored(whole, whole, axis);
    if outline_fit(&own, &own, &mirror) < OUTLINE_FIT {
        return None;
    }
    // Distance past the middle, and position along it.
    let past = |p: Point| match axis {
        Axis::X => p.x - mid.x,
        Axis::Y => mid.y - p.y,
    };
    let along = |p: Point| match axis {
        Axis::X => p.y,
        Axis::Y => p.x,
    };
    let on_seam = |(p, q): &(Point, Point)| past(*p).abs() <= 1.0 && past(*q).abs() <= 1.0;
    let drawn: f64 = own
        .iter()
        .filter(|s| on_seam(s))
        .map(|(p, q)| p.distance(*q))
        .sum();
    let length = match axis {
        Axis::X => whole.height(),
        Axis::Y => whole.width(),
    };
    let seam = drawn >= 0.5 * length;
    let halves = read_halves(d, nets, copper, pads, &boxes, axis);
    let pair = judge(boxes, axis, &halves, true, seam)?;

    // Keep the first half's outline and close it along the shared edge;
    // `apply` drops the second half's.
    let mut crossings: Vec<Point> = Vec::new();
    let mut outline = Vec::with_capacity(d.outline.len());
    for s in &d.outline {
        let (p, q) = *s;
        let (dp, dq) = (past(p), past(q));
        let ours = inside.contains(p) && inside.contains(q);
        if !ours || dp.max(dq) < -1.0 || dp.min(dq) > 1.0 {
            outline.push(*s);
        } else if !on_seam(s) {
            let t = if (dq - dp).abs() > 0.0 {
                (-dp / (dq - dp)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cut = Point::new(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t);
            crossings.push(cut);
            outline.extend([(p, cut), (cut, q)].into_iter().filter(|(p, q)| p != q));
        }
    }
    crossings.sort_by(|a, b| along(*a).total_cmp(&along(*b)));
    crossings.dedup_by(|a, b| a.distance(*b) <= 1.0);
    // The board touches the middle between every other pair of crossings.
    // Both halves get the edge, so either can be the one that is kept.
    for edge in crossings.chunks_exact(2) {
        outline.push((edge[0], edge[1]));
        outline.push((edge[0], edge[1]));
    }
    d.outline = outline;
    Some(pair)
}

/// Moves everything that belongs to a pair into place.
fn apply(d: &mut Drawing, pairs: &[Pair], copper: &HashSet<u32>) {
    // Outlines that belong to no pair keep what is in or near them.
    let spans: Vec<Rect> = pairs.iter().map(Pair::span).collect();
    let others: Vec<Rect> = shapes(&d.outline)
        .iter()
        .map(|s| s.bounds)
        .filter(|b| !spans.iter().any(|s| encloses(&s.expanded(1.0), b)))
        .take(MAX_SHAPES)
        .collect();
    let find = |p: Point| -> Option<(&Pair, usize)> {
        let (i, near) = spans
            .iter()
            .map(|s| distance_to(s, p))
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let mine = near <= 0.0 || others.iter().all(|o| distance_to(o, p) >= near);
        mine.then(|| (&pairs[i], pairs[i].half(p)))
    };

    for part in &mut d.parts {
        let Some((pair, h)) = part_center(part).and_then(find) else {
            continue;
        };
        let place = pair.place[h];
        part.spec.side = pair.side(h);
        part.spec.origin = part.spec.origin.map(|p| place.apply(p));
        for q in part.silk.iter_mut().flatten() {
            *q = place.apply(*q);
        }
        for pin in &mut part.pins {
            pin.pos = place.apply(pin.pos);
            pin.pad_angle = place.pad_angle(pin.pad_angle);
        }
    }
    for n in &mut d.nails {
        if let Some((pair, h)) = find(n.pos) {
            n.pos = pair.place[h].apply(n.pos);
            n.side = pair.side(h);
        }
    }
    for s in &mut d.silk {
        if let Some((pair, h)) = silk_anchor(s).and_then(find) {
            pair.place[h].silk(s);
            s.side = pair.side(h);
        }
    }

    // Vias and inner tracks may be drawn in both halves: keep one of each.
    // Positions are whole 1/10000 mil in the file, so this compares exactly.
    let key = |p: Point| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64);
    let mut seen = HashSet::new();
    d.vias.retain_mut(|v| {
        let Some((pair, h)) = find(v.pos) else {
            return true;
        };
        v.pos = pair.place[h].apply(v.pos);
        seen.insert((key(v.pos), v.net))
    });
    let mut seen = HashSet::new();
    d.tracks.retain_mut(|t| {
        if !copper.contains(&t.layer) {
            return true;
        }
        let mid = Point::new((t.a.x + t.b.x) / 2.0, (t.a.y + t.b.y) / 2.0);
        let Some((pair, h)) = find(mid) else {
            t.copper = Some(by_number(t.layer, copper, true));
            return true;
        };
        let outer = |s: Side| {
            Some(match s {
                Side::Bottom => CopperLayer::Bottom,
                _ => CopperLayer::Top,
            })
        };
        t.copper = if pair.outer[h] == Some(t.layer) {
            outer(pair.side(h))
        } else if pair.outer[1 - h] == Some(t.layer) {
            outer(pair.side(1 - h))
        } else {
            Some(
                match by_number(t.layer, copper, pair.outer[1 - pair.top].is_none()) {
                    // Another layer is already known to be the top one.
                    CopperLayer::Top if pair.outer[pair.top].is_some() => {
                        CopperLayer::Inner(t.layer as u16)
                    }
                    l => l,
                },
            )
        };
        let place = pair.place[h];
        (t.a, t.b) = (place.apply(t.a), place.apply(t.b));
        let (a, b) = (key(t.a), key(t.b));
        seen.insert((a.min(b), a.max(b), t.copper, t.net))
    });

    // The bottom outline was the same shape, so one copy is enough.
    let mut edges = HashSet::new();
    d.outline.retain_mut(|(a, b)| {
        let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let Some((pair, _)) = find(mid) else {
            return true;
        };
        if !pair.span().expanded(1.0).contains(mid) {
            return true;
        }
        let top = pair.boxes[pair.top].expanded(1.0);
        if !top.contains(*a) || !top.contains(*b) {
            return false;
        }
        let place = pair.place[pair.top];
        (*a, *b) = (place.apply(*a), place.apply(*b));
        let (p, q) = (key(*a), key(*b));
        edges.insert((p.min(q), p.max(q)))
    });
}

#[cfg(test)]
#[path = "xzz_fold_tests.rs"]
mod tests;
