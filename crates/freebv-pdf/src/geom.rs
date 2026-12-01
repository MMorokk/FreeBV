//! Page geometry. Everything is in PDF points (1/72 inch) with the origin
//! at the top left of the page and y growing downwards, which is what the
//! viewer draws in. pdfium's own bottom-left origin is converted on the way in.

/// An axis-aligned rectangle in page points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl PRect {
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> PRect {
        PRect { x0, y0, x1, y1 }
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn center(&self) -> (f32, f32) {
        ((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5)
    }

    pub fn union(&self, o: &PRect) -> PRect {
        PRect {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    pub fn intersect(&self, o: &PRect) -> Option<PRect> {
        let r = PRect {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        };
        (r.x1 > r.x0 && r.y1 > r.y0).then_some(r)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    pub fn expand(&self, by: f32) -> PRect {
        PRect {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }

    /// Distance from a point to the rectangle (0 inside).
    pub fn distance_to(&self, x: f32, y: f32) -> f32 {
        let dx = (self.x0 - x).max(0.0).max(x - self.x1);
        let dy = (self.y0 - y).max(0.0).max(y - self.y1);
        (dx * dx + dy * dy).sqrt()
    }

    /// Gap between two rectangles along x and y (0 where they overlap).
    pub fn gaps(&self, o: &PRect) -> (f32, f32) {
        let gx = (o.x0 - self.x1).max(self.x0 - o.x1).max(0.0);
        let gy = (o.y0 - self.y1).max(self.y0 - o.y1).max(0.0);
        (gx, gy)
    }
}

/// Size of one page in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSize {
    pub width: f32,
    pub height: f32,
}

impl PageSize {
    pub fn rect(&self) -> PRect {
        PRect::new(0.0, 0.0, self.width, self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_ops() {
        let a = PRect::new(0.0, 0.0, 10.0, 10.0);
        let b = PRect::new(5.0, 5.0, 20.0, 20.0);
        assert_eq!(a.intersect(&b), Some(PRect::new(5.0, 5.0, 10.0, 10.0)));
        assert_eq!(a.union(&b), PRect::new(0.0, 0.0, 20.0, 20.0));
        assert_eq!(a.gaps(&PRect::new(13.0, 2.0, 15.0, 4.0)), (3.0, 0.0));
        assert_eq!(a.distance_to(13.0, 14.0), 5.0);
        assert!(a.intersect(&PRect::new(11.0, 0.0, 12.0, 1.0)).is_none());
    }
}
