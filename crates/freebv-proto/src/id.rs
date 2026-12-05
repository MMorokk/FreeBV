//! Record ids: ULIDs (<https://github.com/ulid/spec>).
//!
//! 128 bits: a 48-bit Unix time in milliseconds, then 80 random bits.
//! Written as 26 Crockford base32 characters (`01JE5…`), upper case.
//! Ids sort by creation time, need no central counter and do not reveal
//! how many records exist, so the app can create them offline and the
//! server can accept them without renumbering.

use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A ULID.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Id(u128);

impl Id {
    /// A new id with the current time and fresh random bits.
    pub fn new() -> Id {
        Id::with_time(crate::now_ms())
    }

    /// A new id with the given time (ms since the Unix epoch), for records
    /// migrated from files that only kept a time.
    pub fn with_time(ms: u64) -> Id {
        let mut r = [0u8; 10];
        if getrandom::getrandom(&mut r).is_err() {
            // No OS randomness (should not happen on a desktop OS). Fall
            // back to a hash of time, a process counter and the process id,
            // which is still unique within this process.
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let mut h = blake3::Hasher::new();
            h.update(&ms.to_le_bytes());
            h.update(&COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
            h.update(&std::process::id().to_le_bytes());
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            h.update(&nanos.to_le_bytes());
            r.copy_from_slice(&h.finalize().as_bytes()[..10]);
        }
        let mut rand = 0u128;
        for b in r {
            rand = rand << 8 | b as u128;
        }
        Id::from_parts(ms, rand)
    }

    /// An id from its time (low 48 bits used) and random part (low 80
    /// bits used).
    pub const fn from_parts(ms: u64, rand: u128) -> Id {
        let ms = (ms as u128) & ((1 << 48) - 1);
        Id(ms << 80 | (rand & ((1 << 80) - 1)))
    }

    /// Creation time in ms since the Unix epoch.
    pub const fn timestamp_ms(self) -> u64 {
        (self.0 >> 80) as u64
    }

    pub const fn to_u128(self) -> u128 {
        self.0
    }

    pub const fn from_u128(v: u128) -> Id {
        Id(v)
    }

    pub const fn is_nil(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = [0u8; 26];
        let mut v = self.0;
        for c in out.iter_mut().rev() {
            *c = ALPHABET[(v & 31) as usize];
            v >>= 5;
        }
        // Every byte comes from ALPHABET, so this is ASCII.
        f.write_str(std::str::from_utf8(&out).unwrap_or_default())
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({self})")
    }
}

/// Why a string is not an [`Id`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseIdError;

impl fmt::Display for ParseIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a ULID (26 Crockford base32 characters)")
    }
}

impl std::error::Error for ParseIdError {}

impl FromStr for Id {
    type Err = ParseIdError;

    /// Parses 26 Crockford base32 characters. Lower case and the usual
    /// look-alikes (`I`, `L` for 1, `O` for 0) are accepted, as the spec
    /// asks; the first character must be 0 to 7 (128 bits).
    fn from_str(s: &str) -> Result<Id, ParseIdError> {
        let b = s.as_bytes();
        if b.len() != 26 || b[0] > b'7' {
            return Err(ParseIdError);
        }
        let mut v: u128 = 0;
        for &c in b {
            let d = match c.to_ascii_uppercase() {
                c @ b'0'..=b'9' => c - b'0',
                b'O' => 0,
                b'I' | b'L' => 1,
                c => match ALPHABET[10..].iter().position(|&a| a == c) {
                    Some(p) => p as u8 + 10,
                    None => return Err(ParseIdError),
                },
            };
            v = v << 5 | d as u128;
        }
        Ok(Id(v))
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Id, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let id = Id::from_parts(1_469_918_176_385, 0x0123_4567_89ab_cdef_0123);
        let s = id.to_string();
        assert_eq!(s.len(), 26);
        assert_eq!(s.parse::<Id>().unwrap(), id);
        assert_eq!(s.to_lowercase().parse::<Id>().unwrap(), id);
        assert_eq!(id.timestamp_ms(), 1_469_918_176_385);
        // The spec's example time prefix.
        assert!(s.starts_with("01ARYZ6S41"), "{s}");
    }

    #[test]
    fn ids_are_unique_and_sorted_by_time() {
        let a = Id::with_time(1000);
        let b = Id::with_time(1000);
        let c = Id::with_time(2000);
        assert_ne!(a, b);
        assert!(a < c && b < c);
        assert!(Id::new().timestamp_ms() > 1_700_000_000_000);
    }

    #[test]
    fn bad_strings() {
        for s in [
            "",
            "01ARYZ6S41",
            "81ARYZ6S410000000000000000",
            "01ARYZ6S41000000000000000U",
            "01ARYZ6S41000000000000000é",
        ] {
            assert!(s.parse::<Id>().is_err(), "{s}");
        }
        assert_eq!(
            "7ZZZZZZZZZZZZZZZZZZZZZZZZZ"
                .parse::<Id>()
                .unwrap()
                .to_u128(),
            u128::MAX
        );
    }

    #[test]
    fn json() {
        let id = Id::from_parts(5, 6);
        let j = serde_json::to_string(&id).unwrap();
        assert_eq!(j, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<Id>(&j).unwrap(), id);
        assert!(serde_json::from_str::<Id>("\"nope\"").is_err());
    }
}
