//! Cadence Allegro ASCII extracts (`.alg`), including the "Fabmaster"
//! style extracts made for test and assembly.
//!
//! Allegro's `extracta` tool writes tables of `!`-separated fields. Each
//! table starts with an `A!` line naming its fields, then a `J!` line about
//! the job (its ninth field is the unit) and `S!` data rows. As every table
//! names its fields, this reader looks fields up by name and does not care
//! which tables the extract command file asked for. Used:
//!
//! * `REFDES` with `SYM_MIRROR`, `SYM_ROTATE`, `SYM_X`, `SYM_Y`, `SYM_NAME`,
//!   `COMP_VALUE`: placed parts
//! * `REFDES` with `PIN_NUMBER`, `PIN_X`, `PIN_Y` (and `CLASS` = `PIN` with
//!   pad graphics per layer): pins and pad shapes
//! * `NET_NAME` with `REFDES` and `PIN_NUMBER` (and `PIN_NAME`): the netlist
//! * `VIA_X`, `VIA_Y`, `NET_NAME`: vias
//! * `CLASS` = `BOARD GEOMETRY`, `SUBCLASS` = `OUTLINE` or `DESIGN_OUTLINE`:
//!   board outline; `SILKSCREEN_TOP` and `SILKSCREEN_BOTTOM` artwork
//!
//! Coordinates are absolute with +Y up.

use std::collections::{HashMap, HashSet};

use freebv_core::{
    BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind,
    TrackSpec, ViaSpec,
};

use crate::geom::{arc_from, segments, MM};
use crate::text::{decode_text, parse_float};
use crate::{Board, Error, Format};

const F: Format = Format::Allegro;

/// True if `bytes` look like an Allegro extract.
pub fn is_allegro(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let head = &bytes[start..bytes.len().min(start + 8192)];
    head.starts_with(b"A!") && crate::text::contains(head, b"\nJ!")
}

/// One data row with its table's field names.
struct Row<'a> {
    names: &'a [String],
    values: Vec<&'a str>,
}

impl<'a> Row<'a> {
    fn get(&self, name: &str) -> Option<&'a str> {
        let i = self.names.iter().position(|n| n == name)?;
        self.values
            .get(i)
            .copied()
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    fn has(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }

    fn num(&self, name: &str) -> Option<f64> {
        parse_float(self.get(name)?)
    }
}

fn unit_scale(unit: &str) -> f64 {
    match unit.trim().to_ascii_lowercase().as_str() {
        "millimeters" | "mm" => MM,
        "inches" | "inch" => 1000.0,
        "microns" | "um" => MM / 1000.0,
        "centimeters" | "cm" => MM * 10.0,
        _ => 1.0,
    }
}

/// A graphic record (`LINE`, `ARC`, ...) as a path, in mils.
fn graphic_path(r: &Row, scale: f64) -> Option<Vec<Point>> {
    let d = |i: usize| r.num(&format!("GRAPHIC_DATA_{i}")).map(|v| v * scale);
    match r.get("GRAPHIC_DATA_NAME")? {
        "LINE" => Some(vec![Point::new(d(1)?, d(2)?), Point::new(d(3)?, d(4)?)]),
        "ARC" => {
            let a = Point::new(d(1)?, d(2)?);
            let b = Point::new(d(3)?, d(4)?);
            let c = Point::new(d(5)?, d(6)?);
            let a0 = (a.y - c.y).atan2(a.x - c.x).to_degrees();
            let a1 = (b.y - c.y).atan2(b.x - c.x).to_degrees();
            let mut sweep = (a1 - a0).rem_euclid(360.0);
            if sweep < 1e-9 {
                sweep = 360.0;
            }
            if r.get("GRAPHIC_DATA_9") == Some("CLOCKWISE") {
                sweep -= 360.0;
            }
            let mut pts = arc_from(c, a, sweep);
            *pts.last_mut()? = b;
            Some(pts)
        }
        "RECTANGLE" => {
            let (x1, y1, x2, y2) = (d(1)?, d(2)?, d(3)?, d(4)?);
            Some(vec![
                Point::new(x1, y1),
                Point::new(x2, y1),
                Point::new(x2, y2),
                Point::new(x1, y2),
                Point::new(x1, y1),
            ])
        }
        _ => None,
    }
}

