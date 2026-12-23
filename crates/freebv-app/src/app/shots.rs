//! Screenshots of the whole UI on the sample boards, drawn on the CPU.
//!
//! ```text
//! FREEBV_SHOT_DIR=/tmp/shots cargo test -p freebv-app --release shots -- --ignored
//! ```

use super::*;
use crate::softshot::{self, Textures};
use egui::{Event, RawInput};

const SIZE: Vec2 = Vec2::new(1280.0, 800.0);
const PPP: f32 = 2.0;

struct Shooter {
    ctx: egui::Context,
    tex: Textures,
    time: f64,
    out: PathBuf,
    /// Texture pixels the last frame uploaded.
    tex_px: usize,
    /// Whole-texture uploads the last frame made.
    last_full: usize,
    /// Files being dragged over the window.
    hovered: Vec<egui::HoveredFile>,
}

impl Shooter {
    fn new(out: PathBuf) -> Shooter {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(PPP);
        Shooter {
            ctx,
            tex: Textures::default(),
            time: 0.0,
            out,
            tex_px: 0,
            last_full: 0,
            hovered: Vec::new(),
        }
    }

    fn frame(&mut self, app: &mut FreeBv, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1.0 / 30.0;
        let input = RawInput {
            // The window stays SIZE * PPP pixels; a bigger text size (egui
            // zoom) makes it fewer points.
            screen_rect: Some(ScreenRect::from_min_size(
                Pos2::ZERO,
                SIZE / app.text_scale_applied,
            )),
            time: Some(self.time),
            events,
            hovered_files: self.hovered.clone(),
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(input, |ui| app.show(ui));
        self.tex.apply(&out.textures_delta);
        self.tex_px = (out.textures_delta.set.values())
            .flat_map(|ds| ds.iter())
            .map(|d| d.image.width() * d.image.height())
            .sum();
        self.last_full = (out.textures_delta.set.values())
            .flat_map(|ds| ds.iter())
            .filter(|d| d.pos.is_none())
            .count();
        out.textures_delta.clear();
        out
    }

    /// Runs `n` idle frames.
    fn idle(&mut self, app: &mut FreeBv, n: usize) {
        for _ in 0..n {
            self.frame(app, vec![]);
        }
    }

    fn wait_loaded(&mut self, app: &mut FreeBv) {
        for _ in 0..2000 {
            self.frame(app, vec![]);
            if app.loading.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.idle(app, 3);
    }

    fn shoot(&mut self, app: &mut FreeBv, name: &str) {
        let out = self.frame(app, vec![]);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let size = [(SIZE.x * PPP) as usize, (SIZE.y * PPP) as usize];
        let img = softshot::render(
            &prims,
            &self.tex,
            size,
            out.pixels_per_point,
            Color32::BLACK,
        );
        let path = self.out.join(format!("{name}.png"));
        softshot::save(&img, &path);
        eprintln!("wrote {}", path.display());
    }
}

fn fixture(rel: &str) -> PathBuf {
    std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"))
        .join(rel)
}

fn new_app() -> FreeBv {
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.recent = [
        "gencad/meadow-f7-micro.cad",
        "brd/mlab-ALTIMET02.brd",
        "bvr/arduino-uno-r3.bvr",
        "bvr/whitequark-example.bvr",
        "gencad/stackchan-m5-pantilt.cad",
    ]
    .iter()
    .map(|r| fixture(r))
    .filter(|p| p.is_file())
    .collect();
    // As at start: the saved list is tidied.
    app.prune_recent();
    app
}

/// Screen position of a pin of `part`, on the main view.
fn pin_on_screen(app: &FreeBv, part: &str) -> Option<Pos2> {
    let scene = app.scene.as_ref()?;
    let (vp, side) = app.main_vp;
    let xf = Xf::new(app.cam, side, vp);
    let id = scene.board.find_part(part)?;
    scene
        .board
        .part(id)
        .pins
        .iter()
        .map(|&p| scene.board.pin(p))
        .find(|p| p.net.is_some() && p.side.visible_from(side))
        .map(|p| xf.to_screen(p.position))
}

fn type_text(s: &mut Shooter, app: &mut FreeBv, text: &str) {
    s.frame(app, vec![Event::Text(text.into())]);
    s.idle(app, 2);
}

#[test]
#[ignore = "writes screenshots; run by hand"]
fn shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let meadow = fixture("gencad/meadow-f7-micro.cad");

    // 1. First run.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    s.idle(&mut app, 3);
    s.shoot(&mut app, "01-first-run");

    // 2. A board with a net picked and a pin hovered.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(meadow.clone());
    s.wait_loaded(&mut app);
    if let Some(at) = pin_on_screen(&app, "C11") {
        s.frame(&mut app, vec![Event::PointerMoved(at)]);
        s.frame(
            &mut app,
            vec![
                Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    if let Some(at) = pin_on_screen(&app, "U3") {
        s.frame(&mut app, vec![Event::PointerMoved(at)]);
    }
    s.idle(&mut app, 60);
    s.shoot(&mut app, "02-net-and-hover");

    // 3. Search.
    s.frame(&mut app, vec![Event::PointerGone]);
    s.frame(
        &mut app,
        vec![Event::Key {
            key: Key::F,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    s.idle(&mut app, 2);
    type_text(&mut s, &mut app, "en3v3");
    s.idle(&mut app, 20);
    s.shoot(&mut app, "03-search");
    s.frame(
        &mut app,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );

    // 4. Shortcut sheet (F1), where the build has one.
    s.frame(
        &mut app,
        vec![Event::Key {
            key: Key::F1,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    s.idle(&mut app, 30);
    s.shoot(&mut app, "04-shortcuts");

    // 5. A file that is not a board.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    let bad = std::env::temp_dir().join("freebv-shot-notes.txt");
    std::fs::write(&bad, "these are my repair notes, not a board\n").unwrap();
    app.open(bad);
    s.wait_loaded(&mut app);
    s.idle(&mut app, 30);
    s.shoot(&mut app, "05-error");

    // 6. Board and schematic side by side, light theme, butterfly.
    let alt = fixture("brd/mlab-ALTIMET02.brd");
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(alt);
    s.wait_loaded(&mut app);
    for _ in 0..400 {
        s.frame(&mut app, vec![]);
        if app.sch.text().is_some() && app.sch.page_count() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.actions.push(Action::FindInSchematic {
        text: "R2".into(),
        source: "Part R2".into(),
    });
    s.idle(&mut app, 3);
    for _ in 0..300 {
        s.frame(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "06-schematic");

    let mut app2 = new_app();
    app2.settings.appearance = crate::settings::Appearance::Light;
    let mut s = Shooter::new(dir.clone());
    app2.open(meadow);
    s.wait_loaded(&mut app2);
    app2.actions.push(Action::ToggleButterfly);
    s.idle(&mut app2, 4);
    s.shoot(&mut app2, "07-light-butterfly");

    // 8. Net tracing: 3V3 followed two links deep, constellation lines.
    let hex = fixture("gencad/hexberry-v-20q100.cad");
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(hex);
    s.wait_loaded(&mut app);
    if let Some(net) = app.scene.as_ref().and_then(|sc| sc.board.find_net("3V3")) {
        app.settings.trace.depth = 2;
        app.settings.trace.lines = crate::settings::NetLines::Constellation;
        app.actions.push(Action::SelectNet(net));
        s.idle(&mut app, 20);
        s.shoot(&mut app, "08-net-trace");
    }

    // 9. Notes: marks on the board, notes in the panel, the editor open.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let st = &mut app.notes.state;
    st.add_note(
        freebv_store::Target::part("U3"),
        "Replaced 2026-12-01. Board now boots, 3V3 rail fine.",
    );
    st.add_note(freebv_store::Target::part("C11"), "Was shorted to ground");
    if let Some(scene) = app.scene.as_ref() {
        app.notes.rebuild_marks(scene);
        if let Some(u3) = scene.board.find_part("U3") {
            app.actions.push(Action::SelectPart {
                part: u3,
                add: false,
            });
        }
    }
    app.actions
        .push(Action::AddNote(freebv_store::Target::net("/EN_3V3")));
    s.idle(&mut app, 3);
    type_text(
        &mut s,
        &mut app,
        "Measures 0.38 V diode mode, expected 0.45",
    );
    s.idle(&mut app, 10);
    s.shoot(&mut app, "09-notes");

    // 10. Readings on the board, the panel and a live meter reading.
    let mm = std::env::temp_dir().join("freebv-shot-mmdata.txt");
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.settings.meter.enabled = true;
    app.settings.meter.file = Some(mm.clone());
    app.settings.meter.window = 3;
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let scene = app.scene.as_ref().unwrap();
    let board = &scene.board;
    let picks = [
        ("+3V3", freebv_store::Quantity::Diode, 0.312),
        ("+3V3", freebv_store::Quantity::Voltage, 3.301),
        ("/EN_3V3", freebv_store::Quantity::Diode, 0.548),
        ("/EN_3V3", freebv_store::Quantity::Resistance, f64::INFINITY),
    ];
    for (net, q, v) in picks {
        if let Some(n) = board.find_net(net) {
            app.notes.state.measure(
                freebv_store::Target::net(&board.net(n).name),
                q,
                v,
                freebv_store::Source::Manual,
            );
        }
    }
    let target = board.find_net("+3V3");
    let zoom_pin = target.and_then(|n| {
        board
            .net(n)
            .pins
            .iter()
            .copied()
            .find(|&p| board.part(board.pin(p).part).name.starts_with('U'))
    });
    let scene = app.scene.as_ref().unwrap();
    app.notes.rebuild_marks(scene);
    if let (Some(n), Some(p)) = (target, zoom_pin) {
        app.actions.push(Action::SelectNet(n));
        app.actions.push(Action::ZoomPin(p));
    }
    for line in ["0.547 V", "0.548 V", "0.548 V"] {
        std::fs::write(&mm, format!("{line}\n")).unwrap();
        s.idle(&mut app, 8);
    }
    s.idle(&mut app, 30);
    s.shoot(&mut app, "10-readings");
    let _ = std::fs::remove_file(&mm);

    // 10b. Not connected pins in blue (U3 pad 4 is "unconnected-(U3-NC-Pad4)").
    let tf = fixture("brd/thunderfly-TFRPM01.brd");
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(tf);
    s.wait_loaded(&mut app);
    if let Some(u3) = app.scene.as_ref().and_then(|sc| sc.board.find_part("U3")) {
        app.actions.push(Action::ZoomPart(u3));
        s.idle(&mut app, 20);
        s.shoot(&mut app, "10-nc-pins");
    }

    // 11. Library search over the sample folders.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.library.show();
    app.library.add_root(fixture(""));
    for _ in 0..500 {
        s.frame(&mut app, vec![]);
        if !app.library.is_scanning() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    type_text(&mut s, &mut app, "whitequark");
    s.idle(&mut app, 10);
    s.shoot(&mut app, "11-library");

    // 12. Olive and retro themes.
    for (name, t) in [
        ("12-theme-olive", crate::settings::ThemeChoice::Olive),
        ("13-theme-retro", crate::settings::ThemeChoice::Retro),
        (
            "13-theme-gruvbox-dark",
            crate::settings::ThemeChoice::GruvboxDark,
        ),
        (
            "13-theme-gruvbox-light",
            crate::settings::ThemeChoice::GruvboxLight,
        ),
    ] {
        let mut s = Shooter::new(dir.clone());
        let mut app = new_app();
        app.settings.set_theme(t);
        app.open(fixture("bvr/arduino-uno-r3.bvr"));
        s.wait_loaded(&mut app);
        s.idle(&mut app, 4);
        s.shoot(&mut app, name);
    }

    // 14. Repair jobs.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    let board = fixture("bvr/arduino-uno-r3.bvr");
    app.open(board.clone());
    s.wait_loaded(&mut app);
    app.jobs.show();
    app.jobs.new_job(Some(&board), "Sam", "sam@example.com");
    if let Some(j) = app.jobs.jobs.jobs.last_mut() {
        j.title = "Uno clone, no USB".into();
        j.complaint = "Not detected on USB, power LED on".into();
        j.notes = "16U2 crystal Y1 not oscillating. Replaced Y1, works.".into();
        j.status = freebv_store::jobs::JobStatus::Fixed;
    }
    app.jobs.new_job(Some(&board), "Sam", "");
    if let Some(j) = app.jobs.jobs.jobs.last_mut() {
        j.title = "Uno R3 #2, 5V short".into();
        j.complaint = "Gets hot on USB power".into();
    }
    s.idle(&mut app, 6);
    s.shoot(&mut app, "14-jobs");

    // 15. Butterfly view with the net's pads joined across the halves.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    app.actions.push(Action::ToggleButterfly);
    s.idle(&mut app, 3);
    let net = {
        let sc = app.scene.as_ref().unwrap();
        let b = &sc.board;
        (0..b.nets.len())
            .map(|n| freebv_core::NetId(n as u32))
            .filter(|&n| !sc.ground[n.index()] && b.net(n).pins.len() <= 40)
            .filter(|&n| crate::tracing::butterfly_link(b, n).is_some())
            .max_by_key(|&n| b.net(n).pins.len())
            .unwrap()
    };
    app.actions.push(Action::SelectNet(net));
    s.idle(&mut app, 4);
    s.shoot(&mut app, "15-butterfly-links");
    // The pointer on a bottom pad of the net: its own link across.
    let at = {
        let sc = app.scene.as_ref().unwrap();
        let b = &sc.board;
        let (vp, side) = app.viewports(app.canvas_rect.unwrap())[1];
        let xf = Xf::new(app.cam, side, vp);
        b.net(net)
            .pins
            .iter()
            .filter(|&&p| b.pin(p).side == Side::Bottom)
            .filter(|&&p| crate::tracing::butterfly_pad_link(b, p).is_some())
            .map(|&p| xf.to_screen(b.pin(p).position))
            .max_by(|a, c| a.y.total_cmp(&c.y))
    };
    if let Some(at) = at {
        s.frame(&mut app, vec![Event::PointerMoved(at)]);
        s.idle(&mut app, 3);
        s.shoot(&mut app, "15-butterfly-hover");
    }

    // 16. A diagnostic guide on its second step.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    let gdir = std::env::temp_dir().join(format!("freebv-shot-guides-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&gdir);
    std::fs::create_dir_all(&gdir).unwrap();
    std::fs::write(
        gdir.join("uno.md"),
        "# Uno: not detected on USB\nboards: arduino-uno\nFor boards that power up but do not show a serial port.\n\n\
         ## Check 5V from USB\nMeasure +5V to ground with the board on USB. \nnet: +5V\nexpect: voltage 4.8..5.1 V\n\n\
         ## Check the USB chip clock\nThe 16U2 needs its 16 MHz crystal. Measure both crystal pins; about half of 5V on each means it runs.\npart: Y1\nexpect: 2.5 V ±20%\nlink: https://en.wikipedia.org/wiki/Crystal_oscillator\n\n\
         ## Check the USB lines\nD+ and D- in diode mode, red lead on ground.\npart: U3\nexpect: diode 0.5..0.7 V\n",
    )
    .unwrap();
    app.guides.dir = Some(gdir.clone());
    app.open(fixture("bvr/arduino-uno-r3.bvr"));
    s.wait_loaded(&mut app);
    app.actions.push(Action::ShowGuides);
    s.idle(&mut app, 2);
    let gi = app
        .guides
        .guides
        .iter()
        .position(|g| g.title.starts_with("Uno"))
        .unwrap();
    app.guides.current = Some((gi, 0));
    app.actions.push(Action::GuideStep(1));
    s.idle(&mut app, 6);
    s.shoot(&mut app, "16-guides");
    // 16b. The results of a guided run: one pass, one fail, one skip.
    use crate::guide_run_ui::Record;
    use freebv_store::runs::{Outcome, Reading};
    use freebv_store::Quantity;
    let mut acts = Vec::new();
    app.guides.board = app.scene.as_ref().unwrap().file_name();
    for (step, outcome, value, note) in [
        (0, Outcome::Pass, Some(4.97), ""),
        (1, Outcome::Skip, None, "no scope here"),
        (2, Outcome::Fail, Some(0.12), "D- low, 16U2 suspect"),
    ] {
        app.guides.current = Some((gi, step));
        let q = if step == 2 {
            Quantity::Diode
        } else {
            Quantity::Voltage
        };
        app.guides.record(
            Record {
                outcome,
                value: value.map(|v| Reading::new(q, v)),
                note: note.into(),
            },
            &mut acts,
        );
    }
    app.actions.extend(acts);
    s.idle(&mut app, 6);
    s.shoot(&mut app, "16b-guide-results");
    let _ = std::fs::remove_dir_all(&gdir);

    // 16c. Donor boards: two donors searched for 10k resistors.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    let ddir = std::env::temp_dir().join(format!("freebv-shot-donors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ddir);
    app.open(fixture("kicad/whitequark-example.kicad_pcb"));
    s.wait_loaded(&mut app);
    {
        let mut donors = freebv_store::donors::Donors::default();
        for (name, file) in [
            (
                "Level shifter board, burnt",
                "kicad/whitequark-example.kicad_pcb",
            ),
            ("Meadow F7, cracked", "kicad/meadow-f7-micro.kicad_pcb"),
        ] {
            let board = freebv_formats::load_path(fixture(file)).unwrap().board;
            donors.add(name, None, crate::donors::index(&board));
        }
        let first = donors.donors[0].clone();
        if let Some(p) = first.parts.iter().find(|p| p.risk.is_none()) {
            donors.set_taken(first.id, &p.name.clone(), true);
        }
        donors.save(&ddir.join("donors.json")).unwrap();
    }
    app.panels.register(Box::new(
        crate::donors::DonorsPanel::new(Some(ddir.join("donors.json"))).with_search("10k"),
    ));
    app.panels.set_open("donors", true);
    s.idle(&mut app, 6);
    s.shoot(&mut app, "16c-donor-boards");
    let _ = std::fs::remove_dir_all(&ddir);

    // 17. A PDF on its own, no board.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open_any(fixture("gencad/stackchan-m5-pantilt-schematic.pdf"));
    for _ in 0..400 {
        s.frame(&mut app, vec![]);
        if app.sch.text().is_some() && app.sch.page_count() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for _ in 0..200 {
        s.frame(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "17-pdf-alone");

    // 18. Dragging a board and its schematic over the window.
    s.hovered = vec![
        egui::HoveredFile {
            path: Some(fixture("brd/mlab-ALTIMET02.brd")),
            ..Default::default()
        },
        egui::HoveredFile {
            path: Some(fixture("brd/mlab-ALTIMET02-schematic.pdf")),
            ..Default::default()
        },
    ];
    let mut app = new_app();
    s.idle(&mut app, 3);
    s.shoot(&mut app, "18-drop-hint");
    s.hovered.clear();

    // 19. File > Default app: default app for file types.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.actions.push(Action::ShowFileTypes);
    s.idle(&mut app, 5);
    s.shoot(&mut app, "19-file-types");

    // 40. A jump (Back lights up), with its message over the board; then a
    // warning; then the menu on a right click.
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let u3 = (app.scene.as_ref().unwrap().board.parts.iter())
        .position(|p| p.name == "U3")
        .map(|i| PartId(i as u32));
    if let Some(part) = u3 {
        app.actions.push(Action::SelectPart { part, add: false });
        app.actions.push(Action::ZoomPart(part));
        app.actions.push(Action::Copy("U3".into()));
    }
    s.idle(&mut app, 25);
    s.shoot(&mut app, "40-hud-and-back");
    app.actions.push(Action::FindInSchematic {
        text: "U3".into(),
        source: "Part U3".into(),
    });
    s.idle(&mut app, 3);
    s.shoot(&mut app, "41-hud-warning");
    if let Some(at) = pin_on_screen(&app, "U3") {
        s.frame(&mut app, vec![Event::PointerMoved(at)]);
        s.frame(
            &mut app,
            vec![
                Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
                Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Secondary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        s.idle(&mut app, 3);
        s.shoot(&mut app, "42-context-menu");
    }

    readings_v2_shots(&dir);
    notes_v2_shots(&dir);
    ai_shots(&dir);
    review_shots(&dir);
}

fn click_at(s: &mut Shooter, app: &mut FreeBv, at: Pos2, button: egui::PointerButton) {
    s.frame(app, vec![Event::PointerMoved(at)]);
    let press = |pressed| Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    s.frame(app, vec![press(true)]);
    s.frame(app, vec![press(false)]);
}

/// The toolbar, Layers menu, settings tabs, Inspector and start page after
/// the HIG review.
fn review_shots(dir: &Path) {
    let meadow = fixture("gencad/meadow-f7-micro.cad");

    // Light main view with a net picked.
    let mut s = Shooter::new(dir.to_path_buf());
    let mut app = new_app();
    app.settings.appearance = crate::settings::Appearance::Light;
    app.open(meadow.clone());
    s.wait_loaded(&mut app);
    if let Some(at) = pin_on_screen(&app, "C11") {
        click_at(&mut s, &mut app, at, egui::PointerButton::Primary);
    }
    s.frame(&mut app, vec![Event::PointerGone]);
    s.idle(&mut app, 20);
    s.shoot(&mut app, "50-light-net");

    // The Layers menu, from the menu bar.
    click_at(
        &mut s,
        &mut app,
        Pos2::new(98.0, 12.0),
        egui::PointerButton::Primary,
    );
    s.idle(&mut app, 5);
    s.shoot(&mut app, "51-layers-menu");

    // Settings, tab by tab.
    let mut s = Shooter::new(dir.to_path_buf());
    let mut app = new_app();
    app.open(meadow.clone());
    s.wait_loaded(&mut app);
    app.show_settings = true;
    for (i, tab) in settings_ui::SettingsTab::ALL.into_iter().enumerate() {
        app.settings_tab = tab;
        s.idle(&mut app, 4);
        s.shoot(
            &mut app,
            &format!("52-settings-{}-{}", i + 1, tab.label().to_lowercase()),
        );
    }
    app.show_settings = false;

    // Icons only, minimap folded away, 130% text.
    app.settings.toolbar_labels = false;
    app.settings.minimap_collapsed = true;
    app.settings.text_scale = 1.3;
    s.idle(&mut app, 6);
    s.shoot(&mut app, "53-icons-only-text-130");

    // A recent file's menu on the start page.
    let mut s = Shooter::new(dir.to_path_buf());
    let mut app = new_app();
    s.idle(&mut app, 3);
    // The first recent entry sits under "Recent files", near the middle.
    click_at(
        &mut s,
        &mut app,
        Pos2::new(450.0, 368.0),
        egui::PointerButton::Secondary,
    );
    s.idle(&mut app, 3);
    s.shoot(&mut app, "54-recent-menu");
}

/// An app that keeps its notes, photos and devices under `data`.
fn app_with_store(data: &std::path::Path) -> FreeBv {
    let _ = std::fs::remove_dir_all(data);
    FreeBv {
        notes: crate::notes::Notes {
            store: Some(freebv_store::Store::at(data.to_path_buf())),
            ..Default::default()
        },
        ..new_app()
    }
}

/// 20. Reading sets: a repair compared with known-good values, while walking the power rails.
fn readings_v2_shots(dir: &std::path::Path) {
    use crate::notes::ReadingsEdit as E;
    use freebv_store::{Quantity, SetKind};
    let mut s = Shooter::new(dir.to_path_buf());
    let mut app = new_app();
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let board = &app.scene.as_ref().unwrap().board;
    let nets: Vec<(NetId, f64, f64)> = [
        ("+3V3", 0.312, 0.319),
        ("/EN_3V3", 0.548, 0.702),
        ("+5V", 0.420, 0.470),
        ("/SWDIO", 0.610, 0.605),
        ("/NRST", 0.580, 0.0),
    ]
    .iter()
    .filter_map(|&(n, good, now)| Some((board.find_net(n)?, good, now)))
    .collect();
    let set = |name: &str, kind| Action::EditReadings(E::NewSet(name.into(), kind));
    app.actions
        .push(set("Known-good board", SetKind::Reference));
    for &(net, good, _) in &nets {
        app.actions.push(Action::RecordReading {
            net,
            quantity: Quantity::Diode,
            value: good,
        });
    }
    s.idle(&mut app, 2);
    app.actions
        .push(set("Customer repair #1042", SetKind::Repair));
    for &(net, _, now) in &nets {
        app.actions.push(Action::RecordReading {
            net,
            quantity: Quantity::Diode,
            value: now,
        });
    }
    s.idle(&mut app, 2);
    app.actions
        .push(Action::WalkStart(crate::readings_ui::WalkKind::PowerRails));
    s.idle(&mut app, 20);
    s.shoot(&mut app, "20-reference-walk");

    app.actions.push(Action::WalkStop);
    app.actions.push(Action::ShowReadingSets);
    s.idle(&mut app, 10);
    s.shoot(&mut app, "21-reading-sets");
}

/// 40-42. Plugins: the hello example's panel and overlay on a board, the
/// Plugins window in developer mode, and the install screen. Needs
/// `scripts/build-plugins.sh` first.
#[test]
#[ignore = "writes screenshots; run by hand"]
fn shots_plugins() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let folder = std::env::temp_dir().join(format!("freebv-shot-plugin-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(
        root.join("plugins/examples/hello/plugin.toml"),
        folder.join("plugin.toml"),
    )
    .unwrap();
    std::fs::copy(
        root.join("target/plugins/hello.wasm"),
        folder.join("hello.wasm"),
    )
    .unwrap();
    let mut s = Shooter::new(dir.clone());
    let mut app = new_app();
    app.settings.plugins.developer_mode = true;
    app.plugins
        .begin_install(folder.clone(), &app.settings.plugins);
    app.plugins.window = true;
    s.idle(&mut app, 5);
    s.shoot(&mut app, "42-plugin-install");
    let c = app.plugins.consent.take().unwrap();
    app.plugins.finish_install(c, &mut app.settings.plugins);
    let ctx = s.ctx.clone();
    app.start_plugins(&ctx);
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    for _ in 0..100 {
        s.idle(&mut app, 1);
        if app.panels.list().any(|(id, _, _)| id == "hello/parts") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.idle(&mut app, 5);
    s.shoot(&mut app, "41-plugins-window");
    app.plugins.window = false;
    app.panels.set_open("hello/parts", true);
    if let Some(net) = app.scene.as_ref().and_then(|sc| sc.board.find_net("GND")) {
        app.actions.push(Action::SelectNet(net));
    }
    for _ in 0..30 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "40-plugin-panel");
    std::fs::remove_dir_all(&folder).ok();
}

/// Only the AI help shots (`app::shots::shots_ai`), for quick checks.
#[test]
#[ignore = "writes screenshots; run by hand"]
fn shots_ai() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    ai_shots(&dir);
}

/// 30-32. AI help: the opt-in screen, then a question answered by a
/// scripted model (its board lookups and the highlight are real).
fn ai_shots(dir: &std::path::Path) {
    let mut s = Shooter::new(dir.to_path_buf());
    let mut app = new_app();
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let ai = crate::ai::demo::panel(false, None);
    crate::ai::install(&mut app.panels, &mut app.overlays, ai);
    app.panels.set_open(crate::ai::PANEL_ID, true);
    s.idle(&mut app, 10);
    s.shoot(&mut app, "30-ai-off");

    let q = "The board has no 3.3 V. Where do I start?";
    let ai = crate::ai::demo::panel(true, Some(q));
    crate::ai::install(&mut app.panels, &mut app.overlays, ai);
    app.panels.set_open(crate::ai::PANEL_ID, true);
    for _ in 0..100 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    s.idle(&mut app, 30);
    s.shoot(&mut app, "31-ai-answer");
    // Step 1 measured low: on to step 2, its pin marked and zoomed.
    crate::ai::demo::press(crate::ai::walk::Outcome::NotAsExpected, "0.1 V");
    s.idle(&mut app, 30);
    s.shoot(&mut app, "32-ai-walkthrough");

    // A made-up photo: a board with a big chip and a burnt spot.
    let photo = |burnt: bool| {
        image::DynamicImage::from(image::RgbImage::from_fn(640, 480, |x, y| {
            let chip = (180..400).contains(&x) && (120..330).contains(&y);
            let (dx, dy) = (x as f32 - 470.0, y as f32 - 230.0);
            let scorch = (1.0 - (dx * dx + dy * dy).sqrt() / 70.0).max(0.0);
            let k = if burnt { 1.0 - 0.9 * scorch } else { 1.0 };
            let base = match (chip, (x / 24 + y / 24) % 5 == 0) {
                (true, _) => [34.0, 34.0, 38.0],
                (_, true) => [196.0, 176.0, 110.0],
                _ => [22.0, 104.0, 62.0],
            };
            image::Rgb(base.map(|c: f32| (c * k) as u8))
        }))
    };
    let mut ai = crate::ai::demo::photo_panel("What burnt here?", photo(true));
    ai.demo_ask(&s.ctx.clone(), photo(false));
    crate::ai::install(&mut app.panels, &mut app.overlays, ai);
    app.panels.set_open(crate::ai::PANEL_ID, true);
    for _ in 0..20 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    s.shoot(&mut app, "33-ai-photo");
}

/// 22-24. Board notes with #tags and a photo, the notes list and a device.
fn notes_v2_shots(dir: &std::path::Path) {
    let data = std::env::temp_dir().join(format!("freebv-shot-notes2-{}", std::process::id()));
    let mut s = Shooter::new(dir.to_path_buf());
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    let mut app = app_with_store(&data.join("data"));
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);

    // A made-up "photo": a green board with a few dark chips.
    let photo = data.join("u3-closeup.png");
    let img = image::RgbaImage::from_fn(480, 320, |x, y| {
        let chip = (x / 60) % 3 == 1 && (y / 60) % 2 == 1;
        if chip {
            image::Rgba([30, 30, 34, 255])
        } else {
            let g = 90 + ((x + y) % 40) as u8;
            image::Rgba([20, g, 50, 255])
        }
    });
    img.save(&photo).unwrap();
    let st = &mut app.notes.state;
    st.add_note(
        freebv_store::Target::part("U3"),
        "Replaced, reflowed twice. #replaced",
    );
    st.add_note(
        freebv_store::Target::net("/EN_3V3"),
        "0.70 diode, expected 0.55. Check R12. #check",
    );
    app.actions
        .push(Action::AddNote(freebv_store::Target::Board));
    s.idle(&mut app, 3);
    type_text(
        &mut s,
        &mut app,
        "No power on arrival. Liquid damage near the USB port. #no-power #liquid",
    );
    app.attach_photos(&s.ctx.clone(), std::slice::from_ref(&photo));
    for _ in 0..40 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "22-board-note-photo");

    s.frame(
        &mut app,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    for _ in 0..30 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "23-notes-list");

    app.actions.push(Action::CreateDevice);
    s.idle(&mut app, 3);
    if !app.device.open {
        app.actions.push(Action::ShowDevice);
    }
    s.idle(&mut app, 10);
    s.shoot(&mut app, "24-device");
    let _ = std::fs::remove_dir_all(&data);
}

/// Frame time on a made-up board with 100k pins. Prints timings.
#[test]
#[ignore = "timing; run by hand in release"]
fn big_board_frame_time() {
    use freebv_core::{BoardBuilder, PartSpec, PinSpec};
    let mut b = BoardBuilder::new();
    for i in 0..4000u32 {
        let side = if i % 3 == 0 { Side::Bottom } else { Side::Top };
        let p = b.add_part(PartSpec::new(format!("U{i}"), side));
        let (x0, y0) = ((i % 80) as f64 * 300.0, (i / 80) as f64 * 300.0);
        for k in 0..25u32 {
            let net = if k == 0 {
                "GND".to_string()
            } else {
                format!("N{}", (i * 7 + k * 13) % 9000)
            };
            b.add_pin(
                p,
                PinSpec::at(Point::new(
                    x0 + (k % 5) as f64 * 40.0,
                    y0 + (k / 5) as f64 * 40.0,
                ))
                .net(net),
            );
        }
    }
    let scene = Scene::new(
        b.finish(),
        "big.brd".into(),
        freebv_formats::Format::Brd.name(),
    );
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.install(scene, [None, None]);
    let mut s = Shooter::new(std::env::temp_dir());
    s.idle(&mut app, 3);
    app.actions.push(Action::Fit);
    s.idle(&mut app, 2);
    let t = std::time::Instant::now();
    for _ in 0..20 {
        let out = s.frame(&mut app, vec![]);
        let _ = s.ctx.tessellate(out.shapes, out.pixels_per_point);
    }
    eprintln!("fit view, with tessellation: {:?}/frame", t.elapsed() / 20);
    let out = s.frame(&mut app, vec![]);
    eprintln!(
        "shapes {} scale {} vp {:?}",
        out.shapes.len(),
        app.cam.scale,
        app.main_vp
    );
    app.actions.push(Action::SelectNet(NetId(5)));
    s.idle(&mut app, 2);
    let t = std::time::Instant::now();
    s.idle(&mut app, 20);
    eprintln!("net selected: {:?}/frame", t.elapsed() / 20);
    app.actions.push(Action::ToggleButterfly);
    s.idle(&mut app, 2);
    let t = std::time::Instant::now();
    s.idle(&mut app, 20);
    eprintln!("butterfly: {:?}/frame", t.elapsed() / 20);
    app.actions.push(Action::ShowSearch);
    s.idle(&mut app, 2);
    s.frame(&mut app, vec![Event::Text("n12".into())]);
    let t = std::time::Instant::now();
    s.idle(&mut app, 20);
    eprintln!("search open: {:?}/frame", t.elapsed() / 20);
}

/// Per-frame cost of common interactions on real boards and a synthetic
/// big one: CPU side (UI + tessellation), which is what limits frame rate
/// in egui.
#[test]
#[ignore = "timing; run by hand in release"]
fn interaction_frame_times() {
    fn timed(
        s: &mut Shooter,
        app: &mut FreeBv,
        label: &str,
        mut ev: impl FnMut(usize) -> Vec<Event>,
    ) {
        let n = 30;
        let (mut ui_t, mut tess_t) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        let mut tris = 0;
        let mut tex_px = 0usize;
        for i in 0..n {
            let t = std::time::Instant::now();
            let out = s.frame(app, ev(i));
            ui_t += t.elapsed();
            tex_px += s.tex_px;
            let t = std::time::Instant::now();
            let prims = s.ctx.tessellate(out.shapes, out.pixels_per_point);
            tess_t += t.elapsed();
            tris = prims
                .iter()
                .map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                    _ => 0,
                })
                .sum::<usize>();
        }
        eprintln!(
            "{label:<34} ui {:>7.2?}  tess {:>7.2?}  tris {tris}  tex upload {} px/frame",
            ui_t / n as u32,
            tess_t / n as u32,
            tex_px / n
        );
    }
    let mut boards: Vec<(String, Option<Scene>)> = vec![
        ("bvr/whitequark-example.bvr".into(), None),
        ("gencad/meadow-f7-micro.cad".into(), None),
        ("external/BeagleBone-AI.brd.alg".into(), None),
        ("external/CutiePi_V2_3.brd.alg".into(), None),
    ];
    boards.push(("synthetic 100k pins".into(), Some(synthetic_scene())));
    for (name, scene) in boards {
        eprintln!("== {name}");
        let mut s = Shooter::new(std::env::temp_dir());
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        match scene {
            Some(sc) => app.install(sc, [None, None]),
            None => {
                let p = fixture(&name);
                if !p.is_file() {
                    eprintln!("missing");
                    continue;
                }
                app.open(p);
                s.wait_loaded(&mut app);
            }
        }
        app.actions.push(Action::Fit);
        s.idle(&mut app, 3);
        let c = app.main_vp.0.center();
        timed(&mut s, &mut app, "idle, fit", |_| vec![]);
        timed(&mut s, &mut app, "hover moving", |i| {
            vec![Event::PointerMoved(
                c + Vec2::new(i as f32 * 3.0, i as f32 * 2.0),
            )]
        });
        timed(&mut s, &mut app, "wheel zoom", |_| {
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, 1.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            }]
        });
        timed(&mut s, &mut app, "wheel zoom back out", |_| {
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, -1.0),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            }]
        });
        app.actions.push(Action::Fit);
        s.idle(&mut app, 2);
        let gnd = app
            .scene
            .as_ref()
            .unwrap()
            .board
            .nets
            .iter()
            .position(|n| n.is_ground())
            .map(|i| NetId(i as u32));
        if let Some(g) = gnd {
            app.actions.push(Action::SelectNet(g));
            s.idle(&mut app, 2);
            timed(&mut s, &mut app, "ground net selected", |_| vec![]);
            timed(&mut s, &mut app, "ground net + hover moving", |i| {
                vec![Event::PointerMoved(c + Vec2::new(i as f32 * 3.0, 0.0))]
            });
        }
        app.actions.push(Action::SelectNet(NetId(3)));
        s.idle(&mut app, 2);
        timed(&mut s, &mut app, "signal net selected", |_| vec![]);
        app.actions.push(Action::ToggleButterfly);
        s.idle(&mut app, 2);
        timed(&mut s, &mut app, "butterfly", |_| vec![]);
        app.actions.push(Action::ToggleButterfly);
        app.actions.push(Action::ShowSearch);
        s.idle(&mut app, 2);
        s.frame(&mut app, vec![Event::Text("C".into())]);
        timed(&mut s, &mut app, "search open, 'C' typed", |_| vec![]);
    }
}

/// Zooming back over sizes already seen must not lay out or rasterise
/// board text again: the font atlas used to be refilled and re-uploaded
/// every frame while zooming.
#[test]
fn zoom_reuses_font_atlas() {
    let path = fixture("gencad/meadow-f7-micro.cad");
    if !path.is_file() {
        eprintln!("skipping: {} missing", path.display());
        return;
    }
    let mut s = Shooter::new(std::env::temp_dir());
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.open(path);
    s.wait_loaded(&mut app);
    let wheel = |dy: f32| {
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, dy),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        }]
    };
    let c = app.main_vp.0.center();
    s.frame(&mut app, vec![Event::PointerMoved(c)]);
    let start = app.cam.scale;
    for dy in [1.0, -1.0] {
        for _ in 0..25 {
            s.frame(&mut app, wheel(dy));
        }
    }
    assert!(
        (app.cam.scale / start - 1.0).abs() < 1e-6,
        "wheel zoom is immediate and reversible"
    );
    let mut uploaded = 0;
    for dy in [1.0, -1.0] {
        for _ in 0..25 {
            s.frame(&mut app, wheel(dy));
            uploaded += s.tex_px;
        }
    }
    assert_eq!(
        uploaded, 0,
        "second zoom pass uploaded {uploaded} texture pixels"
    );
}

#[test]
fn text_steps() {
    use crate::render::text_step;
    let mut steps: Vec<u32> = (50..=2000)
        .map(|t| (text_step(t as f32 / 10.0) * 100.0) as u32)
        .collect();
    steps.dedup();
    assert!(steps.len() <= 25, "{} sizes", steps.len());
    for t in 50..=160 {
        let size = t as f32 / 10.0;
        let r = text_step(size) / size;
        assert!((0.94..=1.06).contains(&r), "{size} -> {}", text_step(size));
    }
    // Big text is laid out at most half an octave bigger and scaled down.
    for t in 161..=450 {
        let size = t as f32 / 10.0;
        let r = text_step(size) / size;
        assert!((1.0..=1.42).contains(&r), "{size} -> {}", text_step(size));
    }
}

/// Pin labels on one part at rising zoom levels.
#[test]
#[ignore = "writes screenshots; run by hand"]
fn pin_label_shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Shooter::new(dir);
    let mut app = new_app();
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let part = std::env::var("FREEBV_SHOT_PART").unwrap_or_else(|_| "U3".into());
    let scene = app.scene.as_ref().unwrap();
    let id = scene.board.find_part(&part).unwrap();
    let pin = scene.board.pin(scene.board.part(id).pins[0]);
    let center = pin.position;
    if !pin.side.visible_from(app.cam.side) {
        app.cam.side = pin.side;
    }
    for (i, scale) in [1.5, 3.0, 6.0, 12.0].into_iter().enumerate() {
        app.cam.center = center;
        app.cam.scale = scale;
        s.idle(&mut app, 3);
        s.shoot(&mut app, &format!("pins-{}-x{scale}", i + 1));
    }
}

/// Net lines on a medium net: the classic solid star, the dashed star,
/// and the dashed spider web (dark and light). Also prints the frame time with
/// the biggest non-ground net of each board selected.
#[test]
#[ignore = "writes screenshots; run by hand"]
fn net_line_shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Shooter::new(dir);
    for (board, tag) in [
        ("gencad/meadow-f7-micro.cad", "meadow"),
        ("external/CutiePi_V2_3.brd.alg", "cutiepi"),
    ] {
        let path = fixture(board);
        if !path.exists() {
            eprintln!("skip {board}");
            continue;
        }
        use crate::settings::NetLines;
        for (look, dark, lines) in [
            ("classic", true, NetLines::Web),
            ("star", true, NetLines::Web),
            ("spider", true, NetLines::Tree),
            ("spider-light", false, NetLines::Tree),
        ] {
            let mut app = new_app();
            app.settings.appearance = if dark {
                crate::settings::Appearance::Dark
            } else {
                crate::settings::Appearance::Light
            };
            let dashed = look != "classic";
            let t = &mut app.settings.trace;
            t.lines = lines;
            t.dashed = dashed;
            t.glow = dashed;
            t.pins_match_lines = dashed;
            t.dim_others = dashed;
            app.open(path.clone());
            s.wait_loaded(&mut app);
            let net = {
                let sc = app.scene.as_ref().unwrap();
                let b = &sc.board;
                (0..b.nets.len())
                    .map(|n| freebv_core::NetId(n as u32))
                    .filter(|&n| {
                        !sc.ground[n.index()] && !sc.nc[n.index()] && b.net(n).pins.len() <= 30
                    })
                    .max_by_key(|&n| b.net(n).pins.len())
                    .unwrap()
            };
            app.actions.push(Action::SelectNet(net));
            s.idle(&mut app, 4);
            s.shoot(&mut app, &format!("netlines-{tag}-{look}"));
        }
        // Frame time with the largest non-ground net selected.
        let mut app = new_app();
        app.open(path.clone());
        s.wait_loaded(&mut app);
        let net = {
            let sc = app.scene.as_ref().unwrap();
            let b = &sc.board;
            (0..b.nets.len())
                .map(|n| freebv_core::NetId(n as u32))
                .filter(|&n| !sc.ground[n.index()] && !sc.nc[n.index()])
                .max_by_key(|&n| b.net(n).pins.len())
                .unwrap()
        };
        let pins = app.scene.as_ref().unwrap().board.net(net).pins.len();
        app.actions.push(Action::SelectNet(net));
        s.idle(&mut app, 3);
        let t0 = std::time::Instant::now();
        s.idle(&mut app, 20);
        eprintln!(
            "{tag}: {pins}-pad net selected: {:?}/frame",
            t0.elapsed() / 20
        );
    }
}

/// Copper tracks: the whole board, then a mid-sized net selected with its
/// tracks lit (dark, light, and with the track layer off).
///
/// ```text
/// FREEBV_SHOT_DIR=/tmp/shots cargo test -p freebv-app --release track_shots -- --ignored
/// ```
#[test]
#[ignore = "writes screenshots; run by hand"]
fn track_shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Shooter::new(dir);
    for (board, tag) in [
        ("kicad/meadow-f7-micro.kicad_pcb", "meadow"),
        ("easyeda-pro/yuzuki-chameleon.epro", "yuzuki"),
        ("external/CutiePi_V2_3.brd.alg", "cutiepi"),
    ] {
        let path = fixture(board);
        if !path.exists() {
            eprintln!("skip {board}");
            continue;
        }
        for look in ["board", "net", "net-light", "net-layer-off"] {
            let mut app = new_app();
            app.settings.appearance = if look == "net-light" {
                crate::settings::Appearance::Light
            } else {
                crate::settings::Appearance::Dark
            };
            app.settings.layers.tracks = look != "net-layer-off";
            app.open(path.clone());
            s.wait_loaded(&mut app);
            if look != "board" {
                let (net, center, scale) = {
                    let sc = app.scene.as_ref().unwrap();
                    let b = &sc.board;
                    let net = (0..b.nets.len())
                        .map(|n| freebv_core::NetId(n as u32))
                        .filter(|&n| {
                            !sc.ground[n.index()] && !sc.nc[n.index()] && b.net(n).pins.len() <= 12
                        })
                        .max_by_key(|&n| b.net(n).tracks.len())
                        .unwrap();
                    let pts = b.net(net).tracks.iter().flat_map(|&i| {
                        let t = &b.tracks[i];
                        [t.start, t.end]
                    });
                    let r = freebv_core::Rect::from_points(pts).unwrap().expanded(100.0);
                    (net, r.center(), 900.0 / r.width().max(r.height()))
                };
                app.actions.push(Action::SelectNet(net));
                s.idle(&mut app, 2);
                app.cam.center = center;
                app.cam.scale = scale;
            }
            s.idle(&mut app, 4);
            s.shoot(&mut app, &format!("tracks-{tag}-{look}"));
        }
    }
}

/// Copper pours: the whole board, zoomed in, a power rail lit, and the
/// inner tracks with the buried vias. Prints how long drawing takes, first
/// with the pours still to be cut into triangles and then again. Boards
/// come from `FREEBV_SHOT_BOARDS` (paths split by `:`) when it is set.
///
/// ```text
/// FREEBV_SHOT_DIR=/tmp/shots cargo test -p freebv-app --release pour_shots -- --ignored --nocapture
/// ```
#[test]
#[ignore = "writes screenshots; run by hand"]
fn pour_shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let boards = match std::env::var_os("FREEBV_SHOT_BOARDS") {
        Some(list) => std::env::split_paths(&list).collect(),
        None => vec![
            fixture("altium/mini_backplane.PcbDoc"),
            fixture("external/CutiePi_V2_3.brd"),
            fixture("external/BeagleBone-AI.brd"),
        ],
    };
    let mut s = Shooter::new(dir);
    for path in boards {
        if !path.exists() {
            eprintln!("skip {}", path.display());
            continue;
        }
        let tag = path.file_stem().unwrap().to_string_lossy().into_owned();
        for look in ["fit", "zoom", "rail", "inner"] {
            let mut app = new_app();
            app.settings.layers.pours = look != "rail";
            app.settings.layers.tracks = true;
            app.settings.layers.inner_tracks = look == "inner";
            app.settings.layers.part_fill = false;
            app.open(path.clone());
            s.wait_loaded(&mut app);
            let sc = app.scene.as_ref().unwrap();
            if look == "rail" {
                let b = &sc.board;
                let rail = (0..b.nets.len())
                    .map(|n| freebv_core::NetId(n as u32))
                    .filter(|n| !sc.ground[n.index()] && !sc.nc[n.index()])
                    .max_by_key(|&n| b.net(n).pours.len());
                app.actions.extend(rail.map(Action::SelectNet));
            }
            if look == "zoom" || look == "inner" {
                app.cam.center = sc.bounds.center();
                app.cam.scale *= 6.0;
            }
            for run in ["first", "again"] {
                let start = std::time::Instant::now();
                s.idle(&mut app, 1);
                eprintln!("{tag} {look} {run}: {:.1?}", start.elapsed());
            }
            s.idle(&mut app, 3);
            s.shoot(&mut app, &format!("pours-{tag}-{look}"));
        }
    }
}

