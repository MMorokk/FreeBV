//! Checks against real sample boards.
//!
//! The samples live in `tests/fixtures/` at the repository root (or wherever
//! `FREEBV_FIXTURES` points). Tests skip with a note when a file is missing,
//! so the suite still passes on a checkout without them.

use std::path::PathBuf;

use freebv_core::{Board, Side};
use freebv_formats::{load_path, Format};

fn fixture(rel: &str) -> Option<PathBuf> {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let p = root.join(rel);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("skipping: fixture {} not found", p.display());
        None
    }
}

fn load(rel: &str, format: Format) -> Option<Board> {
    let loaded = load_path(fixture(rel)?).unwrap_or_else(|e| panic!("{rel}: {e}"));
    assert_eq!(loaded.format, Some(format), "{rel}");
    loaded
        .board
        .validate()
        .unwrap_or_else(|e| panic!("{rel}: {e}"));
    Some(loaded.board)
}

/// (file, format, parts, pins, nets)
const EXPECTED: &[(&str, Format, usize, usize, usize)] = &[
    ("brd/whitequark-example.brd", Format::Brd2, 245, 1130, 251),
    ("brd/mlab-ALTIMET02.brd", Format::Brd2, 17, 50, 7),
    ("brd/thunderfly-TFRPM01.brd", Format::Brd2, 27, 73, 15),
    ("bvr/whitequark-example.bvr", Format::Bvr3, 272, 1149, 251),
    ("bvr/arduino-uno-r3.bvr", Format::Bvr3, 56, 265, 80),
    ("bvr/arduino-nano.bvr", Format::Bvr3, 34, 188, 60),
    (
        "gencad/stackchan-m5-pantilt.cad",
        Format::GenCad,
        15,
        81,
        38,
    ),
    ("gencad/meadow-f7-micro.cad", Format::GenCad, 115, 710, 226),
    (
        "gencad/hexberry-v-20q100.cad",
        Format::GenCad,
        195,
        620,
        127,
    ),
    ("gencad/flypi.cad", Format::GenCad, 47, 158, 57),
    (
        "kicad/whitequark-example.kicad_pcb",
        Format::KiCad,
        264,
        1137,
        251,
    ),
    (
        "kicad/meadow-f7-micro.kicad_pcb",
        Format::KiCad,
        111,
        710,
        226,
    ),
    (
        "kicad/stackchan-m5-pantilt.kicad_pcb",
        Format::KiCad,
        33,
        137,
        41,
    ),
    ("eagle/adafruit-aht20.brd", Format::Eagle, 15, 44, 6),
    ("pads-asc/ClaySight_MK1.asc", Format::Pads, 36, 140, 32),
    ("pads-asc/LCORE_2.asc", Format::Pads, 30, 74, 14),
    ("pads-asc/TMS1mmX19.asc", Format::Pads, 373, 1760, 346),
    ("hyperlynx/LCRDT-Tester.hyp", Format::HyperLynx, 13, 62, 32),
    (
        "hyperlynx/oshw-active-probe-input.hyp",
        Format::HyperLynx,
        16,
        48,
        10,
    ),
    (
        "ipc2581/hexberry-v-20q100.zip",
        Format::Ipc2581,
        193,
        620,
        114,
    ),
    (
        "altium/mini_backplane.PcbDoc",
        Format::Altium,
        241,
        1259,
        200,
    ),
    (
        "allegro/OpenBreath_motor_encoder.brd",
        Format::AllegroBrd,
        12,
        70,
        23,
    ),
    (
        "allegro/qwicc_fpc_interposer.brd",
        Format::AllegroBrd,
        2,
        12,
        4,
    ),
    // Fetched by fetch-external.sh; skipped when not downloaded.
    (
        "external/CutiePi_V2_3.brd",
        Format::AllegroBrd,
        296,
        1072,
        241,
    ),
    (
        "external/BeagleBone-AI.brd",
        Format::AllegroBrd,
        716,
        3137,
        595,
    ),
    (
        "external/CutiePi_V2_3.brd.alg",
        Format::Allegro,
        296,
        1064,
        241,
    ),
    (
        "external/BeagleBone-AI.brd.alg",
        Format::Allegro,
        716,
        3135,
        595,
    ),
    ("eagle/blink1_b1a-binary-v5.brd", Format::Eagle, 13, 41, 14),
    (
        "easyeda-pro/yuzuki-chameleon.epro",
        Format::EasyEdaPro,
        199,
        1149,
        213,
    ),
];

