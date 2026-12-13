//! Shared data formats of FreeBV and FreeBV_SRV.
//!
//! Everything here is plain data with a stable JSON form, so the app's
//! local files, `.fbvpack` exports and the server's API all use the same
//! records:
//!
//! - [`Id`]: a ULID, the id of every note, reading, reading set and device.
//! - [`BlobId`]: the BLAKE3-256 hash of a file's original bytes, the id of
//!   every boardview, PDF and photo.
//! - [`Note`], [`Reading`], [`ReadingSet`]: what a technician records on a
//!   board, each with [`Meta`] (author, times, delete tombstone) so copies
//!   edited apart can be [merged](merge).
//! - [`Device`]: one product with any number of boardviews and PDFs.
//! - [`BoardRecords`]: the notes and readings of one boardview, the unit
//!   that is exported, imported and synced.
//!
//! The crate does no I/O on its own. With the `pack` feature, [`pack`]
//! reads and writes `.fbvpack` files from any reader or writer.

pub mod blob;
pub mod device;
pub mod id;
pub mod merge;
pub mod note;
#[cfg(feature = "pack")]
pub mod pack;
pub mod reading;
pub mod records;
pub mod target;
mod time;

pub use blob::{BlobHasher, BlobId};
pub use device::safe_file_name;
pub use device::{Device, DeviceFile, FileKind, Licence};
pub use id::Id;
pub use merge::{merge, Meta, Record};
pub use note::{ext_key, extract_tags, ExtError, Note, Photo, MAX_EXT_BYTES};
pub use reading::{
    deviation, deviation_within, parse_reading, Deviation, Lead, PowerState, Quantity, Reading,
    ReadingSet, SetKind, Source, Tolerance,
};
pub use records::BoardRecords;
pub use target::{PdfRect, Target};
pub use time::{format_utc, now_ms};
