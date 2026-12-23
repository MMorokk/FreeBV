//! SVG export of one board side, plus PNG encoding for screenshots.

use std::fmt::Write as _;

use egui::ColorImage;
use freebv_core::Side;

use crate::scene::{Scene, NAIL_RADIUS};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Writes `side` of the board as SVG, in mils, as seen from that side (the
/// bottom is mirrored, as when the board is turned over).
pub fn svg(scene: &Scene, side: Side) -> String {
    let b = scene.bounds.expanded(50.0);
    let board = &scene.board;
    let mirror = side == Side::Bottom;
    // Map board mils to SVG user units: y down, bottom mirrored in x.
    let tx = |x: f64| if mirror { b.max.x - x } else { x - b.min.x };
    let ty = |y: f64| b.max.y - y;
    let pts = |p: &[freebv_core::Point]| {
        p.iter()
            .map(|p| format!("{:.2},{:.2}", tx(p.x), ty(p.y)))
            .collect::<Vec<_>>()
            .join(" ")
    };

    let mut out = String::new();
    let _ = writeln!(
        out,
        r##"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="{w:.3}in" height="{h:.3}in" viewBox="0 0 {vw:.2} {vh:.2}">
<!-- {file}, {side} side, exported by FreeBV. Units are mils. -->
<rect width="100%" height="100%" fill="#ffffff"/>"##,
        w = b.width() / 1000.0,
        h = b.height() / 1000.0,
        vw = b.width(),
        vh = b.height(),
        file = esc(&scene.file_name()).replace("--", "- -"),
        side = if mirror { "bottom" } else { "top" },
    );

    out.push_str("<g id=\"outline\" fill=\"none\" stroke=\"#444\" stroke-width=\"6\">\n");
    for path in &board.outline {
        let _ = writeln!(out, r#"<polyline points="{}"/>"#, pts(path));
    }
    out.push_str("</g>\n<g id=\"parts\" fill=\"#e8e8f0\" stroke=\"#333\" stroke-width=\"3\">\n");
    for (i, part) in board.parts.iter().enumerate() {
        if !part.side.visible_from(side) {
            continue;
        }
        let info = &scene.parts[i];
        if info.outline.len() >= 2 {
            let _ = writeln!(
                out,
                r#"<polygon points="{}"><title>{}</title></polygon>"#,
                pts(&info.outline),
                esc(&part.name)
            );
        }
    }
    out.push_str("</g>\n<g id=\"pins\" stroke=\"none\">\n");
    for (i, pin) in board.pins.iter().enumerate() {
        if !pin.side.visible_from(side) {
            continue;
        }
        let color = if scene.is_nc(pin.net) {
            "#375fd7"
        } else if scene.is_ground(pin.net) {
            "#96969b"
        } else {
            "#c83232"
        };
        let net = board
            .pin_net_name(freebv_core::PinId(i as u32))
            .unwrap_or("");
        let title = format!(
            "<title>{}.{} {}</title>",
            esc(&board.part(pin.part).name),
            esc(&pin.number),
            esc(net)
        );
        if let Some(g) = &scene.pads[i] {
            let _ = writeln!(
                out,
                r#"<polygon points="{}" fill="{color}">{title}</polygon>"#,
                pts(&g.outline)
            );
        } else {
            let _ = writeln!(
                out,
                r#"<circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="{color}">{title}</circle>"#,
                tx(pin.position.x),
                ty(pin.position.y),
                scene.pin_radius[i],
            );
        }
    }
    for (i, via) in board.vias.iter().enumerate() {
        if via.side.visible_from(side) && !via.is_buried() {
            let _ = writeln!(
                out,
                r##"<circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="#a08c46"/>"##,
                tx(via.position.x),
                ty(via.position.y),
                scene.via_radius[i],
            );
        }
    }
    for nail in &board.nails {
        if nail.side.visible_from(side) {
            let _ = writeln!(
                out,
                r##"<circle cx="{:.2}" cy="{:.2}" r="{NAIL_RADIUS}" fill="#2aa0b8"/>"##,
                tx(nail.position.x),
                ty(nail.position.y),
            );
        }
    }
    out.push_str("</g>\n<g id=\"silkscreen\" fill=\"none\" stroke=\"#555\" stroke-width=\"5\">\n");
    for silk in &board.silkscreen {
        if !silk.side.visible_from(side) {
            continue;
        }
        match &silk.kind {
            freebv_core::SilkKind::Path(p) => {
                let _ = writeln!(out, r#"<polyline points="{}"/>"#, pts(p));
            }
            freebv_core::SilkKind::Circle { center, radius } => {
                let _ = writeln!(
                    out,
                    r#"<circle cx="{:.2}" cy="{:.2}" r="{radius:.2}"/>"#,
                    tx(center.x),
                    ty(center.y)
                );
            }
            // Texts are left out: part names are written below.
            freebv_core::SilkKind::Text(_) => {}
        }
    }
    out.push_str("</g>\n<g id=\"names\" font-family=\"sans-serif\" text-anchor=\"middle\" dominant-baseline=\"central\" fill=\"#000\">\n");
    for (i, part) in board.parts.iter().enumerate() {
        if !part.side.visible_from(side) {
            continue;
        }
        let r = scene.parts[i].bounds;
        let size = (r.width() / (part.name.len().max(2) as f64 * 0.62))
            .min(r.height() * 0.45)
            .clamp(8.0, 80.0);
        let c = r.center();
        let _ = writeln!(
            out,
            r#"<text x="{:.2}" y="{:.2}" font-size="{size:.1}">{}</text>"#,
            tx(c.x),
            ty(c.y),
            esc(&part.name)
        );
    }
    out.push_str("</g>\n</svg>\n");
    out
}

/// Encodes an egui screenshot as PNG.
pub fn png(image: &ColorImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut bytes, image.size[0] as u32, image.size[1] as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        let data: Vec<u8> = image
            .pixels
            .iter()
            .flat_map(|c| c.to_srgba_unmultiplied())
            .collect();
        w.write_image_data(&data).map_err(|e| e.to_string())?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec, Point};

    #[test]
    fn svg_has_parts_and_escapes() {
        let mut b = BoardBuilder::new();
        let p = b.add_part(PartSpec::new("R<1>", Side::Top));
        b.add_pin(p, PinSpec::at(Point::new(0.0, 0.0)).net("A&B"));
        b.add_pin(p, PinSpec::at(Point::new(100.0, 0.0)).net("GND"));
        let scene = Scene::new(
            b.finish(),
            "x.brd".into(),
            freebv_formats::Format::Brd.name(),
        );
        let s = svg(&scene, Side::Top);
        assert!(s.contains("R&lt;1&gt;"));
        assert!(s.contains("A&amp;B"));
        assert_eq!(s.matches("<circle").count(), 2);
        assert!(svg(&scene, Side::Bottom).matches("<circle").count() == 0);
    }

    #[test]
    fn png_round_trip_header() {
        let img = ColorImage::new([3, 2], vec![egui::Color32::RED; 6]);
        let bytes = png(&img).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
    }
}
