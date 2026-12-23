//! GenCAD 1.4, a public CAD exchange format exported by most EDA tools.
//!
//! The file is a set of `$SECTION` ... `$ENDSECTION` blocks of keyword lines.
//! FreeBV reads:
//!
//! * `$HEADER`: `UNITS` (INCH, THOU, MM, MM100, USER n, USERCM n, USERMM n)
//! * `$BOARD`: `LINE`, `ARC`, `CIRCLE`, `RECTANGLE` for the outline
//! * `$PADS`: `PAD name type drill` followed by the pad's `CIRCLE`,
//!   `RECTANGLE`, `LINE` and `ARC` primitives, giving the copper shape
//! * `$PADSTACKS`: `PADSTACK name drill` followed by `PAD pad layer rot
//!   mirror` lines; the top (or first copper) layer's pad is used
//! * `$SHAPES`: footprints, with `PIN name pad x y layer rot mirror`,
//!   `INSERT` (SMD or TH) and `LINE`/`ARC`/`CIRCLE`/`RECTANGLE` artwork,
//!   which becomes the part's silkscreen (and its body outline)
//! * `$COMPONENTS`: `COMPONENT`, `PLACE`, `LAYER`, `ROTATION`,
//!   `SHAPE name [MIRRORX|MIRRORY|0] [FLIP|0]`, `DEVICE`, and
//!   `TEXT x y size rot mirror layer "text" ...` on silkscreen layers
//! * `$DEVICES`: `VALUE` and `PACKAGE` for each device
//! * `$SIGNALS`: `SIGNAL name` then `NODE component pin`
//! * `$ROUTES`: `ROUTE name` then `VIA padstack x y layer drill ...`
//!
//! Pin positions are `place + rotate(mirror(local), rotation)`. `MIRRORX`
//! mirrors about the X axis (negates Y) and `MIRRORY` about the Y axis
//! (negates X). Pad shapes, artwork and text go through the same transform.
//! Tracks and test pins are not read yet.

use std::collections::HashMap;

use freebv_core::{
    Board, BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk,
    SilkKind, SilkText, TrackSpec, ViaSpec,
};

use crate::bvr::chain_segments;
use crate::text::{contains, decode_text, numbered_lines, parse_float};
use crate::{Error, Format};

const F: Format = Format::GenCad;

pub fn is_gencad(bytes: &[u8]) -> bool {
    contains(bytes, b"$HEADER") && contains(bytes, b"GENCAD")
}

/// Splits a line into tokens, keeping double-quoted strings together.
fn tokenize(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut s = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                s.push(c);
            }
            out.push(s);
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                s.push(c);
                chars.next();
            }
            out.push(s);
        }
    }
    out
}

/// Text after the keyword, unquoted. Used for names that may hold spaces.
fn rest_of_line<'a>(line: &'a str, keyword: &str) -> &'a str {
    line.get(keyword.len()..)
        .unwrap_or("")
        .trim()
        .trim_matches('"')
}

#[derive(Default)]
struct ShapePin {
    name: String,
    pad: String,
    pos: Point,
    rotation: f64,
}

#[derive(Default)]
struct Shape {
    through_hole: bool,
    pins: Vec<ShapePin>,
    /// `LINE` and `RECTANGLE` edges, used for the part body outline.
    body: Vec<(Point, Point)>,
    /// All artwork edges, including arcs, for the silkscreen.
    art: Vec<(Point, Point)>,
    /// Artwork circles: centre and radius.
    circles: Vec<(Point, f64)>,
}

/// A `TEXT` line of a component, in the component's local frame.
struct LocalText {
    pos: Point,
    height: f64,
    rotation: f64,
    mirrored: bool,
    bottom: bool,
    text: String,
}

#[derive(Default)]
struct Component {
    name: String,
    place: Point,
    side: Side,
    rotation: f64,
    shape: String,
    mirror_x: bool,
    mirror_y: bool,
    device: Option<String>,
    value: Option<String>,
    texts: Vec<LocalText>,
}

#[derive(Default)]
struct Device {
    value: Option<String>,
    package: Option<String>,
}

/// One `PAD` of `$PADS`: its primitives in pad-local coordinates (mils).
#[derive(Default)]
struct PadDef {
    kind: String,
    drill: f64,
    circles: Vec<(Point, f64)>,
    rects: Vec<(Point, Point)>,
    segments: Vec<(Point, Point)>,
}

