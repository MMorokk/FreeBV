//! Copper tracks (traces) between pads and vias, and copper pours.

use crate::{NetId, Point, Side};

/// Which copper layer a track is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum CopperLayer {
    Top,
    Bottom,
    /// An inner layer, numbered from the top as the file numbers it
    /// (the first inner layer is usually 1 or 2).
    Inner(u16),
}

impl CopperLayer {
    /// The side a track on this layer is seen from. Inner layers count as
    /// `Both`: they are inside the board, under either side.
    pub fn side(self) -> Side {
        match self {
            CopperLayer::Top => Side::Top,
            CopperLayer::Bottom => Side::Bottom,
            CopperLayer::Inner(_) => Side::Both,
        }
    }

    pub fn is_inner(self) -> bool {
        matches!(self, CopperLayer::Inner(_))
    }
}

/// One straight piece of copper track. Arcs in the file come as several
/// short pieces.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Track {
    pub start: Point,
    pub end: Point,
    /// Width in mils. `0` means "thinnest visible line".
    pub width: f64,
    pub layer: CopperLayer,
    pub net: Option<NetId>,
}

/// Everything about a track piece, for [`crate::BoardBuilder::add_track`].
#[derive(Debug, Clone)]
pub struct TrackSpec {
    pub start: Point,
    pub end: Point,
    pub width: f64,
    pub layer: CopperLayer,
    /// Net name; "no connection" names leave the track unconnected.
    pub net: Option<String>,
}

impl TrackSpec {
    pub fn new(start: Point, end: Point, width: f64, layer: CopperLayer) -> Self {
        TrackSpec {
            start,
            end,
            width,
            layer,
            net: None,
        }
    }

    pub fn net(mut self, net: impl Into<String>) -> Self {
        self.net = Some(net.into());
        self
    }
}

/// A filled area of copper: a pour as it was poured, a teardrop, or any
/// other drawn copper area.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pour {
    /// Closed edge, without repeating the first point.
    pub outline: Vec<Point>,
    /// Openings in the copper, closed like the outline.
    pub holes: Vec<Vec<Point>>,
    pub layer: CopperLayer,
    pub net: Option<NetId>,
}

/// Everything about a pour, for [`crate::BoardBuilder::add_pour`].
#[derive(Debug, Clone)]
pub struct PourSpec {
    pub outline: Vec<Point>,
    pub holes: Vec<Vec<Point>>,
    pub layer: CopperLayer,
    /// Net name; "no connection" names leave the pour unconnected.
    pub net: Option<String>,
}

/// A closed path without its repeated points, or `None` when it is no area.
pub(crate) fn closed_path(mut path: Vec<Point>) -> Option<Vec<Point>> {
    if path.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    path.dedup();
    while path.len() > 1 && path.first() == path.last() {
        path.pop();
    }
    (path.len() >= 3).then_some(path)
}
