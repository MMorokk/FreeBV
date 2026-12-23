//! HyperLynx BoardSim files (`.hyp`).
//!
//! A signal-integrity exchange format that many CAD tools export (KiCad,
//! Altium, PADS, Allegro). Read from the published HyperLynx `.hyp` file
//! format description. Used here:
//!
//! * `{UNITS=ENGLISH ...}` (inches) or `{UNITS=METRIC ...}` (metres)
//! * `{BOARD ...}`: `PERIMETER_SEGMENT` and `PERIMETER_ARC` outline
//! * `{STACKUP ...}`: signal layer order, to tell top from bottom
//! * `{DEVICES ...}`: reference designators, values and mounting layer
//! * `{PADSTACK=n, drill ...}`: pad shape per layer
//! * `{NET=name ...}`: `PIN`s (with `R="REF.PIN"`) and `VIA`s
//!
//! Coordinates are absolute with +Y up, except in files from KiCad's
//! exporter (recognised by its `F.Cu` layer name), which keep KiCad's
//! Y-down coordinates and are flipped back here.
//!
//! The format lists only pins that are on a net, so unconnected pins are
//! missing, and it has no part outlines or silkscreen.

use std::collections::HashMap;

use freebv_core::{
    BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, TrackSpec, ViaSpec,
};

use crate::geom::segments;
use crate::text::{decode_text, numbered_lines, parse_float};
use crate::{Board, Error, Format};

const F: Format = Format::HyperLynx;

/// True if `bytes` look like a HyperLynx file.
pub fn is_hyperlynx(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("{VERSION=") && crate::text::contains(bytes, b"{UNITS=")
        || (t.starts_with("{UNITS=") && crate::text::contains(bytes, b"{NET="))
}

/// `KEY=value` pairs of one record, plus the leading word. Values may be
/// quoted; quotes are removed.
fn fields(line: &str) -> (String, HashMap<String, String>) {
    let body = line
        .trim()
        .trim_start_matches(['(', '{'])
        .trim_end_matches([')', '}'])
        .trim();
    let mut map = HashMap::new();
    let mut head = String::new();
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0;
    let mut first = true;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' && chars[i] != ',' {
            i += 1;
        }
        let key: String = chars[start..i].iter().collect();
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            let value: String = if chars.get(i) == Some(&'"') {
                i += 1;
                let s = i;
                while i < chars.len() && chars[i] != '"' {
                    i += 1;
                }
                let v = chars[s..i].iter().collect();
                i += 1;
                v
            } else {
                let s = i;
                while i < chars.len() && !chars[i].is_whitespace() && chars[i] != ',' {
                    i += 1;
                }
                chars[s..i].iter().collect()
            };
            if first {
                head = key.clone();
            }
            map.insert(key, value);
        } else if first && !key.is_empty() {
            head = key;
        }
        first = false;
        if i == start {
            i += 1;
        }
    }
    (head, map)
}

/// Comma-separated values of a padstack line, quotes removed.
fn list(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(',')
        .map(|s| s.trim().trim_matches('"').to_owned())
        .collect()
}

#[derive(Debug, Clone, Default)]
struct Stack {
    drill: f64,
    /// (layer name, shape)
    pads: Vec<(String, PadShape)>,
}

