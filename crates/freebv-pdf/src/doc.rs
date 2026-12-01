//! An open schematic: page sizes, text extraction and rendering.

use std::path::{Path, PathBuf};

use pdfium_render::prelude::*;

use crate::geom::{PRect, PageSize};
use crate::text::{PageText, TextChar, TextIndex};
use crate::PdfError;

/// The largest bitmap side we ask pdfium for.
pub const MAX_RENDER_SIDE: u32 = 8192;

/// How to draw a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    /// Swap light and dark (white paper becomes black).
    pub invert: bool,
    /// Smooth text, line art and images.
    pub antialias: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            invert: false,
            antialias: true,
        }
    }
}

/// An RGBA image, rows top to bottom, not premultiplied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Maps unrotated PDF user space to our top-left page points, taking the
/// page's /Rotate and media box offset into account.
#[derive(Debug, Clone, Copy)]
struct PageXf {
    o: (f32, f32),
    ax: (f32, f32),
    ay: (f32, f32),
}

impl PageXf {
    const SCALE: f32 = 16.0;

    fn for_page(page: &PdfPage<'_>) -> Result<PageXf, PdfError> {
        let cfg = PdfRenderConfig::new().scale_page_by_factor(Self::SCALE);
        let map = |x: f32, y: f32| -> Result<(f32, f32), PdfError> {
            let (px, py) = page.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &cfg)?;
            Ok((px as f32 / Self::SCALE, py as f32 / Self::SCALE))
        };
        let o = map(0.0, 0.0)?;
        let x = map(1000.0, 0.0)?;
        let y = map(0.0, 1000.0)?;
        Ok(PageXf {
            o,
            ax: ((x.0 - o.0) / 1000.0, (x.1 - o.1) / 1000.0),
            ay: ((y.0 - o.0) / 1000.0, (y.1 - o.1) / 1000.0),
        })
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.o.0 + self.ax.0 * x + self.ay.0 * y,
            self.o.1 + self.ax.1 * x + self.ay.1 * y,
        )
    }

    fn vector(&self, x: f32, y: f32) -> (f32, f32) {
        (self.ax.0 * x + self.ay.0 * y, self.ax.1 * x + self.ay.1 * y)
    }

    fn rect(&self, r: &PdfRect) -> PRect {
        let (l, b, rt, t) = (
            r.left().value,
            r.bottom().value,
            r.right().value,
            r.top().value,
        );
        let a = self.point(l, b);
        let c = self.point(rt, t);
        PRect::new(a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1))
    }
}

/// An open PDF.
pub struct Document {
    doc: PdfDocument<'static>,
    pub path: PathBuf,
    pub pages: Vec<PageSize>,
}

impl Document {
    pub fn open(path: &Path) -> Result<Document, PdfError> {
        let pdfium = crate::engine::engine()?;
        let doc = pdfium.load_pdf_from_file(path, None)?;
        let mut pages = Vec::new();
        for p in doc.pages().iter() {
            pages.push(PageSize {
                width: p.width().value,
                height: p.height().value,
            });
        }
        Ok(Document {
            doc,
            path: path.to_path_buf(),
            pages,
        })
    }

    /// Words on page `index`.
    pub fn page_text(&self, index: usize) -> Result<PageText, PdfError> {
        let page = self.page(index)?;
        let xf = PageXf::for_page(&page)?;
        let text = page.text()?;
        let mut chars = Vec::new();
        for c in text.chars().iter() {
            let ch = c.unicode_char().unwrap_or(' ');
            if ch.is_whitespace() {
                chars.push(TextChar {
                    ch: ' ',
                    rect: PRect::default(),
                    loose: PRect::default(),
                    vertical: false,
                });
                continue;
            }
            let rect = c.tight_bounds().map(|r| xf.rect(&r)).unwrap_or_default();
            let loose = c.loose_bounds().map(|r| xf.rect(&r)).unwrap_or(rect);
            // The char's angle is in unrotated page space; add the page's
            // own rotation by mapping a unit vector.
            let a = c.angle_radians().unwrap_or(0.0);
            let (dx, dy) = xf.vector(a.cos(), a.sin());
            chars.push(TextChar {
                ch,
                rect,
                loose,
                vertical: dy.abs() > dx.abs(),
            });
        }
        Ok(PageText::from_chars(chars))
    }

