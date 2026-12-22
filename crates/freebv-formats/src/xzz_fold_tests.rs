//! The test boards are made up: one physical board is described as seen
//! from the top, then drawn the way XZZ exporters draw it.

use super::*;
use crate::xzz::RawPin;
use freebv_core::{PartSpec, SilkKind, SilkText};

const W: f64 = 1000.0;
const H: f64 = 600.0;
const GAP: f64 = 100.0;

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn nets() -> HashMap<u32, String> {
    (1..=60)
        .map(|i| {
            (
                i,
                if i == 1 {
                    "GND".into()
                } else {
                    format!("NET{i}")
                },
            )
        })
        .collect()
}

fn pin(name: usize, pos: Point, net: u32) -> RawPin {
    RawPin {
        pos,
        drill: 0.0,
        name: name.to_string(),
        pad: (200_000, 100_000, 2),
        pad_angle: 30.0,
        net,
    }
}

/// An eight-pin chip centred on `c`, its pins counter-clockwise as seen from
/// the top, or clockwise for one on the bottom.
fn chip(name: &str, c: Point, bottom: bool, net: u32) -> Part {
    let pins = (0..8).map(|i| {
        let (col, y) = if i < 4 { (i, -40.0) } else { (7 - i, 40.0) };
        let x = col as f64 * 25.0 - 37.5;
        let x = if bottom { -x } else { x };
        pin(i + 1, p(c.x + x, c.y + y), net + i as u32)
    });
    Part {
        spec: PartSpec::new(name, Side::Top),
        pins: pins.collect(),
        silk: vec![vec![c, p(c.x + 10.0, c.y)]],
    }
}

fn poly(pts: &[Point]) -> Vec<(Point, Point)> {
    (0..pts.len())
        .map(|i| (pts[i], pts[(i + 1) % pts.len()]))
        .collect()
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(Point, Point)> {
    poly(&[p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)])
}

/// A board with a corner cut out, so it looks different mirrored.
fn notched() -> Vec<(Point, Point)> {
    poly(&[
        p(0.0, 0.0),
        p(W, 0.0),
        p(W, 400.0),
        p(800.0, 400.0),
        p(800.0, H),
        p(0.0, H),
    ])
}

/// The two sides of one board, both as seen from the top.
struct Board {
    top: Drawing,
    bottom: Drawing,
}

fn board(outline: Vec<(Point, Point)>) -> Board {
    let half = |parts: Vec<Part>| Drawing {
        outline: outline.clone(),
        parts,
        ..Drawing::default()
    };
    Board {
        top: half(vec![
            chip("U1", p(150.0, 120.0), false, 2),
            chip("U2", p(400.0, 200.0), false, 10),
            chip("U3", p(600.0, 480.0), false, 18),
        ]),
        bottom: half(vec![
            chip("U11", p(300.0, 320.0), true, 2),
            chip("U12", p(700.0, 150.0), true, 10),
            chip("U13", p(500.0, 100.0), true, 18),
        ]),
    }
}

impl Board {
    /// Tracks from every pin on the side's outer layer, and one on layer 4.
    fn with_tracks(mut self) -> Board {
        for (half, layer) in [(&mut self.top, 1), (&mut self.bottom, 8)] {
            for pin in half.parts.iter().flat_map(|p| &p.pins) {
                half.tracks.push(track(
                    pin.pos,
                    p(pin.pos.x, pin.pos.y + 15.0),
                    layer,
                    pin.net,
                ));
            }
        }
        self.top
            .tracks
            .push(track(p(50.0, 50.0), p(90.0, 50.0), 4, 5));
        self
    }

    /// Vias, which both halves show.
    fn with_vias(mut self) -> Board {
        for i in 0..12 {
            let via = RawVia {
                pos: p(60.0 + 53.0 * i as f64, 30.0 + 7.0 * (i * i % 11) as f64),
                pad: 20.0,
                drill: 10.0,
                net: 2 + i,
            };
            self.top.vias.push(via.clone());
            self.bottom.vias.push(via);
        }
        self
    }
}

fn track(a: Point, b: Point, layer: u32, net: u32) -> RawTrack {
    RawTrack {
        a,
        b,
        width: 5.0,
        layer,
        net,
        copper: None,
    }
}

