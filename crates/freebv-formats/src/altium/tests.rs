use super::*;
use crate::cfb::synth::storages;

fn block(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

fn props(lists: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for l in lists {
        block(&mut out, &[l.as_bytes(), &[0]].concat());
    }
    out
}

fn mils(out: &mut Vec<u8>, values: &[f64]) {
    for v in values {
        out.extend_from_slice(&((v * UNITS) as i32).to_le_bytes());
    }
}

fn head(layer: u8, net: u16, polygon: u16, component: u16) -> Vec<u8> {
    let mut out = vec![layer, 0x0c, 0];
    for v in [net, polygon, component] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[0xff; 4]);
    out
}

struct TestPad {
    number: &'static str,
    layer: u8,
    net: u16,
    component: u16,
    at: [f64; 2],
    size: [f64; 2],
    hole: f64,
    shape: u8,
    rotation: f64,
    plated: bool,
    /// Rounding in percent and hole offset.
    extra: Option<(u8, [f64; 2])>,
}

const PAD: TestPad = TestPad {
    number: "1",
    layer: LAYER_TOP,
    net: 0,
    component: 0,
    at: [0.0, 0.0],
    size: [40.0, 20.0],
    hole: 0.0,
    shape: 2,
    rotation: 0.0,
    plated: true,
    extra: None,
};

fn pads(list: &[TestPad]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in list {
        out.push(REC_PAD);
        let name = [&[p.number.len() as u8], p.number.as_bytes()].concat();
        block(&mut out, &name);
        for _ in 0..3 {
            block(&mut out, &[0]);
        }
        let mut main = head(p.layer, p.net, NONE, p.component);
        mils(&mut main, &p.at);
        for _ in 0..3 {
            mils(&mut main, &p.size);
        }
        mils(&mut main, &[p.hole]);
        main.extend_from_slice(&[p.shape; 3]);
        main.extend_from_slice(&p.rotation.to_le_bytes());
        main.extend_from_slice(&[u8::from(p.plated), 0, 0]);
        main.resize(114, 0);
        block(&mut out, &main);
        let mut extra = Vec::new();
        if let Some((rounding, offset)) = p.extra {
            extra.resize(596, 0);
            let mut at = Vec::new();
            mils(&mut at, &offset);
            extra[275..279].copy_from_slice(&at[..4]);
            extra[403..407].copy_from_slice(&at[4..]);
            extra[532] = 9;
            extra[564] = rounding;
        }
        block(&mut out, &extra);
    }
    out
}

fn text(component: u16, designator: bool, comment: bool, index: u32, plain: &str) -> Vec<u8> {
    let mut main = head(LAYER_TOP_OVERLAY, NONE, NONE, component);
    mils(&mut main, &[5.0, 6.0, 30.0]);
    main.extend_from_slice(&[0; 2]);
    main.extend_from_slice(&90f64.to_le_bytes());
    main.extend_from_slice(&[0; 5]);
    main.extend_from_slice(&[u8::from(comment), u8::from(designator)]);
    main.resize(115, 0);
    main.extend_from_slice(&index.to_le_bytes());
    main.resize(137, 0);
    let mut out = vec![REC_TEXT];
    block(&mut out, &main);
    block(&mut out, &[&[plain.len() as u8], plain.as_bytes()].concat());
    out
}

