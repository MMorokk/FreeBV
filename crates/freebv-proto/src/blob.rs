//! File ids: the BLAKE3-256 hash of a file's original (uncompressed)
//! bytes, written as 64 lower-case hex digits.
//!
//! The same file has the same id on every computer and server, so a file
//! is stored once however many devices use it, is never sent twice, and
//! is checked after every download.

use std::fmt;
use std::io::{self, Read};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A BLAKE3-256 file hash.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlobId([u8; 32]);

impl BlobId {
    pub const fn from_bytes(b: [u8; 32]) -> BlobId {
        BlobId(b)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The hash of `data`.
    pub fn of(data: &[u8]) -> BlobId {
        BlobId(*blake3::hash(data).as_bytes())
    }

    /// Hashes everything `r` yields, in 64 KiB reads.
    pub fn of_reader(mut r: impl Read) -> io::Result<BlobId> {
        let mut h = BlobHasher::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match r.read(&mut buf) {
                Ok(0) => return Ok(h.finish()),
                Ok(n) => h.update(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// A relative storage path that spreads files over folders:
    /// `ab/cd/abcd…` (forward slashes).
    pub fn shard_path(&self) -> String {
        let h = self.to_string();
        format!("{}/{}/{h}", &h[..2], &h[2..4])
    }
}

/// Incremental hashing, for files that arrive in pieces.
#[derive(Clone, Default)]
pub struct BlobHasher(blake3::Hasher);

impl BlobHasher {
    pub fn new() -> BlobHasher {
        BlobHasher(blake3::Hasher::new())
    }

    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub fn finish(&self) -> BlobId {
        BlobId(*self.0.finalize().as_bytes())
    }
}

impl io::Write for BlobHasher {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl fmt::Display for BlobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for BlobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlobId({self})")
    }
}

/// Why a string is not a [`BlobId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseBlobIdError;

impl fmt::Display for ParseBlobIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a file hash (64 lower-case hex digits)")
    }
}

impl std::error::Error for ParseBlobIdError {}

impl FromStr for BlobId {
    type Err = ParseBlobIdError;

    /// Exactly 64 lower-case hex digits; anything else is refused, so one
    /// file never has two spellings (which matters for paths and caches).
    fn from_str(s: &str) -> Result<BlobId, ParseBlobIdError> {
        let b = s.as_bytes();
        if b.len() != 64 {
            return Err(ParseBlobIdError);
        }
        let nib = |c: u8| match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            _ => Err(ParseBlobIdError),
        };
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            *o = nib(b[2 * i])? << 4 | nib(b[2 * i + 1])?;
        }
        Ok(BlobId(out))
    }
}

impl Serialize for BlobId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BlobId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<BlobId, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_hash() {
        // BLAKE3 of the empty input, from the reference test vectors.
        let empty = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
        assert_eq!(BlobId::of(b"").to_string(), empty);
        assert_eq!(BlobId::of_reader(&b""[..]).unwrap().to_string(), empty);
        assert_eq!(empty.parse::<BlobId>().unwrap(), BlobId::of(b""));
    }

    #[test]
    fn streaming_matches() {
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let whole = BlobId::of(&data);
        assert_eq!(BlobId::of_reader(&data[..]).unwrap(), whole);
        let mut h = BlobHasher::new();
        for c in data.chunks(1000) {
            h.update(c);
        }
        assert_eq!(h.finish(), whole);
    }

    #[test]
    fn strict_parse() {
        let s = BlobId::of(b"x").to_string();
        assert!(s.parse::<BlobId>().is_ok());
        assert!(s.to_uppercase().parse::<BlobId>().is_err());
        assert!(s[..63].parse::<BlobId>().is_err());
        assert!(format!("{s}0").parse::<BlobId>().is_err());
        assert!(format!("../{}", &s[3..]).parse::<BlobId>().is_err());
        let p = BlobId::of(b"x").shard_path();
        assert_eq!(&p[..6], &format!("{}/{}/", &s[..2], &s[2..4]));
        assert_eq!(&p[6..], s);
        let j = serde_json::to_string(&BlobId::of(b"x")).unwrap();
        assert_eq!(j, format!("\"{s}\""));
        assert!(serde_json::from_str::<BlobId>(&j.to_uppercase()).is_err());
    }
}
