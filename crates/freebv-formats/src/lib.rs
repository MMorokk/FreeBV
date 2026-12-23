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
//! | The same as loose `format.asc`, `pins.asc`, `nails.asc` files | `.asc` | [`asc_set`] |
//! | Boardview Raw 1 and 3 | `.bvr` | [`bvr`] |
//! | GenCAD 1.4 | `.cad` | [`gencad`] |
//! | ASUS FZ (key supplied by the user) | `.fz` | [`fz`] |
//! | ASUS CAE: FZ layout, its own key (supplied by the user) | `.cae` | [`fz`] |
//! | KiCad board | `.kicad_pcb` | [`kicad`] |
//! | Eagle board (XML, and binary from version 3) | `.brd` | [`eagle`] |
//! | PADS PowerPCB ASCII | `.asc` | [`pads`] |
//! | HyperLynx BoardSim | `.hyp` | [`hyperlynx`] |
//! | IPC-2581 (plain or zipped) | `.xml`, `.zip`, `.cvg` | [`ipc2581`] |
//! | Allegro ASCII extract (incl. Fabmaster style) | `.alg`, `.txt` | [`allegro`] |
//! | Allegro binary board (16.0 and later) | `.brd` | [`allegro_brd`] |
//! | Altium Designer board | `.PcbDoc` | [`altium`] |
//! | EasyEDA Pro project | `.epro` | [`easyeda`] |
//! | XZZ PCB (key supplied by the user) | `.pcb` | [`xzz`] |
//! | Teboview (Tebo-ICT view) | `.tvw` | [`tvw`] |
//! | CST | `.cst` | [`cst`] |
//!
//! Export: [`export::bvr3`] writes BVR3.

pub mod allegro;
pub mod allegro_brd;
pub mod altium;
pub mod asc_set;
pub mod bdv;
pub mod brd;
pub mod brd2;
pub mod bvr;
mod cfb;
pub mod cst;
pub mod eagle;
mod eagle_bin;
pub mod easyeda;
pub mod export;
pub mod fz;
pub mod gencad;
mod geom;
pub mod hyperlynx;
pub mod ipc2581;
mod json;
pub mod kicad;
#[cfg(test)]
mod mutations;
pub mod pads;
pub mod registry;
mod sanity;
mod sexpr;
mod text;
pub mod tvw;
pub mod xzz;
mod xzz_fold;
mod xzz_tail;
mod zip;

use std::fmt;
use std::path::Path;

use freebv_core::Board;

pub use fz::FzKey;
pub use registry::{FormatHandler, Registry};
pub use xzz::XzzKey;

/// A file format FreeBV can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Brd,
    Brd2,
    Bdv,
    Bvr1,
    Bvr3,
    GenCad,
    Fz,
    KiCad,
    Eagle,
    Pads,
    HyperLynx,
    Ipc2581,
    Allegro,
    EasyEdaPro,
    Xzz,
    Tvw,
    Cae,
    Cst,
    Altium,
    AllegroBrd,
}

