//! Teboview (Tebo-ICT view) boardview files (`.tvw`).
//!
//! TVW is a little-endian binary format written by Tebo-ICT test tools,
//! common for laptop boards made by LCFC, Quanta and Compal. The layout
//! comes from Pavel Kovalenko's eagleview `TeboBoard.cpp` (MIT, the only
//! complete open reader) and the notes in BoardRipper's `TVW_FORMAT.md`.
//! No code was copied.
//!
//! ```text
//! header   pstr type (obfuscated, "Tebo-ictview files."), u32 1,
//!          pstr customer, password, date, 3 x pstr, 3 x u32, u32 layers
//! layers   each: up to 4 u32, the first non-zero is 3 (copper/logic)
//!          or 1 (drill/through); u32 2, u32 1; pstr name, initial name,
//!          path; u32 kind, pad colour, line colour; then the body
//! 4 x u32 0
//! nets     u32 count, u32 count, count x pstr (0-based; -1 = no net)
//! probes, fixtures, a settings block   (skipped, see below)
//! parts    u32 count, u32 ?, then parts with their pins
//! decals   u32 3, u32 count, ...        (not read)
//! ```
//!
//! `pstr` is a `u8` length and that many bytes. Coordinates are `i32` in
//! hundredths of a mil, +Y up.
//!
//! A logic layer holds a D-code table of pad shapes (codes from 10), then
//! pads, lines, arcs and copper surfaces, test points and a test sequence.
//! A through layer holds drill tools, then holes (`0x08`), slots (`0x0A`)
//! and arcs (`0x0B`). An unused through layer has no tool table at all
//! (tool count 0) and nothing after it. Silkscreen layers (kinds 7 and 8)
//! are logic layers whose lines and arcs become silkscreen.
//!
//! A pin points at a pad: `handle / 8` is the pad's index on its part's
//! copper layer, and the pad carries the position, shape and net.
//!
//! A part's box goes around its pads, but some writers place it wrongly:
//! they measure it from pin 1 and then put it at the part's middle, so
//! every box sits off to one side. Such files are recognised by pins that
//! lie outside their part's box, and their boxes are centred on the pads.
//!
//! The probe and fixture blocks between the nets and the parts vary between
//! writers and are not needed to show the board, so they are not parsed.
//! The parts list is found by trying each position after the nets: a
//! position counts only if every part from there reads cleanly, every name
//! is printable and the decal marker (`u32 3`) follows the last part.

use std::collections::HashSet;

use freebv_core::{
    Board, BoardBuilder, CopperLayer, Mount, PadShape, PartSpec, PinSpec, Point, Rect, Side, Silk,
    SilkKind, TrackSpec, ViaSpec,
};

use crate::geom::arc_sweep;
use crate::{Error, Format};

const F: Format = Format::Tvw;
/// File units per mil.
const SCALE: f64 = 100.0;
/// The first D-code; shapes are numbered from here.
const FIRST_DCODE: u32 = 10;

// Layer kinds.
const KIND_TOP: u32 = 1;
const KIND_BOTTOM: u32 = 2;
const KIND_SIGNAL: u32 = 3;
const KIND_PLANE: u32 = 4;
const KIND_SILK_TOP: u32 = 7;
const KIND_SILK_BOTTOM: u32 = 8;
const KIND_DRILL: u32 = 11;
const KIND_ROUTE: u32 = 12;

/// Undoes the substitution cipher used for header strings. Each letter or
/// digit is shifted by an amount that depends on its position.
pub fn decode_string(s: &[u8]) -> String {
    s.iter()
        .enumerate()
        .map(|(i, &c)| char::from(decode_char(c, i)))
        .collect()
}

fn decode_char(c: u8, i: usize) -> u8 {
    let (c, i3, i10) = (i32::from(c), (i % 3) as i32, (i % 10) as i32);
    let out = match c as u8 {
        b'a'..=b'j' => {
            let mut x = c - i3 - 4;
            if x < i32::from(b'a') {
                x += 10;
            }
            154 - x
        }
        b'k'..=b'z' => {
            let x = c - i10 - 5;
            if x < i32::from(b'k') {
                x + 16
            } else {
                x
            }
        }
        b'A'..=b'Z' => {
            let x = c + i10 + 5;
            if x > i32::from(b'Z') {
                x - 26
            } else {
                x
            }
        }
        b'0'..=b'9' => {
            let mut x = c + i3 + 4;
            if x > i32::from(b'9') {
                x -= 10;
            }
            x + 49
        }
        _ => c,
    };
    out as u8
}

/// True if the bytes start like a TVW file: the first string decodes to
/// the Teboview file type.
pub fn is_tvw(bytes: &[u8]) -> bool {
    let Some(&len) = bytes.first() else {
        return false;
    };
    let len = usize::from(len);
    if !(4..=64).contains(&len) || bytes.len() < 1 + len + 4 {
        return false;
    }
    decode_string(&bytes[1..1 + len])
        .to_ascii_lowercase()
        .starts_with("tebo")
}

/// Parses a TVW file.
pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    if !is_tvw(bytes) {
        return Err(Error::invalid(F, "not a Teboview file"));
    }
    let mut r = Reader::new(bytes);
    let layer_count = read_header(&mut r)?;
    let mut layers = Vec::new();
    for i in 0..layer_count {
        layers.push(read_layer(&mut r).map_err(|e| e.context(&format!("layer {}", i + 1)))?);
    }
    for _ in 0..4 {
        r.expect_u32(0, "separator after the layers")?;
    }
    let nets = read_nets(&mut r)?;
    let parts = find_parts(bytes, r.pos)
        .ok_or_else(|| Error::invalid(F, "could not find the parts list after the probe data"))?;
    build(&layers, &nets, &parts)
}

// ---------------------------------------------------------------------------
// Reading

/// A read error, with the byte offset where it happened.
#[derive(Debug)]
struct ReadError {
    pos: usize,
    message: String,
}

impl ReadError {
    fn context(self, what: &str) -> ReadError {
        ReadError {
            pos: self.pos,
            message: format!("{what}: {}", self.message),
        }
    }
}

impl From<ReadError> for Error {
    fn from(e: ReadError) -> Error {
        Error::invalid(F, format!("{} (at byte 0x{:x})", e.message, e.pos))
    }
}