/// A made-up XZZ file with two halves: folded from the top, flipped, and in
/// the butterfly view.
///
/// ```text
/// FREEBV_SHOT_DIR=/tmp/shots cargo test -p freebv-app --release xzz_shots -- --ignored
/// ```
#[test]
#[ignore = "writes screenshots; run by hand"]
fn xzz_shots() {
    use freebv_formats::xzz::synth;
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let key = synth::dummy_key();
    let path = std::env::temp_dir().join(format!("freebv-two-sided-{}.pcb", std::process::id()));
    std::fs::write(&path, synth::two_sided(&key)).unwrap();
    let mut s = Shooter::new(dir);
    for look in ["top", "bottom", "butterfly"] {
        let mut app = new_app();
        app.settings.xzz_key = Some(key.to_text());
        app.settings.layers.tracks = true;
        app.butterfly = look == "butterfly";
        app.open(path.clone());
        s.wait_loaded(&mut app);
        if look == "bottom" {
            app.actions.push(Action::FlipSide(None));
        }
        s.idle(&mut app, 4);
        s.shoot(&mut app, &format!("xzz-{look}"));
    }
    let _ = std::fs::remove_file(&path);
}

/// Net kind colours: a power rail, a clock and a reset net selected on a
/// few boards. Prints what each board's nets were sorted into.
#[test]
#[ignore = "writes screenshots; run by hand"]
fn net_kind_shots() {
    use freebv_core::NetKind;
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Shooter::new(dir);
    for (board, tag) in [
        ("kicad/meadow-f7-micro.kicad_pcb", "meadow"),
        ("external/CutiePi_V2_3.brd.alg", "cutiepi"),
    ] {
        let path = fixture(board);
        if !path.exists() {
            eprintln!("skip {board}");
            continue;
        }
        for kind in [NetKind::Power, NetKind::Clock, NetKind::Reset] {
            let mut app = new_app();
            app.open(path.clone());
            s.wait_loaded(&mut app);
            let net = {
                let sc = app.scene.as_ref().unwrap();
                let b = &sc.board;
                let names: Vec<&str> = (0..b.nets.len())
                    .filter(|&n| sc.kinds[n] == kind)
                    .map(|n| b.nets[n].name.as_str())
                    .collect();
                eprintln!("{tag} {kind:?}: {names:?}");
                (0..b.nets.len())
                    .filter(|&n| sc.kinds[n] == kind)
                    .max_by_key(|&n| b.nets[n].pins.len().min(40))
                    .map(|n| freebv_core::NetId(n as u32))
            };
            let Some(net) = net else { continue };
            app.actions.push(Action::SelectNet(net));
            s.idle(&mut app, 4);
            s.shoot(
                &mut app,
                &format!("kinds-{tag}-{}", kind.label().replace(' ', "-")),
            );
        }
    }
}

