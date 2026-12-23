//! IPC-2581 (`.xml`, often zipped), revisions B and C.
//!
//! Read from the IPC-2581 standard, which the IPC-2581 Consortium publishes
//! free of charge with its XML schema. Used here, from the first `<Step>`:
//!
//! * `<CadHeader units>`; `<Layer>` sides and functions
//! * `<DictionaryStandard>` pad primitives (circle, rectangle, oval, ...)
//! * `<Profile>`: the board outline
//! * `<Package>` pins and `<Component>` placements (`Xform` rotation and
//!   mirror: rotated first, then mirrored in X), used for pins that have
//!   no copper pad in the layer features
//! * copper `<LayerFeature>` sets: the net and pad shape of each pin
//!   (`PinRef`), and vias in drill layers
//! * silkscreen lines, polylines and outlines
//!
//! Zipped files are unpacked in memory. Some exporters prefix names with
//! `CMP:`, `PIN:` or `NET:`; the prefixes are dropped.

use std::collections::HashMap;

use freebv_core::{
    BoardBuilder, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind, ViaSpec,
};
use roxmltree::{Document, Node, ParsingOptions};

use crate::geom::{arc_from, MM};
use crate::text::decode_text;
use crate::{Board, Error, Format};

const F: Format = Format::Ipc2581;

fn is_ipc_xml(head: &[u8]) -> bool {
    crate::text::contains(&head[..head.len().min(4096)], b"<IPC-2581")
}

/// The zip entry holding the IPC-2581 XML, if this is such a zip.
fn xml_entry<'a>(bytes: &'a [u8]) -> Option<crate::zip::Entry<'a>> {
    if !crate::zip::is_zip(bytes) {
        return None;
    }
    crate::zip::entries(bytes)?
        .into_iter()
        .find(|e| e.name.to_ascii_lowercase().ends_with(".xml") && is_ipc_xml(&e.head(4096)))
}

/// True for IPC-2581 XML, plain or as the XML file in a zip.
pub fn is_ipc2581(bytes: &[u8]) -> bool {
    is_ipc_xml(bytes) || xml_entry(bytes).is_some()
}

/// Drops exporter prefixes such as `CMP:`, `PIN:` and `NET:`.
fn bare(s: &str) -> &str {
    for p in ["CMP:", "PIN:", "NET:", "PKG:"] {
        if let Some(r) = s.strip_prefix(p) {
            return r;
        }
    }
    s
}

fn attr_f(n: Node, name: &str) -> Option<f64> {
    n.attribute(name)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn children<'a, 'i>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.has_tag_name(name))
}

/// `Xform` rotation (degrees counter-clockwise) and mirror flag.
fn xform(n: Node) -> (f64, bool) {
    child(n, "Xform")
        .map(|x| {
            (
                attr_f(x, "rotation").unwrap_or(0.0),
                x.attribute("mirror") == Some("true"),
            )
        })
        .unwrap_or((0.0, false))
}

