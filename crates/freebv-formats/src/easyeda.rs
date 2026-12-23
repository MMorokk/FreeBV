//! EasyEDA Pro projects (`.epro`).
//!
//! An `.epro` file is a ZIP archive. `project.json` lists the boards,
//! `PCB/<uuid>.epcb` holds each board and `FOOTPRINT/<uuid>.efoo` each
//! footprint. Board and footprint files have one JSON array per line, the
//! first element naming the record (`COMPONENT`, `PAD`, `VIA`, ...). Layouts
//! were worked out from exported projects and checked against their copper:
//! pins land on the ends of the tracks that connect them.
//!
//! Units are mils with +Y up. A component's pads are rotated by the
//! component's angle (counter-clockwise). On the bottom side the footprint
//! is mirrored in Y before rotating. The sample boards only have two-pin
//! parts on the bottom, which rules out mirroring in X but cannot tell
//! mirroring in Y from no mirror at all; mirroring is the physical reading.
//!
//! When the project has several boards, the first one in `project.json`
//! is read.

use std::collections::HashMap;

use freebv_core::{
    BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Side, Silk, SilkKind,
    TrackSpec, ViaSpec,
};

use crate::geom::arc_from;
use crate::json::{self, Json};
use crate::zip::{self, Entry};
use crate::{Board, Error, Format};

const F: Format = Format::EasyEdaPro;

const TOP: f64 = 1.0;
const BOTTOM: f64 = 2.0;
const TOP_SILK: f64 = 3.0;
const BOTTOM_SILK: f64 = 4.0;
const OUTLINE: f64 = 11.0;
const MULTI: f64 = 12.0;

/// True if `bytes` are a ZIP archive holding an EasyEDA Pro board.
pub fn is_easyeda_pro(bytes: &[u8]) -> bool {
    zip::is_zip(bytes)
        && zip::entries(bytes).is_some_and(|e| {
            e.iter()
                .any(|e| e.name.to_ascii_lowercase().ends_with(".epcb"))
        })
}

/// The records of a board or footprint file.
fn records(bytes: &[u8]) -> Vec<Json> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|l| l.starts_with('['))
        .filter_map(json::parse)
        .collect()
}

