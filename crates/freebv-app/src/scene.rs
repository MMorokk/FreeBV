//! A loaded board plus everything the viewer derives from it once: pin
//! radii, part outlines (hulls for pin-only formats), hide heuristics,
//! board fill triangles and a spatial index for hit tests.

use std::path::PathBuf;

use freebv_core::{Board, NetId, PadShape, PartId, PinId, Point, Rect, Side, SilkKind};

/// Pin radius used when a part has a single pin and the file gives none.
const LONE_PIN_RADIUS: f64 = 12.0;

/// Why a part is a candidate for hiding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HideReason {
    Mechanical,
    AllUnconnected,
    AllGround,
    TooLarge,
    NotFitted,
}

impl HideReason {
    pub fn label(self) -> &'static str {
        match self {
            HideReason::Mechanical => "mechanical part",
            HideReason::AllUnconnected => "no pin is connected",
            HideReason::AllGround => "every pin is ground",
            HideReason::TooLarge => "larger than the size limit",
            HideReason::NotFitted => "not fitted (DNP)",
        }
    }
}

/// Which hide heuristics are switched on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HideRules {
    pub mechanical: bool,
    pub all_unconnected: bool,
    pub all_ground: bool,
    pub too_large: bool,
    pub not_fitted: bool,
    /// Size limit as a fraction of the board's bounding box area.
    pub max_area_fraction: f64,
}

/// A pad shape turned into board-coordinate polygons, ready to draw.
#[derive(Debug, Clone)]
pub struct PadGeom {
    /// Closed outline (first point not repeated).
    pub outline: Vec<Point>,
    /// Fill triangles. A single fan when the outline is convex.
    pub triangles: Vec<[Point; 3]>,
    pub convex: bool,
    /// Plain outline without rounded corners, for when the rounding is
    /// too small to see (fewer triangles zoomed out). Empty when `outline`
    /// has no rounding.
    pub sharp: Vec<Point>,
    /// Size of the rounded corners, board units.
    pub corner: f64,
    /// Where labels go, and the radius of the room there, when the pin's
    /// own position is not a good place (see [`PadShape::label_circle`]).
    pub label: Option<(Point, f64)>,
}

impl PadGeom {
    fn new(shape: &PadShape, center: Point) -> Option<PadGeom> {
        // A pad with no size (some files write a radius of -1) would draw
        // as a tiny inside-out polygon, and its anti-aliasing fringe then
        // shoots long streaks across the board.
        if shape.extent().partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let outline = shape.display_outline(center);
        if outline.len() < 3 {
            return None;
        }
        let convex = !matches!(shape, PadShape::Polygon(_)) || is_convex(&outline);
        let triangles = if convex {
            Vec::new()
        } else {
            ear_clip(&outline)
        };
        let (sharp, corner) = match *shape {
            PadShape::Rect { width, height, .. } if outline.len() > 4 => (
                shape.outline(center),
                width.min(height) * PadShape::G2_CORNER,
            ),
            _ => (Vec::new(), 0.0),
        };
        Some(PadGeom {
            outline,
            triangles,
            convex,
            sharp,
            corner,
            label: shape.label_circle().map(|(p, r)| (center + p, r)),
        })
    }
}

/// Viewer-side data for one part.
#[derive(Debug, Clone)]
pub struct PartInfo {
    /// Outline to draw: from the file, or a convex hull around the pads.
    pub outline: Vec<Point>,
    /// True when `outline` came from the file.
    pub outline_from_file: bool,
    /// Convex hull of `outline`, used for fill and hit tests.
    pub hull: Vec<Point>,
    pub bounds: Rect,
    /// Letter prefix of the reference designator (`C` for `C42`).
    pub prefix: String,
    pub mechanical: bool,
    pub all_unconnected: bool,
    pub all_ground: bool,
    pub area_fraction: f64,
    /// Number of pins, a common reason to show it in the UI.
    pub pin_count: usize,
    /// Left off the board: marked so in the file, or by its value.
    pub not_fitted: Option<freebv_core::NotFitted>,
}

impl PartInfo {
    pub fn hide_reason(&self, rules: &HideRules) -> Option<HideReason> {
        if rules.not_fitted && self.not_fitted.is_some() {
            Some(HideReason::NotFitted)
        } else if rules.mechanical && self.mechanical {
            Some(HideReason::Mechanical)
        } else if rules.all_unconnected && self.all_unconnected {
            Some(HideReason::AllUnconnected)
        } else if rules.all_ground && self.all_ground {
            Some(HideReason::AllGround)
        } else if rules.too_large && self.area_fraction > rules.max_area_fraction {
            Some(HideReason::TooLarge)
        } else {
            None
        }
    }
}

