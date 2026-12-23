//! Format-independent board model for FreeBV.
//!
//! Every file format parser produces a [`Board`], so the viewer never needs to
//! know which format it opened. The model is deliberately plain data: no GUI
//! types, no rendering state and no references between structs. Items point at
//! each other through small index newtypes ([`PartId`], [`PinId`], [`NetId`]).
//!
//! # Coordinates
//!
//! All coordinates and sizes are in **mils** (thousandths of an inch) as
//! `f64`, in the board's own coordinate system with +Y pointing up as in the
//! source file. Parsers convert from the file's units. Bottom-side items keep
//! the coordinates the file gives them; mirroring for display is a viewer
//! concern.
//!
//! Build a board with [`BoardBuilder`], which interns nets by name and fills in
//! the cross references and a fallback outline.

mod builder;
mod copper;
mod geometry;
mod netkind;
mod shapes;
pub mod trace;

pub use builder::{BoardBuilder, PartSpec, PinSpec, ViaSpec};
pub use copper::{CopperLayer, Pour, PourSpec, Track, TrackSpec};
pub use geometry::{Point, Rect};
pub use netkind::{net_kind, NetKind};
pub use shapes::{circle_points, point_in_polygon, PadShape, Silk, SilkKind, SilkText, Via};

use std::fmt;

/// Which side of the board an item is on.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum Side {
    #[default]
    Top,
    Bottom,
    /// Through-hole items that are reachable from both sides.
    Both,
}

impl Side {
    /// True if an item on this side is visible when looking at `view`.
    pub fn visible_from(self, view: Side) -> bool {
        self == Side::Both || view == Side::Both || self == view
    }

    /// The opposite side. `Both` stays `Both`.
    pub fn flipped(self) -> Side {
        match self {
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
            Side::Both => Side::Both,
        }
    }
}

/// How a part is mounted.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum Mount {
    #[default]
    Smd,
    ThroughHole,
}

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub u32);

        impl $name {
            /// Index into the matching `Board` vector.
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_type!(
    /// Index of a part in [`Board::parts`].
    PartId
);
id_type!(
    /// Index of a pin in [`Board::pins`].
    PinId
);
id_type!(
    /// Index of a net in [`Board::nets`].
    NetId
);

/// A component on the board (resistor, IC, connector, ...).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Part {
    /// Reference designator, for example `U7000` or `C42`.
    pub name: String,
    pub side: Side,
    pub mount: Mount,
    /// Placement origin, when the format records one.
    pub origin: Option<Point>,
    /// Rotation in degrees counter-clockwise, when the format records one.
    pub rotation: Option<f64>,
    /// Component value such as `1uF 16V`, when the format records one.
    pub value: Option<String>,
    /// Package or footprint name, when the format records one.
    pub package: Option<String>,
    /// The file marks the part do-not-populate (not fitted on this build).
    /// See [`Part::not_fitted`] for the value-based guess too.
    #[serde(default)]
    pub dnp: bool,
    /// Part body outline from the file. Empty when the format has none; the
    /// viewer then draws a hull around the pins.
    pub outline: Vec<Point>,
    /// Pins of this part, in file order.
    pub pins: Vec<PinId>,
}

/// Why a part counts as not fitted. See [`Part::not_fitted`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotFitted {
    /// The file marks it do-not-populate.
    File,
    /// Its value reads like `DNP`, `NOSTUFF`, `NC`, ...
    Value,
}

impl Part {
    /// Whether the part is left off the board: marked so in the file, or
    /// its value is a do-not-populate word.
    pub fn not_fitted(&self) -> Option<NotFitted> {
        if self.dnp {
            Some(NotFitted::File)
        } else if self.value.as_deref().is_some_and(is_dnp_value) {
            Some(NotFitted::Value)
        } else {
            None
        }
    }
}