/// A small board: U1 on top (its schematic calls it U9), J1 through the
/// board, R1 on the bottom.
pub fn sample() -> Vec<u8> {
    let board = "|ORIGINX=0mil|LAYER1NEXT=3|LAYER3NEXT=39|LAYER39NEXT=32|LAYER32NEXT=0\
        |KIND0=0|VX0=0mil|VY0=0mil|KIND1=0|VX1=1000mil|VY1=0mil\
        |KIND2=1|VX2=1000mil|VY2=400mil|CX2=900mil|CY2=400mil|R2=100mil|SA2=0|EA2=90\
        |KIND3=0|VX3=0mil|VY3=12.7mm";
    let tracks = [
        (LAYER_TOP, 0, NONE, NONE),
        (3, 1, NONE, NONE),
        (LAYER_BOTTOM, 1, NONE, NONE),
        (LAYER_TOP, NONE, 0, NONE), // line of a hatched pour
        (39, 0, NONE, NONE),        // where a plane has no copper
        (LAYER_TOP_OVERLAY, NONE, NONE, 0),
        (57, NONE, NONE, NONE), // mechanical layer
    ]
    .into_iter()
    .flat_map(|(layer, net, polygon, component)| {
        let mut main = head(layer, net, polygon, component);
        mils(&mut main, &[100.0, 100.0, 200.0, 100.0, 8.0]);
        main.extend_from_slice(&[0; 12]);
        let mut out = vec![REC_TRACK];
        block(&mut out, &main);
        out
    })
    .collect();
    let mut arc = head(LAYER_TOP, 0, NONE, NONE);
    mils(&mut arc, &[300.0, 300.0, 50.0]);
    arc.extend_from_slice(&270f64.to_le_bytes());
    arc.extend_from_slice(&0f64.to_le_bytes());
    mils(&mut arc, &[8.0]);
    let mut arcs = vec![REC_ARC];
    block(&mut arcs, &arc);
    let mut vias = Vec::new();
    for ends in [[1, 32], [1, 3], [39, 3], [1, 57]] {
        let mut via = head(LAYER_MULTI, 0, NONE, NONE);
        mils(&mut via, &[300.0, 100.0, 20.0, 10.0]);
        via.extend_from_slice(&ends);
        vias.push(REC_VIA);
        block(&mut vias, &via);
    }
    let mut wide = 7u32.to_le_bytes().to_vec();
    let units: Vec<u8> = "4,7 kΩ\0"
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    block(&mut wide, &units);
    let texts = [
        text(0, true, false, 99, "U1"),
        text(2, false, true, 7, "4,7 k?"),
        text(NONE, false, false, 99, "REV A"),
        text(NONE, false, false, 99, ".Layer_Name"),
    ];
    let mut cutout = head(LAYER_MULTI, NONE, NONE, NONE);
    cutout.extend_from_slice(&[0; 5]);
    block(&mut cutout, b"|KIND=0|ISBOARDCUTOUT=TRUE\0");
    cutout.extend_from_slice(&3u32.to_le_bytes());
    for v in [400.0, 200.0, 450.0, 200.0, 450.0, 250.0] {
        cutout.extend_from_slice(&f64::to_le_bytes(v * UNITS));
    }
    let mut regions = vec![REC_REGION];
    block(&mut regions, &cutout);
    let square = |a: f64, b: f64| [a, a, b, a, b, b, a, b];
    for (layer, kind, net) in [
        (3, 0, NONE),              // takes the net of its pour
        (LAYER_BOTTOM, 0, 1),      // has its own
        (LAYER_TOP, 1, 1),         // keeps pours away
        (LAYER_TOP_OVERLAY, 0, 1), // artwork
    ] {
        let mut region = head(layer, net, 1, NONE);
        region.push(0);
        region.extend_from_slice(&1u16.to_le_bytes());
        region.extend_from_slice(&[0; 2]);
        block(
            &mut region,
            format!("|KIND={kind}|ISBOARDCUTOUT=FALSE\0").as_bytes(),
        );
        for path in [square(100.0, 300.0), square(150.0, 200.0)] {
            region.extend_from_slice(&4u32.to_le_bytes());
            for v in path {
                region.extend_from_slice(&f64::to_le_bytes(v * UNITS));
            }
        }
        regions.push(REC_REGION);
        block(&mut regions, &region);
    }
    let mut fill = head(LAYER_TOP, 0, NONE, NONE);
    mils(&mut fill, &[100.0, 100.0, 140.0, 120.0]);
    fill.extend_from_slice(&90f64.to_le_bytes());
    let mut fills = vec![REC_FILL];
    block(&mut fills, &fill);
    storages(&[
        ("Board6", props(&[board])),
        (
            "Components6",
            props(&[
                "|LAYER=TOP|X=100mil|Y=100mil|ROTATION=360|SOURCEDESIGNATOR=U9|PATTERN=C:\\lib\\SO8",
                "|LAYER=TOP|X=500mil|Y=100mil|SOURCEDESIGNATOR=J1",
                "|LAYER=BOTTOM|X=700mil|Y=100mil|ROTATION=90|SOURCEDESIGNATOR=R1",
                "|LAYER=TOP|SOURCEDESIGNATOR=LOGO",
            ]),
        ),
        (
            "Nets6",
            props(&[
                "|NAME=GND",
                "|NAME=R\\S\\T\\",
                "|NAME=C\\S\\",
                "|NAME=CS",
                "|NAME=?|%UTF8%NAME=µC",
            ]),
        ),
        (
            "Pads6",
            pads(&[
                TestPad { at: [100.0, 100.0], rotation: 90.0, ..PAD },
                TestPad { number: "2", at: [150.0, 100.0], net: 1, shape: 1, extra: Some((25, [0.0; 2])), ..PAD },
                TestPad { number: "3", at: [200.0, 100.0], net: 4, shape: 1, ..PAD },
                TestPad { layer: LAYER_MULTI, component: 1, at: [500.0, 100.0], hole: 30.0, size: [60.0; 2], shape: 1, net: 2, ..PAD },
                TestPad { number: "2", layer: LAYER_MULTI, component: 1, at: [600.0, 100.0], hole: 30.0, extra: Some((0, [10.0, 0.0])), net: 3, rotation: 90.0, ..PAD },
                TestPad { number: "", layer: LAYER_MULTI, component: 1, at: [650.0, 100.0], hole: 99.0, plated: false, net: NONE, ..PAD },
                TestPad { layer: LAYER_BOTTOM, component: 2, at: [700.0, 100.0], ..PAD },
                TestPad { layer: LAYER_BOTTOM, component: NONE, at: [800.0, 100.0], net: 1, ..PAD },
                TestPad { layer: LAYER_MULTI, component: NONE, at: [900.0, 100.0], hole: 20.0, ..PAD },
                TestPad { layer: 57, at: [100.0, 100.0], ..PAD }, // not on copper
            ]),
        ),
        ("Tracks6", tracks),
        ("Arcs6", arcs),
        ("Vias6", vias),
        ("WideStrings6", wide),
        ("Texts6", texts.concat()),
        ("Regions6", regions),
        ("Fills6", fills),
        ("Polygons6", props(&["|LAYER=TOP|NET=1", "|LAYER=MID2|NET=0"])),
    ])
}