    /// Words on every page.
    pub fn text_index(&self) -> Result<TextIndex, PdfError> {
        let mut pages = Vec::with_capacity(self.pages.len());
        for i in 0..self.pages.len() {
            pages.push(self.page_text(i)?);
        }
        Ok(TextIndex { pages })
    }

    fn page(&self, index: usize) -> Result<PdfPage<'_>, PdfError> {
        let i = PdfPageIndex::try_from(index).map_err(|_| PdfError::NoPage(index))?;
        self.doc.pages().get(i).map_err(|_| PdfError::NoPage(index))
    }

    /// Renders `region` (page points) of page `index` at `scale` pixels per
    /// point. The region is clipped to the page; the image covers exactly
    /// the clipped region, which is returned with it.
    pub fn render(
        &self,
        index: usize,
        region: PRect,
        scale: f32,
        opts: RenderOptions,
    ) -> Result<(Image, PRect), PdfError> {
        let size = *self.pages.get(index).ok_or(PdfError::NoPage(index))?;
        let region = region
            .intersect(&size.rect())
            .ok_or(PdfError::EmptyRegion)?;
        let scale = scale.max(0.01);
        let w = ((region.width() * scale).ceil() as u32).clamp(1, MAX_RENDER_SIDE);
        let h = ((region.height() * scale).ceil() as u32).clamp(1, MAX_RENDER_SIDE);
        // The region actually covered after clamping.
        let region = PRect::new(
            region.x0,
            region.y0,
            region.x0 + w as f32 / scale,
            region.y0 + h as f32 / scale,
        );
        let page = self.page(index)?;
        // Shift the page so the region's corner lands on the bitmap's.
        // This goes through the render matrix: pdfium-render ignores
        // `set_origin` when form data is off, which drew the page's top
        // left corner instead of the region (a blank view when zoomed in).
        let cfg = PdfRenderConfig::new()
            .translate(PdfPoints::new(-region.x0), PdfPoints::new(-region.y0))?
            .scale_page_by_factor(scale)
            .set_clear_color(PdfColor::WHITE)
            .clear_before_rendering(true)
            .render_annotations(true)
            .render_form_data(false)
            .set_text_smoothing(opts.antialias)
            .set_path_smoothing(opts.antialias)
            .set_image_smoothing(opts.antialias);
        let mut bmp = PdfBitmap::empty(w as Pixels, h as Pixels, PdfBitmapFormat::BGRA)?;
        page.render_into_bitmap_with_config(&mut bmp, &cfg)?;
        let mut rgba = bmp.as_rgba_bytes();
        for px in rgba.as_chunks_mut::<4>().0 {
            // Pages are opaque paper; pdfium leaves alpha at 0 in places.
            px[3] = 255;
            if opts.invert {
                px[0] = 255 - px[0];
                px[1] = 255 - px[1];
                px[2] = 255 - px[2];
            }
        }
        Ok((
            Image {
                width: w,
                height: h,
                rgba,
            },
            region,
        ))
    }

    /// Renders the whole page so its larger side is about `max_side` pixels.
    pub fn render_page(
        &self,
        index: usize,
        max_side: u32,
        opts: RenderOptions,
    ) -> Result<(Image, PRect), PdfError> {
        let size = *self.pages.get(index).ok_or(PdfError::NoPage(index))?;
        let scale = max_side as f32 / size.width.max(size.height).max(1.0);
        self.render(index, size.rect(), scale, opts)
    }
}
