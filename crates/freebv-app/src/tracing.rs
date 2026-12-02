//! The selected net's trace, ready to draw: which nets Mycelium reached,
//! each net's colour, the link parts crossed and the constellation paths.
//! Worked out once per selection (and settings change), not every frame.

use std::collections::HashMap;

use egui::ecolor::Hsva;
use egui::Color32;
use freebv_core::trace::{self, LinkKind, Trace};
use freebv_core::{Board, NetId, PartId, PinId, Point, Side};

use crate::scene::Scene;
use crate::settings::{NetLines, TraceSettings};

/// Above this many pads a net is drawn as a web even in constellation
/// mode: ordering takes O(n²) and a huge net is ground or a big rail.
const MAX_CONSTELLATION_PADS: usize = 4000;

#[derive(Debug)]
pub struct TraceView {
    pub start: NetId,
    /// What it was built from, to know when to rebuild.
    pub key: (NetId, TraceSettings, bool),
    pub trace: Trace,
    /// Colour of every traced net except the start net.
    pub colors: HashMap<NetId, Color32>,
    /// Link parts crossed, with the colour of the net they lead to.
    pub links: Vec<(PartId, LinkKind, Color32)>,
    /// Constellation paths (start net first), as pins in visiting order.
    pub paths: Vec<(NetId, Vec<PinId>)>,
}

/// A stable, readable colour for a net.
pub fn net_color(name: &str, dark: bool) -> Color32 {
    let h = trace::net_hue(name);
    let (s, v) = if dark { (0.65, 1.0) } else { (0.85, 0.7) };
    Hsva::new(h, s, v, 1.0).into()
}

impl TraceView {
    pub fn build(scene: &Scene, start: NetId, settings: &TraceSettings, dark: bool) -> TraceView {
        let board = &scene.board;
        let skip = |n: NetId| scene.ground[n.index()] || scene.nc[n.index()];
        let depth = if skip(start) {
            0
        } else {
            settings.depth.min(TraceSettings::MAX_DEPTH)
        };
        let t = trace::trace_net(board, start, depth, &settings.rules(), skip);
        let colors: HashMap<NetId, Color32> = t
            .nets
            .iter()
            .skip(1)
            .map(|tn| (tn.net, net_color(&board.net(tn.net).name, dark)))
            .collect();
        let links = t
            .links
            .iter()
            .map(|&(part, kind)| {
                let to = t
                    .nets
                    .iter()
                    .find(|tn| tn.via == Some(part))
                    .and_then(|tn| colors.get(&tn.net).copied())
                    .unwrap_or(Color32::GRAY);
                (part, kind, to)
            })
            .collect();
        let paths = if settings.lines == NetLines::Constellation {
            t.nets
                .iter()
                .filter(|tn| !skip(tn.net))
                .map(|tn| {
                    let pins = &board.net(tn.net).pins;
                    if pins.len() > MAX_CONSTELLATION_PADS {
                        return (tn.net, Vec::new());
                    }
                    let pts: Vec<Point> = pins.iter().map(|&p| board.pin(p).position).collect();
                    let order = trace::constellation(&pts);
                    (tn.net, order.into_iter().map(|i| pins[i]).collect())
                })
                .collect()
        } else {
            Vec::new()
        };
        TraceView {
            start,
            key: (start, *settings, dark),
            trace: t,
            colors,
            links,
            paths,
        }
    }

    pub fn color_of(&self, net: Option<NetId>) -> Option<Color32> {
        net.and_then(|n| self.colors.get(&n).copied())
    }
}

/// Above this many pads a net gets no butterfly links: too many lines.
const MAX_LINK_PADS: usize = 400;

/// Pairs of pad positions (top half, bottom half) that join `net` across
/// the butterfly view: a through-hole pad to itself, and each bottom pad
/// to the nearest pad you can see from the top.
pub fn butterfly_pairs(board: &Board, net: NetId) -> Vec<(Point, Point)> {
    let pins = &board.net(net).pins;
    if pins.len() > MAX_LINK_PADS {
        return Vec::new();
    }
    let top: Vec<Point> = pins
        .iter()
        .map(|&p| board.pin(p))
        .filter(|p| p.side.visible_from(Side::Top))
        .map(|p| p.position)
        .collect();
    let mut out = Vec::new();
    for &id in pins {
        let p = board.pin(id);
        match p.side {
            Side::Both => out.push((p.position, p.position)),
            Side::Bottom => {
                let near = top.iter().copied().min_by(|a, b| {
                    let da = (a.x - p.position.x).powi(2) + (a.y - p.position.y).powi(2);
                    let db = (b.x - p.position.x).powi(2) + (b.y - p.position.y).powi(2);
                    da.total_cmp(&db)
                });
                if let Some(t) = near {
                    out.push((t, p.position));
                }
            }
            Side::Top => {}
        }
    }
    out
}
