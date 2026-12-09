//! Exporting and importing `.fbvpack` files.

use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;

use freebv_proto::pack::{self, Limits, Manifest, PackError, PackFile, PackSink, PackWriter};
use freebv_proto::{BlobId, BoardRecords, Device, DeviceFile};

use crate::{write_atomic, BoardState, Store};

/// What goes into an exported pack.
#[derive(Debug, Clone, Default)]
pub struct Export {
    pub device: Option<Device>,
    /// Files and where they are now.
    pub files: Vec<(DeviceFile, PathBuf)>,
    /// Notes and readings, by board file.
    pub boards: Vec<(BlobId, BoardRecords)>,
}

/// What an import brought in.
#[derive(Debug, Clone, Default)]
pub struct Imported {
    pub manifest: Option<Manifest>,
    /// The device as saved after merging.
    pub device: Option<Device>,
    /// Files and where they are now.
    pub files: Vec<(PackFile, PathBuf)>,
    /// Records added or changed.
    pub changed: usize,
}

impl Imported {
    /// The first boardview in the pack, to open after importing.
    pub fn first_board(&self) -> Option<&PathBuf> {
        self.files
            .iter()
            .find(|(f, _)| f.kind == freebv_proto::FileKind::Boardview)
            .map(|(_, p)| p)
    }
}

/// Writes a pack to `w`. `level` is the zstd level.
pub fn export(spec: &Export, app: &str, level: i32, w: impl Write) -> Result<(), PackError> {
    let mut m = Manifest::new(app);
    m.device = spec.device.clone();
    for (f, _) in &spec.files {
        if !m.files.iter().any(|x| x.blob == f.blob) {
            m.files.push(PackFile {
                blob: f.blob,
                name: f.name.clone(),
                size: f.size,
                kind: f.kind,
            });
        }
    }
    for (b, _) in &spec.boards {
        if !m.boards.contains(b) {
            m.boards.push(*b);
        }
    }
    let mut pw = PackWriter::new(w, &m, level)?;
    let mut done = std::collections::HashSet::new();
    for (b, r) in &spec.boards {
        if done.insert(*b) {
            pw.add_records(*b, &r.without_tombstones())?;
        }
    }
    let mut done = std::collections::HashSet::new();
    for (f, path) in &spec.files {
        if done.insert(f.blob) {
            let file = fs::File::open(path)?;
            pw.add_file(f.blob, io::BufReader::new(file))?;
        }
    }
    pw.finish()?;
    Ok(())
}

/// Reads a pack into the store: files into the blob cache (each checked
/// against its hash first), notes and readings merged into each board's
/// state, the device merged with any saved copy.
pub fn import(store: &Store, r: impl Read, limits: &Limits) -> Result<Imported, PackError> {
    struct Sink<'a> {
        store: &'a Store,
        out: Imported,
        names: Vec<(BlobId, String)>,
        /// Merged only once the whole pack has checked out, so a pack that
        /// fails part way leaves the saved notes and readings untouched.
        records: Vec<BoardRecords>,
    }
    impl PackSink for Sink<'_> {
        fn manifest(&mut self, m: &Manifest) -> io::Result<()> {
            self.names = m.files.iter().map(|f| (f.blob, f.name.clone())).collect();
            Ok(())
        }

        fn records(&mut self, rec: BoardRecords) -> io::Result<()> {
            self.records.push(rec);
            Ok(())
        }

        fn file(&mut self, f: &PackFile, data: &mut dyn Read) -> io::Result<()> {
            let df = DeviceFile {
                blob: f.blob,
                name: f.name.clone(),
                size: f.size,
                kind: f.kind,
                licence: Default::default(),
                label: String::new(),
            };
            // `locate` goes by size only; a file edited in place since it
            // was indexed would stand in for the pack's copy.
            let same = |p: &PathBuf| {
                fs::File::open(p)
                    .and_then(|r| BlobId::of_reader(io::BufReader::new(r)))
                    .is_ok_and(|b| b == f.blob)
            };
            if let Some(p) = self.store.locate(&df).filter(same) {
                // Already here: still read it through to check the pack.
                io::copy(data, &mut io::sink())?;
                self.out.files.push((f.clone(), p));
                return Ok(());
            }
            let dest = self.store.blob_path(&f.blob, &f.name);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut tmp = dest.clone().into_os_string();
            tmp.push(".part");
            let tmp = PathBuf::from(tmp);
            let res = (|| {
                let mut out = io::BufWriter::new(fs::File::create(&tmp)?);
                io::copy(data, &mut out)?;
                out.into_inner().map_err(|e| e.into_error())?.sync_all()
            })();
            if let Err(e) = res {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
            fs::rename(&tmp, &dest)?;
            self.out.files.push((f.clone(), dest));
            Ok(())
        }
    }

    let mut sink = Sink {
        store,
        out: Imported::default(),
        names: Vec::new(),
        records: Vec::new(),
    };
    let manifest = pack::read_pack(r, limits, &mut sink)?;
    let mut out = sink.out;
    for rec in sink.records {
        out.changed += merge_records(store, &sink.names, rec)?;
    }
    if let Some(d) = &manifest.device {
        out.device = Some(store.merge_device(d.clone())?);
        store.link_boards(d)?;
    }
    out.manifest = Some(manifest);
    Ok(out)
}

