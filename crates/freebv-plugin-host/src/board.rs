//! Board conversions between FreeBV's model and the plugin interface.

use freebv_core::{
    BoardBuilder, Mount, PadShape, PartSpec, PinSpec, Point, Side as CoreSide, ViaSpec,
};

use crate::bindings::freebv::plugin::types::{
    Board, BoxPad, PadShape as WPad, Part, Pin, Point as WPoint, Side, Via,
};

/// Most parts, pins or vias a plugin may return.
const MAX_ITEMS: usize = 4_000_000;
/// Coordinates beyond this many mils (about 250 m) are refused.
const MAX_COORD: f64 = 1.0e7;

fn side(s: CoreSide) -> Side {
    match s {
        CoreSide::Top => Side::Top,
        CoreSide::Bottom => Side::Bottom,
        CoreSide::Both => Side::Both,
    }
}

fn core_side(s: Side) -> CoreSide {
    match s {
        Side::Top => CoreSide::Top,
        Side::Bottom => CoreSide::Bottom,
        Side::Both => CoreSide::Both,
    }
}

fn pt(p: Point) -> WPoint {
    WPoint { x: p.x, y: p.y }
}

fn bx(width: f64, height: f64, rotation: f64) -> BoxPad {
    BoxPad {
        width,
        height,
        rotation,
    }
}

fn pad(s: &PadShape) -> WPad {
    match s {
        PadShape::Circle { radius } => WPad::Circle(*radius),
        PadShape::Rect {
            width,
            height,
            rotation,
        } => WPad::Rect(bx(*width, *height, *rotation)),
        PadShape::Oval {
            width,
            height,
            rotation,
        } => WPad::Oval(bx(*width, *height, *rotation)),
        PadShape::Octagon {
            width,
            height,
            rotation,
        } => WPad::Octagon(bx(*width, *height, *rotation)),
        PadShape::Polygon(p) => WPad::Polygon(p.iter().copied().map(pt).collect()),
    }
}

/// FreeBV's board as the plugin interface sees it.
pub(crate) fn to_wit(b: &freebv_core::Board) -> Board {
    let net = |n: Option<freebv_core::NetId>| n.map(|n| b.net(n).name.clone());
    Board {
        outline: (b.outline.iter())
            .map(|p| p.iter().copied().map(pt).collect())
            .collect(),
        parts: (b.parts.iter())
            .map(|p| Part {
                name: p.name.clone(),
                side: side(p.side),
                through_hole: p.mount == Mount::ThroughHole,
                origin: p.origin.map(pt),
                rotation: p.rotation,
                value: p.value.clone(),
                package: p.package.clone(),
                outline: p.outline.iter().copied().map(pt).collect(),
            })
            .collect(),
        pins: (b.pins.iter())
            .map(|p| Pin {
                part: p.part.0,
                number: p.number.clone(),
                name: p.name.clone(),
                position: pt(p.position),
                side: side(p.side),
                net: net(p.net),
                radius: p.radius,
                shape: p.shape.as_ref().map(pad),
                drill: p.drill,
            })
            .collect(),
        // The interface has no layers: a buried via would pass for one
        // through the board.
        vias: (b.vias.iter())
            .filter(|v| !v.is_buried())
            .map(|v| Via {
                position: pt(v.position),
                side: side(v.side),
                net: net(v.net),
                radius: v.radius,
                drill: v.drill,
            })
            .collect(),
    }
}

fn coord(v: f64) -> Result<f64, String> {
    if v.is_finite() && v.abs() <= MAX_COORD {
        Ok(v)
    } else {
        Err(format!("coordinate {v} is out of range"))
    }
}

fn size(v: Option<f64>) -> Result<Option<f64>, String> {
    match v {
        Some(v) if !(v.is_finite() && (0.0..=MAX_COORD).contains(&v)) => {
            Err(format!("size {v} is out of range"))
        }
        v => Ok(v),
    }
}

fn point(p: &WPoint) -> Result<Point, String> {
    Ok(Point::new(coord(p.x)?, coord(p.y)?))
}

fn points(p: &[WPoint]) -> Result<Vec<Point>, String> {
    p.iter().map(point).collect()
}

fn angle(v: f64) -> Result<f64, String> {
    if v.is_finite() {
        Ok(v.rem_euclid(360.0))
    } else {
        Err("angle is not a number".into())
    }
}

