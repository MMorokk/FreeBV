//! Incremental construction of a [`Board`].

use std::collections::HashMap;

use crate::copper::closed_path;
use crate::{
    Board, CopperLayer, Mount, Nail, Net, NetId, PadShape, Part, PartId, Path, Pin, PinId, Point,
    Rect, Side, Silk, Via,
};

/// Margin around the pins used for a generated outline, in mils.
const GENERATED_OUTLINE_MARGIN: f64 = 20.0;

/// Everything about a part except its pins.
#[derive(Debug, Clone, Default)]
pub struct PartSpec {
    pub name: String,
    pub side: Side,
    pub mount: Mount,
    pub origin: Option<Point>,
    pub rotation: Option<f64>,
    pub value: Option<String>,
    pub package: Option<String>,
    pub outline: Vec<Point>,
}

impl PartSpec {
    pub fn new(name: impl Into<String>, side: Side) -> Self {
        PartSpec {
            name: name.into(),
            side,
            ..Default::default()
        }
    }
}

/// Everything about a pin except its owning part.
#[derive(Debug, Clone, Default)]
pub struct PinSpec {
    /// Pin number. Leave empty to number pins 1, 2, 3, ... within the part.
    pub number: String,
    pub name: Option<String>,
    pub position: Point,
    /// Defaults to the part's side (or `Both` for through-hole parts).
    pub side: Option<Side>,
    /// Net name. `None`, empty and well-known "no connection" names leave
    /// the pin unconnected.
    pub net: Option<String>,
    /// Pad radius. Filled in from `shape` when left `None`.
    pub radius: Option<f64>,
    pub shape: Option<PadShape>,
    /// Drill diameter in mils.
    pub drill: Option<f64>,
    pub probe: Option<i32>,
}

/// Everything about a via.
#[derive(Debug, Clone, Default)]
pub struct ViaSpec {
    pub position: Point,
    /// Defaults to `Both` (a through via), or to what `layers` say.
    pub side: Option<Side>,
    /// First and last copper layer, when it is not a through via.
    pub layers: Option<(CopperLayer, CopperLayer)>,
    /// Net name; "no connection" names leave the via unconnected.
    pub net: Option<String>,
    pub radius: Option<f64>,
    pub drill: Option<f64>,
}

impl PinSpec {
    pub fn at(position: Point) -> Self {
        PinSpec {
            position,
            ..Default::default()
        }
    }

    pub fn net(mut self, net: impl Into<String>) -> Self {
        self.net = Some(net.into());
        self
    }

    pub fn number(mut self, number: impl Into<String>) -> Self {
        self.number = number.into();
        self
    }
}

/// Returns true for net names that mean "not connected".
pub fn is_unconnected_name(name: &str) -> bool {
    let n = name.trim();
    n.is_empty()
        || n.eq_ignore_ascii_case("UNCONNECTED")
        || n.eq_ignore_ascii_case("NC")
        || n.eq_ignore_ascii_case("N/C")
        || n.eq_ignore_ascii_case("NO_NET")
        || n == "-"
}

/// Builds a [`Board`] while keeping every cross reference consistent.
#[derive(Debug, Default)]
pub struct BoardBuilder {
    board: Board,
    net_index: HashMap<String, NetId>,
}