#[test]
fn sample_counts() {
    for &(rel, format, parts, pins, nets) in EXPECTED {
        let Some(b) = load(rel, format) else { continue };
        let s = b.summary();
        assert_eq!((s.parts, s.pins, s.nets), (parts, pins, nets), "{rel}");
        // The Altium HyperLynx export has no board outline.
        assert!(
            !b.outline_is_generated || rel.contains("oshw-active-probe"),
            "{rel}: expected an outline in the file"
        );
    }
}

/// Every pin should land on or near the board outline's bounding box.
#[test]
fn pins_inside_outline() {
    for &(rel, format, ..) in EXPECTED {
        // This PADS design holds a second, unoutlined board beside the
        // outlined one (its parts are routed there, see pads_routes_end_on_pins).
        if rel == "pads-asc/TMS1mmX19.asc" {
            continue;
        }
        let Some(b) = load(rel, format) else { continue };
        let outline = freebv_core::Rect::from_points(b.outline.iter().flatten().copied())
            .unwrap()
            .expanded(200.0);
        let outside = b
            .pins
            .iter()
            .filter(|p| !outline.contains(p.position))
            .count();
        assert_eq!(outside, 0, "{rel}: {outside} pins outside the outline");
    }
}

/// The whitequark example exists as BRD2 and BVR3. Pins of the same part
/// must sit in the same places and on the same nets in both.
#[test]
fn whitequark_brd2_matches_bvr3() {
    let (Some(brd), Some(bvr)) = (
        load("brd/whitequark-example.brd", Format::Brd2),
        load("bvr/whitequark-example.bvr", Format::Bvr3),
    ) else {
        return;
    };
    let mut compared = 0;
    for part in &brd.parts {
        let Some(other) = bvr.find_part(&part.name) else {
            continue;
        };
        let other = bvr.part(other);
        assert_eq!(part.pins.len(), other.pins.len(), "{}", part.name);
        if part.side != Side::Both {
            assert_eq!(part.side, other.side, "{}", part.name);
        }
        for &pa in &part.pins {
            let a = brd.pin(pa);
            let nearest = other
                .pins
                .iter()
                .map(|&pb| (bvr.pin(pb).position.distance(a.position), pb))
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .unwrap();
            assert!(
                nearest.0 < 2.0,
                "{} pin at {:?}: nearest BVR pin {:.1} mil away",
                part.name,
                a.position,
                nearest.0
            );
            assert_eq!(
                brd.pin_net_name(pa),
                bvr.pin_net_name(nearest.1),
                "{} net",
                part.name
            );
            compared += 1;
        }
    }
    assert!(compared > 1000, "only {compared} pins compared");
}

