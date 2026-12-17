//! Diode-mode values that come in the board file (XZZ boards from repair
//! communities carry them), as opposed to the user's own readings in
//! `readings_ui.rs`. Everything that shows them says "file" so the two are
//! not confused.

use freebv_core::{Board, DiodeValue, NetId};
use freebv_store::Quantity;

/// `342 mV`, `1.050 V` or `OL`, as user diode readings are written.
pub fn text(d: DiodeValue) -> String {
    match d {
        DiodeValue::Millivolts(mv) => Quantity::Diode.format(f64::from(mv) / 1000.0),
        DiodeValue::Open => "OL".into(),
    }
}

/// The short form drawn next to a pin on the board: `342` or `OL`.
pub fn board_label(d: DiodeValue) -> String {
    d.to_string()
}

/// How many pins carry a file diode value.
pub fn pin_count(board: &Board) -> usize {
    board.pins.iter().filter(|p| p.diode.is_some()).count()
}

/// The board summary line, `Diode values in the file: 3712 pins`.
pub fn board_line(pins: usize) -> Option<String> {
    match pins {
        0 => None,
        1 => Some("Diode values in the file: 1 pin".into()),
        n => Some(format!("Diode values in the file: {n} pins")),
    }
}

/// What the toggle command says it did.
pub fn toggle_message(on: bool, pins: usize) -> String {
    match (on, pins) {
        (false, _) => "Diode values from the file: hidden".into(),
        (true, 0) => "Diode values from the file: shown (this board has none)".into(),
        (true, _) => "Diode values from the file: shown (zoom in on the pins)".into(),
    }
}

/// One line about a net's file diode values, or `None` when its pins
/// have none: `Diode (file): 342 mV on 3 of 5 pins`, or a range when
/// they differ.
pub fn net_summary(board: &Board, net: NetId) -> Option<String> {
    let pins = &board.net(net).pins;
    let values: Vec<DiodeValue> = pins.iter().filter_map(|&p| board.pin(p).diode).collect();
    if values.is_empty() {
        return None;
    }
    let mv: Vec<u32> = values
        .iter()
        .filter_map(|v| match v {
            DiodeValue::Millivolts(m) => Some(*m),
            DiodeValue::Open => None,
        })
        .collect();
    let open = values.len() - mv.len();
    let mut what = match (mv.iter().min(), mv.iter().max()) {
        (Some(&lo), Some(&hi)) if lo == hi => text(DiodeValue::Millivolts(lo)),
        (Some(&lo), Some(&hi)) => format!(
            "{} to {}",
            text(DiodeValue::Millivolts(lo)),
            text(DiodeValue::Millivolts(hi))
        ),
        _ => String::new(),
    };
    if open > 0 {
        if !what.is_empty() {
            what.push_str(", ");
        }
        what.push_str(&if mv.is_empty() {
            "OL".to_string()
        } else {
            format!("{open} OL")
        });
    }
    Some(format!(
        "Diode (file): {what} on {} of {} pins",
        values.len(),
        pins.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec, Point, Side};

    #[test]
    fn formats_like_user_readings() {
        assert_eq!(text(DiodeValue::Millivolts(342)), "342 mV");
        assert_eq!(text(DiodeValue::Millivolts(1050)), "1.050 V");
        assert_eq!(text(DiodeValue::Open), "OL");
        assert_eq!(board_label(DiodeValue::Millivolts(342)), "342");
        assert_eq!(board_label(DiodeValue::Open), "OL");
    }

    #[test]
    fn net_summaries() {
        let mut b = BoardBuilder::new();
        let u1 = b.add_part(PartSpec::new("U1", Side::Top));
        let mut pin = |n: &str, net: &str, x: f64| {
            b.add_pin(u1, PinSpec::at(Point::new(x, 0.0)).number(n).net(net))
        };
        let a1 = pin("1", "A", 0.0);
        let a2 = pin("2", "A", 10.0);
        let _a3 = pin("3", "A", 20.0);
        let b1 = pin("4", "B", 30.0);
        let b2 = pin("5", "B", 40.0);
        let _c = pin("6", "C", 50.0);
        b.pin_mut(a1).diode = Some(DiodeValue::Millivolts(340));
        b.pin_mut(a2).diode = Some(DiodeValue::Millivolts(420));
        b.pin_mut(b1).diode = Some(DiodeValue::Millivolts(500));
        b.pin_mut(b2).diode = Some(DiodeValue::Open);
        let board = b.finish();
        let net = |n: &str| board.find_net(n).unwrap();
        assert_eq!(pin_count(&board), 4);
        assert_eq!(
            net_summary(&board, net("A")).unwrap(),
            "Diode (file): 340 mV to 420 mV on 2 of 3 pins"
        );
        assert_eq!(
            net_summary(&board, net("B")).unwrap(),
            "Diode (file): 500 mV, 1 OL on 2 of 2 pins"
        );
        assert_eq!(net_summary(&board, net("C")), None);
    }
}
