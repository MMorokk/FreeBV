//! KiCad board files (`.kicad_pcb`).
//!
//! The file is one S-expression. Read from the public KiCad file format
//! documentation (dev-docs.kicad.org, "Board File Format" and "Footprint
//! Library File Format"). Supported:
//!
//! * `(footprint ...)` (KiCad 6 and later) and `(module ...)` (KiCad 4 and
//!   5) with their `(pad ...)`s, reference and value
//! * the net table and per-pad `(net ...)`, including the newer form without
//!   a net number
//! * `(via ...)`
//! * the board outline from graphics on `Edge.Cuts`
//! * silkscreen lines, arcs, circles, polygons and texts on `F.SilkS` and
//!   `B.SilkS`
//!
//! Units are millimetres with +Y pointing down; the model uses mils with +Y
//! up, so Y is negated. Pad positions in the file are relative to the
//! footprint and not yet rotated; pad angles already include the footprint
//! rotation. Back-side footprints are stored already flipped.

use std::collections::HashMap;

use freebv_core::{
    BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind,
    SilkText, TrackSpec, ViaSpec,
};

use crate::geom::{arc_from, arc_through, segments, MM};
use crate::sexpr::{self, Sx};
use crate::text::decode_text;
use crate::{Board, Error, Format};

const F: Format = Format::KiCad;

/// True if `bytes` look like a KiCad board file.
pub fn is_kicad(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace() && *b != 0xef && *b != 0xbb && *b != 0xbf)
        .unwrap_or(bytes.len());
    bytes[start..].starts_with(b"(kicad_pcb")
}

/// Converts a file point (mm, Y down) to model mils.
fn pt(x: f64, y: f64) -> Point {
    Point::new(x * MM, -y * MM)
}

/// `(name x y ...)` child as a model point.
fn child_pt(sx: &Sx, name: &str) -> Option<Point> {
    let v = sx.nums(name);
    (v.len() >= 2).then(|| pt(v[0], v[1]))
}

/// A footprint's placement, mapping its local points to the board.
#[derive(Clone, Copy)]
struct Place {
    at: Point,
    rot: f64,
}

impl Place {
    const BOARD: Place = Place {
        at: Point::new(0.0, 0.0),
        rot: 0.0,
    };

    fn map(&self, local: Point) -> Point {
        self.at + local.rotated(self.rot)
    }
}

fn layer_of(sx: &Sx) -> Option<&str> {
    sx.find("layer").and_then(|l| l.str_at(1))
}

fn silk_side(layer: &str) -> Option<Side> {
    match layer {
        "F.SilkS" | "F.Silkscreen" => Some(Side::Top),
        "B.SilkS" | "B.Silkscreen" => Some(Side::Bottom),
        _ => None,
    }
}

/// Stroke width of a graphic item in mils.
fn stroke_width(sx: &Sx) -> f64 {
    let w = sx
        .find("stroke")
        .map(|s| s.nums("width"))
        .unwrap_or_else(|| sx.nums("width"));
    w.first().copied().unwrap_or(0.12) * MM
}