/// Merges one board's notes and readings from a pack into its saved
/// state. Returns how many records were added or changed.
fn merge_records(
    store: &Store,
    names: &[(BlobId, String)],
    rec: BoardRecords,
) -> io::Result<usize> {
    let Some(board) = rec.board else {
        return Ok(0);
    };
    let name = names
        .iter()
        .find(|(b, _)| *b == board)
        .map(|(_, n)| freebv_proto::safe_file_name(n));
    let path = store.state_path_for(&board);
    let mut st: BoardState = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    st.records.board = Some(board);
    let changed = st.records.merge(rec);
    if st.file_name.is_empty() {
        st.file_name = name.unwrap_or_default();
    }
    st.version = crate::FORMAT_VERSION;
    let json = serde_json::to_vec_pretty(&st).map_err(io::Error::other)?;
    write_atomic(&path, &json)?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_proto::{FileKind, Quantity, SetKind, Source, Target};

    #[test]
    fn export_then_import_elsewhere() {
        let root = std::env::temp_dir().join(format!("freebv-pack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let a = Store::at(root.join("a"));
        let board = root.join("logic.brd");
        fs::write(&board, b"BRD board").unwrap();
        let pdf = root.join("sch.pdf");
        fs::write(&pdf, b"%PDF schematic").unwrap();

        let mut st = a.load(&board);
        st.add_note(Target::part("U1"), "reflowed #reflowed");
        st.add_set("Known-good", SetKind::Reference);
        st.measure(Target::net("VBUS"), Quantity::Diode, 0.45, Source::Manual);
        let mut dev = Device::new("Gadget");
        let fb = a.describe_file(&board, FileKind::Boardview).unwrap();
        let fp = a.describe_file(&pdf, FileKind::Schematic).unwrap();
        dev.add_file(fb.clone());
        dev.add_file(fp.clone());
        st.device = Some(dev.id);
        a.save(&board, &st).unwrap();
        a.save_device(&dev).unwrap();

        let spec = Export {
            device: Some(dev.clone()),
            files: vec![(fb.clone(), board.clone()), (fp.clone(), pdf.clone())],
            boards: vec![(fb.blob, st.records.clone())],
        };
        let mut bytes = Vec::new();
        export(&spec, "test", 3, &mut bytes).unwrap();

        // Another computer.
        let b = Store::at(root.join("b"));
        let got = import(&b, &bytes[..], &Limits::default()).unwrap();
        assert_eq!(got.changed, 3);
        assert_eq!(got.device.as_ref().unwrap().name, "Gadget");
        let opened = got.first_board().unwrap().clone();
        assert_eq!(fs::read(&opened).unwrap(), b"BRD board");
        assert!(opened.to_string_lossy().ends_with(".brd"));
        let st2 = b.load(&opened);
        assert_eq!(st2.device, Some(dev.id));
        assert_eq!(st2.live_notes().next().unwrap().text, "reflowed #reflowed");
        assert_eq!(st2.records.live_readings().count(), 1);
        assert_eq!(b.locate(&fp).unwrap(), b.blob_path(&fp.blob, "sch.pdf"));

        // Importing again changes nothing and keeps the cached files.
        let again = import(&b, &bytes[..], &Limits::default()).unwrap();
        assert_eq!(again.changed, 0);
        assert!(fs::read_dir(b.blobs_dir().join(&fb.blob.to_string()[..2]))
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".part")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_import_keeps_saved_records() {
        let root = std::env::temp_dir().join(format!("freebv-pack-cut-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let a = Store::at(root.join("a"));
        let board = root.join("logic.brd");
        // Incompressible, so the cut lands inside the file's data, after
        // the records entry has been read.
        let data: Vec<u8> = (0..200_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        fs::write(&board, &data).unwrap();
        let mut st = a.load(&board);
        st.add_note(Target::part("U1"), "reflowed");
        a.save(&board, &st).unwrap();
        let fb = a.describe_file(&board, FileKind::Boardview).unwrap();
        let spec = Export {
            files: vec![(fb.clone(), board.clone())],
            boards: vec![(fb.blob, st.records.clone())],
            ..Default::default()
        };
        let mut bytes = Vec::new();
        export(&spec, "test", 3, &mut bytes).unwrap();

        let b = Store::at(root.join("b"));
        let cut = &bytes[..bytes.len() * 3 / 4];
        assert!(import(&b, cut, &Limits::default()).is_err());
        // Nothing from the broken pack was merged.
        assert!(!b.state_path_for(&fb.blob).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