impl Format {
    pub const ALL: [Format; 20] = [
        Format::Brd,
        Format::Brd2,
        Format::Bdv,
        Format::Bvr1,
        Format::Bvr3,
        Format::GenCad,
        Format::Fz,
        Format::KiCad,
        Format::Eagle,
        Format::Pads,
        Format::HyperLynx,
        Format::Ipc2581,
        Format::Allegro,
        Format::EasyEdaPro,
        Format::Xzz,
        Format::Tvw,
        Format::Cae,
        Format::Cst,
        Format::Altium,
        Format::AllegroBrd,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Format::Brd => "Testlink BRD",
            Format::Brd2 => "Testlink BRD2",
            Format::Bdv => "Honhan BDV",
            Format::Bvr1 => "Boardview Raw 1",
            Format::Bvr3 => "Boardview Raw 3",
            Format::GenCad => "GenCAD",
            Format::Fz => "ASUS FZ",
            Format::KiCad => "KiCad",
            Format::Eagle => "Eagle",
            Format::Pads => "PADS ASCII",
            Format::HyperLynx => "HyperLynx",
            Format::Ipc2581 => "IPC-2581",
            Format::Allegro => "Allegro extract",
            Format::EasyEdaPro => "EasyEDA Pro",
            Format::Xzz => "XZZ PCB",
            Format::Tvw => "Teboview TVW",
            Format::Cae => "ASUS CAE",
            Format::Cst => "CST",
            Format::Altium => "Altium Designer",
            Format::AllegroBrd => "Allegro board",
        }
    }

    /// Extensions this format usually has, lower case without the dot.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Brd | Format::Brd2 => &["brd"],
            Format::Bdv => &["bdv"],
            Format::Bvr1 | Format::Bvr3 => &["bvr"],
            Format::GenCad => &["cad", "gcd"],
            Format::Fz => &["fz"],
            Format::KiCad => &["kicad_pcb"],
            Format::Eagle => &["brd"],
            Format::Pads => &["asc"],
            Format::HyperLynx => &["hyp"],
            Format::Ipc2581 => &["xml", "cvg", "zip"],
            Format::Allegro => &["alg", "txt"],
            Format::EasyEdaPro => &["epro"],
            Format::Xzz => &["pcb"],
            Format::Tvw => &["tvw"],
            Format::Cae => &["cae"],
            Format::Cst => &["cst"],
            Format::Altium => &["pcbdoc"],
            Format::AllegroBrd => &["brd"],
        }
    }

    /// Parses `bytes` as this format, with no options. Encrypted FZ and XZZ
    /// files need [`Format::parse_with`].
    pub fn parse(self, bytes: &[u8]) -> Result<Board, Error> {
        self.parse_with(bytes, &LoadOptions::default())
    }

    /// Parses `bytes` as this format.
    pub fn parse_with(self, bytes: &[u8], options: &LoadOptions) -> Result<Board, Error> {
        match self {
            Format::Brd => brd::parse(bytes),
            Format::Brd2 => brd2::parse(bytes),
            Format::Bdv => bdv::parse(bytes),
            Format::Bvr1 => bvr::parse_v1(bytes),
            Format::Bvr3 => bvr::parse_v3(bytes),
            Format::GenCad => gencad::parse(bytes),
            Format::Fz => fz::parse(bytes, options.fz_key.as_ref()),
            Format::KiCad => kicad::parse(bytes),
            Format::Eagle => eagle::parse(bytes),
            Format::Pads => pads::parse(bytes),
            Format::HyperLynx => hyperlynx::parse(bytes),
            Format::Ipc2581 => ipc2581::parse(bytes),
            Format::Allegro => allegro::parse(bytes),
            Format::EasyEdaPro => easyeda::parse(bytes),
            Format::Xzz => xzz::parse(bytes, options.xzz_key.as_ref()),
            Format::Tvw => tvw::parse(bytes),
            Format::Cst => cst::parse(bytes),
            Format::Altium => altium::parse(bytes),
            Format::AllegroBrd => allegro_brd::parse(bytes),
            Format::Cae => fz::parse(bytes, options.cae_key.as_ref()).map_err(|e| match e {
                Error::FzKeyRequired => Error::CaeKeyRequired,
                Error::FzKeyRejected => Error::CaeKeyRejected,
                e => e,
            }),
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
    /// An error from a handler that is not one of the built-in formats.
    #[error("{format}: {message}")]
    Handler { format: String, message: String },
    /// The file is an encrypted FZ file and no key was given.
    #[error("this FZ file is encrypted and needs a decryption key")]
    FzKeyRequired,
    /// The given key does not decrypt this FZ file.
    #[error("the FZ key does not decrypt this file")]
    FzKeyRejected,
    /// The file is an encrypted ASUS CAE file and no key was given.
    #[error("this CAE file is encrypted and needs a decryption key")]
    CaeKeyRequired,
    /// The given key does not decrypt this CAE file.
    #[error("the CAE key does not decrypt this file")]
    CaeKeyRejected,
    /// The file is an XZZ file with encrypted parts and no key was given.
    #[error("this XZZ file is encrypted and needs a decryption key")]
    XzzKeyRequired,
    /// The given key does not decrypt this XZZ file.
    #[error("the XZZ key does not decrypt this file")]
    XzzKeyRejected,
}

impl Error {
    pub(crate) fn invalid(format: Format, message: impl Into<String>) -> Error {
        Error::Invalid {
            format,
            message: message.into(),
        }
    }
}

/// Guesses the built-in format from the file contents.
pub fn detect(bytes: &[u8]) -> Option<Format> {
    Registry::builtin().detect(bytes)?.builtin()
}

/// A parsed board and the format it was read as.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The built-in format, or `None` for a handler added to a [`Registry`].
    pub format: Option<Format>,
    /// The handler's id (see [`FormatHandler::id`]).
    pub format_id: String,
    /// The handler's name, for people.
    pub format_name: String,
    pub board: Board,
}

