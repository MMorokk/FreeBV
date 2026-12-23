//! Notes v2 in the app: light markdown with `#tags`, photo thumbnails
//! (decoded on a background thread, with size limits), and the board's
//! notes list with search and tag filters.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use egui::text::LayoutJob;
use egui::{ColorImage, FontId, RichText, TextFormat, TextureHandle};
use freebv_store::{BlobId, Id, Note, Photo, Store, Target};

use crate::app::Action;

/// Largest photo file attached to a note.
pub const MAX_PHOTO_BYTES: u64 = 25 << 20;
/// Longest side of a thumbnail, in pixels.
const THUMB: u32 = 192;
/// Longest side of a photo in the viewer.
const FULL: u32 = 2048;

/// Decoded photos, by hash and size.
#[derive(Default)]
pub struct PhotoCache {
    tex: HashMap<(BlobId, u32), Option<TextureHandle>>,
    chan: Option<(Sender<Decoded>, Receiver<Decoded>)>,
    /// The photo shown large, if any.
    pub viewing: Option<(Photo, PathBuf)>,
}

type Decoded = ((BlobId, u32), Option<ColorImage>);

impl PhotoCache {
    /// The texture for a photo at `side` pixels, starting a decode the
    /// first time. `None` while decoding or when the file is unusable.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        photo: &Photo,
        path: &Path,
        side: u32,
    ) -> Option<TextureHandle> {
        let key = (photo.blob, side);
        if let Some(t) = self.tex.get(&key) {
            return t.clone();
        }
        self.tex.insert(key, None);
        let (tx, _) = self.chan.get_or_insert_with(channel);
        let tx = tx.clone();
        let path = path.to_path_buf();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((key, decode(&path, side)));
            ctx2.request_repaint();
        });
        None
    }

    /// Turns finished decodes into textures.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some((_, rx)) = &self.chan else { return };
        while let Ok((key, img)) = rx.try_recv() {
            let tex = img.map(|i| {
                ctx.load_texture(format!("photo-{}-{}", key.0, key.1), i, Default::default())
            });
            self.tex.insert(key, tex);
        }
    }

    /// The large photo viewer window.
    pub fn viewer(&mut self, ctx: &egui::Context) {
        let Some((photo, path)) = self.viewing.clone() else {
            return;
        };
        let mut open = true;
        let tex = self.get(ctx, &photo, &path, FULL);
        egui::Window::new(if photo.name.is_empty() {
            "Photo".to_string()
        } else {
            photo.name.clone()
        })
        .id(egui::Id::unique("photo-viewer"))
        .open(&mut open)
        .default_size([640.0, 480.0])
        .show(ctx, |ui| match tex {
            Some(t) => {
                let avail = ui.available_size();
                let s = t.size_vec2();
                let k = (avail.x / s.x).min(avail.y / s.y).min(1.0);
                ui.image((t.id(), s * k));
            }
            None => {
                ui.spinner();
            }
        });
        if !open {
            self.viewing = None;
        }
    }
}

/// Decodes an image file to at most `side` pixels on its longest side.
fn decode(path: &Path, side: u32) -> Option<ColorImage> {
    let img = crate::pictures::decode(&std::fs::read(path).ok()?).ok()?;
    let img = if img.width() > side || img.height() > side {
        img.thumbnail(side, side)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

/// Where a note's photo is on this computer.
pub fn photo_path(store: Option<&Store>, p: &Photo) -> Option<PathBuf> {
    store?.cached_blob(&p.blob, &p.name)
}

/// Shows a row of photo thumbnails; clicking one opens the viewer.
pub fn thumbnails(
    ui: &mut egui::Ui,
    cache: &mut PhotoCache,
    store: Option<&Store>,
    photos: &[Photo],
) {
    if photos.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for p in photos {
            match photo_path(store, p) {
                Some(path) => match cache.get(ui.ctx(), p, &path, THUMB) {
                    Some(t) => {
                        let s = t.size_vec2();
                        let k = 72.0 / s.x.max(s.y);
                        let r = ui
                            .add(egui::Image::new((t.id(), s * k)).sense(egui::Sense::click()))
                            .on_hover_text(&p.name);
                        if r.clicked() {
                            cache.viewing = Some((p.clone(), path));
                        }
                    }
                    None => {
                        ui.spinner();
                    }
                },
                None => {
                    ui.label(
                        RichText::new(format!("{} (missing)", p.name))
                            .small()
                            .weak(),
                    );
                }
            }
        }
    });
}