/// Pad shape of a `CLASS=PIN` graphic record.
fn pad_shape(r: &Row, scale: f64) -> Option<PadShape> {
    let d = |i: usize| r.num(&format!("GRAPHIC_DATA_{i}")).map(|v| v * scale);
    let (w, h) = (d(3)?, d(4).or(d(3))?);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    Some(match r.get("GRAPHIC_DATA_NAME")? {
        "CIRCLE" => PadShape::Circle { radius: w / 2.0 },
        "OBLONG_X" | "OBLONG_Y" => PadShape::Oval {
            width: w,
            height: h,
            rotation: 0.0,
        },
        "OCTAGON" => PadShape::Octagon {
            width: w,
            height: h,
            rotation: 0.0,
        },
        "SQUARE" | "FIG_RECTANGLE" | "RECTANGLE" | "FIG_SQUARE" => PadShape::Rect {
            width: w,
            height: h,
            rotation: 0.0,
        },
        _ => return None,
    })
}

#[derive(Default)]
struct PinData {
    at: Option<Point>,
    net: Option<String>,
    name: Option<String>,
    shape: Option<PadShape>,
    top: bool,
    bottom: bool,
}

#[derive(Default)]
struct PartData {
    mirror: bool,
    rot: Option<f64>,
    at: Option<Point>,
    package: Option<String>,
    value: Option<String>,
    is_package: bool,
}

