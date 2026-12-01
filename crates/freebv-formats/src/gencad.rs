//! GenCAD 1.4, a public CAD exchange format exported by most EDA tools.
//!
//! The file is a set of `$SECTION` ... `$ENDSECTION` blocks of keyword lines.
//! FreeBV reads:
//!
//! * `$HEADER`: `UNITS` (INCH, THOU, MM, MM100, USER n, USERCM n, USERMM n)
//! * `$BOARD`: `LINE`, `ARC`, `CIRCLE`, `RECTANGLE` for the outline
//! * `$PADS` / `$PADSTACKS`: pad sizes and drills (for pin radius and
//!   through-hole detection)
//! * `$SHAPES`: footprints, with `PIN name pad x y layer rot mirror`,
//!   `INSERT` (SMD or TH) and `LINE`/`RECTANGLE` body graphics
//! * `$COMPONENTS`: `COMPONENT`, `PLACE`, `LAYER`, `ROTATION`,
//!   `SHAPE name [MIRRORX|MIRRORY|0] [FLIP|0]`, `DEVICE`
//! * `$DEVICES`: `VALUE` and `PACKAGE` for each device
//! * `$SIGNALS`: `SIGNAL name` then `NODE component pin`
//!
//! Pin positions are `place + rotate(mirror(local), rotation)`. `MIRRORX`
//! mirrors about the X axis (negates Y) and `MIRRORY` about the Y axis
//! (negates X). Routes, vias and test pins are not read yet.

use std::collections::HashMap;

use freebv_core::{Board, BoardBuilder, Mount, PartSpec, PinSpec, Point, Side};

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
}

#[derive(Default)]
struct Shape {
    through_hole: bool,
    pins: Vec<ShapePin>,
    body: Vec<(Point, Point)>,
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
}

#[derive(Default)]
struct Device {
    value: Option<String>,
    package: Option<String>,
}

#[derive(Default, Clone, Copy)]
struct PadInfo {
    radius: Option<f64>,
    drilled: bool,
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
    let mut pads: HashMap<String, PadInfo> = HashMap::new();
    let mut current_pad: Option<String> = None;
    let mut shapes: HashMap<String, Shape> = HashMap::new();
    let mut current_shape: Option<String> = None;
    let mut components: Vec<Component> = Vec::new();
    let mut devices: HashMap<String, Device> = HashMap::new();
    let mut current_device: Option<String> = None;
    let mut signals: HashMap<(String, String), String> = HashMap::new();
    let mut current_signal: Option<String> = None;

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
            ("PADS", "PAD") | ("PADSTACKS", "PADSTACK") => {
                let name = t
                    .get(1)
                    .cloned()
                    .ok_or_else(|| err("pad without a name".into()))?;
                let drill_field = if key == "PAD" { 3 } else { 2 };
                let drilled = t
                    .get(drill_field)
                    .and_then(|s| parse_float(s))
                    .is_some_and(|d| d > 0.0);
                pads.insert(
                    name.clone(),
                    PadInfo {
                        radius: None,
                        drilled,
                    },
                );
                current_pad = Some(name);
            }
            ("PADS", "CIRCLE") => {
                if let Some(p) = current_pad.as_ref().and_then(|n| pads.get_mut(n)) {
                    p.radius = Some(p.radius.unwrap_or(0.0).max(num(3)? * scale));
                }
            }
            ("PADS", "RECTANGLE") => {
                let r = num(3)?.min(num(4)?) * scale / 2.0;
                if let Some(p) = current_pad.as_ref().and_then(|n| pads.get_mut(n)) {
                    p.radius = Some(p.radius.unwrap_or(0.0).max(r));
                }
            }
            ("PADSTACKS", "PAD") => {
                let inner = t
                    .get(1)
                    .and_then(|n| pads.get(n))
                    .copied()
                    .unwrap_or_default();
                if let Some(p) = current_pad.as_ref().and_then(|n| pads.get_mut(n)) {
                    p.radius = match (p.radius, inner.radius) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    p.drilled |= inner.drilled;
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
                    }),
                    "LINE" => shape.body.push((pt(1)?, pt(3)?)),
                    "RECTANGLE" => {
                        let a = pt(1)?;
                        let b = a + Point::new(num(3)? * scale, num(4)? * scale);
                        if let Some(r) = freebv_core::Rect::from_points([a, b]) {
                            shape.body.extend(to_segments(&r.to_path()));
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

    for c in components {
        let shape = shapes.get(&c.shape);
        let transform = |p: Point| {
            let local = Point::new(
                if c.mirror_y { -p.x } else { p.x },
                if c.mirror_x { -p.y } else { p.y },
            );
            c.place + local.rotated(c.rotation)
        };
        let pad_info = |pad: &str| pads.get(pad).copied().unwrap_or_default();
        let through_hole = shape
            .is_some_and(|s| s.through_hole || s.pins.iter().any(|p| pad_info(&p.pad).drilled));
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
        for pin in shape.map(|s| s.pins.as_slice()).unwrap_or_default() {
            b.add_pin(
                id,
                PinSpec {
                    number: pin.name.clone(),
                    position: transform(pin.pos),
                    net: signals.get(&(c.name.clone(), pin.name.clone())).cloned(),
                    radius: pad_info(&pin.pad).radius,
                    ..Default::default()
                },
            );
        }
    }
    Ok(b.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"$HEADER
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
$ENDPADS
$PADSTACKS
PADSTACK PS_TH 0.8
PAD TH1 ALL 0 0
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
        assert_eq!((s.parts, s.pins, s.nets), (3, 6, 2));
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
