use super::*;
use egui::{Event, PointerButton, RawInput};

fn fixtures() -> Vec<PathBuf> {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let mut out = Vec::new();
    for dir in ["brd", "bvr", "gencad"] {
        if let Ok(rd) = std::fs::read_dir(root.join(dir)) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.extension().is_some_and(|x| x == "pdf") {
                    out.push(p);
                }
            }
        }
    }
    if out.is_empty() {
        eprintln!("skipping: no fixtures under {}", root.display());
    }
    out.sort();
    out
}

fn input(events: Vec<Event>, _modifiers: Modifiers) -> RawInput {
    RawInput {
        screen_rect: Some(ScreenRect::from_min_size(
            Pos2::ZERO,
            Vec2::new(1280.0, 800.0),
        )),
        events,
        ..Default::default()
    }
}

fn key(k: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn click(at: Pos2, button: PointerButton) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        Event::PointerButton {
            pos: at,
            button,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
        Event::PointerButton {
            pos: at,
            button,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
    ]
}

/// A made-up FZ key. It is not the real one.
fn test_key() -> freebv_formats::FzKey {
    freebv_formats::FzKey(std::array::from_fn(|i| {
        (i as u32 + 7).wrapping_mul(0x0101_0101) ^ 0xa5a5_1234
    }))
}

fn encrypted_fz(name: &str) -> PathBuf {
    let content = "A!REFDES!CIC!SNAME!MIRROR!ROTATE!\nS!U1!IC!QFN!NO!0!\nS!C1!C!0402!YES!0!\n\
                   A!NET_NAME!REFDES!PIN_NUMBER!PIN_NAME!PIN_X!PIN_Y!TEST_POINT!RADIUS!\n\
                   S!VCC!U1!1!VDD!100!100!!5!\nS!GND!U1!2!GND!200!100!!5!\n\
                   S!VCC!C1!1!1!100!300!!5!\nS!GND!C1!2!2!150!300!!5!\n";
    let mut bytes = freebv_formats::fz::pack(content, "");
    freebv_formats::fz::encrypt(&mut bytes, &test_key());
    let dir = std::env::temp_dir().join(format!("freebv-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Runs frames until the background load finishes.
fn run_until_loaded(app: &mut FreeBv, ctx: &egui::Context) {
    for _ in 0..500 {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
        if app.loading.is_none() {
            // One more frame so the windows draw.
            let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
            out.textures_delta.clear();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("load did not finish");
}

#[test]
fn encrypted_fz_asks_for_key_then_opens() {
    let path = encrypted_fz("needs-key.fz");
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };

    app.open(path.clone());
    run_until_loaded(&mut app, &ctx);
    assert!(app.scene.is_none());
    assert!(app.error.is_none(), "expected the key prompt, not an error");
    let prompt = app.key_prompt.as_mut().expect("key prompt");
    assert!(!prompt.rejected);

    prompt.set_text(&test_key().to_text());
    let key = prompt.parsed().unwrap();
    app.use_key(key);
    run_until_loaded(&mut app, &ctx);
    assert!(app.key_prompt.is_none());
    let scene = app.scene.as_ref().expect("board opened");
    assert_eq!(scene.board.parts.len(), 2);
    assert!(app.settings.fz_key.is_some());

    // The saved key opens the file directly next time.
    let mut again = FreeBv {
        headless: true,
        settings: app.settings.clone(),
        ..FreeBv::default()
    };
    again.open(path);
    run_until_loaded(&mut again, &ctx);
    assert!(again.scene.is_some() && again.key_prompt.is_none());
}

#[test]
fn encrypted_cae_asks_for_its_own_key() {
    // A CAE file is an FZ file with another key.
    let path = encrypted_fz("needs-key.cae");
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    let prompt = app.key_prompt.as_mut().expect("key prompt");
    assert_eq!(prompt.kind, crate::key_prompt::KeyKind::Cae);
    prompt.set_text(&test_key().to_text());
    let key = prompt.parsed().unwrap();
    app.use_key(key);
    run_until_loaded(&mut app, &ctx);
    let scene = app.scene.as_ref().expect("board opened");
    assert_eq!(scene.format, "ASUS CAE");
    assert!(app.settings.cae_key.is_some() && app.settings.fz_key.is_none());
}

#[test]
fn wrong_saved_fz_key_is_reported() {
    let path = encrypted_fz("wrong-key.fz");
    let ctx = egui::Context::default();
    let mut wrong = test_key();
    wrong.0[0] ^= 0x10;
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.settings.fz_key = Some(wrong.to_text());
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    assert!(app.key_prompt.as_ref().expect("key prompt").rejected);
    assert!(app.scene.is_none());
}

fn xzz_file(name: &str) -> PathBuf {
    let key = freebv_formats::xzz::synth::dummy_key();
    let bytes = freebv_formats::xzz::synth::sample(&key, 0);
    let dir = std::env::temp_dir().join(format!("freebv-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn xzz_asks_for_key_then_opens() {
    let path = xzz_file("needs-key.pcb");
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.open(path.clone());
    run_until_loaded(&mut app, &ctx);
    assert!(app.scene.is_none());
    assert!(app.error.is_none(), "expected the key prompt, not an error");
    let prompt = app.key_prompt.as_mut().expect("key prompt");
    assert_eq!(prompt.kind, KeyKind::Xzz);
    assert!(!prompt.rejected);

    // An FZ-shaped key is refused before it is used.
    prompt.set_text(&test_key().to_text());
    assert!(prompt.parsed().is_err());
    let key = freebv_formats::xzz::synth::dummy_key();
    prompt.set_text(&key.to_text());
    let key = prompt.parsed().unwrap();
    app.use_key(key);
    run_until_loaded(&mut app, &ctx);
    assert!(app.key_prompt.is_none());
    let scene = app.scene.as_ref().expect("board opened");
    assert_eq!(scene.board.parts.len(), 3);
    assert!(app.settings.xzz_key.is_some() && app.settings.fz_key.is_none());

    // A wrong saved key is reported as rejected.
    let mut wrong = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    wrong.settings.xzz_key =
        Some(freebv_formats::XzzKey(0x8003_0506_090a_0c00 ^ (3 << 56)).to_text());
    wrong.open(path);
    run_until_loaded(&mut wrong, &ctx);
    assert!(wrong.key_prompt.as_ref().expect("key prompt").rejected);
}

/// Drives the whole UI headless over every sample board: selection,
/// butterfly, flips, rotation, search and the settings window. Checks
/// that nothing panics and that clicking a (non-ground) pin selects its net.
#[test]
fn ui_smoke_test_on_samples() {
    for path in fixtures() {
        let ctx = egui::Context::default();
        let mut app = FreeBv {
            headless: true,
            ..FreeBv::default()
        };
        app.open_now(&path).unwrap_or_else(|e| panic!("{e}"));
        let frame = |app: &mut FreeBv, ev: Vec<Event>, m: Modifiers| {
            let mut out = ctx.run_ui(input(ev, m), |ui| app.show(ui));
            out.textures_delta.clear();
        };
        frame(&mut app, vec![], Modifiers::NONE);
        frame(&mut app, vec![], Modifiers::NONE);

        // Click on the screen position of the first visible pin.
        let scene = app.scene.as_ref().unwrap();
        let (vp, side) = app.main_vp;
        let xf = Xf::new(app.cam, side, vp);
        let target = scene
            .board
            .pins
            .iter()
            .enumerate()
            .find(|(i, p)| {
                p.side.visible_from(side)
                    && p.net.is_some()
                    && !scene.is_ground(p.net)
                    && !scene.is_nc(p.net)
                    && vp.shrink(5.0).contains(xf.to_screen(p.position))
                    && app.part_active(scene, p.part)
                    && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
            })
            .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position), p.net));
        // Clicking a via (away from any pin) selects its net.
        let scene = app.scene.as_ref().unwrap();
        let via = scene
            .board
            .vias
            .iter()
            .find(|v| {
                v.net.is_some()
                    && !scene.is_ground(v.net)
                    && !scene.is_nc(v.net)
                    && v.side.visible_from(side)
                    && vp.shrink(5.0).contains(xf.to_screen(v.position))
                    && scene
                        .pin_at(v.position, side, 3.0 / app.cam.scale, |_| true)
                        .is_none()
                    && scene
                        .nail_at(v.position, side, 3.0 / app.cam.scale)
                        .is_none()
            })
            .map(|v| (xf.to_screen(v.position), v.net));
        if let Some((at, net)) = via {
            frame(&mut app, click(at, PointerButton::Primary), Modifiers::NONE);
            frame(&mut app, vec![], Modifiers::NONE);
            assert_eq!(app.sel.net, net, "via on {}", path.display());
        }

        if let Some((_, at, net)) = target {
            frame(&mut app, click(at, PointerButton::Primary), Modifiers::NONE);
            frame(&mut app, vec![], Modifiers::NONE);
            assert_eq!(app.sel.net, net, "{}", path.display());
            assert!(app.sel.pin.is_some());
            // Right click opens the context menu on the same spot.
            frame(
                &mut app,
                click(at, PointerButton::Secondary),
                Modifiers::NONE,
            );
            frame(&mut app, vec![], Modifiers::NONE);
        }

        // Board keys act with the pointer on the board (over the
        // schematic pane they are the pane's), and the pane may have
        // opened since the click target was picked.
        let on_board = Event::PointerMoved(app.main_vp.0.center());
        frame(&mut app, vec![on_board], Modifiers::NONE);
        let cam_before = app.cam;
        for k in [
            Key::Space,
            Key::Comma,
            Key::Period,
            Key::M,
            Key::V,
            Key::H,
            Key::B,
            Key::Plus,
            Key::ArrowLeft,
        ] {
            frame(&mut app, vec![key(k, Modifiers::NONE)], Modifiers::NONE);
        }
        assert!(app.butterfly, "{}", path.display());
        assert_ne!(app.cam, cam_before);
        // Hover both halves for the ghost cursor, then scroll to zoom.
        frame(
            &mut app,
            vec![Event::PointerMoved(Pos2::new(300.0, 400.0))],
            Modifiers::NONE,
        );
        frame(
            &mut app,
            vec![Event::PointerMoved(Pos2::new(800.0, 400.0))],
            Modifiers::NONE,
        );

        // Search for the first part and pick it with Enter.
        frame(
            &mut app,
            vec![key(Key::F, Modifiers::COMMAND)],
            Modifiers::COMMAND,
        );
        assert!(app.search.open);
        frame(&mut app, vec![], Modifiers::NONE);
        let name = app.scene.as_ref().unwrap().board.parts[0].name.clone();
        frame(&mut app, vec![Event::Text(name.clone())], Modifiers::NONE);
        frame(
            &mut app,
            vec![key(Key::Enter, Modifiers::NONE)],
            Modifiers::NONE,
        );
        frame(&mut app, vec![], Modifiers::NONE);
        assert_eq!(app.search.queries[0], name, "{}", path.display());
        let picked = app
            .sel
            .parts
            .first()
            .map(|&p| app.scene.as_ref().unwrap().board.part(p).name.clone());
        assert_eq!(picked.as_deref(), Some(name.as_str()), "{}", path.display());

        // Multisearch and settings windows.
        app.actions.push(Action::ShowMultisearch);
        app.actions.push(Action::ShowSettings);
        frame(
            &mut app,
            vec![key(Key::Escape, Modifiers::NONE)],
            Modifiers::NONE,
        );
        frame(&mut app, vec![], Modifiers::NONE);
        app.settings.layers.grid = true;
        app.settings.layers.centrelines = true;
        app.settings.layers.origin = true;
        app.settings.minimap_place = MinimapPlace::Floating;
        frame(&mut app, vec![], Modifiers::NONE);
        app.apply(&ctx, Action::ClearSelection);
        assert!(app.sel.net.is_none());
    }
}

/// The polish features: F1 sheet, `/` search, jumping to a pin by
/// typing PART.PIN, opening a recent board from the start page, and no
/// empty schematic pane taking room from the board.
#[test]
fn shortcuts_pin_search_and_start_page() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        recent: vec![path.clone()],
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(Key::F1, Modifiers::NONE)]);
    assert!(app.show_shortcuts);
    frame(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!app.show_shortcuts);

    // The start page lists the recent board; open it as its button does.
    app.actions.push(Action::Open(app.recent[0].clone()));
    frame(&mut app, vec![]);
    run_until_loaded(&mut app, &ctx);
    assert!(app.scene.is_some());
    assert_eq!(app.title, "meadow-f7-micro.cad - FreeBV");
    // No PDF is next to this board: the board gets the whole width.
    assert!(app.sch.path.is_none());
    assert!(app.main_vp.0.width() > 900.0, "{:?}", app.main_vp);

    frame(&mut app, vec![key(Key::Slash, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert!(app.search.open);
    frame(&mut app, vec![Event::Text("U4.37".into())]);
    frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    let scene = app.scene.as_ref().unwrap();
    let pin = app.sel.pin.expect("pin selected");
    let p = scene.board.pin(pin);
    assert_eq!(scene.board.part(p.part).name, "U4");
    assert_eq!(p.number, "37");
    assert_eq!(app.sel.net, p.net);
}

#[test]
fn remapped_keys() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("hexberry-v-20q100.cad"))
    else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    frame(&mut app, vec![]);

    // The settings window waits for a key: B goes to Mirror and is
    // taken from Butterfly, without doing either.
    app.key_capture = Some(Command::Mirror);
    frame(&mut app, vec![key(Key::B, Modifiers::NONE)]);
    assert_eq!(app.key_capture, None);
    assert!(!app.cam.mirror && !app.butterfly);
    assert!(app.settings.keys.bindings(Command::Butterfly).is_empty());
    assert!(app.key_note.as_deref().unwrap().contains("Butterfly"));
    frame(&mut app, vec![key(Key::B, Modifiers::NONE)]);
    assert!(app.cam.mirror && !app.butterfly);

    // Ctrl+B is a different key: added to Butterfly, it works too.
    let ctrl_b = crate::keys::Binding::new(Modifiers::COMMAND, Key::B);
    app.settings.keys.add(Command::Butterfly, ctrl_b);
    frame(&mut app, vec![key(Key::B, Modifiers::COMMAND)]);
    assert!(app.cam.mirror && app.butterfly);

    // Esc cancels a capture and leaves the keys alone.
    let before = app.settings.keys.clone();
    app.key_capture = Some(Command::Fit);
    frame(&mut app, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.key_capture, None);
    assert_eq!(app.settings.keys, before);

    // Butterfly links: one per net, from a pad seen from the top to one
    // seen from the bottom; the hovered pad's link starts on that pad.
    let scene = app.scene.as_ref().unwrap();
    let b = &scene.board;
    for n in 0..b.nets.len() {
        let net = NetId(n as u32);
        let pins = &b.net(net).pins;
        if pins.len() > 400 {
            continue;
        }
        let on = |s: Side, at: Point| {
            pins.iter()
                .any(|&p| b.pin(p).side.visible_from(s) && b.pin(p).position == at)
        };
        let both_sides = [Side::Top, Side::Bottom]
            .iter()
            .all(|&s| pins.iter().any(|&p| b.pin(p).side.visible_from(s)));
        let link = crate::tracing::butterfly_link(b, net);
        assert_eq!(link.is_some(), both_sides);
        if let Some((t, bt)) = link {
            assert!(on(Side::Top, t) && on(Side::Bottom, bt));
        }
        for &p in pins {
            let pin = b.pin(p);
            let other = if pin.side == Side::Top {
                Side::Bottom
            } else {
                Side::Top
            };
            let far_side = pins.iter().any(|&q| b.pin(q).side.visible_from(other));
            match crate::tracing::butterfly_pad_link(b, p) {
                Some((t, bt)) => {
                    assert_ne!(pin.side, Side::Both);
                    let mine = if pin.side == Side::Top { t } else { bt };
                    assert_eq!(mine, pin.position);
                    assert!(on(Side::Top, t) && on(Side::Bottom, bt));
                }
                None => assert!(pin.side == Side::Both || !far_side),
            }
        }
    }
}

#[test]
fn trace_keys_follow_links() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("hexberry-v-20q100.cad"))
    else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    let net = app.scene.as_ref().unwrap().board.find_net("3V3").unwrap();
    app.actions.push(Action::SelectNet(net));
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert_eq!(app.trace.as_ref().unwrap().trace.nets.len(), 1);

    // T: one link deep reaches the rails behind the inductors.
    frame(&mut app, vec![key(Key::T, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert_eq!(app.settings.trace.depth, 1);
    let t = app.trace.as_ref().unwrap();
    assert!(t.trace.nets.len() > 3, "{:?}", t.trace.nets);
    assert_eq!(t.links.len(), t.trace.nets.len() - 1);

    // C: constellation paths visit every pad of each net once.
    frame(&mut app, vec![key(Key::C, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    let scene = app.scene.as_ref().unwrap();
    let t = app.trace.as_ref().unwrap();
    assert_eq!(t.paths.len(), t.trace.nets.len());
    for (n, path) in &t.paths {
        assert_eq!(path.len(), scene.board.net(*n).pins.len());
    }

    // Three more presses wrap back to off.
    for _ in 0..3 {
        frame(&mut app, vec![key(Key::T, Modifiers::NONE)]);
    }
    assert_eq!(app.settings.trace.depth, 0);
}

#[test]
fn notes_and_view_are_saved_per_board() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let data = std::env::temp_dir().join(format!("freebv-notes-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let new_app = || FreeBv {
        headless: true,
        notes: Notes {
            store: Some(freebv_store::Store::at(&data)),
            ..Notes::default()
        },
        ..FreeBv::default()
    };

    let mut app = new_app();
    app.open(path.clone());
    run_until_loaded(&mut app, &ctx);
    let scene = app.scene.as_ref().unwrap();
    let u3 = scene.board.find_part("U3").unwrap();
    let pin = scene.board.part(u3).pins[0];
    let pin_number = scene.board.pin(pin).number.clone();

    // Write a note through the editor, as the context menu does.
    app.actions.push(Action::AddNote(Target::part("U3")));
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(app.notes.editor.is_some());
    frame(&mut app, vec![Event::Text("Reflowed, still no 3V3".into())]);
    frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
    assert!(app.notes.editor.is_none());
    assert_eq!(app.notes.state.live_notes().count(), 1);
    assert!(app.notes.marks.contains(&Item::Part(u3)));
    app.notes
        .state
        .add_note(Target::pin("U3", &pin_number), "0.45 V diode");
    app.notes.save();

    // Rotate and flip, then leave the board.
    app.actions.push(Action::Rotate(1));
    app.actions.push(Action::FlipSide(None));
    frame(&mut app, vec![]);
    let cam = app.cam;
    app.save_board_state();

    let mut app = new_app();
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    frame(&mut app, vec![]);
    let texts: Vec<&str> = app
        .notes
        .state
        .live_notes()
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(texts.contains(&"Reflowed, still no 3V3"), "{texts:?}");
    assert!(app.notes.marks.contains(&Item::Pin(pin)));
    assert_eq!(app.cam.rotation, cam.rotation);
    assert_eq!(app.cam.side, cam.side);

    // Editing to an empty text deletes the note.
    let first = app
        .notes
        .state
        .live_notes()
        .find(|n| n.text == "Reflowed, still no 3V3")
        .unwrap()
        .id;
    app.actions.push(Action::EditNote(first));
    frame(&mut app, vec![]);
    app.notes.editor.as_mut().unwrap().text.clear();
    frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
    assert_eq!(app.notes.state.live_notes().count(), 1);
    assert!(!app.notes.marks.contains(&Item::Part(u3)));
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn device_pack_round_trip() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("freebv-pack-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv| {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let new = |dir: &str| FreeBv {
        headless: true,
        notes: Notes {
            store: Some(freebv_store::Store::at(tmp.join(dir))),
            ..Notes::default()
        },
        ..FreeBv::default()
    };

    // Computer A: a device with a note and a reading.
    let mut app = new("a");
    app.open(path.clone());
    run_until_loaded(&mut app, &ctx);
    app.actions.push(Action::CreateDevice);
    frame(&mut app);
    let dev = app.device.device.clone().expect("device made");
    assert_eq!(dev.boardviews().count(), 1);
    assert_eq!(app.notes.state.device, Some(dev.id));
    app.notes
        .state
        .add_note(Target::part("U3"), "swapped #replaced");
    app.notes.state.measure(
        Target::net("/EN_3V3"),
        Quantity::Diode,
        0.55,
        Source::Manual,
    );
    app.notes.save();
    let store = app.notes.store.clone().unwrap();
    let scene = app.scene.as_ref().unwrap();
    let (spec, missing) = crate::device_ui::export_spec(
        &store,
        app.device.device.as_ref(),
        &scene.path,
        &app.notes.state,
        None,
    );
    assert!(missing.is_empty());
    let pack = tmp.join("meadow.fbvpack");
    assert!(matches!(
        crate::device_ui::export_job(spec, pack.clone())(),
        crate::device_ui::TaskResult::Exported(_)
    ));

    // Computer B: dropping the pack imports it and opens the board.
    let mut app = new("b");
    app.open_request(crate::assoc::OpenRequest::from_paths([pack]));
    for _ in 0..400 {
        frame(&mut app);
        if app.device.busy().is_none() && app.loading.is_none() && app.scene.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    run_until_loaded(&mut app, &ctx);
    let scene = app.scene.as_ref().expect("board opened from the pack");
    assert!(scene.path.starts_with(tmp.join("b")));
    assert_eq!(app.device.device.as_ref().map(|d| d.id), Some(dev.id));
    assert!(app.notes.state.has_notes(&Target::part("U3")));
    assert_eq!(
        app.notes.state.latest(&Target::net("/EN_3V3"))[0].value,
        0.55
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn notes_v2_board_pdf_photos() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("freebv-notes2-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let mut app = FreeBv {
        headless: true,
        notes: Notes {
            store: Some(freebv_store::Store::at(tmp.join("data"))),
            ..Notes::default()
        },
        ..FreeBv::default()
    };
    app.open(path);
    run_until_loaded(&mut app, &ctx);

    // A board note with tags and a photo.
    let photo = tmp.join("u3.png");
    image::RgbaImage::from_pixel(40, 30, image::Rgba([200, 30, 30, 255]))
        .save(&photo)
        .unwrap();
    app.actions.push(Action::AddNote(Target::Board));
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    frame(
        &mut app,
        vec![Event::Text("No power. #no-power #reflowed".into())],
    );
    app.attach_photos(&ctx, std::slice::from_ref(&photo));
    assert_eq!(app.notes.editor.as_ref().unwrap().photos.len(), 1);
    frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
    let note = app.notes.state.live_notes().next().unwrap().clone();
    assert_eq!(note.target, Target::Board);
    assert_eq!(note.tags, ["no-power", "reflowed"]);
    assert_eq!(note.photos.len(), 1);
    assert_eq!(app.notes.state.tags()[0].1, 1);

    // A note on a PDF region, drawn in the schematic pane.
    let doc = freebv_store::BlobId::of(b"pretend pdf");
    app.sch.doc_blob = Some(doc);
    let rect = freebv_store::PdfRect::from_fractions([0.1, 0.2], [0.3, 0.4]);
    app.sch_actions(&ctx, vec![SchAction::NoteRegion { page: 4, rect }]);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    frame(
        &mut app,
        vec![Event::Text("Check R12 value #missing".into())],
    );
    frame(&mut app, vec![key(Key::Enter, Modifiers::COMMAND)]);
    let pdf_note = app
        .notes
        .state
        .live_notes()
        .find(|n| matches!(n.target, Target::Pdf { .. }))
        .unwrap()
        .clone();
    assert_eq!(pdf_note.target, Target::Pdf { doc, page: 4, rect });
    frame(&mut app, vec![]);
    assert_eq!(app.sch.regions.len(), 1);
    assert_eq!(app.sch.regions[0].1, 4);

    // The notes list filters by tag and words.
    app.notes_list.tag = Some("missing".into());
    assert!(app.notes_list.matches(&pdf_note) && !app.notes_list.matches(&note));
    app.notes_list.tag = None;
    app.notes_list.query = "no power".into();
    assert!(app.notes_list.matches(&note) && !app.notes_list.matches(&pdf_note));

    // The photo travels in a pack.
    let store = app.notes.store.clone().unwrap();
    let scene = app.scene.as_ref().unwrap();
    let (spec, missing) =
        crate::device_ui::export_spec(&store, None, &scene.path, &app.notes.state, None);
    assert!(missing.is_empty(), "{missing:?}");
    assert!(spec
        .files
        .iter()
        .any(|(f, _)| f.kind == freebv_store::FileKind::Photo && f.blob == note.photos[0].blob));

    // Thumbnails decode in the background.
    let p = crate::notes_ui::photo_path(Some(&store), &note.photos[0]).unwrap();
    let mut got = None;
    for _ in 0..200 {
        app.photo_cache.poll(&ctx);
        got = app.photo_cache.get(&ctx, &note.photos[0], &p, 192);
        if got.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(got.unwrap().size(), [40, 30]);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn reference_sets_colour_and_walks() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv| {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    let net = app.scene.as_ref().unwrap().board.find_net("+3V3").unwrap();
    use crate::notes::ReadingsEdit as E;
    use freebv_store::SetKind;

    // Known-good values first.
    app.actions.push(Action::EditReadings(E::NewSet(
        "Known-good".into(),
        SetKind::Reference,
    )));
    app.actions.push(Action::RecordReading {
        net,
        quantity: Quantity::Diode,
        value: 0.40,
    });
    frame(&mut app);
    let good = app.notes.state.reference_set.expect("reference picked");
    // Then this repair: 30%+ off is bad.
    app.actions.push(Action::EditReadings(E::NewSet(
        "Job 1".into(),
        SetKind::Repair,
    )));
    app.actions.push(Action::RecordReading {
        net,
        quantity: Quantity::Diode,
        value: 0.60,
    });
    frame(&mut app);
    assert_eq!(app.notes.state.reference_set, Some(good));
    let m = app.notes.readings.get(&net).unwrap();
    assert_eq!(m.deviation, Some(freebv_store::Deviation::Bad));
    assert!(m.label.contains("+50%"), "{}", m.label);
    let off =
        |app: &FreeBv| crate::readings_ui::off_reference(app.scene.as_ref().unwrap(), &app.notes);
    assert_eq!(off(&app), vec![net]);
    // A looser tolerance from settings recolours the marks.
    app.settings.reading_good_pct = 60.0;
    app.settings.reading_off_pct = 80.0;
    frame(&mut app);
    let m = app.notes.readings.get(&net).unwrap();
    assert_eq!(m.deviation, Some(freebv_store::Deviation::Good));
    assert!(off(&app).is_empty());
    app.settings.reading_good_pct = 10.0;
    app.settings.reading_off_pct = 30.0;
    frame(&mut app);
    assert_eq!(off(&app), vec![net]);
    // A different power state does not compare.
    app.actions.push(Action::EditReadings(E::State(Some(
        freebv_store::PowerState::On,
    ))));
    app.actions.push(Action::RecordReading {
        net,
        quantity: Quantity::Voltage,
        value: 3.3,
    });
    frame(&mut app);
    assert_eq!(
        app.notes.readings.get(&net).unwrap().deviation,
        Some(freebv_store::Deviation::Bad)
    );
    // Comparing with nothing clears the colours, and stays that way.
    app.actions.push(Action::EditReadings(E::Reference(None)));
    frame(&mut app);
    assert_eq!(app.notes.readings.get(&net).unwrap().deviation, None);

    // Walk the power rails: each reading moves on to the next net.
    app.actions
        .push(Action::WalkStart(crate::readings_ui::WalkKind::PowerRails));
    frame(&mut app);
    let walk = app.readings_ui.walk.clone().expect("walking");
    assert!(walk.nets.len() >= 2, "{:?}", walk.nets);
    let first = walk.nets[0];
    assert_eq!(app.sel.net, Some(first));
    app.actions.push(Action::RecordReading {
        net: first,
        quantity: Quantity::Diode,
        value: 0.5,
    });
    frame(&mut app);
    assert_eq!(app.readings_ui.walk.as_ref().unwrap().pos, 1);
    assert_eq!(app.sel.net, Some(walk.nets[1]));
    frame(&mut app);
    app.actions.push(Action::WalkStep(-1));
    frame(&mut app);
    assert_eq!(app.sel.net, Some(first));
    app.actions.push(Action::WalkStop);
    frame(&mut app);
    assert!(app.readings_ui.walk.is_none());
}

#[test]
fn readings_from_the_panel_and_the_meter() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("freebv-readings-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mm = tmp.join("mmdata.txt");
    let ctx = egui::Context::default();
    let mut t = 0.0_f64;
    let mut frame = |app: &mut FreeBv, ev: Vec<Event>| {
        // Go on from the time loading took, which depends on the machine:
        // a clock that jumps back would stop the meter from being polled.
        t = t.max(ctx.input(|i| i.time)) + 0.25;
        let mut inp = input(ev, Modifiers::NONE);
        inp.time = Some(t);
        let mut out = ctx.run_ui(inp, |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let mut app = FreeBv {
        headless: true,
        notes: Notes {
            store: Some(freebv_store::Store::at(tmp.join("data"))),
            ..Notes::default()
        },
        ..FreeBv::default()
    };
    app.settings.meter.enabled = true;
    app.settings.meter.file = Some(mm.clone());
    app.settings.meter.window = 3;
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    let net = app
        .scene
        .as_ref()
        .unwrap()
        .board
        .find_net("/EN_3V3")
        .unwrap();
    app.actions.push(Action::SelectNet(net));
    frame(&mut app, vec![]);

    // Typed in the panel.
    app.actions.push(Action::RecordReading {
        net,
        quantity: Quantity::Resistance,
        value: f64::INFINITY,
    });
    frame(&mut app, vec![]);
    assert_eq!(
        app.notes.readings.get(&net).map(|m| m.label.as_str()),
        Some("R OL")
    );

    // From the meter: unstable readings are refused, stable ones kept.
    for line in ["0.300", "0.451 V", "0.452 V"] {
        std::fs::write(&mm, line).unwrap();
        frame(&mut app, vec![]);
    }
    frame(&mut app, vec![key(Key::R, Modifiers::NONE)]);
    assert_eq!(app.notes.state.records.live_readings().count(), 1);
    std::fs::write(&mm, "0.452 V\n").unwrap();
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(Key::R, Modifiers::NONE)]);
    assert_eq!(app.notes.state.records.live_readings().count(), 2);
    let label = &app.notes.readings.get(&net).unwrap().label;
    assert_eq!(label, "D 452 mV  R OL");

    app.actions.push(Action::ClearReading {
        net,
        quantity: Quantity::Resistance,
    });
    frame(&mut app, vec![]);
    assert_eq!(app.notes.readings.get(&net).unwrap().label, "D 452 mV");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn library_finds_and_opens_a_board() {
    let fx = fixtures();
    let Some(dir) = fx
        .iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
        .and_then(|p| p.parent()?.parent().map(Path::to_path_buf))
    else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("freebv-lib-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.library.index = Some(tmp.join("library.json"));
    frame(&mut app, vec![key(Key::L, Modifiers::COMMAND)]);
    frame(&mut app, vec![]);
    assert!(app.library.open);
    app.library.add_root(dir);
    for _ in 0..500 {
        frame(&mut app, vec![]);
        if !app.library.is_scanning() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        app.library
            .lib
            .count(freebv_store::library::EntryKind::Board)
            >= 5
    );
    assert!(tmp.join("library.json").is_file());

    frame(&mut app, vec![Event::Text("meadow micro".into())]);
    frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    run_until_loaded(&mut app, &ctx);
    assert_eq!(
        app.scene.as_ref().map(|s| s.file_name()),
        Some("meadow-f7-micro.cad".to_string())
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn diagnostic_guides() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("freebv-guides-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.guides.dir = Some(tmp.clone());
    app.open(path);
    run_until_loaded(&mut app, &ctx);
    let (n1, n2, part) = {
        let b = &app.scene.as_ref().unwrap().board;
        (
            b.nets[1].name.clone(),
            b.nets[2].name.clone(),
            b.parts[0].name.clone(),
        )
    };

    // Ctrl+Alt+G opens the window (Ctrl+G is Find Next); an empty folder
    // gets the example guide.
    frame(
        &mut app,
        vec![key(Key::G, Modifiers::COMMAND | Modifiers::ALT)],
    );
    assert!(app.guides.open);
    assert!(tmp.join("example.txt").is_file());
    std::fs::write(
        tmp.join("meadow.md"),
        format!("# Meadow checks\nboards: meadow\n\n## One\nnet: {n1}\n\n## Two\nnet: {n2}\n\n## Three\npart: {part}\n"),
    )
    .unwrap();
    std::fs::write(
        tmp.join("other.md"),
        "# Other board\nboards: 820-00165\n## A\n",
    )
    .unwrap();
    app.guides.reload();
    assert_eq!(app.guides.guides.len(), 3);
    let gi = app
        .guides
        .guides
        .iter()
        .position(|g| g.title == "Meadow checks")
        .unwrap();
    assert!(!app
        .guides
        .guides
        .iter()
        .find(|g| g.title == "Other board")
        .unwrap()
        .fits("meadow-f7-micro.cad"));

    // Starting at step one selects its net; ] and [ move along.
    app.guides.current = Some((gi, 0));
    app.actions.push(Action::GuideStep(0));
    frame(&mut app, vec![]);
    let net = |app: &FreeBv| {
        app.sel
            .net
            .map(|n| app.scene.as_ref().unwrap().board.net(n).name.clone())
    };
    assert_eq!(net(&app).as_deref(), Some(n1.as_str()));
    frame(&mut app, vec![key(Key::CloseBracket, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert_eq!(app.guides.current, Some((gi, 1)));
    assert_eq!(net(&app).as_deref(), Some(n2.as_str()));
    frame(&mut app, vec![key(Key::CloseBracket, Modifiers::NONE)]);
    frame(&mut app, vec![key(Key::CloseBracket, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert_eq!(app.guides.current, Some((gi, 2)), "stops at the last step");
    assert!(!app.sel.parts.is_empty());
    frame(&mut app, vec![key(Key::OpenBracket, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert_eq!(app.guides.current, Some((gi, 1)));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn guided_repair_runs() {
    use crate::guide_run_ui::Record;
    use freebv_store::runs::{Outcome, Reading, Runs};
    let tmp = std::env::temp_dir().join(format!("freebv-runs-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("g.md"),
        "# Rails\n## A\nexpect: 5 V\n## B\n## C\nexpect: diode 0.3..0.6 V\n",
    )
    .unwrap();
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.guides.dir = Some(tmp.clone());
    app.guides.runs_path = Some(tmp.join("runs.json"));
    app.guides.show();
    app.guides.board = "board.brd".into();
    let gi = app
        .guides
        .guides
        .iter()
        .position(|g| g.title == "Rails")
        .unwrap();
    let mut acts = Vec::new();
    let rec = |outcome, v: Option<f64>| Record {
        outcome,
        value: v.map(|v| Reading::new(freebv_store::Quantity::Voltage, v)),
        note: String::new(),
    };
    app.guides.current = Some((gi, 0));
    app.guides.record(rec(Outcome::Pass, Some(5.02)), &mut acts);
    assert_eq!(app.guides.current, Some((gi, 1)), "moves on");
    // Skipping C first, then B: the run is finished and shows results.
    app.guides.current = Some((gi, 2));
    app.guides.record(rec(Outcome::Skip, None), &mut acts);
    assert_eq!(app.guides.current, Some((gi, 1)), "back to the open step");
    app.guides.record(rec(Outcome::Fail, None), &mut acts);
    assert!(app.guides.run.results);
    let saved = Runs::load(&tmp.join("runs.json"));
    assert_eq!(saved.runs.len(), 1);
    assert!(saved.runs[0].finished);
    assert_eq!(saved.runs[0].counts(), (1, 1, 1));
    // The window draws the results without panicking.
    app.guides.open = true;
    let mut out = ctx.run_ui(Default::default(), |ui| app.show(ui));
    out.textures_delta.clear();
    // Starting again begins a fresh run.
    app.guides.run = Default::default();
    app.guides.current = Some((gi, 0));
    app.guides.record(rec(Outcome::Pass, None), &mut acts);
    assert_eq!(Runs::load(&tmp.join("runs.json")).runs.len(), 2);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn repair_jobs_window() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let tmp = std::env::temp_dir().join(format!("freebv-jobs-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let ctx = egui::Context::default();
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.jobs.path = Some(tmp.join("jobs.json"));
    app.settings.technician = "Sam".into();
    app.open(path.clone());
    run_until_loaded(&mut app, &ctx);
    frame(&mut app, vec![key(Key::J, Modifiers::COMMAND)]);
    frame(&mut app, vec![]);
    assert!(app.jobs.open);
    let id = app.jobs.new_job(Some(&path), "Sam", "");
    frame(&mut app, vec![]);
    let job = &app.jobs.jobs.jobs[0];
    assert_eq!(job.id, id);
    assert_eq!(job.title, "meadow-f7-micro");
    assert_eq!(job.technician, "Sam");
    let saved = freebv_store::jobs::Jobs::load(&tmp.join("jobs.json"));
    assert_eq!(saved.jobs.len(), 1);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn auto_rotate_and_flip() {
    use freebv_core::{BoardBuilder, PartSpec, PinSpec};
    let mut b = BoardBuilder::new();
    let p = b.add_part(PartSpec::new("U1", Side::Bottom));
    b.add_pin(p, PinSpec::at(Point::new(0.0, 0.0)).net("A"));
    b.add_pin(p, PinSpec::at(Point::new(10.0, 3000.0)).net("B"));
    let scene = Scene::new(
        b.finish(),
        "tall.brd".into(),
        freebv_formats::Format::Brd.name(),
    );
    let mut app = FreeBv::default();
    app.install(scene, [None, None]);
    assert_eq!(app.cam.rotation, 1);
    assert_eq!(app.cam.side, Side::Bottom);
    assert_eq!(app.recent.len(), 1);
}

#[test]
fn names_from_the_schematic_find_board_items() {
    use freebv_core::{BoardBuilder, PartSpec, PinSpec};
    let mut b = BoardBuilder::new();
    let p = b.add_part(PartSpec::new("R12", Side::Top));
    b.add_pin(p, PinSpec::at(Point::new(0.0, 0.0)).net("/sensors/SDA"));
    b.add_pin(p, PinSpec::at(Point::new(10.0, 0.0)).net("PP3V3_S5"));
    b.add_pin(p, PinSpec::at(Point::new(20.0, 0.0)).net("PP1V8_REG"));
    b.add_pin(p, PinSpec::at(Point::new(30.0, 0.0)).net("MOSI{slash}SDA"));
    let board = b.finish();
    let net = |n: &str| NetId(board.nets.iter().position(|x| x.name == n).unwrap() as u32);
    assert_eq!(
        find_on_board(&board, "r12"),
        Some(BoardMatch::Part(PartId(0)))
    );
    assert_eq!(
        find_on_board(&board, "SDA"),
        Some(BoardMatch::Net(net("/sensors/SDA"), false))
    );
    assert_eq!(
        find_on_board(&board, "PP3V3_S5"),
        Some(BoardMatch::Net(net("PP3V3_S5"), false))
    );
    // Schematic name longer or shorter than the board's.
    assert_eq!(
        find_on_board(&board, "PP3V3_S5_SW"),
        Some(BoardMatch::Net(net("PP3V3_S5"), true))
    );
    assert_eq!(
        find_on_board(&board, "PP1V8"),
        Some(BoardMatch::Net(net("PP1V8_REG"), true))
    );
    assert_eq!(
        find_on_board(&board, "MOSI/SDA"),
        Some(BoardMatch::Net(net("MOSI{slash}SDA"), false))
    );
    assert_eq!(find_on_board(&board, "U99"), None);
    assert_eq!(find_on_board(&board, " "), None);
}

/// Opens a sample board with its schematic, searches a part from the
/// board, right clicks the hit in the PDF and checks the board selection.
/// Needs pdfium; skips without it unless FREEBV_REQUIRE_PDFIUM is set.
#[test]
fn clicking_ground_pin_selects_part_not_net() {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let board = root.join("brd/mlab-ALTIMET02.brd");
    if !board.is_file() {
        eprintln!("skipping: no {}", board.display());
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    assert!(app.settings.muted_ground, "on by default");
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&board).unwrap();
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);

    // A clickable on-screen pin, ground or not.
    let find = |app: &FreeBv, ground: bool| {
        let scene = app.scene.as_ref().unwrap();
        let (vp, side) = app.main_vp;
        let xf = Xf::new(app.cam, side, vp);
        scene
            .board
            .pins
            .iter()
            .enumerate()
            .find(|(i, p)| {
                p.net.is_some()
                    && scene.is_ground(p.net) == ground
                    && !scene.is_nc(p.net)
                    && p.side.visible_from(side)
                    && vp.shrink(5.0).contains(xf.to_screen(p.position))
                    && app.part_active(scene, p.part)
                    && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
            })
            .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position)))
            .expect("pin on screen")
    };

    let (gnd, at) = find(&app, true);
    frame(&mut app, click(at, PointerButton::Primary));
    frame(&mut app, vec![]);
    let part = app.scene.as_ref().unwrap().board.pin(gnd).part;
    assert_eq!(app.sel.net, None, "ground net selected by a click");
    assert_eq!(app.sel.parts, vec![part]);

    // Other pins still select their net. Let the info panel settle first.
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    let (sig, at) = find(&app, false);
    frame(&mut app, click(at, PointerButton::Primary));
    eprintln!(
        "DBG hover={:?} acts={:?}",
        app.hover_board,
        app.actions.len()
    );
    frame(&mut app, vec![]);
    assert_eq!(app.sel.pin, Some(sig));
    assert!(app.sel.net.is_some());

    // Search can still select ground explicitly.
    let gnd_net = app.scene.as_ref().unwrap().board.pin(gnd).net.unwrap();
    app.actions.push(Action::SelectNet(gnd_net));
    frame(&mut app, vec![]);
    assert_eq!(app.sel.net, Some(gnd_net));

    // With the setting off, a ground pin click selects the net again.
    app.settings.muted_ground = false;
    app.actions.push(Action::ClearSelection);
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    let (_, at) = find(&app, true);
    frame(&mut app, click(at, PointerButton::Primary));
    frame(&mut app, vec![]);
    assert_eq!(app.sel.net, Some(gnd_net));
}

/// Panning or zooming the schematic stays put: the view must not jump
/// back to the whole page on later frames.
#[test]
fn schematic_view_keeps_pan_and_zoom() {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let board = root.join("brd/mlab-ALTIMET02.brd");
    if !board.is_file() {
        eprintln!("skipping: no {}", board.display());
        return;
    }
    if let Err(e) = freebv_pdf::engine::engine() {
        if std::env::var_os("FREEBV_REQUIRE_PDFIUM").is_some() {
            panic!("{e}");
        }
        eprintln!("skipping: {e}");
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&board).unwrap();
    for _ in 0..3000 {
        frame(&mut app, vec![]);
        if app.sch.text().is_some() && app.sch.page_count() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    let home = app.sch.view();
    let vp = app.sch.viewport();
    let c = vp.center();

    // Wheel zoom (Ctrl+wheel) in the middle of the page.
    frame(&mut app, vec![Event::PointerMoved(c)]);
    frame(
        &mut app,
        vec![
            Event::PointerMoved(c),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, 40.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::COMMAND,
            },
        ],
    );
    let zoomed = app.sch.view();
    eprintln!("home {home:?} zoomed {zoomed:?}");
    assert!(zoomed.1 > home.1 * 1.1, "wheel did not zoom");

    // Drag the page.
    let mut ev = vec![Event::PointerButton {
        pos: c,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }];
    frame(&mut app, std::mem::take(&mut ev));
    for i in 1..=10 {
        frame(
            &mut app,
            vec![Event::PointerMoved(
                c + Vec2::new(10.0 * i as f32, 6.0 * i as f32),
            )],
        );
    }
    frame(
        &mut app,
        vec![Event::PointerButton {
            pos: c + Vec2::new(100.0, 60.0),
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let panned = app.sch.view();
    eprintln!("panned {panned:?}");
    assert!(panned.0 != zoomed.0, "drag did not pan");

    // Idle frames, long enough for detail renders to land.
    for _ in 0..200 {
        frame(
            &mut app,
            vec![Event::PointerMoved(c + Vec2::new(100.0, 60.0))],
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let after = app.sch.view();
    eprintln!("after {after:?}");
    assert_eq!(after, panned, "the view moved by itself");
}

#[test]
fn clicking_nc_pin_does_nothing() {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    // Has a KiCad style "unconnected-(U3-NC-Pad4)" net.
    let board = root.join("brd/thunderfly-TFRPM01.brd");
    if !board.is_file() {
        eprintln!("skipping: no {}", board.display());
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    assert!(app.settings.muted_nc, "on by default");
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&board).unwrap();
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let find = |app: &FreeBv, nc: bool| {
        let scene = app.scene.as_ref().unwrap();
        let (vp, side) = app.main_vp;
        let xf = Xf::new(app.cam, side, vp);
        scene
            .board
            .pins
            .iter()
            .enumerate()
            .find(|(i, p)| {
                scene.is_nc(p.net) == nc
                    && !scene.is_ground(p.net)
                    && p.side.visible_from(side)
                    && vp.shrink(5.0).contains(xf.to_screen(p.position))
                    && app.part_active(scene, p.part)
                    && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
            })
            .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position)))
            .expect("pin on screen")
    };
    let (nc, nc_at) = find(&app, true);
    assert!(
        app.scene.as_ref().unwrap().board.pin(nc).net.is_some(),
        "named NC net"
    );

    // Select a signal pin, then click the NC pin: nothing changes.
    let (sig, at) = find(&app, false);
    frame(&mut app, click(at, PointerButton::Primary));
    frame(&mut app, vec![]);
    assert_eq!(app.sel.pin, Some(sig));
    let before = (app.sel.pin, app.sel.net, app.sel.parts.clone());
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    frame(&mut app, click(nc_at, PointerButton::Primary));
    frame(&mut app, vec![]);
    assert_eq!((app.sel.pin, app.sel.net, app.sel.parts.clone()), before);

    // With the setting off, the NC pin is clickable again.
    app.settings.muted_nc = false;
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    frame(&mut app, click(nc_at, PointerButton::Primary));
    frame(&mut app, vec![]);
    assert_eq!(app.sel.pin, Some(nc));
}

#[test]
fn schematic_links_both_ways() {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let board = root.join("brd/mlab-ALTIMET02.brd");
    if !board.is_file() {
        eprintln!("skipping: no {}", board.display());
        return;
    }
    if let Err(e) = freebv_pdf::engine::engine() {
        if std::env::var_os("FREEBV_REQUIRE_PDFIUM").is_some() {
            panic!("{e}");
        }
        eprintln!("skipping: {e}");
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&board).unwrap();
    // The schematic named like the board opens by itself.
    for _ in 0..3000 {
        frame(&mut app, vec![]);
        if app.sch.text().is_some() && app.sch.page_count() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let sch = app.sch.path.clone().expect("schematic opened");
    assert!(sch
        .to_string_lossy()
        .ends_with("mlab-ALTIMET02-schematic.pdf"));
    assert!(app.sch.text().is_some(), "text extraction did not finish");

    // Board to schematic, as the info panel button does.
    app.actions.push(Action::FindInSchematic {
        text: "R2".into(),
        source: "Part R2".into(),
    });
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(!app.sch.hits.is_empty(), "R2 not found in the schematic");
    assert_eq!(app.sch.hits[0].text, "R2");

    // Schematic to board: right click the hit.
    let at = app.sch.current_hit_screen().expect("hit on screen");
    frame(&mut app, click(at, PointerButton::Secondary));
    frame(&mut app, vec![]);
    let scene = app.scene.as_ref().unwrap();
    let names: Vec<&str> = app
        .sel
        .parts
        .iter()
        .map(|&p| scene.board.part(p).name.as_str())
        .collect();
    assert_eq!(names, ["R2"]);

    // Alt+click (Option-click) on the board searches the schematic.
    app.sch.hits.clear();
    let (vp, side) = app.main_vp;
    let xf = Xf::new(app.cam, side, vp);
    let gnd = scene
        .board
        .pins
        .iter()
        .enumerate()
        .find(|(i, p)| {
            p.net.is_some_and(|n| scene.board.net(n).name == "GND")
                && p.side.visible_from(side)
                && vp.shrink(5.0).contains(xf.to_screen(p.position))
                && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
        })
        .map(|(_, p)| xf.to_screen(p.position));
    if let Some(at) = gnd {
        frame_with(
            &ctx,
            &mut app,
            click(at, PointerButton::Primary),
            Modifiers::ALT,
        );
        frame(&mut app, vec![]);
        assert!(
            !app.sch.hits.is_empty(),
            "GND not found from a board Alt+click"
        );
        assert!(app
            .sch
            .hits
            .iter()
            .all(|h| h.text.eq_ignore_ascii_case("GND")));
    }

    // Paging, hit stepping, every dock position and the pop-out window.
    frame(&mut app, vec![key(Key::F3, Modifiers::NONE)]);
    frame(&mut app, vec![key(Key::PageDown, Modifiers::NONE)]);
    for d in Dock::ALL {
        app.settings.schematic.dock = d;
        frame(&mut app, vec![]);
    }
    app.settings.schematic.popped_out = true;
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    app.settings.schematic.popped_out = false;
    app.settings.schematic.invert = true;
    app.settings.schematic.hit_style = crate::settings::HitStyle::Outline;
    app.actions.push(Action::ShowPartFind);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(app.sch.part_find.open);
    assert!(!app.sch.part_find.folder.is_empty());
}

/// PDFs open on their own without a board, stay open when a board is
/// opened after them, and pair with a board given at the same time.
#[test]
fn standalone_pdf_and_pairs() {
    let fx = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/brd");
    let pdf = fx.join("mlab-ALTIMET02-schematic.pdf");
    let other = fx.join("thunderfly-TFRPM01.brd");
    let board = fx.join("mlab-ALTIMET02.brd");
    if !pdf.is_file() || !other.is_file() {
        eprintln!("skipping: no fixtures");
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.settings.schematic.auto_load = false;
    let frame = |app: &mut FreeBv| {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    let wait_board = |app: &mut FreeBv| {
        for _ in 0..2000 {
            frame(app);
            if app.loading.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        frame(app);
    };

    // A PDF alone fills the window and goes in the recent list.
    app.open_any(pdf.clone());
    frame(&mut app);
    assert_eq!(app.sch.path.as_ref(), Some(&pdf));
    assert!(app.pdf_alone());
    assert!(app.sch.standalone);
    assert_eq!(app.title, "mlab-ALTIMET02-schematic.pdf - FreeBV");
    assert_eq!(app.recent.first(), Some(&crate::paths::normalise(&pdf)));

    // A board opened afterwards: the PDF stays, docked beside it, and
    // is not remembered as that board's schematic.
    app.open_any(other.clone());
    wait_board(&mut app);
    assert!(app.scene.is_some());
    assert_eq!(app.sch.path.as_ref(), Some(&pdf));
    assert!(!app.pdf_alone());
    assert!(!app.sch.standalone);
    assert!(app.settings.schematic.per_board.is_empty());

    // Close it, then open a board and a PDF together: they pair up.
    app.actions.push(Action::CloseSchematic);
    frame(&mut app);
    assert!(app.sch.path.is_none());
    app.open_request(crate::assoc::OpenRequest::from_paths([
        pdf.clone(),
        board.clone(),
    ]));
    wait_board(&mut app);
    assert_eq!(app.scene.as_ref().map(|s| &s.path), Some(&board));
    assert_eq!(app.sch.path.as_ref(), Some(&pdf));
    assert_eq!(
        app.settings
            .schematic
            .per_board
            .get(&board.to_string_lossy().into_owned()),
        Some(&pdf)
    );

    // A PDF opened while a board is open becomes its schematic.
    app.open_any(other.clone());
    wait_board(&mut app);
    app.open_any(pdf.clone());
    frame(&mut app);
    assert_eq!(app.sch.path.as_ref(), Some(&pdf));
    assert!(app
        .settings
        .schematic
        .per_board
        .contains_key(&other.to_string_lossy().into_owned()));
}

/// Panels, overlays and added commands hear about boards, selections and
/// commands through the event bus.
#[test]
fn extension_points_get_events() {
    use crate::ext::commands::CommandInfo;
    use crate::ext::overlay::{DrawList, Overlay};
    use crate::ext::panels::{Panel, PanelCtx};
    use crate::ext::AppEvent;
    use std::sync::{Arc, Mutex};

    type Log = Arc<Mutex<Vec<AppEvent>>>;
    struct Listen(Log);
    impl Panel for Listen {
        fn id(&self) -> &str {
            "test/listen"
        }
        fn title(&self) -> &str {
            "Listen"
        }
        fn on_event(&mut self, e: &AppEvent) {
            self.0.lock().unwrap().push(e.clone());
        }
        fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>) {
            ui.label(cx.selection.net.clone().unwrap_or_default());
        }
    }
    struct Drawn(Arc<Mutex<usize>>);
    impl Overlay for Drawn {
        fn id(&self) -> &str {
            "test/drawn"
        }
        fn draw(&self, _: &Scene, _: &crate::render::Palette, _: &mut DrawList) {
            *self.0.lock().unwrap() += 1;
        }
    }

    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let board = root.join("brd/thunderfly-TFRPM01.brd");
    if !board.is_file() {
        eprintln!("skipping: no {}", board.display());
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let log: Log = Default::default();
    let drawn = Arc::new(Mutex::new(0));
    app.panels.register(Box::new(Listen(log.clone())));
    app.overlays.register(Box::new(Drawn(drawn.clone())));
    app.commands
        .register(CommandInfo {
            id: "test/hello".into(),
            label: "Hello".into(),
            without_board: true,
            builtin: None,
        })
        .unwrap();
    let frame = |app: &mut FreeBv| {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&board).unwrap();
    frame(&mut app);
    let net = (0..app.scene.as_ref().unwrap().board.nets.len())
        .map(|i| NetId(i as u32))
        .next()
        .unwrap();
    let net_name = app.scene.as_ref().unwrap().board.net(net).name.clone();
    app.actions.push(Action::SelectNet(net));
    app.actions.push(Action::RunCommand("test/hello".into()));
    app.actions.push(Action::RunCommand("fit".into()));
    app.actions.push(Action::TogglePanel("test/listen".into()));
    frame(&mut app);
    frame(&mut app);
    assert!(app.panels.is_open("test/listen"));
    assert!(*drawn.lock().unwrap() > 0);
    let log = log.lock().unwrap();
    assert!(
        matches!(&log[0], AppEvent::BoardOpened { format, .. } if format.contains("BRD")),
        "{log:?}"
    );
    assert!(log.contains(&AppEvent::CommandInvoked("test/hello".into())));
    assert!(log.iter().any(
        |e| matches!(e, AppEvent::SelectionChanged(s) if s.net.as_deref() == Some(&*net_name))
    ));
}

/// The ALTIMET02 board from the fixtures, or `None` (skip) without them.
fn altimet() -> Option<PathBuf> {
    let root = std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"));
    let board = root.join("brd/mlab-ALTIMET02.brd");
    if board.is_file() {
        Some(board)
    } else {
        eprintln!("skipping: no {}", board.display());
        None
    }
}

/// Runs one frame with these events and modifiers held.
fn frame_with(ctx: &egui::Context, app: &mut FreeBv, events: Vec<Event>, modifiers: Modifiers) {
    let mut events = events;
    events.insert(0, Event::ModifiersChanged(modifiers));
    let raw = input(events, modifiers);
    let mut out = ctx.run_ui(raw, |ui| app.show(ui));
    out.textures_delta.clear();
}

/// Up, Down and Enter drive the search only while its box has the
/// keyboard: with the board focused the arrows pan, and Enter typed in
/// another box does not pick a result.
#[test]
fn search_keys_need_the_search_box() {
    let Some(board) = altimet() else { return };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.settings.schematic.auto_load = false;
    let frame = |app: &mut FreeBv, ev: Vec<Event>| frame_with(&ctx, app, ev, Modifiers::NONE);
    app.open_now(&board).unwrap();
    frame(&mut app, vec![]);
    app.actions.push(Action::ShowSearch);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(app.search.open);
    frame(&mut app, vec![Event::Text("C".into())]);
    frame(&mut app, vec![]);
    assert_eq!(ctx.memory(|m| m.focused()), Some(search_ui::query_id(0)));

    // The box has the keyboard: Down moves the cursor, the board stays.
    let cam = app.cam;
    frame(&mut app, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(app.search.cursor, 1);
    assert_eq!(app.cam, cam);

    // The board has it: Down pans, the cursor stays, Enter picks nothing.
    ctx.memory_mut(|m| m.surrender_focus(search_ui::query_id(0)));
    frame(&mut app, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert_eq!(app.search.cursor, 1);
    assert_ne!(app.cam.center, cam.center, "Down did not pan the board");
    frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert!(app.sel.parts.is_empty() && app.sel.net.is_none());

    // Enter typed in the multisearch box is not the search's either.
    app.multi.open = true;
    app.multi.focus = true;
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(ctx.memory(|m| m.focused()).is_some());
    assert_ne!(ctx.memory(|m| m.focused()), Some(search_ui::query_id(0)));
    frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert!(app.sel.parts.is_empty() && app.sel.net.is_none());

    // Back in the search box, Enter picks the result under the cursor.
    ctx.memory_mut(|m| m.request_focus(search_ui::query_id(0)));
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert!(!app.sel.parts.is_empty() || app.sel.net.is_some());
}

/// One Esc closes one thing, frontmost first, and only Esc with nothing
/// left to close clears the selection.
#[test]
fn escape_closes_the_frontmost_only() {
    let Some(board) = altimet() else { return };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.settings.schematic.auto_load = false;
    let frame = |app: &mut FreeBv, ev: Vec<Event>| frame_with(&ctx, app, ev, Modifiers::NONE);
    let esc = || vec![key(Key::Escape, Modifiers::NONE)];
    app.open_now(&board).unwrap();
    frame(&mut app, vec![]);
    app.actions.push(Action::SelectPart {
        part: PartId(0),
        add: false,
    });
    app.actions.push(Action::ShowSearch);
    app.actions.push(Action::ShowShortcuts);
    frame(&mut app, vec![]);
    app.error = Some((
        PathBuf::from("/nowhere/x.brd"),
        "unrecognised format".into(),
    ));
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    assert!(app.search.open && app.show_shortcuts && app.error.is_some());

    frame(&mut app, esc());
    assert!(app.error.is_none());
    assert!(app.show_shortcuts && app.search.open);
    frame(&mut app, esc());
    assert!(!app.show_shortcuts && app.search.open);
    frame(&mut app, esc());
    assert!(!app.search.open);
    assert_eq!(app.sel.parts, vec![PartId(0)], "Esc reached the selection");
    frame(&mut app, vec![]);
    frame(&mut app, esc());
    frame(&mut app, vec![]);
    assert!(app.sel.parts.is_empty());

    // Two windows: the one on top closes, the other stays.
    app.actions.push(Action::ShowSearch);
    app.actions.push(Action::ShowMultisearch);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let layer = |id: &str| egui::LayerId::new(egui::Order::Middle, egui::Id::unique(id));
    ctx.memory_mut(|m| m.areas_mut().move_to_top(layer(frame::SEARCH_WINDOW)));
    frame(&mut app, vec![]);
    frame(&mut app, esc());
    assert!(!app.search.open && app.multi.open);
    app.actions.push(Action::ShowSearch);
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    ctx.memory_mut(|m| m.areas_mut().move_to_top(layer(frame::MULTISEARCH_WINDOW)));
    frame(&mut app, vec![]);
    frame(&mut app, esc());
    assert!(app.search.open && !app.multi.open);
}

/// With the pointer over the docked schematic pane the board's view keys
/// do nothing; over the board they work.
#[test]
fn board_keys_skip_the_schematic_pane() {
    let Some(board) = altimet() else { return };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| frame_with(&ctx, app, ev, Modifiers::NONE);
    app.open_now(&board).unwrap();
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let Some(pane) = app.sch_pane_rect else {
        eprintln!("skipping: no schematic next to {}", board.display());
        return;
    };
    let over_pane = Event::PointerMoved(pane.center());
    frame(&mut app, vec![over_pane.clone()]);
    let (cam, butterfly) = (app.cam, app.butterfly);
    for k in [
        Key::Plus,
        Key::Minus,
        Key::ArrowLeft,
        Key::Comma,
        Key::Space,
        Key::M,
        Key::B,
        Key::F,
        Key::Home,
    ] {
        frame(&mut app, vec![over_pane.clone(), key(k, Modifiers::NONE)]);
    }
    frame(&mut app, vec![]);
    assert_eq!(app.cam, cam);
    assert_eq!(app.butterfly, butterfly);

    let over_board = Event::PointerMoved(app.main_vp.0.center());
    frame(&mut app, vec![over_board.clone()]);
    frame(&mut app, vec![over_board, key(Key::Plus, Modifiers::NONE)]);
    frame(&mut app, vec![]);
    assert!(app.cam.scale > cam.scale);
}

#[derive(Debug)]
struct TestDrop(PathBuf);

impl egui::DroppedFile for TestDrop {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// A dropped PDF opens as a schematic, not as a board; a board and a
/// PDF dropped together open as a pair.
#[test]
fn dropped_pdf_opens_as_schematic() {
    let Some(board) = altimet() else { return };
    let pdf = board.with_file_name("mlab-ALTIMET02-schematic.pdf");
    if !pdf.is_file() {
        eprintln!("skipping: no {}", pdf.display());
        return;
    }
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.settings.schematic.auto_load = false;
    let drop = |app: &mut FreeBv, files: &[&PathBuf]| {
        let mut raw = input(vec![], Modifiers::NONE);
        raw.dropped_files = files
            .iter()
            .map(|p| Arc::new(TestDrop((*p).clone())) as egui::DroppedFileHandle)
            .collect();
        let mut out = ctx.run_ui(raw, |ui| app.show(ui));
        out.textures_delta.clear();
    };

    // A PDF alone.
    drop(&mut app, &[&pdf]);
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert!(app.loading.is_none() && app.scene.is_none());
    assert_eq!(app.sch.path.as_ref(), Some(&pdf));
    app.actions.push(Action::CloseSchematic);
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);

    // A board and its PDF together.
    drop(&mut app, &[&pdf, &board]);
    run_until_loaded(&mut app, &ctx);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.scene.as_ref().map(|s| &s.path), Some(&board));
    assert_eq!(app.sch.path.as_ref(), Some(&pdf));
}

/// Selecting a net on its own drops the parts; Ctrl or Shift+click on a
/// pin adds its part to the selection instead of replacing it.
#[test]
fn net_selection_and_adding_pins() {
    let Some(board) = altimet() else { return };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.settings.schematic.auto_load = false;
    let frame = |app: &mut FreeBv, ev: Vec<Event>, m: Modifiers| frame_with(&ctx, app, ev, m);
    app.open_now(&board).unwrap();
    for _ in 0..3 {
        frame(&mut app, vec![], Modifiers::NONE);
    }

    // A clickable, on-screen signal pin and its part.
    let (pin, at) = {
        let scene = app.scene.as_ref().unwrap();
        let (vp, side) = app.main_vp;
        let xf = Xf::new(app.cam, side, vp);
        scene
            .board
            .pins
            .iter()
            .enumerate()
            .find(|(i, p)| {
                p.net.is_some()
                    && !scene.is_ground(p.net)
                    && !scene.is_nc(p.net)
                    && p.side.visible_from(side)
                    && vp.shrink(5.0).contains(xf.to_screen(p.position))
                    && app.part_active(scene, p.part)
                    && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
            })
            .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position)))
            .expect("pin on screen")
    };
    let pin_part = app.scene.as_ref().unwrap().board.pin(pin).part;
    let other = PartId(if pin_part.0 == 0 { 1 } else { 0 });

    // A net picked from a list after a part: only the net is selected.
    app.actions.push(Action::SelectPart {
        part: other,
        add: false,
    });
    frame(&mut app, vec![], Modifiers::NONE);
    let net = app.scene.as_ref().unwrap().board.pin(pin).net.unwrap();
    app.actions.push(Action::SelectNet(net));
    frame(&mut app, vec![], Modifiers::NONE);
    assert_eq!(app.sel.net, Some(net));
    assert!(app.sel.parts.is_empty(), "{:?}", app.sel.parts);

    // Ctrl+click and Shift+click on a pin add (then remove) its part.
    for m in [Modifiers::COMMAND, Modifiers::SHIFT] {
        app.actions.push(Action::SelectPart {
            part: other,
            add: false,
        });
        frame(&mut app, vec![], Modifiers::NONE);
        frame(&mut app, click(at, PointerButton::Primary), m);
        frame(&mut app, vec![], Modifiers::NONE);
        assert_eq!(app.sel.parts, vec![other, pin_part], "{m:?}");
        frame(&mut app, click(at, PointerButton::Primary), m);
        frame(&mut app, vec![], Modifiers::NONE);
        assert_eq!(app.sel.parts, vec![other], "{m:?}");
    }

    // A plain click still selects the pin and its net.
    frame(&mut app, click(at, PointerButton::Primary), Modifiers::NONE);
    frame(&mut app, vec![], Modifiers::NONE);
    assert_eq!(app.sel.pin, Some(pin));
    assert_eq!(app.sel.net, Some(net));
}

#[test]
fn match_count_says_plus_only_when_more() {
    assert_eq!(search_ui::match_count(0, false), "No matches");
    assert_eq!(search_ui::match_count(1, false), "1 match");
    assert_eq!(search_ui::match_count(300, false), "300 matches");
    assert_eq!(search_ui::match_count(300, true), "300+ matches");
}

/// The ALTIMET02 board open in a headless app, settled, with no schematic.
fn altimet_app(ctx: &egui::Context) -> Option<FreeBv> {
    let board = altimet()?;
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    // No PDF beside the board: these tests are about the board alone.
    app.settings.schematic.auto_load = false;
    app.open_now(&board).unwrap();
    for _ in 0..3 {
        frame_with(ctx, &mut app, vec![], Modifiers::NONE);
    }
    Some(app)
}

/// A signal (not ground, not NC) pin on screen and clickable, and where.
fn signal_pin_on_screen(app: &FreeBv) -> (PinId, Pos2) {
    let scene = app.scene.as_ref().unwrap();
    let (vp, side) = app.main_vp;
    let xf = Xf::new(app.cam, side, vp);
    scene
        .board
        .pins
        .iter()
        .enumerate()
        .find(|(i, p)| {
            p.net.is_some()
                && !scene.is_ground(p.net)
                && !scene.is_nc(p.net)
                && p.side.visible_from(side)
                && vp.shrink(40.0).contains(xf.to_screen(p.position))
                && app.part_active(scene, p.part)
                && scene.pin_at(p.position, side, 0.0, |_| true) == Some(PinId(*i as u32))
        })
        .map(|(i, p)| (PinId(i as u32), xf.to_screen(p.position)))
        .expect("pin on screen")
}

fn wheel(unit: egui::MouseWheelUnit, source: egui::MouseWheelSource, delta: Vec2) -> Event {
    Event::MouseWheel {
        unit,
        delta,
        phase: egui::TouchPhase::Move,
        source,
        modifiers: Modifiers::NONE,
    }
}

/// Two fingers on a trackpad pan the board and a pinch zooms; a mouse
/// wheel zooms. Settings > Navigation > Scroll gesture changes that.
#[test]
fn trackpad_scroll_pans_and_mouse_wheel_zooms() {
    use crate::settings::ScrollGesture;
    use egui::{MouseWheelSource as Src, MouseWheelUnit as Unit};
    let ctx = egui::Context::default();
    let Some(mut app) = altimet_app(&ctx) else {
        return;
    };
    assert_eq!(app.settings.scroll_gesture, ScrollGesture::Automatic);
    let c = app.main_vp.0.center();
    let run = |app: &mut FreeBv, e: Option<Event>| {
        let mut ev = vec![Event::PointerMoved(c)];
        ev.extend(e);
        frame_with(&ctx, app, ev, Modifiers::NONE);
    };
    run(&mut app, None);

    // Trackpad: the view moves, the scale stays.
    let before = app.cam;
    let pad = wheel(Unit::Point, Src::Trackpad, Vec2::new(30.0, -20.0));
    run(&mut app, Some(pad.clone()));
    assert_eq!(app.cam.scale, before.scale, "a trackpad scroll zoomed");
    assert_ne!(
        app.cam.center, before.center,
        "a trackpad scroll did not pan"
    );

    // Without a source, precise (point) deltas count as a trackpad.
    let before = app.cam;
    run(
        &mut app,
        Some(wheel(Unit::Point, Src::Unknown, Vec2::new(0.0, 25.0))),
    );
    assert_eq!(app.cam.scale, before.scale);
    assert_ne!(app.cam.center, before.center);

    // A mouse wheel notch zooms in at the pointer.
    let before = app.cam;
    let notch = wheel(Unit::Line, Src::Wheel, Vec2::new(0.0, 1.0));
    run(&mut app, Some(notch.clone()));
    assert!(
        app.cam.scale > before.scale * 1.05,
        "the wheel did not zoom"
    );

    // A pinch zooms.
    let before = app.cam;
    run(&mut app, Some(Event::Zoom(1.5)));
    assert!(app.cam.scale > before.scale * 1.4, "a pinch did not zoom");

    // Always zoom: the trackpad zooms too.
    app.settings.scroll_gesture = ScrollGesture::AlwaysZoom;
    let before = app.cam;
    run(
        &mut app,
        Some(wheel(Unit::Point, Src::Trackpad, Vec2::new(0.0, -40.0))),
    );
    assert!(
        app.cam.scale < before.scale,
        "Always zoom: trackpad did not zoom"
    );

    // Always pan: the wheel pans too.
    app.settings.scroll_gesture = ScrollGesture::AlwaysPan;
    let before = app.cam;
    run(&mut app, Some(notch));
    assert_eq!(app.cam.scale, before.scale, "Always pan: the wheel zoomed");
    assert_ne!(
        app.cam.center, before.center,
        "Always pan: the wheel did not pan"
    );
}

/// Right click on a pin opens the menu and searches nothing; Alt+click
/// (Option-click) searches the schematic instead of selecting.
#[test]
fn right_click_opens_menu_and_alt_click_searches() {
    let ctx = egui::Context::default();
    let Some(mut app) = altimet_app(&ctx) else {
        return;
    };
    let (pin, at) = signal_pin_on_screen(&app);
    let net = app.scene.as_ref().unwrap().board.pin(pin).net.unwrap();
    let net_name = app.scene.as_ref().unwrap().board.net(net).name.clone();

    frame_with(
        &ctx,
        &mut app,
        click(at, PointerButton::Secondary),
        Modifiers::NONE,
    );
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert!(
        egui::Popup::is_any_open(&ctx),
        "right click did not open the menu"
    );
    assert_eq!(app.context_target, Some(Item::Pin(pin)));
    assert!(
        app.toast.is_none(),
        "right click did something besides the menu"
    );
    // Esc closes it.
    frame_with(
        &ctx,
        &mut app,
        vec![key(Key::Escape, Modifiers::NONE)],
        Modifiers::NONE,
    );
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert!(!egui::Popup::is_any_open(&ctx));

    // Alt+click: a schematic search for the pin's net. No schematic is
    // open, so it says so, as a warning, and selects nothing.
    app.actions.push(Action::ClearSelection);
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    frame_with(
        &ctx,
        &mut app,
        click(at, PointerButton::Primary),
        Modifiers::ALT,
    );
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    let t = app.toast.clone().expect("a message");
    assert!(t.text.contains("No schematic"), "{t:?}");
    assert_eq!(t.level, super::hud::ToastLevel::Warning);
    assert_eq!(app.sel.pin, None, "Alt+click selected the pin");

    // With the setting off, Alt+click is a plain click.
    app.settings.schematic.option_click_search = false;
    frame_with(
        &ctx,
        &mut app,
        click(at, PointerButton::Primary),
        Modifiers::ALT,
    );
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert_eq!(app.sel.pin, Some(pin));
    assert_eq!(app.sel.net, Some(net), "{net_name}");
}

/// Back and Forward (Cmd+[ / Cmd+], the toolbar, mouse buttons 4 and 5)
/// return to the view and selection before and after each jump.
#[test]
fn back_and_forward_restore_view_and_selection() {
    let ctx = egui::Context::default();
    let Some(mut app) = altimet_app(&ctx) else {
        return;
    };
    let run = |app: &mut FreeBv, ev: Vec<Event>| frame_with(&ctx, app, ev, Modifiers::NONE);
    assert!(!app.nav.can_back());
    let start = app.cam;
    let parts = {
        let b = &app.scene.as_ref().unwrap().board;
        let top: Vec<PartId> = (0..b.parts.len() as u32)
            .map(PartId)
            .filter(|&p| b.part(p).side.visible_from(Side::Top) && b.part(p).pins.len() > 1)
            .take(2)
            .collect();
        top
    };
    let (a, b) = (parts[0], parts[1]);
    let jump = |app: &mut FreeBv, part: PartId| {
        app.actions.push(Action::SelectPart { part, add: false });
        app.actions.push(Action::ZoomPart(part));
        run(app, vec![]);
    };
    jump(&mut app, a);
    let at_a = app.cam;
    // Panning by hand adds no entry; it is kept in the one left.
    app.actions.push(Action::Pan(Vec2::new(25.0, 0.0)));
    run(&mut app, vec![]);
    let at_a_panned = app.cam;
    assert_ne!(at_a_panned, at_a);
    jump(&mut app, b);
    let at_b = app.cam;
    assert_ne!(at_b, at_a_panned);
    assert!(app.nav.can_back() && !app.nav.can_forward());

    let back = key(Key::OpenBracket, Modifiers::COMMAND);
    let fwd = key(Key::CloseBracket, Modifiers::COMMAND);
    run(&mut app, vec![back.clone()]);
    assert_eq!(app.cam, at_a_panned);
    assert_eq!(app.sel.parts, vec![a]);
    run(&mut app, vec![back.clone()]);
    assert_eq!(app.cam, start);
    assert!(app.sel.parts.is_empty());
    assert!(!app.nav.can_back());
    // Back with nowhere to go does nothing.
    run(&mut app, vec![back]);
    assert_eq!(app.cam, start);

    run(&mut app, vec![fwd]);
    assert_eq!(app.cam, at_a_panned);
    // Mouse button 5 goes forward, 4 back.
    let c = app.main_vp.0.center();
    let side_button = |button| {
        vec![
            Event::PointerMoved(c),
            Event::PointerButton {
                pos: c,
                button,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: c,
                button,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ]
    };
    run(&mut app, side_button(PointerButton::Extra2));
    assert_eq!(app.cam, at_b);
    assert_eq!(app.sel.parts, vec![b]);
    run(&mut app, side_button(PointerButton::Extra1));
    assert_eq!(app.cam, at_a_panned);

    // A new jump drops what was ahead.
    app.actions.push(Action::NavMark);
    app.actions.push(Action::SelectPart {
        part: b,
        add: false,
    });
    run(&mut app, vec![]);
    assert!(!app.nav.can_forward());
    assert!(app.nav.can_back());
}

/// File > Close board (Cmd+W) closes the board and goes back to the start
/// page; the key does nothing more there.
#[test]
fn close_board_returns_to_the_start_page() {
    let ctx = egui::Context::default();
    let Some(mut app) = altimet_app(&ctx) else {
        return;
    };
    let (pin, _) = signal_pin_on_screen(&app);
    app.actions.push(Action::SelectPin(pin));
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    frame_with(
        &ctx,
        &mut app,
        vec![key(Key::W, Modifiers::COMMAND)],
        Modifiers::NONE,
    );
    assert!(app.scene.is_none(), "Cmd+W did not close the board");
    assert!(!app.sch.is_open());
    assert_eq!(app.sel.pin, None);
    assert!(!app.nav.can_back());
    assert_eq!(
        app.recent
            .first()
            .map(|p| p.ends_with("mlab-ALTIMET02.brd")),
        Some(true)
    );
    // The start page draws, and Cmd+W again is harmless.
    frame_with(
        &ctx,
        &mut app,
        vec![key(Key::W, Modifiers::COMMAND)],
        Modifiers::NONE,
    );
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert!(app.scene.is_none());
}

/// A two-part board for tests that need a scene but no file.
pub(super) fn tiny_scene() -> Scene {
    use freebv_core::{BoardBuilder, PartSpec, PinSpec};
    let mut b = BoardBuilder::new();
    for (i, x) in [0.0, 400.0].into_iter().enumerate() {
        let p = b.add_part(PartSpec::new(format!("U{i}"), Side::Top));
        b.add_pin(p, PinSpec::at(Point::new(x, 0.0)).net("A"));
        b.add_pin(p, PinSpec::at(Point::new(x + 50.0, 0.0)).net("B"));
    }
    Scene::new(
        b.finish(),
        "tiny.brd".into(),
        freebv_formats::Format::Brd.name(),
    )
}

/// The toolbar's Top | Bottom | Both control: Both is the butterfly view,
/// Top and Bottom leave it for that side.
#[test]
fn side_control_switches_side_and_butterfly() {
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.install(tiny_scene(), [None, None]);
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert_eq!(app.side_view(), SideView::Top);
    let go = |app: &mut FreeBv, v: SideView| {
        app.actions.push(Action::ShowView(v));
        frame_with(&ctx, app, vec![], Modifiers::NONE);
    };
    go(&mut app, SideView::Bottom);
    assert_eq!((app.butterfly, app.cam.side), (false, Side::Bottom));
    go(&mut app, SideView::Both);
    assert!(app.butterfly);
    assert_eq!(app.side_view(), SideView::Both);
    // Out of butterfly onto the side asked for.
    go(&mut app, SideView::Top);
    assert_eq!((app.butterfly, app.cam.side), (false, Side::Top));
    go(&mut app, SideView::Both);
    go(&mut app, SideView::Bottom);
    assert_eq!((app.butterfly, app.cam.side), (false, Side::Bottom));
    // The keys still do what they did: B toggles butterfly, Space flips.
    frame_with(
        &ctx,
        &mut app,
        vec![key(Key::B, Modifiers::NONE)],
        Modifiers::NONE,
    );
    assert_eq!(app.side_view(), SideView::Both);
    frame_with(
        &ctx,
        &mut app,
        vec![key(Key::B, Modifiers::NONE)],
        Modifiers::NONE,
    );
    frame_with(
        &ctx,
        &mut app,
        vec![key(Key::Space, Modifiers::NONE)],
        Modifiers::NONE,
    );
    assert_eq!(app.side_view(), SideView::Top);
    // The toolbar draws with labels and without.
    app.settings.toolbar_labels = false;
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
}

/// Recent files are stored without `..` and can be removed one by one.
#[test]
fn recent_files_are_normalised_and_removable() {
    let dir = std::env::temp_dir().join(format!("freebv-recent-{}", std::process::id()));
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let a = dir.join("a.brd");
    let b = dir.join("b.brd");
    std::fs::write(&a, b"x").unwrap();
    std::fs::write(&b, b"x").unwrap();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.add_recent(&sub.join("..").join("a.brd"));
    app.add_recent(&b);
    app.add_recent(&a);
    let clean = crate::paths::normalise(&a);
    assert_eq!(app.recent.len(), 2, "{:?}", app.recent);
    assert_eq!(app.recent[0], clean);
    assert!(!app.recent[0].to_string_lossy().contains(".."));
    // Older lists with `..` are tidied (and merged) on start.
    app.recent = vec![
        sub.join("..").join("a.brd"),
        a.clone(),
        dir.join("gone.brd"),
    ];
    app.prune_recent();
    assert_eq!(app.recent, vec![clean.clone()]);
    // Remove from Recents.
    let ctx = egui::Context::default();
    app.add_recent(&b);
    app.actions
        .push(Action::RemoveRecent(sub.join("..").join("a.brd")));
    frame_with(&ctx, &mut app, vec![], Modifiers::NONE);
    assert_eq!(app.recent, vec![crate::paths::normalise(&b)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Alt+Cmd+I (Ctrl+Alt+I elsewhere) shows and hides the Inspector.
#[test]
fn inspector_key_toggles_the_panel() {
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.install(tiny_scene(), [None, None]);
    assert!(app.settings.show_info_panel);
    let k = key(Key::I, Modifiers::COMMAND | Modifiers::ALT);
    frame_with(
        &ctx,
        &mut app,
        vec![k.clone()],
        Modifiers::COMMAND | Modifiers::ALT,
    );
    assert!(!app.settings.show_info_panel);
    frame_with(&ctx, &mut app, vec![k], Modifiers::COMMAND | Modifiers::ALT);
    assert!(app.settings.show_info_panel);
}

/// Cmd+K (Ctrl+K elsewhere) and the toolbar button show and hide AI help,
/// with or without a board.
#[test]
fn ai_help_key_toggles_the_panel() {
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let ai = crate::ai::AiHelp::new(None, Box::new(crate::ai::MemoryStore::default()));
    crate::ai::install(&mut app.panels, &mut app.overlays, ai);
    let id = crate::ai::PANEL_ID;
    let k = key(Key::K, Modifiers::COMMAND);
    frame_with(&ctx, &mut app, vec![k.clone()], Modifiers::COMMAND);
    assert!(app.panels.is_open(id));
    app.install(tiny_scene(), [None, None]);
    frame_with(&ctx, &mut app, vec![k], Modifiers::COMMAND);
    assert!(!app.panels.is_open(id));
}

/// Appearance: System follows the system's theme, and the board colours
/// follow the window.
#[test]
fn appearance_follows_the_system() {
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let mut raw = input(vec![], Modifiers::NONE);
    raw.system_theme = Some(egui::Theme::Light);
    ctx.run_ui(raw.clone(), |ui| app.show(ui))
        .textures_delta
        .clear();
    ctx.run_ui(raw.clone(), |ui| app.show(ui))
        .textures_delta
        .clear();
    assert!(!app.settings.dark);
    assert_eq!(Palette::for_settings(&app.settings), Palette::light());
    app.settings.appearance = crate::settings::Appearance::Dark;
    ctx.run_ui(raw.clone(), |ui| app.show(ui))
        .textures_delta
        .clear();
    assert!(app.settings.dark);
    assert_eq!(ctx.theme(), egui::Theme::Dark);
    // Text size is egui's zoom, on top of what was there.
    app.settings.text_scale = 1.3;
    for _ in 0..2 {
        ctx.run_ui(raw.clone(), |ui| app.show(ui))
            .textures_delta
            .clear();
    }
    assert!(
        (ctx.zoom_factor() - 1.3).abs() < 1e-4,
        "{}",
        ctx.zoom_factor()
    );
    app.settings.text_scale = 1.0;
    for _ in 0..2 {
        ctx.run_ui(raw.clone(), |ui| app.show(ui))
            .textures_delta
            .clear();
    }
    assert!((ctx.zoom_factor() - 1.0).abs() < 1e-4);
}

/// Ids are indices into one board: opening another board (without closing
/// the first) must drop every id the old one left behind.
#[test]
fn opening_another_board_forgets_old_ids() {
    let mut boards: Vec<(usize, PathBuf)> = fixtures()
        .into_iter()
        .filter_map(|p| {
            let b = freebv_formats::load_path(&p).ok()?.board;
            Some((b.pins.len().min(b.nets.len()), p))
        })
        .collect();
    boards.sort();
    let (Some((_, small)), Some((_, big))) = (boards.first().cloned(), boards.last().cloned())
    else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv| {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&big).unwrap();
    frame(&mut app);
    let scene = app.scene.as_ref().unwrap();
    let last_net = NetId(scene.board.nets.len() as u32 - 1);
    let last_pin = PinId(scene.board.pins.len() as u32 - 1);
    app.readings_ui.walk = Some(crate::readings_ui::Walk {
        kind: crate::readings_ui::WalkKind::PowerRails,
        nets: vec![last_net, last_net],
        pos: 0,
    });
    app.hover_board = Some(Item::Pin(last_pin));
    app.hover_panel = Some(Item::Pin(last_pin));
    app.hover_panel_net = Some(last_net);
    app.context_target = Some(Item::Pin(last_pin));

    app.open_now(&small).unwrap();
    assert!(app.readings_ui.walk.is_none());
    assert!(app.readings_ui.quick.is_none());
    assert_eq!(app.hover_board, None);
    assert_eq!(app.hover_panel, None);
    assert_eq!(app.hover_panel_net, None);
    assert_eq!(app.context_target, None);
    // Stepping a walk that is gone, and drawing, stay on the new board.
    app.actions.push(Action::WalkStep(1));
    frame(&mut app);
    frame(&mut app);
}

/// The butterfly view shows both sides already: Flip does nothing there
/// rather than sliding the camera sideways.
#[test]
fn flip_in_butterfly_keeps_the_view() {
    let Some(board) = fixtures().into_iter().next() else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv| {
        let mut out = ctx.run_ui(input(vec![], Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&board).unwrap();
    app.actions.push(Action::ToggleButterfly);
    frame(&mut app);
    frame(&mut app);
    // Off the board centre, so a flip would move the camera.
    app.cam.center = Point::new(app.cam.center.x + 300.0, app.cam.center.y);
    let before = app.cam;
    app.actions
        .push(Action::FlipSide(Some(Pos2::new(900.0, 400.0))));
    app.actions.push(Action::FlipVertical);
    frame(&mut app);
    assert_eq!(app.cam, before);
    // Mirror still works there, and keeps the main half's centre still.
    app.actions.push(Action::Mirror);
    frame(&mut app);
    assert!(app.cam.mirror);
    assert!(app.cam.center.distance(before.center) < 1e-6);
}

#[test]
fn not_fitted_parts_can_be_hidden() {
    use crate::scene::HideReason;
    use freebv_core::{BoardBuilder, NotFitted, PartSpec, PinSpec};
    let mut b = BoardBuilder::new();
    let r1 = b.add_part(PartSpec {
        value: Some("DNP".into()),
        ..PartSpec::new("R1", Side::Top)
    });
    b.add_pin(r1, PinSpec::at(Point::new(0.0, 0.0)).net("A"));
    let r2 = b.add_part(PartSpec {
        value: Some("10k".into()),
        ..PartSpec::new("R2", Side::Top)
    });
    b.add_pin(r2, PinSpec::at(Point::new(50.0, 0.0)).net("A"));
    let r3 = b.add_part(PartSpec::new("R3", Side::Top));
    b.add_pin(r3, PinSpec::at(Point::new(90.0, 0.0)).net("B"));
    b.part_mut(r3).dnp = true;
    let scene = Scene::new(b.finish(), "dnp.brd".into(), "BRD");
    assert_eq!(scene.parts[0].not_fitted, Some(NotFitted::Value));
    assert_eq!(scene.parts[1].not_fitted, None);
    assert_eq!(scene.parts[2].not_fitted, Some(NotFitted::File));
    let mut s = crate::settings::Settings::default();
    assert_eq!(scene.parts[0].hide_reason(&s.hide_rules()), None);
    s.hide_not_fitted = true;
    let rules = s.hide_rules();
    assert_eq!(
        scene.parts[0].hide_reason(&rules),
        Some(HideReason::NotFitted)
    );
    assert_eq!(scene.parts[1].hide_reason(&rules), None);
}

/// Clicking the ring of a selected net's pad on the hidden side flips the
/// view there and selects that pad, which stays under the pointer.
#[test]
fn clicking_a_hidden_side_ring_flips_there() {
    let Some(path) = fixtures()
        .into_iter()
        .find(|p| p.ends_with("meadow-f7-micro.cad"))
    else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let frame = |app: &mut FreeBv, ev: Vec<Event>| {
        let mut out = ctx.run_ui(input(ev, Modifiers::NONE), |ui| app.show(ui));
        out.textures_delta.clear();
    };
    app.open_now(&path).unwrap();
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    // A net with pads on both sides; select it from a top pad.
    let (net, far) = {
        let sc = app.scene.as_ref().unwrap();
        let b = &sc.board;
        (0..b.nets.len())
            .map(|n| NetId(n as u32))
            .filter(|&n| !sc.ground[n.index()] && !sc.nc[n.index()])
            .find_map(|n| {
                let pins = &b.net(n).pins;
                let top = pins.iter().any(|&p| b.pin(p).side == Side::Top);
                let far = pins
                    .iter()
                    .copied()
                    .find(|&p| b.pin(p).side == Side::Bottom)?;
                top.then_some((n, far))
            })
            .expect("a net on both sides")
    };
    app.cam.side = Side::Top;
    app.actions.push(Action::SelectNet(net));
    for _ in 0..5 {
        frame(&mut app, vec![]);
    }
    let at = {
        let (vp, side) = app.main_vp;
        let xf = Xf::new(app.cam, side, vp);
        xf.to_screen(app.scene.as_ref().unwrap().board.pin(far).position)
    };
    assert!(app.main_vp.0.contains(at), "far pad off screen");
    frame(&mut app, click(at, PointerButton::Primary));
    frame(&mut app, vec![]);
    assert_eq!(app.cam.side, Side::Bottom);
    assert_eq!(app.sel.pin, Some(far));
    let (vp, side) = app.main_vp;
    let xf = Xf::new(app.cam, side, vp);
    let now = xf.to_screen(app.scene.as_ref().unwrap().board.pin(far).position);
    assert!(now.distance(at) < 1.0, "pad moved from {at:?} to {now:?}");
}
