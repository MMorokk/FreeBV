//! PADS PowerPCB / PADS Layout ASCII files (`.asc`).
//!
//! Read from the format description in the PADS "ASCII Format
//! Specification" and from the `*REMARK*` lines the exporter writes in
//! front of every section, which name each field. Supported:
//!
//! * `*PCB*`: units
//! * `*LINES*`: the board outline (items of type `BOARD`)
//! * `*VIA*`: via names, drill and size
//! * `*PARTDECAL*`: footprints, with terminals, pad stacks and outlines
//! * `*PARTTYPE*`: which decal each part type uses
//! * `*PART*`: placed parts, with rotation and mirroring
//! * `*ROUTE*` and `*NET*`: pin-to-net assignment and vias
//!
//! Files marked `BASIC` use database units of 1/38100 mil. Others use mils,
//! millimetres or inches as given by `UNITS` (and per decal by `I` or `M`).
//! +Y is up. A mirrored (bottom side) part is rotated first and then
//! mirrored in X around its origin.

use std::collections::HashMap;

use freebv_core::{
    BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind,
    TrackSpec, ViaSpec,
};

use crate::geom::{arc_sweep, segments, MM};
use crate::text::{decode_text, numbered_lines, parse_float};
use crate::{Board, Error, Format};

const F: Format = Format::Pads;

/// Basic database units per mil.
const BASIC_PER_MIL: f64 = 38100.0;

/// True if `bytes` look like a PADS ASCII file.
pub fn is_pads(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let head = &bytes[start..bytes.len().min(start + 64)];
    head.starts_with(b"!PADS-") || head.starts_with(b"*PADS-")
}

fn num(s: &str) -> Option<f64> {
    parse_float(s)
}

/// A line split into fields.
struct Line<'a> {
    f: Vec<&'a str>,
}

impl Line<'_> {
    fn n(&self, i: usize) -> Option<f64> {
        self.f.get(i).and_then(|s| num(s))
    }
}

/// Reads one section's lines in order.
struct Cursor<'a, 'b> {
    lines: &'b [Line<'a>],
    i: usize,
}

impl<'a, 'b> Cursor<'a, 'b> {
    fn next(&mut self) -> Option<&'b Line<'a>> {
        let l = self.lines.get(self.i)?;
        self.i += 1;
        Some(l)
    }

    fn skip(&mut self, n: usize) {
        self.i = (self.i + n).min(self.lines.len());
    }

    fn done(&self) -> bool {
        self.i >= self.lines.len()
    }
}

/// One drawn piece (line, polygon or circle) in local coordinates.
#[derive(Debug, Clone)]
struct Piece {
    kind: String,
    width: f64,
    points: Vec<Point>,
}

impl Piece {
    fn is_circle(&self) -> bool {
        self.kind.ends_with("CIR") || self.kind == "CIRCLE"
    }

    /// The piece as polylines. Circles are given by two opposite points.
    fn path(&self) -> Vec<Point> {
        if self.is_circle() && self.points.len() >= 2 {
            let (a, b) = (self.points[0], self.points[1]);
            let c = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            let mut pts = arc_sweep(c, a.distance(b) / 2.0, 0.0, 360.0);
            let first = pts[0];
            *pts.last_mut().unwrap() = first;
            return pts;
        }
        self.points.clone()
    }
}

