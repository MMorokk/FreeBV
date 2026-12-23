//! Eagle board files in XML (Eagle 6 and later, also written by Fusion
//! Electronics).
//!
//! Read from Eagle's public DTD (`eagle.dtd`, shipped with every Eagle
//! install and quoted in its manual). The parts used:
//!
//! * `<libraries>`: packages with `<smd>` and `<pad>` (through-hole) pads
//! * `<elements>`: placed packages, with position, rotation and mirroring
//!   (`rot="MR90"` is mirrored to the bottom side and rotated 90 degrees)
//! * `<signals>`: nets, with `<contactref>` pin connections and `<via>`s
//! * `<plain>`: board outline on layer 20 (Dimension) and free silkscreen
//!
//! Units are millimetres with +Y up. Element rotation turns
//! counter-clockwise; a mirrored element is rotated first and then mirrored
//! in X around its origin, so `MR90` turns clockwise as seen from the top.
//!
//! The older binary format (Eagle 3 to 5) is rebuilt as XML by
//! [`crate::eagle_bin`] and then read here.

use std::collections::HashMap;

use freebv_core::{
    BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind,
    SilkText, TrackSpec, ViaSpec,
};
use roxmltree::{Document, Node, ParsingOptions};

use crate::geom::{arc_from, MM};
use crate::text::decode_text;
use crate::{Board, Error, Format};

const F: Format = Format::Eagle;

/// Eagle layer numbers used here.
const TOP: u32 = 1;
const BOTTOM: u32 = 16;
const DIMENSION: u32 = 20;
const T_PLACE: u32 = 21;
const B_PLACE: u32 = 22;
const T_NAMES: u32 = 25;
const B_NAMES: u32 = 26;

/// True if `bytes` look like an Eagle XML board.
pub fn is_eagle(bytes: &[u8]) -> bool {
    if crate::eagle_bin::is_eagle_binary(bytes) {
        return true;
    }
    let head = &bytes[..bytes.len().min(2048)];
    crate::text::contains(head, b"<eagle") && crate::text::contains(bytes, b"<board")
}

/// Rotation attribute such as `R90`, `MR180` or `SMR45`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Rot {
    angle: f64,
    mirror: bool,
}

impl Rot {
    fn parse(s: Option<&str>) -> Rot {
        let Some(s) = s else { return Rot::default() };
        let mut mirror = false;
        let mut rest = s;
        loop {
            if let Some(r) = rest.strip_prefix('S') {
                rest = r; // spin flag: text only, no effect on geometry
            } else if let Some(r) = rest.strip_prefix('M') {
                mirror = true;
                rest = r;
            } else {
                break;
            }
        }
        let angle = rest
            .trim_start_matches('R')
            .parse::<f64>()
            .ok()
            .filter(|a| a.is_finite())
            .unwrap_or(0.0);
        Rot { angle, mirror }
    }
}

/// An element's placement, mapping package coordinates to the board.
#[derive(Clone, Copy)]
struct Place {
    at: Point,
    rot: Rot,
}

impl Place {
    const BOARD: Place = Place {
        at: Point::new(0.0, 0.0),
        rot: Rot {
            angle: 0.0,
            mirror: false,
        },
    };

    fn map(&self, local: Point) -> Point {
        let p = local.rotated(self.rot.angle);
        let p = if self.rot.mirror {
            Point::new(-p.x, p.y)
        } else {
            p
        };
        self.at + p
    }

    /// Board angle of something rotated `local` degrees in the package.
    fn angle(&self, local: f64) -> f64 {
        let a = self.rot.angle + local;
        (if self.rot.mirror { -a } else { a }).rem_euclid(360.0)
    }

    /// Board layer of a package layer: mirroring swaps top and bottom.
    fn layer(&self, layer: u32) -> u32 {
        if !self.rot.mirror {
            return layer;
        }
        match layer {
            TOP => BOTTOM,
            BOTTOM => TOP,
            T_PLACE => B_PLACE,
            B_PLACE => T_PLACE,
            T_NAMES => B_NAMES,
            B_NAMES => T_NAMES,
            l => l,
        }
    }
}