type R<T> = Result<T, ReadError>;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    fn err<T>(&self, message: impl Into<String>) -> R<T> {
        Err(ReadError {
            pos: self.pos,
            message: message.into(),
        })
    }
    fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        match self.data.get(self.pos..self.pos.saturating_add(n)) {
            Some(b) if self.pos.checked_add(n).is_some() => {
                self.pos += n;
                Ok(b)
            }
            _ => self.err("file ends early"),
        }
    }
    fn skip(&mut self, n: usize) -> R<()> {
        self.bytes(n).map(|_| ())
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn bool(&mut self) -> R<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            v => {
                self.pos -= 1;
                self.err(format!("expected a flag (0 or 1), found {v}"))
            }
        }
    }
    fn u32(&mut self) -> R<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> R<i32> {
        self.u32().map(|v| v as i32)
    }
    fn f32(&mut self) -> R<f32> {
        self.u32().map(f32::from_bits)
    }
    fn coord(&mut self) -> R<f64> {
        Ok(f64::from(self.i32()?) / SCALE)
    }
    fn point(&mut self) -> R<Point> {
        Ok(Point::new(self.coord()?, self.coord()?))
    }
    fn pstr(&mut self) -> R<&'a [u8]> {
        let n = usize::from(self.u8()?);
        self.bytes(n)
    }
    fn string(&mut self) -> R<String> {
        Ok(String::from_utf8_lossy(self.pstr()?).trim().to_string())
    }
    fn expect_u32(&mut self, want: u32, what: &str) -> R<()> {
        let v = self.u32()?;
        if v != want {
            self.pos -= 4;
            return self.err(format!("{what}: expected {want}, found {v}"));
        }
        Ok(())
    }
    /// A record count, checked against the bytes left so a damaged count
    /// cannot ask for gigabytes.
    fn count(&mut self, min_record: usize) -> R<usize> {
        let n = self.u32()? as usize;
        let left = self.data.len() - self.pos;
        if n.saturating_mul(min_record.max(1)) > left {
            self.pos -= 4;
            return self.err(format!("count {n} does not fit in the file"));
        }
        Ok(n)
    }
}

