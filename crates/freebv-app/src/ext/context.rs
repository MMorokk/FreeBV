//! A plain-data view of the board and the selection, for things that read
//! the board without the app's internals: plugin `board.read` calls and the
//! planned AI help's tools. Everything is by name and in mils, and
//! serialisable to JSON.

use serde::Serialize;

use crate::scene::Scene;

use super::SelectionInfo;

/// Counts and the file, for a first look at the board.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BoardOverview {
    pub file: String,
    pub format: String,
    pub parts: usize,
    pub pins: usize,
    pub nets: usize,
}

/// A part and what its pins connect to.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PartView {
    pub name: String,
    pub value: Option<String>,
    pub package: Option<String>,
    pub side: freebv_core::Side,
    /// Pin number, pin name, net name.
    pub pins: Vec<(String, Option<String>, Option<String>)>,
}

/// A net and the parts on it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetView {
    pub name: String,
    pub ground: bool,
    /// Part name and pin number, in pin order.
    pub pins: Vec<(String, String)>,
}

pub fn overview(scene: &Scene) -> BoardOverview {
    let b = &scene.board;
    BoardOverview {
        file: scene.file_name(),
        format: scene.format.clone(),
        parts: b.parts.len(),
        pins: b.pins.len(),
        nets: b.nets.len(),
    }
}

pub fn part(scene: &Scene, name: &str) -> Option<PartView> {
    let b = &scene.board;
    let p = b.part(b.find_part(name)?);
    Some(PartView {
        name: p.name.clone(),
        value: p.value.clone(),
        package: p.package.clone(),
        side: p.side,
        pins: (p.pins.iter())
            .map(|&id| {
                let pin = b.pin(id);
                let net = pin.net.map(|n| b.net(n).name.clone());
                (pin.number.clone(), pin.name.clone(), net)
            })
            .collect(),
    })
}

pub fn net(scene: &Scene, name: &str) -> Option<NetView> {
    let b = &scene.board;
    let n = b.net(b.find_net(name)?);
    Some(NetView {
        name: n.name.clone(),
        ground: n.is_ground(),
        pins: (n.pins.iter())
            .map(|&id| {
                let pin = b.pin(id);
                (b.part(pin.part).name.clone(), pin.number.clone())
            })
            .collect(),
    })
}

/// The selection with its parts and net spelled out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelectionView {
    pub net: Option<NetView>,
    pub pin: Option<(String, String)>,
    pub parts: Vec<PartView>,
}

pub fn selection(scene: &Scene, sel: &SelectionInfo) -> SelectionView {
    SelectionView {
        net: sel.net.as_deref().and_then(|n| net(scene, n)),
        pin: sel.pin.clone(),
        parts: (sel.parts.iter()).filter_map(|p| part(scene, p)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec, Side};

    #[test]
    fn views_by_name() {
        let mut b = BoardBuilder::new();
        let r1 = b.add_part(PartSpec::new("R1", Side::Top));
        b.add_pin(
            r1,
            PinSpec {
                net: Some("VCC".into()),
                ..Default::default()
            },
        );
        b.add_pin(r1, PinSpec::default());
        let scene = Scene::new(b.finish(), "x.brd".into(), "Testlink BRD");
        assert_eq!(overview(&scene).parts, 1);
        let p = part(&scene, "R1").unwrap();
        assert_eq!(p.pins[0].2.as_deref(), Some("VCC"));
        assert_eq!(p.pins[1].2, None);
        assert_eq!(
            net(&scene, "VCC").unwrap().pins,
            vec![("R1".into(), "1".into())]
        );
        let sel = SelectionInfo {
            net: Some("VCC".into()),
            parts: vec!["R1".into(), "nope".into()],
            ..Default::default()
        };
        let v = selection(&scene, &sel);
        assert_eq!(v.parts.len(), 1);
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(json["net"]["name"], "VCC");
    }
}
