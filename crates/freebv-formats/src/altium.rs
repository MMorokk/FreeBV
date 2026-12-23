//! Altium Designer boards (`.PcbDoc`).
//!
//! A PcbDoc is a compound file (see [`crate::cfb`]) with one storage per
//! kind of object, each holding a `Data` stream of records. The layout is
//! not published by Altium; it is known from open source readers, mainly
//! KiCad's importer (GPL-2.0-or-later). No code was copied.
//!
//! Two kinds of record are used, all little-endian:
//!
//! * property lists: `u32` length, then `|KEY=VALUE|KEY=VALUE...` and a zero
//!   byte. Values are Windows-1252; a `%UTF8%KEY` twin holds the real text
//!   when that is not enough. Used by `Board6` (outline, layer stack),
//!   `Components6` and `Nets6`.
//! * binary records: a `u8` type, then one or more blocks of `u32` length
//!   and data. Used by `Pads6`, `Vias6`, `Tracks6`, `Arcs6`, `Texts6` and
//!   `Regions6`. They refer to components and nets by index, `0xFFFF`
//!   being none.
//!
//! Binary coordinates are 1/10000 mil, absolute (also for pads on parts),
//! with +Y up, and angles are counter-clockwise. A copper
//! pour is an entry in `Polygons6` (what was drawn, with its net) and one or
//! more regions with the copper as poured, or tracks if it is hatched. Only
//! the poured copper is read. Internal planes (layers 39 to 54) are stored as
//! what is *not* copper and are skipped.
//! Pads that belong to no part become test points (nails), or vias when
//! they have a plated hole.

use std::collections::{HashMap, HashSet};

use freebv_core::{
    Board, BoardBuilder, CopperLayer, Mount, PadShape, PartId, PartSpec, PinSpec, Point, PourSpec,
    Side, Silk, SilkKind, SilkText, TrackSpec, ViaSpec,
};

use crate::cfb::Cfb;
use crate::geom::{arc_from, arc_sweep, MM};
use crate::text::parse_float;
use crate::{Error, Format};

const F: Format = Format::Altium;

/// Binary coordinate units per mil.
const UNITS: f64 = 10_000.0;
/// Component, net or polygon index meaning "none".
const NONE: u16 = 0xffff;

const LAYER_TOP: u8 = 1;
const LAYER_BOTTOM: u8 = 32;
const LAYER_TOP_OVERLAY: u8 = 33;
const LAYER_BOTTOM_OVERLAY: u8 = 34;
const LAYER_MULTI: u8 = 74;

const REC_ARC: u8 = 1;
const REC_PAD: u8 = 2;
const REC_VIA: u8 = 3;
const REC_TRACK: u8 = 4;
const REC_TEXT: u8 = 5;
const REC_FILL: u8 = 6;
const REC_REGION: u8 = 11;

fn err(message: impl Into<String>) -> Error {
    Error::invalid(F, message)
}

/// True for compound files that hold an Altium board. Altium schematics
/// and libraries are compound files too, without these streams.
pub fn is_altium(bytes: &[u8]) -> bool {
    Cfb::open(bytes).is_some_and(|f| f.has("Board6/Data") && f.has("Pads6/Data"))
}

/// Little-endian fields read one after another.
struct Fields<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Fields<'a> {
    fn new(b: &'a [u8]) -> Self {
        Fields { b, at: 0 }
    }

    fn left(&self) -> usize {
        self.b.len() - self.at
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_le_bytes)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    /// A finite `f64`.
    fn f64(&mut self) -> Option<f64> {
        self.array()
            .map(f64::from_le_bytes)
            .filter(|v| v.is_finite())
    }

    /// A length in mils.
    fn len(&mut self) -> Option<f64> {
        self.array()
            .map(|a| f64::from(i32::from_le_bytes(a)) / UNITS)
    }

    fn point(&mut self) -> Option<Point> {
        Some(Point::new(self.len()?, self.len()?))
    }

    /// A block with a `u32` length in front.
    fn block(&mut self) -> Option<Fields<'a>> {
        let n = self.u32()? as usize;
        self.take(n).map(Fields::new)
    }

    /// A string with a `u8` length in front.
    fn short_string(&mut self) -> Option<String> {
        let n = usize::from(self.u8()?);
        self.take(n).map(latin)
    }
}