/// Reads a piece header and its corner lines. Corner lines with arc data
/// (`X Y BEGINANGLE DELTAANGLE X1 Y1 X2 Y2`, angles in tenths of a degree,
/// box of the full circle) turn into arc points.
fn read_piece(c: &mut Cursor, header: &Line, scale: f64, origin: Point) -> Piece {
    let corners = header.n(1).unwrap_or(0.0).max(0.0) as usize;
    let width = header.n(2).unwrap_or(0.0) * scale;
    let mut points = Vec::new();
    for _ in 0..corners {
        let Some(l) = c.next() else { break };
        let (Some(x), Some(y)) = (l.n(0), l.n(1)) else {
            continue;
        };
        let p = Point::new(x * scale, y * scale) - origin;
        if let (Some(ab), Some(da), Some(x1), Some(y1), Some(x2), Some(y2)) =
            (l.n(2), l.n(3), l.n(4), l.n(5), l.n(6), l.n(7))
        {
            let center = Point::new((x1 + x2) / 2.0 * scale, (y1 + y2) / 2.0 * scale) - origin;
            let r = ((x2 - x1).abs() / 2.0) * scale;
            points.push(p);
            if r > 0.0 && da != 0.0 {
                points.extend(
                    arc_sweep(center, r, ab / 10.0, da / 10.0)
                        .into_iter()
                        .skip(1),
                );
            }
        } else {
            points.push(p);
        }
    }
    Piece {
        kind: header.f.first().copied().unwrap_or_default().to_owned(),
        width,
        points,
    }
}

/// One pad stack layer.
#[derive(Debug, Clone, Default)]
struct StackPad {
    size: f64,
    shape: String,
    /// Finger orientation and length, for `OF` and `RF` pads.
    fin_ori: f64,
    fin_len: f64,
}

#[derive(Debug, Clone, Default)]
struct Stack {
    /// Level -2: the side the part is mounted on.
    mounted: Option<StackPad>,
    /// Level 0: the opposite side.
    opposite: Option<StackPad>,
    drill: f64,
}

impl StackPad {
    fn shape(&self, angle: f64) -> Option<PadShape> {
        if self.size <= 0.0 {
            return None;
        }
        Some(match self.shape.as_str() {
            "S" => PadShape::Rect {
                width: self.size,
                height: self.size,
                rotation: angle,
            },
            "RF" if self.fin_len > 0.0 => PadShape::Rect {
                width: self.fin_len,
                height: self.size,
                rotation: angle + self.fin_ori,
            },
            "OF" if self.fin_len > 0.0 => PadShape::Oval {
                width: self.fin_len,
                height: self.size,
                rotation: angle + self.fin_ori,
            },
            _ => PadShape::Circle {
                radius: self.size / 2.0,
            },
        })
    }
}

fn read_stack(c: &mut Cursor, count: usize, scale: f64) -> Stack {
    let mut st = Stack::default();
    for _ in 0..count {
        let Some(l) = c.next() else { break };
        let (Some(level), Some(size), Some(shape)) = (l.n(0), l.n(1), l.f.get(2)) else {
            continue;
        };
        // Numbers after the shape, up to the plated flag.
        let rest: Vec<f64> = l.f[3..].iter().map_while(|s| num(s)).collect();
        let finger = matches!(*shape, "OF" | "RF");
        let pad = StackPad {
            size: size * scale,
            shape: (*shape).to_owned(),
            fin_ori: if finger {
                rest.first().copied().unwrap_or(0.0)
            } else {
                0.0
            },
            fin_len: if finger {
                rest.get(1).copied().unwrap_or(0.0) * scale
            } else {
                0.0
            },
        };
        // The drill is the last number of the line where it is given.
        let drill_at = if finger { 3 } else { 0 };
        if st.drill == 0.0 && rest.len() > drill_at {
            st.drill = rest[rest.len() - 1].max(0.0) * scale;
        }
        match level as i64 {
            -2 => st.mounted = Some(pad),
            0 => st.opposite = Some(pad),
            _ => {}
        }
    }
    st
}

#[derive(Debug, Clone, Default)]
struct PartType {
    decals: Vec<String>,
    pin_names: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct Decal {
    pieces: Vec<Piece>,
    /// (pin number, local position)
    terminals: Vec<(String, Point)>,
    /// Pad stacks by pin index (1-based); 0 is the default.
    stacks: HashMap<usize, Stack>,
}

/// Parses a PADS ASCII file.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);
    let raw = numbered_lines(&text);
    let first = raw.first().map(|l| l.1).unwrap_or_default();
    if !first.starts_with("!PADS-") && !first.starts_with("*PADS-") {
        return Err(Error::invalid(F, "missing !PADS- header"));
    }
    let basic = first.contains("-BASIC");

