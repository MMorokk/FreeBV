//! The example plugins running inside the app. Build them first with
//! `scripts/build-plugins.sh`; without them these tests skip, unless
//! `FREEBV_REQUIRE_PLUGINS` is set (as in CI).

use super::*;
use crate::settings::PluginEntry;

/// Plugin formats live in one process-wide registry, so tests that start
/// plugins take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn plugin_folder(dir: &str, wasm: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let built = std::env::var_os("FREEBV_TEST_PLUGINS")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target/plugins"))
        .join(wasm);
    if !built.exists() {
        assert!(
            std::env::var_os("FREEBV_REQUIRE_PLUGINS").is_none(),
            "{} missing; run scripts/build-plugins.sh",
            built.display()
        );
        eprintln!("skipping: plugins not built");
        return None;
    }
    // One folder per call: tests run in parallel and remove their folders.
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!(
        "freebv-app-plugin-{}-{n}-{wasm}",
        std::process::id()
    ));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(
        root.join("plugins").join(dir).join("plugin.toml"),
        folder.join("plugin.toml"),
    )
    .unwrap();
    std::fs::copy(&built, folder.join(wasm)).unwrap();
    Some(folder)
}

fn install(app: &mut FreeBv, id: &str, folder: &Path) {
    let (m, _) = crate::plugins::read_folder(folder).unwrap();
    app.settings.plugins.developer_mode = true;
    app.settings.plugins.installed.insert(
        id.into(),
        PluginEntry {
            version: m.version,
            enabled: true,
            granted: m.permissions.iter().map(|p| p.to_string()).collect(),
            auto_update: false,
            source: format!("dev:{}", folder.display()),
            key: String::new(),
        },
    );
}

fn frames(app: &mut FreeBv, ctx: &egui::Context, until: impl Fn(&FreeBv) -> bool) {
    for _ in 0..400 {
        let mut out = ctx.run_ui(RawInputFor::screen(), |ui| app.show(ui));
        out.textures_delta.clear();
        if until(app) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("plugin did not get there in time");
}

struct RawInputFor;
impl RawInputFor {
    fn screen() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(ScreenRect::from_min_size(
                Pos2::ZERO,
                Vec2::new(1280.0, 800.0),
            )),
            ..Default::default()
        }
    }
}

#[test]
fn format_and_viewer_plugins_in_the_app() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(pinlist), Some(hello)) = (
        plugin_folder("examples/pinlist", "pinlist.wasm"),
        plugin_folder("examples/hello", "hello.wasm"),
    ) else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    install(&mut app, "pinlist", &pinlist);
    install(&mut app, "hello", &hello);
    app.start_plugins(&ctx);

    // The viewer plugin registers its panel and command once loaded.
    frames(&mut app, &ctx, |a| {
        a.panels.list().any(|(id, _, _)| id == "hello/parts")
    });
    assert!(app.commands.get("hello/count").is_some());

    // The format plugin opens its own files.
    let board = pinlist.join("test.pinlist");
    std::fs::write(
        &board,
        "FREEBV-PINLIST 1\nU1,top,1,0,0,VCC\nU1,top,2,100,0,GND\nR1,top,1,0,100,VCC\n",
    )
    .unwrap();
    app.open(board);
    frames(&mut app, &ctx, |a| a.loading.is_none());
    let scene = app.scene.as_ref().expect("board opened by the plugin");
    assert!(scene.format.contains("Pin list"), "{}", scene.format);
    assert_eq!(scene.board.parts.len(), 2);

    // A command from the menu reaches the plugin; its panel row click
    // comes back as a navigation the app applies.
    app.actions.push(Action::RunCommand("hello/count".into()));
    let logged = |a: &FreeBv| {
        matches!(a.plugins.loaded.get("hello").and_then(|l| l.running.as_ref()),
            Some(crate::plugins::Running::Viewer(r)) if r.shared().logs.iter().any(|l| l.text.starts_with("2 parts")))
    };
    frames(&mut app, &ctx, logged);
    if let Some(crate::plugins::Running::Viewer(r)) = app
        .plugins
        .loaded
        .get("hello")
        .and_then(|l| l.running.as_ref())
    {
        r.send(crate::plugins::runner::Msg::Input(
            "parts".into(),
            freebv_plugin_host::wit::Input::Row(("parts".into(), 1)),
        ));
    }
    frames(&mut app, &ctx, |a| !a.sel.parts.is_empty());
    let scene = app.scene.as_ref().unwrap();
    assert_eq!(scene.board.part(app.sel.parts[0]).name, "R1");

    // Uninstalling takes everything away.
    app.plugin_action_for_test(&ctx, "hello");
    assert!(!app.panels.list().any(|(id, _, _)| id.starts_with("hello/")));
    assert!(app.commands.get("hello/count").is_none());
    std::fs::remove_dir_all(&pinlist).ok();
    std::fs::remove_dir_all(&hello).ok();
}