fn latin(b: &[u8]) -> String {
    encoding_rs::WINDOWS_1252
        .decode_without_bom_handling(b)
        .0
        .into_owned()
}

/// A `|KEY=VALUE|...` property list.
struct Props(HashMap<String, String>);

impl Props {
    fn parse(b: &[u8]) -> Props {
        let b = b.strip_suffix(&[0]).unwrap_or(b);
        let mut map = HashMap::new();
        let mut utf8 = Vec::new();
        for field in b.split(|&c| c == b'|') {
            let Some(eq) = field.iter().position(|&c| c == b'=') else {
                continue;
            };
            let key = latin(&field[..eq]).trim().to_ascii_uppercase();
            let value = &field[eq + 1..];
            if let Some(key) = key.strip_prefix("%UTF8%") {
                utf8.push((
                    key.to_owned(),
                    String::from_utf8_lossy(value).trim().to_owned(),
                ));
            } else {
                map.entry(key)
                    .or_insert_with(|| latin(value).trim().to_owned());
            }
        }
        map.extend(utf8);
        Props(map)
    }

    /// All the property lists of a stream.
    fn stream(data: &[u8], what: &str) -> Result<Vec<Props>, Error> {
        let mut r = Fields::new(data);
        let mut out = Vec::new();
        while r.left() >= 4 {
            let bad = || err(format!("{what} record {} is cut short", out.len() + 1));
            let n = r.u32().ok_or_else(bad)? as usize;
            out.push(Props::parse(r.take(n).ok_or_else(bad)?));
        }
        Ok(out)
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn num(&self, key: &str) -> Option<f64> {
        parse_float(self.get(key)?)
    }

    /// A length such as `123.45mil` or `2mm`, in mils.
    fn len(&self, key: &str) -> Option<f64> {
        let v = self.get(key)?.to_ascii_lowercase();
        let (number, scale) = if let Some(n) = v.strip_suffix("mil") {
            (n, 1.0)
        } else if let Some(n) = v.strip_suffix("mm") {
            (n, MM)
        } else if let Some(n) = v.strip_suffix("in") {
            (n, 1000.0)
        } else {
            (v.as_str(), 1.0)
        };
        Some(parse_float(number.trim())? * scale)
    }

    fn point(&self, x: &str, y: &str) -> Option<Point> {
        Some(Point::new(self.len(x)?, self.len(y)?))
    }
}

/// The board outline in `VX<n>`, `VY<n>` corners. A corner with a non-zero
/// `KIND<n>` is an arc around `CX<n>`, `CY<n>` that starts or ends there.
fn outline(p: &Props) -> Vec<Point> {
    let mut path: Vec<Point> = Vec::new();
    for i in 0.. {
        let Some(at) = p.point(&format!("VX{i}"), &format!("VY{i}")) else {
            break;
        };
        let arc = (p.num(&format!("KIND{i}")).unwrap_or(0.0) != 0.0)
            .then(|| {
                let center = p.point(&format!("CX{i}"), &format!("CY{i}"))?;
                let radius = p.len(&format!("R{i}"))?;
                let start = p.num(&format!("SA{i}"))?;
                let end = p.num(&format!("EA{i}"))?;
                Some(arc_sweep(
                    center,
                    radius,
                    start,
                    (end - start).rem_euclid(360.0),
                ))
            })
            .flatten();
        match arc {
            Some(mut pts) => {
                // Arcs are given counter-clockwise; the outline may pass
                // through them the other way.
                if at.distance(pts[pts.len() - 1]) < at.distance(pts[0]) {
                    pts.reverse();
                }
                path.extend(pts);
            }
            None => path.push(at),
        }
    }
    path.dedup_by(|a, b| a.distance(*b) < 1e-3);
    if path.len() < 3 {
        return Vec::new();
    }
    if path[0].distance(path[path.len() - 1]) > 1e-3 {
        path.push(path[0]);
    }
    path
}

/// Numbers the copper layers from the top, following the layer stack.
/// Internal planes get a number too, but hold no tracks.
fn layer_numbers(p: &Props) -> HashMap<u8, u16> {
    let mut out = HashMap::new();
    let mut at = LAYER_TOP;
    while at != 0 && !out.contains_key(&at) {
        out.insert(at, out.len() as u16);
        at = (p.num(&format!("LAYER{at}NEXT")))
            .filter(|n| (1.0..=54.0).contains(n))
            .map_or(0, |n| n as u8);
    }
    out
}

/// Common start of every binary record.
struct Head {
    layer: u8,
    keepout: bool,
    net: u16,
    polygon: u16,
    component: u16,
}

impl Head {
    fn read(r: &mut Fields) -> Option<Head> {
        let layer = r.u8()?;
        r.skip(1)?;
        let keepout = r.u8()? == 2;
        let (net, polygon, component) = (r.u16()?, r.u16()?, r.u16()?);
        r.skip(4)?;
        Some(Head {
            layer,
            keepout,
            net,
            polygon,
            component,
        })
    }
}

/// Calls `each` with the blocks of every record in a stream. Each record
/// has `blocks` of them. `each` gives `None` for a record it cannot read.
fn records(
    data: &[u8],
    what: &str,
    kind: u8,
    blocks: usize,
    mut each: impl FnMut(&mut [Fields]) -> Option<()>,
) -> Result<(), Error> {
    let mut r = Fields::new(data);
    let mut n = 0;
    while r.left() >= 5 {
        n += 1;
        let k = r.u8().unwrap_or(0);
        if k != kind {
            return Err(err(format!("{what} record {n} has unexpected type {k}")));
        }
        (0..blocks)
            .map(|_| r.block())
            .collect::<Option<Vec<_>>>()
            .and_then(|mut b| each(&mut b))
            .ok_or_else(|| err(format!("{what} record {n} is cut short")))?;
    }
    Ok(())
}

/// One pad.
struct Pad {
    head: Head,
    number: String,
    at: Point,
    shape: Option<PadShape>,
    hole: f64,
    plated: bool,
}

/// Copper of a pad on one side: sizes and shape code from the main block,
/// and the extra block's rounding and offset.
struct PadCopper {
    size: Point,
    shape: u8,
    /// Corner rounding in percent, if the pad is a rounded rectangle.
    rounding: Option<u8>,
    /// Copper centre relative to the hole, before rotation.
    offset: Point,
}

impl PadCopper {
    fn shape(&self, rotation: f64) -> Option<PadShape> {
        let (width, height) = (self.size.x, self.size.y);
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let rotation = rotation.rem_euclid(360.0);
        let shape = match (self.shape, self.rounding) {
            (1, Some(percent)) if percent < 100 => PadShape::Rect {
                width,
                height,
                rotation,
            },
            (1, _) if width == height => PadShape::Circle {
                radius: width / 2.0,
            },
            (1, _) => PadShape::Oval {
                width,
                height,
                rotation,
            },
            (2, _) => PadShape::Rect {
                width,
                height,
                rotation,
            },
            (3, _) => PadShape::Octagon {
                width,
                height,
                rotation,
            },
            _ => return None,
        };
        if self.offset.length() < 1e-3 {
            return Some(shape);
        }
        Some(PadShape::Polygon(
            shape.outline(self.offset.rotated(rotation)),
        ))
    }
}

fn read_pad(blocks: &mut [Fields]) -> Option<Pad> {
    let [name, _, _, _, main, extra] = blocks else {
        return None;
    };
    let number = name.short_string()?.trim().to_owned();
    let r = main;
    let head = Head::read(r)?;
    let at = r.point()?;
    let (top, _mid, bottom) = (r.point()?, r.point()?, r.point()?);
    let hole = r.len()?;
    let (top_shape, _, bottom_shape) = (r.u8()?, r.u8()?, r.u8()?);
    let rotation = r.f64()?;
    let plated = r.u8()? != 0;
    r.skip(1)?;
    let simple = r.u8()? == 0;

    // Which side to show: top, unless the pad is only on the bottom. Pads
    // without a stack of their own use the top size on every layer.
    let from_bottom = head.layer == LAYER_BOTTOM && !simple;
    let mut copper = PadCopper {
        size: if from_bottom { bottom } else { top },
        shape: if from_bottom { bottom_shape } else { top_shape },
        rounding: None,
        offset: Point::default(),
    };
    // The extra block has 32 entries per table, one per signal layer.
    let i = if from_bottom { 31 } else { 0 };
    if extra.left() >= 596 {
        let at = |at: usize| -> Option<f64> {
            let a = extra.b.get(at..at + 4)?.try_into().ok()?;
            Some(f64::from(i32::from_le_bytes(a)) / UNITS)
        };
        if hole > 0.0 {
            copper.offset = Point::new(at(275 + 4 * i)?, at(403 + 4 * i)?);
        }
        if extra.b.get(532 + i) == Some(&9) {
            copper.rounding = extra.b.get(564 + i).copied();
        }
    }
    Some(Pad {
        head,
        number,
        at,
        shape: copper.shape(rotation),
        hole,
        plated,
    })
}

/// Names of the nets, by index. Altium writes a bar over a letter as a
/// backslash after it (`R\S\T\`); the bars are dropped as long as that does
/// not give the name of another net.
fn net_names(props: &[Props]) -> Vec<String> {
    let raw: Vec<&str> = (props.iter())
        .map(|p| p.get("NAME").unwrap_or_default())
        .collect();
    let mut taken: HashSet<String> = raw.iter().map(|n| n.to_string()).collect();
    raw.iter()
        .map(|&n| {
            let plain = n.replace('\\', "");
            if plain != n && !plain.is_empty() && taken.insert(plain.clone()) {
                plain
            } else {
                n.to_owned()
            }
        })
        .collect()
}

/// `WideStrings6`: the real text of the records in `Texts6`, by index.
fn wide_strings(data: &[u8]) -> HashMap<u32, String> {
    let mut r = Fields::new(data);
    let mut out = HashMap::new();
    while let (Some(index), Some(mut text)) = (r.u32(), r.block()) {
        let units: Vec<u16> = std::iter::from_fn(|| text.u16())
            .take_while(|&u| u != 0)
            .collect();
        out.insert(index, String::from_utf16_lossy(&units));
    }
    out
}

struct Text {
    head: Head,
    at: Point,
    height: f64,
    rotation: f64,
    mirrored: bool,
    comment: bool,
    designator: bool,
    text: String,
}

fn read_text(blocks: &mut [Fields], wide: &HashMap<u32, String>) -> Option<Text> {
    let [r, plain] = blocks else { return None };
    let long = r.left() >= 123;
    let head = Head::read(r)?;
    let at = r.point()?;
    let height = r.len()?;
    r.skip(2)?;
    let rotation = r.f64()?;
    let mirrored = r.u8()? != 0;
    r.skip(4)?;
    let (mut comment, mut designator, mut text) = (false, false, None);
    if long {
        comment = r.u8()? != 0;
        designator = r.u8()? != 0;
        r.skip(4 + 64 + 1 + 4)?;
        text = wide.get(&r.u32()?).cloned();
    }
    Some(Text {
        head,
        at,
        height,
        rotation,
        mirrored,
        comment,
        designator,
        text: match text {
            Some(t) => t,
            None => plain.short_string().unwrap_or_default(),
        },
    })
}

/// A filled area: copper, artwork or a cutout.
struct Region {
    head: Head,
    board_cutout: bool,
    /// `KIND`: 0 is a filled area, others are cutouts in pours and the like.
    kind: f64,
    outline: Vec<Point>,
    holes: Vec<Vec<Point>>,
}

fn regions(data: &[u8]) -> Result<Vec<Region>, Error> {
    let path = |r: &mut Fields| -> Option<Vec<Point>> {
        let n = r.u32()? as usize;
        (0..n)
            .map(|_| Some(Point::new(r.f64()? / UNITS, r.f64()? / UNITS)))
            .collect()
    };
    let mut out = Vec::new();
    records(data, "Regions6", REC_REGION, 1, |b| {
        let r = &mut b[0];
        let head = Head::read(r)?;
        r.skip(1)?;
        let holes = r.u16()?;
        r.skip(2)?;
        let props = Props::parse(r.block()?.b);
        out.push(Region {
            head,
            board_cutout: props.get("ISBOARDCUTOUT") == Some("TRUE"),
            kind: props.num("KIND").unwrap_or(0.0),
            outline: path(r)?,
            holes: (0..holes).map(|_| path(r)).collect::<Option<_>>()?,
        });
        Some(())
    })?;
    Ok(out)
}

/// A filled rectangle of `Fills6`.
fn read_fill(r: &mut Fields) -> Option<(Head, Vec<Point>)> {
    let head = Head::read(r)?;
    let (a, c, rotation) = (r.point()?, r.point()?, r.f64()?);
    let center = Point::new((a.x + c.x) / 2.0, (a.y + c.y) / 2.0);
    let corners = [(a.x, a.y), (c.x, a.y), (c.x, c.y), (a.x, c.y)]
        .map(|(x, y)| center + (Point::new(x, y) - center).rotated(rotation));
    Some((head, corners.to_vec()))
}

/// Where a track or arc goes.
enum Place {
    Copper(CopperLayer),
    Silk(Side),
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    let file = Cfb::open(bytes).ok_or_else(|| err("the compound file is damaged"))?;
    let need = |name: &str| {
        file.read(&format!("{name}/Data"))
            .ok_or_else(|| err(format!("{name} is missing or cut short")))
    };
    // Kinds of object the board has none of may have no stream.
    let optional = |name: &str| {
        if file.has(&format!("{name}/Data")) {
            need(name)
        } else {
            Ok(Vec::new())
        }
    };