fn attr_f(n: Node, name: &str) -> Option<f64> {
    n.attribute(name)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
}

fn attr_u(n: Node, name: &str) -> Option<u32> {
    n.attribute(name)?.trim().parse().ok()
}

/// `(x, y)` attributes in mm as a point in mils.
fn xy(n: Node, x: &str, y: &str) -> Option<Point> {
    Some(Point::new(attr_f(n, x)? * MM, attr_f(n, y)? * MM))
}

fn children<'a, 'i>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.has_tag_name(name))
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

/// Points of a `<wire>`, following its `curve` (degrees, counter-clockwise)
/// when it is an arc.
fn wire_points(w: Node, place: Place) -> Option<Vec<Point>> {
    let a = xy(w, "x1", "y1")?;
    let b = xy(w, "x2", "y2")?;
    let curve = attr_f(w, "curve").unwrap_or(0.0);
    let local = if curve.abs() > 1e-6 {
        // Centre on the chord's perpendicular bisector.
        let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let half = a.distance(b) / 2.0;
        let d = half / (curve.to_radians() / 2.0).tan();
        let (dx, dy) = ((b.x - a.x) / (2.0 * half), (b.y - a.y) / (2.0 * half));
        let center = Point::new(mid.x - dy * d, mid.y + dx * d);
        let mut pts = arc_from(center, a, curve);
        *pts.last_mut().unwrap() = b;
        pts
    } else {
        vec![a, b]
    };
    Some(local.into_iter().map(|p| place.map(p)).collect())
}

fn silk_side(layer: u32) -> Option<Side> {
    match layer {
        T_PLACE | T_NAMES => Some(Side::Top),
        B_PLACE | B_NAMES => Some(Side::Bottom),
        _ => None,
    }
}

/// Adds silkscreen from `<wire>`, `<circle>`, `<rectangle>`, `<polygon>`
/// and `<text>` children of `parent` on the placement layers.
fn add_silk(
    b: &mut BoardBuilder,
    parent: Node,
    place: Place,
    part: Option<(freebv_core::PartId, &str, &str)>,
) {
    for n in parent.children().filter(Node::is_element) {
        let Some(layer) = attr_u(n, "layer") else {
            continue;
        };
        let Some(side) = silk_side(place.layer(layer)) else {
            continue;
        };
        let width = attr_f(n, "width").unwrap_or(0.0) * MM;
        let kind = match n.tag_name().name() {
            "wire" => match wire_points(n, place) {
                Some(p) => SilkKind::Path(p),
                None => continue,
            },
            "circle" => match (xy(n, "x", "y"), attr_f(n, "radius")) {
                (Some(c), Some(r)) => SilkKind::Circle {
                    center: place.map(c),
                    radius: r * MM,
                },
                _ => continue,
            },
            "rectangle" => match (xy(n, "x1", "y1"), xy(n, "x2", "y2")) {
                (Some(a), Some(c)) => {
                    let rot = Rot::parse(n.attribute("rot")).angle;
                    let mid = Point::new((a.x + c.x) / 2.0, (a.y + c.y) / 2.0);
                    let corners = [a, Point::new(c.x, a.y), c, Point::new(a.x, c.y), a];
                    SilkKind::Path(
                        corners
                            .into_iter()
                            .map(|p| place.map(mid + (p - mid).rotated(rot)))
                            .collect(),
                    )
                }
                _ => continue,
            },
            "polygon" => {
                let mut pts: Vec<Point> = children(n, "vertex")
                    .filter_map(|v| xy(v, "x", "y"))
                    .map(|p| place.map(p))
                    .collect();
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
                SilkKind::Path(pts)
            }
            "text" => {
                let raw = n.text().unwrap_or_default();
                let text = match (raw, part) {
                    (">NAME", Some((_, name, _))) => name.to_owned(),
                    (">VALUE", Some((_, _, value))) => value.to_owned(),
                    (t, _) if t.starts_with('>') => continue,
                    (t, _) => t.to_owned(),
                };
                let (Some(at), Some(size)) = (xy(n, "x", "y"), attr_f(n, "size")) else {
                    continue;
                };
                let rot = Rot::parse(n.attribute("rot"));
                SilkKind::Text(SilkText {
                    text,
                    position: place.map(at),
                    height: size * MM,
                    rotation: place.angle(rot.angle),
                    mirrored: rot.mirror != place.rot.mirror,
                })
            }
            _ => continue,
        };
        b.add_silk(Silk {
            side,
            part: part.map(|p| p.0),
            width,
            kind,
        });
    }
}