/// Values that mean "not fitted": `DNP`, `DNI`, `DNF`, `NOSTUFF`, `NO_POP`,
/// `NC`, `NF`, `NOT FITTED`, ... Only the whole value counts, so a value
/// such as `10k DNP?` or `NCP1117` does not.
pub fn is_dnp_value(value: &str) -> bool {
    let v: String = value
        .trim()
        .to_ascii_uppercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '_' | '-' | '.'))
        .collect();
    matches!(
        v.as_str(),
        "DNP"
            | "DNI"
            | "DNF"
            | "DNS"
            | "NP"
            | "NOSTUFF"
            | "NOPOP"
            | "NOTPOP"
            | "NOTPOPULATED"
            | "NC"
            | "NF"
            | "NOTFITTED"
            | "NOFIT"
            | "UNFITTED"
            | "DONOTPOPULATE"
            | "DONOTFIT"
            | "DONOTPLACE"
            | "NOLOAD"
    )
}

/// A pad or pin of a part.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pin {
    pub part: PartId,
    /// Pin number or ball name as written in the file (`1`, `A12`, ...).
    pub number: String,
    /// Pin function name (`VCC`, `SDA`, ...) when the file has one.
    pub name: Option<String>,
    pub position: Point,
    pub side: Side,
    /// `None` when the pin is not connected to any net.
    pub net: Option<NetId>,
    /// Pad radius in mils, when the file gives one. When [`Pin::shape`] is
    /// set this is its [`PadShape::equivalent_radius`].
    pub radius: Option<f64>,
    /// Copper pad shape, when the file describes one.
    pub shape: Option<PadShape>,
    /// Drill diameter in mils for through-hole pins, when known.
    pub drill: Option<f64>,
    /// Test probe number, when the file gives one.
    pub probe: Option<i32>,
    /// Diode-mode reading shipped in the board file, when the file has one.
    /// Not a user measurement (those live in `freebv-store` readings).
    #[serde(default)]
    pub diode: Option<DiodeValue>,
}

/// A diode-mode reading recorded in a board file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DiodeValue {
    /// Voltage drop in millivolts (a meter showing `0.342` V is `342`).
    Millivolts(u32),
    /// Open line: the meter showed `OL`.
    Open,
}

impl std::fmt::Display for DiodeValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DiodeValue::Millivolts(mv) => write!(f, "{mv}"),
            DiodeValue::Open => f.write_str("OL"),
        }
    }
}

/// An electrical net.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Net {
    pub name: String,
    /// Every pin on this net, in pin order.
    pub pins: Vec<PinId>,
    /// Every test point (nail) on this net.
    pub nails: Vec<usize>,
    /// Every via on this net, as indices into [`Board::vias`].
    pub vias: Vec<usize>,
    /// Every copper track piece on this net, as indices into
    /// [`Board::tracks`].
    #[serde(default)]
    pub tracks: Vec<usize>,
    /// Every copper pour on this net, as indices into [`Board::pours`].
    #[serde(default)]
    pub pours: Vec<usize>,
}

impl Net {
    /// Heuristic: nets named like a ground net (`GND`, `PGND`, `GND_AUDIO`,
    /// `VSS`, ...). The viewer uses this to skip ground in net webs.
    pub fn is_ground(&self) -> bool {
        is_ground_name(&self.name)
    }

    /// Heuristic: nets whose name says "not connected" (`NC_U1900_A3`,
    /// `NC12`, `unconnected-(U1-Pad3)`, ...). Plain `NC` and empty names
    /// never become nets at all; see [`builder::is_unconnected_name`].
    pub fn is_nc(&self) -> bool {
        is_nc_name(&self.name)
    }

    /// Heuristic: the role the net's name suggests (power rail, clock,
    /// reset, ...). See [`net_kind`].
    pub fn kind(&self) -> NetKind {
        net_kind(&self.name)
    }
}

/// Heuristic ground-net check on a bare name. See [`Net::is_ground`].
pub fn is_ground_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n == "GND"
        || n == "VSS"
        || n == "AGND"
        || n == "DGND"
        || n == "PGND"
        || n == "GROUND"
        || n.starts_with("GND_")
        || n.ends_with("_GND")
        || n.starts_with("GND-")
}