    let board_props = Props::stream(&need("Board6")?, "Board6")?;
    let board_props = board_props.first().ok_or_else(|| err("Board6 is empty"))?;
    let layers = layer_numbers(board_props);
    let components = Props::stream(&optional("Components6")?, "Components6")?;
    let nets = net_names(&Props::stream(&optional("Nets6")?, "Nets6")?);
    let net = |i: u16| -> Option<String> { nets.get(usize::from(i)).cloned() };
    // What a pour is made of often has no net itself, only the pour has.
    let pour_nets: Vec<Option<String>> = (Props::stream(&optional("Polygons6")?, "Polygons6")?
        .iter())
    .map(|p| net(p.num("NET").filter(|n| *n >= 0.0)? as u16))
    .collect();
    let copper_net = |head: &Head| -> Option<String> {
        net(head.net).or_else(|| pour_nets.get(usize::from(head.polygon))?.clone())
    };
    let copper_layer = |layer: u8| match layer {
        LAYER_TOP => Some(CopperLayer::Top),
        LAYER_BOTTOM => Some(CopperLayer::Bottom),
        2..=31 | 39..=54 => {
            let n = layers.get(&layer).copied().unwrap_or(u16::from(layer) - 1);
            Some(CopperLayer::Inner(n))
        }
        _ => None,
    };
    let signal_layer = |head: &Head| {
        copper_layer(head.layer).filter(|_| head.layer <= LAYER_BOTTOM && !head.keepout)
    };