fn read_header(r: &mut Reader) -> R<usize> {
    r.pstr()?; // file type, checked by is_tvw
    r.u32()?;
    // Customer, password, date and three more strings. Older files leave
    // them empty (a single zero byte each).
    for _ in 0..6 {
        r.pstr()?;
    }
    r.skip(12)?; // three sizes
    let n = r.u32()? as usize;
    if n == 0 || n > 256 {
        r.pos -= 4;
        return r.err(format!("implausible layer count {n}"));
    }
    Ok(n)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ShapeKind {
    Round,
    Rect,
    RoundRect,
    Poly,
}

#[derive(Debug, Clone)]
struct Shape {
    kind: ShapeKind,
    w: f64,
    h: f64,
    /// Degrees.
    turn: f64,
    /// Outline of a `Poly` relative to the pin, already turned with the
    /// part. The pin need not be in its middle, or even inside it.
    points: Vec<Point>,
}

impl Shape {
    fn pad_shape(&self) -> Option<PadShape> {
        if !(self.w > 0.0 && self.h > 0.0) || !self.w.is_finite() || !self.h.is_finite() {
            return None;
        }
        let rotation = if self.turn.is_finite() {
            self.turn
        } else {
            0.0
        };
        Some(match self.kind {
            ShapeKind::Round if (self.w - self.h).abs() < 1e-6 => PadShape::Circle {
                radius: self.w / 2.0,
            },
            ShapeKind::Round => PadShape::Oval {
                width: self.w,
                height: self.h,
                rotation,
            },
            ShapeKind::Poly => return PadShape::from_outline(self.points.clone()),
            ShapeKind::Rect | ShapeKind::RoundRect => PadShape::Rect {
                width: self.w,
                height: self.h,
                rotation,
            },
        })
    }
}

#[derive(Debug, Clone)]
struct Pad {
    net: i32,
    dcode: u32,
    pos: Point,
    /// Hole diameter in mils, if drilled.
    hole: Option<f64>,
}

#[derive(Debug, Clone)]
struct Line {
    net: i32,
    dcode: u32,
    a: Point,
    b: Point,
}

#[derive(Debug, Clone)]
struct Arc {
    net: i32,
    dcode: u32,
    center: Point,
    radius: f64,
    start: f64,
    sweep: f64,
}

#[derive(Debug, Default)]
struct LogicLayer {
    shapes: Vec<Shape>,
    pads: Vec<Pad>,
    lines: Vec<Line>,
    arcs: Vec<Arc>,
}

#[derive(Debug, Default)]
struct ThroughLayer {
    /// Tool diameters in mils, by 1-based tool number.
    tools: Vec<f64>,
    holes: Vec<(i32, u32, Point)>,
    slots: Vec<(Point, Point)>,
    arcs: Vec<(Point, f64, f64, f64)>,
}

#[derive(Debug)]
enum Body {
    Logic(LogicLayer),
    Through(ThroughLayer),
}

#[derive(Debug)]
struct Layer {
    kind: u32,
    body: Body,
}

impl Layer {
    fn logic(&self) -> Option<&LogicLayer> {
        match &self.body {
            Body::Logic(l) => Some(l),
            Body::Through(_) => None,
        }
    }
}

fn read_layer(r: &mut Reader) -> R<Layer> {
    let mut object = 0;
    for _ in 0..4 {
        object = r.u32()?;
        if object != 0 {
            break;
        }
    }
    if object != 1 && object != 3 {
        r.pos -= 4;
        return r.err(format!("unknown layer type {object}"));
    }
    r.expect_u32(2, "layer header")?;
    r.expect_u32(1, "layer header")?;
    r.pstr()?; // name
    r.pstr()?; // initial name
    r.pstr()?; // source path
    let kind = r.u32()?;
    r.skip(8)?; // pad and line colours
    let body = if object == 3 {
        Body::Logic(read_logic(r)?)
    } else {
        Body::Through(read_through(r)?)
    };
    Ok(Layer { kind, body })
}

fn read_shape(r: &mut Reader) -> R<Shape> {
    r.expect_u32(1, "pad shape")?;
    let w = r.coord()?;
    let h = r.coord()?;
    let kind = r.u32()?;
    let mut shape = Shape {
        kind: ShapeKind::Round,
        w,
        h,
        turn: 0.0,
        points: Vec::new(),
    };
    match kind {
        0 => r.skip(8)?,
        1 | 3 => {
            shape.kind = if kind == 1 {
                ShapeKind::Rect
            } else {
                ShapeKind::RoundRect
            };
            shape.turn = f64::from(r.f32()?);
            r.skip(4)?; // corner radius
        }
        5 => {
            shape.kind = ShapeKind::Poly;
            r.skip(4)?;
            r.pstr()?; // name
            let (lo, hi) = (r.point()?, r.point()?); // bounding box
            let mut polygons = Vec::new();
            let parts = r.count(4)?;
            for _ in 0..parts {
                match r.u32()? {
                    2 => {
                        r.skip(12)?;
                        let n = r.count(8)?;
                        polygons.push((0..n).map(|_| r.point()).collect::<R<Vec<_>>>()?);
                    }
                    // A stroke: two points and a width.
                    5 => r.skip(12 + 16 + 4)?,
                    v => {
                        r.pos -= 4;
                        return r.err(format!("unknown pad shape part {v}"));
                    }
                }
            }
            // The model holds one outline per pad. Pads made of strokes or
            // of several polygons are shown as their bounding box.
            shape.points = match polygons.pop() {
                Some(p) if polygons.is_empty() && p.len() >= 3 => p,
                _ => Rect::from_points([lo, hi]).map_or(Vec::new(), |b| b.to_path()),
            };
        }
        v => {
            r.pos -= 4;
            return r.err(format!("unknown pad shape {v}"));
        }
    }
    Ok(shape)
}

fn read_logic(r: &mut Reader) -> R<LogicLayer> {
    let mut layer = LogicLayer::default();
    // The highest D-code, not a count.
    let max_dcode = r.u32()?;
    if max_dcode != 0 {
        if max_dcode < FIRST_DCODE {
            r.pos -= 4;
            return r.err(format!("bad D-code table size {max_dcode}"));
        }
        let n = (max_dcode - FIRST_DCODE) as usize;
        if n.saturating_mul(24) > r.data.len() - r.pos {
            return r.err("D-code table does not fit in the file");
        }
        for _ in 0..n {
            layer.shapes.push(read_shape(r)?);
        }
        let order = r.u32()?;
        if order != 1 && order != 2 {
            r.pos -= 4;
            return r.err(format!("unknown layer data order {order}"));
        }
        r.expect_u32(0, "layer data order")?;
        r.expect_u32(1, "layer data order")?;
        read_pads(r, &mut layer)?;
        read_lines(r, &mut layer)?;
        read_arcs(r, &mut layer)?;
        skip_surfaces(r)?;
        if order == 2 {
            r.skip(16)?;
            read_lines(r, &mut layer)?;
            read_arcs(r, &mut layer)?;
            r.expect_u32(0, "after the second lines and arcs")?;
        }
    }
    skip_unknown_items(r)?;
    skip_test_points(r)?;
    Ok(layer)
}

fn check_dcode(r: &Reader, layer: &LogicLayer, dcode: u32) -> R<()> {
    let ok = dcode
        .checked_sub(FIRST_DCODE)
        .is_some_and(|i| (i as usize) < layer.shapes.len());
    if ok {
        Ok(())
    } else {
        r.err(format!("D-code {dcode} is not in the table"))
    }
}

fn read_pads(r: &mut Reader, layer: &mut LogicLayer) -> R<()> {
    let n = r.count(19)?;
    if n == 0 {
        return Ok(());
    }
    r.expect_u32(2, "pad list")?;
    layer.pads.reserve(n);
    for _ in 0..n {
        let net = r.i32()?;
        let dcode = r.u32()?;
        check_dcode(r, layer, dcode)?;
        let pos = r.point()?;
        let exposed = r.bool()?;
        let copper = r.bool()?;
        let test_point = r.u8()?;
        let mut hole = None;
        if copper {
            let something = r.bool()?;
            if test_point == 1 {
                r.skip(12)?;
            }
            if exposed || something {
                r.skip(16)?; // exposed area
            }
            let has_hole = r.bool()?;
            r.u8()?;
            if has_hole {
                r.skip(7)?;
                let size = r.point()?;
                r.u8()?;
                hole = (size.x > 0.0).then_some(size.x);
            }
        }
        layer.pads.push(Pad {
            net,
            dcode,
            pos,
            hole,
        });
    }
    Ok(())
}

fn read_lines(r: &mut Reader, layer: &mut LogicLayer) -> R<()> {
    let n = r.count(24)?;
    if n == 0 {
        return Ok(());
    }
    r.expect_u32(0, "line list")?;
    for _ in 0..n {
        let net = r.i32()?;
        let dcode = r.u32()?;
        check_dcode(r, layer, dcode)?;
        let a = r.point()?;
        let b = r.point()?;
        layer.lines.push(Line { net, dcode, a, b });
    }
    Ok(())
}

fn read_arcs(r: &mut Reader, layer: &mut LogicLayer) -> R<()> {
    let n = r.count(28)?;
    if n == 0 {
        return Ok(());
    }
    r.expect_u32(0, "arc list")?;
    for _ in 0..n {
        let net = r.i32()?;
        let dcode = r.u32()?;
        check_dcode(r, layer, dcode)?;
        let center = r.point()?;
        let radius = r.coord()?;
        let start = f64::from(r.f32()?);
        let sweep = f64::from(r.f32()?);
        layer.arcs.push(Arc {
            net,
            dcode,
            center,
            radius,
            start,
            sweep,
        });
    }
    Ok(())
}

fn skip_surfaces(r: &mut Reader) -> R<()> {
    let n = r.count(16)?;
    if n == 0 {
        return Ok(());
    }
    r.expect_u32(2, "surface list")?;
    for _ in 0..n {
        r.skip(4)?; // net
        let edges = r.count(8)?;
        r.skip(edges * 8)?;
        r.skip(4)?; // line width
        let voids = r.count(8)?;
        if voids > 0 {
            for _ in 0..voids {
                let tag = r.u32()?;
                if tag > 1 {
                    r.pos -= 4;
                    return r.err(format!("unknown surface cutout tag {tag}"));
                }
                let edges = r.count(8)?;
                r.skip(edges * 8)?;
            }
            r.skip(4)?;
        }
    }
    Ok(())
}

fn skip_unknown_items(r: &mut Reader) -> R<()> {
    let n = r.count(36)?;
    r.skip(4)?;
    if n > 0 {
        for _ in 0..n {
            r.pstr()?;
            r.skip(8 + 6 * 4 + 3 + 4)?;
        }
        r.expect_u32(0, "after the layer items")?;
    }
    r.expect_u32(7, "after the layer items")
}

fn skip_test_points(r: &mut Reader) -> R<()> {
    const TEST_POINT: usize = 42;
    const TEST_POINT_2: usize = 54;
    const TEST_NODE: usize = 9;
    let n = r.count(TEST_POINT)?;
    r.skip(n * TEST_POINT)?;
    r.expect_u32(0, "test points")?;
    r.expect_u32(4, "test points")?;
    for _ in 0..2 {
        let n = r.count(TEST_POINT_2)?;
        r.skip(4)?;
        r.skip(n * TEST_POINT_2)?;
    }
    let n = r.count(TEST_NODE)?;
    let param = r.u32()?;
    r.skip(n * TEST_NODE)?;
    if param == 1 {
        r.skip(12)?;
    }
    Ok(())
}

fn read_through(r: &mut Reader) -> R<ThroughLayer> {
    let mut layer = ThroughLayer::default();
    r.expect_u32(0, "drill layer")?;
    r.expect_u32(0, "drill layer")?;
    let tools = r.count(29)?;
    if tools == 0 {
        // An unused drill layer: no tool table and no drill list. The
        // zero words that follow are skipped by the next layer's header.
        return Ok(layer);
    }
    for _ in 1..tools {
        r.skip(2)?;
        layer.tools.push(r.coord()?);
        r.skip(20 + 3)?;
    }
    r.u8()?;
    let n = r.count(17)?;
    r.skip(4)?;
    for _ in 0..4 {
        r.expect_u32(0, "drill list")?;
    }
    for _ in 0..n {
        match r.u8()? {
            0x08 => {
                let net = r.i32()?;
                let tool = r.u32()?;
                let pos = r.point()?;
                layer.holes.push((net, tool, pos));
            }
            0x0a => {
                r.skip(8)?;
                let a = r.point()?;
                let b = r.point()?;
                r.skip(4)?;
                layer.slots.push((a, b));
            }
            0x0b => {
                r.skip(8)?;
                let center = r.point()?;
                let radius = r.coord()?;
                let start = f64::from(r.f32()?);
                let sweep = f64::from(r.f32()?);
                layer.arcs.push((center, radius, start, sweep));
            }
            v => {
                r.pos -= 1;
                return r.err(format!("unknown drill record 0x{v:02x}"));
            }
        }
    }
    Ok(layer)
}

fn read_nets(r: &mut Reader) -> R<Vec<String>> {
    let n = r.count(1)?;
    let n2 = r.u32()? as usize;
    if n != n2 {
        r.pos -= 4;
        return r.err(format!("net counts differ ({n} and {n2})"));
    }
    (0..n).map(|_| r.string()).collect()
}

#[derive(Debug)]
struct RawPin {
    handle: u32,
    name: String,
}

#[derive(Debug)]
struct RawPart {
    name: String,
    bbox: (Point, Point),
    value: String,
    layer: u32,
    pins: Vec<RawPin>,
}

/// A reference designator: printable, no spaces, not empty.
fn is_refdes(s: &[u8]) -> bool {
    !s.is_empty() && s.len() <= 48 && s.iter().all(|c| c.is_ascii_graphic())
}

fn read_part(r: &mut Reader) -> R<RawPart> {
    let name = r.pstr()?;
    if !is_refdes(name) {
        return r.err("part name is not printable");
    }
    let name = String::from_utf8_lossy(name).into_owned();
    let bbox = (r.point()?, r.point()?);
    r.point()?; // position
    r.skip(4 + 4 + 4)?; // angle, decal, type
    r.expect_u32(0, "part")?;
    r.skip(4)?; // height
    let has_serial = r.bool()?;
    let value = r.string()?;
    for _ in 0..3 {
        r.pstr()?; // tolerances, description
    }
    if has_serial {
        r.pstr()?;
        r.expect_u32(0, "part serial")?;
    }
    let pin_count = r.count(17)?;
    let layer = r.u32()?;
    r.expect_u32(0, "part")?;
    let mut pins = Vec::with_capacity(pin_count);
    let mut extra = 0usize;
    for _ in 0..pin_count {
        let handle = r.u32()?;
        r.expect_u32(0, "pin")?;
        r.u32()?; // 1-based index
        let name = r.string()?;
        // Contacts of this pin on the other side, listed after the pins.
        extra = extra.saturating_add(r.u32()? as usize);
        pins.push(RawPin { handle, name });
    }
    if extra > 0 {
        r.skip(8)?;
        if extra.saturating_mul(13) > r.data.len() - r.pos {
            return r.err("too many other-side contacts");
        }
        for _ in 0..extra {
            r.skip(12)?;
            r.pstr()?;
        }
    }
    Ok(RawPart {
        name,
        bbox,
        value,
        layer,
        pins,
    })
}

/// Reads the parts list starting exactly at `pos`, and checks that the
/// decal list follows.
fn parts_at(bytes: &[u8], pos: usize) -> Option<Vec<RawPart>> {
    let mut r = Reader::new(bytes);
    r.pos = pos;
    let n = r.u32().ok()? as usize;
    if n == 0 || n > 200_000 || n.saturating_mul(60) > bytes.len() - r.pos {
        return None;
    }
    r.u32().ok()?;
    // Cheap check before reading everything.
    let first = *bytes.get(r.pos)? as usize;
    if !is_refdes(bytes.get(r.pos + 1..r.pos + 1 + first)?) {
        return None;
    }
    let mut parts = Vec::with_capacity(n);
    for _ in 0..n {
        parts.push(read_part(&mut r).ok()?);
    }
    (r.u32().ok()? == 3).then_some(parts)
}

fn find_parts(bytes: &[u8], from: usize) -> Option<Vec<RawPart>> {
    (from..bytes.len().saturating_sub(8)).find_map(|pos| parts_at(bytes, pos))
}

// ---------------------------------------------------------------------------
// Building the board

fn net_name(nets: &[String], net: i32) -> Option<String> {
    usize::try_from(net)
        .ok()
        .and_then(|i| nets.get(i))
        .filter(|n| !n.is_empty())
        .cloned()
}

fn side_of(kind: u32) -> Option<Side> {
    match kind {
        KIND_TOP => Some(Side::Top),
        KIND_BOTTOM => Some(Side::Bottom),
        _ => None,
    }
}

/// The copper layer a part's pins are on. Files written so far give the
/// index of that layer; the layer kind (1 top, 2 bottom) is accepted too.
fn part_layer(layers: &[Layer], layer: u32) -> Option<&Layer> {
    let by_index = layers
        .get(layer as usize)
        .filter(|l| l.logic().is_some() && side_of(l.kind).is_some());
    by_index.or_else(|| {
        side_of(layer)?;
        layers
            .iter()
            .find(|l| l.kind == layer && l.logic().is_some())
    })
}

/// The pads a part's pins point at. Pins with a bad handle are left out;
/// `build` reports those.
fn part_pads<'a>(layers: &'a [Layer], part: &RawPart) -> Vec<(&'a Pad, &'a Shape)> {
    let Some(copper) = part_layer(layers, part.layer).and_then(Layer::logic) else {
        return Vec::new();
    };
    part.pins
        .iter()
        .filter_map(|pin| copper.pads.get((pin.handle / 8) as usize))
        .map(|pad| (pad, &copper.shapes[(pad.dcode - FIRST_DCODE) as usize]))
        .collect()
}

