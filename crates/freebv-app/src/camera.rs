//! Board to screen transform: pan, zoom, quarter-turn rotation, mirroring
//! and the side being looked at.

use egui::{Pos2, Rect as ScreenRect, Vec2};
use freebv_core::{Point, Rect, Side};

/// What part of the board is shown and how. Shared by both halves of the
/// butterfly view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Board point at the middle of the viewport, in mils.
    pub center: Point,
    /// Screen pixels per mil.
    pub scale: f64,
    /// Quarter turns counter-clockwise, 0 to 3.
    pub rotation: u8,
    /// Mirror the view left-right without changing side.
    pub mirror: bool,
    /// The side facing the viewer in single-side view.
    pub side: Side,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            center: Point::default(),
            scale: 0.2,
            rotation: 0,
            mirror: false,
            side: Side::Top,
        }
    }
}

/// A camera applied to one viewport rectangle and one board side.
#[derive(Debug, Clone, Copy)]
pub struct Xf {
    pub cam: Camera,
    pub side: Side,
    pub viewport: ScreenRect,
}

impl Xf {
    pub fn new(cam: Camera, side: Side, viewport: ScreenRect) -> Xf {
        Xf {
            cam,
            side,
            viewport,
        }
    }

    /// Looking at the bottom flips the board around its vertical axis.
    pub fn mirrored(&self) -> bool {
        self.cam.mirror ^ (self.side == Side::Bottom)
    }

    /// Board-space vector to view-space vector (before scaling; +y up).
    fn forward(&self, mut x: f64, mut y: f64) -> (f64, f64) {
        if self.mirrored() {
            x = -x;
        }
        for _ in 0..self.cam.rotation % 4 {
            (x, y) = (-y, x);
        }
        (x, y)
    }

    fn backward(&self, mut x: f64, mut y: f64) -> (f64, f64) {
        for _ in 0..self.cam.rotation % 4 {
            (x, y) = (y, -x);
        }
        if self.mirrored() {
            x = -x;
        }
        (x, y)
    }

    pub fn to_screen(self, p: Point) -> Pos2 {
        let (x, y) = self.forward(p.x - self.cam.center.x, p.y - self.cam.center.y);
        let c = self.viewport.center();
        Pos2::new(
            c.x + (x * self.cam.scale) as f32,
            c.y - (y * self.cam.scale) as f32,
        )
    }

    pub fn to_board(self, s: Pos2) -> Point {
        let c = self.viewport.center();
        let x = (s.x - c.x) as f64 / self.cam.scale;
        let y = -(s.y - c.y) as f64 / self.cam.scale;
        let (x, y) = self.backward(x, y);
        Point::new(x + self.cam.center.x, y + self.cam.center.y)
    }

    /// Length in mils to pixels.
    pub fn px(&self, mils: f64) -> f32 {
        (mils * self.cam.scale) as f32
    }

    /// Board rectangle covering the whole viewport.
    pub fn visible_board_rect(&self) -> Rect {
        let v = self.viewport;
        Rect::from_points(
            [
                v.left_top(),
                v.right_top(),
                v.left_bottom(),
                v.right_bottom(),
            ]
            .map(|p| self.to_board(p)),
        )
        .expect("four points")
    }
}

impl Camera {
    /// Moves the camera so that board point `b` lands on screen point `s`.
    pub fn pin_point(&mut self, side: Side, viewport: ScreenRect, b: Point, s: Pos2) {
        let xf = Xf::new(
            Camera {
                center: Point::default(),
                ..*self
            },
            side,
            viewport,
        );
        let at = xf.to_board(s);
        self.center = Point::new(b.x - at.x, b.y - at.y);
    }

    /// Zooms by `factor` keeping the board point under `anchor` still.
    pub fn zoom_at(&mut self, factor: f64, side: Side, viewport: ScreenRect, anchor: Pos2) {
        let b = Xf::new(*self, side, viewport).to_board(anchor);
        self.scale = (self.scale * factor).clamp(1e-4, 500.0);
        self.pin_point(side, viewport, b, anchor);
    }

    /// Pans by a screen-space delta.
    pub fn pan_pixels(&mut self, side: Side, viewport: ScreenRect, delta: Vec2) {
        let xf = Xf::new(*self, side, viewport);
        let c = viewport.center();
        let b = xf.to_board(c);
        self.pin_point(side, viewport, b, c + delta);
    }