impl BoardBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the id for net `name`, creating it if needed. Returns `None`
    /// for "no connection" names (see [`PinSpec::net`]).
    pub fn net(&mut self, name: &str) -> Option<NetId> {
        let name = name.trim();
        if is_unconnected_name(name) {
            return None;
        }
        if let Some(&id) = self.net_index.get(name) {
            return Some(id);
        }
        let id = NetId(self.board.nets.len() as u32);
        self.board.nets.push(Net {
            name: name.to_owned(),
            pins: Vec::new(),
            nails: Vec::new(),
            vias: Vec::new(),
            tracks: Vec::new(),
            pours: Vec::new(),
        });
        self.net_index.insert(name.to_owned(), id);
        Some(id)
    }

    pub fn add_part(&mut self, spec: PartSpec) -> PartId {
        let id = PartId(self.board.parts.len() as u32);
        self.board.parts.push(Part {
            name: spec.name,
            side: spec.side,
            mount: spec.mount,
            origin: spec.origin,
            rotation: spec.rotation,
            value: spec.value,
            package: spec.package,
            outline: spec.outline,
            dnp: false,
            pins: Vec::new(),
        });
        id
    }

    /// Mutable access to a part already added, for formats that learn part
    /// details after its pins.
    pub fn part_mut(&mut self, id: PartId) -> &mut Part {
        &mut self.board.parts[id.index()]
    }

    pub fn part_count(&self) -> usize {
        self.board.parts.len()
    }

    pub fn add_pin(&mut self, part: PartId, spec: PinSpec) -> PinId {
        let id = PinId(self.board.pins.len() as u32);
        let net = spec.net.as_deref().and_then(|n| self.net(n));
        let owner = &mut self.board.parts[part.index()];
        let number = if spec.number.is_empty() {
            (owner.pins.len() + 1).to_string()
        } else {
            spec.number
        };
        let default_side = match owner.mount {
            Mount::ThroughHole => Side::Both,
            Mount::Smd => owner.side,
        };
        owner.pins.push(id);
        if let Some(net) = net {
            self.board.nets[net.index()].pins.push(id);
        }
        self.board.pins.push(Pin {
            part,
            number,
            name: spec.name.filter(|n| !n.is_empty()),
            position: spec.position,
            side: spec.side.unwrap_or(default_side),
            net,
            radius: spec
                .radius
                .or_else(|| spec.shape.as_ref().map(PadShape::equivalent_radius)),
            shape: spec.shape,
            drill: spec.drill,
            probe: spec.probe,
            diode: None,
        });
        id
    }

    /// Mutable access to a pin already added, for formats that learn pin
    /// details (such as diode readings) after the pin itself.
    pub fn pin_mut(&mut self, id: PinId) -> &mut Pin {
        &mut self.board.pins[id.index()]
    }

    pub fn add_via(&mut self, spec: ViaSpec) {
        let idx = self.board.vias.len();
        let net = spec.net.as_deref().and_then(|n| self.net(n));
        if let Some(net) = net {
            self.board.nets[net.index()].vias.push(idx);
        }
        let through = Some((CopperLayer::Top, CopperLayer::Bottom));
        let layers = spec.layers.filter(|_| spec.layers != through);
        let side = match layers {
            Some((CopperLayer::Top, _)) => Side::Top,
            Some((_, CopperLayer::Bottom)) => Side::Bottom,
            _ => Side::Both,
        };
        self.board.vias.push(Via {
            position: spec.position,
            side: spec.side.unwrap_or(side),
            layers,
            net,
            radius: spec.radius,
            drill: spec.drill,
        });
    }

    /// Adds a piece of copper track. Pieces with a non-finite end or a
    /// negative width are dropped.
    pub fn add_track(&mut self, spec: crate::TrackSpec) {
        let finite = |p: Point| p.x.is_finite() && p.y.is_finite();
        if !finite(spec.start) || !finite(spec.end) || spec.width.is_nan() || spec.width < 0.0 {
            return;
        }
        let idx = self.board.tracks.len();
        let net = spec.net.as_deref().and_then(|n| self.net(n));
        if let Some(net) = net {
            self.board.nets[net.index()].tracks.push(idx);
        }
        self.board.tracks.push(crate::Track {
            start: spec.start,
            end: spec.end,
            width: spec.width,
            layer: spec.layer,
            net,
        });
    }

    /// Adds an area of copper. Areas and holes of fewer than three points,
    /// or with a non-finite one, are dropped.
    pub fn add_pour(&mut self, spec: crate::PourSpec) {
        let Some(outline) = closed_path(spec.outline) else {
            return;
        };
        let idx = self.board.pours.len();
        let net = spec.net.as_deref().and_then(|n| self.net(n));
        if let Some(net) = net {
            self.board.nets[net.index()].pours.push(idx);
        }
        self.board.pours.push(crate::Pour {
            outline,
            holes: spec.holes.into_iter().filter_map(closed_path).collect(),
            layer: spec.layer,
            net,
        });
    }

    /// Adds a piece of silkscreen artwork. Paths with fewer than two points
    /// and empty texts are dropped.
    pub fn add_silk(&mut self, silk: Silk) {
        let keep = match &silk.kind {
            crate::SilkKind::Path(p) => p.len() >= 2,
            crate::SilkKind::Circle { radius, .. } => *radius > 0.0,
            crate::SilkKind::Text(t) => !t.text.trim().is_empty(),
        };
        if keep {
            self.board.silkscreen.push(silk);
        }
    }

    pub fn add_nail(&mut self, probe: u32, position: Point, side: Side, net: Option<&str>) {
        let idx = self.board.nails.len();
        let net = net.and_then(|n| self.net(n));
        if let Some(net) = net {
            self.board.nets[net.index()].nails.push(idx);
        }
        self.board.nails.push(Nail {
            probe,
            position,
            side,
            net,
        });
    }

    /// Adds one path of the board outline.
    pub fn add_outline_path(&mut self, path: Path) {
        if path.len() >= 2 {
            self.board.outline.push(path);
        }
    }

    /// Finishes the board. If no outline was given, the bounding box of all
    /// pins and nails (plus a small margin) becomes the outline.
    pub fn finish(mut self) -> Board {
        if self.board.outline.is_empty() {
            let pts = self
                .board
                .pins
                .iter()
                .map(|p| p.position)
                .chain(self.board.nails.iter().map(|n| n.position));
            if let Some(r) = Rect::from_points(pts) {
                self.board
                    .outline
                    .push(r.expanded(GENERATED_OUTLINE_MARGIN).to_path());
                self.board.outline_is_generated = true;
            }
        }
        self.board
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_consistent_board() {
        let mut b = BoardBuilder::new();
        let r1 = b.add_part(PartSpec::new("R1", Side::Top));
        b.add_pin(r1, PinSpec::at(Point::new(0.0, 0.0)).net("VCC"));
        b.add_pin(r1, PinSpec::at(Point::new(50.0, 0.0)).net("GND"));
        let mut j = PartSpec::new("J1", Side::Bottom);
        j.mount = Mount::ThroughHole;
        let j1 = b.add_part(j);
        b.add_pin(
            j1,
            PinSpec::at(Point::new(100.0, 100.0))
                .net("VCC")
                .number("A1"),
        );
        b.add_pin(j1, PinSpec::at(Point::new(200.0, 100.0)).net("UNCONNECTED"));
        b.add_nail(7, Point::new(10.0, 10.0), Side::Bottom, Some("GND"));
        b.add_via(ViaSpec {
            position: Point::new(150.0, 50.0),
            net: Some("VCC".into()),
            drill: Some(8.0),
            ..Default::default()
        });
        b.add_via(ViaSpec {
            position: Point::new(160.0, 50.0),
            net: Some("NC".into()),
            ..Default::default()
        });
        for (a, b2) in [
            (CopperLayer::Top, CopperLayer::Bottom),
            (CopperLayer::Top, CopperLayer::Inner(1)),
            (CopperLayer::Inner(1), CopperLayer::Bottom),
            (CopperLayer::Inner(1), CopperLayer::Inner(2)),
        ] {
            b.add_via(ViaSpec {
                position: Point::new(160.0, 60.0),
                layers: Some((a, b2)),
                ..Default::default()
            });
        }
        let square = [
            (0.0, 0.0),
            (90.0, 0.0),
            (90.0, 90.0),
            (0.0, 90.0),
            (0.0, 0.0),
        ]
        .map(|(x, y)| Point::new(x, y));
        for outline in [square.to_vec(), square[..2].to_vec()] {
            b.add_pour(crate::PourSpec {
                outline,
                holes: vec![square[..3].to_vec(), square[..1].to_vec()],
                layer: CopperLayer::Top,
                net: Some("GND".into()),
            });
        }
        b.add_pin(
            r1,
            PinSpec {
                shape: Some(PadShape::Rect {
                    width: 20.0,
                    height: 12.0,
                    rotation: 0.0,
                }),
                ..PinSpec::at(Point::new(25.0, 0.0))
            },
        );
        b.add_silk(Silk {
            side: Side::Top,
            part: Some(r1),
            width: 5.0,
            kind: crate::SilkKind::Path(vec![Point::new(0.0, 0.0)]),
        });
        let board = b.finish();

        board.validate().unwrap();
        assert_eq!(board.nets.len(), 2);
        let vcc = board.find_net("VCC").unwrap();
        assert_eq!(board.net(vcc).pins.len(), 2);
        assert_eq!(board.net(vcc).vias, vec![0]);
        assert_eq!(board.vias[0].side, Side::Both);
        assert_eq!(board.vias[1].net, None);
        let vias: Vec<_> = (board.vias[2..].iter())
            .map(|v| (v.side, v.layers.is_some(), v.is_buried()))
            .collect();
        assert_eq!(
            vias,
            [
                (Side::Both, false, false),
                (Side::Top, true, false),
                (Side::Bottom, true, false),
                (Side::Both, true, true),
            ]
        );
        assert!(board.silkscreen.is_empty(), "one-point path is dropped");
        let r1 = board.find_part("R1").unwrap();
        let p3 = board.find_pin(r1, "3").unwrap();
        assert_eq!(board.pin(p3).radius, Some(6.0));
        let gnd = board.find_net("GND").unwrap();
        assert!(board.net(gnd).is_ground());
        assert_eq!(board.net(gnd).nails, vec![0]);
        assert_eq!(board.net(gnd).pours, vec![0], "a line is no pour");
        let pour = &board.pours[0];
        assert_eq!((pour.outline.len(), pour.holes.len()), (4, 1));

        let j1 = board.find_part("J1").unwrap();
        let a1 = board.find_pin(j1, "A1").unwrap();
        assert_eq!(board.pin(a1).side, Side::Both);
        let p2 = board.find_pin(j1, "2").unwrap();
        assert_eq!(board.pin(p2).net, None);

        assert!(board.outline_is_generated);
        let bounds = board.bounds().unwrap();
        assert_eq!(bounds.min, Point::new(-20.0, -20.0));
        assert_eq!(bounds.max, Point::new(220.0, 120.0));
    }
}