/// Heuristic "not connected" check on a bare name. See [`Net::is_nc`].
pub fn is_nc_name(name: &str) -> bool {
    if builder::is_unconnected_name(name) {
        return true;
    }
    let n = name.trim().to_ascii_uppercase();
    // NC_xxx, NC-xxx, NC.xxx, NC12 (but not NCS, NCLK_..., NCE).
    let nc_prefixed = n
        .strip_prefix("NC")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| matches!(c, '_' | '-' | '.' | '(' | '/') || c.is_ascii_digit());
    nc_prefixed
        || n == "N.C."
        || n == "N.C"
        || n == "NOCONNECT"
        || n == "NO_CONNECT"
        || n == "NO-CONNECT"
        || n == "NOT_CONNECTED"
        || n.starts_with("UNCONNECTED")
        || n.starts_with("NO_CONNECT_")
        || n.ends_with("_NC")
}

/// A test point ("nail" in bed-of-nails tester terms).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Nail {
    pub probe: u32,
    pub position: Point,
    pub side: Side,
    pub net: Option<NetId>,
}

/// One closed or open path of the board outline.
pub type Path = Vec<Point>;

/// A loaded board.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Board {
    /// Board outline paths. Usually one closed polygon. When the file has no
    /// outline, [`BoardBuilder::finish`] puts the pin bounding box here and
    /// sets [`Board::outline_is_generated`].
    pub outline: Vec<Path>,
    pub outline_is_generated: bool,
    pub parts: Vec<Part>,
    pub pins: Vec<Pin>,
    pub nets: Vec<Net>,
    pub nails: Vec<Nail>,
    /// Vias, when the format records them.
    pub vias: Vec<Via>,
    /// Silkscreen artwork, when the format records it.
    pub silkscreen: Vec<Silk>,
    /// Copper tracks, when the format records them.
    #[serde(default)]
    pub tracks: Vec<Track>,
    /// Filled copper areas, when the format records them.
    #[serde(default)]
    pub pours: Vec<Pour>,
}

impl Board {
    pub fn part(&self, id: PartId) -> &Part {
        &self.parts[id.index()]
    }

    pub fn pin(&self, id: PinId) -> &Pin {
        &self.pins[id.index()]
    }

    pub fn net(&self, id: NetId) -> &Net {
        &self.nets[id.index()]
    }

    /// Looks a part up by reference designator (exact match).
    pub fn find_part(&self, name: &str) -> Option<PartId> {
        self.parts
            .iter()
            .position(|p| p.name == name)
            .map(|i| PartId(i as u32))
    }

    /// Looks a net up by name (exact match).
    pub fn find_net(&self, name: &str) -> Option<NetId> {
        self.nets
            .iter()
            .position(|n| n.name == name)
            .map(|i| NetId(i as u32))
    }

    /// The pin of `part` with pin number `number`.
    pub fn find_pin(&self, part: PartId, number: &str) -> Option<PinId> {
        self.part(part)
            .pins
            .iter()
            .copied()
            .find(|&p| self.pin(p).number == number)
    }

    /// Net name of a pin, or `None` if unconnected.
    pub fn pin_net_name(&self, pin: PinId) -> Option<&str> {
        self.pin(pin).net.map(|n| self.net(n).name.as_str())
    }

    /// Bounding box of the outline, pins, nails and vias.
    pub fn bounds(&self) -> Option<Rect> {
        let pts = self
            .outline
            .iter()
            .flatten()
            .copied()
            .chain(self.pins.iter().map(|p| p.position))
            .chain(self.nails.iter().map(|n| n.position))
            .chain(self.vias.iter().map(|v| v.position));
        Rect::from_points(pts)
    }

    /// Bounding box of a part's pins, or its outline if it has one.
    pub fn part_bounds(&self, part: PartId) -> Option<Rect> {
        let p = self.part(part);
        if !p.outline.is_empty() {
            return Rect::from_points(p.outline.iter().copied());
        }
        Rect::from_points(p.pins.iter().map(|&id| self.pin(id).position))
    }

