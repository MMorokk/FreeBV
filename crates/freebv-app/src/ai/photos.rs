//! Photos the user sends with a question.
//!
//! Each is turned upright, scaled to what the API keeps and written as a
//! new JPEG on a worker thread, so the place, camera and time stored in
//! the user's file never leave the computer. Nothing is sent before the
//! user asks the question.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use egui::{ColorImage, RichText, TextureHandle};
use freebv_ai::Photo;
use image::{DynamicImage, ImageDecoder};

use crate::servers_ui::Task;
use crate::theme::Theme;

/// File types that can be attached.
pub const PHOTO_TYPES: [&str; 3] = ["jpg", "jpeg", "png"];
/// Most photos in one question. Each costs up to about 4,800 tokens.
pub const MAX_PER_QUESTION: usize = 4;
/// Most photos in one chat: every question sends them all again.
pub const MAX_PER_CHAT: usize = 20;

/// Longest side of the small picture shown in the panel, in pixels.
const THUMB: u32 = 160;
const QUALITY: u8 = 85;

/// A photo as the panel shows it.
#[derive(Clone, PartialEq)]
pub struct Thumb {
    name: String,
    tex: TextureHandle,
}

impl std::fmt::Debug for Thumb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumb({:?})", self.name)
    }
}

impl Thumb {
    /// Draws it at most `side` points long.
    pub fn show(&self, ui: &mut egui::Ui, side: f32) -> egui::Response {
        let s = self.tex.size_vec2();
        let k = side / s.x.max(s.y).max(1.0);
        ui.add(egui::Image::new((self.tex.id(), s * k)).corner_radius(4.0))
            .on_hover_text(&self.name)
    }
}

/// A photo ready to send.
struct Ready {
    name: String,
    photo: Photo,
    small: ColorImage,
}

/// The photos waiting to go with the next question.
#[derive(Default)]
pub struct Tray {
    ready: Vec<Ready>,
    /// Made on first drawing, in step with `ready`.
    thumbs: Vec<Thumb>,
    loading: Vec<Option<Task<Result<Ready, String>>>>,
    problem: Option<String>,
}

impl Tray {
    pub fn len(&self) -> usize {
        self.ready.len() + self.loading.len()
    }

    pub fn loading(&self) -> bool {
        !self.loading.is_empty()
    }

    /// Reads the files, up to `room` of them; `why` says why no more.
    pub fn add_files(&mut self, ctx: &egui::Context, files: &[PathBuf], room: usize, why: &str) {
        self.problem = (files.len() > room).then(|| why.to_owned());
        for f in files.iter().take(room) {
            let f = f.clone();
            let t = Task::spawn(ctx, move || read_file(&f));
            self.loading.push(Some(t));
        }
    }

    /// Takes a picture from the clipboard.
    pub fn add_image(&mut self, ctx: &egui::Context, img: Arc<ColorImage>, room: usize, why: &str) {
        if room == 0 {
            self.problem = Some(why.to_owned());
            return;
        }
        self.problem = None;
        let t = Task::spawn(ctx, move || {
            let [w, h] = img.size;
            let px = img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]);
            image::RgbImage::from_raw(w as u32, h as u32, px.collect())
                .ok_or_else(|| "Could not read the pasted picture.".to_owned())
                .and_then(|i| prepare("Pasted picture".into(), i.into()))
        });
        self.loading.push(Some(t));
    }

    /// Takes photos that finished loading.
    pub fn poll(&mut self) {
        for t in &mut self.loading {
            match crate::servers_ui::poll(t) {
                Some(Ok(r)) => self.ready.push(r),
                Some(Err(e)) => self.problem = Some(e),
                None => {}
            }
        }
        self.loading.retain(Option::is_some);
    }

    fn sync_thumbs(&mut self, ctx: &egui::Context) {
        for r in self.ready.iter().skip(self.thumbs.len()) {
            self.thumbs.push(Thumb {
                name: r.name.clone(),
                tex: ctx.load_texture("ai-photo", r.small.clone(), egui::TextureOptions::LINEAR),
            });
        }
    }

    /// Hands over the photos for a question and starts afresh.
    pub fn take(&mut self, ctx: &egui::Context) -> Vec<(Photo, Thumb)> {
        self.sync_thumbs(ctx);
        self.problem = None;
        let photos = std::mem::take(&mut self.ready);
        let thumbs = std::mem::take(&mut self.thumbs);
        (photos.into_iter().map(|r| r.photo)).zip(thumbs).collect()
    }

    /// The row above the Ask button; nothing when there are no photos.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.sync_thumbs(ui.ctx());
        if let Some(p) = &self.problem {
            ui.label(RichText::new(p).small().color(Theme::of(ui).danger));
        }
        if self.len() == 0 {
            return;
        }
        let mut gone = None;
        ui.horizontal_wrapped(|ui| {
            for (i, t) in self.thumbs.iter().enumerate() {
                ui.vertical(|ui| {
                    t.show(ui, 56.0);
                    if ui.small_button("Remove").clicked() {
                        gone = Some(i);
                    }
                });
            }
            if self.loading() {
                ui.spinner();
            }
        });
        if let Some(i) = gone {
            self.ready.remove(i);
            self.thumbs.remove(i);
        }
    }
}