/// Draws one half with every position run through `f`.
fn draw(mut d: Drawing, f: impl Fn(Point) -> Point) -> Drawing {
    for (a, b) in &mut d.outline {
        (*a, *b) = (f(*a), f(*b));
    }
    for part in &mut d.parts {
        for pin in &mut part.pins {
            pin.pos = f(pin.pos);
        }
        for q in part.silk.iter_mut().flatten() {
            *q = f(*q);
        }
    }
    for v in &mut d.vias {
        v.pos = f(v.pos);
    }
    for n in &mut d.nails {
        n.pos = f(n.pos);
    }
    for t in &mut d.tracks {
        (t.a, t.b) = (f(t.a), f(t.b));
    }
    d
}

fn join(mut a: Drawing, b: Drawing) -> Drawing {
    a.outline.extend(b.outline);
    a.parts.extend(b.parts);
    a.vias.extend(b.vias);
    a.nails.extend(b.nails);
    a.tracks.extend(b.tracks);
    a.silk.extend(b.silk);
    a
}

/// Bottom drawn to the right, as seen from below.
fn beside(q: Point) -> Point {
    p(2.0 * W + GAP - q.x, q.y)
}

fn part<'a>(d: &'a Drawing, name: &str) -> &'a Part {
    d.parts.iter().find(|p| p.spec.name == name).unwrap()
}

/// Every part of `want` is in `got`, on `side`, with its pins in place after
/// moving the board by `shift`.
fn assert_side(got: &Drawing, want: &Drawing, side: Side, shift: Point) {
    for w in &want.parts {
        let g = part(got, &w.spec.name);
        assert_eq!(g.spec.side, side, "{}", w.spec.name);
        for (a, b) in g.pins.iter().zip(&w.pins) {
            assert!(
                a.pos.distance(b.pos + shift) < 1e-6,
                "{} {:?} {:?}",
                w.spec.name,
                a.pos,
                b.pos + shift
            );
        }
    }
}

fn assert_unfolded(before: Drawing) {
    let mut d = before.clone();
    assert_eq!(fold(&mut d, &nets()), 0);
    assert_eq!(d.outline, before.outline);
    // By position in the list: a panel repeats part names.
    for (a, b) in d.parts.iter().zip(&before.parts) {
        assert_eq!(a.spec.side, Side::Top);
        for (p, q) in a.pins.iter().zip(&b.pins) {
            assert_eq!(p.pos, q.pos, "{}", a.spec.name);
        }
    }
}

#[test]
fn folds_a_bottom_drawn_from_below() {
    let b = board(notched());
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), beside));
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.top, Side::Top, p(0.0, 0.0));
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
    assert_eq!(d.outline, notched(), "one outline is left");
    // The part's drawing and its pads turn over with it.
    let u11 = part(&d, "U11");
    assert!(u11.silk[0][1].distance(p(310.0, 320.0)) < 1e-6);
    assert_eq!(u11.pins[0].pad_angle, -30.0);
    assert_eq!(part(&d, "U1").pins[0].pad_angle, 30.0);
}

#[test]
fn folds_halves_drawn_one_above_the_other() {
    let b = board(notched());
    let below = |q: Point| p(q.x, -GAP - q.y);
    let mut d = join(draw(b.bottom.clone(), below), b.top.clone());
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.top, Side::Top, p(0.0, 0.0));
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
}

#[test]
fn folds_a_bottom_drawn_through_the_board() {
    // The bottom half comes first (on the left): its clockwise chips tell.
    let b = board(notched());
    let right = |q: Point| p(q.x + W + GAP, q.y);
    let mut d = join(b.bottom.clone(), draw(b.top.clone(), right));
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.top, Side::Top, p(W + GAP, 0.0));
    assert_side(&d, &b.bottom, Side::Bottom, p(W + GAP, 0.0));
}

#[test]
fn copper_layers_tell_which_half_is_the_top() {
    // The top is the right half, against the usual layout.
    let b = board(notched()).with_tracks();
    let left = |q: Point| p(-GAP - q.x, q.y);
    let mut d = join(draw(b.bottom.clone(), left), b.top.clone());
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.top, Side::Top, p(0.0, 0.0));
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
}

#[test]
fn tracks_get_their_board_layer() {
    let b = board(notched()).with_tracks();
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), beside));
    // The inner track is drawn in both halves; one copy is kept.
    let inner = track(beside(p(90.0, 50.0)), beside(p(50.0, 50.0)), 4, 5);
    d.tracks.push(inner);
    // Layer 12 never carries a net: not copper.
    d.tracks.push(track(p(10.0, 10.0), p(20.0, 10.0), 12, 0));
    assert_eq!(fold(&mut d, &nets()), 1);
    let on = |l: CopperLayer| d.tracks.iter().filter(|t| t.copper == Some(l)).count();
    assert_eq!(on(CopperLayer::Top), 24);
    assert_eq!(on(CopperLayer::Bottom), 24);
    assert_eq!(on(CopperLayer::Inner(4)), 1);
    assert_eq!(d.tracks.iter().filter(|t| t.copper.is_none()).count(), 1);
    // A bottom track starts at its pin.
    let u11 = part(&d, "U11").pins[0].pos;
    assert!(d
        .tracks
        .iter()
        .any(|t| t.copper == Some(CopperLayer::Bottom) && t.a.distance(u11) < 1e-6));
}