/// Parses an Allegro extract.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);

    // Copper layer names, top first, from a layer table if present.
    let mut conductors: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut scale = 1.0;
    let mut saw_header = false;

    let mut parts: HashMap<String, PartData> = HashMap::new();
    let mut part_order: Vec<String> = Vec::new();
    let mut pins: HashMap<(String, String), PinData> = HashMap::new();
    let mut pin_order: Vec<(String, String)> = Vec::new();
    let mut vias: Vec<(Point, Option<String>)> = Vec::new();
    let mut outline: Vec<(Point, Point)> = Vec::new();
    let mut design_outline: Vec<(Point, Point)> = Vec::new();
    let mut silk: Vec<(Side, Vec<Point>)> = Vec::new();
    // (layer name, path, width, net)
    let mut etch: Vec<(String, Vec<Point>, f64, Option<String>)> = Vec::new();

    let mut note_part = |parts: &mut HashMap<String, PartData>, refdes: &str| {
        if !parts.contains_key(refdes) {
            part_order.push(refdes.to_owned());
            parts.insert(refdes.to_owned(), PartData::default());
        }
    };

    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("A!") {
            names = rest.split('!').map(|s| s.trim().to_owned()).collect();
            saw_header = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("J!") {
            if let Some(u) = rest.split('!').nth(7) {
                scale = unit_scale(u);
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("S!") else {
            continue;
        };
        let r = Row {
            names: &names,
            values: rest.split('!').collect(),
        };

        if r.has("LAYER_SORT") {
            if r.get("LAYER_CONDUCTOR") == Some("YES") {
                if let Some(l) = r.get("LAYER_SUBCLASS") {
                    conductors.push(l.to_owned());
                }
            }
            continue;
        }

        let refdes = r.get("REFDES");

        // Placement.
        if let (Some(rd), true) = (refdes, r.has("SYM_X") && !r.has("PIN_X")) {
            if r.get("SYM_TYPE").is_some_and(|t| t != "PACKAGE") {
                continue;
            }
            note_part(&mut parts, rd);
            let p = parts.get_mut(rd).unwrap();
            p.is_package = true;
            p.mirror = r.get("SYM_MIRROR") == Some("YES");
            p.rot = r.num("SYM_ROTATE");
            p.at = match (r.num("SYM_X"), r.num("SYM_Y")) {
                (Some(x), Some(y)) => Some(Point::new(x * scale, y * scale)),
                _ => None,
            };
            p.package = r.get("SYM_NAME").map(str::to_owned);
            if let Some(v) = r.get("COMP_VALUE") {
                p.value = Some(v.to_owned());
            }
            continue;
        }

        // Netlist.
        if let (Some(rd), Some(pin), Some(net), false) = (
            refdes,
            r.get("PIN_NUMBER"),
            r.get("NET_NAME"),
            r.has("PIN_X"),
        ) {
            note_part(&mut parts, rd);
            let key = (rd.to_owned(), pin.to_owned());
            if !pins.contains_key(&key) {
                pin_order.push(key.clone());
            }
            let p = pins.entry(key).or_default();
            p.net = Some(net.to_owned());
            if let Some(n) = r.get("PIN_NAME") {
                p.name = Some(n.to_owned());
            }
            continue;
        }

        // Pins with positions, and pad graphics per layer.
        if let (Some(rd), Some(pin), Some(x), Some(y)) =
            (refdes, r.get("PIN_NUMBER"), r.num("PIN_X"), r.num("PIN_Y"))
        {
            let class = r.get("CLASS");
            let sub = r.get("SUBCLASS").unwrap_or_default();
            if class.is_some() && class != Some("PIN") {
                if class == Some("PACKAGE GEOMETRY") {
                    // Package artwork rows also carry pin fields.
                } else {
                    continue;
                }
            }
            note_part(&mut parts, rd);
            if let Some(sym) = r.get("SYM_MIRROR") {
                parts.get_mut(rd).unwrap().mirror = sym == "YES";
            }
            let key = (rd.to_owned(), pin.to_owned());
            if !pins.contains_key(&key) {
                pin_order.push(key.clone());
            }
            let p = pins.entry(key).or_default();
            p.at.get_or_insert(Point::new(x * scale, y * scale));
            if p.net.is_none() {
                p.net = r.get("NET_NAME").map(str::to_owned);
            }
            if p.name.is_none() {
                p.name = r.get("PIN_NAME").map(str::to_owned);
            }
            if class == Some("PIN") {
                let is_top = conductors.first().map(String::as_str) == Some(sub)
                    || (conductors.is_empty() && sub == "TOP");
                let is_bottom = conductors.len() > 1
                    && conductors.last().map(String::as_str) == Some(sub)
                    || (conductors.is_empty() && sub == "BOTTOM");
                if is_top || is_bottom {
                    p.top |= is_top;
                    p.bottom |= is_bottom;
                    if p.shape.is_none() {
                        p.shape = pad_shape(&r, scale);
                    }
                }
            }
            continue;
        }

        // Vias.
        if let (Some(x), Some(y)) = (r.num("VIA_X"), r.num("VIA_Y")) {
            vias.push((
                Point::new(x * scale, y * scale),
                r.get("NET_NAME").map(str::to_owned),
            ));
            continue;
        }

        // Copper tracks. `SHAPE` records are pour outlines, not tracks.
        if r.get("CLASS") == Some("ETCH")
            && refdes.is_none()
            && !matches!(r.get("GRAPHIC_DATA_10"), Some(k) if k != "CONNECT")
        {
            let (Some(layer), Some(path)) = (r.get("SUBCLASS"), graphic_path(&r, scale)) else {
                continue;
            };
            let width = match r.get("GRAPHIC_DATA_NAME") {
                Some("LINE") => r.num("GRAPHIC_DATA_5"),
                Some("ARC") => r.num("GRAPHIC_DATA_8"),
                _ => continue,
            };
            let width = width.unwrap_or(0.0).max(0.0) * scale;
            etch.push((
                layer.to_owned(),
                path,
                width,
                r.get("NET_NAME").map(str::to_owned),
            ));
            continue;
        }

        // Board graphics.
        if r.get("CLASS") == Some("BOARD GEOMETRY") && refdes.is_none() {
            let Some(path) = graphic_path(&r, scale) else {
                continue;
            };
            match r.get("SUBCLASS").unwrap_or_default() {
                "OUTLINE" => outline.extend(segments(&path)),
                "DESIGN_OUTLINE" => design_outline.extend(segments(&path)),
                "SILKSCREEN_TOP" => silk.push((Side::Top, path)),
                "SILKSCREEN_BOTTOM" => silk.push((Side::Bottom, path)),
                _ => {}
            }
        }
    }
    if !saw_header {
        return Err(Error::invalid(F, "no A! table header"));
    }

    let mut b = BoardBuilder::new();
    let edges = if outline.is_empty() {
        design_outline
    } else {
        outline
    };
    for path in crate::bvr::chain_segments(edges) {
        b.add_outline_path(path);
    }
    for (layer, path, width, net) in etch {
        let at = conductors.iter().position(|l| *l == layer);
        let layer = match (at, layer.as_str()) {
            (Some(0), _) | (None, "TOP") => CopperLayer::Top,
            (Some(i), _) if i + 1 == conductors.len() => CopperLayer::Bottom,
            (None, "BOTTOM") => CopperLayer::Bottom,
            (Some(i), _) => CopperLayer::Inner(i as u16),
            (None, _) => continue,
        };
        for w in path.windows(2) {
            let mut spec = TrackSpec::new(w[0], w[1], width, layer);
            spec.net = net.clone();
            b.add_track(spec);
        }
    }

    let mut by_part: HashMap<&str, Vec<&(String, String)>> = HashMap::new();
    for key in &pin_order {
        by_part.entry(key.0.as_str()).or_default().push(key);
    }
    for rd in &part_order {
        let Some(keys) = by_part.get(rd.as_str()) else {
            continue;
        };
        let info = &parts[rd];
        let placed: Vec<_> = keys
            .iter()
            .filter_map(|k| Some((k, pins.get(*k)?)))
            .filter(|(_, p)| p.at.is_some())
            .collect();
        if placed.is_empty() {
            continue;
        }
        let side = if info.mirror { Side::Bottom } else { Side::Top };
        let through = placed.iter().any(|(_, p)| p.top && p.bottom);
        let part = b.add_part(PartSpec {
            name: rd.clone(),
            side,
            mount: if through {
                Mount::ThroughHole
            } else {
                Mount::Smd
            },
            origin: info.at,
            rotation: info.rot,
            value: info.value.clone(),
            package: info.package.clone(),
            outline: Vec::new(),
        });
        for (key, p) in placed {
            let pin_side = match (p.top, p.bottom) {
                (true, true) => Side::Both,
                (true, false) => Side::Top,
                (false, true) => Side::Bottom,
                _ => side,
            };
            b.add_pin(
                part,
                PinSpec {
                    number: key.1.clone(),
                    name: p.name.clone().filter(|n| n != &key.1),
                    position: p.at.unwrap_or_default(),
                    side: Some(pin_side),
                    net: p.net.clone(),
                    shape: p.shape.clone(),
                    ..Default::default()
                },
            );
        }
    }

    let mut seen = HashSet::new();
    for (at, net) in vias {
        if seen.insert(((at.x * 100.0).round() as i64, (at.y * 100.0).round() as i64)) {
            b.add_via(ViaSpec {
                position: at,
                net,
                ..Default::default()
            });
        }
    }
    for (side, path) in silk {
        b.add_silk(Silk {
            side,
            part: None,
            width: 0.0,
            kind: SilkKind::Path(path),
        });
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SAMPLE: &str = "A!BOARD_NAME!BOARD_UNITS!
J!demo.brd!Mon Jan 1 00:00:00 2024!0!0!1000!1000!0.001!mils!DEMO!62 mil!2!UP TO DATE!
S!demo.brd!mils!
A!LAYER_SORT!LAYER_SUBCLASS!LAYER_ARTWORK!LAYER_USE!LAYER_CONDUCTOR!
J!demo.brd!Mon Jan 1 00:00:00 2024!0!0!1000!1000!0.001!mils!DEMO!62 mil!2!UP TO DATE!
S!000001!TOP!POSITIVE!!YES!
S!000002!!!!NO!
S!000003!BOTTOM!POSITIVE!!YES!
A!NET_NAME_SORT!NODE_SORT!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!SUBCLASS!
J!demo.brd!Mon Jan 1 00:00:00 2024!0!0!1000!1000!0.001!mils!DEMO!62 mil!2!UP TO DATE!
S!GND!2!GND!R1!1!A!!
S!GND!2!GND!J1!1!1!!
S!SDA!2!SDA!R1!2!B!!
A!CLASS!SUBCLASS!RECORD_TAG!GRAPHIC_DATA_NAME!GRAPHIC_DATA_NUMBER!GRAPHIC_DATA_1!GRAPHIC_DATA_2!GRAPHIC_DATA_3!GRAPHIC_DATA_4!GRAPHIC_DATA_5!GRAPHIC_DATA_6!GRAPHIC_DATA_7!GRAPHIC_DATA_8!GRAPHIC_DATA_9!GRAPHIC_DATA_10!NET_NAME!VIA_X!VIA_Y!
J!demo.brd!Mon Jan 1 00:00:00 2024!0!0!1000!1000!0.001!mils!DEMO!62 mil!2!UP TO DATE!
S!BOARD GEOMETRY!OUTLINE!1 1 0!LINE!257!0!0!1000!0!0!!!!!!!!!
S!BOARD GEOMETRY!OUTLINE!1 2 0!LINE!257!1000!0!1000!500!0!!!!!!!!!
S!BOARD GEOMETRY!OUTLINE!1 3 0!ARC!256!1000!500!0!500!500!500!500!0!COUNTERCLOCKWISE!!!!!
S!BOARD GEOMETRY!OUTLINE!1 4 0!LINE!257!0!500!0!0!0!!!!!!!!!
S!BOARD GEOMETRY!SILKSCREEN_TOP!2 1 0!LINE!257!10!10!50!10!5!!!!!!!!!
S!VIA CLASS!TOP!3 1!CIRCLE!2!300!300!20!20!!!!!!!GND!300!300!
S!VIA CLASS!BOTTOM!3 2!CIRCLE!2!300!300!20!20!!!!!!!GND!300!300!
A!SYM_NAME!SYM_TYPE!REFDES!CLASS!SUBCLASS!RECORD_TAG!GRAPHIC_DATA_NAME!GRAPHIC_DATA_NUMBER!GRAPHIC_DATA_1!GRAPHIC_DATA_2!GRAPHIC_DATA_3!GRAPHIC_DATA_4!PIN_NUMBER!PIN_NAME!NET_NAME!PIN_X!PIN_Y!
J!demo.brd!Mon Jan 1 00:00:00 2024!0!0!1000!1000!0.001!mils!DEMO!62 mil!2!UP TO DATE!
S!R0603!PACKAGE!R1!PIN!TOP!4 1!FIG_RECTANGLE!6!100!100!30!40!1!A!GND!100!100!
S!R0603!PACKAGE!R1!PIN!SOLDERMASK_TOP!4 2!FIG_RECTANGLE!6!100!100!34!44!1!A!GND!100!100!
S!R0603!PACKAGE!R1!PIN!TOP!5 1!FIG_RECTANGLE!6!160!100!30!40!2!B!SDA!160!100!
S!HDR!PACKAGE!J1!PIN!TOP!6 1!CIRCLE!2!500!200!60!60!1!1!GND!500!200!
S!HDR!PACKAGE!J1!PIN!BOTTOM!6 2!CIRCLE!2!500!200!60!60!1!1!GND!500!200!
S!HDR!PACKAGE!J1!PIN!TOP!7 1!CIRCLE!2!600!200!60!60!2!2!!600!200!
S!HDR!PACKAGE!J1!PIN!BOTTOM!7 2!CIRCLE!2!600!200!60!60!2!2!!600!200!
A!SYM_TYPE!SYM_NAME!REFDES!SYM_MIRROR!SYM_ROTATE!SYM_X!SYM_Y!
J!demo.brd!Mon Jan 1 00:00:00 2024!0!0!1000!1000!0.001!mils!DEMO!62 mil!2!UP TO DATE!
S!PACKAGE!R0603!R1!NO!0.000!130!100!
S!PACKAGE!HDR!J1!YES!90.000!500!200!
S!MECHANICAL!LOGO!!NO!0.000!0!0!
";

    #[test]
    fn parses() {
        assert!(is_allegro(SAMPLE.as_bytes()));
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        assert_eq!(board.parts.len(), 2);
        assert_eq!(board.nets.len(), 2);
        let r1 = board.find_part("R1").unwrap();
        assert_eq!(board.part(r1).package.as_deref(), Some("R0603"));
        let p1 = board.find_pin(r1, "1").unwrap();
        assert_eq!(board.pin(p1).position, Point::new(100.0, 100.0));
        assert_eq!(board.pin(p1).name.as_deref(), Some("A"));
        assert_eq!(board.pin_net_name(p1), Some("GND"));
        assert_eq!(board.pin(p1).side, Side::Top);
        assert!(matches!(
            board.pin(p1).shape,
            Some(PadShape::Rect { width, height, .. }) if width == 30.0 && height == 40.0
        ));
        let j1 = board.find_part("J1").unwrap();
        assert_eq!(board.part(j1).side, Side::Bottom);
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        assert_eq!(board.pin(board.find_pin(j1, "2").unwrap()).net, None);
        assert_eq!(board.vias.len(), 1, "one via, listed per layer");
        assert_eq!(board.outline.len(), 1);
        let top = board.outline[0].iter().map(|p| p.y).fold(0.0, f64::max);
        assert!(top > 990.0, "arc bulges up: {top}");
        assert_eq!(board.silkscreen.len(), 1);
    }
}