/// Not fitted (DNP) parts on the whitequark KiCad board: shown with a
/// dashed outline and empty pads, then hidden by the setting.
#[test]
#[ignore = "writes screenshots; run by hand"]
fn dnp_shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let path = fixture("kicad/whitequark-example.kicad_pcb");
    if !path.exists() {
        eprintln!("skip");
        return;
    }
    let mut s = Shooter::new(dir);
    for hide in [false, true] {
        let mut app = new_app();
        app.settings.hide_not_fitted = hide;
        app.settings.hidden_mode = crate::settings::HiddenMode::Hidden;
        app.open(path.clone());
        s.wait_loaded(&mut app);
        let (center, side) = {
            let sc = app.scene.as_ref().unwrap();
            let i = sc
                .parts
                .iter()
                .position(|p| p.not_fitted.is_some())
                .unwrap();
            let n = sc.parts.iter().filter(|p| p.not_fitted.is_some()).count();
            eprintln!("{n} not fitted parts, first {}", sc.board.parts[i].name);
            (sc.parts[i].bounds.center(), sc.board.parts[i].side)
        };
        if !side.visible_from(app.cam.side) {
            app.cam.side = side;
        }
        app.cam.center = center;
        app.cam.scale = 2.0;
        s.idle(&mut app, 4);
        s.shoot(
            &mut app,
            &format!("dnp-{}", if hide { "hidden" } else { "shown" }),
        );
    }
}