/// True if the file's part boxes are placed beside their parts (see the
/// module notes): most parts with two or more pins have a pin centre
/// outside their box. Single-pin parts say nothing, as their pin 1 is also
/// their middle.
fn boxes_are_misplaced(layers: &[Layer], parts: &[RawPart]) -> bool {
    /// Rounding allowance in mils.
    const SLACK: f64 = 1.0;
    let (mut inside, mut outside) = (0usize, 0usize);
    for part in parts {
        let pads = part_pads(layers, part);
        let Some(area) = Rect::from_points([part.bbox.0, part.bbox.1]) else {
            continue;
        };
        if pads.len() < 2 {
            continue;
        }
        let area = area.expanded(SLACK);
        if pads.iter().all(|(pad, _)| area.contains(pad.pos)) {
            inside += 1;
        } else {
            outside += 1;
        }
    }
    outside > inside
}

/// The part's box moved so that its middle is the middle of its pads.
fn centred_box(layers: &[Layer], part: &RawPart) -> (Point, Point) {
    let (lo, hi) = part.bbox;
    let corners = part_pads(layers, part)
        .into_iter()
        .flat_map(|(pad, shape)| match shape.pad_shape() {
            Some(s) => s.outline(pad.pos),
            None => vec![pad.pos],
        });
    let Some(pads) = Rect::from_points(corners) else {
        return part.bbox;
    };
    let c = pads.center();
    let (dx, dy) = (c.x - (lo.x + hi.x) / 2.0, c.y - (lo.y + hi.y) / 2.0);
    (
        Point::new(lo.x + dx, lo.y + dy),
        Point::new(hi.x + dx, hi.y + dy),
    )
}

