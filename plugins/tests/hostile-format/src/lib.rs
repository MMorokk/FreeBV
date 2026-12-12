//! A format plugin that misbehaves on purpose, for the host's tests.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "format",
});

use exports::freebv::plugin::format_plugin::Guest;
use freebv::plugin::types::{Board, Part, Pin, Point, Side};

struct Bad;

impl Guest for Bad {
    fn sniff(_id: String, _head: Vec<u8>) -> bool {
        loop {
            std::hint::black_box(());
        }
    }

    fn parse(id: String, _data: Vec<u8>) -> Result<Board, String> {
        let part = Part {
            name: "U1".into(),
            side: Side::Top,
            through_hole: false,
            origin: None,
            rotation: None,
            value: None,
            package: None,
            outline: Vec::new(),
        };
        let pin = |part: u32, x: f64| Pin {
            part,
            number: "1".into(),
            name: None,
            position: Point { x, y: 0.0 },
            side: Side::Top,
            net: None,
            radius: None,
            shape: None,
            drill: None,
        };
        match id.as_str() {
            "nan" => Ok(Board {
                outline: Vec::new(),
                parts: vec![part],
                pins: vec![pin(0, f64::NAN)],
                vias: Vec::new(),
            }),
            "orphan" => Ok(Board {
                outline: Vec::new(),
                parts: vec![part],
                pins: vec![pin(9, 0.0)],
                vias: Vec::new(),
            }),
            _ => loop {
                std::hint::black_box(());
            },
        }
    }
}

export!(Bad);
