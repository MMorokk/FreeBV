//! Overlays: shapes drawn over the board in board coordinates (mils), for
//! features and plugins that mark things without changing `render.rs`.
//!
//! Each [`Overlay`] fills a [`DrawList`] once per frame; the canvas paints
//! it on every visible side after the board. With no overlays registered
//! nothing is built or drawn.

use egui::{Color32, Stroke};
use freebv_core::{Point, Side};

use crate::camera::Xf;
use crate::render::Palette;
use crate::scene::Scene;

use super::AppEvent;

/// One shape. Sizes in mils unless the name says pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Line {
        a: Point,
        b: Point,
        width_px: f32,
        color: Color32,
    },
    Circle {
        center: Point,
        radius: f64,
        fill: Color32,
        stroke: Color32,
    },
    /// A closed polygon outline.
    Polygon {
        points: Vec<Point>,
        width_px: f32,
        color: Color32,
    },
    Text {
        at: Point,
        text: String,
        size_px: f32,
        color: Color32,
    },
    /// A label on a filled rounded box, a fixed size on screen, its
    /// bottom centre `lift_px` above `at`.
    Badge {
        at: Point,
        text: String,
        size_px: f32,
        lift_px: f32,
        fill: Color32,
        color: Color32,
    },
}

/// Shapes for one frame, each on a side (`None`: both sides).
#[derive(Debug, Clone, Default)]
pub struct DrawList {
    pub shapes: Vec<(Option<Side>, Shape)>,
}

impl DrawList {
    pub fn push(&mut self, side: Option<Side>, shape: Shape) {
        self.shapes.push((side, shape));
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// Paints the shapes for `side` with `xf`.
    pub fn paint(&self, painter: &egui::Painter, xf: &Xf, side: Side) {
        for (s, shape) in &self.shapes {
            if s.is_some_and(|s| s != side && s != Side::Both) {
                continue;
            }
            match shape {
                Shape::Line {
                    a,
                    b,
                    width_px,
                    color,
                } => {
                    painter.line_segment(
                        [xf.to_screen(*a), xf.to_screen(*b)],
                        Stroke::new(*width_px, *color),
                    );
                }
                Shape::Circle {
                    center,
                    radius,
                    fill,
                    stroke,
                } => {
                    let c = xf.to_screen(*center);
                    let r = xf.px(*radius);
                    painter.circle(c, r, *fill, Stroke::new(1.0, *stroke));
                }
                Shape::Polygon {
                    points,
                    width_px,
                    color,
                } => {
                    let pts: Vec<_> = points.iter().map(|p| xf.to_screen(*p)).collect();
                    painter.add(egui::Shape::closed_line(
                        pts,
                        Stroke::new(*width_px, *color),
                    ));
                }
                Shape::Text {
                    at,
                    text,
                    size_px,
                    color,
                } => {
                    painter.text(
                        xf.to_screen(*at),
                        egui::Align2::CENTER_CENTER,
                        text,
                        egui::FontId::proportional(*size_px),
                        *color,
                    );
                }
                Shape::Badge {
                    at,
                    text,
                    size_px,
                    lift_px,
                    fill,
                    color,
                } => {
                    let font = egui::FontId::proportional(*size_px);
                    let g = painter.layout_no_wrap(text.clone(), font, *color);
                    let pad = egui::vec2(*size_px * 0.4, *size_px * 0.15);
                    let size = g.size() + pad * 2.0;
                    let p = xf.to_screen(*at) - egui::vec2(0.0, *lift_px + size.y / 2.0);
                    let r = egui::Rect::from_center_size(p, size);
                    painter.rect_filled(r, size.y / 2.0, *fill);
                    painter.galley(r.min + pad, g, *color);
                }
            }
        }
    }
}

/// Something that draws over the board.
pub trait Overlay {
    /// Stable id, e.g. `"<plugin>/<overlay>"`.
    fn id(&self) -> &str;
    fn on_event(&mut self, _event: &AppEvent) {}
    /// Adds this frame's shapes, in the board palette's colours.
    fn draw(&self, scene: &Scene, pal: &Palette, out: &mut DrawList);
}

/// Registered overlays, drawn in registration order.
#[derive(Default)]
pub struct Overlays {
    list: Vec<Box<dyn Overlay>>,
}

impl Overlays {
    pub fn register(&mut self, o: Box<dyn Overlay>) {
        match self.list.iter().position(|x| x.id() == o.id()) {
            Some(i) => self.list[i] = o,
            None => self.list.push(o),
        }
    }

    pub fn unregister(&mut self, id: &str) {
        self.list.retain(|o| o.id() != id);
    }

    pub fn dispatch(&mut self, events: &[AppEvent]) {
        for o in &mut self.list {
            for e in events {
                o.on_event(e);
            }
        }
    }

    /// This frame's shapes, or `None` when there are no overlays.
    pub fn build(&self, scene: &Scene, pal: &Palette) -> Option<DrawList> {
        if self.list.is_empty() {
            return None;
        }
        let mut out = DrawList::default();
        for o in &self.list {
            o.draw(scene, pal, &mut out);
        }
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mark;
    impl Overlay for Mark {
        fn id(&self) -> &str {
            "test/mark"
        }
        fn draw(&self, _: &Scene, _: &Palette, out: &mut DrawList) {
            out.push(
                Some(Side::Top),
                Shape::Circle {
                    center: Point::new(0.0, 0.0),
                    radius: 10.0,
                    fill: Color32::TRANSPARENT,
                    stroke: Color32::RED,
                },
            );
        }
    }

    #[test]
    fn overlays_build_only_when_registered() {
        let mut b = freebv_core::BoardBuilder::new();
        b.add_part(freebv_core::PartSpec::new("R1", Side::Top));
        let scene = Scene::new(b.finish(), "t".into(), "test");
        let mut o = Overlays::default();
        let pal = Palette::dark();
        assert!(o.build(&scene, &pal).is_none());
        o.register(Box::new(Mark));
        o.register(Box::new(Mark));
        assert_eq!(o.build(&scene, &pal).unwrap().shapes.len(), 1);
    }
}