fn build(layers: &[Layer], nets: &[String], parts: &[RawPart]) -> Result<Board, Error> {
    let mut b = BoardBuilder::new();
    let mut pin_spots = HashSet::new();
    let misplaced = boxes_are_misplaced(layers, parts);
    let spot = |p: Point| ((p.x * 10.0).round() as i64, (p.y * 10.0).round() as i64);
    for part in parts {
        let Some(layer) = part_layer(layers, part.layer) else {
            return Err(Error::invalid(
                F,
                format!(
                    "part {} is on layer {}, which is not a top or bottom copper layer",
                    part.name, part.layer
                ),
            ));
        };
        let copper = layer.logic().expect("checked by part_layer");
        let side = side_of(layer.kind).expect("checked by part_layer");
        let mut pins = Vec::with_capacity(part.pins.len());
        for pin in &part.pins {
            let Some(pad) = copper.pads.get((pin.handle / 8) as usize) else {
                return Err(Error::invalid(
                    F,
                    format!("pin {}.{} points at a missing pad", part.name, pin.name),
                ));
            };
            pins.push((pin, pad));
        }
        let (lo, hi) = if misplaced {
            centred_box(layers, part)
        } else {
            part.bbox
        };
        let mut spec = PartSpec::new(part.name.clone(), side);
        if pins.iter().any(|(_, pad)| pad.hole.is_some()) {
            spec.mount = Mount::ThroughHole;
        }
        spec.value = Some(part.value.clone()).filter(|v| !v.is_empty());
        if hi.x > lo.x && hi.y > lo.y {
            spec.outline = vec![lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)];
        }
        let id = b.add_part(spec);
        for (pin, pad) in pins {
            let shape = &copper.shapes[(pad.dcode - FIRST_DCODE) as usize];
            pin_spots.insert(spot(pad.pos));
            b.add_pin(
                id,
                PinSpec {
                    number: pin.name.clone(),
                    position: pad.pos,
                    // Connectors often mix drilled posts and surface pads.
                    side: Some(if pad.hole.is_some() { Side::Both } else { side }),
                    net: net_name(nets, pad.net),
                    shape: shape.pad_shape(),
                    drill: pad.hole,
                    ..PinSpec::default()
                },
            );
        }
    }

    let mut inner = 0u16;
    let mut outline = Vec::new();
    for layer in layers {
        match &layer.body {
            Body::Logic(l) => {
                let copper = match layer.kind {
                    KIND_TOP => Some(CopperLayer::Top),
                    KIND_BOTTOM => Some(CopperLayer::Bottom),
                    KIND_SIGNAL | KIND_PLANE => {
                        inner += 1;
                        Some(CopperLayer::Inner(inner))
                    }
                    _ => None,
                };
                if let Some(copper) = copper {
                    add_tracks(&mut b, l, nets, copper);
                } else if let Some(side) = silk_side(layer.kind) {
                    add_silk(&mut b, l, side);
                } else if layer.kind == KIND_ROUTE {
                    outline.extend(l.lines.iter().map(|ln| (ln.a, ln.b)));
                    for a in &l.arcs {
                        let pts = arc_sweep(a.center, a.radius, a.start, a.sweep);
                        outline.extend(pts.windows(2).map(|w| (w[0], w[1])));
                    }
                }
            }
            Body::Through(t) if layer.kind == KIND_ROUTE => {
                outline.extend(t.slots.iter().copied());
                for &(c, radius, start, sweep) in &t.arcs {
                    let pts = arc_sweep(c, radius, start, sweep);
                    outline.extend(pts.windows(2).map(|w| (w[0], w[1])));
                }
            }
            Body::Through(t) if layer.kind == KIND_DRILL => {
                for &(net, tool, pos) in &t.holes {
                    if pin_spots.contains(&spot(pos)) {
                        continue;
                    }
                    let drill = (tool as usize)
                        .checked_sub(1)
                        .and_then(|i| t.tools.get(i))
                        .copied()
                        .filter(|d| *d > 0.0);
                    b.add_via(ViaSpec {
                        position: pos,
                        net: net_name(nets, net),
                        drill,
                        radius: drill.map(|d| d / 2.0 + 4.0),
                        ..ViaSpec::default()
                    });
                }
            }
            Body::Through(_) => {}
        }
    }
    for path in crate::bvr::chain_segments(outline) {
        b.add_outline_path(path);
    }
    Ok(b.finish())
}

fn silk_side(kind: u32) -> Option<Side> {
    match kind {
        KIND_SILK_TOP => Some(Side::Top),
        KIND_SILK_BOTTOM => Some(Side::Bottom),
        _ => None,
    }
}

/// Silkscreen lines and arcs, stroked with their D-code's width.
fn add_silk(b: &mut BoardBuilder, l: &LogicLayer, side: Side) {
    let width = |dcode: u32| l.shapes[(dcode - FIRST_DCODE) as usize].w;
    for ln in &l.lines {
        b.add_silk(Silk {
            side,
            part: None,
            width: width(ln.dcode),
            kind: SilkKind::Path(vec![ln.a, ln.b]),
        });
    }
    for a in &l.arcs {
        b.add_silk(Silk {
            side,
            part: None,
            width: width(a.dcode),
            kind: SilkKind::Path(arc_sweep(a.center, a.radius, a.start, a.sweep)),
        });
    }
}