    let mut b = BoardBuilder::new();
    let edge = outline(board_props);
    if !edge.is_empty() {
        b.add_outline_path(edge);
    }
    let regions = regions(&optional("Regions6")?)?;
    for r in regions.iter().filter(|r| r.board_cutout) {
        if let [first, _, _, ..] = r.outline[..] {
            let mut path = r.outline.clone();
            path.push(first);
            b.add_outline_path(path);
        }
    }

    let wide = wide_strings(&optional("WideStrings6")?);
    let mut texts = Vec::new();
    records(&optional("Texts6")?, "Texts6", REC_TEXT, 2, |r| {
        texts.push(read_text(r, &wide)?);
        Some(())
    })?;
    // The designator and comment texts of a part are what the board shows;
    // the component record only knows the schematic's designator.
    let mut designators = HashMap::new();
    let mut comments = HashMap::new();
    for t in &texts {
        let text = t.text.trim();
        if t.head.component != NONE && !text.is_empty() {
            if t.designator {
                designators.insert(t.head.component, text);
            } else if t.comment {
                comments.insert(t.head.component, text);
            }
        }
    }

    let mut pads: Vec<Vec<Pad>> = components.iter().map(|_| Vec::new()).collect();
    let mut free = Vec::new();
    records(&need("Pads6")?, "Pads6", REC_PAD, 6, |r| {
        let pad = read_pad(r)?;
        match pads.get_mut(usize::from(pad.head.component)) {
            _ if !matches!(pad.head.layer, LAYER_TOP | LAYER_BOTTOM | LAYER_MULTI) => {}
            Some(of_part) => of_part.push(pad),
            None => free.push(pad),
        }
        Some(())
    })?;