/// File stem of an archive entry: `PCB/abc.epcb` gives `abc`.
fn stem(name: &str) -> &str {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// Point between `a` and `b` (ARC records and `ARC` path steps give the
/// sweep in degrees, positive counter-clockwise).
fn arc_between(a: Point, b: Point, sweep: f64) -> Vec<Point> {
    let d = a.distance(b);
    let half = (sweep / 2.0).to_radians();
    if d < 1e-9 || half.tan().abs() < 1e-9 || !sweep.is_finite() {
        return vec![a, b];
    }
    let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let h = (d / 2.0) / half.tan();
    let normal = Point::new(-(b.y - a.y) / d, (b.x - a.x) / d);
    let center = Point::new(mid.x + normal.x * h, mid.y + normal.y * h);
    let mut pts = arc_from(center, a, sweep);
    *pts.last_mut().unwrap() = b;
    pts
}

/// The paths of an EasyEDA path list: `[x, y, "L", x, y, ..., "ARC", sweep,
/// x, y, ...]`, also `"C"` (cubic Bézier), `"CIRCLE", cx, cy, r` and
/// `"R", x, y, w, h, ...` (rectangle).
fn path(list: &[Json]) -> Vec<Vec<Point>> {
    let mut out = Vec::new();
    let mut cur: Vec<Point> = Vec::new();
    let mut mode = "L";
    let mut i = 0;
    let num = |i: usize| list.get(i).and_then(Json::as_f64).filter(|f| f.is_finite());
    while i < list.len() {
        if let Some(k) = list[i].as_str() {
            mode = k;
            i += 1;
            match k {
                "CIRCLE" => {
                    let (Some(cx), Some(cy), Some(r)) = (num(i), num(i + 1), num(i + 2)) else {
                        break;
                    };
                    let c = Point::new(cx, cy);
                    out.push(arc_from(c, Point::new(cx + r, cy), 360.0));
                    i += 3;
                }
                "R" => {
                    let (Some(x), Some(y), Some(w), Some(h)) =
                        (num(i), num(i + 1), num(i + 2), num(i + 3))
                    else {
                        break;
                    };
                    // Corner then size, +Y up: the rectangle extends down.
                    let rot = num(i + 4).unwrap_or(0.0);
                    let o = Point::new(x, y);
                    let pts = [(0.0, 0.0), (w, 0.0), (w, -h), (0.0, -h), (0.0, 0.0)]
                        .map(|(dx, dy)| o + Point::new(dx, dy).rotated(rot));
                    out.push(pts.to_vec());
                    i += 4;
                    while num(i).is_some() {
                        i += 1;
                    }
                }
                _ => {}
            }
            continue;
        }
        match mode {
            "ARC" | "CARC" => {
                let (Some(sweep), Some(x), Some(y)) = (num(i), num(i + 1), num(i + 2)) else {
                    break;
                };
                let end = Point::new(x, y);
                match cur.last() {
                    Some(&start) => cur.extend(arc_between(start, end, sweep).into_iter().skip(1)),
                    None => cur.push(end),
                }
                i += 3;
            }
            "C" => {
                let p: Option<Vec<f64>> = (0..6).map(|k| num(i + k)).collect();
                let Some(p) = p else { break };
                let p0 = cur.last().copied().unwrap_or(Point::new(p[0], p[1]));
                let (p1, p2, p3) = (
                    Point::new(p[0], p[1]),
                    Point::new(p[2], p[3]),
                    Point::new(p[4], p[5]),
                );
                for s in 1..=8 {
                    let t = s as f64 / 8.0;
                    let u = 1.0 - t;
                    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    cur.push(Point::new(
                        w[0] * p0.x + w[1] * p1.x + w[2] * p2.x + w[3] * p3.x,
                        w[0] * p0.y + w[1] * p1.y + w[2] * p2.y + w[3] * p3.y,
                    ));
                }
                i += 6;
            }
            _ => {
                let (Some(x), Some(y)) = (num(i), num(i + 1)) else {
                    break;
                };
                cur.push(Point::new(x, y));
                i += 2;
            }
        }
    }
    if cur.len() > 1 {
        out.push(cur);
    }
    out
}

/// Maps footprint points onto the board.
#[derive(Clone, Copy)]
struct Place {
    at: Point,
    rot: f64,
    bottom: bool,
}

impl Place {
    fn map(&self, p: Point) -> Point {
        self.at + self.vector(p)
    }

    /// A footprint offset turned to board orientation.
    fn vector(&self, p: Point) -> Point {
        let p = if self.bottom {
            Point::new(p.x, -p.y)
        } else {
            p
        };
        p.rotated(self.rot)
    }

    fn angle(&self, a: f64) -> f64 {
        if self.bottom {
            self.rot - a
        } else {
            self.rot + a
        }
    }
}

struct Footprint {
    pads: Vec<Json>,
    graphics: Vec<Json>,
}

fn pad_shape(pad: &Json, place: Place) -> Option<PadShape> {
    let shape = pad.at(10)?;
    let (w, h) = (shape.num(1).unwrap_or(0.0), shape.num(2).unwrap_or(0.0));
    let rotation = place.angle(pad.num(8).unwrap_or(0.0));
    let sized = w > 0.0 && h > 0.0;
    Some(match shape.text(0)? {
        "ELLIPSE" if sized && (w - h).abs() < 1e-6 => PadShape::Circle { radius: w / 2.0 },
        "ELLIPSE" | "OVAL" if sized => PadShape::Oval {
            width: w,
            height: h,
            rotation,
        },
        "RECT" if sized => PadShape::Rect {
            width: w,
            height: h,
            rotation,
        },
        "POLY" => {
            // Outline in footprint coordinates, around the pad.
            let at = Point::new(pad.num(6)?, pad.num(7)?);
            let pts: Vec<Point> = path(shape.at(1)?.as_arr()?)
                .into_iter()
                .next()?
                .into_iter()
                .map(|p| place.vector(p - at))
                .collect();
            (pts.len() >= 3).then_some(PadShape::Polygon(pts))?
        }
        _ => return None,
    })
}

/// A component's footprint: its own `Footprint` attribute, or its device's.
fn footprint_of<'a>(
    attrs: Option<&HashMap<&'a str, &'a str>>,
    devices: &HashMap<&'a str, &'a str>,
) -> Option<&'a str> {
    let a = attrs?;
    a.get("Footprint")
        .copied()
        .or_else(|| devices.get(a.get("Device")?).copied())
}

