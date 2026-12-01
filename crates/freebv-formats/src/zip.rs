//! Minimal ZIP reader: lists entries and inflates one. Enough for CAD
//! exports that come zipped (IPC-2581). Follows the PKWARE APPNOTE.

use std::io::Read;

/// Upper limit for one inflated entry, against decompression bombs.
const MAX_ENTRY: u64 = 1 << 30;

pub struct Entry<'a> {
    pub name: String,
    method: u16,
    compressed: &'a [u8],
    size: u64,
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// Entries listed in the central directory.
pub fn entries(b: &[u8]) -> Option<Vec<Entry<'_>>> {
    // End of central directory record, searched from the end (it may be
    // followed by a comment of up to 64 KiB).
    let lo = b.len().saturating_sub(22 + 65535);
    let eocd = (lo..b.len().saturating_sub(21))
        .rev()
        .find(|&i| b[i..].starts_with(b"PK\x05\x06"))?;
    let count = u16_at(b, eocd + 10)? as usize;
    let mut at = u32_at(b, eocd + 16)? as usize;
    let mut out = Vec::new();
    for _ in 0..count {
        if !b.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let method = u16_at(b, at + 10)?;
        let csize = u32_at(b, at + 20)? as usize;
        let size = u32_at(b, at + 24)? as u64;
        let nlen = u16_at(b, at + 28)? as usize;
        let elen = u16_at(b, at + 30)? as usize;
        let clen = u16_at(b, at + 32)? as usize;
        let local = u32_at(b, at + 42)? as usize;
        let name = String::from_utf8_lossy(b.get(at + 46..at + 46 + nlen)?).into_owned();
        at += 46 + nlen + elen + clen;
        // The local header has its own name and extra field lengths.
        if !b.get(local..)?.starts_with(b"PK\x03\x04") {
            return None;
        }
        let lname = u16_at(b, local + 26)? as usize;
        let lextra = u16_at(b, local + 28)? as usize;
        let start = local + 30 + lname + lextra;
        let compressed = b.get(start..start.checked_add(csize)?)?;
        out.push(Entry {
            name,
            method,
            compressed,
            size,
        });
    }
    Some(out)
}

impl Entry<'_> {
    /// The entry's contents, for stored and deflated entries.
    pub fn read(&self) -> Option<Vec<u8>> {
        if self.size > MAX_ENTRY {
            return None;
        }
        match self.method {
            0 => Some(self.compressed.to_vec()),
            8 => {
                let mut out = Vec::with_capacity(self.size as usize);
                flate2::read::DeflateDecoder::new(self.compressed)
                    .take(MAX_ENTRY)
                    .read_to_end(&mut out)
                    .ok()?;
                Some(out)
            }
            _ => None,
        }
    }

    /// The first `n` inflated bytes, for sniffing the contents.
    pub fn head(&self, n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        match self.method {
            0 => out.extend_from_slice(&self.compressed[..self.compressed.len().min(n)]),
            8 => {
                let _ = flate2::read::DeflateDecoder::new(self.compressed)
                    .take(n as u64)
                    .read_to_end(&mut out);
            }
            _ => {}
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a one-entry zip, deflated.
    pub fn make(name: &str, data: &[u8]) -> Vec<u8> {
        make_many(&[(name, data)])
    }

    /// Builds a zip of deflated entries.
    pub fn make_many(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let push16 = |z: &mut Vec<u8>, v: u16| z.extend_from_slice(&v.to_le_bytes());
        let push32 = |z: &mut Vec<u8>, v: u32| z.extend_from_slice(&v.to_le_bytes());
        let mut z = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let mut enc =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            enc.write_all(data).unwrap();
            let comp = enc.finish().unwrap();
            let local = z.len() as u32;
            z.extend_from_slice(b"PK\x03\x04");
            for v in [20u16, 0, 8, 0, 0] {
                push16(&mut z, v);
            }
            for v in [0u32, comp.len() as u32, data.len() as u32] {
                push32(&mut z, v);
            }
            push16(&mut z, name.len() as u16);
            push16(&mut z, 0);
            z.extend_from_slice(name.as_bytes());
            z.extend_from_slice(&comp);
            let c = &mut central;
            c.extend_from_slice(b"PK\x01\x02");
            for v in [20u16, 20, 0, 8, 0, 0] {
                push16(c, v);
            }
            for v in [0u32, comp.len() as u32, data.len() as u32] {
                push32(c, v);
            }
            for v in [name.len() as u16, 0, 0, 0, 0] {
                push16(c, v);
            }
            push32(c, 0);
            push32(c, local);
            c.extend_from_slice(name.as_bytes());
        }
        let cd = z.len();
        z.extend_from_slice(&central);
        z.extend_from_slice(b"PK\x05\x06");
        let n = files.len() as u16;
        for v in [0u16, 0, n, n] {
            push16(&mut z, v);
        }
        push32(&mut z, central.len() as u32);
        push32(&mut z, cd as u32);
        push16(&mut z, 0);
        z
    }

    #[test]
    fn round_trip() {
        let z = make("a.xml", b"<hello/>");
        assert!(is_zip(&z));
        let e = entries(&z).unwrap();
        assert_eq!(e[0].name, "a.xml");
        assert_eq!(e[0].read().unwrap(), b"<hello/>");
        assert_eq!(e[0].head(3), b"<he");
        for cut in 0..z.len() {
            if let Some(v) = entries(&z[..cut]) {
                for e in v {
                    let _ = e.read();
                }
            }
        }
    }
}