    /// Short human-readable summary, for logs and the CLI.
    pub fn summary(&self) -> BoardSummary {
        let count = |s: Side| self.parts.iter().filter(|p| p.side == s).count();
        BoardSummary {
            parts: self.parts.len(),
            parts_top: count(Side::Top),
            parts_bottom: count(Side::Bottom),
            pins: self.pins.len(),
            nets: self.nets.len(),
            nails: self.nails.len(),
            vias: self.vias.len(),
            silkscreen: self.silkscreen.len(),
            tracks: self.tracks.len(),
            pours: self.pours.len(),
            outline_points: self.outline.iter().map(Vec::len).sum(),
        }
    }

    /// Checks internal consistency: every id is in range and every back
    /// reference matches. Parsers' tests call this; it is cheap enough to run
    /// on every load in debug builds.
    pub fn validate(&self) -> Result<(), String> {
        for (i, part) in self.parts.iter().enumerate() {
            for &pin in &part.pins {
                let p = self
                    .pins
                    .get(pin.index())
                    .ok_or(format!("part {i}: bad pin {pin}"))?;
                if p.part.index() != i {
                    return Err(format!("pin {pin} lists part {} not {i}", p.part));
                }
            }
        }
        for (i, pin) in self.pins.iter().enumerate() {
            let part = self
                .parts
                .get(pin.part.index())
                .ok_or(format!("pin {i}: bad part"))?;
            if !part.pins.contains(&PinId(i as u32)) {
                return Err(format!("pin {i} missing from part {}", part.name));
            }
            if let Some(net) = pin.net {
                let n = self
                    .nets
                    .get(net.index())
                    .ok_or(format!("pin {i}: bad net"))?;
                if !n.pins.contains(&PinId(i as u32)) {
                    return Err(format!("pin {i} missing from net {}", n.name));
                }
            }
        }
        for (i, net) in self.nets.iter().enumerate() {
            for &pin in &net.pins {
                let p = self
                    .pins
                    .get(pin.index())
                    .ok_or(format!("net {i}: bad pin"))?;
                if p.net != Some(NetId(i as u32)) {
                    return Err(format!("net {} lists pin {pin} of another net", net.name));
                }
            }
        }
        for (i, nail) in self.nails.iter().enumerate() {
            if let Some(net) = nail.net {
                let n = self
                    .nets
                    .get(net.index())
                    .ok_or(format!("nail {i}: bad net"))?;
                if !n.nails.contains(&i) {
                    return Err(format!("nail {i} missing from net {}", n.name));
                }
            }
        }
        for (i, via) in self.vias.iter().enumerate() {
            if let Some(net) = via.net {
                let n = self
                    .nets
                    .get(net.index())
                    .ok_or(format!("via {i}: bad net"))?;
                if !n.vias.contains(&i) {
                    return Err(format!("via {i} missing from net {}", n.name));
                }
            }
        }
        for (i, net) in self.nets.iter().enumerate() {
            for &v in &net.vias {
                let via = self.vias.get(v).ok_or(format!("net {i}: bad via {v}"))?;
                if via.net != Some(NetId(i as u32)) {
                    return Err(format!("net {} lists via {v} of another net", net.name));
                }
            }
        }
        for (i, track) in self.tracks.iter().enumerate() {
            if let Some(net) = track.net {
                let n = self
                    .nets
                    .get(net.index())
                    .ok_or(format!("track {i}: bad net"))?;
                if !n.tracks.contains(&i) {
                    return Err(format!("track {i} missing from net {}", n.name));
                }
            }
        }
        for (i, net) in self.nets.iter().enumerate() {
            for &t in &net.tracks {
                let track = self
                    .tracks
                    .get(t)
                    .ok_or(format!("net {i}: bad track {t}"))?;
                if track.net != Some(NetId(i as u32)) {
                    return Err(format!("net {} lists track {t} of another net", net.name));
                }
            }
        }
        for (i, pour) in self.pours.iter().enumerate() {
            if let Some(net) = pour.net {
                let n = (self.nets.get(net.index())).ok_or(format!("pour {i}: bad net"))?;
                if !n.pours.contains(&i) {
                    return Err(format!("pour {i} missing from net {}", n.name));
                }
            }
        }
        for (i, net) in self.nets.iter().enumerate() {
            for &p in &net.pours {
                let pour = self.pours.get(p).ok_or(format!("net {i}: bad pour {p}"))?;
                if pour.net != Some(NetId(i as u32)) {
                    return Err(format!("net {} lists pour {p} of another net", net.name));
                }
            }
        }
        for (i, silk) in self.silkscreen.iter().enumerate() {
            if let Some(part) = silk.part {
                if part.index() >= self.parts.len() {
                    return Err(format!("silkscreen {i}: bad part {part}"));
                }
            }
        }
        Ok(())
    }
}

