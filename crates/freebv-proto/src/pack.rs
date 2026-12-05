//! `.fbvpack` files: a device, or just some notes and readings, in one
//! file to share without a server.
//!
//! A pack is a tar archive compressed with zstd (`tar --zstd -tf x.fbvpack`
//! lists it). Entries, in this order:
//!
//! 1. `manifest.json`: a [`Manifest`].
//! 2. `records/<blob>.json`: the [`BoardRecords`] of each boardview listed
//!    in [`Manifest::boards`].
//! 3. `files/<blob>`: the bytes of each file listed in [`Manifest::files`].
//!
//! Reading assumes the pack is hostile: only those exact entry names are
//! accepted, nothing in the archive is ever used as a path, every size is
//! capped (so a small pack cannot unpack to fill the disk), and every file
//! is checked against its BLAKE3 hash before the caller may keep it.

use std::collections::HashSet;
use std::fmt;
use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

use crate::{BlobHasher, BlobId, BoardRecords, Device, FileKind};

/// The `format` value of every manifest.
pub const FORMAT: &str = "fbvpack";
/// The newest pack version this code writes and reads.
pub const VERSION: u32 = 1;
/// The file extension, without the dot.
pub const EXTENSION: &str = "fbvpack";

/// A file in a pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFile {
    pub blob: BlobId,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub kind: FileKind,
}

/// What a pack holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub created_ms: u64,
    /// The program that wrote it (`FreeBV 0.1.0`).
    #[serde(default)]
    pub app: String,
    /// The device, when the pack holds a whole device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Device>,
    #[serde(default)]
    pub files: Vec<PackFile>,
    /// Boardviews whose notes and readings are included.
    #[serde(default)]
    pub boards: Vec<BlobId>,
}

impl Manifest {
    pub fn new(app: &str) -> Manifest {
        Manifest {
            format: FORMAT.into(),
            version: VERSION,
            created_ms: crate::now_ms(),
            app: app.into(),
            device: None,
            files: Vec::new(),
            boards: Vec::new(),
        }
    }
}

/// Caps applied while reading a pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub manifest_bytes: u64,
    pub records_bytes: u64,
    pub file_bytes: u64,
    /// All unpacked bytes together.
    pub total_bytes: u64,
    pub files: usize,
    pub boards: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            manifest_bytes: 4 << 20,
            records_bytes: 64 << 20,
            file_bytes: 2 << 30,
            total_bytes: 8 << 30,
            files: 10_000,
            boards: 1_000,
        }
    }
}

/// Why a pack could not be read or written.
#[derive(Debug)]
pub enum PackError {
    Io(io::Error),
    /// The pack is damaged, crafted, or from a newer FreeBV.
    Invalid(String),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::Io(e) => write!(f, "{e}"),
            PackError::Invalid(s) => write!(f, "not a usable FreeBV pack: {s}"),
        }
    }
}

impl std::error::Error for PackError {}

impl From<io::Error> for PackError {
    fn from(e: io::Error) -> PackError {
        // Errors raised by our own checks inside readers come back as
        // io::Error with an inner PackError message.
        if e.kind() == io::ErrorKind::InvalidData {
            if let Some(inner) = e.get_ref().filter(|i| i.is::<Invalid>()) {
                return PackError::Invalid(inner.to_string());
            }
        }
        PackError::Io(e)
    }
}

fn invalid(msg: impl Into<String>) -> PackError {
    PackError::Invalid(msg.into())
}

/// Marker error carried inside io::Error.
#[derive(Debug)]
struct Invalid(String);

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Invalid {}

fn io_invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Invalid(msg.into()))
}

/// Writes a pack: [`PackWriter::new`], then [`PackWriter::add_records`]
/// for every board in the manifest, then [`PackWriter::add_file`] for
/// every file, then [`PackWriter::finish`].
pub struct PackWriter<W: Write> {
    tar: tar::Builder<zstd::Encoder<'static, W>>,
    manifest: Manifest,
    records: HashSet<BlobId>,
    files: HashSet<BlobId>,
}