fn read_file(path: &Path) -> Result<Ready, String> {
    let name = (path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let fail = |e: String| format!("Could not read {name}: {e}");
    let size = std::fs::metadata(path)
        .map_err(|e| fail(e.to_string()))?
        .len();
    if size > crate::notes_ui::MAX_PHOTO_BYTES {
        return Err(fail("the file is larger than 25 MB".into()));
    }
    let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    let img = decode(&bytes).map_err(|e| fail(e.to_string()))?;
    prepare(name.clone(), img)
}

/// Decodes a picture and turns it the way its file says it was taken.
/// Huge dimensions are refused, so a crafted file can't use up memory.
fn decode(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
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

/// Scales and encodes a picture for sending.
fn prepare(name: String, img: DynamicImage) -> Result<Ready, String> {
    let (w, h) = freebv_ai::photo_size(img.width(), img.height());
    let img = if (w, h) == (img.width(), img.height()) {
        img
    } else {
        img.resize_exact(w, h, image::imageops::FilterType::Triangle)
    };
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
        .encode_image(&img.to_rgb8())
        .map_err(|e| format!("Could not prepare {name}: {e}"))?;
    let small = if w.max(h) > THUMB {
        img.thumbnail(THUMB, THUMB).to_rgb8()
    } else {
        img.to_rgb8()
    };
    Ok(Ready {
        name,
        photo: Photo::jpeg(base64::engine::general_purpose::STANDARD.encode(jpeg)),
        small: ColorImage::from_rgb(
            [small.width() as usize, small.height() as usize],
            small.as_raw(),
        ),
    })
}

#[cfg(test)]
impl Tray {
    /// Adds a picture at once.
    pub fn put(&mut self, name: &str, img: DynamicImage) {
        self.ready.push(prepare(name.into(), img).unwrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small JPEG, red on the left and blue on the right, whose EXIF
    /// block says it was taken sideways (orientation 6) and names a place.
    fn sideways() -> Vec<u8> {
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

    #[test]
    fn photos_are_upright_and_lose_their_details() {
        let src = sideways();
        assert!(src.windows(6).any(|w| w == b"SECRET"));
        let img = decode(&src).unwrap();
        assert_eq!((img.width(), img.height()), (32, 64));
        // Turned clockwise: the left (red) edge is now on top.
        assert!(img.to_rgb8().get_pixel(16, 4)[0] > 150);
        let r = prepare("a.jpg".into(), img).unwrap();
        let mut c = freebv_ai::Conversation::new();
        c.ask_with("q", &[r.photo]);
        let sent = c.messages()[0]["content"][0]["source"]["data"]
            .as_str()
            .unwrap();
        let sent = base64::engine::general_purpose::STANDARD
            .decode(sent)
            .unwrap();
        assert!(!sent.windows(4).any(|w| w == b"Exif" || w == b"SECR"));
        assert_eq!(decode(&sent).unwrap().height(), 64);
    }

    #[test]
    fn large_photos_shrink_and_bad_files_say_so() {
        let img = image::RgbImage::new(4032, 3024);
        let r = prepare("big".into(), img.into()).unwrap();
        assert_eq!(r.small.size[0], THUMB as usize);
        let dir = std::env::temp_dir().join(format!("freebv-ai-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("not-a-photo.jpg");
        std::fs::write(&p, b"hello").unwrap();
        let e = read_file(&p).err().unwrap();
        assert!(e.contains("not-a-photo.jpg"), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_tray_keeps_to_its_limits() {
        let ctx = egui::Context::default();
        let mut t = Tray::default();
        let none = [PathBuf::from("/nope/a.jpg"), PathBuf::from("/nope/b.jpg")];
        t.add_files(&ctx, &none, 1, "too many");
        assert_eq!((t.len(), t.problem.as_deref()), (1, Some("too many")));
        while t.loading() {
            t.poll();
            std::thread::yield_now();
        }
        // The file was not there: nothing to send, and the reason is shown.
        assert_eq!(t.len(), 0);
        assert!(t.problem.as_deref().unwrap().contains("a.jpg"));
        let white = Arc::new(ColorImage::filled([8, 8], egui::Color32::WHITE));
        t.add_image(&ctx, white.clone(), 0, "no room");
        assert_eq!((t.len(), t.problem.as_deref()), (0, Some("no room")));
        t.add_image(&ctx, white, 1, "");
        while t.loading() {
            t.poll();
            std::thread::yield_now();
        }
        assert_eq!(t.take(&ctx).len(), 1);
        assert_eq!(t.len(), 0);
    }
}