fn add_tracks(b: &mut BoardBuilder, l: &LogicLayer, nets: &[String], copper: CopperLayer) {
    let width = |dcode: u32| {
        l.shapes
            .get((dcode - FIRST_DCODE) as usize)
            .map_or(0.0, |s| s.w.max(0.0))
    };
    for ln in &l.lines {
        let mut t = TrackSpec::new(ln.a, ln.b, width(ln.dcode), copper);
        t.net = net_name(nets, ln.net);
        b.add_track(t);
    }
    for a in &l.arcs {
        let pts = arc_sweep(a.center, a.radius, a.start, a.sweep);
        for w in pts.windows(2) {
            let mut t = TrackSpec::new(w[0], w[1], width(a.dcode), copper);
            t.net = net_name(nets, a.net);
            b.add_track(t);
        }
    }
}

/// Small synthetic TVW files for tests, written from the layout above.
#[cfg(test)]
pub(crate) mod synth {
    use super::decode_char;

    /// Inverse of [`super::decode_string`], for building test files.
    pub fn encode_string(s: &str) -> Vec<u8> {
        s.bytes()
            .enumerate()
            .map(|(i, want)| {
                (0..=255u8)
                    .find(|&c| decode_char(c, i) == want)
                    .expect("every character can be encoded")
            })
            .collect()
    }

    #[derive(Default)]
    pub struct W(pub Vec<u8>);

    impl W {
        pub fn u8(&mut self, v: u8) -> &mut Self {
            self.0.push(v);
            self
        }
        pub fn u32(&mut self, v: u32) -> &mut Self {
            self.0.extend_from_slice(&v.to_le_bytes());
            self
        }
        pub fn i32(&mut self, v: i32) -> &mut Self {
            self.u32(v as u32)
        }
        pub fn f32(&mut self, v: f32) -> &mut Self {
            self.u32(v.to_bits())
        }
        /// Mils to file units.
        pub fn c(&mut self, mils: f64) -> &mut Self {
            self.i32((mils * 100.0).round() as i32)
        }
        pub fn pt(&mut self, x: f64, y: f64) -> &mut Self {
            self.c(x).c(y)
        }
        pub fn s(&mut self, s: &[u8]) -> &mut Self {
            self.u8(s.len() as u8);
            self.0.extend_from_slice(s);
            self
        }
    }

    fn layer_header(w: &mut W, object: u32, name: &str, kind: u32) {
        w.u32(0).u32(object).u32(2).u32(1);
        w.s(name.as_bytes()).s(name.as_bytes()).s(b"D:\\x.cad");
        w.u32(kind).u32(0xff).u32(0xff00);
    }

    fn layer_tail(w: &mut W) {
        w.u32(0).u32(0).u32(7); // no layer items
        w.u32(0).u32(0).u32(4); // test points
        w.u32(0).u32(0).u32(0).u32(0); // two more test point lists
        w.u32(0).u32(0); // test sequence
    }

    /// One copper layer: `pads` as (net, dcode, x, y, hole), `lines` as
    /// (net, dcode, x1, y1, x2, y2). D-codes 10 = round 20 mil,
    /// 11 = rect 30 x 15 mil, 12 = a triangle off to one side of the pin,
    /// 13 = strokes only, above the pin.
    #[allow(clippy::type_complexity)]
    pub fn copper(
        w: &mut W,
        name: &str,
        kind: u32,
        pads: &[(i32, u32, f64, f64, Option<f64>)],
        lines: &[(i32, u32, f64, f64, f64, f64)],
        arcs: &[(i32, u32, f64, f64, f64, f32, f32)],
    ) {
        layer_header(w, 3, name, kind);
        w.u32(14);
        w.u32(1).pt(20.0, 20.0).u32(0).u32(0).u32(0);
        w.u32(1).pt(30.0, 15.0).u32(1).f32(90.0).u32(0);
        w.u32(1)
            .pt(40.0, 40.0)
            .u32(5)
            .u32(0)
            .s(b"POLY")
            .pt(-10.0, -20.0);
        w.pt(30.0, 20.0).u32(2);
        w.u32(2).u32(1).u32(0).u32(0).u32(4);
        w.pt(-10.0, -20.0).pt(30.0, -20.0).pt(10.0, 20.0);
        w.pt(-10.0, -20.0); // closed: the first point again
        w.u32(5)
            .u32(1)
            .u32(0)
            .u32(0)
            .pt(0.0, 0.0)
            .pt(1.0, 1.0)
            .c(1.0);
        w.u32(1)
            .pt(16.0, 10.0)
            .u32(5)
            .u32(0)
            .s(b"STROKE")
            .pt(-8.0, 5.0)
            .pt(8.0, 15.0)
            .u32(1);
        w.u32(5)
            .u32(1)
            .u32(0)
            .u32(0)
            .pt(-7.5, 5.5)
            .pt(7.5, 14.5)
            .c(1.0);
        w.u32(2).u32(0).u32(1); // data order
        w.u32(pads.len() as u32);
        if !pads.is_empty() {
            w.u32(2);
        }
        for (i, &(net, dcode, x, y, hole)) in pads.iter().enumerate() {
            let test_point = (i % 2) as u8;
            w.i32(net).u32(dcode).pt(x, y).u8(1).u8(1).u8(test_point);
            w.u8(0);
            if test_point == 1 {
                w.0.extend_from_slice(&[0; 12]);
            }
            w.pt(x - 1.0, y - 1.0).pt(x + 1.0, y + 1.0);
            w.u8(hole.is_some() as u8).u8(0);
            if let Some(h) = hole {
                w.0.extend_from_slice(&[0; 7]);
                w.pt(h, h).u8(0);
            }
        }
        w.u32(lines.len() as u32);
        if !lines.is_empty() {
            w.u32(0);
        }
        for &(net, dcode, x1, y1, x2, y2) in lines {
            w.i32(net).u32(dcode).pt(x1, y1).pt(x2, y2);
        }
        w.u32(arcs.len() as u32);
        if !arcs.is_empty() {
            w.u32(0);
        }
        for &(net, dcode, x, y, r, start, sweep) in arcs {
            w.i32(net).u32(dcode).pt(x, y).c(r).f32(start).f32(sweep);
        }
        // One copper surface with a cutout.
        w.u32(1)
            .u32(2)
            .i32(0)
            .u32(3)
            .pt(0.0, 0.0)
            .pt(10.0, 0.0)
            .pt(0.0, 10.0);
        w.u32(0)
            .u32(1)
            .u32(0)
            .u32(3)
            .pt(1.0, 1.0)
            .pt(2.0, 1.0)
            .pt(1.0, 2.0);
        w.u32(0);
        // Order 2: four words, then a second lot of lines and arcs.
        w.u32(0).u32(0).u32(0).u32(0);
        w.u32(0).u32(0).u32(0);
        layer_tail(w);
    }

