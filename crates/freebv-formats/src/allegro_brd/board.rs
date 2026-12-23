//! Turns Allegro blocks into a board.

use std::collections::{HashMap, HashSet};

use freebv_core::{
    Board, BoardBuilder, CopperLayer, Mount, PadShape, PartId, PartSpec, PinSpec, Point, PourSpec,
    Rect, Side, Silk, SilkKind, SilkText, TrackSpec, ViaSpec,
};

use super::file::{read_padstack, Block, File, Head, List, PadFigure, Padstack};
use crate::geom::{arc_from, segments};
use crate::Error;

// Layers are a class and a subclass.
const BOARD_GEOMETRY: u8 = 0x01;
const COMPONENT_VALUE: u8 = 0x02;
const ETCH: u8 = 0x06;
const PACKAGE_GEOMETRY: u8 = 0x09;
const REF_DES: u8 = 0x0d;
/// The board outline, before and since 17.2.
const OUTLINE: u8 = 0xea;
const DESIGN_OUTLINE: u8 = 0xfd;

/// Number of the property that holds a component's value.
const VALUE: u16 = 2;

/// Side of a silkscreen layer.
fn silk_side(class: u8, subclass: u8) -> Option<Side> {
    match (class, subclass) {
        (BOARD_GEOMETRY, 0xf1) | (PACKAGE_GEOMETRY, 0xf7) => Some(Side::Top),
        (BOARD_GEOMETRY, 0xf0) | (PACKAGE_GEOMETRY, 0xf6) => Some(Side::Bottom),
        (COMPONENT_VALUE | REF_DES, 0xfb) => Some(Side::Top),
        (COMPONENT_VALUE | REF_DES, 0xfa) => Some(Side::Bottom),
        _ => None,
    }
}

/// A placed part.
struct Placed {
    at: Point,
    rotation: f64,
    bottom: bool,
    /// Its component (`0x07`), first pad, artwork and texts.
    component: u32,
    pad: u32,
    graphic: u32,
    text: u32,
    /// Its own key, which ends its lists.
    key: u32,
}

/// One pad of a placed part.
struct Pad {
    number: String,
    name: Option<String>,
    at: Point,
    rotation: f64,
    stack: u32,
    net: Option<String>,
}

/// A text with its place on the board.
struct Text {
    layer: (u8, u8),
    text: SilkText,
}

struct Reader<'a> {
    file: &'a File<'a>,
    /// Number of copper layers.
    copper: usize,
    stacks: HashMap<u32, Option<Padstack>>,
    nets: HashMap<u32, String>,
    /// Values by component (`0x07`).
    values: HashMap<u32, String>,
    b: BoardBuilder,
    outline: Edges,
    design_outline: Edges,
}

/// The board edge as drawn on one layer.
#[derive(Default)]
struct Edges {
    /// Edge of a filled shape or rectangle.
    shapes: Vec<Vec<Point>>,
    /// Loose lines and arcs.
    lines: Vec<(Point, Point)>,
}

impl Edges {
    fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.lines.is_empty()
    }

    /// Outline paths. Boards often have the edge twice, as a shape and as
    /// lines that need not agree to the last digit. The shape wins, and the
    /// lines only add what lies within it: slots and cutouts.
    fn paths(self) -> Vec<Vec<Point>> {
        let lines = crate::bvr::chain_segments(self.lines);
        let around = Rect::from_points(self.shapes.iter().flatten().copied());
        let Some(around) = around else { return lines };
        let inner = lines.into_iter().filter(|path| {
            let closed = path.len() > 3 && path[0].distance(path[path.len() - 1]) < 0.1;
            closed
                && Rect::from_points(path.iter().copied()).is_some_and(|r| {
                    let (own, all) = (r.max - r.min, around.max - around.min);
                    own.x < 0.9 * all.x || own.y < 0.9 * all.y
                })
        });
        self.shapes.into_iter().chain(inner).collect()
    }
}

