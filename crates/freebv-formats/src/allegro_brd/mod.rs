//! Cadence Allegro binary boards (`.brd`), Allegro 16.0 to 23.
//!
//! Cadence does not publish the layout; it is known from open source work,
//! mainly the format notes and importer in KiCad (GPL-3.0-or-later). No
//! code was copied.
//!
//! The file is a dump of Allegro's own database: a header, a table of
//! strings, then thousands of blocks of about 60 types ([`file`]). Blocks
//! refer to each other by key and form linked lists. The size of most
//! blocks depends on the Allegro version, and a block's size is not
//! written down, so every type has to be known to get past it. An unknown
//! block or version is therefore an error, never a guess.
//!
//! [`board`] turns the blocks into a board. Coordinates are whole numbers
//! of a unit named in the header, with +Y up; angles are thousandths of a
//! degree, counter-clockwise. Pads are placed relative to their part;
//! everything else is absolute. Copper pours are read as poured
//! (the shapes on their net), not as drawn (class BOUNDARY).

mod board;
mod file;
#[cfg(test)]
pub(crate) mod tests;

use freebv_core::Board;

use crate::{Error, Format};

const F: Format = Format::AllegroBrd;

fn err(message: impl Into<String>) -> Error {
    Error::invalid(F, message)
}

/// True for Allegro databases of any version, including the ones [`parse`]
/// turns down with an explanation.
pub fn is_allegro_brd(bytes: &[u8]) -> bool {
    file::is_allegro(bytes)
}

pub fn parse(bytes: &[u8]) -> Result<Board, Error> {
    board::build(&file::File::read(bytes)?)
}