/// The paths of one graphic item (`gr_line`, `fp_arc`, ...), mapped through
/// `place`. Circles come back as a closed path.
fn graphic_paths(sx: &Sx, place: Place) -> Vec<Vec<Point>> {
    let kind = sx.head().unwrap_or_default();
    let kind = kind
        .strip_prefix("gr_")
        .or_else(|| kind.strip_prefix("fp_"))
        .unwrap_or("");
    let p = |name: &str| child_pt(sx, name).map(|q| place.map(q));
    let path = match kind {
        "line" => match (p("start"), p("end")) {
            (Some(a), Some(b)) => vec![a, b],
            _ => return Vec::new(),
        },
        "arc" => match (p("start"), p("mid"), p("end")) {
            (Some(a), Some(m), Some(b)) => arc_through(a, m, b),
            // KiCad 5: start is the centre, end the first point, angle
            // the sweep in degrees, clockwise as seen on screen.
            (Some(c), None, Some(s)) => match sx.nums("angle").first() {
                Some(angle) => arc_from(c, s, -angle),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        },
        "circle" => match (p("center"), p("end")) {
            (Some(c), Some(e)) => {
                let mut pts = arc_from(c, e, 360.0);
                *pts.last_mut().unwrap() = e;
                pts
            }
            _ => return Vec::new(),
        },
        "rect" => match (child_pt(sx, "start"), child_pt(sx, "end")) {
            (Some(a), Some(b)) => [a, Point::new(b.x, a.y), b, Point::new(a.x, b.y), a]
                .into_iter()
                .map(|q| place.map(q))
                .collect(),
            _ => return Vec::new(),
        },
        "poly" => {
            let mut pts = poly_points(sx, place);
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
            pts
        }
        _ => return Vec::new(),
    };
    vec![path]
}

/// Points of a `(pts (xy x y) (arc ...) ...)` list.
fn poly_points(sx: &Sx, place: Place) -> Vec<Point> {
    let Some(pts) = sx.find("pts") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in pts.items() {
        match item.head() {
            Some("xy") => {
                if let (Some(x), Some(y)) = (item.num_at(1), item.num_at(2)) {
                    out.push(place.map(pt(x, y)));
                }
            }
            Some("arc") => {
                let p = |name: &str| child_pt(item, name).map(|q| place.map(q));
                if let (Some(a), Some(m), Some(b)) = (p("start"), p("mid"), p("end")) {
                    out.extend(arc_through(a, m, b));
                }
            }
            _ => {}
        }
    }
    out
}

/// A text item as silkscreen, when it is on a silkscreen layer and shown.
fn silk_text(sx: &Sx, text: &str, place: Place, part_rot: f64) -> Option<(Side, SilkText)> {
    let side = silk_side(layer_of(sx)?)?;
    let effects = sx.find("effects");
    let hidden = sx.has_flag("hide")
        || sx.find("hide").and_then(|h| h.str_at(1)) == Some("yes")
        || effects.is_some_and(|e| e.has_flag("hide"));
    if hidden || text.is_empty() {
        return None;
    }
    let at = sx.nums("at");
    if at.len() < 2 {
        return None;
    }
    let height = effects
        .and_then(|e| e.find("font"))
        .map(|f| f.nums("size"))
        .and_then(|s| s.first().copied())
        .unwrap_or(1.0)
        * MM;
    // Text angles are stored relative to the board in KiCad 6 and later.
    let _ = part_rot;
    let rotation = at.get(2).copied().unwrap_or(0.0);
    let mirrored = effects
        .and_then(|e| e.find("justify"))
        .is_some_and(|j| j.has_flag("mirror"));
    Some((
        side,
        SilkText {
            text: text.to_owned(),
            position: place.map(pt(at[0], at[1])),
            height,
            rotation,
            mirrored,
        },
    ))
}

fn pad_shape(pad: &Sx, angle: f64) -> Option<PadShape> {
    let size = pad.nums("size");
    let (w, h) = match size.as_slice() {
        [w, h, ..] => (w * MM, h * MM),
        [w] => (w * MM, w * MM),
        [] => return None,
    };
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let shape = pad.str_at(3).unwrap_or("");
    Some(match shape {
        "circle" => PadShape::Circle { radius: w / 2.0 },
        "oval" => PadShape::Oval {
            width: w,
            height: h,
            rotation: angle,
        },
        "roundrect" if pad.nums("roundrect_rratio").first() >= Some(&0.5) => PadShape::Oval {
            width: w,
            height: h,
            rotation: angle,
        },
        _ => PadShape::Rect {
            width: w,
            height: h,
            rotation: angle,
        },
    })
}

/// Net name of a pad or via: `(net 3 "name")`, or `(net "name")` in newer
/// files, or just `(net 3)` resolved through the board's net table.
fn net_name(sx: &Sx, table: &HashMap<String, String>) -> Option<String> {
    let net = sx.find("net")?;
    match (net.str_at(1), net.str_at(2)) {
        (_, Some(name)) => Some(name.to_owned()),
        (Some(id), None) => Some(table.get(id).cloned().unwrap_or_else(|| id.to_owned())),
        _ => None,
    }
}

/// Parses a KiCad board file.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let text = decode_text(bytes);
    let root = sexpr::parse(&text).map_err(|e| Error::invalid(F, e))?;
    if root.head() != Some("kicad_pcb") {
        return Err(Error::invalid(F, "not a kicad_pcb file"));
    }

    let mut nets = HashMap::new();
    for n in root.all("net") {
        if let (Some(id), Some(name)) = (n.str_at(1), n.str_at(2)) {
            nets.insert(id.to_owned(), name.to_owned());
        }
    }

    let mut b = BoardBuilder::new();
    let mut edges = Vec::new();

    for item in root.items() {
        let Some(head) = item.head() else { continue };
        match head {
            "footprint" | "module" => add_footprint(&mut b, item, &nets, &mut edges),
            "via" => {
                if let Some(at) = child_pt(item, "at") {
                    let size = item.nums("size");
                    let drill = item.nums("drill");
                    b.add_via(ViaSpec {
                        position: at,
                        layers: None,
                        side: None,
                        net: net_name(item, &nets),
                        radius: size.first().map(|s| s * MM / 2.0),
                        drill: drill.first().map(|d| d * MM),
                    });
                }
            }
            "segment" | "arc" => add_track(&mut b, item, &nets),
            h if h.starts_with("gr_") => {
                let Some(layer) = layer_of(item) else {
                    continue;
                };
                if layer == "Edge.Cuts" {
                    for path in graphic_paths(item, Place::BOARD) {
                        edges.push(path);
                    }
                } else if let Some(side) = silk_side(layer) {
                    if head == "gr_text" {
                        let text = item.str_at(1).unwrap_or_default();
                        if let Some((side, t)) = silk_text(item, text, Place::BOARD, 0.0) {
                            b.add_silk(Silk {
                                side,
                                part: None,
                                width: 0.0,
                                kind: SilkKind::Text(t),
                            });
                        }
                    } else {
                        add_silk_paths(&mut b, item, Place::BOARD, side, None);
                    }
                }
            }
            _ => {}
        }
    }

    // Join outline edges into closed paths. Circles are closed already.
    let mut loose = Vec::new();
    for path in edges {
        if path.len() > 2 && path[0].distance(path[path.len() - 1]) < 1e-6 {
            b.add_outline_path(path);
        } else {
            loose.extend(segments(&path));
        }
    }
    for path in crate::bvr::chain_segments(loose) {
        b.add_outline_path(path);
    }
    Ok(b.finish())
}