/// Pad shapes around one part of any board, at a few zoom levels.
///
/// ```text
/// FREEBV_SHOT_DIR=/tmp/shots FREEBV_SHOT_BOARD=board.bvr FREEBV_SHOT_PART=U1 \
///     FREEBV_SHOT_SCALES=0.6,2 cargo test -p freebv-app --release pad_shape_shots -- --ignored
/// ```
#[test]
#[ignore = "writes screenshots; run by hand"]
fn pad_shape_shots() {
    let Some(dir) = std::env::var_os("FREEBV_SHOT_DIR").map(PathBuf::from) else {
        eprintln!("set FREEBV_SHOT_DIR");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let board = std::env::var_os("FREEBV_SHOT_BOARD")
        .map(PathBuf::from)
        .unwrap_or_else(|| fixture("gencad/meadow-f7-micro.cad"));
    let part = std::env::var("FREEBV_SHOT_PART").unwrap_or_else(|_| "U3".into());
    let scales: Vec<f32> = std::env::var("FREEBV_SHOT_SCALES")
        .unwrap_or_else(|_| "0.6,2".into())
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    let mut s = Shooter::new(dir);
    let mut app = new_app();
    app.open(board);
    s.wait_loaded(&mut app);
    let scene = app.scene.as_ref().unwrap();
    let id = scene.board.find_part(&part).unwrap();
    let center = scene.parts[id.index()].bounds.center();
    let side = scene.board.part(id).side;
    if !side.visible_from(app.cam.side) {
        app.cam.side = side;
    }
    for (i, scale) in scales.into_iter().enumerate() {
        app.cam.center = center;
        app.cam.scale = scale as _;
        s.idle(&mut app, 3);
        s.shoot(&mut app, &format!("pads-{}-x{scale}", i + 1));
    }
}

/// Every non-ASCII symbol in the app's strings must be in the bundled fonts,
/// or it shows as an empty box.
#[test]
fn ui_symbols_have_glyphs() {
    let sources = [
        include_str!("../admin_ui.rs"),
        include_str!("../ai/mod.rs"),
        include_str!("../ai/ui.rs"),
        include_str!("../ai/tools.rs"),
        include_str!("../ai/links.rs"),
        include_str!("../ai/walk.rs"),
        include_str!("../ai/marks.rs"),
        include_str!("../ai/photos.rs"),
        include_str!("actions.rs"),
        include_str!("canvas.rs"),
        include_str!("frame.rs"),
        include_str!("hud.rs"),
        include_str!("info_panel.rs"),
        include_str!("menus.rs"),
        include_str!("mod.rs"),
        include_str!("nav.rs"),
        include_str!("search_ui.rs"),
        include_str!("settings_ui.rs"),
        include_str!("toolbar.rs"),
        include_str!("../icons.rs"),
        include_str!("../paths.rs"),
        include_str!("widgets.rs"),
        include_str!("windows.rs"),
        include_str!("../device_ui.rs"),
        include_str!("../donors.rs"),
        include_str!("../guide_run_ui.rs"),
        include_str!("../guides_ui.rs"),
        include_str!("../jobs_ui.rs"),
        include_str!("../key_prompt.rs"),
        include_str!("../keys.rs"),
        include_str!("../library_ui.rs"),
        include_str!("../notes.rs"),
        include_str!("../plugins/mod.rs"),
        include_str!("../plugins/ui.rs"),
        include_str!("../plugins/view.rs"),
        include_str!("../plugins/browse.rs"),
        include_str!("../plugins/install.rs"),
        include_str!("plugins_glue.rs"),
        include_str!("../notes_ui.rs"),
        include_str!("../readings_ui.rs"),
        include_str!("../render.rs"),
        include_str!("../schematic.rs"),
        include_str!("../settings.rs"),
        include_str!("../search.rs"),
        include_str!("../servers_ui.rs"),
        include_str!("../server_ai_admin.rs"),
        include_str!("../server_plugins.rs"),
        include_str!("../server_plugins_admin.rs"),
        include_str!("../ai/server.rs"),
        include_str!("../ai/ui.rs"),
        include_str!("../server_blocked.rs"),
        include_str!("../server_browser.rs"),
        include_str!("../server_submissions.rs"),
        include_str!("../server_submit.rs"),
        include_str!("../update.rs"),
    ];
    let mut used: Vec<char> = Vec::new();
    for src in sources {
        for line in src.lines().filter(|l| !l.trim_start().starts_with("//")) {
            // Only text inside string literals is drawn.
            for (i, part) in line.split('"').enumerate() {
                if i % 2 == 1 {
                    used.extend(part.chars().filter(|c| !c.is_ascii()));
                }
            }
        }
    }
    used.sort();
    used.dedup();
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(RawInput::default(), |_| {});
    out.textures_delta.clear();
    let font = egui::FontId::proportional(14.0);
    let missing: Vec<char> = used
        .into_iter()
        .filter(|&c| !ctx.fonts_mut(|f| f.has_glyphs(&font, &c.to_string())))
        .collect();
    assert!(missing.is_empty(), "no glyph for {missing:?}");
}

/// Frame-by-frame trace of a long wheel zoom in and back out: worst
/// frames, full texture re-uploads and the font atlas size.
#[test]
#[ignore = "timing; run by hand in release"]
fn zoom_trace() {
    let names = std::env::var("FREEBV_TRACE_BOARDS")
        .unwrap_or_else(|_| "gencad/meadow-f7-micro.cad,external/BeagleBone-AI.brd.alg".into());
    let ppp: f32 = std::env::var("FREEBV_TRACE_PPP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2.0);
    for name in names.split(',') {
        let p = fixture(name);
        if !p.is_file() {
            eprintln!("{name}: missing");
            continue;
        }
        let mut s = Shooter::new(std::env::temp_dir());
        s.ctx.set_pixels_per_point(ppp);
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.open(p);
        s.wait_loaded(&mut app);
        if let Ok(pdf) = std::env::var("FREEBV_TRACE_PDF") {
            app.open(fixture(&pdf));
            for _ in 0..200 {
                s.frame(&mut app, vec![]);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let c = app.main_vp.0.center() + Vec2::new(37.0, 21.0);
        s.frame(&mut app, vec![Event::PointerMoved(c)]);
        let mut warm = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0);
        while !app.text_warm.is_empty() {
            let t = std::time::Instant::now();
            s.frame(&mut app, vec![]);
            let e = t.elapsed();
            warm = (warm.0 + e, warm.1.max(e), warm.2 + 1);
        }
        eprintln!(
            "== {name} @ ppp {ppp}: {} chars, warm-up {} frames, {:?} total, {:?} max, fill {:.2}",
            app.scene.as_ref().unwrap().label_chars.chars().count(),
            warm.2,
            warm.0,
            warm.1,
            s.ctx.fonts(|f| f.font_atlas_fill_ratio())
        );
        for pass in 0..2 {
            let mut times = Vec::new();
            let (mut full, mut px) = (0, 0usize);
            for dy in [1.0f32, -1.0] {
                for _ in 0..60 {
                    let ev = vec![Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: Vec2::new(0.0, dy),
                        modifiers: Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                    }];
                    let t = std::time::Instant::now();
                    let out = s.frame(&mut app, ev);
                    let _ = s.ctx.tessellate(out.shapes, out.pixels_per_point);
                    times.push(t.elapsed());
                    px += s.tex_px;
                    full += out_full(&s);
                }
            }
            times.sort();
            let n = times.len();
            eprintln!(
                "pass {pass}: median {:?} p95 {:?} max {:?}  tex px {px}  full uploads {full}  atlas {:?} fill {:.2}  scale {:.3}",
                times[n / 2],
                times[n * 95 / 100],
                times[n - 1],
                s.ctx.fonts(|f| f.font_image_size()),
                s.ctx.fonts(|f| f.font_atlas_fill_ratio()),
                app.cam.scale,
            );
        }
    }
    fn out_full(s: &Shooter) -> usize {
        s.last_full
    }
}

/// 4000 parts of 25 pins on a grid, pin 1 of each on GND.
fn synthetic_scene() -> Scene {
    use freebv_core::{BoardBuilder, PartSpec, PinSpec};
    let mut b = BoardBuilder::new();
    for i in 0..4000u32 {
        let side = if i % 3 == 0 { Side::Bottom } else { Side::Top };
        let p = b.add_part(PartSpec::new(format!("U{i}"), side));
        let (x0, y0) = ((i % 80) as f64 * 300.0, (i / 80) as f64 * 300.0);
        for k in 0..25u32 {
            let net = if k == 0 {
                "GND".to_string()
            } else {
                format!("N{}", (i * 7 + k * 13) % 9000)
            };
            b.add_pin(
                p,
                PinSpec::at(Point::new(
                    x0 + (k % 5) as f64 * 40.0,
                    y0 + (k / 5) as f64 * 40.0,
                ))
                .net(net),
            );
        }
    }
    Scene::new(
        b.finish(),
        "big.brd".into(),
        freebv_formats::Format::Brd.name(),
    )
}

/// Load time of every fixture board: parsing, then building the scene
/// (spatial grids, pad geometry).
#[test]
#[ignore = "timing; run by hand in release"]
fn load_times() {
    let root = fixture("");
    let mut files: Vec<PathBuf> = Vec::new();
    for d in std::fs::read_dir(&root).unwrap().flatten() {
        if d.path().is_dir() {
            for f in std::fs::read_dir(d.path()).unwrap().flatten() {
                let p = f.path();
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !matches!(ext, "pdf" | "md" | "sh" | "txt") && p.is_file() {
                    files.push(p);
                }
            }
        }
    }
    files.sort();
    let options = freebv_formats::LoadOptions::default();
    for p in files {
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        let t = std::time::Instant::now();
        let loaded = match freebv_formats::load_path_with(&p, &options) {
            Ok(l) => l,
            Err(e) => {
                eprintln!(
                    "{:<48} error: {e}",
                    p.strip_prefix(&root).unwrap().display()
                );
                continue;
            }
        };
        let parse = t.elapsed();
        let pins = loaded.board.pins.len();
        let t = std::time::Instant::now();
        let _scene = Scene::new(loaded.board, p.clone(), loaded.format_name);
        let scene = t.elapsed();
        eprintln!(
            "{:<48} {:>8} KB {:>7} pins  parse {:>9.2?}  scene {:>9.2?}",
            p.strip_prefix(&root).unwrap().display(),
            size / 1024,
            pins,
            parse,
            scene
        );
    }
}

/// What the board view is made of on a big board, fitted: shape counts by
/// kind and their triangles.
#[test]
#[ignore = "diagnostic; run by hand"]
fn shape_census() {
    let name =
        std::env::var("FREEBV_TRACE_BOARDS").unwrap_or("external/BeagleBone-AI.brd.alg".into());
    let mut s = Shooter::new(std::env::temp_dir());
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    if name == "synthetic" {
        app.install(synthetic_scene(), [None, None]);
        s.idle(&mut app, 3);
    } else {
        app.open(fixture(&name));
        s.wait_loaded(&mut app);
    }
    if std::env::var_os("FREEBV_CENSUS_ZOOM").is_some() {
        app.actions.push(Action::Fit);
        s.idle(&mut app, 3);
        let c = app.main_vp.0.center();
        for dy in [1.0f32, -1.0] {
            for _ in 0..30 {
                s.frame(
                    &mut app,
                    vec![
                        Event::PointerMoved(c),
                        Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            delta: Vec2::new(0.0, dy),
                            modifiers: Modifiers::NONE,
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                        },
                    ],
                );
            }
        }
        eprintln!("scale after zooming {}", app.cam.scale);
    }
    app.actions.push(Action::Fit);
    if let Some(n) = std::env::var("FREEBV_CENSUS_NET")
        .ok()
        .and_then(|n| n.parse().ok())
    {
        app.actions.push(Action::SelectNet(NetId(n)));
    }
    s.idle(&mut app, 3);
    if std::env::var_os("FREEBV_CENSUS_HOVER").is_some() {
        let c = app.main_vp.0.center();
        s.frame(&mut app, vec![Event::PointerMoved(c)]);
        s.idle(&mut app, 30);
    }
    let t = std::time::Instant::now();
    let out = s.frame(&mut app, vec![]);
    eprintln!(
        "scale {}  frame {:?}  board draw {:?}",
        app.cam.scale,
        t.elapsed(),
        app.last_board_draw
    );
    let mut counts: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    let mut paths: Vec<(usize, usize, f32, bool, bool)> = Vec::new();
    for cs in out.shapes {
        if let egui::Shape::Path(p) = &cs.shape {
            let prims = s.ctx.tessellate(vec![cs.clone()], 2.0);
            let tris: usize = prims
                .iter()
                .map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                    _ => 0,
                })
                .sum();
            paths.push((
                tris,
                p.points.len(),
                p.stroke.width,
                p.closed,
                p.fill != Color32::TRANSPARENT,
            ));
        }
        let kind = format!("{:?}", cs.shape)
            .split(['(', ' ', '{'])
            .next()
            .unwrap()
            .to_string();
        let prims = s.ctx.tessellate(vec![cs], 2.0);
        let tris: usize = prims
            .iter()
            .map(|p| match &p.primitive {
                egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                _ => 0,
            })
            .sum();
        let e = counts.entry(kind).or_default();
        e.0 += 1;
        e.1 += tris;
    }
    for (k, (n, t)) in counts {
        eprintln!("{k:<16} {n:>8} shapes {t:>9} tris");
    }
    paths.sort_by_key(|p| std::cmp::Reverse(p.0));
    for p in paths.iter().take(8) {
        eprintln!(
            "path tris {} points {} width {} closed {} filled {}",
            p.0, p.1, p.2, p.3, p.4
        );
    }
    let pts: usize = paths.iter().map(|p| p.1).sum();
    eprintln!("paths: {} points total", pts);
}