impl<W: Write> PackWriter<W> {
    /// Starts a pack. `level` is the zstd level (3 is quick; 19 is small
    /// and slow).
    pub fn new(w: W, manifest: &Manifest, level: i32) -> Result<PackWriter<W>, PackError> {
        let mut enc = zstd::Encoder::new(w, level)?;
        enc.include_checksum(true)?;
        let mut tar = tar::Builder::new(enc);
        tar.mode(tar::HeaderMode::Deterministic);
        let json = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
        append(&mut tar, "manifest.json", json.len() as u64, &json[..])?;
        Ok(PackWriter {
            tar,
            manifest: manifest.clone(),
            records: HashSet::new(),
            files: HashSet::new(),
        })
    }

    /// Adds the records of a board listed in the manifest.
    pub fn add_records(&mut self, board: BlobId, records: &BoardRecords) -> Result<(), PackError> {
        if !self.manifest.boards.contains(&board) || !self.records.insert(board) {
            return Err(invalid(format!(
                "records for {board} not in the manifest, or added twice"
            )));
        }
        let mut r = records.clone();
        r.board = Some(board);
        let json = serde_json::to_vec(&r).map_err(io::Error::other)?;
        append(
            &mut self.tar,
            &format!("records/{board}.json"),
            json.len() as u64,
            &json[..],
        )
    }

    /// Adds a file listed in the manifest. `data` must yield exactly the
    /// listed size and hash, or the pack is abandoned with an error.
    pub fn add_file(&mut self, blob: BlobId, data: impl Read) -> Result<(), PackError> {
        let Some(f) = self.manifest.files.iter().find(|f| f.blob == blob) else {
            return Err(invalid(format!("file {blob} is not in the manifest")));
        };
        if !self.files.insert(blob) {
            return Err(invalid(format!("file {blob} added twice")));
        }
        let reader = Verify::new(data, f.size, blob);
        append(&mut self.tar, &format!("files/{blob}"), f.size, reader)
    }

    /// Checks everything listed was added and finishes the stream.
    pub fn finish(self) -> Result<W, PackError> {
        if let Some(b) = self
            .manifest
            .boards
            .iter()
            .find(|b| !self.records.contains(b))
        {
            return Err(invalid(format!("records for {b} were not added")));
        }
        if let Some(f) = self
            .manifest
            .files
            .iter()
            .find(|f| !self.files.contains(&f.blob))
        {
            return Err(invalid(format!("file {} was not added", f.name)));
        }
        let enc = self.tar.into_inner()?;
        Ok(enc.finish()?)
    }
}

fn append<W: Write>(
    tar: &mut tar::Builder<W>,
    path: &str,
    size: u64,
    data: impl Read,
) -> Result<(), PackError> {
    let mut h = tar::Header::new_ustar();
    h.set_size(size);
    h.set_mode(0o644);
    h.set_entry_type(tar::EntryType::Regular);
    h.set_mtime(0);
    tar.append_data(&mut h, path, data)?;
    Ok(())
}

/// Receives what a pack holds, as it is read.
pub trait PackSink {
    /// Called once, first. Return an error to stop reading.
    fn manifest(&mut self, _m: &Manifest) -> io::Result<()> {
        Ok(())
    }

    /// The notes and readings of one board (`records.board` is set).
    fn records(&mut self, records: BoardRecords) -> io::Result<()>;

    /// One file. Read `data` to the end: the last read fails if the bytes
    /// do not match the hash or size, and the file must then be thrown
    /// away. Returning without reading to the end fails the pack.
    fn file(&mut self, file: &PackFile, data: &mut dyn Read) -> io::Result<()>;
}

