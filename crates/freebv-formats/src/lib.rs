//! Boardview file parsers for FreeBV.
//!
//! Every parser turns a file into a [`freebv_core::Board`]. Use [`load`] (or
//! [`load_path`]) to sniff the format from the file contents and parse it;
//! extensions are shared between formats (`.brd`, `.cad`, ...) so they are
//! never trusted.
//!
//! The format descriptions come from open documentation and from reading
//! existing open source parsers (OpenBoardView, MIT licensed) for file layout
//! only. No code was copied, and nothing here comes from FlexBV.
//!
//! Supported so far:
//!
//! | Format | Typical extension | Module |
//! |---|---|---|
//! | Testlink BRD (plain and encoded) | `.brd` | [`brd`] |
//! | Testlink BRD2 (`BRDOUT:`) | `.brd` | [`brd2`] |
//! | Honhan BDV | `.bdv` | [`bdv`] |
//! | Boardview Raw 1 and 3 | `.bvr` | [`bvr`] |
//! | GenCAD 1.4 | `.cad` | [`gencad`] |
//!
//! Export: [`export::bvr3`] writes BVR3.

pub mod bdv;
pub mod brd;
pub mod brd2;
pub mod bvr;
pub mod export;
pub mod gencad;
mod text;

use std::fmt;
use std::path::Path;

use freebv_core::Board;

/// A file format FreeBV can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Brd,
    Brd2,
    Bdv,
    Bvr1,
    Bvr3,
    GenCad,
}

impl Format {
    pub const ALL: [Format; 6] = [
        Format::Brd,
        Format::Brd2,
        Format::Bdv,
        Format::Bvr1,
        Format::Bvr3,
        Format::GenCad,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Format::Brd => "Testlink BRD",
            Format::Brd2 => "Testlink BRD2",
            Format::Bdv => "Honhan BDV",
            Format::Bvr1 => "Boardview Raw 1",
            Format::Bvr3 => "Boardview Raw 3",
            Format::GenCad => "GenCAD",
        }
    }

    /// Extensions this format usually has, lower case without the dot.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Brd | Format::Brd2 => &["brd"],
            Format::Bdv => &["bdv"],
            Format::Bvr1 | Format::Bvr3 => &["bvr"],
            Format::GenCad => &["cad", "gcd"],
        }
    }

    /// Parses `bytes` as this format.
    pub fn parse(self, bytes: &[u8]) -> Result<Board, Error> {
        match self {
            Format::Brd => brd::parse(bytes),
            Format::Brd2 => brd2::parse(bytes),
            Format::Bdv => bdv::parse(bytes),
            Format::Bvr1 => bvr::parse_v1(bytes),
            Format::Bvr3 => bvr::parse_v3(bytes),
            Format::GenCad => gencad::parse(bytes),
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Errors from loading a board.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read file: {0}")]
    Io(#[from] std::io::Error),
    #[error("unrecognised boardview format")]
    UnknownFormat,
    #[error("{format}, line {line}: {message}")]
    Parse {
        format: Format,
        line: usize,
        message: String,
    },
    #[error("{format}: {message}")]
    Invalid { format: Format, message: String },
}

impl Error {
    pub(crate) fn invalid(format: Format, message: impl Into<String>) -> Error {
        Error::Invalid {
            format,
            message: message.into(),
        }
    }
}

/// Guesses the format from the file contents.
pub fn detect(bytes: &[u8]) -> Option<Format> {
    if brd::is_brd(bytes) {
        Some(Format::Brd)
    } else if brd2::is_brd2(bytes) {
        Some(Format::Brd2)
    } else if bvr::is_v3(bytes) {
        Some(Format::Bvr3)
    } else if bvr::is_v1(bytes) {
        Some(Format::Bvr1)
    } else if gencad::is_gencad(bytes) {
        Some(Format::GenCad)
    } else if bdv::is_bdv(bytes) {
        Some(Format::Bdv)
    } else {
        None
    }
}

/// A parsed board and the format it was read as.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub format: Format,
    pub board: Board,
}

/// Detects the format of `bytes` and parses it.
pub fn load(bytes: &[u8]) -> Result<Loaded, Error> {
    let format = detect(bytes).ok_or(Error::UnknownFormat)?;
    let board = format.parse(bytes)?;
    if board.parts.is_empty() && board.pins.is_empty() {
        return Err(Error::invalid(format, "file contains no parts or pins"));
    }
    debug_assert_eq!(board.validate(), Ok(()));
    Ok(Loaded { format, board })
}

/// Reads and parses a file from disk.
pub fn load_path(path: impl AsRef<Path>) -> Result<Loaded, Error> {
    load(&std::fs::read(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Truncated or corrupted input must give an error, never a panic.
    #[test]
    fn no_panics_on_damaged_input() {
        let samples: [&[u8]; 4] = [
            brd::tests::SAMPLE.as_bytes(),
            bvr::tests::V3.as_bytes(),
            b"BRDOUT: 2 10 10\n0 0\nNETS: 1\n1 A\nPARTS: 1\nR1 0 0 1 1 7 1\nPINS: 0\n",
            b"$HEADER\nGENCAD\nUNITS\n$COMPONENTS\nSHAPE\nCOMPONENT\nPLACE 1\n",
        ];
        for sample in samples {
            for cut in 0..sample.len() {
                let _ = load(&sample[..cut]);
                let mut damaged = sample.to_vec();
                damaged[cut] = b"\n 9x$-"[cut % 6];
                let _ = load(&damaged);
            }
        }
    }

    #[test]
    fn detects_each_format() {
        assert_eq!(detect(brd::tests::SAMPLE.as_bytes()), Some(Format::Brd));
        assert_eq!(detect(b"BRDOUT: 0 0 0\nNETS: 0\n"), Some(Format::Brd2));
        assert_eq!(detect(b"plain text"), None);
        assert!(matches!(load(b"plain text"), Err(Error::UnknownFormat)));
    }
}
