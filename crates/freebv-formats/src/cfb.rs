//! A small reader for Microsoft Compound File Binary files (MS-CFB, the
//! "OLE2" container), enough to pull whole streams out by path. Altium
//! stores its boards in one. Written from Microsoft's public
//! specification.
//!
//! Damaged files give `None` or a short stream, never a panic: every
//! sector chain is bounded by the number of sectors in the file.

use std::collections::HashMap;

const MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
/// Sector numbers from here up are markers (free, end of chain, ...).
const MAX_SECTOR: u32 = 0xffff_fffa;
const NO_ENTRY: u32 = 0xffff_ffff;
const ENTRY_LEN: usize = 128;
/// Storages nested deeper than this are not looked into.
const MAX_DEPTH: usize = 8;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// True if `bytes` start like a compound file.
pub fn is_cfb(bytes: &[u8]) -> bool {
    bytes.starts_with(&MAGIC)
}

struct Entry {
    name: String,
    /// 1 storage, 2 stream, 5 root.
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

/// An opened compound file.
pub struct Cfb<'a> {
    bytes: &'a [u8],
    sector: usize,
    mini_sector: usize,
    mini_cutoff: u64,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    /// Directory entry of each stream, by its path (`"Pads6/Data"`).
    streams: HashMap<String, Entry>,
}

impl<'a> Cfb<'a> {
    /// Opens a compound file, or `None` if its tables cannot be read.
    pub fn open(bytes: &'a [u8]) -> Option<Cfb<'a>> {
        if !is_cfb(bytes) {
            return None;
        }
        let shift = u16_at(bytes, 30)?;
        let mini_shift = u16_at(bytes, 32)?;
        if !(shift == 9 || shift == 12) || mini_shift >= shift || mini_shift < 2 {
            return None;
        }
        let mut f = Cfb {
            bytes,
            sector: 1 << shift,
            mini_sector: 1 << mini_shift,
            mini_cutoff: u64::from(u32_at(bytes, 56)?),
            fat: Vec::new(),
            mini_fat: Vec::new(),
            mini_stream: Vec::new(),
            streams: HashMap::new(),
        };

        // The FAT's own sectors: 109 listed in the header, the rest in a
        // chain of DIFAT sectors.
        let mut fat_sectors: Vec<u32> =
            (0..109).filter_map(|i| u32_at(bytes, 76 + 4 * i)).collect();
        let mut next = u32_at(bytes, 68)?;
        let per_sector = f.sector / 4;
        for _ in 0..f.sector_count() {
            if next >= MAX_SECTOR {
                break;
            }
            let s = f.sector_bytes(next)?;
            fat_sectors.extend((0..per_sector - 1).filter_map(|i| u32_at(s, 4 * i)));
            next = u32_at(s, 4 * (per_sector - 1))?;
        }
        fat_sectors.retain(|&s| s < MAX_SECTOR);
        fat_sectors.truncate(f.sector_count());
        for s in fat_sectors {
            let s = f.sector_bytes(s)?;
            f.fat
                .extend((0..per_sector).filter_map(|i| u32_at(s, 4 * i)));
        }

        let directory = f.chain(u32_at(bytes, 48)?);
        let entries: Vec<Entry> = directory
            .chunks_exact(ENTRY_LEN)
            .filter_map(read_entry)
            .collect();
        let mini_fat = f.chain(u32_at(bytes, 60)?);
        f.mini_fat = (0..mini_fat.len() / 4)
            .filter_map(|i| u32_at(&mini_fat, 4 * i))
            .collect();
        let root = entries.first().filter(|e| e.kind == 5)?;
        f.mini_stream = f.chain(root.start);
        f.streams = walk(entries);
        Some(f)
    }

    fn sector_count(&self) -> usize {
        self.bytes.len().div_ceil(self.sector)
    }

    /// Sector `n`, cut short if the file ends inside it.
    fn sector_bytes(&self, n: u32) -> Option<&'a [u8]> {
        let at = (n as usize).checked_add(1)?.checked_mul(self.sector)?;
        self.bytes
            .get(at..self.bytes.len().min(at.checked_add(self.sector)?))
    }