/// (file, format, vias, silkscreen items) for samples from CAD formats.
const CAD_EXTRAS: &[(&str, Format, usize, usize)] = &[
    ("gencad/flypi.cad", Format::GenCad, 12, 528),
    ("gencad/hexberry-v-20q100.cad", Format::GenCad, 230, 643),
    ("gencad/meadow-f7-micro.cad", Format::GenCad, 493, 398),
    ("gencad/stackchan-m5-pantilt.cad", Format::GenCad, 0, 90),
    (
        "kicad/whitequark-example.kicad_pcb",
        Format::KiCad,
        416,
        726,
    ),
    ("kicad/meadow-f7-micro.kicad_pcb", Format::KiCad, 493, 324),
    (
        "kicad/stackchan-m5-pantilt.kicad_pcb",
        Format::KiCad,
        114,
        333,
    ),
    ("eagle/adafruit-aht20.brd", Format::Eagle, 11, 46),
    ("eagle/blink1_b1a-binary-v5.brd", Format::Eagle, 11, 37),
    ("pads-asc/ClaySight_MK1.asc", Format::Pads, 0, 273),
    ("pads-asc/LCORE_2.asc", Format::Pads, 16, 50),
    ("pads-asc/TMS1mmX19.asc", Format::Pads, 0, 1211),
    ("ipc2581/hexberry-v-20q100.zip", Format::Ipc2581, 230, 1132),
    ("altium/mini_backplane.PcbDoc", Format::Altium, 690, 1490),
    (
        "allegro/OpenBreath_motor_encoder.brd",
        Format::AllegroBrd,
        13,
        51,
    ),
    (
        "allegro/qwicc_fpc_interposer.brd",
        Format::AllegroBrd,
        11,
        20,
    ),
    ("external/CutiePi_V2_3.brd", Format::AllegroBrd, 1146, 2425),
    ("external/BeagleBone-AI.brd", Format::AllegroBrd, 1789, 6437),
    ("external/CutiePi_V2_3.brd.alg", Format::Allegro, 1146, 4308),
    (
        "external/BeagleBone-AI.brd.alg",
        Format::Allegro,
        1711,
        1198,
    ),
    (
        "easyeda-pro/yuzuki-chameleon.epro",
        Format::EasyEdaPro,
        660,
        269,
    ),
];

/// CAD samples carry pad shapes, vias and silkscreen. Pads must be the
/// right way round: a pad turned the wrong way on a fine-pitch part covers
/// its neighbours' centres.
#[test]
fn cad_pads_vias_silkscreen() {
    for &(rel, format, vias, silk) in CAD_EXTRAS {
        let Some(b) = load(rel, format) else {
            continue;
        };
        assert_eq!((b.vias.len(), b.silkscreen.len()), (vias, silk), "{rel}");
        // The Altium board's mounting holes are plated, without a net.
        let bare = if format == Format::Altium { 14 } else { 0 };
        let no_net = b.vias.iter().filter(|v| v.net.is_none()).count();
        assert_eq!(no_net, bare, "{rel}: vias without a net");
        let shaped = b.pins.iter().filter(|p| p.shape.is_some()).count();
        assert!(
            shaped * 10 >= b.pins.len() * 9,
            "{rel}: {shaped} shaped pads"
        );
        let mut overlapping = Vec::new();
        for part in &b.parts {
            for &a in &part.pins {
                let pa = b.pin(a);
                let Some(shape) = &pa.shape else { continue };
                // Pads that share a pin number (thermal pads split in
                // several, castellations) or a net (USB-C's doubled ground
                // and power pins) may overlap on purpose.
                let hit = part.pins.iter().map(|&o| b.pin(o)).any(|o| {
                    o.number != pa.number
                        && (o.net != pa.net || o.net.is_none())
                        && shape.contains(pa.position, o.position)
                });
                if hit {
                    overlapping.push(format!("{}.{}", part.name, pa.number));
                }
            }
        }
        // hexberry U8: the exposed pad covers paste-only "none" pins.
        assert!(overlapping.len() <= 4, "{rel}: {overlapping:?}");
        // Footprint artwork stays near the board and its pins. (Texts are
        // not checked: KiCad exports hidden value texts too, some far off
        // the board.)
        let outline = b.bounds().unwrap().expanded(500.0);
        for s in &b.silkscreen {
            let p = match &s.kind {
                freebv_core::SilkKind::Path(p) => p[0],
                freebv_core::SilkKind::Circle { center, .. } => *center,
                freebv_core::SilkKind::Text(_) => continue,
            };
            assert!(outline.contains(p), "{rel}: silkscreen at {p:?}");
        }
    }
}