/// Options for loading a board.
#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    /// Key for encrypted ASUS FZ files, supplied by the user.
    pub fz_key: Option<FzKey>,
    /// Key for encrypted ASUS CAE files (same layout as FZ, another key),
    /// supplied by the user.
    pub cae_key: Option<FzKey>,
    /// Key for the encrypted part blocks of XZZ files, supplied by the user.
    pub xzz_key: Option<XzzKey>,
}

/// Detects the format of `bytes` and parses it.
pub fn load(bytes: &[u8]) -> Result<Loaded, Error> {
    load_with(bytes, None, &LoadOptions::default())
}

/// Detects the format of `bytes` and parses it. `extension` (without the dot)
/// is only a fallback for files whose contents cannot be recognised, such as
/// encrypted FZ files.
pub fn load_with(
    bytes: &[u8],
    extension: Option<&str>,
    options: &LoadOptions,
) -> Result<Loaded, Error> {
    load_from(Registry::builtin(), bytes, extension, options)
}

/// Like [`load_with`], with the handlers of `registry`.
pub fn load_from(
    registry: &Registry,
    bytes: &[u8],
    extension: Option<&str>,
    options: &LoadOptions,
) -> Result<Loaded, Error> {
    let fz = || registry.for_format(Format::Fz);
    let cae = || registry.for_format(Format::Cae);
    let ext = extension.map(str::to_ascii_lowercase);
    let handler = registry
        .detect(bytes)
        .or_else(|| {
            // Encrypted FZ and CAE files look like noise: a key that
            // decrypts them, or else the extension, says which they are.
            let fits = |key: &Option<FzKey>| key.as_ref().is_some_and(|k| fz::key_fits(bytes, k));
            if fits(&options.fz_key) {
                fz()
            } else if fits(&options.cae_key) {
                cae()
            } else {
                match ext.as_deref() {
                    Some("fz") => fz(),
                    Some("cae") => cae(),
                    _ => None,
                }
            }
        })
        .ok_or(Error::UnknownFormat)?;
    let mut board = handler.parse(bytes, options)?;
    let invalid = |message: String| match handler.builtin() {
        Some(format) => Error::Invalid { format, message },
        None => Error::Handler {
            format: handler.name().to_string(),
            message,
        },
    };
    if board.parts.is_empty() && board.pins.is_empty() {
        return Err(invalid("file contains no parts or pins".into()));
    }
    sanity::check(&mut board).map_err(invalid)?;
    debug_assert_eq!(board.validate(), Ok(()));
    Ok(Loaded {
        format: handler.builtin(),
        format_id: handler.id().to_string(),
        format_name: handler.name().to_string(),
        board,
    })
}

/// Reads and parses a file from disk.
pub fn load_path(path: impl AsRef<Path>) -> Result<Loaded, Error> {
    load_path_with(path, &LoadOptions::default())
}

/// Reads and parses a file from disk with `options`.
pub fn load_path_with(path: impl AsRef<Path>, options: &LoadOptions) -> Result<Loaded, Error> {
    let path = path.as_ref();
    let ext = path.extension().and_then(|e| e.to_str());
    load_with(&read_board_file(path)?, ext, options)
}

