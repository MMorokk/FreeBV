use super::*;
use freebv_core::{CopperLayer, Mount, PadShape, PartId, Point, Side, SilkKind};

/// Every version with a layout of its own, and its first word.
const VERSIONS: [(u16, u32); 12] = [
    (160, 0x0013_0001),
    (161, 0x0013_0200),
    (162, 0x0013_0400),
    (164, 0x0013_0c03),
    (165, 0x0013_1003),
    (166, 0x0013_1503),
    (172, 0x0014_0400),
    (174, 0x0014_0e00),
    (175, 0x0014_1502),
    (180, 0x0015_0000),
    (181, 0x0015_0200),
    (190, 0x0016_0100),
];

/// Writes an Allegro file block by block.
struct Writer {
    ver: u16,
    blocks: Vec<u8>,
    strings: Vec<u8>,
    string_count: u32,
}

/// A piece of a block: words that are always there, or only from or
/// before a version.
enum W<'a> {
    All(&'a [u32]),
    From(u16, &'a [u32]),
    Until(u16, &'a [u32]),
}
use W::*;

const Z: [u32; 32] = [0; 32];

fn mil(v: i32) -> u32 {
    (v * 100) as u32
}

impl Writer {
    fn block(&mut self, kind: u8, head: [u8; 3], parts: &[W]) {
        self.blocks.push(kind);
        self.blocks.extend(head);
        for p in parts {
            let words = match p {
                All(w) => w,
                From(v, w) if self.ver >= *v => w,
                Until(v, w) if self.ver < *v => w,
                _ => continue,
            };
            for w in *words {
                self.blocks.extend(w.to_le_bytes());
            }
        }
    }

    fn string(&mut self, key: u32, text: &str) {
        self.strings.extend(key.to_le_bytes());
        self.strings.extend(text.as_bytes());
        self.strings.push(0);
        while self.strings.len() % 4 != 0 {
            self.strings.push(0);
        }
        self.string_count += 1;
    }

    fn line(&mut self, key: u32, next: u32, width: i32, a: [i32; 2], b: [i32; 2]) {
        let ends = [mil(width), mil(a[0]), mil(a[1]), mil(b[0]), mil(b[1])];
        self.block(
            0x15,
            [0; 3],
            &[All(&[key, next, 0, 0]), From(172, &[0]), All(&ends)],
        );
    }

    fn arc(&mut self, key: u32, clockwise: bool, a: [i32; 2], b: [i32; 2], center: [f64; 2]) {
        let mut words = vec![mil(8), mil(a[0]), mil(a[1]), mil(b[0]), mil(b[1])];
        for v in [center[0] * 100.0, center[1] * 100.0, 0.0] {
            let bits = v.to_bits();
            words.extend([(bits >> 32) as u32, bits as u32]);
        }
        words.extend([0; 4]);
        self.block(
            0x01,
            [0, 0, if clockwise { 0x40 } else { 0 }],
            &[All(&[key, 0, 0, 0]), From(172, &[0]), All(&words)],
        );
    }

    fn drawing(&mut self, key: u32, next: u32, layer: [u8; 2], line: u32) {
        self.block(
            0x14,
            [0, layer[0], layer[1]],
            &[All(&[key, next, 0, 0]), From(172, &[0]), All(&[line, 0, 0])],
        );
    }

    fn text(&mut self, key: u32, next: u32, layer: [u8; 2], text: &str) {
        let string = key + 0x1000;
        // Font 1, right aligned, not mirrored.
        let font = [u32::from_le_bytes([1, 0, 1, 0])];
        self.block(
            0x30,
            [0, layer[0], layer[1]],
            &[
                All(&[key, next]),
                From(172, &[0, 0]),
                From(172, &font),
                From(172, &[0]),
                From(174, &[0]),
                All(&[string]),
                From(172, &[0]),
                Until(172, &[0]),
                Until(172, &font),
                From(172, &[0]),
                All(&[mil(100), mil(200), 0, 90_000]),
                Until(172, &[0]),
                From(181, &[0]),
            ],
        );
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let size = bytes.len() as u32;
        bytes.resize(bytes.len().div_ceil(4) * 4, 0);
        let words: Vec<u32> = (bytes.chunks(4))
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        self.block(
            0x31,
            [0; 3],
            &[
                All(&[string, 0, 0, 0, size << 16]),
                From(174, &[0]),
                All(&words),
            ],
        );
    }

    /// A pad stack with the same figure on each of its layers: the first
    /// one, and how many.
    fn stack(&mut self, key: u32, span: [u8; 2], hole: i32, figure: [i32; 7]) {
        let layers = u32::from(span[1]);
        let [kind, w, h, corner, x, y, shape] = figure;
        let holes = [mil(hole)];
        let plated = hole > 0;
        self.block(
            0x1c,
            [0, 1, span[0]],
            &[
                All(&[key, 0, 0]),
                Until(172, &holes),
                Until(172, &Z[..5]),
                Until(172, &[u32::from(plated) << 8, 0, layers << 16]),
                Until(172, &Z[..8]),
                From(172, &Z[..3]),
                From(172, &[if plated { 0x20 << 16 } else { 0 }]),
                From(172, &[0, 0, 0, layers, 0, 0, 0, 0]),
                From(172, &holes),
                From(172, &Z[..10]),
                From(172, &Z[..21]),
                From(180, &Z[..8]),
            ],
        );
        if (165..172).contains(&self.ver) {
            self.blocks.extend([0; 4]);
        }
        let old = self.ver < 172;
        let fixed = match self.ver {
            0..=164 => 10,
            165..=171 => 11,
            _ => 21,
        };
        let group = if old { 3 } else { 4 };
        let count = fixed + layers * group;
        for i in 0..count {
            let pad = i >= fixed && (i - fixed) % group == 2;
            // Give the other figures a shape too: they must not be taken.
            let kind = if pad { kind as u32 } else { 2 };
            let mut words = vec![kind];
            words.extend((!old).then_some(0));
            words.extend([mil(w), mil(h)]);
            words.extend((!old).then_some(mil(corner)));
            words.extend([mil(x), mil(y)]);
            words.extend((!old).then_some(0));
            words.push(shape as u32);
            words.extend((old && i + 1 < count).then_some(0));
            for w in words {
                self.blocks.extend(w.to_le_bytes());
            }
        }
        self.blocks.extend(vec![0; if old { 32 } else { 40 }]);
    }

    #[allow(clippy::too_many_arguments)]
    fn part(&mut self, key: u32, next: u32, at: [i32; 2], rot: u32, bottom: bool, links: [u32; 4]) {
        let [component, graphic, pad, text] = links;
        self.block(
            0x2d,
            [0, u8::from(bottom), 0],
            &[
                All(&[key, next]),
                From(172, &[0]),
                Until(172, &[component]),
                All(&[0]),
                From(172, &[0]),
                All(&[0, rot, mil(at[0]), mil(at[1])]),
                From(172, &[component]),
                All(&[graphic, pad, text, 0, 0, 0, 0]),
            ],
        );
    }

    /// A placed pad and its definition at `key + 0x1000`.
    fn pad(&mut self, key: u32, next: u32, net: u32, number: u32, pin: u32, place: [i32; 4]) {
        let [x, y, rot, stack] = place;
        self.block(
            0x32,
            [0; 3],
            &[
                All(&[key, 0, net, 0]),
                From(172, &[0]),
                All(&[next, 0, 0, key + 0x1000, 0, 0, pin, 0]),
                From(172, &[0]),
                All(&Z[..6]),
            ],
        );
        self.block(
            0x0d,
            [0; 3],
            &[
                All(&[key + 0x1000, number, 0]),
                From(174, &[0]),
                All(&[mil(x), mil(y), stack as u32, 0]),
                From(172, &[0]),
                All(&[0, (rot * 1000) as u32]),
            ],
        );
    }

    fn component(&mut self, key: u32, next: u32, refdes: u32) {
        self.block(
            0x07,
            [0; 3],
            &[
                All(&[key, next]),
                From(172, &Z[..3]),
                All(&[0]),
                Until(172, &[0]),
                All(&[refdes, 0, 0, 0, 0]),
            ],
        );
    }

    fn shape(&mut self, key: u32, next: u32, layer: [u8; 2], hole: u32, line: u32) {
        self.block(
            0x28,
            [0, layer[0], layer[1]],
            &[
                All(&[key, next, 0, 0]),
                From(172, &[0, 0]),
                All(&[0, 0, hole, line, 0]),
                Until(172, &[0]),
                All(&[0, 0]),
                From(172, &[0]),
                All(&Z[..4]),
            ],
        );
    }

    fn hole(&mut self, key: u32, next: u32, shape: u32, line: u32) {
        self.block(
            0x34,
            [0; 3],
            &[
                All(&[key, next, shape]),
                From(172, &[0]),
                All(&[0, line, 0, 0]),
            ],
        );
    }

    fn track(&mut self, key: u32, next: u32, layer: [u8; 2], line: u32) {
        self.block(
            0x05,
            [0, layer[0], layer[1]],
            &[
                All(&[key, next]),
                All(&Z[..9]),
                From(172, &[0, 0]),
                All(&[line, 0, 0]),
            ],
        );
    }

    fn via(&mut self, key: u32, next: u32, at: [i32; 2], stack: u32) {
        self.block(
            0x33,
            [0; 3],
            &[
                All(&[key, next, 0, 0]),
                From(172, &[0]),
                All(&[0]),
                From(172, &[0]),
                All(&[mil(at[0]), mil(at[1]), 0, stack]),
                All(&Z[..8]),
            ],
        );
    }

    /// Puts the header in front. `lists` are first keys by place.
    fn finish(self, magic: u32, lists: &[(usize, u32)]) -> Vec<u8> {
        let mut h = vec![0u32; 0x1200 / 4];
        h[0] = magic;
        h[2] = 1;
        h[6] = 0x000a_0d0a;
        let v18 = self.ver >= 180;
        let lists_at = if v18 { 0x60 } else { 0x3c } / 4;
        for i in 0..23 {
            h[lists_at + 2 * i] = 0xffff_0000 + i as u32;
        }
        for &(i, first) in lists {
            h[lists_at + 2 * i + 1] = first;
        }
        let units = match self.ver {
            0..=179 => 0x180,
            180 => 0x18c,
            _ => 0x1ac,
        } / 4;
        h[units] = 1;
        h[if v18 { 13 } else { units + 5 }] = self.string_count;
        let divisor = units + if v18 { 3 } else { 6 } + 53;
        h[divisor] = 100;
        let layers = divisor + 1 + if self.ver >= 181 { 102 } else { 110 };
        h[layers + 2 * 6 + 1] = COPPER_LAYERS;
        let mut out: Vec<u8> = h.iter().flat_map(|w| w.to_le_bytes()).collect();
        out.extend(self.strings);
        out.extend(self.blocks);
        out.extend([0; 64]);
        out
    }
}

const COPPER_LAYERS: u32 = 0x100;

/// A four layer board: U1 on top, J1 through the board, R1 on the bottom
/// turned by 90 degrees.
pub fn sample(ver: u16, magic: u32) -> Vec<u8> {
    let mut w = Writer {
        ver,
        blocks: Vec::new(),
        strings: Vec::new(),
        string_count: 0,
    };
    let names = [
        "GND", "SDA", "U1", "J1", "R1", "1", "2", "SO8", "HDR", "R0402", "VCC_IN",
    ];
    for (i, n) in names.iter().enumerate() {
        w.string(i as u32 + 1, n);
    }

    let layers = if ver < 165 { 9 } else { 3 } * 4;
    w.block(
        0x2a,
        [0, 4, 0],
        &[
            From(174, &[0]),
            All(&vec![0; layers]),
            All(&[COPPER_LAYERS]),
        ],
    );
    // Font 1: 40 high, 30 wide.
    w.block(
        0x36,
        [0, 8, 0],
        &[
            All(&[0x101, 0]),
            From(172, &[0]),
            All(&[1, 1, 0, 0]),
            From(174, &[0]),
            All(&[0, 0, mil(40), mil(30)]),
            From(174, if ver < 190 { &[0] } else { &[] }),
            All(&Z[..4]),
            From(172, &Z[..8]),
        ],
    );
    // Blocks nobody asks for have to be passed over.
    w.block(0x21, [0; 3], &[All(&[20, 0x102, 7, 7])]);
    w.block(
        0x3b,
        [0; 3],
        &[
            All(&[5]),
            All(&Z),
            All(&Z[..10]),
            From(172, &[0]),
            All(&[7, 7]),
        ],
    );

    // Nets, with their copper.
    for (key, next, name, copper) in [(0x200, 0x201, 1, 0x210), (0x201, 0, 2, 0x211)] {
        w.block(
            0x1b,
            [0; 3],
            &[
                All(&[key, next, name, 0]),
                From(172, &[0]),
                All(&[0, copper]),
                All(&Z[..7]),
            ],
        );
    }
    w.block(
        0x04,
        [0; 3],
        &[All(&[0x210, 0x200, 0x200, 0x220]), From(174, &[0])],
    );
    w.block(
        0x04,
        [0; 3],
        &[All(&[0x211, 0x201, 0x201, 0x222]), From(174, &[0])],
    );
    w.track(0x220, 0x221, [6, 0], 0x230);
    w.line(0x230, 0x231, 8, [0, 0], [100, 0]);
    w.arc(0x231, true, [100, 0], [150, -50], [100.0, -50.0]);
    w.via(0x221, 0x210, [150, -50], 0x302);
    w.track(0x222, 0x223, [6, 2], 0x232);
    w.line(0x232, 0, 6, [0, 50], [10, 50]);
    w.track(0x223, 0x224, [6, 3], 0x233);
    w.line(0x233, 0, 6, [0, 60], [10, 60]);
    // Not copper: a void in a plane.
    w.track(0x224, 0x225, [0x14, 0], 0x233);
    // A pour with two openings, as poured and as drawn.
    w.shape(0x225, 0x226, [6, 1], 0x240, 0x234);
    w.shape(0x226, 0x227, [0x15, 1], 0, 0x234);
    w.line(0x234, 0x235, 0, [0, 0], [90, 0]);
    w.line(0x235, 0x236, 0, [90, 0], [0, 90]);
    w.line(0x236, 0x225, 0, [0, 90], [0, 0]);
    w.hole(0x240, 0x241, 0x225, 0x242);
    w.arc(0x242, false, [30, 20], [30, 20], [20.0, 20.0]);
    w.hole(0x241, 0, 0x225, 0x243);
    w.line(0x243, 0x244, 0, [40, 10], [50, 10]);
    w.line(0x244, 0x245, 0, [50, 10], [40, 20]);
    w.line(0x245, 0x241, 0, [40, 20], [40, 10]);
    w.via(0x227, 0x211, [160, -50], 0x304);

    // Pads: rounded rectangle off its pin, hole, blind via, drawn shape.
    w.stack(0x300, [0, 1], 0, [0x1b, 40, 20, 5, 10, 0, 0]);
    w.stack(0x301, [0, 4], 30, [2, 60, 60, 0, 0, 0, 0]);
    w.stack(0x302, [0, 2], 8, [2, 16, 16, 0, 0, 0, 0]);
    w.stack(0x303, [0, 1], 0, [0x16, 1, 1, 0, 0, 0, 0x310]);
    w.stack(0x304, [1, 2], 8, [2, 16, 16, 0, 0, 0, 0]);
    w.shape(0x310, 0, [0; 2], 0, 0x311);
    w.line(0x311, 0x312, 0, [0, 0], [30, 0]);
    w.line(0x312, 0x313, 0, [30, 0], [0, 10]);
    w.line(0x313, 0x310, 0, [0, 10], [0, 0]);

    // Components: a kind with a value, and its one component.
    w.block(
        0x06,
        [0; 3],
        &[All(&[0x400, 0, 0, 0, 0x410, 0, 0, 0x401]), From(172, &[0])],
    );
    let ohm = u32::from_le_bytes(*b"10k\0");
    w.block(
        0x03,
        [0, 2, 0],
        &[
            All(&[0x401, 0x400]),
            From(172, &[0]),
            All(&[4 << 16 | 0x68]),
            From(172, &[0]),
            All(&[ohm]),
        ],
    );
    w.component(0x410, 0x400, 5);
    w.component(0x411, 0, 3);
    w.component(0x412, 0, 4);

    // Footprints and the parts that use them.
    for (key, next, name, part) in [
        (0x500, 0x501, 8, 0x510),
        (0x501, 0x502, 9, 0x511),
        (0x502, 0, 10, 0x512),
    ] {
        w.block(
            0x2b,
            [0; 3],
            &[
                All(&[key, name, 0, 0, 0, 0, 0, next, part]),
                All(&Z[..7]),
                From(164, &[0]),
                From(172, &[0]),
            ],
        );
    }
    w.part(
        0x510,
        0x500,
        [100, 100],
        0,
        false,
        [0x411, 0x700, 0x600, 0x710],
    );
    w.part(0x511, 0x501, [500, 100], 0, false, [0x412, 0, 0x610, 0]);
    w.part(0x512, 0x502, [700, 100], 90_000, true, [0x410, 0, 0x620, 0]);
    w.pad(0x600, 0x601, 0x210, 6, 0x640, [0, 0, 0, 0x300]);
    w.pad(0x601, 0x602, 0x211, 7, 0, [50, 0, 0, 0x303]);
    w.pad(0x602, 0x510, 0, 0, 0, [90, 0, 0, 0x300]);
    w.pad(0x610, 0x511, 0x210, 6, 0, [0, 0, 0, 0x301]);
    w.pad(0x620, 0x621, 0x210, 6, 0, [-20, 5, 0, 0x300]);
    w.pad(0x621, 0x512, 0x211, 7, 0, [20, 5, 0, 0x300]);
    w.block(
        0x08,
        [0; 3],
        &[
            All(&[0x640]),
            From(172, &[0]),
            Until(172, &[0]),
            All(&[0]),
            From(172, &[0]),
            All(&[0x641]),
            From(172, &[0]),
            All(&[0]),
        ],
    );
    w.block(
        0x11,
        [0; 3],
        &[All(&[0x641, 11, 0]), From(174, &[0]), All(&[0, 0])],
    );
    w.drawing(0x700, 0x510, [9, 0xf7], 0x701);
    w.line(0x701, 0x700, 5, [90, 90], [110, 90]);
    w.text(0x710, 0x711, [0x0d, 0xfb], "U1");
    w.text(0x711, 0x712, [2, 0xfd], "val*");
    w.text(0x712, 0x510, [2, 0xfd], "PCA9548");

    // Board: outline as a rectangle, twice an edge, and silkscreen text.
    w.block(
        0x24,
        [0, 1, 0xfd],
        &[
            All(&[0x800, 0, 0, 0]),
            From(172, &[0]),
            All(&[mil(-50), mil(-100), mil(900), mil(300), 0, 0, 0, 0]),
        ],
    );
    w.drawing(0x810, 0x820, [1, 0xfd], 0x811);
    w.line(0x811, 0x810, 0, [-50, -100], [900, -100]);
    // A slot.
    w.drawing(0x820, 0, [1, 0xfd], 0x821);
    w.line(0x821, 0x822, 0, [300, 200], [350, 200]);
    w.line(0x822, 0x823, 0, [350, 200], [350, 250]);
    w.line(0x823, 0x820, 0, [350, 250], [300, 200]);
    w.text(0x830, 0, [1, 0xf0], "REV A");

    let lists = [
        (1, 0x400),
        (4, 0x810),
        (5, 0x200),
        (7, 0x800),
        (9, 0x500),
        (10, 0x830),
    ];
    w.finish(magic, &lists)
}

#[test]
fn reads_every_version() {
    for (ver, magic) in VERSIONS {
        let bytes = sample(ver, magic);
        assert_eq!(crate::detect(&bytes), Some(Format::AllegroBrd), "{ver}");
        let b = parse(&bytes).unwrap_or_else(|e| panic!("{ver}: {e}"));
        b.validate().unwrap();
        check(&b, ver);
    }
}

fn check(b: &Board, ver: u16) {
    let parts: Vec<_> = (b.parts.iter())
        .map(|p| (p.name.as_str(), p.package.as_deref(), p.value.as_deref()))
        .collect();
    assert_eq!(
        parts,
        [
            ("U1", Some("SO8"), Some("PCA9548")),
            ("J1", Some("HDR"), None),
            ("R1", Some("R0402"), Some("10k")),
        ],
        "{ver}"
    );
    assert_eq!(b.parts[1].mount, Mount::ThroughHole);
    assert_eq!(b.parts[2].side, Side::Bottom);
    let pins: Vec<_> = (b.pins.iter())
        .map(|p| {
            let net = p.net.map(|n| b.net(n).name.as_str());
            let at = (p.position.x.round() as i32, p.position.y.round() as i32);
            (p.number.as_str(), net, p.side, at)
        })
        .collect();
    assert_eq!(
        pins,
        [
            ("1", Some("GND"), Side::Top, (100, 100)),
            ("2", Some("SDA"), Side::Top, (150, 100)),
            ("MP", None, Side::Top, (190, 100)),
            ("1", Some("GND"), Side::Both, (500, 100)),
            // Mirrored, then turned.
            ("1", Some("GND"), Side::Bottom, (695, 120)),
            ("2", Some("SDA"), Side::Bottom, (695, 80)),
        ],
        "{ver}"
    );
    assert_eq!(b.pins[0].name.as_deref(), Some("VCC_IN"));
    assert_eq!(b.pins[3].drill, Some(30.0));
    assert_eq!(b.pins[3].shape, Some(PadShape::Circle { radius: 30.0 }));
    // The pad is 40 x 20 around a point 10 to the right of the pin.
    let holds = |i: usize, x: f64, y: f64| {
        let at = b.pins[i].position;
        let shape = b.pins[i].shape.as_ref().unwrap();
        shape.contains(at, at + Point::new(x, y))
    };
    assert!(holds(0, 29.0, 0.0) && !holds(0, -11.0, 0.0), "{ver}");
    assert!(holds(4, 0.0, -29.0) && !holds(4, 0.0, 11.0), "{ver}");
    assert!(holds(1, 5.0, 5.0) && !holds(1, 25.0, 8.0), "{ver}");

    let layer = |l| b.tracks.iter().filter(|t| t.layer == l).count();
    assert!(layer(CopperLayer::Top) > 3, "a line and an arc");
    assert_eq!(layer(CopperLayer::Inner(2)), 1);
    assert_eq!(layer(CopperLayer::Bottom), 1);
    // The arc bulges to the upper right.
    let far = Point::new(100.0 + 50.0 / 2f64.sqrt(), -50.0 + 50.0 / 2f64.sqrt());
    let near = (b.tracks.iter())
        .map(|t| t.start.distance(far).min(t.end.distance(far)))
        .fold(f64::MAX, f64::min);
    assert!(near < 5.0, "{ver}: {near}");
    let via = &b.vias[0];
    let inner = CopperLayer::Inner;
    assert_eq!(via.side, Side::Top, "blind");
    assert_eq!(via.layers, Some((CopperLayer::Top, inner(1))));
    assert_eq!(b.vias.len(), 2);
    assert_eq!(b.vias[1].layers, Some((inner(1), inner(2))), "buried");
    assert_eq!((via.radius, via.drill), (Some(8.0), Some(8.0)));

    assert_eq!(b.pours.len(), 1, "{ver}: only what was poured");
    let pour = &b.pours[0];
    assert_eq!((pour.layer, pour.net), (inner(1), b.find_net("SDA")));
    assert_eq!((pour.outline.len(), pour.holes.len()), (3, 2));
    let from_centre = |p: &Point| (p.distance(Point::new(20.0, 20.0)) - 10.0).abs();
    assert!(pour.holes[0].len() > 8 && pour.holes[0].iter().all(|p| from_centre(p) < 1e-6));
    assert_eq!(pour.holes[1].len(), 3);

    assert!(!b.outline_is_generated);
    assert_eq!(b.outline.len(), 2, "edge and slot");
    assert_eq!(b.outline[0].len(), 5);
    let silk: Vec<_> = (b.silkscreen.iter())
        .map(|s| match &s.kind {
            SilkKind::Text(t) => (t.text.as_str(), s.side, s.part),
            _ => ("", s.side, s.part),
        })
        .collect();
    assert_eq!(
        silk,
        [
            ("U1", Side::Top, Some(PartId(0))),
            ("", Side::Top, Some(PartId(0))),
            ("REV A", Side::Bottom, None),
        ]
    );
    // Right aligned and turned by 90 degrees: the middle is below.
    let SilkKind::Text(t) = &b.silkscreen[0].kind else {
        panic!("not a text");
    };
    assert!(t.position.distance(Point::new(80.0, 170.0)) < 1e-6);
}

#[test]
fn explains_files_it_cannot_read() {
    let good = sample(174, 0x0014_0e00);
    let with = |at: usize, v: u32| {
        let mut b = good.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let e = crate::load(&b).unwrap_err().to_string();
        assert!(e.contains("Allegro"), "{e}");
        e
    };
    assert!(with(0, 0x0012_0a00).contains("before 16.0"));
    assert!(with(0, 0x1000_0201).contains("before 16.0"));
    assert!(with(0, 0x0020_0000).contains("unknown Allegro version"));
    assert!(with(8, 2).contains("footprint drawing"));
    assert!(with(0x180, 9).contains("unit 9"));
    let e = parse(&good[..good.len() - 400]).unwrap_err().to_string();
    assert!(e.contains("damaged block"), "{e}");
    let mut unknown = good.clone();
    let end = unknown.len() - 64;
    unknown[end] = 0x77;
    let e = parse(&unknown).unwrap_err().to_string();
    assert!(e.contains("unknown block 0x77"), "{e}");
}

#[test]
fn damaged_files_fail_cleanly() {
    for (ver, magic) in [(166, 0x0013_1503), (181, 0x0015_0200)] {
        let file = sample(ver, magic);
        for at in (0..file.len()).step_by(if cfg!(debug_assertions) { 29 } else { 1 }) {
            let _ = crate::load(&file[..at]);
            for flip in [0x01, 0xa5] {
                let mut bad = file.clone();
                bad[at] ^= flip;
                let _ = crate::load(&bad);
            }
        }
    }
}