/// Checks that every pin of `a` has a pin with the same part and number in
/// `b` at the same place (after shifting by the median offset, as exporters
/// move the origin) and on the same net. Returns how many pins matched.
fn assert_same_pins(a: &Board, b: &Board, tolerance: f64, what: &str) -> usize {
    use std::collections::HashMap;
    let mut by_key: HashMap<(&str, &str), Vec<&freebv_core::Pin>> = HashMap::new();
    for pin in &b.pins {
        by_key
            .entry((b.part(pin.part).name.as_str(), pin.number.as_str()))
            .or_default()
            .push(pin);
    }
    fn key<'x>(board: &'x Board, p: &'x freebv_core::Pin) -> (&'x str, &'x str) {
        (board.part(p.part).name.as_str(), p.number.as_str())
    }
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let firsts: Vec<_> = a
        .pins
        .iter()
        .filter_map(|p| Some((p, by_key.get(&key(a, p))?[0])))
        .collect();
    let dx = median(
        firsts
            .iter()
            .map(|(p, q)| q.position.x - p.position.x)
            .collect(),
    );
    let dy = median(
        firsts
            .iter()
            .map(|(p, q)| q.position.y - p.position.y)
            .collect(),
    );
    let net = |board: &Board, p: &freebv_core::Pin| {
        p.net
            .map(|n| board.net(n).name.trim_start_matches('/').to_owned())
    };
    let mut matched = 0;
    for p in &a.pins {
        let Some(cands) = by_key.get(&key(a, p)) else {
            continue;
        };
        let want = freebv_core::Point::new(p.position.x + dx, p.position.y + dy);
        let best = cands
            .iter()
            .min_by(|x, y| {
                x.position
                    .distance(want)
                    .total_cmp(&y.position.distance(want))
            })
            .unwrap();
        let (part, number) = key(a, p);
        assert!(
            best.position.distance(want) <= tolerance,
            "{what}: {part}.{number} is {:.1} mil off",
            best.position.distance(want)
        );
        // Some exporters leave out single-pin nets (KiCad's "unconnected-"
        // nets in IPC-2581); a pin with no net there may have one alone here.
        let lone = p.net.is_none() && best.net.is_some_and(|n| b.net(n).pins.len() == 1);
        if !lone {
            assert_eq!(net(a, p), net(b, best), "{what}: {part}.{number} net");
        }
        matched += 1;
    }
    matched
}

/// The KiCad sources of the whitequark BVR and the Meadow GenCAD give the
/// same pins, in the same places (top and bottom side), on the same nets.
#[test]
fn kicad_matches_its_exports() {
    if let (Some(k), Some(bvr)) = (
        load("kicad/whitequark-example.kicad_pcb", Format::KiCad),
        load("bvr/whitequark-example.bvr", Format::Bvr3),
    ) {
        assert!(k.parts.iter().any(|p| p.side == Side::Bottom));
        // BVR rounds to whole mils.
        let n = assert_same_pins(&k, &bvr, 2.0, "whitequark");
        assert_eq!(n, k.pins.len());
    }
    if let (Some(k), Some(cad)) = (
        load("kicad/meadow-f7-micro.kicad_pcb", Format::KiCad),
        load("gencad/meadow-f7-micro.cad", Format::GenCad),
    ) {
        let n = assert_same_pins(&k, &cad, 0.5, "meadow");
        assert!(n >= 700, "{n}");
    }
}

/// The HEXBERRY IPC-2581 export matches its GenCAD export pin for pin.
#[test]
fn ipc2581_matches_gencad() {
    let (Some(ipc), Some(cad)) = (
        load("ipc2581/hexberry-v-20q100.zip", Format::Ipc2581),
        load("gencad/hexberry-v-20q100.cad", Format::GenCad),
    ) else {
        return;
    };
    let n = assert_same_pins(&ipc, &cad, 0.5, "hexberry");
    assert!(n >= 600, "{n}");
}

