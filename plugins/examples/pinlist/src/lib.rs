//! Pin list: an example format plugin for FreeBV.
//!
//! Reads a tiny made-up text format, one pin per line:
//!
//! ```text
//! FREEBV-PINLIST 1
//! # part,side,pin,x,y,net
//! U1,top,1,100,200,VCC
//! U1,top,2,150,200,GND
//! ```
//!
//! Coordinates are in mils; `side` is `top` or `bottom`; an empty net means
//! not connected.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "format",
});

use exports::freebv::plugin::format_plugin::Guest;
use freebv::plugin::types::{Board, Part, Pin, Point, Side};

const MAGIC: &[u8] = b"FREEBV-PINLIST 1";

struct PinList;

impl Guest for PinList {
    fn sniff(_id: String, head: Vec<u8>) -> bool {
        head.starts_with(MAGIC)
    }

    fn parse(_id: String, data: Vec<u8>) -> Result<Board, String> {
        let text = std::str::from_utf8(&data).map_err(|_| "file is not UTF-8".to_string())?;
        let mut lines = text.lines().enumerate();
        match lines.next() {
            Some((_, l)) if l.trim_end().as_bytes() == MAGIC => {}
            _ => return Err("missing FREEBV-PINLIST 1 header".into()),
        }
        let mut board = Board {
            outline: Vec::new(),
            parts: Vec::new(),
            pins: Vec::new(),
            vias: Vec::new(),
        };
        for (n, line) in lines {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split(',').map(str::trim).collect();
            let [part, side, pin, x, y, net] = f[..] else {
                return Err(format!("line {}: expected 6 fields", n + 1));
            };
            let side = match side {
                "top" => Side::Top,
                "bottom" => Side::Bottom,
                _ => return Err(format!("line {}: side must be top or bottom", n + 1)),
            };
            let num = |s: &str| {
                s.parse::<f64>()
                    .map_err(|_| format!("line {}: {s:?} is not a number", n + 1))
            };
            let position = Point {
                x: num(x)?,
                y: num(y)?,
            };
            let idx = match board.parts.iter().position(|p| p.name == part) {
                Some(i) => i,
                None => {
                    board.parts.push(Part {
                        name: part.into(),
                        side,
                        through_hole: false,
                        origin: None,
                        rotation: None,
                        value: None,
                        package: None,
                        outline: Vec::new(),
                    });
                    board.parts.len() - 1
                }
            };
            board.pins.push(Pin {
                part: idx as u32,
                number: pin.into(),
                name: None,
                position,
                side,
                net: (!net.is_empty()).then(|| net.into()),
                radius: None,
                shape: None,
                drill: None,
            });
        }
        Ok(board)
    }
}

export!(PinList);