/// Parses an IPC-2581 file, plain XML or zipped.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let owned;
    let xml: &[u8] = if let Some(e) = xml_entry(bytes) {
        owned = e
            .read()
            .ok_or_else(|| Error::invalid(F, "could not unpack the zip file"))?;
        &owned
    } else {
        bytes
    };
    let text = decode_text(xml);
    let opts = ParsingOptions {
        allow_dtd: true,
        nodes_limit: u32::MAX,
    };
    let doc = Document::parse_with_options(&text, opts).map_err(|e| Error::Parse {
        format: F,
        line: e.pos().row as usize,
        message: e.to_string(),
    })?;
    let root = doc.root_element();
    if root.tag_name().name() != "IPC-2581" {
        return Err(Error::invalid(F, "not an IPC-2581 file"));
    }

    let ecad = root
        .descendants()
        .find(|n| n.has_tag_name("Ecad"))
        .ok_or_else(|| Error::invalid(F, "no <Ecad> section"))?;
    let units = ecad
        .descendants()
        .find(|n| n.has_tag_name("CadHeader"))
        .and_then(|h| h.attribute("units"))
        .unwrap_or("MILLIMETER");
    let scale = match units {
        "INCH" => 1000.0,
        "MICRON" => MM / 1000.0,
        "MILS" | "MIL" => 1.0,
        _ => MM,
    };
    let pt = |n: Node, x: &str, y: &str| -> Option<Point> {
        Some(Point::new(attr_f(n, x)? * scale, attr_f(n, y)? * scale))
    };

    // Layers: side and function.
    let mut layer_side: HashMap<&str, Side> = HashMap::new();
    let mut copper: Vec<&str> = Vec::new();
    let mut silk: Vec<&str> = Vec::new();
    for l in ecad.descendants().filter(|n| n.has_tag_name("Layer")) {
        let Some(name) = l.attribute("name") else {
            continue;
        };
        let side = match l.attribute("side") {
            Some("TOP") => Side::Top,
            Some("BOTTOM") => Side::Bottom,
            _ => Side::Both,
        };
        layer_side.insert(name, side);
        match l.attribute("layerFunction").unwrap_or_default() {
            "CONDUCTOR" | "SIGNAL" | "PLANE" | "MIXED" | "POWER_GROUND" | "CONDFILM" => {
                copper.push(name)
            }
            "SILKSCREEN" | "LEGEND" => silk.push(name),
            _ => {}
        }
    }

    // Standard pad primitives.
    let mut prims: HashMap<&str, (String, f64, f64)> = HashMap::new();
    for e in root
        .descendants()
        .filter(|n| n.has_tag_name("EntryStandard"))
    {
        let (Some(id), Some(shape)) = (e.attribute("id"), e.first_element_child()) else {
            continue;
        };
        let kind = shape.tag_name().name().to_owned();
        let (w, h) = match kind.as_str() {
            "Circle" => {
                let d = attr_f(shape, "diameter").unwrap_or(0.0);
                (d, d)
            }
            _ => (
                attr_f(shape, "width").unwrap_or(0.0),
                attr_f(shape, "height").unwrap_or(0.0),
            ),
        };
        prims.insert(id, (kind, w * scale, h * scale));
    }
    let shape_of = |n: Node, rotation: f64| -> Option<PadShape> {
        let id = child(n, "StandardPrimitiveRef")?.attribute("id")?;
        let (kind, w, h) = prims.get(id)?;
        let (w, h) = (*w, *h);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        Some(match kind.as_str() {
            "Circle" => PadShape::Circle { radius: w / 2.0 },
            "Oval" => PadShape::Oval {
                width: w,
                height: h,
                rotation,
            },
            "Octagon" => PadShape::Octagon {
                width: w,
                height: h,
                rotation,
            },
            _ => PadShape::Rect {
                width: w,
                height: h,
                rotation,
            },
        })
    };

    let step = ecad
        .descendants()
        .find(|n| n.has_tag_name("Step"))
        .ok_or_else(|| Error::invalid(F, "no <Step> in this file"))?;

    let mut b = BoardBuilder::new();

    // Outline.
    if let Some(profile) = child(step, "Profile") {
        for poly in profile
            .descendants()
            .filter(|n| n.has_tag_name("Polygon") || n.has_tag_name("Cutout"))
        {
            let path = poly_path(poly, scale);
            b.add_outline_path(path);
        }
    }

    // Pin nets and shapes from copper features: (component, pin) -> ...
    #[allow(clippy::type_complexity)]
    let mut pin_info: HashMap<
        (String, String),
        (Option<String>, Option<PadShape>, Side, Option<Point>),
    > = HashMap::new();
    let mut vias: Vec<(Point, Option<String>, f64)> = Vec::new();
    for lf in children(step, "LayerFeature") {
        let layer = lf.attribute("layerRef").unwrap_or_default();
        let is_copper = copper.contains(&layer);
        let is_drill = layer.starts_with("DRILL") || layer.starts_with("SLOT");
        let is_silk = silk.contains(&layer);
        let side = layer_side.get(layer).copied().unwrap_or(Side::Both);
        for set in children(lf, "Set") {
            let net = set
                .attribute("net")
                .map(|n| bare(n).to_owned())
                .filter(|n| !n.is_empty() && n != "No Net");
            if is_copper {
                for pad in children(set, "Pad") {
                    let Some(pr) = child(pad, "PinRef") else {
                        continue;
                    };
                    let (Some(c), Some(p)) = (pr.attribute("componentRef"), pr.attribute("pin"))
                    else {
                        continue;
                    };
                    let (rot, mirror) = xform(pad);
                    let shape = shape_of(pad, if mirror { -rot } else { rot });
                    let key = (bare(c).to_owned(), bare(p).to_owned());
                    let at = child(pad, "Location").and_then(|l| pt(l, "x", "y"));
                    let entry =
                        pin_info
                            .entry(key)
                            .or_insert((net.clone(), shape.clone(), side, at));
                    if entry.0.is_none() {
                        entry.0 = net.clone();
                    }
                    if entry.2 != side {
                        entry.2 = Side::Both;
                    }
                }
            } else if is_drill {
                for hole in children(set, "Hole") {
                    if hole.attribute("platingStatus") != Some("VIA") {
                        continue;
                    }
                    if let Some(at) = pt(hole, "x", "y") {
                        let d = attr_f(hole, "diameter").unwrap_or(0.0) * scale;
                        vias.push((at, net.clone(), d));
                    }
                }
            } else if is_silk && side != Side::Both {
                for path in feature_paths(set, scale) {
                    b.add_silk(Silk {
                        side,
                        part: None,
                        width: 0.0,
                        kind: SilkKind::Path(path),
                    });
                }
            }
        }
    }

    // Packages: pin number -> (local position, pin node).
    let mut packages: HashMap<&str, Vec<(String, Point, Node)>> = HashMap::new();
    for pkg in children(step, "Package") {
        let Some(name) = pkg.attribute("name") else {
            continue;
        };
        let pins = children(pkg, "Pin")
            .filter_map(|p| {
                let num = bare(p.attribute("number")?).to_owned();
                let at = child(p, "Location").and_then(|l| pt(l, "x", "y"))?;
                Some((num, at, p))
            })
            .collect();
        packages.insert(name, pins);
    }

    for comp in children(step, "Component") {
        let Some(name) = comp.attribute("refDes").map(bare) else {
            continue;
        };
        let Some(pins) = comp.attribute("packageRef").and_then(|p| packages.get(p)) else {
            continue;
        };
        if pins.is_empty() {
            continue;
        }
        let at = child(comp, "Location")
            .and_then(|l| pt(l, "x", "y"))
            .unwrap_or_default();
        let (rot, mirror) = xform(comp);
        let layer = comp.attribute("layerRef").unwrap_or_default();
        let side = match layer_side.get(layer) {
            Some(Side::Bottom) => Side::Bottom,
            Some(Side::Top) => Side::Top,
            _ if mirror => Side::Bottom,
            _ => Side::Top,
        };
        let map = |p: Point| {
            let q = p.rotated(rot);
            at + if mirror { Point::new(-q.x, q.y) } else { q }
        };
        let through = comp.attribute("mountType") == Some("THMT")
            || pins
                .iter()
                .any(|(_, _, n)| n.attribute("type") == Some("THRU"));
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
            package: comp
                .attribute("packageRef")
                .map(|p| p.strip_prefix("KI:").unwrap_or(p).to_owned()),
            outline: Vec::new(),
        });
        for (number, local, node) in pins {
            let info = pin_info.get(&(name.to_owned(), number.clone()));
            let thru = node.attribute("type") == Some("THRU");
            let (prot, pmirror) = xform(*node);
            let angle = {
                let a = rot + prot;
                if mirror != pmirror {
                    -a
                } else {
                    a
                }
            };
            b.add_pin(
                part,
                PinSpec {
                    number: number.clone(),
                    // The copper pad's own position is authoritative;
                    // exporters disagree on how mirrored packages are
                    // stored.
                    position: info.and_then(|i| i.3).unwrap_or_else(|| map(*local)),
                    side: Some(if thru {
                        Side::Both
                    } else {
                        info.map(|i| i.2)
                            .filter(|s| *s != Side::Both)
                            .unwrap_or(side)
                    }),
                    net: info.and_then(|i| i.0.clone()),
                    shape: info
                        .and_then(|i| i.1.clone())
                        .or_else(|| shape_of(*node, angle)),
                    ..Default::default()
                },
            );
        }
    }

    for (at, net, drill) in vias {
        b.add_via(ViaSpec {
            position: at,
            layers: None,
            side: None,
            net,
            radius: None,
            drill: (drill > 0.0).then_some(drill),
        });
    }

    Ok(b.finish())
}