    /// A drill layer with one tool of `size` mil and through holes.
    pub fn drill(w: &mut W, kind: u32, size: f64, holes: &[(i32, f64, f64)]) {
        layer_header(w, 1, "DRILL", kind);
        w.u32(0).u32(0).u32(2);
        w.u8(1).u8(0).c(size).u32(0).u32(0).u32(0).u32(0).u32(0);
        w.u8(0).u8(0).u8(0);
        w.u8(0);
        w.u32(holes.len() as u32 + 1)
            .u32(0)
            .u32(0)
            .u32(0)
            .u32(0)
            .u32(0);
        for &(net, x, y) in holes {
            w.u8(0x08).i32(net).u32(1).pt(x, y);
        }
        w.u8(0x0a).i32(-1).u32(1).pt(0.0, 0.0).pt(5.0, 0.0).u32(0);
    }

    /// An unused drill layer, as some writers leave: two zero words and a
    /// tool count of 0, with no drill list. Real files follow it with a
    /// few more zero words before the next layer.
    pub fn empty_drill(w: &mut W) {
        layer_header(w, 1, "", 0);
        w.u32(0).u32(0).u32(0);
        w.u32(0).u32(0);
    }

    /// A part: (name, bbox, value, layer, pins as (handle, name)).
    pub fn part(w: &mut W, name: &str, layer: u32, value: &str, pins: &[(u32, &str)]) {
        part_in_box(w, name, layer, value, pins, [-10.0, -10.0, 110.0, 10.0]);
    }

    /// The same, with its own box (left, bottom, right, top).
    pub fn part_in_box(
        w: &mut W,
        name: &str,
        layer: u32,
        value: &str,
        pins: &[(u32, &str)],
        [x1, y1, x2, y2]: [f64; 4],
    ) {
        w.s(name.as_bytes()).pt(x1, y1).pt(x2, y2).pt(50.0, 0.0);
        w.i32(0).u32(0).u32(3).u32(0).c(20.0);
        w.u8(1).s(value.as_bytes()).s(b"5%").s(b"5%").s(b"RES");
        w.s(b"SN1").u32(0);
        w.u32(pins.len() as u32).u32(layer).u32(0);
        for (i, &(handle, pin)) in pins.iter().enumerate() {
            w.u32(handle)
                .u32(0)
                .u32(i as u32 + 1)
                .s(pin.as_bytes())
                .u32(0);
        }
    }

    /// Everything before the parts list: a top resistor's and a bottom
    /// connector's pads, tracks, a routed outline, drill holes, nets and a
    /// stand-in for the probe data, with a false start of a parts list.
    pub fn prefix() -> W {
        let mut w = W::default();
        w.s(&encode_string("Tebo-ictview files.")).u32(1);
        w.s(&encode_string("Customer"))
            .s(b"")
            .s(&encode_string("2020-01-02"));
        w.s(b"").s(b"").s(b"G34vS4z");
        w.u32(1).u32(2).u32(3).u32(7);
        // Layer indices: 0 silk, 1 top, 2 inner, 3 bottom, 4 route,
        // 5 an unused drill layer, 6 drill.
        copper(
            &mut w,
            "SILKSCREEN_TOP",
            7,
            &[],
            &[(-1, 10, 10.0, 10.0, 90.0, 10.0)],
            &[],
        );
        copper(
            &mut w,
            "TOP",
            1,
            &[
                (0, 10, 0.0, 0.0, None),
                (1, 11, 100.0, 0.0, None),
                (-1, 12, 300.0, 300.0, None),
                (-1, 13, 400.0, 300.0, None),
            ],
            &[(0, 10, 0.0, 0.0, 0.0, 200.0)],
            &[(1, 10, 100.0, 100.0, 50.0, 0.0, 90.0)],
        );
        copper(&mut w, "IN1", 3, &[], &[(1, 10, 0.0, 0.0, 50.0, 50.0)], &[]);
        copper(
            &mut w,
            "BOTTOM",
            2,
            &[(2, 10, 0.0, 500.0, Some(30.0)), (0, 10, 100.0, 500.0, None)],
            &[],
            &[],
        );
        copper(
            &mut w,
            "ROUL",
            12,
            &[],
            &[
                (-1, 10, -50.0, -50.0, 600.0, -50.0),
                (-1, 10, 600.0, -50.0, 600.0, 600.0),
                (-1, 10, 600.0, 600.0, -50.0, 600.0),
                (-1, 10, -50.0, 600.0, -50.0, -50.0),
            ],
            &[],
        );
        empty_drill(&mut w);
        drill(&mut w, 11, 12.0, &[(2, 0.0, 500.0), (0, 250.0, 250.0)]);
        w.u32(0).u32(0).u32(0).u32(0);
        w.u32(3).u32(3).s(b"GND").s(b"+3V3").s(b"PWR_EN");
        // Probe and fixture data stand-in, with a fake parts count.
        w.u32(0).u32(0).u32(4).s(b"ProbeDB#").u32(11811);
        w.u32(2).u32(0).s(b"R9").u32(77);
        w.0.extend_from_slice(&[0xee; 37]);
        w
    }

    /// The test board: R1 on the top layer (given by index 1), J1 on the
    /// bottom (layer 2 is an inner layer, so kind 2 = bottom applies).
    pub fn sample() -> Vec<u8> {
        let mut w = prefix();
        w.u32(2).u32(0);
        part(&mut w, "R1", 1, "10K", &[(0, "1"), (8, "2")]);
        part(&mut w, "J1", 2, "", &[(0, "1"), (8, "2")]);
        decals(&mut w);
        w.0
    }