impl PadDef {
    /// The pad's copper shape relative to its origin, unrotated.
    fn shape(&self) -> Option<PadShape> {
        let centered = |p: Point| p.length() < 1e-6;
        let octagon = self.kind == "OCTAGON";
        match (&self.circles[..], &self.rects[..], self.segments.is_empty()) {
            ([(c, r)], [], true) if centered(*c) => Some(if octagon {
                PadShape::Octagon {
                    width: 2.0 * r,
                    height: 2.0 * r,
                    rotation: 0.0,
                }
            } else {
                PadShape::Circle { radius: *r }
            }),
            ([(c, r)], [], true) => Some(PadShape::Polygon(freebv_core::circle_points(*c, *r, 32))),
            ([], [(a, b)], true) => {
                let (w, h) = (b.x - a.x, b.y - a.y);
                let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                if centered(mid) {
                    Some(if octagon {
                        PadShape::Octagon {
                            width: w,
                            height: h,
                            rotation: 0.0,
                        }
                    } else {
                        PadShape::Rect {
                            width: w,
                            height: h,
                            rotation: 0.0,
                        }
                    })
                } else {
                    let r = freebv_core::Rect { min: *a, max: *b };
                    let mut path = r.to_path();
                    path.pop();
                    Some(PadShape::Polygon(path))
                }
            }
            ([], [], false) => {
                let mut path = chain_segments(self.segments.clone())
                    .into_iter()
                    .max_by_key(Vec::len)?;
                if path.len() > 2 && path[0].distance(path[path.len() - 1]) < 1e-6 {
                    path.pop();
                }
                (path.len() >= 3).then_some(PadShape::Polygon(path))
            }
            _ => {
                // Several primitives: use the biggest circle or rectangle.
                let circle = self
                    .circles
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|(c, _)| centered(*c))
                    .map(|&(_, r)| PadShape::Circle { radius: r });
                circle.or_else(|| {
                    let r = freebv_core::Rect::from_points(
                        self.rects
                            .iter()
                            .flat_map(|&(a, b)| [a, b])
                            .chain(self.segments.iter().flat_map(|&(a, b)| [a, b])),
                    )?;
                    let mut path = r.to_path();
                    path.pop();
                    Some(PadShape::Polygon(path))
                })
            }
        }
    }
}

/// A resolved pad: what a shape `PIN` or a `VIA` points at.
#[derive(Default, Clone)]
struct PadInfo {
    /// Shape relative to the pad origin, before the pin's own rotation.
    shape: Option<PadShape>,
    /// Extra rotation from the padstack's `PAD` line.
    rotation: f64,
    drill: Option<f64>,
}

/// One `PADSTACK` of `$PADSTACKS`.
#[derive(Default)]
struct PadStack {
    drill: f64,
    /// `(pad, layer, rotation)`
    layers: Vec<(String, String, f64)>,
}

impl PadStack {
    /// Picks the pad used for drawing: the top copper pad, else bottom,
    /// else `ALL`, else the first layer that is not mask, paste or silk.
    fn main_pad(&self) -> Option<&(String, String, f64)> {
        let find = |l: &str| self.layers.iter().find(|p| p.1 == l);
        find("TOP")
            .or_else(|| find("BOTTOM"))
            .or_else(|| find("ALL"))
            .or_else(|| {
                self.layers.iter().find(|p| {
                    !["SOLDERMASK", "SOLDERPASTE", "PASTE", "SILKSCREEN", "MASK"]
                        .iter()
                        .any(|k| p.1.contains(k))
                })
            })
    }
}

/// Moves a pad shape from pad-local into board orientation.
///
/// `to_board` maps a point of the footprint's frame to the board; `at` is the
/// pad origin in that frame, `rotation` the pad's rotation within it, and
/// `place_rotation` / `mirrored` describe the component placement.
fn place_shape(
    shape: &PadShape,
    at: Point,
    rotation: f64,
    place_rotation: f64,
    mirrored: bool,
    to_board: &dyn Fn(Point) -> Point,
) -> PadShape {
    let rot = |w: f64, h: f64| {
        let r = if mirrored { -rotation } else { rotation } + place_rotation;
        (w, h, r.rem_euclid(360.0))
    };
    match *shape {
        PadShape::Circle { radius } => PadShape::Circle { radius },
        PadShape::Rect { width, height, .. } => {
            let (width, height, rotation) = rot(width, height);
            PadShape::Rect {
                width,
                height,
                rotation,
            }
        }
        PadShape::Oval { width, height, .. } => {
            let (width, height, rotation) = rot(width, height);
            PadShape::Oval {
                width,
                height,
                rotation,
            }
        }
        PadShape::Octagon { width, height, .. } => {
            let (width, height, rotation) = rot(width, height);
            PadShape::Octagon {
                width,
                height,
                rotation,
            }
        }
        PadShape::Polygon(ref pts) => {
            let origin = to_board(at);
            PadShape::Polygon(
                pts.iter()
                    .map(|&p| to_board(at + p.rotated(rotation)) - origin)
                    .collect(),
            )
        }
    }
}

