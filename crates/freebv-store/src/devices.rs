//! Local devices (a product with several boardviews and PDFs), the blob
//! cache for files that came from packs, and where each known file lives
//! on this computer.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use freebv_proto::{BlobId, Device, DeviceFile, FileKind, Id, Licence, Record};
use serde::{Deserialize, Serialize};

use crate::{write_atomic, Store};

/// Where known files are on this computer, by hash.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileIndex {
    pub files: BTreeMap<BlobId, PathBuf>,
}

impl Store {
    pub fn devices_dir(&self) -> PathBuf {
        self.dir.join("devices")
    }

    /// The folder of files unpacked from packs.
    pub fn blobs_dir(&self) -> PathBuf {
        self.dir.join("blobs")
    }

    fn device_path(&self, id: Id) -> PathBuf {
        self.devices_dir().join(format!("{id}.json"))
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("files.json")
    }

    /// A device, if saved and not deleted.
    pub fn load_device(&self, id: Id) -> Option<Device> {
        self.load_device_any(id).filter(|d| !d.is_deleted())
    }

    /// A device, tombstones included.
    fn load_device_any(&self, id: Id) -> Option<Device> {
        let bytes = fs::read(self.device_path(id)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save_device(&self, d: &Device) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(d).map_err(io::Error::other)?;
        write_atomic(&self.device_path(d.id), &json)
    }

    /// Merges a device from elsewhere with the saved copy (later edit
    /// wins). Returns the device as saved.
    pub fn merge_device(&self, d: Device) -> io::Result<Device> {
        let keep = match self.load_device_any(d.id) {
            Some(cur) if freebv_proto::merge::newer(&cur, &d) != std::cmp::Ordering::Less => cur,
            _ => d,
        };
        self.save_device(&keep)?;
        Ok(keep)
    }

    /// Points the boardviews of `d` that belong to no device yet at it, so
    /// opening one of them shows the device.
    pub fn link_boards(&self, d: &Device) -> io::Result<()> {
        for f in d.boardviews() {
            let path = self.state_path_for(&f.blob);
            let mut st: crate::BoardState = fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            if st.device.is_none() {
                st.device = Some(d.id);
                st.records.board = Some(f.blob);
                if st.file_name.is_empty() {
                    st.file_name = freebv_proto::safe_file_name(&f.name);
                }
                st.version = crate::FORMAT_VERSION;
                let json = serde_json::to_vec_pretty(&st).map_err(io::Error::other)?;
                crate::write_atomic(&path, &json)?;
            }
        }
        Ok(())
    }

    /// Every saved device, by name.
    pub fn devices(&self) -> Vec<Device> {
        let mut out: Vec<Device> = fs::read_dir(self.devices_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let id: Id = name.to_str()?.strip_suffix(".json")?.parse().ok()?;
                self.load_device(id)
            })
            .collect();
        out.sort_by_key(|d| d.name.to_lowercase());
        out
    }

