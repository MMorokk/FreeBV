//! A small CPU rasterizer for egui output, so tests can take screenshots of
//! the whole UI without a GPU or a display. Test-only.

use std::collections::HashMap;

use egui::epaint::{textures::TexturesDelta, ClippedPrimitive, Primitive, TextureId};
use egui::{Color32, ColorImage};

/// Keeps the textures egui has uploaded so far.
#[derive(Default)]
pub struct Textures {
    map: HashMap<TextureId, ColorImage>,
}

impl Textures {
    pub fn apply(&mut self, delta: &TexturesDelta) {
        for (id, deltas) in &delta.set {
            for d in deltas {
                let egui::ImageData::Color(img) = &d.image;
                match d.pos {
                    None => {
                        self.map.insert(*id, ColorImage::clone(img));
                    }
                    Some([x0, y0]) => {
                        let Some(tex) = self.map.get_mut(id) else {
                            continue;
                        };
                        let [w, h] = img.size;
                        for y in 0..h {
                            for x in 0..w {
                                let (tx, ty) = (x0 + x, y0 + y);
                                if tx < tex.size[0] && ty < tex.size[1] {
                                    tex.pixels[ty * tex.size[0] + tx] = img.pixels[y * w + x];
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn sample(&self, id: TextureId, u: f32, v: f32) -> [f32; 4] {
        let Some(t) = self.map.get(&id) else {
            return [1.0; 4];
        };
        let [w, h] = t.size;
        // Bilinear, in texel space.
        let fx = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
        let px = |x: usize, y: usize| t.pixels[y * w + x].to_array();
        let mut out = [0.0; 4];
        let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
        for i in 0..4 {
            let top = a[i] as f32 * (1.0 - ax) + b[i] as f32 * ax;
            let bot = c[i] as f32 * (1.0 - ax) + d[i] as f32 * ax;
            out[i] = (top * (1.0 - ay) + bot * ay) / 255.0;
        }
        out
    }
}

/// Rasterizes `prims` into a `size` pixel image (premultiplied blending in
/// gamma space, like egui's own renderers).
pub fn render(
    prims: &[ClippedPrimitive],
    tex: &Textures,
    size: [usize; 2],
    ppp: f32,
    clear: Color32,
) -> ColorImage {
    let [w, h] = size;
    let c = clear.to_array();
    let mut buf: Vec<[f32; 4]> = vec![
        [
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            1.0
        ];
        w * h
    ];
    for prim in prims {
        let Primitive::Mesh(mesh) = &prim.primitive else {
            continue;
        };
        let clip = prim.clip_rect;
        let cx0 = ((clip.min.x * ppp).floor().max(0.0) as usize).min(w);
        let cy0 = ((clip.min.y * ppp).floor().max(0.0) as usize).min(h);
        let cx1 = ((clip.max.x * ppp).ceil().max(0.0) as usize).min(w);
        let cy1 = ((clip.max.y * ppp).ceil().max(0.0) as usize).min(h);
        if cx0 >= cx1 || cy0 >= cy1 {
            continue;
        }
        for tri in mesh.indices.as_chunks::<3>().0 {
            let v = [
                &mesh.vertices[tri[0] as usize],
                &mesh.vertices[tri[1] as usize],
                &mesh.vertices[tri[2] as usize],
            ];
            let p: [(f32, f32); 3] = std::array::from_fn(|i| (v[i].pos.x * ppp, v[i].pos.y * ppp));
            let area =
                (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
            if area.abs() < 1e-9 {
                continue;
            }
            let minx = p
                .iter()
                .map(|q| q.0)
                .fold(f32::MAX, f32::min)
                .floor()
                .max(cx0 as f32) as usize;
            let maxx = p
                .iter()
                .map(|q| q.0)
                .fold(f32::MIN, f32::max)
                .ceil()
                .min(cx1 as f32) as usize;
            let miny = p
                .iter()
                .map(|q| q.1)
                .fold(f32::MAX, f32::min)
                .floor()
                .max(cy0 as f32) as usize;
            let maxy = p
                .iter()
                .map(|q| q.1)
                .fold(f32::MIN, f32::max)
                .ceil()
                .min(cy1 as f32) as usize;
            let col: [[f32; 4]; 3] = std::array::from_fn(|i| {
                let a = v[i].color.to_array();
                std::array::from_fn(|k| a[k] as f32 / 255.0)
            });
            for y in miny..maxy {
                let py = y as f32 + 0.5;
                for x in minx..maxx {
                    let px = x as f32 + 0.5;
                    let e = |a: (f32, f32), b: (f32, f32)| {
                        (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0)
                    };
                    let w0 = e(p[1], p[2]) / area;
                    let w1 = e(p[2], p[0]) / area;
                    let w2 = e(p[0], p[1]) / area;
                    if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                        continue;
                    }
                    let u = w0 * v[0].uv.x + w1 * v[1].uv.x + w2 * v[2].uv.x;
                    let vv = w0 * v[0].uv.y + w1 * v[1].uv.y + w2 * v[2].uv.y;
                    let t = tex.sample(mesh.texture_id, u, vv);
                    let mut s = [0.0f32; 4];
                    for k in 0..4 {
                        s[k] = (w0 * col[0][k] + w1 * col[1][k] + w2 * col[2][k]) * t[k];
                    }
                    let d = &mut buf[y * w + x];
                    for k in 0..4 {
                        d[k] = s[k] + d[k] * (1.0 - s[3]);
                    }
                }
            }
        }
    }
    let pixels = buf
        .into_iter()
        .map(|p| {
            let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            Color32::from_rgb(q(p[0]), q(p[1]), q(p[2]))
        })
        .collect();
    ColorImage::new(size, pixels)
}

/// Saves `img` as a PNG.
pub fn save(img: &ColorImage, path: &std::path::Path) {
    let bytes = crate::export::png(img).expect("encode png");
    std::fs::write(path, bytes).expect("write png");
}