#[test]
fn halves_that_both_draw_layer_1_keep_their_side() {
    let mut b = board(notched()).with_tracks();
    b.bottom.tracks.iter_mut().for_each(|t| t.layer = 1);
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), beside));
    assert_eq!(fold(&mut d, &nets()), 1);
    let on = |l: CopperLayer| d.tracks.iter().filter(|t| t.copper == Some(l)).count();
    assert_eq!(on(CopperLayer::Top), 24);
    assert_eq!(on(CopperLayer::Bottom), 24);
}

#[test]
fn unfolded_tracks_show_with_the_pins_they_end_on() {
    let b = board(notched()).with_tracks();
    let mut d = b.bottom.clone();
    d.tracks.extend(b.top.tracks.last().cloned());
    assert_eq!(fold(&mut d, &nets()), 0);
    assert!(d.tracks[..24]
        .iter()
        .all(|t| t.copper == Some(CopperLayer::Top)));
    assert_eq!(d.tracks[24].copper, Some(CopperLayer::Inner(4)));
}

#[test]
fn shared_vias_settle_a_plain_rectangle_and_are_kept_once() {
    let mut b = board(rect(0.0, 0.0, W, H)).with_vias();
    // No chip whose pin order could tell.
    for part in b.top.parts.iter_mut().chain(&mut b.bottom.parts) {
        part.pins.truncate(2);
    }
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), beside));
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
    assert_eq!(d.vias.len(), 12);
}

#[test]
fn pin_order_settles_a_plain_rectangle() {
    let b = board(rect(0.0, 0.0, W, H));
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), beside));
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
}

#[test]
fn a_file_drawn_wholly_mirrored_is_turned_round() {
    let b = board(notched());
    let sheet = join(b.top.clone(), draw(b.bottom.clone(), beside));
    let mut d = draw(sheet, |q| p(-q.x, q.y));
    assert_eq!(fold(&mut d, &nets()), 1);
    // Right way round again: which half is called the top is only a layout
    // convention here, but its chips must count counter-clockwise.
    for part in &d.parts {
        let want = if part.spec.side == Side::Top { 1 } else { -1 };
        assert_eq!(winding(part), want, "{}", part.spec.name);
    }
}

#[test]
fn silkscreen_and_test_pads_follow_their_half() {
    let b = board(notched());
    let mut bottom = b.bottom.clone();
    bottom.nails.push(RawNail {
        probe: 3,
        pos: p(200.0, 500.0),
        side: Side::Top,
        net: 2,
    });
    let mut d = join(b.top.clone(), draw(bottom, beside));
    d.silk.push(Silk {
        side: Side::Top,
        part: None,
        width: 0.0,
        kind: SilkKind::Text(SilkText {
            text: "REV A".into(),
            position: beside(p(700.0, 300.0)),
            height: 20.0,
            rotation: 90.0,
            mirrored: false,
        }),
    });
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_eq!(d.nails[0].side, Side::Bottom);
    assert!(d.nails[0].pos.distance(p(200.0, 500.0)) < 1e-6);
    assert_eq!(d.silk[0].side, Side::Bottom);
    let SilkKind::Text(t) = &d.silk[0].kind else {
        panic!()
    };
    assert!(t.position.distance(p(700.0, 300.0)) < 1e-6);
    assert!(t.mirrored);
    assert_eq!(t.rotation, 270.0);
}

#[test]
fn a_drawing_frame_is_not_board_edge() {
    let b = board(notched());
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), beside));
    d.outline
        .extend(rect(-200.0, -200.0, 2.0 * W + GAP + 200.0, H + 200.0));
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
    assert_eq!(d.outline, notched());
}

#[test]
fn halves_that_share_an_edge_are_split_there() {
    let b = board(rect(0.0, 0.0, W, H)).with_tracks();
    let touching = |q: Point| p(2.0 * W - q.x, q.y);
    let mut d = join(b.top.clone(), draw(b.bottom.clone(), touching));
    d.outline = rect(0.0, 0.0, 2.0 * W, H);
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.top, Side::Top, p(0.0, 0.0));
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
    // The shared edge closes the outline of the folded board.
    let paths = crate::bvr::chain_segments(d.outline.clone());
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].first(), paths[0].last());
    assert!(d
        .outline
        .iter()
        .flat_map(|(a, b)| [a, b])
        .all(|q| q.x <= W + 1e-6));
}