    pub fn decals(w: &mut W) {
        w.u32(3).u32(0);
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    #[test]
    fn decodes_known_strings() {
        assert_eq!(decode_string(b"G34vS4z"), "LianBao");
        assert_eq!(
            decode_string(&encode_string("Tebo-ictview files.")),
            "Tebo-ictview files."
        );
    }

    fn board() -> Board {
        parse(&sample()).unwrap()
    }

    #[test]
    fn sniffs() {
        assert!(is_tvw(&sample()));
        assert!(!is_tvw(b"BRDOUT: 1 2 3"));
        assert!(!is_tvw(b""));
        assert_eq!(crate::detect(&sample()), Some(Format::Tvw));
    }

    #[test]
    fn reads_parts_pins_and_nets() {
        let b = board();
        assert_eq!(b.parts.len(), 2);
        let r1 = &b.parts[0];
        assert_eq!(r1.name, "R1");
        assert_eq!(r1.side, Side::Top);
        assert_eq!(r1.value.as_deref(), Some("10K"));
        let pins: Vec<_> = r1.pins.iter().map(|&p| &b.pins[p.index()]).collect();
        assert_eq!(pins[0].number, "1");
        assert_eq!(pins[0].position, Point::new(0.0, 0.0));
        assert_eq!(pins[1].position, Point::new(100.0, 0.0));
        let net = |p: &freebv_core::Pin| p.net.map(|n| b.nets[n.index()].name.clone());
        assert_eq!(net(pins[0]).as_deref(), Some("GND"));
        assert_eq!(net(pins[1]).as_deref(), Some("+3V3"));
        assert!(matches!(pins[0].shape, Some(PadShape::Circle { radius }) if radius == 10.0));
        assert!(matches!(
            pins[1].shape,
            Some(PadShape::Rect { width, height, rotation })
                if width == 30.0 && height == 15.0 && rotation == 90.0
        ));

        let j1 = &b.parts[1];
        assert_eq!(j1.side, Side::Bottom);
        assert_eq!(j1.mount, Mount::ThroughHole);
        let p = &b.pins[j1.pins[0].index()];
        assert_eq!(p.position, Point::new(0.0, 500.0));
        assert_eq!(p.drill, Some(30.0));
        assert_eq!(net(p).as_deref(), Some("PWR_EN"));
        // Only the drilled pin reaches the other side of the board.
        assert_eq!(p.side, Side::Both);
        assert_eq!(b.pins[j1.pins[1].index()].side, Side::Bottom);
    }

    #[test]
    fn polygon_pads_keep_their_shape_and_place() {
        let mut w = prefix();
        w.u32(1).u32(0);
        part(&mut w, "U1", 1, "", &[(16, "1"), (24, "2")]);
        decals(&mut w);
        let b = parse(&w.0).unwrap();
        let polygon = |pts: &[(f64, f64)]| {
            Some(PadShape::Polygon(
                pts.iter().map(|&(x, y)| Point::new(x, y)).collect(),
            ))
        };
        assert_eq!(b.pins[0].position, Point::new(300.0, 300.0));
        assert_eq!(
            b.pins[0].shape,
            polygon(&[(-10.0, -20.0), (30.0, -20.0), (10.0, 20.0)])
        );
        // Strokes alone have no area: their bounding box is used.
        assert_eq!(
            b.pins[1].shape,
            polygon(&[(-8.0, 5.0), (8.0, 5.0), (8.0, 15.0), (-8.0, 15.0)])
        );
    }

    #[test]
    fn reads_tracks_outline_and_vias() {
        let b = board();
        assert!(!b.outline_is_generated);
        assert_eq!(b.outline.len(), 1);
        assert!(b.tracks.iter().any(|t| t.layer == CopperLayer::Top
            && t.end == Point::new(0.0, 200.0)
            && t.width == 20.0));
        assert!(b.tracks.iter().any(|t| t.layer == CopperLayer::Inner(1)));
        // The arc is cut into several pieces.
        assert!(b.tracks.len() > 3);
        // One hole is under J1's pin; the other is a via.
        assert_eq!(b.vias.len(), 1);
        assert_eq!(b.vias[0].position, Point::new(250.0, 250.0));
        assert_eq!(b.vias[0].drill, Some(12.0));
        assert_eq!(b.validate(), Ok(()));
    }

    #[test]
    fn reads_silkscreen_and_skips_unused_drill_layers() {
        let b = board();
        assert_eq!(b.silkscreen.len(), 1);
        let silk = &b.silkscreen[0];
        assert_eq!(silk.side, Side::Top);
        assert_eq!(silk.width, 20.0);
        assert_eq!(
            silk.kind,
            SilkKind::Path(vec![Point::new(10.0, 10.0), Point::new(90.0, 10.0)])
        );
    }

    /// Left, bottom, right and top of each part's outline.
    fn outlines(file: &[u8]) -> Vec<[f64; 4]> {
        let b = parse(file).unwrap();
        b.parts
            .iter()
            .map(|p| [p.outline[0], p.outline[2]])
            .map(|[lo, hi]| [lo.x, lo.y, hi.x, hi.y])
            .collect()
    }

    /// R1 and R2 share pads at (0, 0), 20 mil round, and (100, 0),
    /// 15 mil wide once turned: together (-10, -15) to (107.5, 15).
    fn two_resistors(box1: [f64; 4], box2: [f64; 4]) -> Vec<u8> {
        let mut w = prefix();
        w.u32(2).u32(0);
        let pins = [(0, "1"), (8, "2")];
        part_in_box(&mut w, "R1", 1, "10K", &pins, box1);
        part_in_box(&mut w, "R2", 1, "10K", &pins, box2);
        decals(&mut w);
        w.0
    }

    #[test]
    fn part_boxes_measured_from_pin_1_are_moved_onto_the_pads() {
        // The boxes start at pin 1 but were placed at the parts' middle.
        let shifted = [40.0, -15.0, 157.5, 15.0];
        let right = [-10.0, -15.0, 107.5, 15.0];
        assert_eq!(outlines(&two_resistors(shifted, shifted)), [right, right]);
    }

    #[test]
    fn part_boxes_that_hold_their_pins_stay_put() {
        // Off-centre on purpose: a body may reach past its pads on one side.
        let body = [-10.0, -15.0, 107.5, 80.0];
        assert_eq!(outlines(&two_resistors(body, body)), [body, body]);
        // One odd part does not condemn the file's other boxes.
        let odd = [40.0, -15.0, 157.5, 15.0];
        assert_eq!(outlines(&two_resistors(body, odd)), [body, odd]);
    }

    #[test]
    fn missing_pad_is_an_error() {
        let mut w = prefix();
        w.u32(1).u32(0);
        part(&mut w, "R1", 1, "10K", &[(800, "1")]);
        decals(&mut w);
        let err = parse(&w.0).unwrap_err().to_string();
        assert!(err.contains("missing pad"), "{err}");
    }

    #[test]
    fn damaged_files_fail_cleanly() {
        let file = sample();
        for cut in (0..file.len()).step_by(3) {
            let _ = parse(&file[..cut]);
            let mut bad = file.clone();
            bad[cut] ^= 0x5a;
            let _ = parse(&bad);
        }
        let err = parse(&file[..200]).unwrap_err().to_string();
        assert!(err.contains("Teboview"), "{err}");
    }
}