fn core_pad(s: &WPad) -> Result<PadShape, String> {
    let dims = |b: &BoxPad| -> Result<(f64, f64, f64), String> {
        Ok((
            size(Some(b.width))?.unwrap_or(0.0),
            size(Some(b.height))?.unwrap_or(0.0),
            angle(b.rotation)?,
        ))
    };
    Ok(match s {
        WPad::Circle(r) => PadShape::Circle {
            radius: size(Some(*r))?.unwrap_or(0.0),
        },
        WPad::Rect(b) => {
            let (width, height, rotation) = dims(b)?;
            PadShape::Rect {
                width,
                height,
                rotation,
            }
        }
        WPad::Oval(b) => {
            let (width, height, rotation) = dims(b)?;
            PadShape::Oval {
                width,
                height,
                rotation,
            }
        }
        WPad::Octagon(b) => {
            let (width, height, rotation) = dims(b)?;
            PadShape::Octagon {
                width,
                height,
                rotation,
            }
        }
        WPad::Polygon(p) => PadShape::Polygon(points(p)?),
    })
}

/// A plugin's board as FreeBV's model, checked: every number finite and in
/// range, every pin on a part that exists.
pub(crate) fn from_wit(b: &Board) -> Result<freebv_core::Board, String> {
    if b.parts.len() > MAX_ITEMS || b.pins.len() > MAX_ITEMS || b.vias.len() > MAX_ITEMS {
        return Err("board is too big".into());
    }
    if b.parts.is_empty() {
        return Err("board has no parts".into());
    }
    let mut bb = BoardBuilder::new();
    for p in &b.parts {
        let mut spec = PartSpec::new(p.name.clone(), core_side(p.side));
        spec.mount = if p.through_hole {
            Mount::ThroughHole
        } else {
            Mount::Smd
        };
        spec.origin = p.origin.as_ref().map(point).transpose()?;
        spec.rotation = p.rotation.map(angle).transpose()?;
        spec.value = p.value.clone();
        spec.package = p.package.clone();
        spec.outline = points(&p.outline)?;
        bb.add_part(spec);
    }
    for (i, p) in b.pins.iter().enumerate() {
        if p.part as usize >= b.parts.len() {
            return Err(format!("pin {i} names part {} that does not exist", p.part));
        }
        let shape = p.shape.as_ref().map(core_pad).transpose()?;
        let radius = match (size(p.radius)?, &shape) {
            (Some(r), _) => Some(r),
            (None, Some(s)) => Some(s.equivalent_radius()),
            (None, None) => None,
        };
        bb.add_pin(
            freebv_core::PartId(p.part),
            PinSpec {
                number: p.number.clone(),
                name: p.name.clone(),
                position: point(&p.position)?,
                side: Some(core_side(p.side)),
                net: p.net.clone(),
                radius,
                shape,
                drill: size(p.drill)?,
                probe: None,
            },
        );
    }
    for v in &b.vias {
        let mut spec = ViaSpec {
            position: point(&v.position)?,
            ..ViaSpec::default()
        };
        spec.side = Some(core_side(v.side));
        spec.net = v.net.clone();
        spec.radius = size(v.radius)?;
        spec.drill = size(v.drill)?;
        bb.add_via(spec);
    }
    for path in &b.outline {
        bb.add_outline_path(points(path)?);
    }
    Ok(bb.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut bb = BoardBuilder::new();
        let u1 = bb.add_part(PartSpec::new("U1", CoreSide::Top));
        let pin = PinSpec {
            number: "1".into(),
            position: Point::new(10.0, 20.0),
            net: Some("VCC".into()),
            shape: Some(PadShape::Rect {
                width: 10.0,
                height: 5.0,
                rotation: 90.0,
            }),
            ..PinSpec::default()
        };
        bb.add_pin(u1, pin);
        let board = bb.finish();
        let w = to_wit(&board);
        assert_eq!(w.pins[0].net.as_deref(), Some("VCC"));
        let back = from_wit(&w).unwrap();
        assert_eq!(back.parts[0].name, "U1");
        assert_eq!(back.pins[0].position, Point::new(10.0, 20.0));
        assert_eq!(back.net(back.pins[0].net.unwrap()).name, "VCC");
    }

    #[test]
    fn refuses_bad_numbers_and_parts() {
        let mut bb = BoardBuilder::new();
        let u1 = bb.add_part(PartSpec::new("U1", CoreSide::Top));
        bb.add_pin(u1, PinSpec::default());
        let good = to_wit(&bb.finish());
        let mut nan = good.clone();
        nan.pins[0].position.x = f64::NAN;
        assert!(from_wit(&nan).is_err());
        let mut far = good.clone();
        far.pins[0].part = 7;
        assert!(from_wit(&far).is_err());
        let mut neg = good.clone();
        neg.pins[0].radius = Some(-1.0);
        assert!(from_wit(&neg).is_err());
        let mut empty = good;
        empty.parts.clear();
        empty.pins.clear();
        assert!(from_wit(&empty).is_err());
    }
}
