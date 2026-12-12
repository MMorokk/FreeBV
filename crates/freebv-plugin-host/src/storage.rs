//! A plugin's private key-value store (`file.plugin-dir`): one folder per
//! plugin, one file per key, with a size cap.

use std::fs;
use std::path::PathBuf;

/// Default cap for one plugin's data.
pub const DEFAULT_CAP: u64 = 8 << 20;
const MAX_KEY: usize = 128;
const MAX_KEYS: usize = 4096;

/// One plugin's store. Keys are any text up to 128 bytes; they are stored
/// hex-encoded so no key can name a path.
#[derive(Debug, Clone)]
pub struct Storage {
    dir: PathBuf,
    cap: u64,
}

fn file_name(key: &str) -> Result<String, String> {
    if key.is_empty() || key.len() > MAX_KEY {
        return Err("storage keys are 1 to 128 bytes".into());
    }
    Ok(key.bytes().map(|b| format!("{b:02x}")).collect())
}

fn key_of(name: &str) -> Option<String> {
    if !name.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..name.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(name.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

impl Storage {
    pub fn new(dir: impl Into<PathBuf>, cap: u64) -> Storage {
        Storage {
            dir: dir.into(),
            cap,
        }
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        match fs::read(self.dir.join(file_name(key)?)) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("storage: {e}")),
        }
    }

    /// Bytes used now.
    pub fn used(&self) -> u64 {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return 0;
        };
        rd.flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum()
    }

    pub fn set(&self, key: &str, value: &[u8]) -> Result<(), String> {
        let name = file_name(key)?;
        let path = self.dir.join(&name);
        let old = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let used = self.used() - old.min(self.used());
        if used + value.len() as u64 > self.cap {
            return Err(format!("storage is full ({} KiB allowed)", self.cap / 1024));
        }
        if old == 0 && self.keys()?.len() >= MAX_KEYS {
            return Err("too many storage keys".into());
        }
        fs::create_dir_all(&self.dir).map_err(|e| format!("storage: {e}"))?;
        let tmp = self.dir.join(format!("{name}.tmp"));
        fs::write(&tmp, value)
            .and_then(|_| fs::rename(&tmp, &path))
            .map_err(|e| format!("storage: {e}"))
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        match fs::remove_file(self.dir.join(file_name(key)?)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("storage: {e}")),
        }
    }

    pub fn keys(&self) -> Result<Vec<String>, String> {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return Ok(Vec::new());
        };
        let mut keys: Vec<String> = rd
            .flatten()
            .filter_map(|e| key_of(e.file_name().to_str()?))
            .collect();
        keys.sort();
        Ok(keys)
    }

    /// Deletes everything ("remove all data").
    pub fn clear(&self) -> std::io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_values_and_cap() {
        let dir = std::env::temp_dir().join(format!("freebv-storage-{}", std::process::id()));
        let s = Storage::new(&dir, 100);
        assert_eq!(s.get("a").unwrap(), None);
        s.set("../../etc/passwd", b"x").unwrap();
        assert!(dir.join("2e2e2f2e2e2f6574632f706173737764").exists());
        s.set("a", &[1; 60]).unwrap();
        assert!(s.set("b", &[1; 60]).is_err());
        s.set("a", &[2; 90]).unwrap();
        assert_eq!(s.get("a").unwrap().unwrap().len(), 90);
        assert_eq!(s.keys().unwrap(), vec!["../../etc/passwd", "a"]);
        s.delete("a").unwrap();
        assert!(s.set("", b"").is_err());
        s.clear().unwrap();
        assert!(!dir.exists());
    }
}