#[test]
fn a_shared_edge_works_with_the_top_on_the_right() {
    let b = board(rect(0.0, 0.0, W, H)).with_tracks();
    let mut d = join(draw(b.bottom.clone(), |q| p(-q.x, q.y)), b.top.clone());
    d.outline = rect(-W, 0.0, W, H);
    assert_eq!(fold(&mut d, &nets()), 1);
    assert_side(&d, &b.top, Side::Top, p(0.0, 0.0));
    assert_side(&d, &b.bottom, Side::Bottom, p(0.0, 0.0));
    let paths = crate::bvr::chain_segments(d.outline.clone());
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].first(), paths[0].last());
    assert!(paths[0].iter().all(|q| q.x >= -1e-6));
}

#[test]
fn two_boards_in_one_file_each_fold() {
    let one = board(notched());
    let mut two = board(rect(0.0, 0.0, 500.0, 900.0));
    for (i, part) in two
        .top
        .parts
        .iter_mut()
        .chain(&mut two.bottom.parts)
        .enumerate()
    {
        let at = p(60.0 + 60.0 * i as f64, 120.0 + 110.0 * i as f64);
        *part = chip(&format!("U{}", 50 + i), at, i >= 3, 30 + (i as u32 % 3) * 8);
    }
    let up = |q: Point| p(q.x, q.y + 2000.0);
    let mut d = join(
        join(one.top.clone(), draw(one.bottom.clone(), beside)),
        join(
            draw(two.top.clone(), up),
            draw(two.bottom.clone(), |q| up(p(2.0 * 500.0 + GAP - q.x, q.y))),
        ),
    );
    assert_eq!(fold(&mut d, &nets()), 2);
    assert_side(&d, &one.bottom, Side::Bottom, p(0.0, 0.0));
    assert_side(&d, &two.top, Side::Top, p(0.0, 2000.0));
    assert_side(&d, &two.bottom, Side::Bottom, p(0.0, 2000.0));
}

#[test]
fn one_board_stays_as_it_is() {
    assert_unfolded(board(notched()).top);
    // Mirror-symmetric, with tracks and vias, but still one board.
    let b = board(rect(0.0, 0.0, W, H)).with_tracks().with_vias();
    assert_unfolded(b.top);
}

#[test]
fn a_panel_of_two_equal_boards_is_not_folded() {
    let b = board(notched());
    assert_unfolded(join(
        b.top.clone(),
        draw(b.top.clone(), |q| p(q.x + W + GAP, q.y)),
    ));
}

#[test]
fn boards_that_share_no_nets_are_not_folded() {
    let mut b = board(notched());
    for pin in b.bottom.parts.iter_mut().flat_map(|p| &mut p.pins) {
        pin.net += 30;
    }
    assert_unfolded(join(b.top.clone(), draw(b.bottom.clone(), beside)));
}

#[test]
fn halves_of_different_size_are_not_folded() {
    let mut b = board(notched());
    b.bottom.outline = rect(0.0, 0.0, W - 20.0, H);
    assert_unfolded(join(b.top.clone(), draw(b.bottom.clone(), beside)));
}

#[test]
fn a_rectangle_with_no_other_evidence_is_not_folded() {
    let mut b = board(rect(0.0, 0.0, W, H));
    for part in b.top.parts.iter_mut().chain(&mut b.bottom.parts) {
        part.pins.truncate(2);
    }
    assert_unfolded(join(b.top.clone(), draw(b.bottom.clone(), beside)));
}

#[test]
fn winding_needs_a_ring_of_pins() {
    assert_eq!(winding(&chip("U1", p(0.0, 0.0), false, 2)), 1);
    assert_eq!(winding(&chip("U1", p(0.0, 0.0), true, 2)), -1);
    let mut row = chip("J1", p(0.0, 0.0), false, 2);
    for (i, pin) in row.pins.iter_mut().enumerate() {
        pin.pos = p(i as f64 * 20.0, 0.0);
    }
    assert_eq!(winding(&row), 0);
    let mut zigzag = row.clone();
    for (i, pin) in zigzag.pins.iter_mut().enumerate() {
        pin.pos.y = if i % 2 == 0 { 0.0 } else { 40.0 };
    }
    assert_eq!(winding(&zigzag), 0);
    let mut two = chip("R1", p(0.0, 0.0), false, 2);
    two.pins.truncate(2);
    assert_eq!(winding(&two), 0);
}

