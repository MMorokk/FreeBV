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
        }
    }

    fn frame(&mut self, app: &mut FreeBv, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1.0 / 30.0;
        let input = RawInput {
            screen_rect: Some(ScreenRect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let out = self.ctx.run_ui(input, |ui| app.show(ui));
        self.tex.apply(&out.textures_delta);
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
        let img = softshot::render(&prims, &self.tex, size, PPP, Color32::BLACK);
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
    app2.settings.dark = false;
    let mut s = Shooter::new(dir.clone());
    app2.open(meadow);
    s.wait_loaded(&mut app2);
    app2.actions.push(Action::ToggleButterfly);
    s.idle(&mut app2, 4);
    s.shoot(&mut app2, "07-light-butterfly");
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
    let scene = Scene::new(b.finish(), "big.brd".into(), freebv_formats::Format::Brd);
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