/// Performance budgets, run by CI in release (`cargo test -p freebv-app
/// --release perf_budgets -- --ignored --nocapture`). Counts (triangles,
/// texture uploads) have tight budgets: they don't depend on the machine.
/// Times have loose ones, several times what a CI runner needs, so only a
/// real regression trips them. Boards under `external/` are skipped when
/// missing unless `FREEBV_REQUIRE_EXTERNAL` is set.
#[test]
#[ignore = "performance; run in release"]
fn perf_budgets() {
    use std::time::{Duration, Instant};
    struct Budget {
        board: &'static str,
        load: Duration,
        fit_tris: usize,
        draw: Duration,
    }
    let ms = Duration::from_millis;
    let budgets = [
        Budget {
            board: "bvr/whitequark-example.bvr",
            load: ms(150),
            fit_tris: 70_000,
            draw: ms(15),
        },
        Budget {
            board: "gencad/meadow-f7-micro.cad",
            load: ms(150),
            fit_tris: 65_000,
            draw: ms(15),
        },
        Budget {
            board: "kicad/whitequark-example.kicad_pcb",
            load: ms(600),
            fit_tris: 100_000,
            draw: ms(20),
        },
        Budget {
            board: "external/BeagleBone-AI.brd.alg",
            load: ms(1500),
            fit_tris: 115_000,
            draw: ms(20),
        },
        Budget {
            board: "external/CutiePi_V2_3.brd.alg",
            load: ms(600),
            fit_tris: 105_000,
            draw: ms(20),
        },
        Budget {
            board: "synthetic",
            load: ms(1000),
            fit_tris: 320_000,
            draw: ms(40),
        },
    ];
    let require_external = std::env::var_os("FREEBV_REQUIRE_EXTERNAL").is_some();
    let mut failures = Vec::new();
    let mut report = String::from(
        "| board | load | fit triangles | idle frame | zoom median | zoom p95 | zoom worst | glyph upload px | atlas fill |\n|---|---|---|---|---|---|---|---|---|\n",
    );
    let wheel = |dy: f32| {
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, dy),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        }]
    };
    for b in &budgets {
        let mut check = |ok: bool, what: String| {
            if !ok {
                failures.push(format!("{}: {what}", b.board));
            }
        };
        // Load: parse and build the scene, as the loading thread does.
        let t = Instant::now();
        let scene = if b.board == "synthetic" {
            synthetic_scene()
        } else {
            let p = fixture(b.board);
            if !p.is_file() {
                assert!(!require_external, "{} missing", p.display());
                eprintln!("{}: missing, skipped", b.board);
                continue;
            }
            let (scene, _) = load_scene(&p, &freebv_formats::LoadOptions::default())
                .unwrap_or_else(|_| panic!("{} failed to load", b.board));
            scene
        };
        let load = t.elapsed();
        check(
            load <= b.load,
            format!("load took {load:?}, budget {:?}", b.load),
        );

        let mut s = Shooter::new(std::env::temp_dir());
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        s.idle(&mut app, 2);
        app.install(scene, [None, None]);
        s.idle(&mut app, 2);
        app.actions.push(Action::Fit);
        // Let the text sizes warm up.
        for _ in 0..40 {
            s.frame(&mut app, vec![]);
        }
        assert!(app.text_warm.is_empty());
        let c = app.main_vp.0.center() + Vec2::new(37.0, 21.0);
        s.frame(&mut app, vec![Event::PointerMoved(c)]);

        // Idle frame at fit: triangles and board drawing time.
        let mut draws = Vec::new();
        let mut tris = 0;
        for _ in 0..10 {
            let out = s.frame(&mut app, vec![]);
            draws.push(app.last_board_draw);
            let prims = s.ctx.tessellate(out.shapes, out.pixels_per_point);
            tris = prims
                .iter()
                .map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                    _ => 0,
                })
                .sum::<usize>();
        }
        draws.sort();
        let draw = draws[draws.len() / 2];
        check(
            tris <= b.fit_tris,
            format!("{tris} triangles at fit, budget {}", b.fit_tris),
        );
        check(
            draw <= b.draw,
            format!("board view took {draw:?} at fit, budget {:?}", b.draw),
        );

        // Wheel zoom all the way in and back out, twice: frame times,
        // glyph uploads and whole-atlas re-uploads.
        let mut times = Vec::new();
        let (mut px, mut full) = (0usize, 0usize);
        for _ in 0..2 {
            for dy in [1.0f32, -1.0] {
                for _ in 0..40 {
                    let t = Instant::now();
                    let out = s.frame(&mut app, wheel(dy));
                    let _ = s.ctx.tessellate(out.shapes, out.pixels_per_point);
                    times.push(t.elapsed());
                    px += s.tex_px;
                    full += s.last_full;
                }
            }
        }
        times.sort();
        let n = times.len();
        let (median, p95, worst) = (times[n / 2], times[n * 95 / 100], times[n - 1]);
        let fill = s.ctx.fonts(|f| f.font_atlas_fill_ratio());
        check(
            median <= ms(10),
            format!("zoom median frame {median:?}, budget 10ms"),
        );
        check(
            p95 <= ms(30),
            format!("zoom p95 frame {p95:?}, budget 30ms"),
        );
        check(
            worst <= ms(60),
            format!("zoom worst frame {worst:?}, budget 60ms"),
        );
        check(
            px <= 200_000,
            format!("zooming uploaded {px} glyph px, budget 200000"),
        );
        check(
            full == 0,
            format!("zooming re-uploaded the whole font atlas {full} times"),
        );
        check(
            fill <= 0.5,
            format!("font atlas {:.0}% full after zooming", fill * 100.0),
        );

        let line = format!(
            "| {} | {load:.1?} | {tris} | {draw:.2?} | {median:.2?} | {p95:.2?} | {worst:.2?} | {px} | {:.0}% |\n",
            b.board,
            fill * 100.0
        );
        eprint!("{line}");
        report.push_str(&line);
    }
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
            let _ = writeln!(f, "### Performance budgets\n\n{report}");
        }
    }
    assert!(failures.is_empty(), "over budget:\n{}", failures.join("\n"));
}

