//! Runs the example and hostile plugins from `plugins/`.
//!
//! Build them first with `scripts/build-plugins.sh`. Without them these
//! tests skip, unless `FREEBV_REQUIRE_PLUGINS` is set (as in CI).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use freebv_core::{BoardBuilder, PartSpec, PinSpec, Point, Side};
use freebv_plugin_host::wit::{Event, Input, Level, NavigateTo, Shape, Widget};
use freebv_plugin_host::{
    Error, FormatPlugin, Grants, HttpRequest, HttpResponse, Manifest, Net, Permission, Request,
    Storage, ViewerPlugin, ViewerSetup,
};

fn plugin(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("FREEBV_TEST_PLUGINS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugins"));
    match std::fs::read(dir.join(format!("{name}.wasm"))) {
        Ok(b) => Some(b),
        Err(e) => {
            assert!(
                std::env::var_os("FREEBV_REQUIRE_PLUGINS").is_none(),
                "{name}.wasm missing in {}: {e}; run scripts/build-plugins.sh",
                dir.display()
            );
            eprintln!("skipping: {name}.wasm not built (scripts/build-plugins.sh)");
            None
        }
    }
}

fn manifest(dir: &str) -> Manifest {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins")
        .join(dir)
        .join("plugin.toml");
    Manifest::parse(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("freebv-plugin-test-{}-{name}", std::process::id()))
}

fn board() -> freebv_core::Board {
    let mut bb = BoardBuilder::new();
    for (name, net) in [("U1", "VCC"), ("R1", "VCC"), ("C1", "GND")] {
        let p = bb.add_part(PartSpec::new(name, Side::Top));
        bb.add_pin(
            p,
            PinSpec {
                number: "1".into(),
                position: Point::new(10.0, 10.0),
                net: Some(net.into()),
                ..PinSpec::default()
            },
        );
    }
    bb.finish()
}

#[derive(Default)]
struct FakeNet(Mutex<Vec<String>>);

impl Net for FakeNet {
    fn send(&self, r: &HttpRequest, _max: usize) -> Result<HttpResponse, String> {
        self.0.lock().unwrap().push(r.url.clone());
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: b"ok".to_vec(),
        })
    }
}

fn setup(m: &Manifest, storage: Option<Storage>) -> ViewerSetup {
    ViewerSetup {
        id: m.id.clone(),
        grants: Grants::new(m.permissions.clone()),
        storage,
        net: None,
    }
}