/// A uniform grid over the board for quick "what is near this point"
/// queries.
#[derive(Debug, Clone)]
pub struct Grid {
    origin: Point,
    cell: f64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(bounds: Rect, items: usize) -> Grid {
        let w = bounds.width().max(1.0);
        let h = bounds.height().max(1.0);
        // Aim for a handful of items per cell, capped so the grid stays small.
        let target_cells = (items as f64 / 4.0).clamp(1.0, 65_536.0);
        // A long thin board (or one stray pin far away) must not get
        // millions of cells along its length.
        let longest = w.max(h) / 65_536.0;
        let cell = ((w * h) / target_cells).sqrt().max(1.0).max(longest);
        let cols = ((w / cell).ceil() as usize).max(1);
        let rows = ((h / cell).ceil() as usize).max(1);
        Grid {
            origin: bounds.min,
            cell,
            cols,
            rows,
            cells: vec![Vec::new(); cols * rows],
        }
    }

    fn cell_range(&self, r: Rect) -> (usize, usize, usize, usize) {
        let c = |v: f64, n: usize| -> usize {
            if v <= 0.0 {
                0
            } else {
                ((v / self.cell) as usize).min(n - 1)
            }
        };
        (
            c(r.min.x - self.origin.x, self.cols),
            c(r.min.y - self.origin.y, self.rows),
            c(r.max.x - self.origin.x, self.cols),
            c(r.max.y - self.origin.y, self.rows),
        )
    }

    fn insert(&mut self, r: Rect, id: u32) {
        let (x0, y0, x1, y1) = self.cell_range(r);
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.cells[y * self.cols + x].push(id);
            }
        }
    }

    /// Ids whose cells touch `r`, each once, in ascending order.
    pub fn query(&self, r: Rect, out: &mut Vec<u32>) {
        self.query_cells(r, out);
        out.sort_unstable();
        out.dedup();
    }

    /// Ids in the cells `r` touches, in cell order. Each id appears once
    /// when every item was put in a single cell ([`Grid::insert_point`]).
    fn query_cells(&self, r: Rect, out: &mut Vec<u32>) {
        out.clear();
        let (x0, y0, x1, y1) = self.cell_range(r);
        for y in y0..=y1 {
            let row = y * self.cols;
            for cell in &self.cells[row + x0..=row + x1] {
                out.extend_from_slice(cell);
            }
        }
    }

    /// Puts an item in the one cell holding `p`.
    fn insert_point(&mut self, p: Point, id: u32) {
        self.insert(Rect { min: p, max: p }, id);
    }
}

/// A board ready to display.
pub struct Scene {
    pub board: Board,
    pub path: PathBuf,
    /// Name of the format the board was read as.
    pub format: String,
    pub bounds: Rect,
    /// Drawing radius of each pin, in mils. For shaped pads this is the
    /// equivalent radius (labels and markers are sized from it).
    pub pin_radius: Vec<f64>,
    /// Distance from each pin centre to the farthest point of its pad.
    pub pin_extent: Vec<f64>,
    pub max_pin_radius: f64,
    /// Pad shapes from the file, per pin.
    pub pads: Vec<Option<PadGeom>>,
    /// Drawing radius of each via, in mils.
    pub via_radius: Vec<f64>,
    /// Bounding box of each silkscreen item.
    pub silk_bounds: Vec<Rect>,
    /// Part texts on the silkscreen other than the reference designator
    /// (usually the value). CAD exports include them even where they sit
    /// on hidden fabrication layers, so they have their own layer toggle.
    pub silk_extra_text: Vec<bool>,
    pub parts: Vec<PartInfo>,
    /// Board fill as triangles (board coordinates), from the closed
    /// outline paths.
    pub fill_triangles: Vec<[Point; 3]>,
    /// Copper pours, cut into triangles when first drawn.
    pub pours: Vec<crate::pours::PourGeom>,
    pub ground: Vec<bool>,
    /// Per net: its name says "not connected" (see `Net::is_nc`).
    pub nc: Vec<bool>,
    /// Per net: the role its name suggests (see `Net::kind`).
    pub kinds: Vec<freebv_core::NetKind>,
    pub pins_top: usize,
    pub pins_bottom: usize,
    /// Every character board text can show (names, numbers, nets,
    /// silkscreen), so their glyphs can be rasterised ahead of a zoom.
    pub label_chars: String,
    /// Pins with a diode value from the board file.
    pub diode_pins: usize,
    pin_grid: Grid,
    part_grid: Grid,
    nail_grid: Grid,
    via_grid: Grid,
    track_grid: Grid,
}

