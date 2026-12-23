//! What carries over, and what must not, when boards are opened one after
//! another.

use super::*;

fn frame(app: &mut FreeBv, ctx: &egui::Context) {
    let raw = egui::RawInput {
        screen_rect: Some(ScreenRect::from_min_size(
            Pos2::ZERO,
            Vec2::new(1280.0, 800.0),
        )),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.show(ui));
    out.textures_delta.clear();
}

fn settle(app: &mut FreeBv, ctx: &egui::Context) {
    for _ in 0..500 {
        frame(app, ctx);
        if app.loading.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("load did not finish");
}

/// A folder of its own with two small boards and a file that is no board.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("freebv-switch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (file, part) in [("a.bvr", "U1"), ("b.bvr", "U2")] {
            let mut b = freebv_core::BoardBuilder::new();
            let id = b.add_part(freebv_core::PartSpec::new(part, Side::Top));
            b.add_pin(
                id,
                freebv_core::PinSpec::at(Point::new(0.0, 0.0)).net("VCC"),
            );
            b.add_pin(
                id,
                freebv_core::PinSpec::at(Point::new(50.0, 90.0)).net("GND"),
            );
            let text = freebv_formats::export::bvr3::write(&b.finish());
            std::fs::write(d.join(file), text).unwrap();
        }
        std::fs::write(d.join("broken.brd"), "not a board").unwrap();
        Dir(d)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn app(store: Option<PathBuf>) -> FreeBv {
    FreeBv {
        headless: true,
        notes: Notes {
            store: store.map(freebv_store::Store::at),
            ..Notes::default()
        },
        ..FreeBv::default()
    }
}

#[test]
fn a_schematic_stays_with_the_board_it_came_with() {
    let dir = Dir::new("pdf");
    let ctx = egui::Context::default();
    let mut app = app(None);
    let pair = |board: &str| crate::assoc::OpenRequest {
        board: Some(dir.file(board)),
        pdf: Some(dir.file("s.pdf")),
        pack: None,
    };
    let has = |app: &FreeBv, board: &str| {
        let key = dir.file(board).to_string_lossy().into_owned();
        app.settings.schematic.per_board.contains_key(&key)
    };
    // The board of the pair does not open; the next one is another board.
    app.open_request(pair("broken.brd"));
    settle(&mut app, &ctx);
    assert!(app.error.is_some());
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    assert!(app.scene.is_some());
    assert!(!has(&app, "a.bvr"), "someone else's schematic");
    // Another board picked before the pair has loaded.
    app.open_request(pair("b.bvr"));
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    assert!(!has(&app, "a.bvr"));
    // And the normal case.
    app.open_request(pair("b.bvr"));
    settle(&mut app, &ctx);
    assert!(has(&app, "b.bvr"));
}

#[test]
fn a_note_being_written_survives_opening_another_board() {
    let dir = Dir::new("draft");
    let ctx = egui::Context::default();
    let mut app = app(Some(dir.file("store")));
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    app.notes.start_new(Target::part("U1"));
    app.notes.editor.as_mut().unwrap().text = "Runs hot".into();
    app.open(dir.file("b.bvr"));
    settle(&mut app, &ctx);
    assert_eq!(app.notes.state.live_notes().count(), 0);
    // A blank one leaves nothing.
    app.notes.start_new(Target::part("U2"));
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    let texts: Vec<_> = app.notes.state.live_notes().map(|n| &n.text).collect();
    assert_eq!(texts, ["Runs hot"]);
    // Looking at a note and leaving does not count as a change.
    let before = app.notes.state.records.clone();
    let id = before.notes[0].id;
    app.notes.start_edit(id);
    app.save_board_state();
    assert_eq!(app.notes.state.records, before);
}

#[test]
fn a_note_can_be_just_photos() {
    let dir = Dir::new("photo");
    let ctx = egui::Context::default();
    let mut app = app(Some(dir.file("store")));
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    let img = dir.file("p.png");
    image::RgbImage::new(4, 4).save(&img).unwrap();
    app.notes.start_new(Target::Board);
    app.attach_photos(&ctx, &[img]);
    let scene = app.scene.as_ref().unwrap();
    app.notes.commit(scene);
    assert_eq!(app.notes.state.records.notes[0].photos.len(), 1);
}

#[test]
fn reading_sets_know_the_saved_jobs() {
    let dir = Dir::new("jobs");
    let ctx = egui::Context::default();
    let mut jobs = freebv_store::jobs::Jobs::default();
    jobs.add("Laptop", None, "", "");
    jobs.save(&dir.file("jobs.json")).unwrap();
    let mut app = app(None);
    app.jobs.path = Some(dir.file("jobs.json"));
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    app.readings_ui.sets_open = true;
    frame(&mut app, &ctx);
    assert_eq!(app.jobs.jobs.jobs.len(), 1);
}

#[test]
fn device_details_survive_opening_another_board() {
    let dir = Dir::new("device");
    let ctx = egui::Context::default();
    let mut app = app(Some(dir.file("store")));
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    app.actions.push(Action::CreateDevice);
    app.actions.push(Action::ShowDevice);
    for _ in 0..3 {
        frame(&mut app, &ctx);
    }
    let old = app.device.device.as_ref().unwrap().name.clone();
    app.device.type_name("Laptop");
    app.open(dir.file("b.bvr"));
    settle(&mut app, &ctx);
    assert!(app.device.device.is_none());
    app.open(dir.file("a.bvr"));
    settle(&mut app, &ctx);
    let name = &app.device.device.as_ref().unwrap().name;
    assert_eq!(name, "Laptop", "was {old}");
}