pub fn build(file: &File) -> Result<Board, Error> {
    let mut r = Reader {
        file,
        copper: file.subclasses(ETCH),
        stacks: HashMap::new(),
        nets: HashMap::new(),
        values: HashMap::new(),
        b: BoardBuilder::new(),
        outline: Edges::default(),
        design_outline: Edges::default(),
    };
    r.read_nets()?;
    r.read_values()?;
    r.read_parts()?;
    r.read_copper()?;
    for head in [Head::Areas, Head::Shapes, Head::Graphics] {
        r.read_artwork(file.list(head), None)?;
    }
    for t in file.follow(file.list(Head::Texts))? {
        if let Some(t) = r.text(&t) {
            r.add_text(t, None);
        }
    }
    let edges = if r.outline.is_empty() {
        r.design_outline
    } else {
        r.outline
    };
    for path in edges.paths() {
        r.b.add_outline_path(path);
    }
    Ok(r.b.finish())
}

impl Reader<'_> {
    fn point(&self, at: [f64; 2]) -> Point {
        Point::new(at[0] * self.file.scale, at[1] * self.file.scale)
    }

    fn read_nets(&mut self) -> Result<(), Error> {
        for net in self.file.follow(self.file.list(Head::Nets))? {
            if net.kind != 0x1b {
                continue;
            }
            let mut w = net.words;
            if let (Some(key), Some(())) = (w.word(), w.skip(1)) {
                if let Some(name) = w.word().and_then(|n| self.file.string(n)) {
                    self.nets.insert(key, name);
                }
            }
        }
        Ok(())
    }

    /// Name of the net an assignment block (`0x04`) belongs to.
    fn assigned_net(&self, key: u32) -> Option<String> {
        let mut w = self.file.block_of(0x04, key)?.words;
        w.skip(2)?;
        self.nets.get(&w.word()?).cloned()
    }

    /// Values that are set for a kind of component (`0x06`).
    fn read_values(&mut self) -> Result<(), Error> {
        let file = self.file;
        for kind in file.follow(file.list(Head::Components))? {
            if kind.kind != 0x06 {
                continue;
            }
            let Some((end, first, property)) = (|| {
                let mut w = kind.words;
                let key = w.word()?;
                w.skip(3)?;
                let first = w.word()?;
                w.skip(2)?;
                Some((key, first, w.word()?))
            })() else {
                continue;
            };
            let properties = file.follow(List {
                first: property,
                end,
            })?;
            let value = (properties.iter())
                .filter_map(|p| file.property(p))
                .find(|(code, _)| *code == VALUE);
            let Some((_, value)) = value else { continue };
            for component in file.follow(List { first, end })? {
                if let (0x07, Some(key)) = (component.kind, component.words.clone().word()) {
                    self.values.insert(key, value.clone());
                }
            }
        }
        Ok(())
    }

    fn read_parts(&mut self) -> Result<(), Error> {
        let file = self.file;
        for def in file.follow(file.list(Head::Footprints))? {
            if def.kind != 0x2b {
                continue;
            }
            let Some((package, list)) = (|| {
                let mut w = def.words;
                let key = w.word()?;
                let name = w.word()?;
                w.skip(6)?;
                let first = w.word()?;
                Some((file.string(name), List { first, end: key }))
            })() else {
                continue;
            };
            for block in file.follow(list)? {
                if let Some(placed) = self.placed(&block) {
                    self.read_part(&placed, package.clone())?;
                }
            }
        }
        Ok(())
    }

    fn placed(&self, block: &Block) -> Option<Placed> {
        if block.kind != 0x2d {
            return None;
        }
        let mut w = block.words.clone();
        let key = w.word()?;
        w.skip(1)?;
        w.skip_from(172, 1)?;
        let mut component = if w.ver < 172 { w.word()? } else { 0 };
        w.skip(1)?;
        w.skip_from(172, 1)?;
        w.skip(1)?;
        let rotation = w.int()? / 1000.0;
        let at = self.point([w.int()?, w.int()?]);
        if w.ver >= 172 {
            component = w.word()?;
        }
        Some(Placed {
            at,
            rotation: rotation.rem_euclid(360.0),
            bottom: block.head[1] != 0,
            component,
            graphic: w.word()?,
            pad: w.word()?,
            text: w.word()?,
            key,
        })
    }

    /// Reference designator from the component block.
    fn refdes(&self, component: u32) -> Option<String> {
        let mut w = self.file.block_of(0x07, component)?.words;
        w.skip(2)?;
        w.skip_from(172, 3)?;
        w.skip(1)?;
        w.skip_until(172, 1)?;
        self.file.string(w.word()?)
    }

    fn read_part(&mut self, placed: &Placed, package: Option<String>) -> Result<(), Error> {
        let file = self.file;
        let end = placed.key;
        let pads: Vec<Pad> = file
            .follow_by(
                List {
                    first: placed.pad,
                    end,
                },
                next_pad,
            )?
            .iter()
            .filter_map(|b| self.pad(b, placed))
            .collect();
        let texts: Vec<Text> = file
            .follow(List {
                first: placed.text,
                end,
            })?
            .iter()
            .filter_map(|t| self.text(t))
            .collect();

        // Mechanical symbols and drawings have no component.
        let mut part = None;
        if let Some(name) = self.refdes(placed.component) {
            // Boards without the property may still show values as text.
            let value = self.values.get(&placed.component).cloned().or_else(|| {
                (texts.iter())
                    .filter(|t| t.layer.0 == COMPONENT_VALUE)
                    .map(|t| t.text.text.clone())
                    .find(|t| !is_placeholder(t))
            });
            part = self.add_part(placed, name, value, package, pads);
        }
        for t in texts {
            self.add_text(t, part);
        }
        self.read_artwork(
            List {
                first: placed.graphic,
                end,
            },
            part,
        )
    }

    fn add_part(
        &mut self,
        placed: &Placed,
        name: String,
        value: Option<String>,
        package: Option<String>,
        pads: Vec<Pad>,
    ) -> Option<PartId> {
        let mut pins = Vec::new();
        for pad in pads {
            let Some(stack) = self.stack(pad.stack) else {
                continue;
            };
            // Copper on the part's own side, and on the other one.
            let has = |f: Option<&PadFigure>| f.is_some_and(|f| f.kind != 0);
            let (near, far) = match stack.pads.as_slice() {
                [] => (false, false),
                [one] => (has(Some(one)), false),
                all => (has(all.first()), has(all.last())),
            };
            let hole = if stack.pads.len() > 1 {
                stack.hole.map(|h| h * self.file.scale)
            } else {
                [0.0; 2]
            };
            let drilled = hole[0] > 0.0;
            // A bare hole is not a pin.
            if drilled && !stack.plated && !near && !far {
                continue;
            }
            let through = (near && far) || (drilled && stack.plated);
            let own = if placed.bottom {
                Side::Bottom
            } else {
                Side::Top
            };
            let side = match (through, near || !far) {
                (true, _) => Side::Both,
                (false, true) => own,
                (false, false) => own.flipped(),
            };
            let figure = (stack.pads.iter()).find(|f| f.kind != 0).copied();
            pins.push(PinSpec {
                number: pad.number,
                name: pad.name,
                position: pad.at,
                side: Some(side),
                net: pad.net,
                shape: figure.and_then(|f| self.shape(&f, pad.rotation, placed.bottom)),
                drill: drilled.then(|| hole[0].min(hole[1])),
                ..Default::default()
            });
        }
        if pins.is_empty() {
            return None;
        }
        let through = pins.iter().any(|p| p.side == Some(Side::Both));
        let part = self.b.add_part(PartSpec {
            name,
            side: if placed.bottom {
                Side::Bottom
            } else {
                Side::Top
            },
            mount: if through {
                Mount::ThroughHole
            } else {
                Mount::Smd
            },
            origin: Some(placed.at),
            rotation: Some(placed.rotation),
            value,
            package,
            outline: Vec::new(),
        });
        for pin in pins {
            self.b.add_pin(part, pin);
        }
        Some(part)
    }

    /// A placed pad (`0x32`) and its definition (`0x0d`).
    fn pad(&self, block: &Block, placed: &Placed) -> Option<Pad> {
        if block.kind != 0x32 {
            return None;
        }
        let mut w = block.words.clone();
        w.skip(2)?;
        let net = w.word()?;
        w.skip(1)?;
        w.skip_from(172, 1)?;
        w.skip(3)?;
        let definition = w.word()?;
        w.skip(2)?;
        let pin = w.word()?;

        let mut w = self.file.block_of(0x0d, definition)?.words;
        w.skip(1)?;
        // Mounting tabs of connectors have no number; "MP" is the usual name
        // for them, and keeps them from passing for pins 1, 2, ...
        let number = (self.file.string(w.word()?)).unwrap_or_else(|| "MP".to_owned());
        w.skip(1)?;
        w.skip_from(174, 1)?;
        let mut at = self.point([w.int()?, w.int()?]);
        let stack = w.word()?;
        w.skip(1)?;
        w.skip_from(172, 1)?;
        w.skip(1)?;
        let mut rotation = w.int()? / 1000.0;
        // Bottom parts are mirrored left to right, then turned.
        if placed.bottom {
            at.x = -at.x;
            rotation = -rotation;
        }
        let name = self.pin_name(pin).filter(|n| *n != number);
        Some(Pad {
            number,
            name,
            at: placed.at + at.rotated(placed.rotation),
            rotation: (rotation + placed.rotation).rem_euclid(360.0),
            stack,
            net: self.assigned_net(net),
        })
    }

    /// The logical name of a pin, from its number block (`0x08`).
    fn pin_name(&self, key: u32) -> Option<String> {
        let mut w = self.file.block_of(0x08, key)?.words;
        w.skip(1)?;
        w.skip_from(172, 1)?;
        w.skip_until(172, 1)?;
        w.skip(1)?;
        w.skip_from(172, 1)?;
        let mut w = self.file.block_of(0x11, w.word()?)?.words;
        w.skip(1)?;
        self.file.string(w.word()?)
    }

    fn stack(&mut self, key: u32) -> Option<Padstack> {
        let file = self.file;
        self.stacks
            .entry(key)
            .or_insert_with(|| {
                let mut b = file.block_of(0x1c, key)?;
                read_padstack(usize::from(b.head[1]), &mut b.words)
            })
            .clone()
    }

    fn shape(&self, f: &PadFigure, rotation: f64, mirrored: bool) -> Option<PadShape> {
        let Point {
            x: width,
            y: height,
        } = self.point(f.size);
        let mut offset = self.point(f.offset);
        if mirrored {
            offset.x = -offset.x;
        }
        if f.kind == 0x16 {
            let mut points = self.polygon(f.shape)?;
            for p in &mut points {
                if mirrored {
                    p.x = -p.x;
                }
                *p = (*p + offset).rotated(rotation);
            }
            return Some(PadShape::Polygon(points));
        }
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let rect = PadShape::Rect {
            width,
            height,
            rotation,
        };
        let oval = PadShape::Oval {
            width,
            height,
            rotation,
        };
        let shape = match f.kind {
            0x02 => PadShape::Circle {
                radius: width / 2.0,
            },
            0x03 => PadShape::Octagon {
                width,
                height,
                rotation,
            },
            0x05 | 0x06 | 0x1c => rect,
            0x0b | 0x0c => oval,
            // A rounded rectangle, or an oval when nothing straight is left.
            0x1b if f.corner.unwrap_or(0.0) * 2.0 >= f.size[0].min(f.size[1]) => oval,
            0x1b => rect,
            _ => return None,
        };
        if offset.length() < 1e-3 {
            return Some(shape);
        }
        Some(PadShape::Polygon(shape.outline(offset.rotated(rotation))))
    }

    /// Outline of a drawn shape (`0x28`).
    fn polygon(&self, key: u32) -> Option<Vec<Point>> {
        self.closed(shape_lines(&self.file.block_of(0x28, key)?)?)
    }

    /// The closed path that a list of lines and arcs goes along.
    fn closed(&self, list: List) -> Option<Vec<Point>> {
        let mut points: Vec<Point> = Vec::new();
        for (path, _) in self.lines(list).ok()? {
            points.extend(path);
        }
        points.dedup_by(|a, b| a.distance(*b) < 1e-3);
        if points.len() > 1 && points[0].distance(points[points.len() - 1]) < 1e-3 {
            points.pop();
        }
        (points.len() >= 3).then_some(points)
    }

    /// Lines and arcs of a list, each with its width.
    fn lines(&self, list: List) -> Result<Vec<(Vec<Point>, f64)>, Error> {
        let blocks = self.file.follow(list)?;
        Ok(blocks.iter().filter_map(|b| self.line(b)).collect())
    }

    fn line(&self, block: &Block) -> Option<(Vec<Point>, f64)> {
        let mut w = block.words.clone();
        w.skip(4)?;
        w.skip_from(172, 1)?;
        let width = w.int()?.max(0.0) * self.file.scale;
        let a = self.point([w.int()?, w.int()?]);
        let b = self.point([w.int()?, w.int()?]);
        match block.kind {
            0x15..=0x17 => Some((vec![a, b], width)),
            0x01 => {
                let center = self.point([w.float()?, w.float()?]);
                let turn = |p: Point| (p.y - center.y).atan2(p.x - center.x).to_degrees();
                let mut sweep = (turn(b) - turn(a)).rem_euclid(360.0);
                if a.distance(b) < 1e-6 {
                    sweep = 360.0;
                } else if block.head[2] & 0x40 != 0 {
                    sweep -= 360.0;
                }
                let mut path = arc_from(center, a, sweep);
                *path.last_mut()? = b;
                Some((path, width))
            }
            _ => None,
        }
    }

    /// Tracks and vias.
    fn read_copper(&mut self) -> Result<(), Error> {
        let file = self.file;
        let mut assignments = file.follow(file.list(Head::LooseCopper))?;
        for net in file.follow(file.list(Head::Nets))? {
            if net.kind != 0x1b {
                continue;
            }
            let list = (|| {
                let mut w = net.words;
                let end = w.word()?;
                w.skip(3)?;
                w.skip_from(172, 1)?;
                w.skip(1)?;
                let first = w.word()?;
                Some(List { first, end })
            })();
            assignments.extend(file.follow(list.unwrap_or_default())?);
        }
        for assignment in assignments {
            if assignment.kind != 0x04 {
                continue;
            }
            let Some((key, net, first)) = (|| {
                let mut w = assignment.words;
                let key = w.word()?;
                w.skip(1)?;
                Some((key, w.word()?, w.word()?))
            })() else {
                continue;
            };
            let net = self.nets.get(&net).cloned();
            for item in file.follow(List { first, end: key })? {
                match item.kind {
                    0x05 => self.read_track(&item, net.as_deref())?,
                    0x33 => self.read_via(&item, net.as_deref()),
                    0x28 => self.read_pour(&item, net.as_deref()),
                    // Pads are read with their part.
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn read_track(&mut self, block: &Block, net: Option<&str>) -> Result<(), Error> {
        let Some(layer) = self.etch(block) else {
            return Ok(());
        };
        let list = (|| {
            let mut w = block.words.clone();
            let end = w.word()?;
            w.skip(10)?;
            w.skip_from(172, 2)?;
            let first = w.word()?;
            Some(List { first, end })
        })();
        for (path, width) in self.lines(list.unwrap_or_default())? {
            for (a, b) in segments(&path) {
                let mut t = TrackSpec::new(a, b, width, layer);
                t.net = net.map(str::to_owned);
                self.b.add_track(t);
            }
        }
        Ok(())
    }

    /// Copper layer of a track or shape.
    fn etch(&self, block: &Block) -> Option<CopperLayer> {
        let layer = usize::from(block.head[2]);
        (block.head[1] == ETCH && layer < self.copper).then(|| self.layer(layer))
    }

    /// Copper layer by its place from the top.
    fn layer(&self, index: usize) -> CopperLayer {
        match index {
            0 => CopperLayer::Top,
            n if n + 1 >= self.copper => CopperLayer::Bottom,
            n => CopperLayer::Inner(n as u16),
        }
    }

    fn read_pour(&mut self, block: &Block, net: Option<&str>) {
        let (Some(layer), Some(outline)) = (
            self.etch(block),
            shape_lines(block).and_then(|l| self.closed(l)),
        ) else {
            return;
        };
        self.b.add_pour(PourSpec {
            outline,
            holes: self.holes(block),
            layer,
            net: net.map(str::to_owned),
        });
    }

    /// The openings (`0x34`) in a filled shape.
    fn holes(&self, shape: &Block) -> Vec<Vec<Point>> {
        let mut next = shape_hole(shape);
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        while let Some(key) = next.filter(|k| *k != 0 && seen.insert(*k)) {
            let Some(hole) = self.file.block_of(0x34, key) else {
                break;
            };
            next = (|| {
                let mut w = hole.words;
                let end = w.word()?;
                let next = w.word()?;
                w.skip(1)?;
                w.skip_from(172, 1)?;
                w.skip(1)?;
                let first = w.word()?;
                out.extend(self.closed(List { first, end }));
                Some(next)
            })();
        }
        out
    }

    fn read_via(&mut self, block: &Block, net: Option<&str>) {
        let place = (|| {
            let mut w = block.words.clone();
            w.skip(5)?;
            w.skip_from(172, 2)?;
            let at = [w.int()?, w.int()?];
            w.skip(1)?;
            Some((self.point(at), w.word()?))
        })();
        let Some((at, stack_key)) = place else { return };
        let first = self.file.block_of(0x1c, stack_key).map(|b| b.head[2]);
        let (Some(first), Some(stack)) = (first.map(usize::from), self.stack(stack_key)) else {
            return;
        };
        let count = stack.pads.len();
        let through = count < 2 || count >= self.copper;
        let layers = (!through).then(|| (self.layer(first), self.layer(first + count - 1)));
        let scale = self.file.scale;
        let width = (stack.pads.iter()).find(|f| f.kind != 0).map(|f| f.size[0]);
        self.b.add_via(ViaSpec {
            position: at,
            side: None,
            layers,
            net: net.map(str::to_owned),
            radius: width.filter(|w| *w > 0.0).map(|w| w * scale / 2.0),
            drill: Some(stack.hole[0] * scale).filter(|d| *d > 0.0),
        });
    }

    /// Outline and silkscreen drawings.
    fn read_artwork(&mut self, list: List, part: Option<PartId>) -> Result<(), Error> {
        for block in self.file.follow(list)? {
            let (class, subclass) = (block.head[1], block.head[2]);
            let silk = silk_side(class, subclass);
            let edge = class == BOARD_GEOMETRY && matches!(subclass, OUTLINE | DESIGN_OUTLINE);
            if silk.is_none() && !edge {
                continue;
            }
            let paths = match block.kind {
                0x14 => match graphic_lines(&block) {
                    Some(list) => self.lines(list)?,
                    None => continue,
                },
                0x28 => match shape_lines(&block) {
                    Some(list) => self.lines(list)?,
                    None => continue,
                },
                0x0e | 0x24 => self.rectangle(&block).into_iter().collect(),
                _ => continue,
            };
            if let Some(side) = silk {
                for (path, width) in paths {
                    self.b.add_silk(Silk {
                        side,
                        part,
                        width,
                        kind: SilkKind::Path(path),
                    });
                }
                continue;
            }
            let edges = if subclass == OUTLINE {
                &mut self.outline
            } else {
                &mut self.design_outline
            };
            let pieces = paths.iter().flat_map(|(path, _)| segments(path));
            if block.kind == 0x14 {
                edges.lines.extend(pieces);
            } else {
                (edges.shapes).extend(crate::bvr::chain_segments(pieces.collect()));
            }
        }
        Ok(())
    }

    fn rectangle(&self, block: &Block) -> Option<(Vec<Point>, f64)> {
        let mut w = block.words.clone();
        if block.kind == 0x0e {
            w.skip(6)?;
            w.skip_from(172, 2)?;
        } else {
            w.skip(4)?;
            w.skip_from(172, 1)?;
        }
        let a = self.point([w.int()?, w.int()?]);
        let c = self.point([w.int()?, w.int()?]);
        w.skip(3)?;
        let rotation = w.int()? / 1000.0;
        let center = Point::new((a.x + c.x) / 2.0, (a.y + c.y) / 2.0);
        let path = [(a.x, a.y), (c.x, a.y), (c.x, c.y), (a.x, c.y), (a.x, a.y)]
            .map(|(x, y)| center + (Point::new(x, y) - center).rotated(rotation));
        Some((path.to_vec(), 0.0))
    }

    /// A text (`0x30`) and its string (`0x31`).
    fn text(&self, block: &Block) -> Option<Text> {
        if block.kind != 0x30 {
            return None;
        }
        let old = self.file.ver < 172;
        let mut w = block.words.clone();
        w.skip(2)?;
        w.skip_from(172, 2)?;
        let mut font = [0; 4];
        if !old {
            font = w.quarters()?;
        }
        w.skip_from(172, 1)?;
        w.skip_from(174, 1)?;
        let string = w.word()?;
        w.skip(1)?;
        if old {
            font = w.quarters()?;
        }
        w.skip_from(172, 1)?;
        let at = self.point([w.int()?, w.int()?]);
        w.skip(1)?;
        let rotation = w.int()? / 1000.0;

        let mut s = self.file.block_of(0x31, string)?.words;
        let text = s.string()?;
        let [number, _, align, reversed] = font;
        let mirrored = reversed & 1 != 0;
        let [height, width] = self.file.font(number)?.map(|v| v * self.file.scale);
        // Texts sit on their baseline; the viewer wants their middle.
        let length = text.chars().count() as f64 * width;
        let mut shift = match align {
            0 => length / 2.0,
            1 => -length / 2.0,
            _ => 0.0,
        };
        if mirrored {
            shift = -shift;
        }
        Some(Text {
            layer: (block.head[1], block.head[2]),
            text: SilkText {
                text,
                position: at + Point::new(shift, height / 2.0).rotated(rotation),
                height,
                rotation: rotation.rem_euclid(360.0),
                mirrored,
            },
        })
    }

    fn add_text(&mut self, t: Text, part: Option<PartId>) {
        if let Some(side) = silk_side(t.layer.0, t.layer.1) {
            self.b.add_silk(Silk {
                side,
                part,
                width: 0.0,
                kind: SilkKind::Text(t.text),
            });
        }
    }
}

/// Texts that symbols carry until a component fills them in.
fn is_placeholder(text: &str) -> bool {
    text.contains('*')
        || ["VAL", "VALUE"]
            .iter()
            .any(|t| text.eq_ignore_ascii_case(t))
}

/// Key of the next pad of the same part.
fn next_pad(block: &Block) -> Option<u32> {
    let mut w = block.words.clone();
    w.skip(4)?;
    w.skip_from(172, 1)?;
    w.word()
}

/// The lines of a drawing (`0x14`).
fn graphic_lines(block: &Block) -> Option<List> {
    let mut w = block.words.clone();
    let end = w.word()?;
    w.skip(3)?;
    w.skip_from(172, 1)?;
    let first = w.word()?;
    Some(List { first, end })
}

/// The edge of a filled shape (`0x28`).
fn shape_lines(block: &Block) -> Option<List> {
    let mut w = block.words.clone();
    let end = w.word()?;
    w.skip(6)?;
    w.skip_from(172, 2)?;
    let first = w.word()?;
    Some(List { first, end })
}

/// Key of the first opening (`0x34`) in a filled shape (`0x28`).
fn shape_hole(block: &Block) -> Option<u32> {
    let mut w = block.words.clone();
    w.skip(6)?;
    w.skip_from(172, 2)?;
    w.word()
}