    // Split into sections. `*SIGNAL*` starts a block inside its section.
    let mut sections: Vec<(String, Vec<Line>)> = Vec::new();
    for &(_, t) in &raw[1..] {
        if t.starts_with("*REMARK*") {
            continue;
        }
        let f: Vec<&str> = t.split_whitespace().collect();
        if let Some(name) = f
            .first()
            .filter(|s| s.len() > 2 && s.starts_with('*') && s.ends_with('*'))
        {
            if *name != "*SIGNAL*" {
                sections.push((name.trim_matches('*').to_owned(), Vec::new()));
                continue;
            }
        }
        if let Some((_, lines)) = sections.last_mut() {
            lines.push(Line { f });
        }
    }
    fn section<'s, 'a>(
        sections: &'s [(String, Vec<Line<'a>>)],
        name: &'static str,
    ) -> impl Iterator<Item = &'s [Line<'a>]> {
        sections
            .iter()
            .filter(move |s| s.0 == name)
            .map(|s| &s.1[..])
    }

    // Units: basic, or mils / mm / inches.
    let unit_of = |code: i64| match code {
        1 => MM,
        2 => 1000.0,
        _ => 1.0,
    };
    let mut scale = 1.0;
    if basic {
        scale = 1.0 / BASIC_PER_MIL;
    } else if let Some(u) = section(&sections, "PCB")
        .flatten()
        .find(|l| l.f.first() == Some(&"UNITS"))
        .and_then(|l| l.n(1))
    {
        scale = unit_of(u as i64);
    }

    let mut b = BoardBuilder::new();

    // Board outline.
    for lines in section(&sections, "LINES") {
        let mut c = Cursor { lines, i: 0 };
        while let Some(h) = c.next() {
            let (Some(x), Some(y), Some(pieces)) = (h.n(2), h.n(3), h.n(4)) else {
                continue;
            };
            let texts = h.n(5).unwrap_or(0.0).max(0.0) as usize;
            let is_board = h.f.get(1) == Some(&"BOARD");
            let origin = Point::new(-x * scale, -y * scale);
            let mut segs = Vec::new();
            for _ in 0..pieces.max(0.0) as usize {
                let Some(ph) = c.next() else { break };
                let piece = read_piece(&mut c, ph, scale, origin);
                if is_board {
                    if piece.is_circle() {
                        b.add_outline_path(piece.path());
                    } else {
                        segs.extend(segments(&piece.points));
                    }
                }
            }
            for path in crate::bvr::chain_segments(segs) {
                b.add_outline_path(path);
            }
            c.skip(texts.saturating_mul(3));
        }
    }

    // Via definitions: name -> (drill, size).
    let mut vias: HashMap<String, (f64, f64)> = HashMap::new();
    for lines in section(&sections, "VIA") {
        let mut c = Cursor { lines, i: 0 };
        while let Some(h) = c.next() {
            let (Some(drill), Some(n)) = (h.n(1), h.n(2)) else {
                continue;
            };
            if h.f[0].parse::<f64>().is_ok() {
                continue;
            }
            let st = read_stack(&mut c, n.max(0.0) as usize, scale);
            let size = st.mounted.map(|p| p.size).unwrap_or(0.0);
            vias.insert(h.f[0].to_owned(), (drill * scale, size));
        }
    }

    // Decals.
    let mut decals: HashMap<String, Decal> = HashMap::new();
    for lines in section(&sections, "PARTDECAL") {
        let mut c = Cursor { lines, i: 0 };
        while !c.done() {
            let Some(h) = c.next() else { break };
            // NAME UNITS ORIX ORIY PIECES TERMINALS STACKS TEXT LABELS
            if h.f.len() < 9 || h.n(4).is_none() {
                continue;
            }
            let dscale = if basic {
                scale
            } else {
                match h.f[1] {
                    "M" => MM,
                    "I" => 1.0,
                    _ => scale,
                }
            };
            let count = |i: usize| h.n(i).unwrap_or(0.0).max(0.0) as usize;
            let (pieces, terminals, stacks, texts, labels) =
                (count(4), count(5), count(6), count(7), count(8));
            // The origin fields are not an offset of the decal geometry.
            let origin = Point::default();
            let mut d = Decal::default();
            for _ in 0..pieces {
                let Some(ph) = c.next() else { break };
                d.pieces.push(read_piece(&mut c, ph, dscale, origin));
            }
            // Texts and labels take three lines each (position, font,
            // string). Older files may differ, so find the first terminal.
            c.skip(texts.saturating_add(labels).saturating_mul(3));
            let is_terminal = |l: &Line| {
                l.f[0]
                    .strip_prefix('T')
                    .is_some_and(|r| r.is_empty() || num(r).is_some())
            };
            if terminals > 0 {
                let back =
                    c.i.saturating_sub(texts.saturating_add(labels).saturating_mul(3));
                if let Some(k) = (back..c.lines.len()).find(|&k| is_terminal(&c.lines[k])) {
                    c.i = k;
                }
            }
            for i in 0..terminals {
                let Some(t) = c.next() else { break };
                // `T-675000 0 ...`: the T may touch the first number.
                let first = t.f[0].trim_start_matches('T');
                let mut f: Vec<&str> = Vec::new();
                if !first.is_empty() {
                    f.push(first);
                }
                f.extend(&t.f[1..]);
                let (Some(x), Some(y)) = (
                    f.first().and_then(|s| num(s)),
                    f.get(1).and_then(|s| num(s)),
                ) else {
                    continue;
                };
                let number = f
                    .get(4)
                    .map(|s| (*s).to_owned())
                    .unwrap_or_else(|| (i + 1).to_string());
                d.terminals
                    .push((number, Point::new(x * dscale, y * dscale)));
            }
            for _ in 0..stacks {
                let Some(ph) = c.next() else { break };
                if ph.f.first() != Some(&"PAD") {
                    continue;
                }
                let (Some(pin), Some(n)) = (ph.n(1), ph.n(2)) else {
                    continue;
                };
                let st = read_stack(&mut c, n.max(0.0) as usize, dscale);
                d.stacks.insert(pin.max(0.0) as usize, st);
            }
            decals.insert(h.f[0].to_owned(), d);
        }
    }

    // Part types: decal names (alternates separated by ':') and optional
    // alphanumeric pin names, in terminal order.
    let mut types: HashMap<String, PartType> = HashMap::new();
    for lines in section(&sections, "PARTTYPE") {
        let mut i = 0;
        while i < lines.len() {
            let l = &lines[i];
            i += 1;
            let n = l.f.len();
            if n < 7 {
                continue;
            }
            let decals_of: Vec<String> = l.f[1].split(':').map(str::to_owned).collect();
            if !decals_of.iter().all(|a| decals.contains_key(a)) {
                continue;
            }
            // Counted from the end, as older files have one field more.
            let count = |k: usize| l.f[n - k].parse::<usize>().unwrap_or(0);
            let (gates, sigpins, pinnms) = (count(5), count(4), count(3));
            // Gate pin lists: `G swaptype pins`, then that many tokens.
            for _ in 0..gates {
                let Some(g) = lines.get(i) else { break };
                if g.f[0] != "G" {
                    break;
                }
                i += 1;
                let want =
                    g.f.get(2)
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(0);
                let mut got = 0;
                while got < want && i < lines.len() {
                    got += lines[i].f.len();
                    i += 1;
                }
            }
            i = (i + sigpins).min(lines.len());
            let mut pin_names = Vec::new();
            while pin_names.len() < pinnms && i < lines.len() {
                pin_names.extend(lines[i].f.iter().map(|s| (*s).to_owned()));
                i += 1;
            }
            types.insert(
                l.f[0].to_owned(),
                PartType {
                    decals: decals_of,
                    pin_names,
                },
            );
        }
    }

    // Nets: (part, pin) -> net, from *ROUTE* or *NET* signal blocks.
    let mut pin_nets: HashMap<(String, String), String> = HashMap::new();
    let mut tracks: Vec<TrackSpec> = Vec::new();
    let mut via_list: Vec<(Point, String, String)> = Vec::new();
    // Copper layers are numbered 1 (top) to MAXIMUMLAYER (bottom).
    let max_layer = section(&sections, "PCB")
        .flatten()
        .find(|l| l.f.first() == Some(&"MAXIMUMLAYER"))
        .and_then(|l| l.n(1))
        .filter(|n| *n >= 1.0)
        .unwrap_or(2.0) as u16;
    let copper = |n: f64| -> Option<CopperLayer> {
        let n = n as u16;
        match n {
            1 => Some(CopperLayer::Top),
            n if n == max_layer && n > 1 => Some(CopperLayer::Bottom),
            n if n > 1 && n < max_layer => Some(CopperLayer::Inner(n - 1)),
            _ => None,
        }
    };
    for name in ["ROUTE", "NET"] {
        for lines in section(&sections, name) {
            let mut net: Option<&str> = None;
            // The previous corner of the route being read: position, the
            // layer and width of the segment leaving it, and whether it
            // is an arc corner.
            let mut prev: Option<(Point, Option<CopperLayer>, f64, bool)> = None;
            for l in lines {
                if l.f[0] == "*SIGNAL*" {
                    net = l.f.get(1).copied();
                    prev = None;
                    continue;
                }
                let Some(net) = net else { continue };
                if num(l.f[0]).is_some() {
                    if let (true, Some(x), Some(y)) = (name == "ROUTE", l.n(0), l.n(1)) {
                        // Corner: X Y LAYER WIDTH FLAGS [ARCDIR/VIANAME] ...
                        // Arcs are left out rather than drawn straight.
                        let at = Point::new(x * scale, y * scale);
                        let arc = l.f.iter().skip(5).any(|s| *s == "CW" || *s == "CCW");
                        if let Some((from, Some(layer), width, false)) = prev {
                            if !arc && from.distance(at) > 1e-9 {
                                tracks.push(TrackSpec::new(from, at, width, layer).net(net));
                            }
                        }
                        let layer = l.n(2).and_then(copper);
                        let width = l.n(3).unwrap_or(0.0).max(0.0) * scale;
                        prev = Some((at, layer, width, arc));
                    }
                    // Route corner; a via name marks a via here.
                    if let (Some(x), Some(y)) = (l.n(0), l.n(1)) {
                        if let Some(v) = l.f.iter().skip(4).find(|s| vias.contains_key(**s)) {
                            via_list.push((
                                Point::new(x * scale, y * scale),
                                (*v).to_owned(),
                                net.to_owned(),
                            ));
                        }
                    }
                    continue;
                }
                prev = None;
                for tok in &l.f {
                    if tok.starts_with('.') {
                        continue;
                    }
                    if let Some((part, pin)) = tok.rsplit_once('.') {
                        if !part.is_empty() && !pin.is_empty() {
                            pin_nets
                                .entry((part.to_owned(), pin.to_owned()))
                                .or_insert_with(|| net.to_owned());
                        }
                    }
                }
            }
        }
    }

    // Parts.
    let mut parts_seen = 0usize;
    for lines in section(&sections, "PART") {
        let mut c = Cursor { lines, i: 0 };
        while let Some(h) = c.next() {
            // REFNM PTYPENM X Y ORI GLUE MIRROR ALT CLSTID CLSTATTR BROTHERID LABELS
            if h.f.len() < 7 {
                continue;
            }
            let (Some(x), Some(y)) = (h.n(2), h.n(3)) else {
                continue;
            };
            let labels = h.f.last().and_then(|s| s.parse::<usize>().ok());
            let ptype = h.f[1];
            let (type_name, decal_override) = match ptype.split_once('@') {
                Some((t, d)) => (t, Some(d)),
                None => (ptype, None),
            };
            let alt = h.n(7).unwrap_or(0.0).max(0.0) as usize;
            let ptype = types.get(type_name);
            let decal_name = decal_override.map(str::to_owned).or_else(|| {
                let alts = &ptype?.decals;
                alts.get(alt).or(alts.first()).cloned()
            });
            let pin_names = ptype.map(|t| &t.pin_names[..]).unwrap_or_default();
            let Some(decal) = decal_name.as_deref().and_then(|n| decals.get(n)) else {
                c.skip(labels.unwrap_or(0).saturating_mul(3));
                continue;
            };
            let mirror = h.f[6] == "M";
            let rot = h.n(4).unwrap_or(0.0);
            add_part(
                &mut b,
                h.f[0],
                decal_name.as_deref().unwrap_or_default(),
                decal,
                Point::new(x * scale, y * scale),
                rot,
                mirror,
                pin_names,
                &pin_nets,
            );
            parts_seen += 1;
            c.skip(labels.unwrap_or(0).saturating_mul(3));
        }
    }
    if parts_seen == 0 && !sections.iter().any(|s| s.0 == "PART") {
        return Err(Error::Parse {
            format: F,
            line: raw.last().map(|l| l.0).unwrap_or(0),
            message: "no *PART* section".into(),
        });
    }

    let mut seen = std::collections::HashSet::new();
    for (p, name, net) in via_list {
        let key = ((p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64);
        if !seen.insert(key) {
            continue;
        }
        let (drill, size) = vias.get(&name).copied().unwrap_or_default();
        b.add_via(ViaSpec {
            position: p,
            layers: None,
            side: None,
            net: Some(net),
            radius: (size > 0.0).then_some(size / 2.0),
            drill: (drill > 0.0).then_some(drill),
        });
    }
    for t in tracks {
        b.add_track(t);
    }

    Ok(b.finish())
}