/// Allegro's own text extracts of two boards show the same parts, pins,
/// nets and tracks as the binary boards.
#[test]
fn allegro_boards_match_their_extracts() {
    for (rel, min) in [
        ("external/CutiePi_V2_3.brd", 1060),
        ("external/BeagleBone-AI.brd", 3130),
    ] {
        let (Some(alg), Some(brd)) = (
            load(&format!("{rel}.alg"), Format::Allegro),
            load(rel, Format::AllegroBrd),
        ) else {
            continue;
        };
        let n = assert_same_pins(&alg, &brd, 0.01, rel);
        assert!(n >= min, "{rel}: {n}");
        for p in &alg.parts {
            let q = brd.part(brd.find_part(&p.name).unwrap());
            assert_eq!((q.side, q.mount), (p.side, p.mount), "{rel}: {}", p.name);
            assert_eq!(q.package, p.package, "{rel}: {}", p.name);
            let turn = q.rotation.unwrap() - p.rotation.unwrap();
            assert!(
                (turn + 180.0).rem_euclid(360.0) - 180.0 < 0.01,
                "{}",
                p.name
            );
        }
        // Every track piece, by its ends, layer and net.
        let tracks = |b: &Board| {
            let whole = |p: freebv_core::Point| (p.x.round() as i64, p.y.round() as i64);
            (b.tracks.iter())
                .map(|t| {
                    let (s, e) = (whole(t.start), whole(t.end));
                    let net = t.net.map(|n| b.net(n).name.clone());
                    (s.min(e), s.max(e), format!("{:?}", t.layer), net)
                })
                .collect::<std::collections::HashSet<_>>()
        };
        let (have, want) = (tracks(&brd), tracks(&alg));
        let missing = want.difference(&have).count();
        assert_eq!(missing, 0, "{rel}: of {} tracks", want.len());
    }
}

/// Copper pours, their openings, and the area of copper in square mils. The
/// areas were checked against KiCad (Altium) and against the `SHAPE` records
/// of the extracts (Allegro), layer by layer and net by net.
#[test]
fn copper_pours() {
    let area = |path: &[freebv_core::Point]| {
        let next = path.iter().cycle().skip(1);
        let twice: f64 = (path.iter().zip(next))
            .map(|(a, b)| a.x * b.y - b.x * a.y)
            .sum();
        twice.abs() / 2.0
    };
    for (rel, format, pours, holes, copper) in [
        (
            "altium/mini_backplane.PcbDoc",
            Format::Altium,
            12,
            4,
            897_502.0,
        ),
        (
            "external/CutiePi_V2_3.brd",
            Format::AllegroBrd,
            77,
            1363,
            68_198_354.0,
        ),
        (
            "external/BeagleBone-AI.brd",
            Format::AllegroBrd,
            369,
            8233,
            37_936_647.0,
        ),
    ] {
        let Some(b) = load(rel, format) else {
            continue;
        };
        let open = b.pours.iter().map(|p| p.holes.len()).sum::<usize>();
        assert_eq!((b.pours.len(), open), (pours, holes), "{rel}");
        let have: f64 = (b.pours.iter())
            .map(|p| area(&p.outline) - p.holes.iter().map(|h| area(h)).sum::<f64>())
            .sum();
        assert!((have / copper - 1.0).abs() < 1e-3, "{rel}: {have}");
    }
}

