//! Photos sent along with a question.

use serde_json::{json, Value};

/// Longest side worth sending, in pixels, and most 28 x 28 pixel patches
/// (one token each). The API scales larger pictures down to both itself,
/// so more would only cost upload time.
pub const MAX_PHOTO_SIDE: u32 = 2576;
pub const MAX_PHOTO_TOKENS: u32 = 4784;

/// About how many tokens a picture of this size costs.
pub fn photo_tokens(width: u32, height: u32) -> u32 {
    width.div_ceil(28).saturating_mul(height.div_ceil(28))
}

/// The size to scale a picture to before sending it; its own size when it
/// is small enough.
pub fn photo_size(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let area = f64::from(MAX_PHOTO_TOKENS) * 28.0 * 28.0;
    let mut k = (f64::from(MAX_PHOTO_SIDE) / w.max(h))
        .min((area / (w * h)).sqrt())
        .min(1.0);
    loop {
        let size = (((w * k) as u32).max(1), ((h * k) as u32).max(1));
        // Part patches count whole, so the area alone can be just over.
        if photo_tokens(size.0, size.1) <= MAX_PHOTO_TOKENS {
            return size;
        }
        k *= 0.995;
    }
}

/// A JPEG, base64-encoded. The app makes it from the user's file: turned
/// upright, scaled down and written anew, so nothing else that was in the
/// file (place, camera, time) goes along.
#[derive(Clone, PartialEq, Eq)]
pub struct Photo {
    data: String,
}

impl Photo {
    /// `base64` is standard base64 without line breaks.
    pub fn jpeg(base64: String) -> Photo {
        Photo { data: base64 }
    }

    /// The Messages API content block.
    pub(crate) fn block(&self) -> Value {
        json!({
            "type": "image",
            "source": {"type": "base64", "media_type": "image/jpeg", "data": self.data},
        })
    }
}

impl std::fmt::Debug for Photo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Photo({} bytes of base64)", self.data.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_what_the_api_keeps() {
        assert_eq!(photo_size(800, 600), (800, 600));
        assert_eq!(photo_tokens(1000, 1000), 1296);
        for (w, h) in [
            (4032, 3024),
            (3024, 4032),
            (9000, 100),
            (3840, 2160),
            (1, 1),
        ] {
            let (a, b) = photo_size(w, h);
            assert!(a.max(b) <= MAX_PHOTO_SIDE, "{a}x{b}");
            assert!(photo_tokens(a, b) <= MAX_PHOTO_TOKENS, "{a}x{b}");
            // Same shape, and no smaller than it has to be.
            if w > 3000 && h > 2000 {
                assert!((f64::from(a) / f64::from(b) - f64::from(w) / f64::from(h)).abs() < 0.01);
                assert!(photo_tokens(a, b) > MAX_PHOTO_TOKENS * 9 / 10);
            }
        }
    }
}