#[test]
fn hello_panel_command_overlay_and_storage() {
    let Some(wasm) = plugin("hello") else { return };
    let m = manifest("examples/hello");
    let dir = temp("hello");
    let mut p = ViewerPlugin::load(&wasm, setup(&m, Some(Storage::new(&dir, 1 << 20)))).unwrap();
    let reg = p.registration().clone();
    assert_eq!(reg.panels[0].id, "parts");
    assert_eq!(reg.commands[0].id, "count");
    assert!(reg.overlay);

    let w = p.panel("parts").unwrap();
    assert!(matches!(&w[1], Widget::Hint(h) if h.contains("Open a board")));

    let b = board();
    p.set_board(Some(&b));
    p.event(&Event::BoardOpened("Test".into())).unwrap();
    p.set_selection(Some("VCC".into()), None, Vec::new());
    p.event(&Event::SelectionChanged(
        freebv_plugin_host::wit::Selection {
            net: Some("VCC".into()),
            pin: None,
            parts: Vec::new(),
        },
    ))
    .unwrap();
    let w = p.panel("parts").unwrap();
    assert!(w
        .iter()
        .any(|w| matches!(w, Widget::Table(t) if t.rows.len() == 3)));

    p.command("count").unwrap();
    p.command("count").unwrap();
    assert!(p.logs().any(|l| l.text == "3 parts (counted 2 times)"));
    assert!(dir.exists());

    let o = p.overlay().unwrap();
    assert_eq!(o.len(), 2);
    assert!(matches!(o[0].shape, Shape::Circle(_)));

    p.input("parts", &Input::Text(("filter".into(), "r".into())))
        .unwrap();
    p.input("parts", &Input::Row(("parts".into(), 0))).unwrap();
    p.input("parts", &Input::Clicked("copy-net".into()))
        .unwrap();
    assert_eq!(
        p.take_requests(),
        vec![
            Request::Navigate(NavigateTo::Part("R1".into())),
            Request::Clipboard("VCC".into())
        ]
    );

    // Taking a permission away works at once.
    let mut g: Vec<Permission> = m.permissions.clone();
    g.retain(|x| *x != Permission::BoardAnnotate && *x != Permission::ClipboardWrite);
    p.set_grants(Grants::new(g));
    assert!(p.overlay().unwrap().is_empty());
    p.input("parts", &Input::Clicked("copy-net".into()))
        .unwrap();
    assert!(p.take_requests().is_empty());
    let w = p.panel("parts").unwrap();
    assert!(w
        .iter()
        .any(|w| matches!(w, Widget::Hint(h) if h == "permission clipboard.write not granted")));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn registration_needs_permissions() {
    let Some(wasm) = plugin("hello") else { return };
    let m = manifest("examples/hello");
    let mut s = setup(&m, None);
    s.grants = Grants::new(vec![
        Permission::BoardRead,
        Permission::UiPanel,
        Permission::UiCommand,
    ]);
    match ViewerPlugin::load(&wasm, s) {
        Err(Error::Refused(m)) => assert!(m.contains("board.annotate"), "{m}"),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("loaded without board.annotate"),
    }
}

fn hostile(grants: Vec<Permission>, net: Option<Arc<dyn Net>>) -> Option<ViewerPlugin> {
    let wasm = plugin("hostile")?;
    let mut g = vec![Permission::UiPanel, Permission::UiCommand];
    g.extend(grants);
    Some(
        ViewerPlugin::load(
            &wasm,
            ViewerSetup {
                id: "hostile".into(),
                grants: Grants::new(g),
                storage: None,
                net,
            },
        )
        .unwrap(),
    )
}

fn warnings(p: &ViewerPlugin) -> Vec<String> {
    p.logs()
        .filter(|l| l.level == Level::Warn)
        .map(|l| l.text.clone())
        .collect()
}

#[test]
fn undeclared_permissions_are_refused() {
    let Some(mut p) = hostile(Vec::new(), None) else {
        return;
    };
    p.command("steal").unwrap();
    assert_eq!(
        warnings(&p),
        vec![
            "board: permission board.read not granted",
            "selection: permission board.read not granted",
            "storage: permission file.plugin-dir not granted",
            "clipboard: permission clipboard.write not granted",
        ]
    );
    p.command("notes").unwrap();
    assert!(warnings(&p)
        .iter()
        .any(|w| w == "notes: permission notes.read not granted"));
    assert!(p.take_requests().is_empty());
}

#[test]
fn network_only_to_granted_hosts() {
    let net = Arc::new(FakeNet::default());
    let Some(mut p) = hostile(
        vec![Permission::Net("api.example.com".into())],
        Some(net.clone()),
    ) else {
        return;
    };
    p.command("net").unwrap();
    let w = warnings(&p);
    assert_eq!(
        w[0],
        "https://evil.example.org/steal: permission net:evil.example.org not granted"
    );
    assert_eq!(w[1], "http://api.example.com/: only https URLs are allowed");
    assert!(w[2].contains("not a plain host name"), "{}", w[2]);
    assert_eq!(w[3], "https://api.example.com/ok: allowed");
    assert_eq!(*net.0.lock().unwrap(), vec!["https://api.example.com/ok"]);
}

#[test]
fn runaway_plugins_are_stopped_then_turned_off() {
    let Some(mut p) = hostile(Vec::new(), None) else {
        return;
    };
    let t = std::time::Instant::now();
    match p.panel("spin") {
        Err(Error::Fault(m)) => assert!(
            m.contains("instruction budget") || m.contains("too long"),
            "{m}"
        ),
        r => panic!("{r:?}"),
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
    assert!(matches!(p.command("eat"), Err(Error::Fault(_))));
    assert_eq!(p.faults(), 2);
    assert!(!p.is_disabled());
    // A fresh instance after each fault: the plugin still works.
    p.command("steal").unwrap();
    assert!(matches!(p.command("panic"), Err(Error::Fault(_))));
    assert!(p.is_disabled());
    assert_eq!(p.command("steal"), Err(Error::Disabled));
}

#[test]
fn stack_overflow_is_a_fault() {
    let Some(mut p) = hostile(Vec::new(), None) else {
        return;
    };
    assert!(matches!(p.command("deep"), Err(Error::Fault(_))));
}

#[test]
fn format_plugin_reads_its_format() {
    let Some(wasm) = plugin("pinlist") else {
        return;
    };
    let m = manifest("examples/pinlist");
    let f = FormatPlugin::load(&m, &wasm).unwrap();
    let text = b"FREEBV-PINLIST 1\n# part,side,pin,x,y,net\nU1,top,1,100,200,VCC\nU1,top,2,150,200,\nR1,bottom,1,0,0,VCC\n";
    assert!(f.sniff("pinlist", text));
    assert!(!f.sniff("pinlist", b"something else"));
    let b = f.parse("pinlist", text).unwrap();
    assert_eq!(b.parts.len(), 2);
    assert_eq!(b.pins.len(), 3);
    assert_eq!(b.nets.len(), 1);
    assert_eq!(b.parts[1].side, Side::Bottom);
    assert!(
        matches!(f.parse("pinlist", b"FREEBV-PINLIST 1\nx\n"), Err(Error::Refused(m)) if m.contains("line 2"))
    );
}

#[test]
fn hostile_format_plugin_is_contained() {
    let Some(wasm) = plugin("hostile_format") else {
        return;
    };
    let m = Manifest::parse(
        r#"
id = "bad"
name = "Bad"
version = "0.1.0"
publisher = "Test"
licence = "MIT"
kind = "format"
api = "0.1"
wasm = "bad.wasm"
permissions = ["format.parse"]
[[formats]]
id = "xx"
name = "X"
"#,
    )
    .unwrap();
    let f = FormatPlugin::load(&m, &wasm).unwrap();
    let t = std::time::Instant::now();
    assert!(!f.sniff("xx", b"abc"));
    assert!(t.elapsed() < std::time::Duration::from_secs(3));
    assert!(matches!(f.parse("nan", b""), Err(Error::Refused(m)) if m.contains("out of range")));
    assert!(
        matches!(f.parse("orphan", b""), Err(Error::Refused(m)) if m.contains("does not exist"))
    );
}

#[test]
fn components_with_other_imports_do_not_load() {
    // A component that wants WASI's filesystem gets nothing to link to.
    let wat = r#"(component
        (import "wasi:filesystem/types@0.2.0" (instance))
    )"#;
    let bytes = wat::parse_str(wat).unwrap();
    let r = ViewerPlugin::load(
        &bytes,
        ViewerSetup {
            id: "x".into(),
            grants: Grants::default(),
            storage: None,
            net: None,
        },
    );
    assert!(matches!(r, Err(Error::Load(_))));
    assert!(matches!(
        ViewerPlugin::load(
            b"not wasm",
            ViewerSetup {
                id: "x".into(),
                grants: Grants::default(),
                storage: None,
                net: None
            }
        ),
        Err(Error::Load(_))
    ));
}
