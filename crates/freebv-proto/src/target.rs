//! What a note or reading is attached to.

use serde::{Deserialize, Serialize};

use crate::BlobId;

/// A rectangle on a PDF page, in ten-thousandths of the page's width and
/// height from its top-left corner (0 to 10 000). Independent of zoom and
/// rendering resolution, and exact, so targets can be compared and sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PdfRect {
    pub x0: u16,
    pub y0: u16,
    pub x1: u16,
    pub y1: u16,
}

impl PdfRect {
    pub const FULL: u16 = 10_000;

    /// A rectangle from two corners given as fractions of the page (any
    /// order, clamped to the page).
    pub fn from_fractions(a: [f32; 2], b: [f32; 2]) -> PdfRect {
        let q = |v: f32| (v.clamp(0.0, 1.0) * Self::FULL as f32).round() as u16;
        PdfRect {
            x0: q(a[0].min(b[0])),
            y0: q(a[1].min(b[1])),
            x1: q(a[0].max(b[0])),
            y1: q(a[1].max(b[1])),
        }
    }

    /// `[x0, y0, x1, y1]` as fractions of the page.
    pub fn fractions(&self) -> [f32; 4] {
        let f = |v: u16| v.min(Self::FULL) as f32 / Self::FULL as f32;
        [f(self.x0), f(self.y0), f(self.x1), f(self.y1)]
    }
}

/// What a note or a reading is attached to. Board items are named, not
/// indexed, so records survive a parser change that reorders the board.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
    Part {
        part: String,
    },
    Pin {
        part: String,
        pin: String,
    },
    Net {
        net: String,
    },
    /// The whole board.
    Board,
    /// A region of a PDF page; `page` counts from 0.
    Pdf {
        doc: BlobId,
        page: u32,
        rect: PdfRect,
    },
}

impl Target {
    pub fn part(part: impl Into<String>) -> Target {
        Target::Part { part: part.into() }
    }

    pub fn pin(part: impl Into<String>, pin: impl Into<String>) -> Target {
        Target::Pin {
            part: part.into(),
            pin: pin.into(),
        }
    }

    pub fn net(net: impl Into<String>) -> Target {
        Target::Net { net: net.into() }
    }

    /// Short display name: `U7`, `U7.12`, `PP3V3_S5`, `board`,
    /// `page 31`.
    pub fn label(&self) -> String {
        match self {
            Target::Part { part } => part.clone(),
            Target::Pin { part, pin } => format!("{part}.{pin}"),
            Target::Net { net } => net.clone(),
            Target::Board => "board".into(),
            Target::Pdf { page, .. } => format!("page {}", page + 1),
        }
    }

    /// `part`, `pin`, `net`, `board` or `pdf`.
    pub fn kind(&self) -> &'static str {
        match self {
            Target::Part { .. } => "part",
            Target::Pin { .. } => "pin",
            Target::Net { .. } => "net",
            Target::Board => "board",
            Target::Pdf { .. } => "pdf",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shapes() {
        let j = serde_json::to_string(&Target::pin("U1", "3")).unwrap();
        assert_eq!(j, r#"{"kind":"pin","part":"U1","pin":"3"}"#);
        assert_eq!(
            serde_json::to_string(&Target::Board).unwrap(),
            r#"{"kind":"board"}"#
        );
        let t = Target::Pdf {
            doc: BlobId::of(b"pdf"),
            page: 30,
            rect: PdfRect::from_fractions([0.5, 0.9], [0.25, 0.1]),
        };
        let j = serde_json::to_string(&t).unwrap();
        assert!(
            j.contains(r#""rect":{"x0":2500,"y0":1000,"x1":5000,"y1":9000}"#),
            "{j}"
        );
        assert_eq!(serde_json::from_str::<Target>(&j).unwrap(), t);
        assert_eq!(t.label(), "page 31");
    }

    #[test]
    fn rect_clamps() {
        let r = PdfRect::from_fractions([-1.0, 0.0], [2.0, f32::NAN]);
        assert_eq!((r.x0, r.x1), (0, 10_000));
        assert!(r.fractions().iter().all(|v| (0.0..=1.0).contains(v)));
    }
}