#[test]
fn reads_parts_pins_and_nets() {
    let file = sample();
    assert_eq!(crate::detect(&file), Some(Format::Altium));
    let b = parse(&file).unwrap();
    b.validate().unwrap();
    // LOGO has no pads.
    let names: Vec<_> = b.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["U1", "J1", "R1"]);
    let u1 = &b.parts[0];
    assert_eq!(u1.package.as_deref(), Some("SO8"));
    assert_eq!((u1.rotation, u1.mount), (Some(0.0), Mount::Smd));
    assert_eq!(b.parts[1].mount, Mount::ThroughHole);
    assert_eq!(b.parts[2].side, Side::Bottom);
    assert_eq!(b.parts[2].value.as_deref(), Some("4,7 kΩ"));
    let nets: Vec<Vec<_>> = (b.parts.iter())
        .map(|p| p.pins.iter().map(|&p| b.pin_net_name(p).unwrap()).collect())
        .collect();
    // The bar goes from RST, but stays on CS: another net has that name.
    assert_eq!(
        nets,
        [vec!["GND", "RST", "µC"], vec!["C\\S\\", "CS"], vec!["GND"]]
    );
    let sides: Vec<_> = b.pins.iter().map(|p| p.side).collect();
    assert_eq!(sides[..3], [Side::Top; 3]);
    assert_eq!(sides[3..], [Side::Both, Side::Both, Side::Bottom]);
    assert_eq!(b.pins[3].drill, Some(30.0));
    // The free pads: a test pad and a plated hole.
    assert_eq!((b.nails.len(), b.nails[0].side), (1, Side::Bottom));
    assert_eq!(b.vias[0].position, Point::new(900.0, 100.0));
}

#[test]
fn reads_pad_shapes() {
    let b = parse(&sample()).unwrap();
    let shape = |i: usize| b.pins[i].shape.clone().unwrap();
    let (width, height) = (40.0, 20.0);
    let rect = |rotation| PadShape::Rect {
        width,
        height,
        rotation,
    };
    assert_eq!(shape(0), rect(90.0));
    assert_eq!(shape(1), rect(0.0), "rounded rectangle");
    assert_eq!(
        shape(2),
        PadShape::Oval {
            width,
            height,
            rotation: 0.0
        }
    );
    assert_eq!(shape(3), PadShape::Circle { radius: 30.0 });
    // The hole is off centre, and turned with the pad.
    let at = b.pins[4].position;
    assert!(shape(4).contains(at, at + Point::new(0.0, 29.0)));
    assert!(!shape(4).contains(at, at + Point::new(0.0, -11.0)));
}

