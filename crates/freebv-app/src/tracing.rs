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
    /// Spider web lines (start net first), as pairs of pins.
    pub tree: Vec<(NetId, Vec<(PinId, PinId)>)>,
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
        let tree = if settings.lines == NetLines::Tree {
            t.nets
                .iter()
                .filter(|tn| !skip(tn.net))
                .map(|tn| {
                    let pins = &board.net(tn.net).pins;
                    if pins.len() > MAX_CONSTELLATION_PADS {
                        return (tn.net, Vec::new());
                    }
                    let pts: Vec<Point> = pins.iter().map(|&p| board.pin(p).position).collect();
                    let edges = trace::spanning_tree(&pts)
                        .into_iter()
                        .map(|(a, b)| (pins[a], pins[b]))
                        .collect();
                    (tn.net, edges)
                })
                .collect()
        } else {
            Vec::new()
        };
        TraceView {
            start,
            tree,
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

/// Above this many pads a net gets no butterfly link: the search for the
/// closest pair runs every frame.
const MAX_LINK_PADS: usize = 400;

fn dist2(a: Point, b: Point) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}

/// The one link (top half, bottom half) that shows `net` carrying on to
/// the other side in the butterfly view: the closest pair of a pad seen
/// from the top and one seen from the bottom. A through-hole pad pairs
/// with itself. None when the net has no pad on one of the sides.
pub fn butterfly_link(board: &Board, net: NetId) -> Option<(Point, Point)> {
    let pins = &board.net(net).pins;
    if pins.len() > MAX_LINK_PADS {
        return None;
    }
    let seen = |s: Side| {
        pins.iter()
            .map(|&p| board.pin(p))
            .filter(move |p| p.side.visible_from(s))
            .map(|p| p.position)
    };
    let mut best: Option<(f64, Point, Point)> = None;
    for t in seen(Side::Top) {
        for b in seen(Side::Bottom) {
            let d = dist2(t, b);
            if best.is_none_or(|(bd, _, _)| d < bd) {
                best = Some((d, t, b));
            }
        }
    }
    best.map(|(_, t, b)| (t, b))
}

/// The link (top half, bottom half) from `pin` to the closest pad of its
/// net on the other side, for the pad under the pointer. None for a
/// through-hole pad (it shows in both halves already) or when the net has
/// nothing on the other side.
pub fn butterfly_pad_link(board: &Board, pin: PinId) -> Option<(Point, Point)> {
    let p = board.pin(pin);
    let other = match p.side {
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
        Side::Both => return None,
    };
    let net = p.net?;
    let near = board
        .net(net)
        .pins
        .iter()
        .map(|&q| board.pin(q))
        .filter(|q| q.side.visible_from(other))
        .map(|q| q.position)
        .min_by(|a, b| dist2(*a, p.position).total_cmp(&dist2(*b, p.position)))?;
    Some(if other == Side::Bottom {
        (p.position, near)
    } else {
        (near, p.position)
    })
}

/// How easy a pad is to reach with a meter probe; lower is easier.
/// Test points first, then the ends of two-pad parts (resistors,
/// capacitors, inductors), then connectors and small parts, and IC pins
/// last. Bigger pads beat smaller ones, the top side beats the bottom.
fn probe_cost(scene: &Scene, pin: PinId) -> (u8, u8, i64) {
    let board = &scene.board;
    let p = board.pin(pin);
    let info = &scene.parts[p.part.index()];
    let prefix = info.prefix.as_str();
    let kind = if matches!(prefix, "TP" | "PP" | "TPT" | "T") && info.pin_count <= 2
        || info.pin_count == 1
    {
        0
    } else if info.pin_count == 2
        && matches!(
            prefix,
            "R" | "C" | "L" | "FB" | "D" | "F" | "PR" | "PC" | "PL" | "PD"
        )
    {
        1
    } else if info.pin_count == 2 || prefix.starts_with('J') || prefix.starts_with("CN") {
        2
    } else if info.pin_count <= 8 {
        3
    } else {
        4
    };
    let side = match p.side {
        Side::Top | Side::Both => 0,
        Side::Bottom => 1,
    };
    // Bigger pads first: negate the size, in hundredths of a mil.
    let size = -(scene.pin_extent[pin.index()].max(scene.pin_radius[pin.index()]) * 100.0) as i64;
    (kind, side, size)
}

/// The `limit` easiest pads of `net` to probe, easiest first. Linear in
/// the net's size, so it can run every frame.
pub fn probe_points(scene: &Scene, net: NetId, limit: usize) -> Vec<PinId> {
    let mut keyed: Vec<((u8, u8, i64), usize, PinId)> = scene
        .board
        .net(net)
        .pins
        .iter()
        .enumerate()
        .map(|(i, &p)| (probe_cost(scene, p), i, p))
        .collect();
    if limit < keyed.len() {
        keyed.select_nth_unstable(limit);
        keyed.truncate(limit);
    }
    keyed.sort_unstable();
    keyed.into_iter().map(|(_, _, p)| p).collect()
}

/// A few words on why a pad is easy or hard to probe.
pub fn probe_hint(scene: &Scene, pin: PinId) -> &'static str {
    match probe_cost(scene, pin).0 {
        0 => "test point",
        1 => "passive",
        2 => "2-pad part",
        3 => "small part",
        _ => "IC pin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec};
    use std::path::PathBuf;

    #[test]
    fn probe_points_rank_test_pads_and_passives_first() {
        let mut b = BoardBuilder::new();
        let u = b.add_part(PartSpec::new("U1", Side::Top));
        for i in 0..10 {
            b.add_pin(
                u,
                PinSpec::at(Point::new(i as f64 * 20.0, 0.0)).net(if i == 3 { "V" } else { "X" }),
            );
        }
        let c = b.add_part(PartSpec::new("C7", Side::Bottom));
        b.add_pin(c, PinSpec::at(Point::new(0.0, 200.0)).net("V"));
        b.add_pin(c, PinSpec::at(Point::new(40.0, 200.0)).net("Y"));
        let r = b.add_part(PartSpec::new("R2", Side::Top));
        b.add_pin(r, PinSpec::at(Point::new(0.0, 300.0)).net("V"));
        b.add_pin(r, PinSpec::at(Point::new(40.0, 300.0)).net("Z"));
        let tp = b.add_part(PartSpec::new("TP5", Side::Bottom));
        b.add_pin(tp, PinSpec::at(Point::new(0.0, 400.0)).net("V"));
        let scene = Scene::new(
            b.finish(),
            PathBuf::from("t"),
            freebv_formats::Format::GenCad.name(),
        );
        let net = scene.board.find_net("V").unwrap();
        let names: Vec<&str> = probe_points(&scene, net, 10)
            .into_iter()
            .map(|p| scene.board.part(scene.board.pin(p).part).name.as_str())
            .collect();
        // Test pad, then the top-side resistor before the bottom capacitor,
        // then the IC.
        assert_eq!(names, ["TP5", "R2", "C7", "U1"]);
        assert_eq!(probe_points(&scene, net, 2).len(), 2);
        assert_eq!(
            probe_hint(&scene, probe_points(&scene, net, 1)[0]),
            "test point"
        );
    }
}