/// The copper layer named `name` (`F.Cu`, `B.Cu`, `In2.Cu`).
fn copper_layer(name: &str) -> Option<CopperLayer> {
    match name {
        "F.Cu" => Some(CopperLayer::Top),
        "B.Cu" => Some(CopperLayer::Bottom),
        _ => name
            .strip_prefix("In")
            .and_then(|r| r.strip_suffix(".Cu"))
            .and_then(|n| n.parse().ok())
            .map(CopperLayer::Inner),
    }
}

/// A `segment` or `arc` track.
fn add_track(b: &mut BoardBuilder, item: &Sx, nets: &HashMap<String, String>) {
    let Some(layer) = layer_of(item).and_then(copper_layer) else {
        return;
    };
    let width = item.nums("width").first().copied().unwrap_or(0.0) * MM;
    let net = net_name(item, nets);
    let p = |name: &str| child_pt(item, name);
    let path = match (item.head(), p("start"), p("mid"), p("end")) {
        (Some("arc"), Some(a), Some(m), Some(e)) => arc_through(a, m, e),
        (_, Some(a), _, Some(e)) => vec![a, e],
        _ => return,
    };
    for w in path.windows(2) {
        let mut spec = TrackSpec::new(w[0], w[1], width, layer);
        spec.net = net.clone();
        b.add_track(spec);
    }
}

fn add_silk_paths(
    b: &mut BoardBuilder,
    item: &Sx,
    place: Place,
    side: Side,
    part: Option<freebv_core::PartId>,
) {
    let width = stroke_width(item);
    for path in graphic_paths(item, place) {
        b.add_silk(Silk {
            side,
            part,
            width,
            kind: SilkKind::Path(path),
        });
    }
}