#[allow(clippy::too_many_arguments)]
fn add_part(
    b: &mut BoardBuilder,
    name: &str,
    decal_name: &str,
    decal: &Decal,
    at: Point,
    rot: f64,
    mirror: bool,
    pin_names: &[String],
    pin_nets: &HashMap<(String, String), String>,
) {
    if decal.terminals.is_empty() {
        return;
    }
    let side = if mirror { Side::Bottom } else { Side::Top };
    let map = |p: Point| {
        let q = p.rotated(rot);
        at + if mirror { Point::new(-q.x, q.y) } else { q }
    };
    let angle = |a: f64| {
        let t = rot + a;
        (if mirror { -t } else { t }).rem_euclid(360.0)
    };
    let default_stack = decal.stacks.get(&0).cloned().unwrap_or_default();
    let stack_of = |i: usize| decal.stacks.get(&(i + 1)).unwrap_or(&default_stack);
    let through = (0..decal.terminals.len()).any(|i| stack_of(i).drill > 0.0);
    let part = b.add_part(PartSpec {
        name: name.to_owned(),
        side,
        mount: if through {
            Mount::ThroughHole
        } else {
            Mount::Smd
        },
        origin: Some(at),
        rotation: Some(rot),
        value: None,
        package: Some(decal_name.to_owned()).filter(|s| !s.is_empty()),
        outline: Vec::new(),
    });
    for (i, (number, local)) in decal.terminals.iter().enumerate() {
        let number = pin_names.get(i).unwrap_or(number);
        let st = stack_of(i);
        let mounted = st.mounted.as_ref().filter(|p| p.size > 0.0);
        let opposite = st.opposite.as_ref().filter(|p| p.size > 0.0);
        let (pin_side, pad) = if st.drill > 0.0 {
            (Side::Both, mounted.or(opposite))
        } else if let Some(p) = mounted {
            (side, Some(p))
        } else if let Some(p) = opposite {
            (side.flipped(), Some(p))
        } else {
            (side, None)
        };
        b.add_pin(
            part,
            PinSpec {
                number: number.clone(),
                name: None,
                position: map(*local),
                side: Some(pin_side),
                net: pin_nets.get(&(name.to_owned(), number.clone())).cloned(),
                radius: None,
                shape: pad.and_then(|p| p.shape(angle(0.0))),
                drill: (st.drill > 0.0).then_some(st.drill),
                probe: None,
            },
        );
    }
    for piece in &decal.pieces {
        // Copper, keepouts and other non-artwork pieces are skipped.
        if !matches!(piece.kind.as_str(), "OPEN" | "CLOSED" | "CIRCLE") {
            continue;
        }
        let pts: Vec<Point> = piece.path().into_iter().map(map).collect();
        b.add_silk(Silk {
            side,
            part: Some(part),
            width: piece.width,
            kind: SilkKind::Path(pts),
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small file in mils (not BASIC units).
    pub const SAMPLE: &str = "!PADS-POWERPCB-V9.0-MILS! DESIGN DATABASE ASCII FILE 1.0
*PCB*        GENERAL PARAMETERS OF THE PCB DESIGN
UNITS        0              2=Inches 1=Metric 0=Mils

*LINES*      LINES ITEMS
*REMARK* NAME TYPE XLOC YLOC PIECES TEXT SIGSTR
BRD1 BOARD 0 0 1 0
CLOSED 5 10 0
0 0
1000 0
1000 500
0 500
0 0

*VIA*  ITEMS
STANDARDVIA 12 3
-2 24 R
-1 24 R
0 24 R

*PARTDECAL*  ITEMS
R0603 I 0 0 1 2 1 0 1
OPEN 2 5 26
-30 20
30 20
VALUE 0 0 0 1 50 5 N LEFT DOWN
Regular <Romansim Stroke Font>
Ref.Des.
T-30 0 -30 0
T30 0 30 0
PAD 0 3
-2 30 RF 90.000 40 0 0
-1 0 R
0 0 R

HDR2 I 0 0 0 2 1 0 0
T0 0 0 0
T100 0 100 0
PAD 0 3
-2 60 S 35
-1 60 R
0 60 R

*PARTTYPE*   ITEMS
RES R0603 I RES 0 0 0 0 Y
CONN HDR2 I UND 0 0 0 0 Y

*PART*       ITEMS
R1 RES 200 200 90.000 U N 0 -1 0 -1 1
VALUE 0 0 0 1 50 5 N LEFT DOWN
Regular <Romansim Stroke Font>
Ref.Des.
J1 CONN 500 200 0.000 U M 0 -1 0 -1 0

*ROUTE*
*SIGNAL* GND 0 -2
R1.1 J1.1
200 170 1 10 0
300 300 1 10 0 STANDARDVIA
500 200 1 10 0
*SIGNAL* SDA 0 -2
R1.2 J1.2

*END*     OF ASCII OUTPUT FILE
";

    fn near(a: Point, x: f64, y: f64) -> bool {
        a.distance(Point::new(x, y)) < 1e-6
    }

    #[test]
    fn parses() {
        assert!(is_pads(SAMPLE.as_bytes()));
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        assert_eq!(board.parts.len(), 2);
        assert_eq!(board.nets.len(), 2);
        assert!(!board.outline_is_generated);
        assert_eq!(board.outline[0].len(), 5);

        let r1 = board.find_part("R1").unwrap();
        assert_eq!(board.part(r1).package.as_deref(), Some("R0603"));
        let p1 = board.find_pin(r1, "1").unwrap();
        assert!(near(board.pin(p1).position, 200.0, 170.0));
        assert_eq!(board.pin_net_name(p1), Some("GND"));
        assert!(matches!(
            board.pin(p1).shape,
            Some(PadShape::Rect { width, height, rotation })
                if width == 40.0 && height == 30.0 && rotation == 180.0
        ));

        // Mirrored: rotated, then mirrored in X.
        let j1 = board.find_part("J1").unwrap();
        assert_eq!(board.part(j1).side, Side::Bottom);
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        let p2 = board.find_pin(j1, "2").unwrap();
        assert!(near(board.pin(p2).position, 400.0, 200.0));
        assert_eq!(board.pin(p2).side, Side::Both);
        assert_eq!(board.pin(p2).drill, Some(35.0));
        assert_eq!(board.pin_net_name(p2), Some("SDA"));

        assert_eq!(board.vias.len(), 1);
        assert_eq!(board.vias[0].drill, Some(12.0));
        assert_eq!(board.vias[0].net, board.find_net("GND"));
        assert_eq!(board.silkscreen.len(), 1);
    }
}