/// The bytes to parse for a board file: the file itself, or the joined
/// sections when it is one of a set of loose ASUS `.asc` files (see
/// [`asc_set`]).
pub fn read_board_file(path: &Path) -> std::io::Result<Vec<u8>> {
    asc_set::bundle(path).unwrap_or_else(|| std::fs::read(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Truncated or corrupted input must give an error, never a panic.
    #[test]
    fn no_panics_on_damaged_input() {
        let samples: [&[u8]; 10] = [
            allegro::tests::SAMPLE.as_bytes(),
            ipc2581::tests::SAMPLE.as_bytes(),
            hyperlynx::tests::SAMPLE.as_bytes(),
            brd::tests::SAMPLE.as_bytes(),
            kicad::tests::SAMPLE.as_bytes(),
            eagle::tests::SAMPLE.as_bytes(),
            pads::tests::SAMPLE.as_bytes(),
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
    fn encrypted_fz_by_extension_or_key() {
        let key = fz::testutil::dummy_key();
        let mut file = fz::testutil::container(fz::tests::CONTENT, "");
        fz::encrypt(&mut file, &key);
        assert!(matches!(load(&file), Err(Error::UnknownFormat)));
        assert!(matches!(
            load_with(&file, Some("FZ"), &LoadOptions::default()),
            Err(Error::FzKeyRequired)
        ));
        let opts = LoadOptions {
            fz_key: Some(key),
            ..LoadOptions::default()
        };
        let loaded = load_with(&file, None, &opts).unwrap();
        assert_eq!(loaded.format, Some(Format::Fz));
        assert_eq!(loaded.board.summary().parts, 3);
    }

    #[test]
    fn encrypted_cae_by_extension_or_key() {
        let key = fz::testutil::dummy_key();
        let mut file = fz::testutil::container(fz::tests::CONTENT, "");
        fz::encrypt(&mut file, &key);
        assert!(matches!(
            load_with(&file, Some("cae"), &LoadOptions::default()),
            Err(Error::CaeKeyRequired)
        ));
        // A saved FZ key that does not fit is not offered for a CAE file.
        let other = LoadOptions {
            fz_key: Some(FzKey([7; fz::KEY_WORDS])),
            ..LoadOptions::default()
        };
        assert!(matches!(
            load_with(&file, Some("cae"), &other),
            Err(Error::CaeKeyRequired)
        ));
        let wrong = LoadOptions {
            cae_key: Some(FzKey([7; fz::KEY_WORDS])),
            ..LoadOptions::default()
        };
        assert!(matches!(
            load_with(&file, Some("CAE"), &wrong),
            Err(Error::CaeKeyRejected)
        ));
        let opts = LoadOptions {
            cae_key: Some(key),
            ..LoadOptions::default()
        };
        let loaded = load_with(&file, None, &opts).unwrap();
        assert_eq!(loaded.format, Some(Format::Cae));
        assert_eq!(loaded.format_name, "ASUS CAE");
        assert_eq!(loaded.board.summary().parts, 3);
    }

    #[test]
    fn detects_each_format() {
        assert_eq!(detect(brd::tests::SAMPLE.as_bytes()), Some(Format::Brd));
        assert_eq!(detect(b"BRDOUT: 0 0 0\nNETS: 0\n"), Some(Format::Brd2));
        assert_eq!(detect(kicad::tests::SAMPLE.as_bytes()), Some(Format::KiCad));
        assert_eq!(detect(eagle::tests::SAMPLE.as_bytes()), Some(Format::Eagle));
        assert_eq!(detect(pads::tests::SAMPLE.as_bytes()), Some(Format::Pads));
        assert_eq!(
            detect(hyperlynx::tests::SAMPLE.as_bytes()),
            Some(Format::HyperLynx)
        );
        let xzz = xzz::synth::sample(&xzz::synth::dummy_key(), 0);
        assert_eq!(detect(&xzz), Some(Format::Xzz));
        assert_eq!(detect(b"plain text"), None);
        assert!(matches!(load(b"plain text"), Err(Error::UnknownFormat)));
    }
}
