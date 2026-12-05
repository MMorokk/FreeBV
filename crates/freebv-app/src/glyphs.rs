//! Board text drawn from cached glyphs.
//!
//! Board labels (part names, pin numbers, net names, silkscreen text) are
//! laid out at a handful of fixed sizes (see [`crate::render::text_step`])
//! and scaled. Letting egui lay out each label meant shaping it again
//! whenever the zoom crossed a size step, because egui only keeps a layout
//! that was used the frame before: on a big board a zoom step re-shaped
//! thousands of labels, and every frame still hashed every label to find
//! its layout. Here each character is laid out once per size and kept;
//! a label is its characters' quads placed side by side, all labels going
//! into one mesh.
//!
//! The quads point into egui's font atlas. When egui clears the atlas (it
//! does when it gets full, or when the text options change) the cache is
//! dropped and rebuilt.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::epaint::{Mesh, Vertex};
use egui::{Align2, Color32, FontId, Painter, Pos2, Vec2};

use crate::render::{board_family, text_step};

/// One character at one size: its quads (positions relative to the
/// character's top left, uv in atlas texels) and how far it advances.
#[derive(Debug, Clone, Default)]
struct Glyph {
    pos: Vec<Pos2>,
    uv: Vec<Pos2>,
    indices: Vec<u32>,
    advance: f32,
}

#[derive(Debug, Default)]
struct Cache {
    /// The atlas the quads point into: its fill and size when last seen,
    /// and the pixels per point. The fill only grows and the size only
    /// grows until egui starts a new atlas.
    fill: f32,
    atlas: [usize; 2],
    ppp: f32,
    /// egui starts a new atlas when these change (light and dark themes
    /// differ in them).
    options: Option<egui::epaint::text::TextOptions>,
    glyphs: HashMap<(char, u32), Arc<Glyph>>,
    /// Row height of each size.
    rows: HashMap<u32, f32>,
}

type Shared = Arc<Mutex<Cache>>;

/// Board text collected for one draw. Add labels with [`Self::add`], then
/// [`Self::flush`] them into the painter (labels added later sit on top).
pub struct TextBatch {
    ctx: egui::Context,
    cache: Shared,
    mesh: Mesh,
}

