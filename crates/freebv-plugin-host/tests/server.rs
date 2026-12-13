//! Runs the example server plugin from `plugins/` (see tests/plugins.rs
//! for how the plugins get built).

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use freebv_plugin_host::server::wit::{IndexItem, Submission, Upload, Verdict};
use freebv_plugin_host::server::{Kv, ServerPlugin};
use freebv_plugin_host::{Error, Grants, Manifest, Permission};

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

#[derive(Default)]
struct MemKv(Mutex<BTreeMap<String, Vec<u8>>>);

impl Kv for MemKv {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap().insert(key.into(), value.to_vec());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
    fn keys(&self) -> Result<Vec<String>, String> {
        Ok(self.0.lock().unwrap().keys().cloned().collect())
    }
}

fn upload(head: &[u8]) -> Upload {
    Upload {
        hash: "ab".repeat(32),
        size: head.len() as u64,
        visibility: "public".into(),
        role: "uploader".into(),
        head: head.to_vec(),
    }
}

fn count(kv: &MemKv) -> u64 {
    kv.get("checked")
        .unwrap()
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .unwrap_or(0)
}

#[test]
fn upload_guard_runs_every_hook() {
    let Some(wasm) = plugin("upload_guard") else {
        return;
    };
    let m = manifest("examples/upload-guard");
    let kv = Arc::new(MemKv::default());
    let p = ServerPlugin::load(
        &m,
        &wasm,
        Grants::new(m.permissions.clone()),
        Some(kv.clone()),
    )
    .unwrap();
    assert_eq!(
        p.hooks().collect::<Vec<_>>(),
        ["upload.validate", "submission.review", "search.index"]
    );

    let ok = p.validate_upload(upload(b"BRD2 data")).unwrap();
    assert_eq!(ok.value, Verdict::Accept);
    assert!(ok.logs[0].1.contains("1 so far"));
    for head in [&b"MZ\x90\x00"[..], b"\x7fELF\x02"] {
        let r = p.validate_upload(upload(head)).unwrap();
        assert!(matches!(r.value, Verdict::Reject(ref why) if why.contains("programs")));
    }
    // Fresh instance each call; the count lives in the server's store.
    assert_eq!(count(&kv), 3);

    let sub = |files, records| Submission {
        id: "s1".into(),
        name: "Laptop".into(),
        submitter: "ann".into(),
        files,
        records,
        size: 0,
    };
    assert_eq!(
        p.review_submission(&sub(1, 0))
            .unwrap()
            .value
            .note
            .as_deref(),
        Some("files only, no notes or readings")
    );
    assert_eq!(p.review_submission(&sub(1, 2)).unwrap().value.note, None);

    let terms = p
        .index_terms(&IndexItem {
            hash: "cd".repeat(32),
            format: "GenCAD".into(),
            text: "U1 R1 VCC".into(),
        })
        .unwrap();
    assert_eq!(terms.value, ["fbv-indexed"]);
}

#[test]
fn hooks_need_their_permission_and_storage_needs_server_kv() {
    let Some(wasm) = plugin("upload_guard") else {
        return;
    };
    let m = manifest("examples/upload-guard");
    let kv = Arc::new(MemKv::default());
    // Only upload.read granted: no storage, no other hooks.
    let p = ServerPlugin::load(
        &m,
        &wasm,
        Grants::new(vec![Permission::UploadRead]),
        Some(kv.clone()),
    )
    .unwrap();
    assert_eq!(p.hooks().collect::<Vec<_>>(), ["upload.validate"]);
    assert!(!p.handles("search.index"));
    assert_eq!(
        p.validate_upload(upload(b"x")).unwrap().value,
        Verdict::Accept
    );
    assert_eq!(count(&kv), 0, "storage was refused, so nothing was written");
    assert!(matches!(
        p.index_terms(&IndexItem {
            hash: String::new(),
            format: String::new(),
            text: String::new(),
        }),
        Err(Error::Refused(_))
    ));
}

#[test]
fn only_server_manifests_load_as_server_plugins() {
    let Some(wasm) = plugin("upload_guard") else {
        return;
    };
    let viewer = manifest("examples/hello");
    assert!(ServerPlugin::load(&viewer, &wasm, Grants::default(), None).is_err());
    // A viewer component does not satisfy the server world.
    if let Some(hello) = plugin("hello") {
        let mut m = manifest("examples/upload-guard");
        m.wasm = "hello.wasm".into();
        assert!(ServerPlugin::load(&m, &hello, Grants::default(), None).is_err());
    }
}

const HOSTILE: &str = r#"
id = "hostile-server"
name = "Hostile server"
version = "0.1.0"
publisher = "FreeBV tests"
licence = "MIT"
source = "https://github.com/MMorokk/FreeBV"
kind = "server"
api = "0.1"
wasm = "hostile_server.wasm"
permissions = ["server.kv", "upload.read", "submission.read", "search.read"]
"#;

#[test]
fn hostile_server_plugin_is_contained() {
    let Some(wasm) = plugin("hostile_server") else {
        return;
    };
    let m = Manifest::parse(HOSTILE).unwrap();
    let kv = Arc::new(MemKv::default());
    let p = ServerPlugin::load(
        &m,
        &wasm,
        Grants::new(m.permissions.clone()),
        Some(kv.clone()),
    )
    .unwrap();
    // Unknown hooks are dropped.
    assert_eq!(p.hooks().count(), 3);

    let t = std::time::Instant::now();
    let spin = p.validate_upload(upload(b"x"));
    assert!(matches!(spin, Err(Error::Fault(_))), "{:?}", spin.err());
    assert!(t.elapsed().as_secs() < 10);

    assert!(matches!(
        p.review_submission(&Submission {
            id: "s".into(),
            name: "n".into(),
            submitter: "u".into(),
            files: 0,
            records: 0,
            size: 0,
        }),
        Err(Error::Fault(_))
    ));
    // Oversized keys and values were refused before reaching the store.
    let keys = kv.keys().unwrap();
    assert!(keys.is_empty(), "{keys:?}");

    let terms = p
        .index_terms(&IndexItem {
            hash: String::new(),
            format: String::new(),
            text: String::new(),
        })
        .unwrap()
        .value;
    assert_eq!(terms.len(), 1000);
    assert!(terms.iter().all(|t| !t.is_empty() && t.len() <= 100));
}