/// Parses an EasyEDA Pro project.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let entries = zip::entries(bytes).ok_or_else(|| Error::invalid(F, "damaged ZIP archive"))?;
    let read = |e: &Entry| {
        e.read()
            .ok_or_else(|| Error::invalid(F, format!("cannot unpack {}", e.name)))
    };
    let project = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("project.json"))
        .and_then(Entry::read)
        .and_then(|b| json::parse(&String::from_utf8_lossy(&b)));

    let pcbs: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.name.to_ascii_lowercase().ends_with(".epcb"))
        .collect();
    let wanted = project.as_ref().and_then(|p| {
        p.get("boards")?
            .as_obj()?
            .iter()
            .find_map(|(_, b)| b.get("pcb")?.as_str())
    });
    let pcb = wanted
        .and_then(|w| pcbs.iter().find(|e| stem(&e.name) == w))
        .or(pcbs.first())
        .ok_or_else(|| Error::invalid(F, "no board in the project"))?;
    let board = records(&read(pcb)?);

    let package_names: HashMap<&str, &str> = project
        .as_ref()
        .and_then(|p| p.get("footprints")?.as_obj())
        .map(|f| {
            f.iter()
                .filter_map(|(k, v)| Some((k.as_str(), v.get("title")?.as_str()?)))
                .collect()
        })
        .unwrap_or_default();

    // Device to footprint, for components whose footprint is not given on
    // the board.
    let device_footprints: HashMap<&str, &str> = project
        .as_ref()
        .and_then(|p| p.get("devices")?.as_obj())
        .map(|d| {
            d.iter()
                .filter_map(|(k, v)| {
                    Some((k.as_str(), v.get("attributes")?.get("Footprint")?.as_str()?))
                })
                .collect()
        })
        .unwrap_or_default();

    // Gather the board records.
    let mut components = Vec::new();
    let mut attrs: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut pad_nets: HashMap<(&str, &str), &str> = HashMap::new();
    let mut b = BoardBuilder::new();
    let mut edges = Vec::new();
    for r in &board {
        match r.text(0) {
            Some("COMPONENT") => components.push(r),
            Some("ATTR") => {
                if let (Some(owner), Some(k), Some(v)) = (r.text(3), r.text(7), r.text(8)) {
                    attrs.entry(owner).or_default().insert(k, v);
                }
            }
            Some("PAD_NET") => {
                if let (Some(c), Some(p), Some(n)) = (r.text(1), r.text(2), r.text(3)) {
                    pad_nets.insert((c, p), n);
                }
            }
            Some("VIA") => {
                if let (Some(x), Some(y)) = (r.num(5), r.num(6)) {
                    b.add_via(ViaSpec {
                        position: Point::new(x, y),
                        layers: None,
                        side: None,
                        net: r.text(3).filter(|n| !n.is_empty()).map(str::to_owned),
                        radius: r.num(8).filter(|d| *d > 0.0).map(|d| d / 2.0),
                        drill: r.num(7).filter(|d| *d > 0.0),
                    });
                }
            }
            Some("POLY") if r.num(4) == Some(OUTLINE) => {
                if let Some(list) = r.at(6).and_then(Json::as_arr) {
                    edges.extend(path(list));
                }
            }
            Some("LINE") if r.num(4) == Some(OUTLINE) => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                    (r.num(5), r.num(6), r.num(7), r.num(8))
                {
                    edges.push(vec![Point::new(x1, y1), Point::new(x2, y2)]);
                }
            }
            Some("ARC") if r.num(4) == Some(OUTLINE) => {
                if let (Some(x1), Some(y1), Some(x2), Some(y2), Some(s)) =
                    (r.num(5), r.num(6), r.num(7), r.num(8), r.num(9))
                {
                    edges.push(arc_between(Point::new(x1, y1), Point::new(x2, y2), s));
                }
            }
            Some(kind @ ("LINE" | "ARC")) => {
                let layer = match r.num(4) {
                    Some(TOP) => CopperLayer::Top,
                    Some(BOTTOM) => CopperLayer::Bottom,
                    Some(l) if (15.0..=46.0).contains(&l) => CopperLayer::Inner((l - 14.0) as u16),
                    _ => continue,
                };
                let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                    (r.num(5), r.num(6), r.num(7), r.num(8))
                else {
                    continue;
                };
                let (a, e) = (Point::new(x1, y1), Point::new(x2, y2));
                let (pts, width) = if kind == "ARC" {
                    (arc_between(a, e, r.num(9).unwrap_or(0.0)), r.num(10))
                } else {
                    (vec![a, e], r.num(9))
                };
                let net = r.text(3).filter(|n| !n.is_empty()).map(str::to_owned);
                for s in pts.windows(2) {
                    let mut spec = TrackSpec::new(s[0], s[1], width.unwrap_or(0.0).max(0.0), layer);
                    spec.net = net.clone();
                    b.add_track(spec);
                }
            }
            _ => {}
        }
    }

    // Footprints, read once each.
    let mut footprints: HashMap<String, Footprint> = HashMap::new();
    for c in &components {
        let Some(id) = c.text(1) else { continue };
        let Some(uuid) = footprint_of(attrs.get(id), &device_footprints) else {
            continue;
        };
        if footprints.contains_key(uuid) {
            continue;
        }
        let Some(entry) = entries
            .iter()
            .find(|e| e.name.to_ascii_lowercase().ends_with(".efoo") && stem(&e.name) == uuid)
        else {
            continue;
        };
        let mut fp = Footprint {
            pads: Vec::new(),
            graphics: Vec::new(),
        };
        for r in records(&read(entry)?) {
            match r.text(0) {
                Some("PAD") => fp.pads.push(r),
                Some("POLY") if matches!(r.num(4), Some(TOP_SILK | BOTTOM_SILK)) => {
                    fp.graphics.push(r)
                }
                _ => {}
            }
        }
        footprints.insert(uuid.to_owned(), fp);
    }

    for c in components {
        let (Some(id), Some(x), Some(y)) = (c.text(1), c.num(4), c.num(5)) else {
            continue;
        };
        let a = attrs.get(id);
        let attr = |k: &str| {
            a.and_then(|a| a.get(k).copied())
                .or_else(|| c.at(7)?.get(k)?.as_str())
                .filter(|v| !v.is_empty())
        };
        let footprint = footprint_of(a, &device_footprints);
        let Some(fp) = footprint.and_then(|u| footprints.get(u)) else {
            continue;
        };
        if fp.pads.is_empty() {
            continue;
        }
        let bottom = c.num(3) == Some(BOTTOM);
        let place = Place {
            at: Point::new(x, y),
            rot: c.num(6).unwrap_or(0.0),
            bottom,
        };
        let through = fp
            .pads
            .iter()
            .any(|p| p.num(4) == Some(MULTI) && p.at(9).is_some_and(|h| *h != Json::Null));
        let part = b.add_part(PartSpec {
            name: attr("Designator").unwrap_or_default().to_owned(),
            side: if bottom { Side::Bottom } else { Side::Top },
            mount: if through {
                Mount::ThroughHole
            } else {
                Mount::Smd
            },
            origin: Some(place.at),
            rotation: Some(place.rot),
            value: attr("Value").map(str::to_owned),
            package: footprint
                .and_then(|u| package_names.get(u))
                .map(|s| (*s).to_owned()),
            outline: Vec::new(),
        });
        for pad in &fp.pads {
            let (Some(px), Some(py)) = (pad.num(6), pad.num(7)) else {
                continue;
            };
            let number = match pad.at(5) {
                Some(Json::Str(s)) => s.clone(),
                Some(Json::Num(n)) => n.to_string(),
                _ => String::new(),
            };
            let side = match pad.num(4) {
                Some(MULTI) => Side::Both,
                Some(TOP) if bottom => Side::Bottom,
                Some(BOTTOM) if !bottom => Side::Bottom,
                _ if bottom => Side::Bottom,
                _ => Side::Top,
            };
            let drill = pad
                .at(9)
                .filter(|h| h.as_arr().is_some())
                .map(|h| {
                    h.num(1)
                        .unwrap_or(0.0)
                        .min(h.num(2).unwrap_or(f64::INFINITY))
                })
                .filter(|d| *d > 0.0);
            let net = pad_nets
                .get(&(id, number.as_str()))
                .map(|n| (*n).to_owned());
            b.add_pin(
                part,
                PinSpec {
                    number,
                    name: None,
                    position: place.map(Point::new(px, py)),
                    side: Some(side),
                    net,
                    radius: None,
                    shape: pad_shape(pad, place),
                    drill,
                    probe: None,
                },
            );
        }
        for g in &fp.graphics {
            let top_layer = g.num(4) == Some(TOP_SILK);
            let side = if top_layer != bottom {
                Side::Top
            } else {
                Side::Bottom
            };
            let width = g.num(5).unwrap_or(0.0).max(0.0);
            let Some(list) = g.at(6).and_then(Json::as_arr) else {
                continue;
            };
            for p in path(list) {
                b.add_silk(Silk {
                    side,
                    part: Some(part),
                    width,
                    kind: SilkKind::Path(p.into_iter().map(|q| place.map(q)).collect()),
                });
            }
        }
    }

    let mut loose = Vec::new();
    for p in edges {
        if p.len() > 2 && p[0].distance(p[p.len() - 1]) < 1e-3 {
            b.add_outline_path(p);
        } else {
            loose.extend(crate::geom::segments(&p));
        }
    }
    for p in crate::bvr::chain_segments(loose) {
        b.add_outline_path(p);
    }
    Ok(b.finish())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const PROJECT: &str = r#"{"boards":{"Main":{"schematic":"s1","pcb":"p1"}},
        "footprints":{"f1":{"title":"SOT-23"}}}"#;

    const PCB: &str = r#"["DOCTYPE","PCB","1.6"]