    let mut parts: HashMap<u16, PartId> = HashMap::new();
    for (i, (c, pads)) in components.iter().zip(pads).enumerate() {
        // Bare holes are not pins, and a part without pins is artwork.
        let pads: Vec<Pad> = (pads.into_iter())
            .filter(|p| p.plated || p.hole <= 0.0)
            .collect();
        let Ok(i) = u16::try_from(i) else { break };
        if pads.is_empty() {
            continue;
        }
        let side = match c.get("LAYER") {
            Some("BOTTOM") => Side::Bottom,
            _ => Side::Top,
        };
        let name = (designators.get(&i).copied())
            .or(c.get("SOURCEDESIGNATOR"))
            .unwrap_or_default();
        let through = pads.iter().any(|p| p.head.layer == LAYER_MULTI);
        let package = c.get("PATTERN").map(|p| {
            let p = p.rsplit(['\\', '/']).next().unwrap_or(p);
            p.to_owned()
        });
        let id = b.add_part(PartSpec {
            name: name.to_owned(),
            side,
            mount: if through {
                Mount::ThroughHole
            } else {
                Mount::Smd
            },
            origin: c.point("X", "Y"),
            rotation: c.num("ROTATION").map(|r| r.rem_euclid(360.0)),
            value: comments.get(&i).map(|v| v.to_string()),
            package,
            outline: Vec::new(),
        });
        parts.insert(i, id);
        for p in pads {
            b.add_pin(
                id,
                PinSpec {
                    number: p.number,
                    position: p.at,
                    side: Some(pad_side(p.head.layer)),
                    net: net(p.head.net),
                    shape: p.shape,
                    drill: (p.hole > 0.0).then_some(p.hole),
                    ..Default::default()
                },
            );
        }
    }
    for p in free {
        if p.hole <= 0.0 {
            b.add_nail(0, p.at, pad_side(p.head.layer), net(p.head.net).as_deref());
        } else if p.plated {
            b.add_via(ViaSpec {
                position: p.at,
                side: None,
                layers: None,
                net: net(p.head.net),
                radius: p.shape.map(|s| s.equivalent_radius()),
                drill: Some(p.hole),
            });
        }
    }