/// An authenticator code (RFC 6238, SHA-1, 30 s, 6 digits).
fn totp(base32: &str) -> String {
    totp_at(base32, 0)
}

/// The code `shift` 30-second steps from now.
fn totp_at(base32: &str, shift: u64) -> String {
    use hmac::{Hmac, Mac};
    let mut bits = 0u64;
    let mut n = 0;
    let mut key = Vec::new();
    for c in base32.chars().filter(|c| *c != '=') {
        let v = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"
            .find(c.to_ascii_uppercase())
            .unwrap() as u64;
        bits = (bits << 5) | v;
        n += 5;
        if n >= 8 {
            n -= 8;
            key.push((bits >> n) as u8);
        }
    }
    let step = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 30
        + shift;
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(&key).unwrap();
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let o = (h[19] & 0xf) as usize;
    let v = u32::from_be_bytes([h[o] & 0x7f, h[o + 1], h[o + 2], h[o + 3]]);
    format!("{:06}", v % 1_000_000)
}

/// The Servers and Admin windows against a real FreeBV_SRV that has no admin
/// yet. Start one, then:
///
/// ```text
/// FREEBV_TEST_SERVER=127.0.0.1:8443 FREEBV_TEST_SETUP_TOKEN=... FREEBV_SHOT_DIR=/tmp/shots \
///     cargo test -p freebv-app --release servers_live -- --ignored
/// ```
#[test]
#[ignore]
fn servers_live() {
    use crate::admin_ui::Tab;
    use crate::servers_ui::Act;
    use freebv_client::api::join::{CreateInvite, SignupRequest};
    use freebv_client::api::settings::{JoinMode, JoinQuestion};
    let (Ok(addr), Ok(token)) = (
        std::env::var("FREEBV_TEST_SERVER"),
        std::env::var("FREEBV_TEST_SETUP_TOKEN"),
    ) else {
        eprintln!("FREEBV_TEST_SERVER / FREEBV_TEST_SETUP_TOKEN not set; skipped");
        return;
    };
    let out =
        PathBuf::from(std::env::var("FREEBV_SHOT_DIR").unwrap_or_else(|_| "/tmp/shots".into()));
    std::fs::create_dir_all(&out).unwrap();
    let data = std::env::temp_dir().join(format!("freebv-servers-live-{}", std::process::id()));
    let mut app = new_app();
    app.servers.path = Some(data.join("servers.json"));
    let mut s = Shooter::new(out);
    let wait = |s: &mut Shooter, app: &mut FreeBv| {
        for _ in 0..1500 {
            s.frame(app, vec![]);
            if !app.servers.test_busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        s.idle(app, 3);
        if let Some(e) = app.servers.test_error() {
            panic!("{e}");
        }
    };
    let ctx = s.ctx.clone();

    app.servers.test_address(&addr);
    s.idle(&mut app, 2);
    // A server listening on every interface announces itself here.
    let mut lan = None;
    for _ in 0..600 {
        s.frame(&mut app, vec![]);
        lan = app.servers.test_lan();
        if lan.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    eprintln!("on this network: {lan:?}");
    s.idle(&mut app, 2);
    s.shoot(&mut app, "servers-1-add");
    app.servers.act(&ctx, Act::Probe);
    wait(&mut s, &mut app);
    s.shoot(&mut app, "servers-2-fingerprint");
    app.servers.test_confirm();
    app.servers.act(&ctx, Act::AddServer);
    wait(&mut s, &mut app);
    let pw = "correct horse battery staple";
    app.servers.test_auth("morok", pw, &token);
    s.shoot(&mut app, "servers-3-setup");
    app.servers.act(&ctx, Act::Setup);
    wait(&mut s, &mut app);
    assert_eq!(app.servers.test_me().unwrap().role, "admin");
    app.servers.test_page(false);
    app.servers.test_two_factor(pw, "");
    app.servers.act(&ctx, Act::TwoFactorBegin);
    wait(&mut s, &mut app);
    s.shoot(&mut app, "servers-4-two-factor");
    let secret = app.servers.test_secret().unwrap();
    app.servers.test_two_factor("", &totp(&secret));
    app.servers.act(&ctx, Act::TwoFactorEnable);
    wait(&mut s, &mut app);
    assert!(app.servers.test_me().unwrap().two_factor);
    s.shoot(&mut app, "servers-5-account");
    // The saved list keeps the session, readable only by this user.
    let saved = crate::servers_ui::ServerList::load(&data.join("servers.json"));
    assert!(saved.servers[0].token.is_some());
    assert!(saved.servers[0].fingerprint.is_some());

    // Some people and requests to look at.
    let c = saved.servers[0].client().unwrap();
    let mut st = c.settings().unwrap();
    st.name = "Morok's repair bench".into();
    st.description = "Boards, schematics and notes for the shop.".into();
    st.join_mode = JoinMode::PublicWithApproval;
    st.join_questions = vec![JoinQuestion {
        id: "work".into(),
        text: "What do you repair?".into(),
        required: true,
        choices: Vec::new(),
    }];
    c.set_settings(&st).unwrap();
    for (u, r) in [
        ("ana_tech", Some("uploader")),
        ("ben", Some("moderator")),
        ("carla", None),
    ] {
        c.create_user(&freebv_client::api::admin::CreateUser {
            username: u.into(),
            password: "a long enough password".into(),
            role: r.map(str::to_owned),
        })
        .unwrap();
    }
    c.create_invite(&CreateInvite {
        uses: Some(3),
        note: "Weekend course".into(),
        ..Default::default()
    })
    .unwrap();
    let mut stranger = freebv_client::Client::new(&addr, saved.servers[0].trust()).unwrap();
    stranger
        .signup(&SignupRequest {
            username: "dmitri".into(),
            password: "a long enough password".into(),
            answers: [(
                "work".to_owned(),
                "MacBook logic boards, mostly A2338".to_owned(),
            )]
            .into_iter()
            .collect(),
            note: "Found you through the forum.".into(),
            ..Default::default()
        })
        .unwrap();

    // Some files, moved to another folder on the server.
    let files = data.join("upload");
    std::fs::create_dir_all(&files).unwrap();
    for i in 0..5 {
        let p = files.join(format!("board{i}.brd"));
        std::fs::write(&p, format!("PART U{i} NET PP3V3\n").repeat(5000)).unwrap();
        c.upload_file(&p, false).unwrap();
    }
    c.storage_move(&freebv_client::api::storage::StorageTarget::Local {
        folder: format!("blobs-{}", std::process::id()),
    })
    .unwrap();
    for _ in 0..200 {
        let st = c.storage().unwrap();
        let state = st.last_move.unwrap().state;
        if state != freebv_client::api::storage::MoveState::Copying {
            assert_eq!(state, freebv_client::api::storage::MoveState::Done);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    for (i, tab) in [
        Tab::Settings,
        Tab::People,
        Tab::Roles,
        Tab::Invites,
        Tab::Joins,
        Tab::Storage,
        Tab::Audit,
    ]
    .into_iter()
    .enumerate()
    {
        app.servers.test_open_admin(tab);
        s.idle(&mut app, 2);
        wait(&mut s, &mut app);
        if let Some(e) = app.servers.admin.test_error() {
            panic!("{tab:?}: {e}");
        }
        s.shoot(&mut app, &format!("admin-{}-{tab:?}", i + 1).to_lowercase());
    }
    app.servers.admin.close();

    // Shared AI help: the admin turns it on with a (made-up) key, a
    // moderator gives someone credits, and the AI panel offers the server.
    let mut ai = c.ai_admin().unwrap().settings;
    ai.enabled = true;
    ai.max_photos = 4;
    c.set_ai_settings(&ai).unwrap();
    c.set_ai_key(
        Some("sk-ant-api03-made-up-key-for-screenshots-7f3a"),
        &totp_at(&secret, 1),
    )
    .unwrap();
    c.ai_user(
        "ana_tech",
        &freebv_client::api::ai::AiUserAction::Credits {
            amount: 500,
            reason: "Thanks for the A2338 notes".into(),
        },
    )
    .unwrap();
    app.servers.test_open_admin(Tab::Ai);
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    for _ in 0..300 {
        s.frame(&mut app, vec![]);
        if !app.servers.admin.test_ai_busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.idle(&mut app, 3);
    s.shoot(&mut app, "admin-8-ai");
    app.servers.admin.close();
    app.servers.open = false;
    app.open(fixture("gencad/meadow-f7-micro.cad"));
    s.wait_loaded(&mut app);
    let p = crate::ai::demo::server_panel(&addr, data.join("servers.json"));
    crate::ai::install(&mut app.panels, &mut app.overlays, p);
    app.panels.set_open(crate::ai::PANEL_ID, true);
    for _ in 0..200 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "ai-server-1-age");
    c.ai_confirm_age().unwrap();
    let p = crate::ai::demo::server_panel(&addr, data.join("servers.json"));
    crate::ai::install(&mut app.panels, &mut app.overlays, p);
    app.panels.set_open(crate::ai::PANEL_ID, true);
    for _ in 0..200 {
        s.idle(&mut app, 1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    s.shoot(&mut app, "ai-server-2-ready");
    app.panels.set_open(crate::ai::PANEL_ID, false);
    app.servers.open = true;

    // Devices. Computer A uploads the open board's device with its
    // schematic.
    let wait_device = |s: &mut Shooter, app: &mut FreeBv| {
        for _ in 0..3000 {
            s.frame(app, vec![]);
            if app.device.busy().is_none() && app.loading.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        s.idle(app, 3);
    };
    app.notes.store = Some(freebv_store::Store::at(data.join("computer-a")));
    app.open(fixture("brd/mlab-ALTIMET02.brd"));
    s.wait_loaded(&mut app);
    app.actions.push(Action::CreateDevice);
    s.idle(&mut app, 2);
    {
        let d = app.device.device.as_mut().expect("device made");
        d.name = "MLAB ALTIMET02 altimeter".into();
        d.brand = "MLAB".into();
        d.board_number = "ALTIMET02".into();
        d.tags = vec!["sensor".into(), "open-hardware".into()];
        for f in &mut d.files {
            f.licence = freebv_store::Licence::OpenHardware;
        }
    }
    app.actions.push(Action::AddDeviceFile(
        fixture("mlab-ALTIMET02-schematic.pdf"),
        freebv_store::FileKind::Schematic,
    ));
    s.idle(&mut app, 2);
    app.device.open = true;
    app.actions.push(Action::UploadDevice {
        server: 0,
        public: true,
    });
    wait_device(&mut s, &mut app);
    let mine = c
        .devices(&freebv_client::api::device::DeviceQuery {
            mine: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(mine.devices.len(), 1, "uploaded");
    assert_eq!(mine.devices[0].pdfs, 1);
    s.shoot(&mut app, "devices-1-upload");
    app.device.open = false;

    // Notes sync: a note written on computer A goes to the server.
    app.notes
        .state
        .add_note(freebv_store::Target::Board, "Synced from computer A");
    app.notes.save();
    app.servers.list.servers[0].sync = true;
    let srv = app.servers.list.servers[0].clone();
    let sync_wait = |s: &mut Shooter, app: &mut FreeBv| {
        for _ in 0..3000 {
            s.frame(app, vec![]);
            if !app.notes_sync.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    app.notes_sync.request(&srv);
    s.idle(&mut app, 2);
    sync_wait(&mut s, &mut app);
    let st = app.notes_sync.status[&crate::notes_sync::key(&srv)].clone();
    assert_eq!(st.error, None);
    assert!(st.sent >= 1, "{st:?}");

    // Carla may only submit: her copy of the device goes for review with
    // the note, and a moderator sees it in the queue.
    let mut carla = freebv_client::Client::new(&addr, saved.servers[0].trust()).unwrap();
    carla
        .login("carla", "a long enough password", None, "test")
        .unwrap();
    let dev = app.device.device.clone().expect("device");
    let sent =
        crate::server_submit::submit(&carla, app.notes.store.as_ref().unwrap(), &dev, "test")
            .unwrap();
    assert!(sent.contains("for review"), "{sent}");
    let subs = c
        .submissions(&freebv_client::api::submission::SubmissionQuery::default())
        .unwrap();
    assert_eq!(subs.submissions.len(), 1);
    assert!(subs.submissions[0].records >= 1, "the note went along");
    let srv0 = app.servers.list.servers[0].clone();
    app.servers.test_open_admin(Tab::Submissions);
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    assert_eq!(
        app.servers.admin.test_review_names(),
        ["MLAB ALTIMET02 altimeter"]
    );
    assert!(app
        .servers
        .admin
        .test_review_pick(&ctx, &srv0, "MLAB ALTIMET02 altimeter"));
    wait(&mut s, &mut app);
    s.shoot(&mut app, "admin-8-submissions");
    // Open it to look at before deciding: downloaded, not saved.
    let before = app.notes.store.as_ref().unwrap().load_device(dev.id);
    app.servers.admin.test_review_preview(&srv0);
    wait_device(&mut s, &mut app);
    s.wait_loaded(&mut app);
    assert_eq!(app.device.busy(), None);
    assert!(app.scene.is_some(), "the submitted board is open");
    assert_eq!(
        app.notes.store.as_ref().unwrap().load_device(dev.id),
        before,
        "previewing doesn't change saved devices"
    );
    let blocked = freebv_store::BlobId::of(b"a leaked vendor file");
    c.block_file(&freebv_client::api::moderation::BlockRequest {
        hash: blocked,
        reason: "Leaked vendor boardview".into(),
        remove_from_devices: true,
    })
    .unwrap();
    app.servers.test_open_admin(Tab::Blocked);
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    s.shoot(&mut app, "admin-9-blocked");
    app.servers.admin.close();

    // Someone else's devices, for the list.
    let mut ana = freebv_client::Client::new(&addr, saved.servers[0].trust()).unwrap();
    ana.login("ana_tech", "a long enough password", None, "test")
        .unwrap();
    for (i, (name, board)) in [
        ("Arduino Uno R3", "A000066"),
        ("Meadow F7 Micro", "F7-micro"),
        ("Stackchan pan-tilt", "M5-PT"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = files.join(format!("board{i}.brd"));
        let st = ana.upload_file(&p, false).unwrap();
        let mut d = freebv_store::Device::new(name);
        d.board_number = board.into();
        d.files.push(freebv_store::DeviceFile {
            blob: st.hash,
            name: format!("{board}.brd"),
            size: st.size,
            kind: freebv_store::FileKind::Boardview,
            licence: freebv_store::Licence::CcBySa,
            label: String::new(),
        });
        ana.create_device(&freebv_client::api::device::SaveDevice {
            device: d,
            visibility: freebv_client::api::device::Visibility::Public,
        })
        .unwrap();
    }
    app.servers.test_page(true);
    app.servers.browse.reset();
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    assert_eq!(app.servers.browse.test_names().len(), 4);
    s.shoot(&mut app, "devices-2-list");

    // Groups: Morok makes a shop group with Ana; Ana shares a private
    // device with it, and it shows up in Morok's list.
    let c_me = app.servers.list.servers[0].client().unwrap();
    let shop = c_me.create_group("Shop bench").unwrap();
    c_me.set_member(&shop.id, "ana_tech", false).unwrap();
    let p = files.join("ana-private.brd");
    std::fs::write(&p, "ana's private board").unwrap();
    let st = ana.upload_file(&p, true).unwrap();
    let mut pd = freebv_store::Device::new("Ana's bench board");
    pd.files.push(freebv_store::DeviceFile {
        blob: st.hash,
        name: "bench.brd".into(),
        size: st.size,
        kind: freebv_store::FileKind::Boardview,
        licence: freebv_store::Licence::OwnWork,
        label: String::new(),
    });
    ana.create_device(&freebv_client::api::device::SaveDevice {
        device: pd.clone(),
        visibility: freebv_client::api::device::Visibility::Private,
    })
    .unwrap();
    ana.share_device(&pd.id, &shop.id, false).unwrap();
    app.servers.browse.reset();
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    assert!(app
        .servers
        .browse
        .test_names()
        .contains(&"Ana's bench board".to_owned()));
    app.servers.test_page_groups();
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    s.shoot(&mut app, "devices-5-groups");
    app.servers.test_page(true);
    app.servers.browse.reset();
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);

    // Search looks inside the files once the server has read them.
    let mut found = Vec::new();
    for _ in 0..100 {
        app.servers.browse.test_search("MISO");
        s.idle(&mut app, 2);
        wait(&mut s, &mut app);
        found = app.servers.browse.test_matches("MLAB ALTIMET02 altimeter");
        if !found.is_empty() && app.servers.browse.test_pending() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(found.iter().any(|n| n == "MISO"), "{found:?}");
    assert_eq!(
        app.servers.browse.test_names(),
        ["MLAB ALTIMET02 altimeter"]
    );
    app.servers.browse.test_search("MS5611");
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);
    assert_eq!(
        app.servers.browse.test_names(),
        ["MLAB ALTIMET02 altimeter"]
    );
    s.shoot(&mut app, "devices-3-search");
    app.servers.browse.test_search("");
    s.idle(&mut app, 2);
    wait(&mut s, &mut app);

    // Computer B has none of the files: opening downloads them and shows
    // the board with its schematic.
    let b = data.join("computer-b");
    app.notes.store = Some(freebv_store::Store::at(b.clone()));
    assert!(app.servers.test_open_device("MLAB ALTIMET02 altimeter"));
    s.idle(&mut app, 2);
    wait_device(&mut s, &mut app);
    let scene = app.scene.as_ref().expect("board open");
    assert!(scene.path.starts_with(&b), "{}", scene.path.display());
    assert_eq!(
        app.device.device.as_ref().map(|d| d.name.as_str()),
        Some("MLAB ALTIMET02 altimeter")
    );
    for _ in 0..500 {
        s.frame(&mut app, vec![]);
        if app.sch.path.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(app.sch.path.as_ref().is_some_and(|p| p.starts_with(&b)));

    // Computer B syncs and gets the note into the open board.
    app.notes_sync.request(&srv);
    s.idle(&mut app, 2);
    sync_wait(&mut s, &mut app);
    let st = app.notes_sync.status[&crate::notes_sync::key(&srv)].clone();
    assert_eq!(st.error, None);
    assert!(
        app.notes
            .state
            .live_notes()
            .any(|n| n.text == "Synced from computer A"),
        "{st:?}"
    );
    app.servers.test_page(false);
    s.shoot(&mut app, "devices-4-sync");
    community_notes_live(&c, &data.join("servers.json"));
    let _ = std::fs::remove_dir_all(data);
}

/// Publishes a note on the open board and finds it the way Claude does.
fn community_notes_live(c: &freebv_client::Client, servers: &std::path::Path) {
    use freebv_client::api::device::{Device, DeviceFile, FileKind, Licence};
    use freebv_client::api::submission::{Review, ReviewAction, SubmitRequest};
    use freebv_client::api::sync::{SyncItem, SyncRecord};
    let board = fixture("gencad/meadow-f7-micro.cad");
    let staged = c.upload_staged(&board).unwrap();
    let mut d = Device::new("Meadow F7 Micro");
    d.files.push(DeviceFile {
        blob: staged.hash,
        name: "meadow-f7-micro.cad".into(),
        size: 0,
        kind: FileKind::Boardview,
        licence: Licence::Unknown,
        label: String::new(),
    });
    let note = freebv_store::Note::new(
        freebv_store::Target::net("/EN_3V3"),
        "No 3.3 V: R22 was open. #replaced",
    );
    let sub = c
        .submit(&SubmitRequest {
            target: None,
            device: d,
            records: vec![SyncItem {
                board: staged.hash,
                record: SyncRecord::Note(note),
            }],
            message: String::new(),
        })
        .unwrap();
    let published = sub.published.unwrap_or_else(|| {
        let r = Review {
            action: ReviewAction::Approve,
            message: String::new(),
            updated: None,
        };
        let done = c.review_submission(&sub.id, &r).unwrap();
        done.published.unwrap()
    });
    for _ in 0..100 {
        let v = crate::ai::demo::search_notes(servers, &board, "R22 3.3 V");
        if let Some(n) = v["notes"].as_array().and_then(|n| n.first()) {
            eprintln!("{v:#}");
            assert_eq!(n["same_board_file"], true);
            assert_eq!(n["on"]["name"], "/EN_3V3");
            assert_eq!(n["by"], "morok");
            // Gone at once with its device.
            c.delete_device(&published).unwrap();
            let v = crate::ai::demo::search_notes(servers, &board, "R22 3.3 V");
            assert_eq!(v["notes"], serde_json::json!([]));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the published note was not found");
}