/// Points of a `<Polygon>` or `<Polyline>`: `PolyBegin`, then
/// `PolyStepSegment` and `PolyStepCurve` (arc around a centre, clockwise
/// when `clockwise="true"`).
fn poly_path(poly: Node, scale: f64) -> Vec<Point> {
    let mut pts: Vec<Point> = Vec::new();
    for s in poly.children().filter(Node::is_element) {
        let p = match (attr_f(s, "x"), attr_f(s, "y")) {
            (Some(x), Some(y)) => Point::new(x * scale, y * scale),
            _ => continue,
        };
        match s.tag_name().name() {
            "PolyBegin" | "PolyStepSegment" => pts.push(p),
            "PolyStepCurve" => {
                let (Some(&start), Some(cx), Some(cy)) =
                    (pts.last(), attr_f(s, "centerX"), attr_f(s, "centerY"))
                else {
                    pts.push(p);
                    continue;
                };
                let c = Point::new(cx * scale, cy * scale);
                let a0 = (start.y - c.y).atan2(start.x - c.x).to_degrees();
                let a1 = (p.y - c.y).atan2(p.x - c.x).to_degrees();
                let mut sweep = (a1 - a0).rem_euclid(360.0);
                if sweep < 1e-9 {
                    sweep = 360.0;
                }
                if s.attribute("clockwise") == Some("true") {
                    sweep -= 360.0;
                }
                let mut arc = arc_from(c, start, sweep);
                *arc.last_mut().unwrap() = p;
                pts.extend(arc.into_iter().skip(1));
            }
            _ => {}
        }
    }
    pts
}

