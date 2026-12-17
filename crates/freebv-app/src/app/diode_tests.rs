//! Diode values from the board file: Inspector, tooltips' text, the board
//! labels and their toggle.

use super::*;
use egui::{Event, RawInput};
use freebv_core::{BoardBuilder, DiodeValue, PartSpec, PinSpec};

/// U1 with three pins: 342 mV and OL on net A, nothing on net B.
fn diode_scene() -> Scene {
    let mut b = BoardBuilder::new();
    let u1 = b.add_part(PartSpec::new("U1", Side::Top));
    let p1 = b.add_pin(u1, PinSpec::at(Point::new(0.0, 0.0)).net("A"));
    let p2 = b.add_pin(u1, PinSpec::at(Point::new(100.0, 0.0)).net("A"));
    b.add_pin(u1, PinSpec::at(Point::new(200.0, 0.0)).net("B"));
    b.pin_mut(p1).diode = Some(DiodeValue::Millivolts(342));
    b.pin_mut(p2).diode = Some(DiodeValue::Open);
    Scene::new(b.finish(), "diodes.pcb".into(), "test")
}

fn app_with(scene: Scene) -> FreeBv {
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.install(scene, [None, None]);
    // Labels at any zoom, so the test does not depend on the fitted size.
    app.settings.reading_label_px = 0.0;
    app
}

/// Runs one frame and returns every text painted.
fn frame_texts(ctx: &egui::Context, app: &mut FreeBv, events: Vec<Event>) -> Vec<String> {
    let raw = RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(1280.0, 800.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.show(ui));
    out.textures_delta.clear();
    let mut texts = Vec::new();
    fn walk(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    for c in &out.shapes {
        walk(&c.shape, &mut texts);
    }
    texts
}

fn has(texts: &[String], want: &str) -> bool {
    texts.iter().any(|t| t.contains(want))
}

#[test]
fn inspector_shows_file_diode_values() {
    let ctx = egui::Context::default();
    let mut app = app_with(diode_scene());
    assert_eq!(app.scene.as_ref().unwrap().diode_pins, 2);
    let pin = PinId(0);
    app.actions.push(Action::SelectPin(pin));
    // Twice: the selection applies in the first frame.
    frame_texts(&ctx, &mut app, vec![]);
    let texts = frame_texts(&ctx, &mut app, vec![]);
    assert!(has(&texts, "Diode values in the file: 2 pins"), "{texts:?}");
    assert!(
        has(&texts, "Diode (file): 342 mV, 1 OL on 2 of 2 pins"),
        "{texts:?}"
    );
    assert!(has(&texts, "diode (file): 342 mV"), "{texts:?}");
    assert!(has(&texts, "diode 342 mV"), "{texts:?}");
    assert!(has(&texts, "diode OL"), "{texts:?}");
}

#[test]
fn boards_without_diode_values_say_nothing() {
    let ctx = egui::Context::default();
    let mut app = app_with(tests::tiny_scene());
    assert_eq!(app.scene.as_ref().unwrap().diode_pins, 0);
    frame_texts(&ctx, &mut app, vec![]);
    let texts = frame_texts(&ctx, &mut app, vec![]);
    assert!(
        !texts.iter().any(|t| t.to_lowercase().contains("diode")),
        "{texts:?}"
    );
}

#[test]
fn board_labels_follow_the_toggle_key() {
    let ctx = egui::Context::default();
    let mut app = app_with(diode_scene());
    assert!(app.settings.layers.diode_values, "on by default");
    frame_texts(&ctx, &mut app, vec![]);
    let texts = frame_texts(&ctx, &mut app, vec![]);
    let label = |texts: &[String], l: &str| texts.iter().any(|t| t == l);
    assert!(label(&texts, "342") && label(&texts, "OL"), "{texts:?}");

    let d = Event::Key {
        key: egui::Key::D,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let texts = frame_texts(&ctx, &mut app, vec![d.clone()]);
    assert!(!app.settings.layers.diode_values);
    let texts2 = frame_texts(&ctx, &mut app, vec![]);
    assert!(!label(&texts2, "342"), "{texts:?}");
    frame_texts(&ctx, &mut app, vec![d]);
    assert!(app.settings.layers.diode_values);
}

#[test]
fn diode_command_is_registered_and_remappable() {
    let r = crate::ext::CommandRegistry::with_builtins();
    let info = r.get("diode_values").expect("registered");
    assert_eq!(info.builtin, Some(Command::DiodeValues));
    assert!(!Command::DiodeValues.defaults().is_empty());
    // Off in the Minimal preset, on in Repair (the default).
    use crate::settings::LayerPreset;
    assert!(LayerPreset::Repair.layers().diode_values);
    assert!(!LayerPreset::Minimal.layers().diode_values);
}