/// Parses a HyperLynx file.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);
    let lines = numbered_lines(&text);

    let mut scale = 1000.0; // inches to mils
    let mut signal_layers: Vec<String> = Vec::new();
    let mut devices: Vec<(String, Option<String>, String)> = Vec::new();
    let mut stacks: HashMap<String, Stack> = HashMap::new();
    let mut outline = Vec::new();
    let mut circles = Vec::new();
    // (net, x, y, ref, padstack)
    let mut pins: Vec<(String, Point, String, String)> = Vec::new();
    let mut vias: Vec<(String, Point, String)> = Vec::new();
    // (net, start, end, width, layer)
    let mut tracks: Vec<(String, Point, Point, f64, String)> = Vec::new();

    let mut block = String::new();
    let mut current: Option<String> = None;
    let mut saw_units = false;
    let num = |m: &HashMap<String, String>, k: &str| m.get(k).and_then(|v| parse_float(v));

    for &(_, line) in &lines {
        if let Some(rest) = line.strip_prefix('{') {
            let (head, m) = fields(line);
            block = head.clone();
            match head.as_str() {
                "UNITS" => {
                    saw_units = true;
                    let u = rest.trim_start_matches("UNITS=").to_ascii_uppercase();
                    scale = if u.starts_with("METRIC") {
                        1000.0 / 0.0254
                    } else {
                        1000.0
                    };
                }
                "NET" => current = m.get("NET").cloned(),
                "PADSTACK" => {
                    let v = list(rest.trim_start_matches("PADSTACK="));
                    let name = v.first().cloned().unwrap_or_default();
                    let drill = v.get(1).and_then(|d| parse_float(d)).unwrap_or(0.0) * scale;
                    current = Some(name.clone());
                    stacks.insert(
                        name,
                        Stack {
                            drill,
                            pads: Vec::new(),
                        },
                    );
                }
                _ => {}
            }
            if line.ends_with('}') && head != "NET" && head != "PADSTACK" {
                block.clear();
            }
            continue;
        }
        if line.starts_with('}') {
            block.clear();
            current = None;
            continue;
        }
        if !line.starts_with('(') {
            continue;
        }
        match block.as_str() {
            "STACKUP" => {
                let (head, m) = fields(line);
                if head == "SIGNAL" || head == "PLANE" {
                    if let Some(l) = m.get("L") {
                        if head == "SIGNAL" {
                            signal_layers.push(l.clone());
                        }
                    }
                }
            }
            "DEVICES" => {
                let (_, m) = fields(line);
                if let Some(r) = m.get("REF") {
                    devices.push((
                        r.clone(),
                        m.get("VAL").cloned(),
                        m.get("L").cloned().unwrap_or_default(),
                    ));
                }
            }
            "BOARD" => {
                let (head, m) = fields(line);
                let p =
                    |x: &str, y: &str| Some(Point::new(num(&m, x)? * scale, num(&m, y)? * scale));
                match head.as_str() {
                    "PERIMETER_SEGMENT" => {
                        if let (Some(a), Some(b)) = (p("X1", "Y1"), p("X2", "Y2")) {
                            outline.push((a, b));
                        }
                    }
                    "PERIMETER_ARC" => {
                        if let (Some(a), Some(b), Some(c)) =
                            (p("X1", "Y1"), p("X2", "Y2"), p("XC", "YC"))
                        {
                            if a.distance(b) < 1e-9 {
                                circles.push((c, a.distance(c)));
                            } else {
                                let a0 = (a.y - c.y).atan2(a.x - c.x).to_degrees();
                                let a1 = (b.y - c.y).atan2(b.x - c.x).to_degrees();
                                let sweep = (a1 - a0).rem_euclid(360.0);
                                let mut pts = crate::geom::arc_from(c, a, sweep);
                                *pts.last_mut().unwrap() = b;
                                outline.extend(segments(&pts));
                            }
                        }
                    }
                    _ => {}
                }
            }
            "PADSTACK" => {
                let v = list(line);
                let Some(stack) = current.as_ref().and_then(|s| stacks.get_mut(s)) else {
                    continue;
                };
                // (layer, shape, size x, size y, angle, M|A); A is an
                // anti-pad (clearance), not copper.
                if v.get(5).map(String::as_str) == Some("A") || v.len() < 4 {
                    continue;
                }
                let (Some(w), Some(h)) = (parse_float(&v[2]), parse_float(&v[3])) else {
                    continue;
                };
                let (w, h) = (w * scale, h * scale);
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                let rotation = v.get(4).and_then(|a| parse_float(a)).unwrap_or(0.0);
                let shape = match v[1].as_str() {
                    "1" => PadShape::Rect {
                        width: w,
                        height: h,
                        rotation,
                    },
                    "2" => PadShape::Oval {
                        width: w,
                        height: h,
                        rotation,
                    },
                    _ if (w - h).abs() < 1e-9 => PadShape::Circle { radius: w / 2.0 },
                    _ => PadShape::Oval {
                        width: w,
                        height: h,
                        rotation,
                    },
                };
                stack.pads.push((v[0].clone(), shape));
            }
            "NET" => {
                let Some(net) = &current else { continue };
                let (head, m) = fields(line);
                if head == "SEG" || head == "ARC" {
                    let p = |x: &str, y: &str| {
                        Some(Point::new(num(&m, x)? * scale, num(&m, y)? * scale))
                    };
                    let (Some(a), Some(b), Some(layer)) =
                        (p("X1", "Y1"), p("X2", "Y2"), m.get("L"))
                    else {
                        continue;
                    };
                    let width = num(&m, "W").unwrap_or(0.0) * scale;
                    // Arcs run counter-clockwise from the first point, as
                    // perimeter arcs do.
                    let pts = match p("XC", "YC") {
                        Some(c) if head == "ARC" && a.distance(b) > 1e-9 => {
                            let a0 = (a.y - c.y).atan2(a.x - c.x).to_degrees();
                            let a1 = (b.y - c.y).atan2(b.x - c.x).to_degrees();
                            let sweep = (a1 - a0).rem_euclid(360.0);
                            let mut pts = crate::geom::arc_from(c, a, sweep);
                            *pts.last_mut().unwrap() = b;
                            pts
                        }
                        _ => vec![a, b],
                    };
                    for w in pts.windows(2) {
                        tracks.push((net.clone(), w[0], w[1], width, layer.clone()));
                    }
                    continue;
                }
                let at = match (num(&m, "X"), num(&m, "Y")) {
                    (Some(x), Some(y)) => Point::new(x * scale, y * scale),
                    _ => continue,
                };
                let ps = m.get("P").cloned().unwrap_or_default();
                match head.as_str() {
                    "PIN" => {
                        if let Some(r) = m.get("R") {
                            pins.push((net.clone(), at, r.clone(), ps));
                        }
                    }
                    "VIA" => vias.push((net.clone(), at, ps)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if !saw_units {
        return Err(Error::invalid(F, "missing {UNITS=...}"));
    }

    // KiCad's exporter writes its own Y-down coordinates unchanged, so its
    // boards come out mirrored. Its layer names give it away.
    if signal_layers.iter().any(|l| l == "F.Cu") {
        let flip = |p: &mut Point| p.y = -p.y;
        for (a, b) in &mut outline {
            flip(a);
            flip(b);
        }
        for (c, _) in &mut circles {
            flip(c);
        }
        for pin in &mut pins {
            flip(&mut pin.1);
        }
        for via in &mut vias {
            flip(&mut via.1);
        }
        for t in &mut tracks {
            flip(&mut t.1);
            flip(&mut t.2);
        }
        for st in stacks.values_mut() {
            for (_, shape) in &mut st.pads {
                match shape {
                    PadShape::Rect { rotation, .. }
                    | PadShape::Oval { rotation, .. }
                    | PadShape::Octagon { rotation, .. } => *rotation = -*rotation,
                    _ => {}
                }
            }
        }
    }

    let top = signal_layers.first().cloned();
    let bottom = signal_layers
        .last()
        .cloned()
        .filter(|_| signal_layers.len() > 1);
    let side_of = |layer: &str| {
        if Some(layer) == bottom.as_deref() {
            Side::Bottom
        } else {
            Side::Top
        }
    };

    // Group pins by part, keeping device order first.
    let mut by_part: HashMap<String, Vec<usize>> = HashMap::new();
    let mut order: Vec<String> = devices.iter().map(|d| d.0.clone()).collect();
    for (i, (_, _, r, _)) in pins.iter().enumerate() {
        let part = r.rsplit_once('.').map(|(p, _)| p).unwrap_or(r);
        if !by_part.contains_key(part) && !devices.iter().any(|d| d.0 == part) {
            order.push(part.to_owned());
        }
        by_part.entry(part.to_owned()).or_default().push(i);
    }
    let device_info: HashMap<&str, (&Option<String>, &str)> = devices
        .iter()
        .map(|(r, v, l)| (r.as_str(), (v, l.as_str())))
        .collect();

    let mut b = BoardBuilder::new();
    for path in crate::bvr::chain_segments(outline) {
        b.add_outline_path(path);
    }
    for (c, r) in circles {
        let start = Point::new(c.x + r, c.y);
        let mut pts = crate::geom::arc_from(c, start, 360.0);
        *pts.last_mut().unwrap() = start;
        b.add_outline_path(pts);
    }

    let mut seen = std::collections::HashSet::new();
    for name in order {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(idx) = by_part.get(&name) else {
            continue;
        };
        let (value, layer) = device_info
            .get(name.as_str())
            .copied()
            .unwrap_or((&None, ""));
        let side = side_of(layer);
        let through = idx
            .iter()
            .any(|&i| stacks.get(&pins[i].3).is_some_and(|s| s.drill > 0.0));
        let part = b.add_part(PartSpec {
            name: name.clone(),
            side,
            mount: if through {
                Mount::ThroughHole
            } else {
                Mount::Smd
            },
            value: value.clone().filter(|v| !v.is_empty()),
            ..Default::default()
        });
        for &i in idx {
            let (net, at, r, ps) = &pins[i];
            let number = r.rsplit_once('.').map(|(_, n)| n).unwrap_or("");
            let stack = stacks.get(ps);
            let drill = stack.map(|s| s.drill).filter(|d| *d > 0.0);
            // Pad on the part's side, or on all metal layers (MDEF).
            let side_layer = if side == Side::Bottom {
                bottom.as_deref()
            } else {
                top.as_deref()
            };
            let shape = stack.and_then(|s| {
                s.pads
                    .iter()
                    .find(|(l, _)| Some(l.as_str()) == side_layer)
                    .or_else(|| s.pads.iter().find(|(l, _)| l == "MDEF"))
                    .or(s.pads.first())
                    .map(|(_, sh)| sh.clone())
            });
            let pin_side = if drill.is_some() {
                Side::Both
            } else {
                match stack.and_then(|s| s.pads.first()) {
                    Some((l, _)) if l != "MDEF" => side_of(l),
                    _ => side,
                }
            };
            b.add_pin(
                part,
                PinSpec {
                    number: number.to_owned(),
                    position: *at,
                    side: Some(pin_side),
                    net: Some(net.clone()),
                    shape,
                    drill,
                    ..Default::default()
                },
            );
        }
    }

    for (net, at, ps) in vias {
        let st = stacks.get(&ps);
        b.add_via(ViaSpec {
            position: at,
            layers: None,
            side: None,
            net: Some(net),
            radius: st
                .and_then(|s| s.pads.first())
                .map(|(_, sh)| sh.equivalent_radius()),
            drill: st.map(|s| s.drill).filter(|d| *d > 0.0),
        });
    }

    for (net, a, e, width, layer) in tracks {
        let layer = match signal_layers.iter().position(|l| *l == layer) {
            Some(0) => CopperLayer::Top,
            Some(i) if i + 1 == signal_layers.len() => CopperLayer::Bottom,
            Some(i) => CopperLayer::Inner(i as u16),
            None => continue,
        };
        b.add_track(TrackSpec::new(a, e, width, layer).net(net));
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"{VERSION=2.14}
{UNITS=ENGLISH LENGTH}
{BOARD "demo.kicad_pcb"
  (PERIMETER_SEGMENT X1=0 Y1=0 X2=2 Y2=0)
  (PERIMETER_SEGMENT X1=2 Y1=0 X2=2 Y2=1)
  (PERIMETER_ARC X1=2 Y1=1 X2=0 Y2=1 XC=1 YC=1 R=1)
  (PERIMETER_SEGMENT X1=0 Y1=1 X2=0 Y2=0)
}
{STACKUP
  (SIGNAL T=0.0014 L="F.Cu" M=COPPER)
  (DIELECTRIC T=0.06 C=4.5 L="DE" M="FR4")
  (SIGNAL T=0.0014 L="B.Cu" M=COPPER)
}
{DEVICES
  (? REF="R1" L="F.Cu")
  (RES REF="R2" VAL="10k" L="B.Cu")
  (? REF="J1" L="F.Cu")
}
{PADSTACK=0, 0.04
  ("MDEF", 0, 0.07, 0.07, 0.0, M)
}
{PADSTACK=1, 0.0
  ("F.Cu", 1, 0.03, 0.02, 90.0, M)
}
{PADSTACK=2, 0.0
  ("B.Cu", 1, 0.03, 0.02, 0.0, M)
}
{PADSTACK=3, 0.012
  (MDEF, 0, 0.024, 0.024, 0, M)
  (ADEF, 0, 0.04, 0.04, 0, A)
}
{NET="GND"
  (PIN X=0.5 Y=0.5 R="R1.1" P=1)
  (PIN X=1.5 Y=0.5 R="R2.2" P=2)
  (PIN X=1.0 Y=0.8 R="J1.1" P=0)
  (SEG X1=0.5 Y1=0.5 X2=1.0 Y2=0.8 W=0.01 L="F.Cu")
  (VIA X=0.7 Y=0.6 P=3)
}
{NET=SDA
  (PIN X=0.6 Y=0.5 R="R1.2" P=1)
  (PIN X=1.1 Y=0.8 R=J1.2 P=0)
}
{END}
"#;

    #[test]
    fn parses() {
        assert!(is_hyperlynx(SAMPLE.as_bytes()));
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        assert_eq!(board.parts.len(), 3);
        assert_eq!(board.nets.len(), 2);
        let r2 = board.find_part("R2").unwrap();
        assert_eq!(board.part(r2).side, Side::Bottom);
        assert_eq!(board.part(r2).value.as_deref(), Some("10k"));
        let p = board.pin(board.find_pin(r2, "2").unwrap());
        assert_eq!(
            p.position,
            Point::new(1500.0, -500.0),
            "KiCad export, Y flipped"
        );
        assert_eq!(p.side, Side::Bottom);
        let j1 = board.find_part("J1").unwrap();
        assert_eq!(board.part(j1).mount, Mount::ThroughHole);
        let p = board.pin(board.find_pin(j1, "2").unwrap());
        assert_eq!(p.side, Side::Both);
        assert_eq!(
            board.pin_net_name(board.find_pin(j1, "2").unwrap()),
            Some("SDA")
        );
        let r1 = board.find_part("R1").unwrap();
        let p = board.pin(board.find_pin(r1, "1").unwrap());
        assert!(matches!(p.shape, Some(PadShape::Rect { rotation, .. }) if rotation == -90.0));
        assert_eq!(board.vias.len(), 1);
        assert!((board.vias[0].drill.unwrap() - 12.0).abs() < 1e-9);
        assert_eq!(board.outline.len(), 1);
        // Flipped: the arc that bulged to y = 2 in the file reaches -2.
        let low = board.outline[0].iter().map(|p| p.y).fold(0.0, f64::min);
        assert!(low < -1900.0, "{low}");
    }
}
