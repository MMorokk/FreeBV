//! Decoding photos the user adds, the right way up.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder};

/// Decodes a picture and turns it the way its file says it was taken
/// (phones store photos sideways with a note on how to turn them).
/// Huge dimensions are refused, so a crafted file can't use up memory.
pub fn decode(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut r = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(512 << 20);
    r.limits(limits);
    let mut d = r.into_decoder()?;
    let turn = d.orientation()?;
    let mut img = DynamicImage::from_decoder(d)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// A small JPEG, red on the left and blue on the right, whose EXIF
/// block says it was taken sideways (orientation 6) and names a place.
#[cfg(test)]
pub fn sideways() -> Vec<u8> {
    let img = image::RgbImage::from_fn(64, 32, |x, _| {
        image::Rgb(if x < 32 { [220, 0, 0] } else { [0, 0, 220] })
    });
    let mut j = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 95)
        .encode_image(&img)
        .unwrap();
    // TIFF header, one directory: orientation, and a description.
    let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x02".to_vec();
    exif.extend(b"\x01\x0e\0\x02\0\0\0\x0c\0\0\0\x26");
    exif.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0");
    exif.extend(b"\0\0\0\0SECRET PLACE");
    let mut out = j[..2].to_vec();
    out.extend([0xff, 0xe1]);
    out.extend((exif.len() as u16 + 2).to_be_bytes());
    out.extend(&exif);
    out.extend(&j[2..]);
    out
}