    records(&optional("Vias6")?, "Vias6", REC_VIA, 1, |r| {
        let r = &mut r[0];
        let head = Head::read(r)?;
        let (at, diameter, hole) = (r.point()?, r.len()?, r.len()?);
        let ends = [copper_layer(r.u8()?), copper_layer(r.u8()?)];
        let depth = |l: &CopperLayer| match l {
            CopperLayer::Top => 0,
            CopperLayer::Inner(n) => u32::from(*n),
            CopperLayer::Bottom => u32::MAX,
        };
        let layers = match ends {
            [Some(a), Some(b)] if depth(&a) <= depth(&b) => Some((a, b)),
            [Some(a), Some(b)] => Some((b, a)),
            // Not on copper.
            _ => return Some(()),
        };
        b.add_via(ViaSpec {
            position: at,
            side: None,
            layers,
            net: net(head.net),
            radius: (diameter > 0.0).then_some(diameter / 2.0),
            drill: (hole > 0.0).then_some(hole),
        });
        Some(())
    })?;

    let place = |head: &Head| -> Option<Place> {
        match head.layer {
            LAYER_TOP_OVERLAY => return Some(Place::Silk(Side::Top)),
            LAYER_BOTTOM_OVERLAY => return Some(Place::Silk(Side::Bottom)),
            // Includes the lines of hatched pours.
            _ => signal_layer(head),
        }
        .map(Place::Copper)
    };
    let mut draw = |head: &Head, path: Vec<Point>, width: f64| match place(head) {
        Some(Place::Copper(layer)) => {
            for w in path.windows(2) {
                let mut t = TrackSpec::new(w[0], w[1], width.max(0.0), layer);
                t.net = copper_net(head);
                b.add_track(t);
            }
        }
        Some(Place::Silk(side)) => b.add_silk(Silk {
            side,
            part: parts.get(&head.component).copied(),
            width: width.max(0.0),
            kind: SilkKind::Path(path),
        }),
        None => {}
    };
    records(&optional("Tracks6")?, "Tracks6", REC_TRACK, 1, |r| {
        let r = &mut r[0];
        let head = Head::read(r)?;
        let path = vec![r.point()?, r.point()?];
        draw(&head, path, r.len()?);
        Some(())
    })?;
    records(&optional("Arcs6")?, "Arcs6", REC_ARC, 1, |r| {
        let r = &mut r[0];
        let head = Head::read(r)?;
        let (center, radius) = (r.point()?, r.len()?);
        let (start, end) = (r.f64()?, r.f64()?);
        let width = r.len()?;
        let mut sweep = (end - start).rem_euclid(360.0);
        if sweep < 1e-6 {
            sweep = 360.0;
        }
        let from = center + Point::new(radius, 0.0).rotated(start);
        draw(&head, arc_from(center, from, sweep), width);
        Some(())
    })?;