/// In PADS files each routed connection names its two pins and starts and
/// ends on them, which checks part placement, rotation and mirroring.
#[test]
fn pads_routes_end_on_pins() {
    for rel in [
        "pads-asc/ClaySight_MK1.asc",
        "pads-asc/LCORE_2.asc",
        "pads-asc/TMS1mmX19.asc",
    ] {
        let Some(b) = load(rel, Format::Pads) else {
            continue;
        };
        let text = std::fs::read_to_string(fixture(rel).unwrap()).unwrap();
        let lines: Vec<Vec<&str>> = text
            .lines()
            .map(|l| l.split_whitespace().collect())
            .collect();
        let is_num = |s: &str| s.parse::<f64>().is_ok();
        let mut in_route = false;
        let (mut ok, mut bottom) = (0, 0);
        for (i, f) in lines.iter().enumerate() {
            let Some(&first) = f.first() else { continue };
            if first.starts_with('*') && first.ends_with('*') && first.len() > 2 {
                if first != "*SIGNAL*" && first != "*REMARK*" {
                    in_route = first == "*ROUTE*";
                }
                continue;
            }
            if !in_route || is_num(first) || f.len() < 2 {
                continue;
            }
            let corners: Vec<freebv_core::Point> = lines[i + 1..]
                .iter()
                .take_while(|l| l.first().is_some_and(|s| is_num(s)))
                .map(|l| {
                    let v = |k: usize| l[k].parse::<f64>().unwrap() / 38100.0;
                    freebv_core::Point::new(v(0), v(1))
                })
                .collect();
            let (Some(&start), Some(&end)) = (corners.first(), corners.last()) else {
                continue;
            };
            for (name, at) in [(f[0], start), (f[1], end)] {
                let (part, pin) = name.rsplit_once('.').unwrap();
                let part = b.find_part(part).unwrap_or_else(|| panic!("{rel}: {part}"));
                let pin = b
                    .find_pin(part, pin)
                    .unwrap_or_else(|| panic!("{rel}: {name}"));
                let d = b.pin(pin).position.distance(at);
                assert!(d < 0.5, "{rel}: {name} is {d:.1} mil from its route");
                ok += 1;
                if b.part(part).side == Side::Bottom {
                    bottom += 1;
                }
            }
        }
        assert!(ok > 100, "{rel}: only {ok} route ends checked");
        if rel.contains("LCORE") {
            assert!(bottom > 20, "{rel}: only {bottom} bottom-side ends");
        }
    }
}

/// Eagle signal wires end on the pads they connect, which checks package
/// placement and rotation. Ground here is a copper pour with few wires.
#[test]
fn eagle_wires_end_on_pins() {
    let rel = "eagle/adafruit-aht20.brd";
    let Some(b) = load(rel, Format::Eagle) else {
        return;
    };
    let text = std::fs::read_to_string(fixture(rel).unwrap()).unwrap();
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(&text, opts).unwrap();
    let mils =
        |n: roxmltree::Node, k: &str| n.attribute(k).unwrap().parse::<f64>().unwrap() / 0.0254;
    let mut checked = 0;
    for sig in doc.descendants().filter(|n| n.has_tag_name("signal")) {
        let name = sig.attribute("name").unwrap();
        if name == "GND" {
            continue;
        }
        let ends: Vec<freebv_core::Point> = sig
            .children()
            .filter(|n| n.has_tag_name("wire"))
            .flat_map(|w| {
                [
                    freebv_core::Point::new(mils(w, "x1"), mils(w, "y1")),
                    freebv_core::Point::new(mils(w, "x2"), mils(w, "y2")),
                ]
            })
            .collect();
        let net = b.find_net(name).unwrap();
        for &pin in &b.net(net).pins {
            let at = b.pin(pin).position;
            let d = ends
                .iter()
                .map(|e| e.distance(at))
                .fold(f64::INFINITY, f64::min);
            assert!(
                d < 2.0,
                "{name}: pin {} is {d:.1} mil from any wire",
                b.pin(pin).number
            );
            checked += 1;
        }
    }
    assert!(checked >= 20, "{checked}");
}

/// Seen from the top, pin numbers of packages run counter-clockwise. A board
/// read with Y the wrong way round shows them clockwise.
#[test]
fn pin_numbers_run_counter_clockwise() {
    for &(rel, format, ..) in EXPECTED {
        let Some(b) = load(rel, format) else { continue };
        let (mut ccw, mut cw) = (0, 0);
        for part in &b.parts {
            let mut pins: Vec<(u32, freebv_core::Point)> = part
                .pins
                .iter()
                .filter_map(|&p| Some((b.pin(p).number.parse().ok()?, b.pin(p).position)))
                .collect();
            if pins.len() < 8 || pins.len() != part.pins.len() {
                continue;
            }
            pins.sort_by_key(|p| p.0);
            let area: f64 = pins
                .iter()
                .zip(pins.iter().cycle().skip(1))
                .map(|((_, a), (_, c))| a.x * c.y - c.x * a.y)
                .sum();
            // Bottom-side parts are seen mirrored.
            let area = if part.side == Side::Bottom {
                -area
            } else {
                area
            };
            if area > 0.0 {
                ccw += 1;
            } else if area < 0.0 {
                cw += 1;
            }
        }
        assert!(
            ccw >= cw,
            "{rel}: {ccw} parts counter-clockwise, {cw} clockwise"
        );
    }
}