impl TextBatch {
    pub fn new(ctx: &egui::Context) -> TextBatch {
        let cache: Shared = ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Shared>(egui::Id::unique("freebv-board-glyphs"))
                .clone()
        });
        {
            let (fill, atlas, options) =
                ctx.fonts(|f| (f.font_atlas_fill_ratio(), f.font_image_size(), *f.options()));
            let ppp = ctx.pixels_per_point();
            let mut c = cache.lock().expect("glyph cache");
            let new_atlas = fill < c.fill || atlas[0] != c.atlas[0] || atlas[1] < c.atlas[1];
            if new_atlas || ppp != c.ppp || c.options != Some(options) {
                c.glyphs.clear();
                c.rows.clear();
                c.ppp = ppp;
            }
            c.fill = fill;
            c.atlas = atlas;
            c.options = Some(options);
        }
        TextBatch {
            ctx: ctx.clone(),
            cache,
            mesh: Mesh::default(),
        }
    }

    /// The glyphs of `text` at layout size `step`, and the row height.
    fn glyphs(&self, text: &str, step: f32) -> (Vec<Arc<Glyph>>, f32) {
        let key = step.to_bits();
        let mut c = self.cache.lock().expect("glyph cache");
        let mut out = Vec::with_capacity(text.len());
        for ch in text.chars() {
            if let Some(g) = c.glyphs.get(&(ch, key)) {
                out.push(g.clone());
                continue;
            }
            let galley = self.ctx.fonts_mut(|f| {
                f.layout(
                    ch.to_string(),
                    FontId::new(step, board_family()),
                    Color32::WHITE,
                    f32::INFINITY,
                )
            });
            let mut g = Glyph {
                advance: galley.size().x,
                ..Glyph::default()
            };
            for placed in &galley.rows {
                let mesh = &placed.row.visuals.mesh;
                let base = g.pos.len() as u32;
                for v in &mesh.vertices {
                    g.pos.push(v.pos + placed.pos.to_vec2());
                    g.uv.push(v.uv);
                }
                g.indices.extend(mesh.indices.iter().map(|i| i + base));
            }
            c.rows.entry(key).or_insert(galley.size().y);
            let g = Arc::new(g);
            c.glyphs.insert((ch, key), g.clone());
            out.push(g);
        }
        let row = c.rows.get(&key).copied().unwrap_or(step);
        (out, row)
    }

    /// Size on screen of `text` drawn `size` points tall.
    pub fn measure(&self, text: &str, size: f32) -> Vec2 {
        let step = text_step(size);
        let (glyphs, row) = self.glyphs(text, step);
        let w: f32 = glyphs.iter().map(|g| g.advance).sum();
        Vec2::new(w, row) * (size / step)
    }

    /// Adds `text`, `size` points tall, placed at `pos` by `anchor` and
    /// turned `angle` radians clockwise about `pos`. Returns its size.
    pub fn add(
        &mut self,
        text: &str,
        pos: Pos2,
        anchor: Align2,
        size: f32,
        angle: f32,
        color: Color32,
    ) -> Vec2 {
        let step = text_step(size);
        let scale = size / step;
        let (glyphs, row) = self.glyphs(text, step);
        let w: f32 = glyphs.iter().map(|g| g.advance).sum();
        let on_screen = Vec2::new(w, row) * scale;
        // Top left of the text before turning, relative to `pos`.
        let origin = anchor.anchor_size(Pos2::ZERO, on_screen).min.to_vec2();
        let rot = egui::emath::Rot2::from_angle(angle);
        let mut x = 0.0;
        for g in glyphs {
            let base = self.mesh.vertices.len() as u32;
            for (p, uv) in g.pos.iter().zip(&g.uv) {
                let local = origin + Vec2::new(p.x + x, p.y) * scale;
                self.mesh.vertices.push(Vertex {
                    pos: pos + rot * local,
                    uv: *uv,
                    color,
                });
            }
            self.mesh.indices.extend(g.indices.iter().map(|i| i + base));
            x += g.advance;
        }
        on_screen
    }

    /// Paints what was added so far and starts over.
    ///
    /// The text goes out as one galley built from the quads, not a plain
    /// mesh: egui turns atlas texels into texture coordinates when it
    /// tessellates, with the atlas size at the end of the frame, which may
    /// have grown since this text was added.
    pub fn flush(&mut self, painter: &Painter) {
        if self.mesh.is_empty() {
            return;
        }
        let mesh = std::mem::take(&mut self.mesh);
        // A galley to copy: its private parts don't matter here.
        let template = self.ctx.fonts_mut(|f| {
            f.layout(
                "x".to_owned(),
                FontId::new(12.0, board_family()),
                Color32::WHITE,
                f32::INFINITY,
            )
        });
        let Some(first) = template.rows.first() else {
            return;
        };
        let mut bounds = egui::Rect::NOTHING;
        for v in &mesh.vertices {
            bounds.extend_with(v.pos);
        }
        let mut row = (*first.row).clone();
        row.glyphs.clear();
        row.size = bounds.size();
        row.visuals = egui::epaint::text::RowVisuals {
            mesh,
            mesh_bounds: bounds,
            glyph_index_start: 0,
            // No glyph vertices: the vertex colours are kept as they are.
            glyph_vertex_range: 0..0,
        };
        let mut galley = (*template).clone();
        galley.num_vertices = row.visuals.mesh.vertices.len();
        galley.num_indices = row.visuals.mesh.indices.len();
        galley.rect = bounds;
        galley.mesh_bounds = bounds;
        galley.pixels_per_point = self.ctx.pixels_per_point();
        galley.rows = vec![egui::epaint::text::PlacedRow {
            pos: Pos2::ZERO,
            row: Arc::new(row),
            ends_with_newline: false,
        }];
        painter.add(egui::epaint::TextShape::new(
            Pos2::ZERO,
            Arc::new(galley),
            Color32::WHITE,
        ));
    }
}
