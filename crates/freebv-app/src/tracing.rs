//! The selected net's trace, ready to draw: which nets Mycelium reached,
//! each net's colour, the link parts crossed and the constellation paths.
//! Worked out once per selection (and settings change), not every frame.

use std::collections::HashMap;

use egui::ecolor::Hsva;
use egui::Color32;
use freebv_core::trace::{self, LinkKind, Trace};
use freebv_core::{NetId, PartId, PinId, Point};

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
        let depth = if scene.ground[start.index()] {
            0
        } else {
            settings.depth.min(TraceSettings::MAX_DEPTH)
        };
        let t = trace::trace_net(board, start, depth, &settings.rules(), |n| {
            scene.ground[n.index()]
        });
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
                .filter(|tn| !scene.ground[tn.net.index()])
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