/// Copper tracks reach the pads they connect, on the pad's side: checks
/// track coordinates, units and layer numbering against the parts.
#[test]
fn tracks_reach_pins() {
    use freebv_core::CopperLayer;
    let cases: &[(&str, Format)] = &[
        ("kicad/whitequark-example.kicad_pcb", Format::KiCad),
        ("kicad/meadow-f7-micro.kicad_pcb", Format::KiCad),
        ("kicad/stackchan-m5-pantilt.kicad_pcb", Format::KiCad),
        ("eagle/adafruit-aht20.brd", Format::Eagle),
        ("eagle/blink1_b1a-binary-v5.brd", Format::Eagle),
        ("easyeda-pro/yuzuki-chameleon.epro", Format::EasyEdaPro),
        ("hyperlynx/LCRDT-Tester.hyp", Format::HyperLynx),
        ("hyperlynx/oshw-active-probe-input.hyp", Format::HyperLynx),
        ("gencad/meadow-f7-micro.cad", Format::GenCad),
        ("gencad/hexberry-v-20q100.cad", Format::GenCad),
        ("gencad/flypi.cad", Format::GenCad),
        ("pads-asc/ClaySight_MK1.asc", Format::Pads),
        ("pads-asc/LCORE_2.asc", Format::Pads),
        ("altium/mini_backplane.PcbDoc", Format::Altium),
        ("allegro/OpenBreath_motor_encoder.brd", Format::AllegroBrd),
        ("external/CutiePi_V2_3.brd", Format::AllegroBrd),
        ("external/BeagleBone-AI.brd", Format::AllegroBrd),
        ("external/CutiePi_V2_3.brd.alg", Format::Allegro),
        ("external/BeagleBone-AI.brd.alg", Format::Allegro),
    ];
    for &(rel, format) in cases {
        let Some(b) = load(rel, format) else {
            continue;
        };
        assert!(b.tracks.len() > 20, "{rel}: only {} tracks", b.tracks.len());
        let (mut hit, mut total, mut bottom) = (0, 0, 0);
        for pin in &b.pins {
            let Some(net) = pin.net else { continue };
            let tracks = &b.net(net).tracks;
            // Ground mostly reaches its pads through pours and planes.
            if tracks.is_empty() || b.net(net).is_ground() {
                continue;
            }
            total += 1;
            let reach = pin.shape.as_ref().map_or(10.0, |s| s.extent()) + 1.0;
            let reaches = tracks.iter().any(|&i| {
                let t = &b.tracks[i];
                let layer_ok = match pin.side {
                    Side::Top => t.layer == CopperLayer::Top,
                    Side::Bottom => t.layer == CopperLayer::Bottom,
                    Side::Both => true,
                };
                layer_ok
                    && (t.start.distance(pin.position) <= reach + t.width / 2.0
                        || t.end.distance(pin.position) <= reach + t.width / 2.0)
            });
            if reaches {
                hit += 1;
                if pin.side == Side::Bottom {
                    bottom += 1;
                }
            }
        }
        // Some pads connect only through pours or planes.
        assert!(
            hit * 100 >= total * 70,
            "{rel}: {hit} of {total} pins reached by a track"
        );
        let bottom_pins = b.pins.iter().filter(|p| p.side == Side::Bottom).count();
        if bottom_pins > 20 {
            assert!(bottom > 0, "{rel}: no bottom pin reached by a bottom track");
        }
        eprintln!(
            "{rel}: {} tracks, {hit}/{total} pins, {bottom} bottom",
            b.tracks.len()
        );
    }
}