fn arc_points(start: Point, end: Point, center: Point) -> Vec<Point> {
    let r = start.distance(center);
    let a0 = (start.y - center.y).atan2(start.x - center.x);
    let mut a1 = (end.y - center.y).atan2(end.x - center.x);
    // Counter-clockwise from start to end; equal ends mean a full circle.
    if a1 <= a0 + 1e-9 {
        a1 += std::f64::consts::TAU;
    }
    let steps = (((a1 - a0) / 10f64.to_radians()).ceil() as usize).max(2);
    let mut pts: Vec<Point> = (0..steps)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f64 / steps as f64;
            Point::new(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect();
    pts.push(end);
    pts
}

fn to_segments(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    points.windows(2).map(|w| (w[0], w[1]))
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);

    let mut section = String::new();
    let mut seen_header = false;
    let mut scale = 1000.0; // INCH unless the header says otherwise
    let mut board_segments: Vec<(Point, Point)> = Vec::new();
    let mut pads: HashMap<String, PadDef> = HashMap::new();
    let mut stacks: HashMap<String, PadStack> = HashMap::new();
    let mut current_pad: Option<String> = None;
    let mut current_route: Option<String> = None;
    // Padstack name and the via; pad size and missing drills come later.
    let mut vias: Vec<(String, ViaSpec)> = Vec::new();
    let mut shapes: HashMap<String, Shape> = HashMap::new();
    let mut current_shape: Option<String> = None;
    let mut components: Vec<Component> = Vec::new();
    let mut devices: HashMap<String, Device> = HashMap::new();
    let mut current_device: Option<String> = None;
    let mut signals: HashMap<(String, String), String> = HashMap::new();
    let mut current_signal: Option<String> = None;
    // Track widths from `$TRACKS`, and the route's current width and layer.
    let mut track_widths: HashMap<String, f64> = HashMap::new();
    let mut route_width = 0.0;
    let mut route_layer: Option<CopperLayer> = None;
    let mut tracks: Vec<TrackSpec> = Vec::new();

    for (n, line) in numbered_lines(&text) {
        let t = tokenize(line);
        let Some(key) = t.first().map(|s| s.to_ascii_uppercase()) else {
            continue;
        };
        let err = |m: String| Error::Parse {
            format: F,
            line: n,
            message: m,
        };
        if let Some(name) = key.strip_prefix('$') {
            if name.starts_with("END") {
                section.clear();
            } else {
                section = name.to_owned();
                seen_header |= name == "HEADER";
            }
            continue;
        }
        let num = |i: usize| -> Result<f64, Error> {
            let s = t
                .get(i)
                .ok_or_else(|| err(format!("{key}: missing field {i}")))?;
            parse_float(s).ok_or_else(|| err(format!("{key}: expected a number, got {s:?}")))
        };
        let pt = |i: usize| -> Result<Point, Error> {
            Ok(Point::new(num(i)? * scale, num(i + 1)? * scale))
        };

        match (section.as_str(), key.as_str()) {
            ("HEADER", "UNITS") => {
                let unit = t.get(1).map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                let per = || num(2).ok().filter(|v| *v > 0.0);
                scale = match unit.as_str() {
                    "INCH" => 1000.0,
                    "THOU" | "MIL" => 1.0,
                    "MM" => 1000.0 / 25.4,
                    "MM100" => 1000.0 / 2540.0,
                    "USER" => 1000.0 / per().ok_or_else(|| err("USER needs a count".into()))?,
                    "USERCM" | "USERM" => {
                        10_000.0 / 25.4 / per().ok_or_else(|| err("USERCM needs a count".into()))?
                    }
                    "USERMM" => {
                        1000.0 / 25.4 / per().ok_or_else(|| err("USERMM needs a count".into()))?
                    }
                    other => return Err(err(format!("unknown UNITS {other:?}"))),
                };
            }
            ("BOARD", "LINE") => board_segments.push((pt(1)?, pt(3)?)),
            ("BOARD", "ARC") => {
                board_segments.extend(to_segments(&arc_points(pt(1)?, pt(3)?, pt(5)?)));
            }
            ("BOARD", "CIRCLE") => {
                let c = pt(1)?;
                let start = Point::new(c.x + num(3)? * scale, c.y);
                board_segments.extend(to_segments(&arc_points(start, start, c)));
            }
            ("BOARD", "RECTANGLE") => {
                let a = pt(1)?;
                let b = a + Point::new(num(3)? * scale, num(4)? * scale);
                let path = freebv_core::Rect::from_points([a, b])
                    .map(|r| r.to_path())
                    .unwrap_or_default();
                board_segments.extend(to_segments(&path));
            }
            ("PADS", "PAD") => {
                let name = t
                    .get(1)
                    .cloned()
                    .ok_or_else(|| err("pad without a name".into()))?;
                pads.insert(
                    name.clone(),
                    PadDef {
                        kind: t.get(2).map(|s| s.to_ascii_uppercase()).unwrap_or_default(),
                        drill: t
                            .get(3)
                            .and_then(|s| parse_float(s))
                            .map_or(0.0, |d| d * scale),
                        ..Default::default()
                    },
                );
                current_pad = Some(name);
            }
            ("PADS", prim @ ("CIRCLE" | "RECTANGLE" | "LINE" | "ARC")) => {
                let Some(p) = current_pad.as_ref().and_then(|n| pads.get_mut(n)) else {
                    continue;
                };
                match prim {
                    "CIRCLE" => {
                        // Some exporters write `CIRCLE 0 0 -1` for a pad
                        // they have no size for: that is no shape at all.
                        let r = num(3)? * scale;
                        if r > 0.0 {
                            p.circles.push((pt(1)?, r));
                        }
                    }
                    "RECTANGLE" => {
                        let a = pt(1)?;
                        let b = a + Point::new(num(3)? * scale, num(4)? * scale);
                        let r = freebv_core::Rect::from_points([a, b]).expect("two points");
                        p.rects.push((r.min, r.max));
                    }
                    "LINE" => p.segments.push((pt(1)?, pt(3)?)),
                    _ => p
                        .segments
                        .extend(to_segments(&arc_points(pt(1)?, pt(3)?, pt(5)?))),
                }
            }
            ("PADSTACKS", "PADSTACK") => {
                let name = t
                    .get(1)
                    .cloned()
                    .ok_or_else(|| err("padstack without a name".into()))?;
                stacks.insert(
                    name.clone(),
                    PadStack {
                        drill: t
                            .get(2)
                            .and_then(|s| parse_float(s))
                            .map_or(0.0, |d| d * scale),
                        layers: Vec::new(),
                    },
                );
                current_pad = Some(name);
            }
            ("PADSTACKS", "PAD") => {
                if let (Some(st), Some(pad)) = (
                    current_pad.as_ref().and_then(|n| stacks.get_mut(n)),
                    t.get(1),
                ) {
                    st.layers.push((
                        pad.clone(),
                        t.get(2).map(|s| s.to_ascii_uppercase()).unwrap_or_default(),
                        t.get(3).and_then(|s| parse_float(s)).unwrap_or(0.0),
                    ));
                }
            }
            ("SHAPES", "SHAPE") => {
                let name = t
                    .get(1)
                    .cloned()
                    .ok_or_else(|| err("SHAPE without a name".into()))?;
                shapes.insert(name.clone(), Shape::default());
                current_shape = Some(name);
            }
            ("SHAPES", other) => {
                let Some(shape) = current_shape.as_ref().and_then(|n| shapes.get_mut(n)) else {
                    continue;
                };
                match other {
                    "INSERT" => {
                        shape.through_hole = t.get(1).is_some_and(|s| s.eq_ignore_ascii_case("TH"))
                    }
                    "PIN" => shape.pins.push(ShapePin {
                        name: t.get(1).cloned().unwrap_or_default(),
                        pad: t.get(2).cloned().unwrap_or_default(),
                        pos: pt(3)?,
                        rotation: t.get(6).and_then(|s| parse_float(s)).unwrap_or(0.0),
                    }),
                    "LINE" => {
                        let seg = (pt(1)?, pt(3)?);
                        shape.body.push(seg);
                        shape.art.push(seg);
                    }
                    "ARC" => shape
                        .art
                        .extend(to_segments(&arc_points(pt(1)?, pt(3)?, pt(5)?))),
                    "CIRCLE" => shape.circles.push((pt(1)?, num(3)? * scale)),
                    "RECTANGLE" => {
                        let a = pt(1)?;
                        let b = a + Point::new(num(3)? * scale, num(4)? * scale);
                        if let Some(r) = freebv_core::Rect::from_points([a, b]) {
                            shape.body.extend(to_segments(&r.to_path()));
                            shape.art.extend(to_segments(&r.to_path()));
                        }
                    }
                    _ => {}
                }
            }
            ("COMPONENTS", "COMPONENT") => components.push(Component {
                name: rest_of_line(line, "COMPONENT").to_owned(),
                ..Default::default()
            }),
            ("COMPONENTS", other) => {
                let Some(c) = components.last_mut() else {
                    continue;
                };
                match other {
                    "PLACE" => c.place = pt(1)?,
                    "LAYER" => {
                        c.side = if t.get(1).is_some_and(|s| s.eq_ignore_ascii_case("BOTTOM")) {
                            Side::Bottom
                        } else {
                            Side::Top
                        }
                    }
                    "ROTATION" => c.rotation = num(1)?,
                    "SHAPE" => {
                        c.shape = t.get(1).cloned().unwrap_or_default();
                        let flags: Vec<String> = t
                            .get(2..)
                            .unwrap_or_default()
                            .iter()
                            .map(|s| s.to_ascii_uppercase())
                            .collect();
                        c.mirror_x = flags.iter().any(|f| f == "MIRRORX");
                        c.mirror_y = flags.iter().any(|f| f == "MIRRORY");
                    }
                    "DEVICE" => c.device = Some(rest_of_line(line, "DEVICE").to_owned()),
                    "VALUE" => c.value = Some(rest_of_line(line, "VALUE").to_owned()),
                    "TEXT" => {
                        // TEXT x y size rotation mirror layer "text" box...
                        let layer = t.get(6).map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                        if layer.starts_with("SILKSCREEN") {
                            c.texts.push(LocalText {
                                pos: pt(1)?,
                                height: num(3)? * scale,
                                rotation: num(4)?,
                                mirrored: t.get(5).is_some_and(|m| m.starts_with("MIRROR")),
                                bottom: layer.ends_with("BOTTOM"),
                                text: t.get(7).cloned().unwrap_or_default(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            ("DEVICES", "DEVICE") => {
                let name = rest_of_line(line, "DEVICE").to_owned();
                devices.insert(name.clone(), Device::default());
                current_device = Some(name);
            }
            ("DEVICES", other @ ("VALUE" | "PACKAGE")) => {
                if let Some(d) = current_device.as_ref().and_then(|n| devices.get_mut(n)) {
                    let v = Some(rest_of_line(line, other).to_owned()).filter(|v| !v.is_empty());
                    if other == "VALUE" {
                        d.value = v;
                    } else {
                        d.package = v;
                    }
                }
            }
            ("ROUTES", "ROUTE") => {
                current_route = Some(rest_of_line(line, "ROUTE").to_owned());
            }
            ("TRACKS", "TRACK") => {
                if let Some(name) = t.get(1) {
                    track_widths.insert(name.clone(), num(2)? * scale);
                }
            }
            ("ROUTES", "TRACK") => {
                route_width = t
                    .get(1)
                    .and_then(|n| track_widths.get(n))
                    .copied()
                    .unwrap_or(0.0);
            }
            ("ROUTES", "LAYER") => {
                let l = t.get(1).map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                route_layer = match l.as_str() {
                    "TOP" => Some(CopperLayer::Top),
                    "BOTTOM" => Some(CopperLayer::Bottom),
                    _ => l
                        .strip_prefix("INNER")
                        .and_then(|n| n.parse().ok())
                        .map(CopperLayer::Inner),
                };
            }
            ("ROUTES", kind @ ("LINE" | "ARC")) => {
                if let Some(layer) = route_layer {
                    let pts = if kind == "ARC" {
                        arc_points(pt(1)?, pt(3)?, pt(5)?)
                    } else {
                        vec![pt(1)?, pt(3)?]
                    };
                    for (a, e) in to_segments(&pts) {
                        let mut spec = TrackSpec::new(a, e, route_width, layer);
                        spec.net = current_route.clone();
                        tracks.push(spec);
                    }
                }
            }
            ("ROUTES", "VIA") => vias.push((
                t.get(1).cloned().unwrap_or_default(),
                ViaSpec {
                    position: pt(2)?,
                    layers: None,
                    side: Some(match t.get(4).map(|s| s.to_ascii_uppercase()).as_deref() {
                        Some("TOP") => Side::Top,
                        Some("BOTTOM") => Side::Bottom,
                        _ => Side::Both,
                    }),
                    net: current_route.clone(),
                    radius: None,
                    drill: t
                        .get(5)
                        .and_then(|s| parse_float(s))
                        .filter(|d| *d > 0.0)
                        .map(|d| d * scale),
                },
            )),
            ("SIGNALS", "SIGNAL") => current_signal = Some(rest_of_line(line, "SIGNAL").to_owned()),
            ("SIGNALS", "NODE") => {
                if let (Some(sig), Some(comp), Some(pin)) = (&current_signal, t.get(1), t.get(2)) {
                    signals.insert((comp.clone(), pin.clone()), sig.clone());
                }
            }
            _ => {}
        }
    }

    if !seen_header {
        return Err(Error::invalid(F, "missing $HEADER section"));
    }

    let mut b = BoardBuilder::new();
    for path in chain_segments(board_segments) {
        b.add_outline_path(path);
    }
    for t in tracks {
        b.add_track(t);
    }

    // Resolves a pad or padstack name.
    let pad_info = |name: &str| -> PadInfo {
        if let Some(st) = stacks.get(name) {
            let main = st.main_pad();
            let def = main.and_then(|(p, ..)| pads.get(p));
            let drill = [st.drill, def.map_or(0.0, |d| d.drill)]
                .into_iter()
                .find(|d| *d > 0.0);
            return PadInfo {
                shape: def.and_then(PadDef::shape),
                rotation: main.map_or(0.0, |m| m.2),
                drill,
            };
        }
        pads.get(name).map_or_else(PadInfo::default, |d| PadInfo {
            shape: d.shape(),
            rotation: 0.0,
            drill: Some(d.drill).filter(|d| *d > 0.0),
        })
    };

    for c in components {
        let shape = shapes.get(&c.shape);
        let transform = |p: Point| {
            let local = Point::new(
                if c.mirror_y { -p.x } else { p.x },
                if c.mirror_x { -p.y } else { p.y },
            );
            c.place + local.rotated(c.rotation)
        };
        let mirrored = c.mirror_x != c.mirror_y;
        let infos: Vec<PadInfo> = shape
            .map(|s| s.pins.iter().map(|p| pad_info(&p.pad)).collect())
            .unwrap_or_default();
        let through_hole =
            shape.is_some_and(|s| s.through_hole) || infos.iter().any(|i| i.drill.is_some());
        let device = c.device.as_ref().and_then(|d| devices.get(d));
        let outline = shape
            .and_then(|s| {
                chain_segments(s.body.clone())
                    .into_iter()
                    .max_by_key(Vec::len)
            })
            .map(|path| path.into_iter().map(transform).collect())
            .unwrap_or_default();
        let id = b.add_part(PartSpec {
            name: c.name.clone(),
            side: c.side,
            mount: if through_hole {
                Mount::ThroughHole
            } else {
                Mount::Smd
            },
            origin: Some(c.place),
            rotation: Some(c.rotation),
            value: c
                .value
                .clone()
                .or_else(|| device.and_then(|d| d.value.clone())),
            package: device
                .and_then(|d| d.package.clone())
                .or_else(|| Some(c.shape.clone()).filter(|s| !s.is_empty())),
            outline,
        });
        let shape_pins = shape.map(|s| s.pins.as_slice()).unwrap_or_default();
        for (pin, info) in shape_pins.iter().zip(&infos) {
            let pad_shape = info.shape.as_ref().map(|s| {
                place_shape(
                    s,
                    pin.pos,
                    pin.rotation + info.rotation,
                    c.rotation,
                    mirrored,
                    &transform,
                )
            });
            b.add_pin(
                id,
                PinSpec {
                    number: pin.name.clone(),
                    position: transform(pin.pos),
                    net: signals.get(&(c.name.clone(), pin.name.clone())).cloned(),
                    shape: pad_shape,
                    drill: info.drill,
                    ..Default::default()
                },
            );
        }

        // Footprint artwork and component texts become silkscreen.
        let silk = |kind| Silk {
            side: c.side,
            part: Some(id),
            width: 0.0,
            kind,
        };
        if let Some(s) = shape {
            for path in chain_segments(s.art.clone()) {
                b.add_silk(silk(SilkKind::Path(
                    path.into_iter().map(transform).collect(),
                )));
            }
            for &(center, radius) in &s.circles {
                b.add_silk(silk(SilkKind::Circle {
                    center: transform(center),
                    radius,
                }));
            }
        }
        for text in &c.texts {
            let rotation = if mirrored {
                -text.rotation
            } else {
                text.rotation
            } + c.rotation;
            b.add_silk(Silk {
                side: if text.bottom { Side::Bottom } else { Side::Top },
                part: Some(id),
                width: 0.0,
                kind: SilkKind::Text(SilkText {
                    text: text.text.clone(),
                    position: transform(text.pos),
                    height: text.height,
                    rotation: rotation.rem_euclid(360.0),
                    mirrored: text.mirrored,
                }),
            });
        }
    }

    for (stack, mut via) in vias {
        let info = pad_info(&stack);
        via.radius = info.shape.as_ref().map(PadShape::extent);
        via.drill = via.drill.or(info.drill);
        b.add_via(via);
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = r#"$HEADER
GENCAD 1.4
USER "FreeBV test fixture"
UNITS MM
$ENDHEADER
$BOARD
LINE 0 0 50 0
LINE 50 0 50 25
LINE 0 25 50 25
LINE 0 0 0 25
$ENDBOARD
$PADS
PAD P1 ROUND -1
CIRCLE 0 0 0.5
PAD TH1 ROUND 0.8
CIRCLE 0 0 0.9
PAD SQ RECTANGULAR 0
RECTANGLE -0.6 -0.3 1.2 0.6
PAD OFF RECTANGULAR 0
RECTANGLE 0 0 1 1
PAD OCT OCTAGON 1
CIRCLE 0 0 1
PAD VP ROUND 0.3
CIRCLE 0 0 0.3
$ENDPADS
$PADSTACKS
PADSTACK PS_TH 0.8
PAD TH1 ALL 0 0
PADSTACK VIA1 0.3
PAD VP SOLDERMASK_TOP 0 0
PAD VP BOTTOM 0 0
PAD VP TOP 0 0
$ENDPADSTACKS
$SHAPES
SHAPE R0402
INSERT SMD
LINE -1 -0.5 1 -0.5
LINE 1 -0.5 1 0.5
LINE 1 0.5 -1 0.5
LINE -1 0.5 -1 -0.5
PIN 1 P1 -0.5 0 TOP 0 0
PIN 2 P1 0.5 0 TOP 0 0
SHAPE HDR2
PIN 1 PS_TH 0 0 TOP 0 0
PIN 2 PS_TH 2.54 0 TOP 0 0
SHAPE PADS
ARC 1 0 -1 0 0 0
CIRCLE 0 0 0.5
PIN 1 SQ 0 0 TOP 90 0
PIN 2 OFF 5 0 TOP 0 0
PIN 3 OCT 10 0 TOP 0 0
$ENDSHAPES
$COMPONENTS
COMPONENT R1
DEVICE RES_10K
PLACE 10 10
LAYER TOP
ROTATION 90
SHAPE R0402 0 0
COMPONENT R2
DEVICE RES_10K
PLACE 20 10
LAYER BOTTOM
ROTATION 0
SHAPE R0402 MIRRORY FLIP
COMPONENT "J 1"
PLACE 40 10
LAYER TOP
ROTATION 0
SHAPE HDR2 0 0
COMPONENT U9
PLACE 30 20
LAYER TOP
ROTATION 90
SHAPE PADS 0 0
TEXT 1 0 0.8 0 0 SILKSCREEN_TOP "U9" 0 0 1 1
TEXT 0 0 0.8 0 0 ASSEMBLY_TOP "ignored" 0 0 1 1
$ENDCOMPONENTS
$DEVICES
DEVICE RES_10K
PART RC0402
VALUE 10K
PACKAGE 0402
$ENDDEVICES
$SIGNALS
SIGNAL PP3V3 MAIN
NODE R1 1
NODE R2 1
NODE "J 1" 1
SIGNAL GND
NODE R1 2
NODE R2 2
$ENDSIGNALS
$ROUTES
ROUTE "GND"
TRACK T1
LAYER TOP
LINE 1 1 2 2
VIA VIA1 5 5 ALL 0.3 via1
ROUTE "NOT A SIGNAL"
VIA VIA1 6 5 TOP -1 via2
$ENDROUTES
"#;

    fn mm(v: f64) -> f64 {
        v * 1000.0 / 25.4
    }

    fn near(a: Point, x: f64, y: f64) -> bool {
        (a.x - x).abs() < 1e-6 && (a.y - y).abs() < 1e-6
    }

    #[test]
    fn parses() {
        assert_eq!(crate::detect(SAMPLE.as_bytes()), Some(Format::GenCad));
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        let s = board.summary();
        assert_eq!((s.parts, s.pins, s.nets), (4, 9, 3));
        assert_eq!(board.outline.len(), 1);
        assert_eq!(board.outline[0].len(), 5);

        let r1 = board.find_part("R1").unwrap();
        let part = board.part(r1);
        assert_eq!(part.value.as_deref(), Some("10K"));
        assert_eq!(part.package.as_deref(), Some("0402"));
        assert_eq!(part.outline.len(), 5);
        // Pin 1 at (-0.5, 0) rotated 90 degrees: (0, -0.5) from (10, 10).
        let p1 = board.find_pin(r1, "1").unwrap();
        assert!(
            near(board.pin(p1).position, mm(10.0), mm(9.5)),
            "{:?}",
            board.pin(p1).position
        );
        assert_eq!(board.pin_net_name(p1), Some("PP3V3 MAIN"));
        assert!((board.pin(p1).radius.unwrap() - mm(0.5)).abs() < 1e-9);

        // MIRRORY negates X before rotation.
        let r2 = board.find_part("R2").unwrap();
        assert_eq!(board.part(r2).side, Side::Bottom);
        let p1 = board.find_pin(r2, "1").unwrap();
        assert!(near(board.pin(p1).position, mm(20.5), mm(10.0)));
        assert_eq!(board.pin(p1).side, Side::Bottom);

        // Drilled padstack makes the header through-hole; quoted names work.
        let j1 = board.find_part("J 1").unwrap();
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        let p2 = board.find_pin(j1, "2").unwrap();
        assert_eq!(board.pin(p2).side, Side::Both);
        assert_eq!(board.pin(p2).net, None);
        assert!(near(board.pin(p2).position, mm(42.54), mm(10.0)));
    }

    #[test]
    fn pad_shapes_vias_and_silkscreen() {
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        let u9 = board.find_part("U9").unwrap();
        let pin = |n: &str| board.pin(board.find_pin(u9, n).unwrap());

        // 1.2 x 0.6 mm pad turned 90 in the shape and 90 more on the board.
        let Some(PadShape::Rect {
            width,
            height,
            rotation,
        }) = pin("1").shape
        else {
            panic!("{:?}", pin("1").shape)
        };
        assert!((width - mm(1.2)).abs() < 1e-6 && (height - mm(0.6)).abs() < 1e-6);
        assert!((rotation - 180.0).abs() < 1e-9);
        assert!((pin("1").radius.unwrap() - mm(0.3)).abs() < 1e-6);

        // Off-centre rectangle becomes a polygon rotated with the part: the
        // local (0..1, 0..1) square ends up at x -1..0, y 0..1 from the pin.
        let Some(PadShape::Polygon(pts)) = &pin("2").shape else {
            panic!("{:?}", pin("2").shape)
        };
        let r = freebv_core::Rect::from_points(pts.iter().copied()).unwrap();
        assert!(
            near(r.min, -mm(1.0), 0.0) && near(r.max, 0.0, mm(1.0)),
            "{r:?}"
        );
        assert!(near(pin("2").position, mm(30.0), mm(25.0)));

        assert!(matches!(pin("3").shape, Some(PadShape::Octagon { .. })));
        assert!((pin("3").drill.unwrap() - mm(1.0)).abs() < 1e-6);
        assert_eq!(board.part(u9).mount, Mount::ThroughHole);

        // Vias: net from ROUTE, drill from the line or the padstack, pad
        // size from the padstack's copper pad.
        assert_eq!(board.vias.len(), 2);
        let v = &board.vias[0];
        assert!(near(v.position, mm(5.0), mm(5.0)));
        assert_eq!(v.side, Side::Both);
        assert_eq!(board.net(v.net.unwrap()).name, "GND");
        assert!((v.drill.unwrap() - mm(0.3)).abs() < 1e-6);
        assert!((v.radius.unwrap() - mm(0.3)).abs() < 1e-6);
        assert_eq!(board.vias[1].side, Side::Top);
        assert_eq!(board.net(board.vias[1].net.unwrap()).name, "NOT A SIGNAL");

        // Silkscreen: R0402 body (2 parts), U9 half circle arc, circle and
        // one text. The assembly-layer text is skipped.
        let u9_silk: Vec<&SilkKind> = board
            .silkscreen
            .iter()
            .filter(|s| s.part == Some(u9))
            .map(|s| &s.kind)
            .collect();
        assert_eq!(u9_silk.len(), 3, "{u9_silk:?}");
        let text = u9_silk
            .iter()
            .find_map(|k| match k {
                SilkKind::Text(t) => Some(t),
                _ => None,
            })
            .unwrap();
        assert_eq!(text.text, "U9");
        assert!(near(text.position, mm(30.0), mm(21.0)));
        assert!((text.rotation - 90.0).abs() < 1e-9);
        let r2 = board.find_part("R2").unwrap();
        let r2_silk = board
            .silkscreen
            .iter()
            .find(|s| s.part == Some(r2))
            .unwrap();
        assert_eq!(r2_silk.side, Side::Bottom);
        assert!(board.summary().to_string().contains("2 vias"));
    }

    #[test]
    fn pads_without_a_size_have_no_shape() {
        // Some exporters write every round pad as `CIRCLE 0 0 -1`.
        let src = "$HEADER\nGENCAD 1.4\nUNITS USER 1000\n$ENDHEADER\n\
$PADS\nPAD NEG ROUND -1\nCIRCLE 0.00 0.00 -1.000\n$ENDPADS\n\
$SHAPES\nSHAPE S\nPIN 1 NEG 0 0 TOP 0 0\nPIN 2 NEG 20 0 TOP 0 0\n$ENDSHAPES\n\
$COMPONENTS\nCOMPONENT C1\nPLACE 100 100\nLAYER TOP\nROTATION 0\nSHAPE S 0 0\n$ENDCOMPONENTS\n";
        let board = parse(src.as_bytes()).unwrap();
        board.validate().unwrap();
        assert_eq!(board.pins.len(), 2);
        for pin in &board.pins {
            assert!(pin.shape.is_none(), "{:?}", pin.shape);
            assert!(
                !matches!(pin.radius, Some(r) if r <= 0.0),
                "{:?}",
                pin.radius
            );
        }
    }

    #[test]
    fn units() {
        let s = SAMPLE.replace("UNITS MM", "UNITS USERMM 10");
        let board = parse(s.as_bytes()).unwrap();
        let r1 = board.find_part("R1").unwrap();
        assert!(near(board.part(r1).origin.unwrap(), mm(1.0), mm(1.0)));
        let bad = SAMPLE.replace("UNITS MM", "UNITS FURLONG");
        assert!(parse(bad.as_bytes()).is_err());
    }

    #[test]
    fn arcs_close_the_outline() {
        let pts = arc_points(Point::new(1.0, 0.0), Point::new(1.0, 0.0), Point::default());
        assert!(pts.len() > 30);
        assert!(
            near(pts[pts.len() / 2], -1.0, 0.0) || pts.iter().any(|p| (p.x + 1.0).abs() < 0.02)
        );
        let quarter = arc_points(Point::new(1.0, 0.0), Point::new(0.0, 1.0), Point::default());
        assert!(quarter.iter().all(|p| p.x >= -1e-9 && p.y >= -1e-9));
    }

    #[test]
    fn tokenizer_keeps_quotes() {
        assert_eq!(tokenize(r#"NODE "J 1" A1"#), vec!["NODE", "J 1", "A1"]);
    }
}