/// Drawn paths of a feature set: `Line`, `Polyline`, `Arc` and outlined
/// `Polygon`s.
fn feature_paths(set: Node, scale: f64) -> Vec<Vec<Point>> {
    let mut out = Vec::new();
    for n in set.descendants().filter(Node::is_element) {
        match n.tag_name().name() {
            "Line" => {
                if let (Some(a), Some(b), Some(c), Some(d)) = (
                    attr_f(n, "startX"),
                    attr_f(n, "startY"),
                    attr_f(n, "endX"),
                    attr_f(n, "endY"),
                ) {
                    out.push(vec![
                        Point::new(a * scale, b * scale),
                        Point::new(c * scale, d * scale),
                    ]);
                }
            }
            "Polyline" | "Polygon" => {
                let p = poly_path(n, scale);
                if p.len() >= 2 {
                    out.push(p);
                }
            }
            "Arc" => {
                let (Some(sx), Some(sy), Some(ex), Some(ey), Some(cx), Some(cy)) = (
                    attr_f(n, "startX"),
                    attr_f(n, "startY"),
                    attr_f(n, "endX"),
                    attr_f(n, "endY"),
                    attr_f(n, "centerX"),
                    attr_f(n, "centerY"),
                ) else {
                    continue;
                };
                let (s, e, c) = (
                    Point::new(sx * scale, sy * scale),
                    Point::new(ex * scale, ey * scale),
                    Point::new(cx * scale, cy * scale),
                );
                let a0 = (s.y - c.y).atan2(s.x - c.x).to_degrees();
                let a1 = (e.y - c.y).atan2(e.x - c.x).to_degrees();
                let mut sweep = (a1 - a0).rem_euclid(360.0);
                if sweep < 1e-9 {
                    sweep = 360.0;
                }
                if n.attribute("clockwise") == Some("true") {
                    sweep -= 360.0;
                }
                out.push(arc_from(c, s, sweep));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Content roleRef="Owner">
    <DictionaryStandard units="MILLIMETER">
      <EntryStandard id="RECT_1"><RectCenter width="1.0" height="0.5"/></EntryStandard>
      <EntryStandard id="CIRCLE_2"><Circle diameter="1.6"/></EntryStandard>
    </DictionaryStandard>
  </Content>
  <Ecad name="demo">
    <CadHeader units="MILLIMETER"/>
    <CadData>
      <Layer name="F.Cu" layerFunction="CONDUCTOR" side="TOP" polarity="POSITIVE"/>
      <Layer name="B.Cu" layerFunction="CONDUCTOR" side="BOTTOM" polarity="POSITIVE"/>
      <Layer name="F.Silk" layerFunction="SILKSCREEN" side="TOP" polarity="POSITIVE"/>
      <Step name="demo">
        <Profile>
          <Polygon>
            <PolyBegin x="0" y="0"/>
            <PolyStepSegment x="20" y="0"/>
            <PolyStepCurve x="20" y="10" centerX="20" centerY="5" clockwise="false"/>
            <PolyStepSegment x="0" y="10"/>
            <PolyStepSegment x="0" y="0"/>
          </Polygon>
        </Profile>
        <Package name="R0603">
          <Pin number="1" type="SURFACE"><Location x="-0.8" y="0"/><StandardPrimitiveRef id="RECT_1"/></Pin>
          <Pin number="2" type="SURFACE"><Location x="0.8" y="0"/><StandardPrimitiveRef id="RECT_1"/></Pin>
        </Package>
        <Package name="HDR">
          <Pin number="1" type="THRU"><Location x="0" y="0"/><StandardPrimitiveRef id="CIRCLE_2"/></Pin>
          <Pin number="2" type="THRU"><Location x="2.54" y="0"/><StandardPrimitiveRef id="CIRCLE_2"/></Pin>
        </Package>
        <Component refDes="CMP:R1" packageRef="R0603" layerRef="F.Cu" mountType="SMT">
          <Xform rotation="90"/><Location x="5" y="5"/>
        </Component>
        <Component refDes="CMP:J1" packageRef="HDR" layerRef="B.Cu" mountType="THMT">
          <Xform rotation="90" mirror="true"/><Location x="10" y="5"/>
        </Component>
        <LayerFeature layerRef="F.Cu">
          <Set net="NET:GND">
            <Pad><Xform rotation="90"/><Location x="5" y="4.2"/><StandardPrimitiveRef id="RECT_1"/><PinRef pin="PIN:1" componentRef="CMP:R1"/></Pad>
          </Set>
          <Set net="SDA">
            <Pad><Location x="10" y="7.54"/><StandardPrimitiveRef id="CIRCLE_2"/><PinRef pin="2" componentRef="J1"/></Pad>
          </Set>
        </LayerFeature>
        <LayerFeature layerRef="DRILL:F.Cu_B.Cu">
          <Set net="NET:GND"><Hole name="H1" diameter="0.3" platingStatus="VIA" x="15" y="5"/></Set>
        </LayerFeature>
        <LayerFeature layerRef="F.Silk">
          <Set><Features><Line startX="1" startY="1" endX="2" endY="1"/></Features></Set>
        </LayerFeature>
      </Step>
    </CadData>
  </Ecad>
</IPC-2581>
"#;

    fn near(a: Point, x_mm: f64, y_mm: f64) -> bool {
        a.distance(Point::new(x_mm * MM, y_mm * MM)) < 1e-6
    }

    #[test]
    fn parses_plain_and_zipped() {
        for bytes in [
            SAMPLE.as_bytes().to_vec(),
            crate::zip::tests::make("demo.xml", SAMPLE.as_bytes()),
        ] {
            assert!(is_ipc2581(&bytes));
            let board = parse(&bytes).unwrap();
            board.validate().unwrap();
            assert_eq!(board.parts.len(), 2);
            let r1 = board.find_part("R1").unwrap();
            let p1 = board.find_pin(r1, "1").unwrap();
            assert!(near(board.pin(p1).position, 5.0, 4.2));
            assert_eq!(board.pin_net_name(p1), Some("GND"));
            assert!(matches!(
                board.pin(p1).shape,
                Some(PadShape::Rect { rotation, .. }) if rotation == 90.0
            ));
            let j1 = board.find_part("J1").unwrap();
            assert_eq!(board.part(j1).side, Side::Bottom);
            assert_eq!(board.part(j1).mount, Mount::ThroughHole);
            let p2 = board.find_pin(j1, "2").unwrap();
            assert!(
                near(board.pin(p2).position, 10.0, 7.54),
                "rotate, then mirror"
            );
            assert_eq!(board.pin_net_name(p2), Some("SDA"));
            assert_eq!(board.pin(p2).side, Side::Both);
            assert_eq!(board.vias.len(), 1);
            assert_eq!(board.outline.len(), 1);
            let right = board.outline[0].iter().map(|p| p.x).fold(0.0, f64::max);
            assert!(right > 24.9 * MM, "curve bulges right: {right}");
            assert_eq!(board.silkscreen.len(), 1);
        }
    }
}