/// Reads a pack, handing its parts to `sink`. Returns the manifest.
pub fn read_pack<R: Read>(
    r: R,
    limits: &Limits,
    sink: &mut dyn PackSink,
) -> Result<Manifest, PackError> {
    let mut dec = zstd::Decoder::new(r)?;
    // At most a 128 MiB window: zstd's default cap, written down so a
    // crafted frame cannot ask for more memory.
    dec.window_log_max(27)?;
    let total = Capped {
        inner: dec,
        left: limits.total_bytes,
    };
    let mut ar = tar::Archive::new(total);
    let mut entries = ar.entries()?;

    let mut first = entries.next().ok_or_else(|| invalid("empty archive"))??;
    if name_of(&first)? != "manifest.json" {
        return Err(invalid("manifest.json is not the first entry"));
    }
    let json = read_small(&mut first, limits.manifest_bytes, "manifest.json")?;
    drop(first);
    let manifest: Manifest =
        serde_json::from_slice(&json).map_err(|e| invalid(format!("manifest.json: {e}")))?;
    if manifest.format != FORMAT {
        return Err(invalid("manifest format is not fbvpack"));
    }
    if manifest.version == 0 || manifest.version > VERSION {
        return Err(invalid(format!(
            "pack version {} (this FreeBV reads up to {VERSION}; update FreeBV)",
            manifest.version
        )));
    }
    if manifest.files.len() > limits.files || manifest.boards.len() > limits.boards {
        return Err(invalid("too many files or boards"));
    }
    let mut listed = HashSet::new();
    for f in &manifest.files {
        if f.size > limits.file_bytes {
            return Err(invalid(format!("{} is larger than the limit", f.name)));
        }
        if !listed.insert(f.blob) {
            return Err(invalid("a file is listed twice"));
        }
    }
    if manifest.boards.iter().collect::<HashSet<_>>().len() != manifest.boards.len() {
        return Err(invalid("a board is listed twice"));
    }
    sink.manifest(&manifest)?;

    let mut seen_records = HashSet::new();
    let mut seen_files = HashSet::new();
    for entry in entries {
        let mut entry = entry?;
        let name = name_of(&entry)?;
        if let Some(b) = name
            .strip_prefix("records/")
            .and_then(|n| n.strip_suffix(".json"))
        {
            let blob: BlobId = b
                .parse()
                .map_err(|_| invalid(format!("bad entry {name}")))?;
            if !manifest.boards.contains(&blob) || !seen_records.insert(blob) {
                return Err(invalid(format!("unexpected entry {name}")));
            }
            let json = read_small(&mut entry, limits.records_bytes, &name)?;
            let mut rec: BoardRecords =
                serde_json::from_slice(&json).map_err(|e| invalid(format!("{name}: {e}")))?;
            if rec.board.is_some_and(|b| b != blob) {
                return Err(invalid(format!("{name} is for another board")));
            }
            rec.board = Some(blob);
            sink.records(rec)?;
        } else if let Some(b) = name.strip_prefix("files/") {
            let blob: BlobId = b
                .parse()
                .map_err(|_| invalid(format!("bad entry {name}")))?;
            let Some(f) = manifest.files.iter().find(|f| f.blob == blob) else {
                return Err(invalid(format!("unexpected entry {name}")));
            };
            if !seen_files.insert(blob) || entry.size() != f.size {
                return Err(invalid(format!("{name} is repeated or has the wrong size")));
            }
            let mut v = Verify::new(&mut entry, f.size, blob);
            sink.file(f, &mut v)?;
            if !v.done {
                return Err(invalid(format!("{name} was not read to the end")));
            }
        } else {
            return Err(invalid(format!("unexpected entry {name}")));
        }
    }
    if seen_records.len() != manifest.boards.len() || seen_files.len() != manifest.files.len() {
        return Err(invalid("the pack is cut short (listed parts are missing)"));
    }
    Ok(manifest)
}

/// The entry's name, after checking it is a plain file.
fn name_of<R: Read>(e: &tar::Entry<'_, R>) -> Result<String, PackError> {
    if !matches!(
        e.header().entry_type(),
        tar::EntryType::Regular | tar::EntryType::Continuous
    ) {
        return Err(invalid("an entry is not a plain file (link or folder)"));
    }
    let raw = e.path_bytes();
    let name = std::str::from_utf8(&raw).map_err(|_| invalid("an entry name is not UTF-8"))?;
    if name.len() > 100 {
        return Err(invalid("an entry name is too long"));
    }
    Ok(name.to_string())
}