/// Counts returned by [`Board::summary`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BoardSummary {
    pub parts: usize,
    pub parts_top: usize,
    pub parts_bottom: usize,
    pub pins: usize,
    pub nets: usize,
    pub nails: usize,
    pub vias: usize,
    pub silkscreen: usize,
    #[serde(default)]
    pub tracks: usize,
    pub pours: usize,
    pub outline_points: usize,
}

impl fmt::Display for BoardSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} parts ({} top, {} bottom), {} pins, {} nets, {} test points, {} outline points",
            self.parts,
            self.parts_top,
            self.parts_bottom,
            self.pins,
            self.nets,
            self.nails,
            self.outline_points
        )?;
        if self.vias > 0 {
            write!(f, ", {} vias", self.vias)?;
        }
        if self.silkscreen > 0 {
            write!(f, ", {} silkscreen items", self.silkscreen)?;
        }
        if self.tracks > 0 {
            write!(f, ", {} track pieces", self.tracks)?;
        }
        if self.pours > 0 {
            write!(f, ", {} copper pours", self.pours)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_round_trips_through_serde() {
        let mut b = BoardBuilder::new();
        let r1 = b.add_part(PartSpec::new("R1", Side::Top));
        b.add_pin(
            r1,
            PinSpec {
                net: Some("VCC".into()),
                position: Point::new(10.0, 20.0),
                shape: Some(PadShape::Circle { radius: 5.0 }),
                ..Default::default()
            },
        );
        b.add_pin(r1, PinSpec::default());
        b.add_nail(3, Point::new(1.0, 2.0), Side::Bottom, Some("VCC"));
        let board = b.finish();
        let json = serde_json::to_string(&board).unwrap();
        assert!(json.contains("\"part\":0"), "ids are plain numbers: {json}");
        let back: Board = serde_json::from_str(&json).unwrap();
        assert_eq!(back, board);
    }

    #[test]
    fn ground_heuristic() {
        for n in ["GND", "gnd", "PGND", "GND_AUDIO", "SYS_GND", "VSS"] {
            assert!(is_ground_name(n), "{n}");
        }
        for n in ["PP3V3_S5", "GNDSENSE", "VSSA_SENSE", ""] {
            assert!(!is_ground_name(n), "{n}");
        }
    }

    #[test]
    fn nc_heuristic() {
        for n in [
            "NC",
            "nc",
            "N/C",
            "",
            "NC_U1900_A3",
            "NC12",
            "NC-3",
            "unconnected-(U1-Pad3)",
            "NO_CONNECT",
            "PIN5_NC",
        ] {
            assert!(is_nc_name(n), "{n}");
        }
        for n in ["NCS", "NCLK", "NCE_SPI", "GND", "PP3V3", "SYNC", "VCC"] {
            assert!(!is_nc_name(n), "{n}");
        }
    }

    #[test]
    fn side_visibility() {
        assert!(Side::Both.visible_from(Side::Top));
        assert!(Side::Top.visible_from(Side::Both));
        assert!(!Side::Bottom.visible_from(Side::Top));
        assert_eq!(Side::Top.flipped(), Side::Bottom);
    }

    #[test]
    fn dnp_values() {
        for v in [
            "DNP",
            "dnp",
            "NO_STUFF",
            "NoStuff",
            "NC",
            "N.C.",
            "Not Fitted",
            "DNI",
            "NO-POP",
        ] {
            assert!(is_dnp_value(v), "{v}");
        }
        for v in ["10k", "NCP1117", "DNP 10k", "100nF", "", "N/A"] {
            assert!(!is_dnp_value(v), "{v}");
        }
    }
}