    /// All sectors of the chain starting at `start`, joined.
    fn chain(&self, start: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = start;
        for _ in 0..self.sector_count() {
            let Some(s) = (at < MAX_SECTOR).then(|| self.sector_bytes(at)).flatten() else {
                break;
            };
            out.extend_from_slice(s);
            at = self.fat.get(at as usize).copied().unwrap_or(NO_ENTRY);
        }
        out
    }

    /// Whether there is a stream at `path` (`"Pads6/Data"`).
    pub fn has(&self, path: &str) -> bool {
        self.streams.contains_key(path)
    }

    /// The contents of the stream at `path`. `None` when there is no such
    /// stream or the file ends before the stream does.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let e = self.streams.get(path)?;
        let size = usize::try_from(e.size).ok()?;
        let mut out = if e.size >= self.mini_cutoff {
            self.chain(e.start)
        } else {
            let mut out = Vec::new();
            let mut at = e.start;
            while out.len() < size && at < MAX_SECTOR {
                let from = (at as usize).checked_mul(self.mini_sector)?;
                let to = self.mini_stream.len().min(from + self.mini_sector);
                let piece = self.mini_stream.get(from..to)?;
                if piece.is_empty() {
                    break;
                }
                out.extend_from_slice(piece);
                at = self.mini_fat.get(at as usize).copied()?;
            }
            out
        };
        if out.len() < size {
            return None;
        }
        out.truncate(size);
        Some(out)
    }
}

fn read_entry(b: &[u8]) -> Option<Entry> {
    // The name length counts bytes and includes the final zero.
    let units = (usize::from(u16_at(b, 64)?) / 2).saturating_sub(1).min(31);
    let name: Vec<u16> = (0..units).filter_map(|i| u16_at(b, 2 * i)).collect();
    Some(Entry {
        name: String::from_utf16_lossy(&name),
        kind: *b.get(66)?,
        left: u32_at(b, 68)?,
        right: u32_at(b, 72)?,
        child: u32_at(b, 76)?,
        start: u32_at(b, 116)?,
        // The upper half is only used by files with 4096-byte sectors, and
        // may hold rubbish in others.
        size: u64::from(u32_at(b, 120)?),
    })
}

/// Follows the directory tree from the root and gives every stream its path.
fn walk(entries: Vec<Entry>) -> HashMap<String, Entry> {
    let mut paths: Vec<Option<String>> = vec![None; entries.len()];
    let mut seen = vec![false; entries.len()];
    let mut todo = vec![(entries.first().map_or(NO_ENTRY, |e| e.child), String::new())];
    while let Some((id, parent)) = todo.pop() {
        let i = id as usize;
        let Some(e) = entries.get(i).filter(|_| !seen[i]) else {
            continue;
        };
        seen[i] = true;
        todo.push((e.left, parent.clone()));
        todo.push((e.right, parent.clone()));
        match e.kind {
            1 if parent.matches('/').count() < MAX_DEPTH => {
                todo.push((e.child, format!("{parent}{}/", e.name)));
            }
            2 => paths[i] = Some(format!("{parent}{}", e.name)),
            _ => {}
        }
    }
    paths
        .into_iter()
        .zip(entries)
        .filter_map(|(p, e)| Some((p?, e)))
        .collect()
}

/// Writes small compound files for tests.
#[cfg(test)]
pub(crate) mod synth {
    use super::{MAGIC, NO_ENTRY};

    const END: u32 = 0xffff_fffe;