/// Via radius when the file gives none: a typical 0.6 mm via pad.
pub const VIA_RADIUS: f64 = 12.0;

/// The distinct characters of every text drawn on the board, sorted.
fn label_chars(board: &Board) -> String {
    let mut seen = std::collections::BTreeSet::new();
    let mut add = |s: &str| seen.extend(s.chars().filter(|c| !c.is_whitespace()));
    for p in &board.parts {
        add(&p.name);
    }
    for p in &board.pins {
        add(&p.number);
        if let Some(n) = &p.name {
            add(n);
        }
    }
    for n in &board.nets {
        add(&n.name);
    }
    for s in &board.silkscreen {
        if let SilkKind::Text(t) = &s.kind {
            add(&t.text);
        }
    }
    seen.into_iter().collect()
}

impl Scene {
    pub fn new(board: Board, path: PathBuf, format: impl Into<String>) -> Scene {
        let bounds = board
            .bounds()
            .unwrap_or(Rect {
                min: Point::new(0.0, 0.0),
                max: Point::new(1000.0, 1000.0),
            })
            .expanded(1.0);
        let label_chars = label_chars(&board);
        let diode_pins = crate::diode::pin_count(&board);
        let pin_radius = pin_radii(&board);
        let pads: Vec<Option<PadGeom>> = board
            .pins
            .iter()
            .map(|p| p.shape.as_ref().and_then(|s| PadGeom::new(s, p.position)))
            .collect();
        let pin_extent: Vec<f64> = board
            .pins
            .iter()
            .zip(&pin_radius)
            .map(|(p, &r)| p.shape.as_ref().map_or(r, |s| s.extent().max(r)))
            .collect();
        let max_pin_radius = pin_extent.iter().copied().fold(1.0, f64::max);
        let board_area = (bounds.width() * bounds.height()).max(1.0);

        let ground: Vec<bool> = board.nets.iter().map(|n| n.is_ground()).collect();
        let nc: Vec<bool> = board.nets.iter().map(|n| n.is_nc()).collect();
        let kinds = board.nets.iter().map(|n| n.kind()).collect();
        let parts: Vec<PartInfo> = board
            .parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                let pid = PartId(i as u32);
                let pads = pad_hull(&board, pid, &pin_radius, &pads);
                let (outline, from_file) = if part.outline.len() >= 2
                    && plausible_outline(&part.outline, &pads, board_area)
                {
                    (part.outline.clone(), true)
                } else if pads.is_empty() {
                    (part.outline.clone(), !part.outline.is_empty())
                } else {
                    (pads, false)
                };
                let hull = if from_file {
                    convex_hull(outline.clone())
                } else {
                    outline.clone()
                };
                let bounds = Rect::from_points(outline.iter().copied())
                    .or_else(|| part.origin.map(|o| Rect { min: o, max: o }))
                    .unwrap_or(Rect {
                        min: Point::default(),
                        max: Point::default(),
                    });
                let nets: Vec<Option<NetId>> =
                    part.pins.iter().map(|&p| board.pin(p).net).collect();
                let all_unconnected = !nets.is_empty() && nets.iter().all(Option::is_none);
                let all_ground =
                    !nets.is_empty() && nets.iter().all(|n| n.is_some_and(|n| ground[n.index()]));
                PartInfo {
                    outline,
                    outline_from_file: from_file,
                    hull,
                    bounds,
                    prefix: part_prefix(&part.name).to_string(),
                    mechanical: is_mechanical(&part.name, part.pins.len()),
                    all_unconnected,
                    all_ground,
                    area_fraction: bounds.width() * bounds.height() / board_area,
                    pin_count: part.pins.len(),
                    not_fitted: part.not_fitted(),
                }
            })
            .collect();

        // Pins go in the cell of their centre only, and queries grow by
        // the largest pad instead: no id is listed twice, so a query needs
        // no sort or dedup. Zoomed out on a big board that sort was half
        // the cost of drawing the pins.
        let mut pin_grid = Grid::new(bounds, board.pins.len());
        for (i, pin) in board.pins.iter().enumerate() {
            pin_grid.insert_point(pin.position, i as u32);
        }
        let mut part_grid = Grid::new(bounds, board.parts.len());
        for (i, info) in parts.iter().enumerate() {
            part_grid.insert(info.bounds, i as u32);
        }
        let mut nail_grid = Grid::new(bounds, board.nails.len());
        for (i, nail) in board.nails.iter().enumerate() {
            let p = nail.position;
            nail_grid.insert(Rect { min: p, max: p }.expanded(NAIL_RADIUS), i as u32);
        }

        let via_radius: Vec<f64> = board
            .vias
            .iter()
            .map(|v| match v.radius {
                Some(r) if r.is_finite() && r > 0.1 => r,
                _ => v.drill.map_or(VIA_RADIUS, |d| (d * 0.9).max(d / 2.0 + 2.0)),
            })
            .collect();
        let mut via_grid = Grid::new(bounds, board.vias.len());
        for (i, via) in board.vias.iter().enumerate() {
            let p = via.position;
            via_grid.insert(Rect { min: p, max: p }.expanded(via_radius[i]), i as u32);
        }
        let mut track_grid = Grid::new(bounds, board.tracks.len());
        for (i, t) in board.tracks.iter().enumerate() {
            if let Some(r) = Rect::from_points([t.start, t.end]) {
                track_grid.insert(r.expanded(t.width / 2.0), i as u32);
            }
        }
        let silk_bounds = board.silkscreen.iter().map(silk_bounds).collect();
        let silk_extra_text = board
            .silkscreen
            .iter()
            .map(|silk| match (&silk.kind, silk.part) {
                (SilkKind::Text(t), Some(p)) => t.text.trim() != board.part(p).name,
                _ => false,
            })
            .collect();

        let fill_triangles = board_fill(&board);
        let pins_top = board.pins.iter().filter(|p| p.side == Side::Top).count();
        let pins_bottom = board.pins.iter().filter(|p| p.side == Side::Bottom).count();

        let pours = board.pours.iter().map(|_| Default::default()).collect();

        Scene {
            board,
            path,
            format: format.into(),
            bounds,
            pin_radius,
            pin_extent,
            max_pin_radius,
            pads,
            via_radius,
            silk_bounds,
            silk_extra_text,
            parts,
            fill_triangles,
            pours,
            ground,
            nc,
            kinds,
            pins_top,
            pins_bottom,
            label_chars,
            diode_pins,
            pin_grid,
            part_grid,
            nail_grid,
            via_grid,
            track_grid,
        }
    }

    pub fn is_ground(&self, net: Option<NetId>) -> bool {
        net.is_some_and(|n| self.ground[n.index()])
    }

    /// No net at all, or a net named like "not connected" (`NC_*`, ...).
    pub fn is_nc(&self, net: Option<NetId>) -> bool {
        net.is_none_or(|n| self.nc[n.index()])
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// Pins whose pads may touch `r` (a superset: callers test the pads),
    /// each once, in no particular order.
    pub fn pins_in(&self, r: Rect, out: &mut Vec<u32>) {
        self.pin_grid
            .query_cells(r.expanded(self.max_pin_radius), out);
    }

    /// Parts whose bounds touch `r`.
    pub fn parts_in(&self, r: Rect, out: &mut Vec<u32>) {
        self.part_grid.query(r, out);
    }

    pub fn nails_in(&self, r: Rect, out: &mut Vec<u32>) {
        self.nail_grid.query(r, out);
    }

    pub fn vias_in(&self, r: Rect, out: &mut Vec<u32>) {
        self.via_grid.query(r, out);
    }

    /// Copper track pieces whose bounds touch `r`.
    pub fn tracks_in(&self, r: Rect, out: &mut Vec<u32>) {
        self.track_grid.query(r, out);
    }

    /// The via under `p` on a side visible from `view`, nearest first.
    /// Buried vias only count when `buried` ones are shown.
    pub fn via_at(&self, p: Point, view: Side, slack: f64, buried: bool) -> Option<usize> {
        let mut ids = Vec::new();
        self.vias_in(Rect { min: p, max: p }.expanded(slack), &mut ids);
        ids.into_iter()
            .map(|i| i as usize)
            .filter_map(|i| {
                let v = &self.board.vias[i];
                let d = v.position.distance(p);
                (v.side.visible_from(view)
                    && (buried || !v.is_buried())
                    && d <= self.via_radius[i] + slack)
                    .then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// The pin under `p` on a side visible from `view`, nearest first.
    pub fn pin_at(
        &self,
        p: Point,
        view: Side,
        slack: f64,
        accept: impl Fn(PinId) -> bool,
    ) -> Option<PinId> {
        let mut ids = Vec::new();
        self.pins_in(Rect { min: p, max: p }.expanded(slack), &mut ids);
        ids.into_iter()
            .map(PinId)
            .filter(|&id| self.board.pin(id).side.visible_from(view) && accept(id))
            .filter_map(|id| {
                let pin = self.board.pin(id);
                let d = pin.position.distance(p);
                let inside = match &pin.shape {
                    Some(shape) => shape.contains(pin.position, p),
                    None => false,
                };
                (inside || d <= self.pin_radius[id.index()] + slack).then_some((id, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// The smallest part whose hull contains `p`, on a side visible from
    /// `view`.
    pub fn part_at(&self, p: Point, view: Side, accept: impl Fn(PartId) -> bool) -> Option<PartId> {
        let mut ids = Vec::new();
        self.parts_in(Rect { min: p, max: p }, &mut ids);
        ids.into_iter()
            .map(PartId)
            .filter(|&id| self.board.part(id).side.visible_from(view) && accept(id))
            .filter(|&id| {
                let info = &self.parts[id.index()];
                info.bounds.contains(p) && point_in_convex(&info.hull, p)
            })
            .min_by(|&a, &b| {
                let area = |id: PartId| {
                    let b = self.parts[id.index()].bounds;
                    b.width() * b.height()
                };
                area(a).total_cmp(&area(b))
            })
    }

    pub fn nail_at(&self, p: Point, view: Side, slack: f64) -> Option<usize> {
        let mut ids = Vec::new();
        self.nails_in(Rect { min: p, max: p }.expanded(slack), &mut ids);
        ids.into_iter()
            .map(|i| i as usize)
            .filter(|&i| {
                let n = &self.board.nails[i];
                n.side.visible_from(view) && n.position.distance(p) <= NAIL_RADIUS + slack
            })
            .min_by(|&a, &b| {
                let d = |i: usize| self.board.nails[i].position.distance(p);
                d(a).total_cmp(&d(b))
            })
    }

    /// Side with more pins, for auto-flip on load.
    pub fn busier_side(&self) -> Side {
        if self.pins_bottom > self.pins_top {
            Side::Bottom
        } else {
            Side::Top
        }
    }

    /// Two-pin parts on `net` and the net on their other pin. These are the
    /// "links" (series resistors, inductors, fuses) shown in the info panel.
    pub fn links_on_net(&self, net: NetId) -> Vec<(PartId, Option<NetId>)> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for &pin in &self.board.net(net).pins {
            let part_id = self.board.pin(pin).part;
            let part = self.board.part(part_id);
            if part.pins.len() != 2 {
                continue;
            }
            let other = part.pins.iter().copied().find(|&p| p != pin);
            let other_net = other.and_then(|p| self.board.pin(p).net);
            if other_net == Some(net) {
                continue;
            }
            if seen.insert(part_id) {
                out.push((part_id, other_net));
            }
        }
        out
    }

    /// Nets one two-pin part away from `net`, ground excluded.
    pub fn associated_nets(&self, net: NetId) -> Vec<NetId> {
        let mut out: Vec<NetId> = self
            .links_on_net(net)
            .into_iter()
            .filter_map(|(_, n)| n)
            .filter(|&n| !self.ground[n.index()] && !self.nc[n.index()])
            .collect();
        out.sort_by(|a, b| self.board.net(*a).name.cmp(&self.board.net(*b).name));
        out.dedup();
        out
    }
}

/// Radius used when drawing a test point, in mils.
pub const NAIL_RADIUS: f64 = 10.0;

/// The letters before the first digit of a reference designator.
pub fn part_prefix(name: &str) -> &str {
    let end = name
        .char_indices()
        .find(|(_, c)| c.is_ascii_digit())
        .map(|(i, _)| i)
        .unwrap_or(name.len());
    &name[..end]
}

/// Heuristic for heatsinks, brackets, screw holes, shields and fiducials.
pub fn is_mechanical(name: &str, pins: usize) -> bool {
    let n = name.to_ascii_uppercase();
    let prefix = part_prefix(&n);
    const PREFIXES: [&str; 14] = [
        "MH", "HS", "SH", "SHIELD", "BRKT", "BRACKET", "STANDOFF", "SCREW", "FID", "MTG", "HOLE",
        "SPRING", "EMI", "MK",
    ];
    const WORDS: [&str; 7] = [
        "HEATSINK", "BRACKET", "SHIELD", "SCREW", "STANDOFF", "FIDUCIAL", "MOUNT",
    ];
    PREFIXES.contains(&prefix) || WORDS.iter().any(|w| n.contains(w)) || pins == 0
}

/// Radius of each pin: from the file when given, otherwise from the spacing
/// to the nearest pin of the same part.
fn pin_radii(board: &Board) -> Vec<f64> {
    let mut radii = vec![LONE_PIN_RADIUS; board.pins.len()];
    for part in &board.parts {
        let mut pts: Vec<(Point, usize)> = part
            .pins
            .iter()
            .map(|&id| (board.pin(id).position, id.index()))
            .collect();
        let spacing = min_spacing(&mut pts);
        let fallback = match spacing {
            Some(d) => (d * 0.4).clamp(2.0, 40.0),
            None => LONE_PIN_RADIUS,
        };
        for (_, idx) in pts {
            radii[idx] = match board.pins[idx].radius {
                Some(r) if r.is_finite() && r > 0.1 => r,
                _ => fallback,
            };
        }
    }
    radii
}

/// Smallest non-zero distance between any two of `pts` (sorts them by x).
fn min_spacing(pts: &mut [(Point, usize)]) -> Option<f64> {
    pts.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mut best = f64::INFINITY;
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            let dx = pts[j].0.x - pts[i].0.x;
            if dx >= best {
                break;
            }
            let d = pts[i].0.distance(pts[j].0);
            if d > 0.01 && d < best {
                best = d;
            }
        }
    }
    best.is_finite().then_some(best)
}

/// Some exporters write part rectangles that have nothing to do with the
/// pads (wrong units or sign). A file outline is used only when it holds the
/// pads and is not wildly bigger than them.
fn plausible_outline(outline: &[Point], pads: &[Point], board_area: f64) -> bool {
    let Some(o) = Rect::from_points(outline.iter().copied()) else {
        return false;
    };
    let Some(p) = Rect::from_points(pads.iter().copied()) else {
        return true;
    };
    let slack = p.width().max(p.height()) * 0.5 + 10.0;
    let holds_pads = o.expanded(slack).contains(p.min) && o.expanded(slack).contains(p.max);
    let o_area = o.width() * o.height();
    let p_area = p.width() * p.height();
    holds_pads && o_area <= p_area * 16.0 + 40_000.0 && o_area <= board_area * 0.5
}

/// Convex hull around the pads of a part (each pad as its shape from the
/// file, or else as a square).
fn pad_hull(board: &Board, part: PartId, radii: &[f64], pads: &[Option<PadGeom>]) -> Vec<Point> {
    let mut pts = Vec::new();
    for &pin in &board.part(part).pins {
        if let Some(g) = &pads[pin.index()] {
            pts.extend(g.outline.iter().copied());
            continue;
        }
        let c = board.pin(pin).position;
        let r = radii[pin.index()] * 1.25;
        pts.push(Point::new(c.x - r, c.y - r));
        pts.push(Point::new(c.x + r, c.y - r));
        pts.push(Point::new(c.x + r, c.y + r));
        pts.push(Point::new(c.x - r, c.y + r));
    }
    convex_hull(pts)
}

/// Andrew's monotone chain. Returns the hull counter-clockwise, without
/// repeating the first point.
pub fn convex_hull(mut pts: Vec<Point>) -> Vec<Point> {
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    fn cross(o: Point, a: Point, b: Point) -> f64 {
        (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
    }
    let mut lower: Vec<Point> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Point> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// True if `p` is inside (or on) the counter-clockwise convex polygon.
pub fn point_in_convex(poly: &[Point], p: Point) -> bool {
    match poly.len() {
        0 => false,
        1 => poly[0].distance(p) < 1.0,
        2 => {
            // Degenerate hull: treat as a thin segment.
            let (a, b) = (poly[0], poly[1]);
            let ab = b - a;
            let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / (ab.x * ab.x + ab.y * ab.y))
                .clamp(0.0, 1.0);
            Point::new(a.x + ab.x * t, a.y + ab.y * t).distance(p) < 5.0
        }
        n => (0..n).all(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % n];
            (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x) >= -1e-9
        }),
    }
}

/// Triangulates every closed outline path. Paths inside another path are
/// treated as cut-outs and left out of the fill.
fn board_fill(board: &Board) -> Vec<[Point; 3]> {
    let closed: Vec<Vec<Point>> = board
        .outline
        .iter()
        .filter_map(|path| {
            let mut p = path.clone();
            if p.len() >= 2 && p[0].distance(p[p.len() - 1]) < 0.5 {
                p.pop();
            }
            p.dedup();
            (p.len() >= 3).then_some(p)
        })
        .collect();
    let mut tris = Vec::new();
    for (i, path) in closed.iter().enumerate() {
        let inside_other = closed.iter().enumerate().any(|(j, other)| {
            j != i && point_in_polygon(other, path[0]) && area(other).abs() > area(path).abs()
        });
        if inside_other {
            continue;
        }
        tris.extend(ear_clip(path));
    }
    tris
}

fn area(poly: &[Point]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % n];
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

/// Bounding box of a silkscreen item. Text gets a generous box from its
/// height and length, since the exact glyph extent is up to the renderer.
fn silk_bounds(silk: &freebv_core::Silk) -> Rect {
    let empty = Rect {
        min: Point::default(),
        max: Point::default(),
    };
    match &silk.kind {
        SilkKind::Path(p) => Rect::from_points(p.iter().copied()).unwrap_or(empty),
        SilkKind::Circle { center, radius } => Rect {
            min: *center,
            max: *center,
        }
        .expanded(*radius),
        SilkKind::Text(t) => {
            let half = t.height * (t.text.chars().count() as f64 * 0.4 + 0.5);
            Rect {
                min: t.position,
                max: t.position,
            }
            .expanded(half)
        }
    }
}

/// True if the polygon turns the same way at every corner.
fn is_convex(poly: &[Point]) -> bool {
    let n = poly.len();
    let mut sign = 0.0;
    for i in 0..n {
        let (a, b, c) = (poly[i], poly[(i + 1) % n], poly[(i + 2) % n]);
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross.abs() < 1e-9 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// Even-odd point in polygon test.
pub fn point_in_polygon(poly: &[Point], p: Point) -> bool {
    let n = poly.len();
    let mut inside = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Ear clipping triangulation of a simple polygon. Gives up (returning what
/// it has) on self-intersecting input instead of looping forever.
fn ear_clip(poly: &[Point]) -> Vec<[Point; 3]> {
    let mut idx: Vec<usize> = (0..poly.len()).collect();
    if area(poly) < 0.0 {
        idx.reverse();
    }
    let mut out = Vec::with_capacity(poly.len().saturating_sub(2));
    let cross =
        |a: Point, b: Point, c: Point| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let mut guard = 0;
    while idx.len() > 3 && guard < poly.len() * poly.len() + 16 {
        guard += 1;
        let n = idx.len();
        let mut clipped = false;
        for i in 0..n {
            let (ia, ib, ic) = (idx[(i + n - 1) % n], idx[i], idx[(i + 1) % n]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            if cross(a, b, c) <= 1e-12 {
                continue;
            }
            let contains_other = idx.iter().any(|&k| {
                if k == ia || k == ib || k == ic {
                    return false;
                }
                let p = poly[k];
                cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
            });
            if contains_other {
                continue;
            }
            out.push([a, b, c]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            // Collinear leftovers or a self-intersecting outline.
            break;
        }
    }
    if idx.len() == 3 {
        out.push([poly[idx[0]], poly[idx[1]], poly[idx[2]]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_thin_board_gets_a_small_grid() {
        let long = Rect {
            min: Point::new(0.0, 0.0),
            max: Point::new(1e7, 1.0),
        };
        assert!(Grid::new(long, 1_000_000).cells.len() <= 65_536 * 2);
    }

    #[test]
    fn shaped_pads_vias_and_hits() {
        use freebv_core::{BoardBuilder, PartSpec, PinSpec, ViaSpec};
        let mut b = BoardBuilder::new();
        let u = b.add_part(PartSpec::new("U1", Side::Top));
        b.add_pin(
            u,
            PinSpec {
                net: Some("A".into()),
                shape: Some(PadShape::Rect {
                    width: 80.0,
                    height: 10.0,
                    rotation: 0.0,
                }),
                ..PinSpec::at(Point::new(0.0, 0.0))
            },
        );
        b.add_pin(u, PinSpec::at(Point::new(0.0, 100.0)).net("B"));
        b.add_via(ViaSpec {
            position: Point::new(200.0, 0.0),
            net: Some("A".into()),
            drill: Some(10.0),
            ..Default::default()
        });
        // An L-shaped (concave) pad gets triangles.
        b.add_pin(
            u,
            PinSpec {
                shape: Some(PadShape::Polygon(vec![
                    Point::new(0.0, 0.0),
                    Point::new(20.0, 0.0),
                    Point::new(20.0, 10.0),
                    Point::new(10.0, 10.0),
                    Point::new(10.0, 20.0),
                    Point::new(0.0, 20.0),
                ])),
                ..PinSpec::at(Point::new(100.0, 100.0))
            },
        );
        let inner = freebv_core::CopperLayer::Inner;
        b.add_via(ViaSpec {
            position: Point::new(300.0, 0.0),
            layers: Some((inner(1), inner(2))),
            ..Default::default()
        });
        let scene = Scene::new(b.finish(), PathBuf::from("t"), "GenCAD");

        // The equivalent radius is 5, but the pad reaches out to x = 40.
        assert_eq!(scene.pin_radius[0], 5.0);
        assert!(scene.pin_extent[0] > 40.0);
        let hit = scene.pin_at(Point::new(38.0, 2.0), Side::Top, 0.0, |_| true);
        assert_eq!(hit, Some(PinId(0)));
        assert_eq!(
            scene.pin_at(Point::new(0.0, 8.0), Side::Top, 0.0, |_| true),
            None
        );
        // The part hull covers the whole rectangle.
        assert!(point_in_convex(&scene.parts[0].hull, Point::new(39.0, 0.0)));

        let g = scene.pads[2].as_ref().unwrap();
        assert!(!g.convex);
        assert_eq!(g.triangles.len(), 4);
        assert!(scene.pads[1].is_none());

        assert_eq!(
            scene.via_at(Point::new(203.0, 0.0), Side::Top, 0.0, false),
            Some(0)
        );
        assert_eq!(
            scene.via_at(Point::new(203.0, 0.0), Side::Bottom, 0.0, false),
            Some(0)
        );
        assert_eq!(
            scene.via_at(Point::new(260.0, 0.0), Side::Top, 0.0, false),
            None
        );
        assert!(scene.via_radius[0] > 5.0);
        // The buried via only takes clicks when it is shown.
        let buried = |shown| scene.via_at(Point::new(300.0, 0.0), Side::Top, 0.0, shown);
        assert_eq!((buried(false), buried(true)), (None, Some(1)));
    }

    #[test]
    fn pads_without_a_size_are_not_drawn_as_shapes() {
        let c = Point::new(10.0, 10.0);
        assert!(PadGeom::new(&PadShape::Circle { radius: -1.0 }, c).is_none());
        assert!(PadGeom::new(&PadShape::Circle { radius: 0.0 }, c).is_none());
        assert!(PadGeom::new(&PadShape::Circle { radius: f64::NAN }, c).is_none());
        assert!(PadGeom::new(&PadShape::Circle { radius: 5.0 }, c).is_some());
    }

    #[test]
    fn prefixes() {
        assert_eq!(part_prefix("C42"), "C");
        assert_eq!(part_prefix("U7000"), "U");
        assert_eq!(part_prefix("TP"), "TP");
        assert_eq!(part_prefix("12"), "");
    }

    #[test]
    fn mechanical_heuristic() {
        assert!(is_mechanical("MH1", 1));
        assert!(is_mechanical("HS2", 4));
        assert!(is_mechanical("CPU_HEATSINK", 3));
        assert!(!is_mechanical("C1", 2));
        assert!(!is_mechanical("U12", 64));
    }

    #[test]
    fn hull_and_inside() {
        let hull = convex_hull(vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(5.0, 5.0),
            Point::new(10.0, 10.0),
            Point::new(0.0, 10.0),
        ]);
        assert_eq!(hull.len(), 4);
        assert!(point_in_convex(&hull, Point::new(5.0, 5.0)));
        assert!(!point_in_convex(&hull, Point::new(11.0, 5.0)));
    }

    #[test]
    fn ear_clip_concave() {
        // An L shape: area 3 units.
        let l = [
            Point::new(0.0, 0.0),
            Point::new(2.0, 0.0),
            Point::new(2.0, 1.0),
            Point::new(1.0, 1.0),
            Point::new(1.0, 2.0),
            Point::new(0.0, 2.0),
        ];
        let tris = ear_clip(&l);
        assert_eq!(tris.len(), 4);
        let total: f64 = tris.iter().map(|t| area(t).abs()).sum();
        assert!((total - 3.0).abs() < 1e-9);
    }

    #[test]
    fn outline_sanity() {
        let pads = vec![
            Point::new(0.0, 0.0),
            Point::new(100.0, 0.0),
            Point::new(100.0, 50.0),
            Point::new(0.0, 50.0),
        ];
        let body = Rect {
            min: Point::new(-20.0, -40.0),
            max: Point::new(120.0, 90.0),
        }
        .to_path();
        assert!(plausible_outline(&body, &pads, 1e7));
        let wild = Rect {
            min: Point::new(-5000.0, -5000.0),
            max: Point::new(5000.0, 5000.0),
        }
        .to_path();
        assert!(!plausible_outline(&wild, &pads, 1e9));
        let elsewhere = Rect {
            min: Point::new(900.0, 900.0),
            max: Point::new(1000.0, 950.0),
        }
        .to_path();
        assert!(!plausible_outline(&elsewhere, &pads, 1e7));
    }

    #[test]
    fn spacing() {
        let mut pts = vec![
            (Point::new(0.0, 0.0), 0),
            (Point::new(50.0, 0.0), 1),
            (Point::new(100.0, 0.0), 2),
        ];
        assert_eq!(min_spacing(&mut pts), Some(50.0));
    }
}
