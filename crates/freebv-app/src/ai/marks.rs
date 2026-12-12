//! What AI help draws on the board: marks on parts, nets and pins, each
//! with a tone and an optional short label, and the target of the current
//! walkthrough step. The panel changes [`Marks`]; [`MarksOverlay`] paints
//! them through the app's overlay registry, like a plugin would.

use std::cell::RefCell;
use std::rc::Rc;

use freebv_core::{NetId, PartId, PinId, Point, Side};
use serde::Deserialize;

use crate::ext::overlay::{DrawList, Overlay, Shape};
use crate::ext::AppEvent;
use crate::render::Palette;
use crate::scene::Scene;

/// Most marks kept at once; older ones go first.
pub const MAX_MARKS: usize = 40;
/// Most pins drawn for one marked net (ground nets have thousands).
const MAX_NET_PINS: usize = 400;
/// Longest label, in characters.
pub const MAX_LABEL: usize = 32;

/// What a mark means, which sets its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// "Look here" (the default).
    Focus,
    /// Checked and fine.
    Good,
    /// Suspect or faulty.
    Bad,
    /// Context: related, for reference.
    Info,
}

impl Tone {
    pub fn color(self, pal: &Palette) -> egui::Color32 {
        match self {
            Tone::Focus => pal.marker,
            Tone::Good => pal.reading_good,
            Tone::Bad => pal.reading_bad,
            Tone::Info => pal.part_highlight,
        }
    }
}

/// A thing on the board, by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Part(PartId),
    Net(NetId),
    Pin(PinId),
}

impl Target {
    /// Its name as the user would write it: `U7`, `PP3V3`, `U7 pin 3`.
    pub fn name(self, scene: &Scene) -> String {
        let b = &scene.board;
        match self {
            Target::Part(p) => b.part(p).name.clone(),
            Target::Net(n) => b.net(n).name.clone(),
            Target::Pin(p) => {
                let pin = b.pin(p);
                format!("{} pin {}", b.part(pin.part).name, pin.number)
            }
        }
    }

    /// Still on this board (ids from another board are ignored).
    fn valid(self, scene: &Scene) -> bool {
        let b = &scene.board;
        match self {
            Target::Part(p) => p.index() < b.parts.len(),
            Target::Net(n) => n.index() < b.nets.len(),
            Target::Pin(p) => p.index() < b.pins.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub target: Target,
    pub tone: Tone,
    pub label: Option<String>,
}

/// Everything AI help shows on the board now.
#[derive(Debug, Default, PartialEq)]
pub struct Marks {
    pub list: Vec<Mark>,
    /// The current walkthrough step: its number and target.
    pub step: Option<(usize, Target)>,
}

impl Marks {
    /// Adds a mark, replacing one on the same target.
    pub fn add(&mut self, m: Mark) {
        self.list.retain(|x| x.target != m.target);
        self.list.push(m);
        if self.list.len() > MAX_MARKS {
            self.list.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.step = None;
    }
}

pub type SharedMarks = Rc<RefCell<Marks>>;

/// Paints [`Marks`] over the board.
pub struct MarksOverlay(pub SharedMarks);

pub const OVERLAY_ID: &str = "ai-help/marks";

impl Overlay for MarksOverlay {
    fn id(&self) -> &str {
        OVERLAY_ID
    }

    /// Marks name things on one board; another board has other ids.
    fn on_event(&mut self, event: &AppEvent) {
        if matches!(
            event,
            AppEvent::BoardOpened { .. } | AppEvent::BoardClosed { .. }
        ) {
            self.0.borrow_mut().clear();
        }
    }

    fn draw(&self, scene: &Scene, pal: &Palette, out: &mut DrawList) {
        let marks = self.0.borrow();
        for m in &marks.list {
            draw_target(
                scene,
                m.target,
                m.tone.color(pal),
                m.label.as_deref(),
                pal,
                out,
            );
        }
        if let Some((n, t)) = marks.step {
            let label = format!("Step {n}");
            draw_target(scene, t, pal.marker, Some(&label), pal, out);
        }
    }
}

fn ring(out: &mut DrawList, side: Side, center: Point, radius: f64, color: egui::Color32) {
    out.push(
        Some(side),
        Shape::Circle {
            center,
            radius,
            fill: color.gamma_multiply(0.25),
            stroke: color,
        },
    );
}

fn badge(
    out: &mut DrawList,
    side: Side,
    at: Point,
    lift_px: f32,
    text: &str,
    fill: egui::Color32,
    pal: &Palette,
) {
    out.push(
        Some(side),
        Shape::Badge {
            at,
            text: text.to_owned(),
            size_px: 12.0,
            lift_px,
            fill,
            color: pal.background,
        },
    );
}

fn draw_target(
    scene: &Scene,
    t: Target,
    color: egui::Color32,
    label: Option<&str>,
    pal: &Palette,
    out: &mut DrawList,
) {
    if !t.valid(scene) {
        return;
    }
    let b = &scene.board;
    match t {
        Target::Part(p) => {
            let Some(r) = scene.parts.get(p.index()).map(|i| i.bounds) else {
                return;
            };
            let side = b.part(p).side;
            let r = r.expanded(scene.max_pin_radius.max(10.0));
            out.push(
                Some(side),
                Shape::Polygon {
                    points: r.to_path(),
                    width_px: 3.0,
                    color,
                },
            );
            if let Some(l) = label {
                badge(out, side, r.center(), 16.0, l, color, pal);
            }
        }
        Target::Pin(p) => {
            let pin = b.pin(p);
            let r = scene.pin_radius.get(p.index()).copied().unwrap_or(10.0);
            ring(out, pin.side, pin.position, (r * 2.0).max(12.0), color);
            if let Some(l) = label {
                badge(out, pin.side, pin.position, 10.0, l, color, pal);
            }
        }
        Target::Net(n) => {
            let net = b.net(n);
            for &p in net.pins.iter().take(MAX_NET_PINS) {
                let pin = b.pin(p);
                let r = scene.pin_radius.get(p.index()).copied().unwrap_or(10.0);
                ring(out, pin.side, pin.position, (r * 1.6).max(8.0), color);
            }
            if let (Some(l), Some(&first)) = (label, net.pins.first()) {
                let pin = b.pin(first);
                badge(out, pin.side, pin.position, 10.0, l, color, pal);
            }
        }
    }
}