    /// A compound file with one storage per item, each holding a stream
    /// called `Data`. Streams under 4096 bytes go to the mini stream.
    pub fn storages(items: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut sectors: Vec<Vec<u8>> = vec![Vec::new()]; // 0: the FAT
        let mut fat: Vec<u32> = vec![0xffff_fffd];
        let mut put = |data: &[u8], fat: &mut Vec<u32>| -> u32 {
            if data.is_empty() {
                return END;
            }
            let first = sectors.len() as u32;
            for piece in data.chunks(512) {
                let mut s = piece.to_vec();
                s.resize(512, 0);
                sectors.push(s);
                fat.push(sectors.len() as u32);
            }
            *fat.last_mut().unwrap() = END;
            first
        };
        let (mut mini, mut mini_fat) = (Vec::new(), Vec::<u32>::new());
        let mut dir = Vec::new();
        let mut entry = |name: &str, kind: u8, right: u32, child: u32, start: u32, size: usize| {
            let mut e = vec![0u8; 128];
            for (i, u) in name.encode_utf16().enumerate() {
                e[2 * i..2 * i + 2].copy_from_slice(&u.to_le_bytes());
            }
            let len = 2 * (name.encode_utf16().count() as u16 + 1);
            e[64..66].copy_from_slice(&len.to_le_bytes());
            e[66] = kind;
            for (at, v) in [(68, NO_ENTRY), (72, right), (76, child), (116, start)] {
                e[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
            e[120..124].copy_from_slice(&(size as u32).to_le_bytes());
            dir.push(e);
        };
        let mut streams = Vec::new();
        for (_, data) in items {
            let start = if data.len() >= 4096 {
                put(data, &mut fat)
            } else if data.is_empty() {
                END
            } else {
                let first = mini_fat.len() as u32;
                for piece in data.chunks(64) {
                    mini.extend_from_slice(piece);
                    mini.resize(mini.len().next_multiple_of(64), 0);
                    mini_fat.push(mini_fat.len() as u32 + 1);
                }
                *mini_fat.last_mut().unwrap() = END;
                first
            };
            streams.push(start);
        }
        let mini_start = put(&mini, &mut fat);
        entry("Root Entry", 5, NO_ENTRY, 1, mini_start, mini.len());
        for (i, (name, data)) in items.iter().enumerate() {
            let id = 1 + 2 * i as u32;
            let right = if i + 1 < items.len() {
                id + 2
            } else {
                NO_ENTRY
            };
            entry(name, 1, right, id + 1, 0, 0);
            entry("Data", 2, NO_ENTRY, NO_ENTRY, streams[i], data.len());
        }
        let dir_start = put(&dir.concat(), &mut fat);
        let mini_fat: Vec<u8> = mini_fat.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mini_fat_start = put(&mini_fat, &mut fat);

        assert!(fat.len() <= 128, "test file needs more than one FAT sector");
        fat.resize(128, NO_ENTRY);
        sectors[0] = fat.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut out = vec![0u8; 512];
        out[..8].copy_from_slice(&MAGIC);
        for (at, v) in [(24, 0x3eu16), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
            out[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        let words = [
            (44, 1),
            (48, dir_start),
            (56, 4096),
            (60, mini_fat_start),
            (64, 1),
            (68, END),
            (76, 0),
        ];
        out[80..].fill(0xff);
        for (at, v) in words {
            out[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        out.extend(sectors.concat());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_small_and_large_streams() {
        let large: Vec<u8> = (0..9000u32).map(|i| (i * 7) as u8).collect();
        let small = b"a stream of more than sixty-four bytes, so that it needs two mini sectors";
        let file = synth::storages(&[
            ("One", small.to_vec()),
            ("Two", large.clone()),
            ("Three", Vec::new()),
        ]);
        let f = Cfb::open(&file).unwrap();
        assert_eq!(f.read("One/Data").unwrap(), small);
        assert_eq!(f.read("Two/Data").unwrap(), large);
        assert_eq!(f.read("Three/Data").unwrap(), b"");
        assert!(f.has("One/Data") && !f.has("One"));
        assert!(f.read("Four/Data").is_none());
        assert!(Cfb::open(b"not a compound file").is_none());
    }

    #[test]
    fn damaged_files_do_not_panic() {
        let file = synth::storages(&[("One", vec![1; 300]), ("Two", vec![2; 5000])]);
        let read = |b: &[u8]| {
            if let Some(f) = Cfb::open(b) {
                let _ = (f.read("One/Data"), f.read("Two/Data"));
            }
        };
        for at in 0..file.len() {
            // Every header, FAT and directory byte; a sample of the rest.
            if at > 1024 && at % 13 != 0 {
                continue;
            }
            read(&file[..at]);
            for v in [0, 1, 0xff] {
                let mut bad = file.clone();
                bad[at] = v;
                read(&bad);
            }
        }
    }
}