/// Lays out note text with light markdown: `# heading`, `- item`,
/// `**bold**`, and `#tags` coloured.
pub fn note_job(text: &str, ui: &egui::Ui, wrap: f32) -> LayoutJob {
    let v = ui.visuals();
    let base = FontId::proportional(13.0);
    let col = v.text_color();
    let tag_col = crate::theme::Theme::of(ui).tag;
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    for (li, line) in text.lines().enumerate() {
        if li > 0 {
            job.append("\n", 0.0, TextFormat::simple(base.clone(), col));
        }
        let (body, font, prefix) =
            if let Some(h) = line.strip_prefix("# ").or_else(|| line.strip_prefix("## ")) {
                (h, FontId::proportional(15.0), "")
            } else if let Some(b) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                (b, base.clone(), "•  ")
            } else {
                (line, base.clone(), "")
            };
        let heading = font.size > base.size;
        if !prefix.is_empty() {
            job.append(prefix, 0.0, TextFormat::simple(font.clone(), col));
        }
        // Split on ** for bold, then colour #tags.
        for (i, seg) in body.split("**").enumerate() {
            let bold = heading || i % 2 == 1;
            for w in seg.split_inclusive(' ') {
                let is_tag = w.starts_with('#')
                    && w.len() > 1
                    && w[1..].chars().next().is_some_and(char::is_alphabetic);
                let mut f = TextFormat::simple(font.clone(), if is_tag { tag_col } else { col });
                if bold {
                    f.color = if is_tag {
                        tag_col
                    } else {
                        v.strong_text_color()
                    };
                }
                job.append(w, 0.0, f);
            }
        }
    }
    job
}

/// State of the board's notes list.
#[derive(Debug, Default)]
pub struct NotesList {
    pub query: String,
    pub tag: Option<String>,
}

impl NotesList {
    /// True when `note` passes the search box and tag filter.
    pub fn matches(&self, note: &Note) -> bool {
        if let Some(t) = &self.tag {
            if !note.has_tag(t) {
                return false;
            }
        }
        let q = self.query.trim().to_lowercase();
        q.is_empty()
            || q.split_whitespace().all(|w| {
                note.text.to_lowercase().contains(w)
                    || note.target.label().to_lowercase().contains(w)
            })
    }

    /// The search box and tag chips.
    pub fn filters(&mut self, ui: &mut egui::Ui, tags: &[(String, usize)]) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search notes")
                    .desired_width(150.0),
            );
            if !self.query.is_empty() && ui.small_button("×").clicked() {
                self.query.clear();
            }
        });
        if !tags.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (t, n) in tags.iter().take(24) {
                    let on = self.tag.as_deref() == Some(t.as_str());
                    if ui.selectable_label(on, format!("#{t} {n}")).clicked() {
                        self.tag = if on { None } else { Some(t.clone()) };
                    }
                }
            });
        }
    }
}

/// `Part U7`, `Board`, `PDF page 31`.
pub fn target_title(t: &Target) -> String {
    match t {
        Target::Board => "Board".into(),
        Target::Pdf { page, .. } => format!("PDF page {}", page + 1),
        _ => {
            let k = t.kind();
            format!("{}{} {}", k[..1].to_uppercase(), &k[1..], t.label())
        }
    }
}

/// An "Add board note" button.
pub fn add_board_note(ui: &mut egui::Ui, acts: &mut Vec<Action>) {
    if ui
        .small_button("Add board note…")
        .on_hover_text("A note on the whole board, not one part")
        .clicked()
    {
        acts.push(Action::AddNote(Target::Board));
    }
}

/// Ids of notes whose target is a region of the PDF `doc`, with page and
/// rectangle fractions.
pub fn pdf_regions<'a>(
    notes: impl Iterator<Item = &'a Note>,
    doc: &BlobId,
) -> Vec<(Id, usize, [f32; 4], String)> {
    notes
        .filter_map(|n| match &n.target {
            Target::Pdf { doc: d, page, rect } if d == doc => {
                let first: String = n
                    .text
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(60)
                    .collect();
                Some((n.id, *page as usize, rect.fractions(), first))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_photos_are_shown_upright() {
        let p = std::env::temp_dir().join(format!("freebv-turned-{}.jpg", std::process::id()));
        std::fs::write(&p, crate::pictures::sideways()).unwrap();
        assert_eq!(decode(&p, 200).unwrap().size, [32, 64]);
        let _ = std::fs::remove_file(p);
    }
}