    let mut fill = |head: &Head, outline: Vec<Point>, holes: Vec<Vec<Point>>| {
        if let Some(layer) = signal_layer(head) {
            b.add_pour(PourSpec {
                outline,
                holes,
                layer,
                net: copper_net(head),
            });
        }
    };
    for r in regions {
        if r.kind == 0.0 && !r.board_cutout {
            fill(&r.head, r.outline, r.holes);
        }
    }
    records(&optional("Fills6")?, "Fills6", REC_FILL, 1, |r| {
        let (head, outline) = read_fill(&mut r[0])?;
        fill(&head, outline, Vec::new());
        Some(())
    })?;

    for t in texts {
        let side = match t.head.layer {
            LAYER_TOP_OVERLAY => Side::Top,
            LAYER_BOTTOM_OVERLAY => Side::Bottom,
            _ => continue,
        };
        // A leading dot marks a placeholder such as `.Layer_Name`.
        if t.comment || t.text.trim_start().starts_with('.') {
            continue;
        }
        b.add_silk(Silk {
            side,
            part: parts.get(&t.head.component).copied(),
            width: 0.0,
            kind: SilkKind::Text(SilkText {
                text: t.text.trim().to_owned(),
                position: t.at,
                height: t.height,
                rotation: t.rotation,
                mirrored: t.mirrored,
            }),
        });
    }
    Ok(b.finish())
}

fn pad_side(layer: u8) -> Side {
    match layer {
        LAYER_TOP => Side::Top,
        LAYER_BOTTOM => Side::Bottom,
        _ => Side::Both,
    }
}

#[cfg(test)]
pub(crate) mod tests;
