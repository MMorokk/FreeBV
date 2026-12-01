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
    assert_eq!(loaded.format, format, "{rel}");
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
];

#[test]
fn sample_counts() {
    for &(rel, format, parts, pins, nets) in EXPECTED {
        let Some(b) = load(rel, format) else { continue };
        let s = b.summary();
        assert_eq!((s.parts, s.pins, s.nets), (parts, pins, nets), "{rel}");
        assert!(
            !b.outline_is_generated,
            "{rel}: expected an outline in the file"
        );
    }
}

/// Every pin should land on or near the board outline's bounding box.
#[test]
fn pins_inside_outline() {
    for &(rel, format, ..) in EXPECTED {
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

/// (file, vias, silkscreen items) for the GenCAD samples.
const GENCAD_EXTRAS: &[(&str, usize, usize)] = &[
    ("gencad/flypi.cad", 12, 528),
    ("gencad/hexberry-v-20q100.cad", 230, 643),
    ("gencad/meadow-f7-micro.cad", 493, 398),
    ("gencad/stackchan-m5-pantilt.cad", 0, 90),
];

/// GenCAD samples carry pad shapes, vias and silkscreen. Pads must be the
/// right way round: a pad turned the wrong way on a fine-pitch part covers
/// its neighbours' centres.
#[test]
fn gencad_pads_vias_silkscreen() {
    for &(rel, vias, silk) in GENCAD_EXTRAS {
        let Some(b) = load(rel, Format::GenCad) else {
            continue;
        };
        assert_eq!((b.vias.len(), b.silkscreen.len()), (vias, silk), "{rel}");
        assert!(b.vias.iter().all(|v| v.net.is_some()), "{rel}: via net");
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
                // several, castellations) may overlap on purpose.
                let hit = part
                    .pins
                    .iter()
                    .map(|&o| b.pin(o))
                    .any(|o| o.number != pa.number && shape.contains(pa.position, o.position));
                if hit {
                    overlapping.push(format!("{}.{}", part.name, pa.number));
                }
            }
        }
        // hexberry U8: the exposed pad covers paste-only "none" pins.
        assert!(overlapping.len() <= 4, "{rel}: {overlapping:?}");
        // Footprint artwork stays near the board. (Texts are not checked:
        // KiCad exports hidden value texts too, some far off the board.)
        let outline = freebv_core::Rect::from_points(b.outline.iter().flatten().copied())
            .unwrap()
            .expanded(500.0);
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