#[test]
fn signed_package_installs_and_runs_without_developer_mode() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(hello) = plugin_folder("examples/hello", "hello.wasm") else {
        return;
    };
    let (sk, pk) = freebv_plugin_host::package::generate_key().unwrap();
    let text = std::fs::read_to_string(hello.join("plugin.toml")).unwrap();
    let wasm = std::fs::read(hello.join("hello.wasm")).unwrap();
    let bytes = freebv_plugin_host::package::pack(&text, &wasm, &sk).unwrap();
    let file = hello.join("hello-0.1.0.fbvp");
    std::fs::write(&file, bytes).unwrap();

    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    app.plugins.pkg_dir = Some(hello.join("installed"));
    app.install_file_for_test(&file);
    let c = app.plugins.consent.as_ref().expect("install screen");
    assert!(c.signature.contains("check this key"), "{}", c.signature);
    app.plugin_action_install_for_test(&ctx);
    assert_eq!(app.settings.plugins.installed["hello"].key, pk);
    assert!(!app.settings.plugins.developer_mode);
    frames(&mut app, &ctx, |a| {
        a.panels.list().any(|(id, _, _)| id == "hello/parts")
    });

    // Tampering with the installed copy stops it from loading next time.
    std::fs::write(
        hello.join("installed/hello/hello.wasm"),
        b"\0asm\x0d\0\x01\0",
    )
    .unwrap();
    app.start_plugins(&ctx);
    let err = app.plugins.loaded["hello"]
        .error
        .clone()
        .unwrap_or_default();
    assert!(err.contains("changed on disk"), "{err}");
    std::fs::remove_dir_all(&hello).ok();
}

#[test]
fn a_plugin_turned_on_later_sees_the_open_board() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(hello) = plugin_folder("examples/hello", "hello.wasm") else {
        return;
    };
    let ctx = egui::Context::default();
    let mut app = FreeBv {
        headless: true,
        ..FreeBv::default()
    };
    let mut b = freebv_core::BoardBuilder::new();
    for name in ["U1", "R1", "C1"] {
        b.add_part(freebv_core::PartSpec::new(name, Side::Top));
    }
    app.scene = Some(Scene::new(b.finish(), "x.brd".into(), "BRD"));
    frames(&mut app, &ctx, |_| true);
    install(&mut app, "hello", &hello);
    app.start_plugins(&ctx);
    frames(&mut app, &ctx, |a| a.commands.get("hello/count").is_some());
    app.actions.push(Action::RunCommand("hello/count".into()));
    frames(&mut app, &ctx, |a| {
        matches!(a.plugins.loaded.get("hello").and_then(|l| l.running.as_ref()),
            Some(crate::plugins::Running::Viewer(r)) if r.shared().logs.iter().any(|l| l.text.starts_with("3 parts")))
    });
    std::fs::remove_dir_all(&hello).ok();
}