/// Copper shape of a through-hole `<pad>`. Eagle computes a missing
/// diameter from the design rules; this uses a typical annular ring.
fn th_pad_shape(pad: Node, place: Place, drill: f64) -> PadShape {
    let d = attr_f(pad, "diameter")
        .filter(|d| *d > 0.0)
        .map(|d| d * MM)
        .unwrap_or_else(|| drill + 2.0 * (drill * 0.25).max(10.0));
    let rotation = place.angle(Rot::parse(pad.attribute("rot")).angle);
    match pad.attribute("shape").unwrap_or("round") {
        "square" => PadShape::Rect {
            width: d,
            height: d,
            rotation,
        },
        "octagon" => PadShape::Octagon {
            width: d,
            height: d,
            rotation,
        },
        "long" | "offset" => PadShape::Oval {
            width: 2.0 * d,
            height: d,
            rotation,
        },
        _ => PadShape::Circle { radius: d / 2.0 },
    }
}

/// Parses an Eagle XML board.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    if crate::eagle_bin::is_eagle_binary(bytes) {
        let xml = crate::eagle_bin::to_eagle_xml(bytes)
            .ok_or_else(|| Error::invalid(F, "damaged binary Eagle board"))?;
        return parse_text(&xml);
    }
    parse_text(&decode_text(bytes))
}

fn parse_text(text: &str) -> Result<Board, Error> {
    let opts = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = Document::parse_with_options(text, opts).map_err(|e| Error::Parse {
        format: F,
        line: e.pos().row as usize,
        message: e.to_string(),
    })?;
    let board = doc
        .descendants()
        .find(|n| n.has_tag_name("board"))
        .ok_or_else(|| Error::invalid(F, "no <board> in this Eagle file"))?;

    // Packages by (library, package). Library names may repeat with
    // different URNs, so the URN is part of the key when present.
    let mut packages: HashMap<(String, String), Node> = HashMap::new();
    if let Some(libs) = child(board, "libraries") {
        for lib in children(libs, "library") {
            let lname = lib.attribute("name").unwrap_or_default();
            let urn = lib.attribute("urn").unwrap_or_default();
            for pkgs in children(lib, "packages") {
                for pkg in children(pkgs, "package") {
                    let pname = pkg.attribute("name").unwrap_or_default().to_owned();
                    packages.insert((format!("{lname}\u{0}{urn}"), pname.clone()), pkg);
                    packages.entry((lname.to_owned(), pname)).or_insert(pkg);
                }
            }
        }
    }

    // Net of each (element, pad).
    let mut pin_nets: HashMap<(String, String), String> = HashMap::new();
    let signals = child(board, "signals");
    if let Some(signals) = signals {
        for sig in children(signals, "signal") {
            let name = sig.attribute("name").unwrap_or_default();
            for c in children(sig, "contactref") {
                if let (Some(e), Some(p)) = (c.attribute("element"), c.attribute("pad")) {
                    pin_nets.insert((e.to_owned(), p.to_owned()), name.to_owned());
                }
            }
        }
    }

    let mut b = BoardBuilder::new();

    // The assembly variant in use (`<variantdef current="yes">`): an
    // element's `<variant name=... populate="no"/>` leaves it off.
    let variant = board
        .document()
        .descendants()
        .find(|n| n.has_tag_name("variantdef") && n.attribute("current") == Some("yes"))
        .and_then(|n| n.attribute("name"));
    if let Some(elements) = child(board, "elements") {
        for el in children(elements, "element") {
            let dnp = variant.is_some_and(|v| {
                children(el, "variant").any(|n| {
                    n.attribute("name") == Some(v) && n.attribute("populate") == Some("no")
                })
            });
            add_element(&mut b, el, &packages, &pin_nets, dnp);
        }
    }

    if let Some(signals) = signals {
        for sig in children(signals, "signal") {
            let name = sig.attribute("name").unwrap_or_default();
            for v in children(sig, "via") {
                let Some(at) = xy(v, "x", "y") else { continue };
                let drill = attr_f(v, "drill").map(|d| d * MM);
                let dia = attr_f(v, "diameter").filter(|d| *d > 0.0).map(|d| d * MM);
                b.add_via(ViaSpec {
                    position: at,
                    layers: None,
                    side: None,
                    net: Some(name.to_owned()),
                    radius: dia.or(drill.map(|d| d * 1.5)).map(|d| d / 2.0),
                    drill,
                });
            }
            for w in children(sig, "wire") {
                let layer = match attr_u(w, "layer") {
                    Some(1) => CopperLayer::Top,
                    Some(16) => CopperLayer::Bottom,
                    Some(l @ 2..=15) => CopperLayer::Inner(l as u16),
                    _ => continue,
                };
                let Some(pts) = wire_points(w, Place::BOARD) else {
                    continue;
                };
                let width = attr_f(w, "width").unwrap_or(0.0) * MM;
                for s in pts.windows(2) {
                    b.add_track(TrackSpec::new(s[0], s[1], width, layer).net(name));
                }
            }
        }
    }

    if let Some(plain) = child(board, "plain") {
        let mut segs = Vec::new();
        for n in plain.children().filter(Node::is_element) {
            if attr_u(n, "layer") != Some(DIMENSION) {
                continue;
            }
            match n.tag_name().name() {
                "wire" => {
                    if let Some(pts) = wire_points(n, Place::BOARD) {
                        segs.extend(crate::geom::segments(&pts));
                    }
                }
                "circle" => {
                    if let (Some(c), Some(r)) = (xy(n, "x", "y"), attr_f(n, "radius")) {
                        let start = Point::new(c.x + r * MM, c.y);
                        let mut pts = arc_from(c, start, 360.0);
                        *pts.last_mut().unwrap() = start;
                        b.add_outline_path(pts);
                    }
                }
                _ => {}
            }
        }
        for path in crate::bvr::chain_segments(segs) {
            b.add_outline_path(path);
        }
        add_silk(&mut b, plain, Place::BOARD, None);
    }

    Ok(b.finish())
}