fn read_small(r: &mut impl Read, max: u64, what: &str) -> Result<Vec<u8>, PackError> {
    let mut buf = Vec::new();
    r.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(invalid(format!("{what} is too large")));
    }
    Ok(buf)
}

/// Fails reads once more than `left` bytes came through.
struct Capped<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n as u64 > self.left {
            return Err(io_invalid("the pack unpacks to more than the size limit"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// Passes bytes through, checking size and hash; the read that reaches
/// the end fails on a mismatch.
struct Verify<R> {
    inner: R,
    left: u64,
    hasher: BlobHasher,
    want: BlobId,
    done: bool,
}

impl<R: Read> Verify<R> {
    fn new(inner: R, size: u64, want: BlobId) -> Verify<R> {
        Verify {
            inner,
            left: size,
            hasher: BlobHasher::new(),
            want,
            done: false,
        }
    }
}

impl<R: Read> Read for Verify<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        let cap = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = if cap == 0 {
            0
        } else {
            self.inner.read(&mut buf[..cap])?
        };
        if n == 0 {
            if self.left != 0 {
                return Err(io_invalid("a file is shorter than listed"));
            }
            // At the listed size: make sure nothing more follows.
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? != 0 {
                return Err(io_invalid("a file is longer than listed"));
            }
            if self.hasher.finish() != self.want {
                return Err(io_invalid("a file does not match its hash"));
            }
            self.done = true;
            return Ok(0);
        }
        self.left -= n as u64;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Note, Target};

    #[derive(Default)]
    struct Collect {
        records: Vec<BoardRecords>,
        files: Vec<(PackFile, Vec<u8>)>,
    }

    impl PackSink for Collect {
        fn records(&mut self, r: BoardRecords) -> io::Result<()> {
            self.records.push(r);
            Ok(())
        }
        fn file(&mut self, f: &PackFile, data: &mut dyn Read) -> io::Result<()> {
            let mut v = Vec::new();
            data.read_to_end(&mut v)?;
            self.files.push((f.clone(), v));
            Ok(())
        }
    }

    fn sample() -> (Manifest, BoardRecords, Vec<u8>) {
        let board = b"BRD board bytes".to_vec();
        let id = BlobId::of(&board);
        let mut m = Manifest::new("test");
        m.files.push(PackFile {
            blob: id,
            name: "x.brd".into(),
            size: board.len() as u64,
            kind: FileKind::Boardview,
        });
        m.boards.push(id);
        let mut rec = BoardRecords::default();
        rec.notes.push(Note::new(Target::part("U1"), "hello #tag"));
        (m, rec, board)
    }

    fn write(m: &Manifest, rec: &BoardRecords, board: &[u8]) -> Vec<u8> {
        let mut w = PackWriter::new(Vec::new(), m, 3).unwrap();
        w.add_records(m.boards[0], rec).unwrap();
        w.add_file(m.files[0].blob, board).unwrap();
        w.finish().unwrap()
    }

    #[test]
    fn round_trip() {
        let (m, rec, board) = sample();
        let bytes = write(&m, &rec, &board);
        let mut c = Collect::default();
        let back = read_pack(&bytes[..], &Limits::default(), &mut c).unwrap();
        assert_eq!(back, m);
        assert_eq!(c.records.len(), 1);
        assert_eq!(c.records[0].notes, rec.notes);
        assert_eq!(c.files[0].1, board);
    }

    #[test]
    fn writer_refuses_wrong_bytes() {
        let (m, rec, _) = sample();
        let mut w = PackWriter::new(Vec::new(), &m, 3).unwrap();
        w.add_records(m.boards[0], &rec).unwrap();
        // Same length, different content.
        assert!(w
            .add_file(m.files[0].blob, &b"BRD board bytez"[..])
            .is_err());
        let w = PackWriter::new(Vec::new(), &m, 3).unwrap();
        assert!(w.finish().is_err(), "missing parts");
    }

    /// Builds a pack by hand, bypassing the writer's checks.
    fn raw(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let enc = zstd::Encoder::new(Vec::new(), 1).unwrap();
        let mut tar = tar::Builder::new(enc);
        for (name, ty, data) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_entry_type(*ty);
            h.set_mode(0o644);
            if *ty == tar::EntryType::Symlink {
                h.set_link_name("/etc/passwd").unwrap();
            }
            // Set the raw name: the builder refuses `..`, a reader must not
            // rely on every writer doing so.
            let n = name.as_bytes();
            h.as_old_mut().name[..n.len()].copy_from_slice(n);
            h.set_cksum();
            tar.append(&h, *data).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn read_err(bytes: &[u8], limits: &Limits) -> String {
        let mut c = Collect::default();
        match read_pack(bytes, limits, &mut c) {
            Ok(_) => panic!("accepted a bad pack"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn hostile_packs() {
        let (m, rec, board) = sample();
        let mj = serde_json::to_vec(&m).unwrap();
        let rj = serde_json::to_vec(&rec).unwrap();
        let id = m.files[0].blob;
        let reg = tar::EntryType::Regular;
        let fname = format!("files/{id}");
        let rname = format!("records/{id}.json");
        let l = Limits::default();

        // Not zstd at all.
        assert!(read_pack(&b"PK\x03\x04"[..], &l, &mut Collect::default()).is_err());
        // Manifest not first.
        let e = read_err(
            &raw(&[(&fname, reg, &board), ("manifest.json", reg, &mj)]),
            &l,
        );
        assert!(e.contains("first"), "{e}");
        // Path tricks and unknown entries.
        for bad in ["../evil", "files/../../x", "notes.txt", "files/ABC"] {
            let e = read_err(&raw(&[("manifest.json", reg, &mj), (bad, reg, b"x")]), &l);
            assert!(e.contains("entry"), "{bad}: {e}");
        }
        // A link.
        let e = read_err(
            &raw(&[
                ("manifest.json", reg, &mj),
                (&fname, tar::EntryType::Symlink, b""),
            ]),
            &l,
        );
        assert!(e.contains("plain file"), "{e}");
        // Wrong bytes with the right size: the sink sees a failed read.
        let e = read_err(
            &raw(&[
                ("manifest.json", reg, &mj),
                (&rname, reg, &rj),
                (&fname, reg, b"BRD board bytez"),
            ]),
            &l,
        );
        assert!(e.contains("hash"), "{e}");
        // A listed part missing.
        let e = read_err(&raw(&[("manifest.json", reg, &mj), (&rname, reg, &rj)]), &l);
        assert!(e.contains("missing"), "{e}");
        // Repeated entry.
        let e = read_err(
            &raw(&[
                ("manifest.json", reg, &mj),
                (&rname, reg, &rj),
                (&rname, reg, &rj),
            ]),
            &l,
        );
        assert!(e.contains("unexpected"), "{e}");
        // Newer version.
        let mut m2 = m.clone();
        m2.version = 99;
        let e = read_err(
            &raw(&[("manifest.json", reg, &serde_json::to_vec(&m2).unwrap())]),
            &l,
        );
        assert!(e.contains("update FreeBV"), "{e}");
    }

    #[test]
    fn size_caps() {
        // A highly compressible 64 MiB file packs to a few KB; a low total
        // cap must stop it while unpacking.
        let big = vec![0u8; 64 << 20];
        let id = BlobId::of(&big);
        let mut m = Manifest::new("t");
        m.files.push(PackFile {
            blob: id,
            name: "zeros".into(),
            size: big.len() as u64,
            kind: FileKind::Other,
        });
        let mut w = PackWriter::new(Vec::new(), &m, 3).unwrap();
        w.add_file(id, &big[..]).unwrap();
        let bytes = w.finish().unwrap();
        assert!(bytes.len() < 1 << 20);
        let l = Limits {
            total_bytes: 1 << 20,
            ..Limits::default()
        };
        let e = read_err(&bytes, &l);
        assert!(e.contains("size limit"), "{e}");
        let l = Limits {
            file_bytes: 1 << 20,
            ..Limits::default()
        };
        let e = read_err(&bytes, &l);
        assert!(e.contains("larger"), "{e}");
    }
}