#[test]
fn reads_copper_silkscreen_and_outline() {
    let b = parse(&sample()).unwrap();
    let straight: Vec<_> = b.tracks[..4].iter().map(|t| t.layer).collect();
    assert_eq!(
        straight,
        [
            CopperLayer::Top,
            CopperLayer::Inner(1),
            CopperLayer::Bottom,
            CopperLayer::Top
        ]
    );
    let name = |net: Option<freebv_core::NetId>| net.map(|n| b.net(n).name.as_str());
    assert_eq!(name(b.tracks[3].net), Some("RST"), "the net of its pour");
    // The arc turns from straight down to the right.
    let arc = &b.tracks[4..];
    assert!(arc[0].start.distance(Point::new(300.0, 250.0)) < 1e-6);
    assert!(arc[arc.len() - 1].end.distance(Point::new(350.0, 300.0)) < 1e-6);
    // Through, blind and buried; the last one is not on copper.
    let vias: Vec<_> = b.vias[1..].iter().map(|v| (v.side, v.layers)).collect();
    let inner = CopperLayer::Inner;
    assert_eq!(
        vias,
        [
            (Side::Both, None),
            (Side::Top, Some((CopperLayer::Top, inner(1)))),
            (Side::Both, Some((inner(1), inner(2)))),
        ]
    );
    assert!(b.vias[3].is_buried());
    assert_eq!(
        (b.vias[1].radius, b.vias[1].drill),
        (Some(10.0), Some(10.0))
    );

    assert!(!b.outline_is_generated);
    assert_eq!(b.outline.len(), 2, "edge and cutout");
    let edge = freebv_core::Rect::from_points(b.outline[0].iter().copied()).unwrap();
    assert!(edge.min.distance(Point::new(0.0, 0.0)) < 1e-6);
    assert!(edge.max.distance(Point::new(1000.0, 500.0)) < 1e-6);
    let path = &b.outline[0];
    assert_eq!(path[0], path[path.len() - 1]);

    let texts: Vec<_> = (b.silkscreen.iter())
        .filter_map(|s| match &s.kind {
            SilkKind::Text(t) => Some((t.text.as_str(), s.part)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, [("U1", Some(PartId(0))), ("REV A", None)]);
    assert_eq!(b.silkscreen.len(), 3);
}

#[test]
fn reads_copper_areas() {
    let b = parse(&sample()).unwrap();
    let pours: Vec<_> = (b.pours.iter())
        .map(|p| (p.layer, b.net(p.net.unwrap()).name.as_str(), p.holes.len()))
        .collect();
    assert_eq!(
        pours,
        [
            (CopperLayer::Inner(1), "GND", 1),
            (CopperLayer::Bottom, "RST", 1),
            (CopperLayer::Top, "GND", 0),
        ]
    );
    let p = Point::new;
    assert_eq!(b.pours[0].outline[2], p(300.0, 300.0));
    assert_eq!(b.pours[0].holes[0][0], p(150.0, 150.0));
    // 40 x 20, turned upright.
    let fill = freebv_core::Rect::from_points(b.pours[2].outline.iter().copied()).unwrap();
    assert!(fill.min.distance(p(110.0, 90.0)) < 1e-6);
    assert!(fill.max.distance(p(130.0, 130.0)) < 1e-6);
}

#[test]
fn damaged_files_fail_cleanly() {
    let file = sample();
    for at in (0..file.len()).step_by(13) {
        let _ = crate::load(&file[..at]);
        let mut bad = file.clone();
        bad[at] ^= 0xa5;
        let _ = crate::load(&bad);
    }
    let short = storages(&[
        ("Board6", props(&["|VX0=0mil"])),
        ("Pads6", vec![REC_PAD, 9, 0, 0, 0, 1]),
    ]);
    let e = parse(&short).unwrap_err().to_string();
    assert!(e.contains("Pads6 record 1 is cut short"), "{e}");
    // Schematics are compound files too.
    assert_eq!(crate::detect(&storages(&[("FileHeader", vec![1])])), None);
}