["CANVAS",0,0,"mil",1,1,1,1,0.1,0.1,1]
["COMPONENT","c1",0,1,100,200,90,{"Name":""},0]
["ATTR","c1a",0,"c1",3,0,0,"Footprint","f1",0,0]
["ATTR","c1b",0,"c1",3,0,0,"Designator","Q1",0,0]
["ATTR","c1c",0,"c1",3,0,0,"Value","BC847",0,0]
["COMPONENT","c2",0,2,500,200,0,{"Name":""},0]
["ATTR","c2a",0,"c2",4,0,0,"Footprint","f1",0,0]
["ATTR","c2b",0,"c2",4,0,0,"Designator","Q2",0,0]
["PAD_NET","c1","1","GND","e1"]
["PAD_NET","c2","3","VCC","e3"]
["VIA","v1",0,"GND","",300,300,12,24,0]
["POLY","o1",0,"",11,10,[0,0,"L",1000,0,1000,500,"ARC",90,900,600,"L",0,600,0,0],0]
"#;

    const FOOT: &str = r#"["DOCTYPE","FOOTPRINT","1.3"]
["PAD","e1",0,"",1,"1",-40,-20,0,null,["RECT",20,30,0],[],0]
["PAD","e2",0,"",1,"2",-40,20,0,null,["RECT",20,30,0],[],0]
["PAD","e3",0,"",1,"3",40,0,90,null,["POLY",[30,-10,"L",50,-10,50,10,30,10]],[],0]
["POLY","s1",0,"",3,6,[-30,-40,"L",30,-40],0]
"#;

    pub(crate) const FILES: [(&str, &str); 3] = [
        ("project.json", PROJECT),
        ("PCB/p1.epcb", PCB),
        ("FOOTPRINT/f1.efoo", FOOT),
    ];

    pub fn sample() -> Vec<u8> {
        crate::zip::tests::make_many(&FILES.map(|(name, text)| (name, text.as_bytes())))
    }

    fn near(p: Point, x: f64, y: f64) -> bool {
        (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6
    }

    #[test]
    fn parses_sample() {
        let z = sample();
        assert!(is_easyeda_pro(&z));
        let b = parse(&z).unwrap();
        assert_eq!(b.parts.len(), 2);
        let q1 = &b.parts[0];
        assert_eq!(q1.name, "Q1");
        assert_eq!(q1.value.as_deref(), Some("BC847"));
        assert_eq!(q1.package.as_deref(), Some("SOT-23"));
        let pins_of = |name: &str| {
            let id = b.find_part(name).unwrap();
            b.part(id)
                .pins
                .iter()
                .map(|&p| b.pin(p))
                .collect::<Vec<_>>()
        };
        let pins = pins_of("Q1");
        // Rotated 90 degrees counter-clockwise: (-40, -20) goes to (20, -40).
        assert!(near(pins[0].position, 120.0, 160.0));
        assert_eq!(b.net(pins[0].net.unwrap()).name, "GND");
        // Bottom: mirrored in Y, so (40, 0) stays and (-40, -20) becomes
        // (-40, 20).
        let q2 = pins_of("Q2");
        assert!(near(q2[0].position, 460.0, 220.0));
        assert!(near(q2[2].position, 540.0, 200.0));
        assert_eq!(q2[0].side, Side::Bottom);
        assert_eq!(b.net(q2[2].net.unwrap()).name, "VCC");
        assert_eq!(b.vias.len(), 1);
        assert_eq!(b.outline.len(), 1);
        let arc_mid = b.outline[0].iter().any(|p| {
            (p.distance(Point::new(900.0, 500.0)) - 100.0).abs() < 1e-6
                && p.x > 950.0
                && p.y > 550.0
        });
        assert!(arc_mid, "rounded corner bulges outward");
        assert!(b.silkscreen.iter().any(|s| s.side == Side::Bottom));
    }

    /// Damaged board and footprint records must not panic.
    #[test]
    fn no_panics_on_damaged_records() {
        for (i, text) in [PCB, FOOT].into_iter().enumerate() {
            for cut in 0..text.len() {
                let mut damaged = text.as_bytes().to_vec();
                damaged[cut] = b"\n 9x$-,]"[cut % 8];
                for t in [&text.as_bytes()[..cut], &damaged[..]] {
                    let (pcb, foot) = if i == 0 {
                        (t, FOOT.as_bytes())
                    } else {
                        (PCB.as_bytes(), t)
                    };
                    let z = crate::zip::tests::make_many(&[
                        ("project.json", PROJECT.as_bytes()),
                        ("PCB/p1.epcb", pcb),
                        ("FOOTPRINT/f1.efoo", foot),
                    ]);
                    let _ = parse(&z);
                }
            }
        }
    }

    fn to_segment(p: Point, a: Point, b: Point) -> f64 {
        let ab = b - a;
        let len2 = ab.x * ab.x + ab.y * ab.y;
        let t = if len2 > 0.0 {
            (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        p.distance(Point::new(a.x + ab.x * t, a.y + ab.y * t))
    }

    /// On the sample project, copper tracks reach the pins they connect.
    /// This checks pad placement, rotation and the bottom-side transform.
    #[test]
    fn tracks_reach_pins() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/easyeda-pro/yuzuki-chameleon.epro");
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("skipping: {} not found", path.display());
            return;
        };
        let b = parse(&bytes).unwrap();
        let entries = zip::entries(&bytes).unwrap();
        let pcb = entries
            .iter()
            .find(|e| e.name.ends_with("016b867edb3447848ce8f002a762bc59.epcb"))
            .unwrap();
        // Tracks by net, with the layer: 1 top, 2 bottom, 15 and up
        // inner layers.
        let mut tracks: HashMap<String, Vec<(Point, Point, f64)>> = HashMap::new();
        for r in records(&pcb.read().unwrap()) {
            let layer = r.num(4).unwrap_or(0.0);
            if r.text(0) != Some("LINE") || !(layer == TOP || layer == BOTTOM || layer >= 15.0) {
                continue;
            }
            let net = r.text(3).unwrap_or_default().to_owned();
            let p = |k: usize| Point::new(r.num(k).unwrap(), r.num(k + 1).unwrap());
            tracks.entry(net).or_default().push((p(5), p(7), layer));
        }
        let (mut hit, mut total, mut bottom) = (0, 0, 0);
        for pin in &b.pins {
            let Some(net) = pin.net.map(|n| &b.net(n).name) else {
                continue;
            };
            let Some(tracks) = tracks.get(net) else {
                continue;
            };
            total += 1;
            let reach = pin.shape.as_ref().map_or(5.0, |s| s.extent()) + 0.5;
            let layer_ok = |l: f64| match pin.side {
                Side::Top => l == TOP,
                Side::Bottom => l == BOTTOM,
                Side::Both => true,
            };
            if tracks
                .iter()
                .any(|&(a, b, l)| layer_ok(l) && to_segment(pin.position, a, b) <= reach)
            {
                hit += 1;
                if b.part(pin.part).side == Side::Bottom {
                    bottom += 1;
                }
            }
        }
        // Some pads connect only through planes.
        assert!(hit * 100 >= total * 85, "{hit} of {total} pins on a track");
        assert!(bottom > 90, "only {bottom} bottom-side pins on a track");
    }
}