fn add_footprint(
    b: &mut BoardBuilder,
    fp: &Sx,
    nets: &HashMap<String, String>,
    edges: &mut Vec<Vec<Point>>,
) {
    let side = match layer_of(fp) {
        Some("B.Cu") => Side::Bottom,
        _ => Side::Top,
    };
    let at = fp.nums("at");
    let place = Place {
        at: pt(
            at.first().copied().unwrap_or(0.0),
            at.get(1).copied().unwrap_or(0.0),
        ),
        rot: at.get(2).copied().unwrap_or(0.0),
    };

    // Reference and value: KiCad 8 properties, or older fp_text items.
    let mut reference = None;
    let mut value = None;
    for p in fp.all("property") {
        match (p.str_at(1), p.str_at(2)) {
            (Some("Reference"), Some(v)) => reference = Some(v.to_owned()),
            (Some("Value"), Some(v)) => value = Some(v.to_owned()),
            _ => {}
        }
    }
    for t in fp.all("fp_text") {
        match (t.str_at(1), t.str_at(2)) {
            (Some("reference"), Some(v)) if reference.is_none() => reference = Some(v.to_owned()),
            (Some("value"), Some(v)) if value.is_none() => value = Some(v.to_owned()),
            _ => {}
        }
    }

    // Electrical pads. Mechanical holes and paste-only apertures (common
    // under exposed pads) are not pins.
    let on_copper = |p: &Sx| {
        p.find("layers").is_some_and(|l| {
            l.items()[1..]
                .iter()
                .filter_map(Sx::atom)
                .any(|l| l.ends_with(".Cu"))
        })
    };
    let pads: Vec<&Sx> = fp
        .all("pad")
        .filter(|p| p.str_at(2) != Some("np_thru_hole") && on_copper(p))
        .collect();
    if pads.is_empty() {
        return;
    }
    let through = pads.iter().any(|p| p.str_at(2) == Some("thru_hole"));
    let package = fp
        .str_at(1)
        .map(|lib_id| lib_id.rsplit(':').next().unwrap_or(lib_id).to_owned())
        .filter(|s| !s.is_empty());
    let name = reference.unwrap_or_default();
    let part = b.add_part(PartSpec {
        name: name.clone(),
        side,
        mount: if through {
            Mount::ThroughHole
        } else {
            Mount::Smd
        },
        origin: Some(place.at),
        rotation: Some(place.rot),
        value: value.filter(|v| !v.is_empty()),
        package,
        outline: Vec::new(),
    });
    // KiCad 7 and later: `(attr smd dnp)` marks a do-not-populate part.
    if fp.find("attr").is_some_and(|a| a.has_flag("dnp")) {
        b.part_mut(part).dnp = true;
    }

    for pad in pads {
        let pad_at = pad.nums("at");
        if pad_at.len() < 2 {
            continue;
        }
        let position = place.map(pt(pad_at[0], pad_at[1]));
        let angle = pad_at.get(2).copied().unwrap_or(0.0);
        let kind = pad.str_at(2).unwrap_or("smd");
        let layers: Vec<&str> = pad
            .find("layers")
            .map(|l| l.items()[1..].iter().filter_map(Sx::atom).collect())
            .unwrap_or_default();
        let pad_side = if kind == "thru_hole" {
            Side::Both
        } else if layers.contains(&"B.Cu") && !layers.contains(&"F.Cu") {
            Side::Bottom
        } else if layers.contains(&"F.Cu") && !layers.contains(&"B.Cu") {
            Side::Top
        } else if layers.iter().any(|l| l.starts_with('*')) {
            Side::Both
        } else {
            side
        };
        let drill = pad
            .find("drill")
            .map(|d| {
                d.items()[1..]
                    .iter()
                    .filter_map(|a| a.atom()?.parse::<f64>().ok())
                    .fold(f64::INFINITY, f64::min)
            })
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d * MM);
        b.add_pin(
            part,
            PinSpec {
                number: pad.str_at(1).unwrap_or_default().to_owned(),
                name: pad
                    .find("pinfunction")
                    .and_then(|f| f.str_at(1))
                    .map(str::to_owned),
                position,
                side: Some(pad_side),
                net: net_name(pad, nets),
                radius: None,
                shape: pad_shape(pad, angle),
                drill,
                probe: None,
            },
        );
    }

    for item in fp.items() {
        let Some(head) = item.head() else { continue };
        if !head.starts_with("fp_") && head != "property" {
            continue;
        }
        let Some(layer) = layer_of(item) else {
            continue;
        };
        if layer == "Edge.Cuts" {
            edges.extend(graphic_paths(item, place));
            continue;
        }
        let Some(silk) = silk_side(layer) else {
            continue;
        };
        match head {
            "fp_text" | "property" => {
                let text = match (head, item.str_at(1), item.str_at(2)) {
                    ("property", Some("Reference"), Some(v)) => v,
                    ("property", ..) => continue,
                    (_, Some("reference" | "value" | "user"), Some(v)) => v,
                    _ => continue,
                };
                let text = if text == "${REFERENCE}" {
                    name.clone()
                } else {
                    text.to_owned()
                };
                if let Some((s, t)) = silk_text(item, &text, place, place.rot) {
                    b.add_silk(Silk {
                        side: s,
                        part: Some(part),
                        width: 0.0,
                        kind: SilkKind::Text(t),
                    });
                }
            }
            _ => add_silk_paths(b, item, place, silk, Some(part)),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"(kicad_pcb (version 20221018) (generator pcbnew)
  (net 0 "")
  (net 1 "GND")
  (net 2 "/SDA")
  (gr_rect (start 0 0) (end 50 -0) (layer "Dwgs.User"))
  (gr_line (start 0 0) (end 50 0) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 50 0) (end 50 30) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
  (gr_arc (start 50 30) (mid 25 40) (end 0 30) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 0 30) (end 0 0) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts"))
  (footprint "Resistor_SMD:R_0603" (layer "F.Cu")
    (at 10 10 90)
    (fp_text reference "R1" (at 0 -1.5 90) (layer "F.SilkS")
      (effects (font (size 1 1) (thickness 0.15))))
    (fp_text value "10k" (at 0 1.5 90) (layer "F.Fab"))
    (fp_line (start -1 -0.5) (end 1 -0.5) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
    (pad "1" smd roundrect (at -0.8 0 90) (size 0.8 0.9) (layers "F.Cu" "F.Paste" "F.Mask") (net 1 "GND"))
    (pad "2" smd roundrect (at 0.8 0 90) (size 0.8 0.9) (layers "F.Cu" "F.Paste" "F.Mask") (net 2 "/SDA") (pinfunction "SDA"))
  )
  (footprint "Conn:PinHeader_1x02" (layer "B.Cu")
    (at 30 20)
    (property "Reference" "J1" (at 0 0) (layer "B.SilkS") (effects (font (size 1 1)) (justify mirror)))
    (property "Value" "CONN" (at 0 0) (layer "B.Fab"))
    (pad "1" thru_hole rect (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net 1 "GND"))
    (pad "2" thru_hole oval (at 0 2.54) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net "/SDA"))
    (pad "" np_thru_hole circle (at 3 0) (size 2 2) (drill 2) (layers "*.Cu"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "B.Paste"))
  )
  (footprint "Logo" (layer "F.Cu") (at 1 1) (fp_text reference "G1" (at 0 0) (layer "F.SilkS")))
  (footprint "R_0402" (layer "F.Cu") (at 40 10) (attr smd dnp)
    (fp_text reference "R9" (at 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.5 0.5) (layers "F.Cu")))
  (via (at 20 20) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
)
"#;

    fn near(a: Point, x_mm: f64, y_mm: f64) -> bool {
        a.distance(pt(x_mm, y_mm)) < 1e-6
    }

    #[test]
    fn parses() {
        assert!(is_kicad(SAMPLE.as_bytes()));
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        assert_eq!(board.parts.len(), 3, "logo without pads is skipped");
        let r9 = board.part(board.find_part("R9").unwrap());
        assert!(r9.dnp);
        assert!(!board.part(board.find_part("R1").unwrap()).dnp);
        assert_eq!(board.nets.len(), 2);

        let r1 = board.find_part("R1").unwrap();
        let part = board.part(r1);
        assert_eq!(part.value.as_deref(), Some("10k"));
        assert_eq!(part.package.as_deref(), Some("R_0603"));
        // Rotated 90 degrees counter-clockwise: local -X goes to board +Y
        // in KiCad's Y-down coordinates.
        let p1 = board.pin(board.find_pin(r1, "1").unwrap());
        assert!(near(p1.position, 10.0, 10.8), "{:?}", p1.position);
        assert_eq!(
            board.pin_net_name(board.find_pin(r1, "1").unwrap()),
            Some("GND")
        );
        let p2 = board.pin(board.find_pin(r1, "2").unwrap());
        assert_eq!(p2.name.as_deref(), Some("SDA"));
        assert_eq!(p2.side, Side::Top);

        let j1 = board.find_part("J1").unwrap();
        let part = board.part(j1);
        assert_eq!(part.side, Side::Bottom);
        assert_eq!(part.mount, Mount::ThroughHole);
        assert_eq!(part.pins.len(), 2, "holes and paste apertures are not pins");
        let p = board.pin(board.find_pin(j1, "2").unwrap());
        assert_eq!(p.side, Side::Both);
        assert!((p.drill.unwrap() - 1.0 * MM).abs() < 1e-9);
        assert!(matches!(p.shape, Some(PadShape::Oval { .. })));
        assert_eq!(
            board.pin_net_name(board.find_pin(j1, "2").unwrap()),
            Some("/SDA")
        );

        assert_eq!(board.vias.len(), 1);
        assert_eq!(board.vias[0].net, board.find_net("GND"));

        assert!(!board.outline_is_generated);
        assert_eq!(board.outline.len(), 1);
        let o = &board.outline[0];
        assert!(o[0].distance(o[o.len() - 1]) < 1e-6, "closed outline");
        // The arc bulges to y = 40 mm (down in KiCad, so -Y here).
        let low = o.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        assert!((low - (-40.0 * MM)).abs() < 10.0, "{low}");

        let texts: Vec<_> = board
            .silkscreen
            .iter()
            .filter_map(|s| match &s.kind {
                SilkKind::Text(t) => Some((s.side, t.text.as_str(), t.mirrored)),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&(Side::Top, "R1", false)));
        assert!(texts.contains(&(Side::Bottom, "J1", true)));
    }
}