/// Draws a real board the way XZZ files do: the top as it is, the bottom put
/// to the right by `f`. Vias are in both halves.
fn sheet(b: &freebv_core::Board, copper: bool, f: impl Fn(Point) -> Point) -> Drawing {
    let half = |side: Side| {
        let id = |n: Option<freebv_core::NetId>| n.map_or(0, |n| n.0 + 1);
        let parts = b.parts.iter().filter(|p| p.side == side);
        let tracks = b.tracks.iter().filter(|t| match t.layer {
            CopperLayer::Bottom => side == Side::Bottom,
            _ => side == Side::Top,
        });
        Drawing {
            outline: b
                .outline
                .iter()
                .flat_map(|path| path.windows(2).map(|w| (w[0], w[1])))
                .collect(),
            parts: parts
                .map(|part| Part {
                    spec: PartSpec::new(part.name.clone(), Side::Top),
                    pins: part
                        .pins
                        .iter()
                        .map(|&i| {
                            let q = b.pin(i);
                            RawPin {
                                pos: q.position,
                                drill: q.drill.unwrap_or(0.0),
                                name: q.number.clone(),
                                pad: (0, 0, 0),
                                pad_angle: 0.0,
                                net: id(q.net),
                            }
                        })
                        .collect(),
                    silk: Vec::new(),
                })
                .collect(),
            vias: b
                .vias
                .iter()
                .map(|v| RawVia {
                    pos: v.position,
                    pad: 20.0,
                    drill: 10.0,
                    net: id(v.net),
                })
                .collect(),
            tracks: tracks
                .filter(|_| copper)
                .map(|t| {
                    let layer = match t.layer {
                        CopperLayer::Top => 1,
                        CopperLayer::Bottom => 10,
                        CopperLayer::Inner(n) => u32::from(n) + 1,
                    };
                    track(t.start, t.end, layer, id(t.net))
                })
                .collect(),
            ..Drawing::default()
        }
    };
    join(half(Side::Top), draw(half(Side::Bottom), f))
}

/// Real boards, redrawn as XZZ sheets, come back exactly as they were.
#[test]
fn real_boards_fold_back_together() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/");
    for file in [
        "kicad/meadow-f7-micro.kicad_pcb",
        "kicad/whitequark-example.kicad_pcb",
        "easyeda-pro/yuzuki-chameleon.epro",
    ] {
        let b = crate::load_path(std::path::Path::new(&format!("{root}{file}")))
            .unwrap()
            .board;
        let nets: HashMap<u32, String> = (1..).zip(b.nets.iter().map(|n| n.name.clone())).collect();
        let r = Rect::from_points(b.outline.iter().flatten().copied()).unwrap();
        let gap = 150.0;
        for (copper, vias, mirror) in [
            (true, true, true),
            (true, true, false),
            (false, false, true),
            (false, false, false),
        ] {
            let what = format!("{file} copper {copper} vias {vias} mirror {mirror}");
            let mut d = sheet(&b, copper, |q| {
                if mirror {
                    p(2.0 * r.max.x + gap - q.x, q.y)
                } else {
                    p(q.x + r.width() + gap, q.y)
                }
            });
            if !vias {
                d.vias.clear();
            }
            let before = d.clone();
            let n = fold(&mut d, &nets);
            if n == 0 {
                // Allowed only without copper and vias, and then untouched.
                assert!(!copper, "{what}");
                assert_eq!(d.outline, before.outline, "{what}");
                continue;
            }
            for part in &d.parts {
                let want = b.part(b.find_part(&part.spec.name).unwrap());
                if b.parts.iter().filter(|q| q.name == want.name).count() > 1 {
                    continue;
                }
                assert_eq!(part.spec.side, want.side, "{what} {}", want.name);
                for (a, &i) in part.pins.iter().zip(&want.pins) {
                    let off = a.pos.distance(b.pin(i).position);
                    assert!(off < 0.01, "{what} {} is off by {off}", want.name);
                }
            }
            if vias {
                assert!(d.vias.len() <= b.vias.len(), "{what}");
            }
            for t in &d.tracks {
                let on = |l| b.tracks.iter().any(|q| q.layer == l);
                let layer = t.copper.unwrap();
                assert!(layer.is_inner() || on(layer), "{what}");
            }
            let count = |l| d.tracks.iter().filter(|t| t.copper == Some(l)).count();
            if copper {
                assert!(count(CopperLayer::Top) > 0 && count(CopperLayer::Bottom) > 0);
            }
        }
    }
}