    pub fn file_index(&self) -> FileIndex {
        fs::read(self.index_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Records that `blob` is at `path`.
    pub fn remember_file(&self, blob: BlobId, path: &Path) -> io::Result<()> {
        let mut idx = self.file_index();
        if idx.files.get(&blob).map(PathBuf::as_path) == Some(path) {
            return Ok(());
        }
        idx.files.insert(blob, path.to_path_buf());
        let json = serde_json::to_vec_pretty(&idx).map_err(io::Error::other)?;
        write_atomic(&self.index_path(), &json)
    }

    /// Where `file` is on this computer: its remembered path if it still
    /// has the right size, else its copy in the blob cache.
    pub fn locate(&self, file: &DeviceFile) -> Option<PathBuf> {
        let ok = |p: &Path| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == file.size);
        if let Some(p) = self.file_index().files.get(&file.blob).filter(|p| ok(p)) {
            return Some(p.clone());
        }
        let cached = self.blob_path(&file.blob, &file.name);
        ok(&cached).then_some(cached)
    }

    /// The cache path of a blob: `blobs/ab/<hash>.<ext>`, keeping the
    /// extension of `name` (letters and digits only) so the file type is
    /// still recognised.
    pub fn blob_path(&self, blob: &BlobId, name: &str) -> PathBuf {
        let h = blob.to_string();
        let ext: String = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();
        self.blobs_dir().join(&h[..2]).join(format!("{h}{ext}"))
    }

    /// Copies a file into the blob cache (for photos, which should not
    /// vanish when the original is moved). Refuses files over `max` bytes.
    pub fn put_blob_file(&self, path: &Path, max: u64) -> io::Result<(BlobId, PathBuf)> {
        let meta = fs::metadata(path)?;
        if meta.len() > max {
            return Err(io::Error::other(format!(
                "{} is larger than {} MB",
                path.display(),
                max >> 20
            )));
        }
        let blob = BlobId::of_reader(io::BufReader::new(fs::File::open(path)?))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dest = self.blob_path(&blob, &name);
        if !dest.is_file() {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut tmp = dest.clone().into_os_string();
            tmp.push(".part");
            let tmp = PathBuf::from(tmp);
            fs::copy(path, &tmp)?;
            // The file could have changed while copying: check again.
            let copied = BlobId::of_reader(io::BufReader::new(fs::File::open(&tmp)?))?;
            if copied != blob {
                let _ = fs::remove_file(&tmp);
                return Err(io::Error::other("the file changed while it was copied"));
            }
            fs::rename(&tmp, &dest)?;
        }
        Ok((blob, dest))
    }

    /// The cached copy of a blob named `name`, if present.
    pub fn cached_blob(&self, blob: &BlobId, name: &str) -> Option<PathBuf> {
        let p = self.blob_path(blob, name);
        p.is_file().then_some(p)
    }

    /// Hashes a file on disk, remembers where it is, and describes it for
    /// a device.
    pub fn describe_file(&self, path: &Path, kind: FileKind) -> io::Result<DeviceFile> {
        let f = fs::File::open(path)?;
        let size = f.metadata()?.len();
        let blob = BlobId::of_reader(io::BufReader::new(f))?;
        self.remember_file(blob, path)?;
        Ok(DeviceFile {
            blob,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size,
            kind,
            licence: Licence::Unknown,
            label: String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_and_files() {
        let root = std::env::temp_dir().join(format!("freebv-dev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let store = Store::at(root.join("data"));
        let pdf = root.join("Schematic.PDF");
        fs::write(&pdf, b"%PDF-1.4 fake").unwrap();

        let mut d = Device::new("Test laptop");
        let f = store.describe_file(&pdf, FileKind::Schematic).unwrap();
        assert_eq!(f.blob, BlobId::of(b"%PDF-1.4 fake"));
        d.add_file(f.clone());
        store.save_device(&d).unwrap();
        assert_eq!(store.devices().len(), 1);
        assert_eq!(store.load_device(d.id).unwrap(), d);
        assert_eq!(store.locate(&f).as_deref(), Some(pdf.as_path()));

        // Changed on disk (other size): no longer found there.
        fs::write(&pdf, b"something else entirely").unwrap();
        assert!(store.locate(&f).is_none());
        let p = store.blob_path(&f.blob, "Schematic.PDF");
        assert!(p.to_string_lossy().ends_with(".pdf"));
        assert_eq!(store.blob_path(&f.blob, "x.p/d f"), p.with_extension(""));

        // An older copy does not replace a newer one; a newer one does.
        let mut older = d.clone();
        older.name = "old".into();
        older.meta.updated_ms = 0;
        assert_eq!(store.merge_device(older).unwrap().name, "Test laptop");
        let mut newer = d.clone();
        newer.name = "new".into();
        newer.meta.touch();
        assert_eq!(store.merge_device(newer).unwrap().name, "new");
        let mut gone = store.load_device(d.id).unwrap();
        gone.meta.delete();
        store.save_device(&gone).unwrap();
        assert!(store.devices().is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