fn add_element(
    b: &mut BoardBuilder,
    el: Node,
    packages: &HashMap<(String, String), Node>,
    pin_nets: &HashMap<(String, String), String>,
    dnp: bool,
) {
    let name = el.attribute("name").unwrap_or_default();
    let lib = el.attribute("library").unwrap_or_default();
    let pkg_name = el.attribute("package").unwrap_or_default();
    let urn = el.attribute("library_urn").unwrap_or_default();
    let pkg = packages
        .get(&(format!("{lib}\u{0}{urn}"), pkg_name.to_owned()))
        .or_else(|| packages.get(&(lib.to_owned(), pkg_name.to_owned())));
    let Some(&pkg) = pkg else { return };

    let place = Place {
        at: xy(el, "x", "y").unwrap_or_default(),
        rot: Rot::parse(el.attribute("rot")),
    };
    let side = if place.rot.mirror {
        Side::Bottom
    } else {
        Side::Top
    };

    let pads: Vec<Node> = pkg
        .children()
        .filter(|n| n.has_tag_name("smd") || n.has_tag_name("pad"))
        .collect();
    if pads.is_empty() {
        return;
    }
    let through = pads.iter().any(|n| n.has_tag_name("pad"));
    let value = el.attribute("value").unwrap_or_default();
    let part = b.add_part(PartSpec {
        name: name.to_owned(),
        side,
        mount: if through {
            Mount::ThroughHole
        } else {
            Mount::Smd
        },
        origin: Some(place.at),
        rotation: Some(place.rot.angle),
        value: Some(value.to_owned()).filter(|v| !v.is_empty()),
        package: Some(pkg_name.to_owned()).filter(|v| !v.is_empty()),
        outline: Vec::new(),
    });
    b.part_mut(part).dnp = dnp;

    for pad in pads {
        let Some(local) = xy(pad, "x", "y") else {
            continue;
        };
        let number = pad.attribute("name").unwrap_or_default().to_owned();
        let net = pin_nets.get(&(name.to_owned(), number.clone())).cloned();
        let (pin_side, shape, drill) = if pad.has_tag_name("smd") {
            let layer = place.layer(attr_u(pad, "layer").unwrap_or(TOP));
            let s = if layer == BOTTOM {
                Side::Bottom
            } else {
                Side::Top
            };
            let (w, h) = (
                attr_f(pad, "dx").unwrap_or(0.0) * MM,
                attr_f(pad, "dy").unwrap_or(0.0) * MM,
            );
            let rotation = place.angle(Rot::parse(pad.attribute("rot")).angle);
            let round = attr_f(pad, "roundness").unwrap_or(0.0);
            let shape = (w > 0.0 && h > 0.0).then(|| {
                if round >= 100.0 && (w - h).abs() < 1e-9 {
                    PadShape::Circle { radius: w / 2.0 }
                } else if round >= 100.0 {
                    PadShape::Oval {
                        width: w,
                        height: h,
                        rotation,
                    }
                } else {
                    PadShape::Rect {
                        width: w,
                        height: h,
                        rotation,
                    }
                }
            });
            (s, shape, None)
        } else {
            let drill = attr_f(pad, "drill").unwrap_or(0.0) * MM;
            (
                Side::Both,
                Some(th_pad_shape(pad, place, drill)),
                Some(drill).filter(|d| *d > 0.0),
            )
        };
        b.add_pin(
            part,
            PinSpec {
                number,
                name: None,
                position: place.map(local),
                side: Some(pin_side),
                net,
                radius: None,
                shape,
                drill,
                probe: None,
            },
        );
    }

    // Package artwork, then the element's own (smashed) name and value.
    // A smashed element draws its name and value from its own attributes
    // instead of the package's `>NAME` and `>VALUE` texts.
    let smashed_el = el.attribute("smashed") == Some("yes");
    let (pkg_name_text, pkg_value_text) = if smashed_el { ("", "") } else { (name, value) };
    add_silk(b, pkg, place, Some((part, pkg_name_text, pkg_value_text)));
    let mut smashed = Vec::new();
    for a in children(el, "attribute") {
        if a.attribute("display") == Some("off") {
            continue;
        }
        let text = match a.attribute("name") {
            Some("NAME") => name,
            Some("VALUE") => value,
            _ => continue,
        };
        let (Some(at), Some(size), Some(layer)) =
            (xy(a, "x", "y"), attr_f(a, "size"), attr_u(a, "layer"))
        else {
            continue;
        };
        let Some(side) = silk_side(layer) else {
            continue;
        };
        let rot = Rot::parse(a.attribute("rot"));
        smashed.push(Silk {
            side,
            part: Some(part),
            width: 0.0,
            kind: SilkKind::Text(SilkText {
                text: text.to_owned(),
                position: at,
                height: size * MM,
                rotation: rot.angle,
                mirrored: rot.mirror,
            }),
        });
    }
    for s in smashed {
        b.add_silk(s);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE eagle SYSTEM "eagle.dtd">
<eagle version="9.6.2">
<drawing>
<board>
<plain>
<wire x1="0" y1="0" x2="20" y2="0" width="0" layer="20"/>
<wire x1="20" y1="0" x2="20" y2="10" width="0" layer="20"/>
<wire x1="20" y1="10" x2="0" y2="10" width="0" layer="20" curve="90"/>
<wire x1="0" y1="10" x2="0" y2="0" width="0" layer="20"/>
<text x="1" y="1" size="1" layer="21">HELLO</text>
</plain>
<libraries>
<library name="lib">
<packages>
<package name="R0603">
<smd name="1" x="-0.8" y="0" dx="0.8" dy="0.9" layer="1"/>
<smd name="2" x="0.8" y="0" dx="0.8" dy="0.9" layer="1" rot="R90"/>
<wire x1="-1" y1="0.5" x2="1" y2="0.5" width="0.1" layer="21"/>
<text x="0" y="1" size="1" layer="25">&gt;NAME</text>
</package>
<package name="HDR">
<pad name="1" x="0" y="0" drill="1" diameter="1.8" shape="square"/>
<pad name="2" x="2.54" y="0" drill="1"/>
</package>
<package name="LOGO">
<wire x1="0" y1="0" x2="1" y2="1" width="0.1" layer="21"/>
</package>
</packages>
</library>
</libraries>
<variantdefs>
<variantdef name="LITE" current="yes"/>
<variantdef name="FULL"/>
</variantdefs>
<elements>
<element name="R1" library="lib" package="R0603" value="10k" x="5" y="5" rot="R90">
<variant name="FULL" populate="no"/>
</element>
<element name="J1" library="lib" package="HDR" value="" x="10" y="5" rot="MR90">
<variant name="LITE" populate="no"/>
</element>
<element name="U$1" library="lib" package="LOGO" value="" x="1" y="1"/>
</elements>
<signals>
<signal name="GND">
<contactref element="R1" pad="1"/>
<contactref element="J1" pad="1"/>
<via x="15" y="5" extent="1-16" drill="0.3"/>
</signal>
<signal name="SDA">
<contactref element="R1" pad="2"/>
</signal>
</signals>
</board>
</drawing>
</eagle>
"#;

    fn near(a: Point, x_mm: f64, y_mm: f64) -> bool {
        a.distance(Point::new(x_mm * MM, y_mm * MM)) < 1e-6
    }

    #[test]
    fn rotations() {
        assert_eq!(
            Rot::parse(Some("SMR270")),
            Rot {
                angle: 270.0,
                mirror: true
            }
        );
        assert_eq!(Rot::parse(None), Rot::default());
    }

    #[test]
    fn parses() {
        assert!(is_eagle(SAMPLE.as_bytes()));
        let board = parse(SAMPLE.as_bytes()).unwrap();
        board.validate().unwrap();
        assert_eq!(board.parts.len(), 2, "logo without pads is skipped");

        let r1 = board.find_part("R1").unwrap();
        assert_eq!(board.part(r1).value.as_deref(), Some("10k"));
        let p1 = board.pin(board.find_pin(r1, "1").unwrap());
        assert!(near(p1.position, 5.0, 4.2), "{:?}", p1.position);
        assert_eq!(p1.side, Side::Top);
        assert_eq!(
            board.pin_net_name(board.find_pin(r1, "1").unwrap()),
            Some("GND")
        );
        let p2 = board.pin(board.find_pin(r1, "2").unwrap());
        assert!(matches!(p2.shape, Some(PadShape::Rect { rotation, .. }) if rotation == 180.0));

        // Rotated 90 degrees, then mirrored in X.
        let j1 = board.find_part("J1").unwrap();
        assert!(board.part(j1).dnp, "left off in the current variant");
        assert!(!board.part(board.find_part("R1").unwrap()).dnp);
        assert_eq!(board.part(j1).side, Side::Bottom);
        let p2 = board.pin(board.find_pin(j1, "2").unwrap());
        assert!(near(p2.position, 10.0, 5.0 + 2.54), "{:?}", p2.position);
        assert_eq!(p2.side, Side::Both);
        assert!(matches!(p2.shape, Some(PadShape::Circle { .. })));
        assert!(p2.drill.is_some());
        assert_eq!(board.pin(board.find_pin(j1, "2").unwrap()).net, None);

        assert_eq!(board.vias.len(), 1);
        assert_eq!(board.vias[0].net, board.find_net("GND"));
        assert_eq!(board.outline.len(), 1);
        assert!(!board.outline_is_generated);
        // The curved top edge bulges above y = 10 mm.
        let top = board.outline[0].iter().map(|p| p.y).fold(0.0, f64::max);
        assert!(top > 10.5 * MM, "{top}");

        let texts: Vec<_> = board
            .silkscreen
            .iter()
            .filter_map(|s| match &s.kind {
                SilkKind::Text(t) => Some(t.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            texts.contains(&"HELLO") && texts.contains(&"R1"),
            "{texts:?}"
        );
    }
}