    /// Fits `r` (board mils) into `viewport` with a small margin.
    pub fn fit(&mut self, r: Rect, viewport: ScreenRect) {
        let (mut w, mut h) = (r.width().max(1.0), r.height().max(1.0));
        if self.rotation % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        let sx = viewport.width() as f64 / w;
        let sy = viewport.height() as f64 / h;
        self.scale = (sx.min(sy) * 0.92).clamp(1e-4, 500.0);
        self.center = r.center();
    }

    /// Rotates by quarter turns, keeping the board point under `anchor`
    /// still.
    pub fn rotate(&mut self, quarter_turns: i32, side: Side, viewport: ScreenRect, anchor: Pos2) {
        let b = Xf::new(*self, side, viewport).to_board(anchor);
        self.rotation = (self.rotation as i32 + quarter_turns).rem_euclid(4) as u8;
        self.pin_point(side, viewport, b, anchor);
    }

    /// Shows the other side. The board point under `anchor` stays put, as if
    /// the board were turned over around that spot.
    pub fn flip_side(&mut self, viewport: ScreenRect, anchor: Pos2) {
        let b = Xf::new(*self, self.side, viewport).to_board(anchor);
        self.side = self.side.flipped();
        self.pin_point(self.side, viewport, b, anchor);
    }

    /// Turns the board over around its horizontal axis: other side, rotated
    /// half a turn.
    pub fn flip_vertical(&mut self, viewport: ScreenRect, anchor: Pos2) {
        let b = Xf::new(*self, self.side, viewport).to_board(anchor);
        self.side = self.side.flipped();
        self.rotation = (self.rotation + 2) % 4;
        self.pin_point(self.side, viewport, b, anchor);
    }

    /// Mirrors the view, keeping the board point under `anchor` still in
    /// `viewport`, which shows `side`.
    pub fn toggle_mirror(&mut self, side: Side, viewport: ScreenRect, anchor: Pos2) {
        let b = Xf::new(*self, side, viewport).to_board(anchor);
        self.mirror = !self.mirror;
        self.pin_point(side, viewport, b, anchor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp() -> ScreenRect {
        ScreenRect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(800.0, 600.0))
    }

    #[test]
    fn round_trip_every_orientation() {
        for rotation in 0..4 {
            for mirror in [false, true] {
                for side in [Side::Top, Side::Bottom] {
                    let cam = Camera {
                        center: Point::new(123.0, -45.0),
                        scale: 0.37,
                        rotation,
                        mirror,
                        side,
                    };
                    let xf = Xf::new(cam, side, vp());
                    let p = Point::new(900.0, 310.0);
                    let back = xf.to_board(xf.to_screen(p));
                    assert!(back.distance(p) < 1e-3, "{rotation} {mirror} {side:?}");
                }
            }
        }
    }

    #[test]
    fn top_view_has_y_up() {
        let cam = Camera {
            scale: 1.0,
            ..Camera::default()
        };
        let xf = Xf::new(cam, Side::Top, vp());
        let a = xf.to_screen(Point::new(0.0, 0.0));
        let b = xf.to_screen(Point::new(10.0, 10.0));
        assert!(b.x > a.x && b.y < a.y);
        // Bottom view mirrors x.
        let xf = Xf::new(cam, Side::Bottom, vp());
        assert!(xf.to_screen(Point::new(10.0, 0.0)).x < xf.to_screen(Point::default()).x);
    }

    #[test]
    fn zoom_keeps_anchor() {
        let mut cam = Camera::default();
        let anchor = Pos2::new(100.0, 400.0);
        let before = Xf::new(cam, Side::Top, vp()).to_board(anchor);
        cam.zoom_at(2.5, Side::Top, vp(), anchor);
        let after = Xf::new(cam, Side::Top, vp()).to_board(anchor);
        assert!(before.distance(after) < 1e-6);
        cam.flip_side(vp(), anchor);
        let flipped = Xf::new(cam, cam.side, vp()).to_board(anchor);
        assert!(before.distance(flipped) < 1e-6);
        cam.rotate(1, cam.side, vp(), anchor);
        let rotated = Xf::new(cam, cam.side, vp()).to_board(anchor);
        assert!(before.distance(rotated) < 1e-6);
    }

    #[test]
    fn fit_contains_rect() {
        let mut cam = Camera {
            rotation: 1,
            ..Camera::default()
        };
        let r = Rect {
            min: Point::new(0.0, 0.0),
            max: Point::new(4000.0, 1000.0),
        };
        cam.fit(r, vp());
        let xf = Xf::new(cam, Side::Top, vp());
        for p in r.to_path() {
            assert!(vp().contains(xf.to_screen(p)));
        }
    }
}
