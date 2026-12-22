use super::*;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("freebv-store-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn texts(st: &BoardState) -> Vec<String> {
    st.live_notes().map(|n| n.text.clone()).collect()
}

#[test]
fn round_trip_and_follow_a_copied_board() {
    let root = temp("rt");
    let store = Store::at(root.join("data"));
    let a = root.join("a/logic.brd");
    fs::create_dir_all(a.parent().unwrap()).unwrap();
    fs::write(&a, b"board bytes").unwrap();

    let mut st = store.load(&a);
    assert_eq!(st.file_name, "logic.brd");
    assert_eq!(st.records.board, Some(BlobId::of(b"board bytes")));
    st.add_note(Target::part("U7"), "  replaced, was shorted  ")
        .unwrap();
    st.add_note(Target::pin("U7", "A1"), "0.42 V diode")
        .unwrap();
    assert!(st.add_note(Target::net("PP3V3"), "   ").is_none());
    st.view = Some(ViewState {
        rotation: 1,
        mirror: false,
        bottom: true,
        butterfly: false,
    });
    store.save(&a, &st).unwrap();
    assert!(store.state_path_for(&BlobId::of(b"board bytes")).exists());

    // A copy elsewhere, under another name: same bytes, same state.
    let b = root.join("b/renamed.brd");
    fs::create_dir_all(b.parent().unwrap()).unwrap();
    fs::copy(&a, &b).unwrap();
    let back = store.load(&b);
    assert_eq!(texts(&back), ["replaced, was shorted", "0.42 V diode"]);
    assert_eq!(back.view, st.view);
    assert_eq!(back.last_path.as_deref(), Some(a.as_path()));

    // A different board with the same generic name and another size:
    // separate state.
    let c = root.join("c/logic.brd");
    fs::create_dir_all(c.parent().unwrap()).unwrap();
    fs::write(&c, b"other board, other size").unwrap();
    assert_eq!(store.load(&c).live_notes().count(), 0);

    // Same name and size, changed bytes: the alias keeps the notes.
    let d = root.join("d/logic.brd");
    fs::create_dir_all(d.parent().unwrap()).unwrap();
    fs::write(&d, b"board bytez").unwrap();
    let moved = store.load(&d);
    assert_eq!(moved.live_notes().count(), 2);
    assert_eq!(moved.records.board, Some(BlobId::of(b"board bytez")));

    // Editing to blank deletes (a tombstone stays); with no view and no
    // records left at all the file goes.
    let mut st = back;
    let first = st.live_notes().next().unwrap().id;
    st.edit_note(first, "");
    assert_eq!(st.live_notes().count(), 1);
    assert_eq!(st.records.notes.len(), 2);
    let mut empty = BoardState::default();
    empty.records.board = st.records.board;
    store.save(&b, &empty).unwrap();
    assert!(!store.state_path(&b).exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn migrates_format_1() {
    let root = temp("v1");
    let store = Store::at(root.join("data"));
    let board = root.join("logic.brd");
    fs::write(&board, b"v1 board").unwrap();
    let legacy = store.legacy_path(&board);
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(
        &legacy,
        r#"{"version":1,"file_name":"logic.brd","view":{"rotation":2,"mirror":true,"bottom":false,"butterfly":false},
        "schematic":"/x/s.pdf",
        "notes":[{"target":{"kind":"part","part":"U7"},"text":"was hot","created":1700000000,"updated":1700000100}],
        "measurements":[
          {"target":{"kind":"net","net":"VBUS"},"quantity":"diode","value":0.45,"taken":1700000200,"source":"meter"},
          {"target":{"kind":"net","net":"PP3V3"},"quantity":"resistance","value":"OL","taken":1700000300,"source":"manual"}]}"#,
    )
    .unwrap();
    let st = store.load(&board);
    assert_eq!(st.view.unwrap().rotation, 2);
    assert_eq!(st.schematic.as_deref(), Some(Path::new("/x/s.pdf")));
    let n = st.live_notes().next().unwrap();
    assert_eq!(n.text, "was hot");
    assert_eq!(n.meta.created_ms, 1_700_000_000_000);
    assert_eq!(n.meta.updated_ms, 1_700_000_100_000);
    assert_eq!(n.id.timestamp_ms(), 1_700_000_000_000);
    let set = st.active().unwrap();
    assert_eq!(set.name, DEFAULT_SET_NAME);
    let vbus = st.latest(&Target::net("VBUS"));
    assert_eq!(vbus[0].value, 0.45);
    assert_eq!(vbus[0].source, Source::Meter);
    assert!(st.latest(&Target::net("PP3V3"))[0].value.is_infinite());
    // The old file is kept as a backup and the new one is format 2.
    assert!(!legacy.exists());
    assert!(legacy.with_extension("v1.json.bak").exists());
    store.save(&board, &st).unwrap();
    let again = store.load(&board);
    assert_eq!(again.version, FORMAT_VERSION);
    assert_eq!(
        again.records,
        st.records.clone().tap_board(BlobId::of(b"v1 board"))
    );
    let _ = fs::remove_dir_all(&root);
}

trait TapBoard {
    fn tap_board(self, b: BlobId) -> Self;
}

impl TapBoard for BoardRecords {
    fn tap_board(mut self, b: BlobId) -> Self {
        self.board = Some(b);
        self
    }
}

#[test]
fn notes_by_target() {
    let mut st = BoardState::default();
    st.add_note(Target::part("R1"), "one");
    st.add_note(Target::net("VBUS"), "two");
    st.add_note(Target::part("R1"), "three #reflowed");
    let r1 = Target::part("R1");
    let t: Vec<&str> = st.notes_on(&r1).map(|n| n.text.as_str()).collect();
    assert_eq!(t, ["one", "three #reflowed"]);
    assert!(st.has_notes(&Target::net("VBUS")));
    assert!(!st.has_notes(&Target::pin("R1", "1")));
    assert!(st.notes_on(&r1).nth(1).unwrap().has_tag("reflowed"));
}

#[test]
fn json_is_readable() {
    let mut st = BoardState::default();
    st.add_note(Target::pin("U1", "3"), "x");
    let json = serde_json::to_string(&st).unwrap();
    assert!(
        json.contains(r#""kind":"pin","part":"U1","pin":"3""#),
        "{json}"
    );
    assert!(
        json.contains(r#""notes":["#),
        "records are flattened: {json}"
    );
    // Unknown and missing fields are fine (older and newer versions).
    let old: BoardState = serde_json::from_str(r#"{"version":2,"notes":[],"future":1}"#).unwrap();
    assert_eq!(old.live_notes().count(), 0);
}

#[test]
fn sets_and_measurements() {
    let mut st = BoardState::default();
    let vbus = Target::net("VBUS");
    st.measure(vbus.clone(), Quantity::Diode, 0.45, Source::Manual);
    let first_set = st.active_set.unwrap();
    assert_eq!(st.active().unwrap().name, DEFAULT_SET_NAME);
    st.entry.state = Some(PowerState::Standby);
    st.measure(vbus.clone(), Quantity::Voltage, 19.8, Source::Meter);
    st.entry.state = None;
    st.measure(vbus.clone(), Quantity::Diode, 0.452, Source::Meter);
    let latest = st.latest(&vbus);
    assert_eq!(latest.len(), 2);
    assert_eq!(latest[0].value, 0.452);
    assert_eq!(latest[1].state, Some(PowerState::Standby));

    // A reference set: readings compare when target, quantity and state
    // match.
    let good = st.add_set("Known-good", SetKind::Reference);
    assert_eq!(st.reference_set, Some(good));
    st.measure(vbus.clone(), Quantity::Diode, 0.41, Source::Manual);
    st.active_set = Some(first_set);
    let mine = st.latest(&vbus)[0].clone();
    assert_eq!(st.reference_for(&mine).unwrap().value, 0.41);
    let volt = st.latest(&vbus)[1].clone();
    assert!(st.reference_for(&volt).is_none());

    st.clear_measurement(&vbus, Quantity::Diode);
    assert_eq!(st.latest(&vbus).len(), 1);
    st.delete_set(good);
    assert!(st.reference().is_none());
    assert!(st.reference_for(&mine).is_none());
}

#[test]
fn corrupt_file_gives_default() {
    let root = temp("bad");
    let store = Store::at(&root);
    let board = root.join("x.bvr");
    fs::write(&board, b"x").unwrap();
    let p = store.state_path(&board);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, b"{ not json").unwrap();
    assert_eq!(store.load(&board).live_notes().count(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn private_files_are_never_readable_by_others() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("freebv-private-{}", std::process::id()));
    let p = dir.join("servers.json");
    // Left behind by a crash, open to everyone.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("servers.json.tmp"), b"old").unwrap();
    crate::write_private(&p, b"secret").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"secret");
    let mode = std::fs::metadata(&p).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    std::fs::remove_dir_all(&dir).ok();
}
