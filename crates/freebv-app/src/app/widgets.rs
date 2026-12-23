//! Free helpers shared by the app's panels and windows.

use super::*;

/// The notes on `target`, each word-wrapped with an Edit button. (Add
/// Note… is in the section's action row.)
pub(super) fn notes_block(
    ui: &mut egui::Ui,
    notes: &Notes,
    photos: &mut crate::notes_ui::PhotoCache,
    target: Target,
    acts: &mut Vec<Action>,
) {
    for n in notes.state.notes_on(&target) {
        egui::Frame::group(ui.style())
            .fill(ui.visuals().faint_bg_color)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let job = crate::notes_ui::note_job(&n.text, ui, ui.available_width());
                ui.label(job);
                crate::notes_ui::thumbnails(ui, photos, notes.store.as_ref(), &n.photos);
                if ui.small_button("Edit").clicked() {
                    acts.push(Action::EditNote(n.id));
                }
            });
    }
}

/// The Inspector's row of actions for one selected thing, right under its
/// name: every section has its actions in the same place.
pub(super) fn action_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        add(ui);
    });
}

/// The Schematic button of an action row: off until a PDF is open.
pub(super) fn schematic_button(ui: &mut egui::Ui, has_sch: bool, what: &str) -> bool {
    ui.add_enabled(has_sch, egui::Button::new("Schematic").small())
        .on_hover_text(format!("Find this {what} in the schematic"))
        .on_disabled_hover_text("Open a schematic first (Schematic > Open PDF)")
        .clicked()
}

/// One line about the item under the pointer, for the status bar.
pub(super) fn hover_summary(scene: &Scene, item: Item) -> String {
    let b = &scene.board;
    let net = |n: Option<NetId>| n.map(|n| b.net(n).name.as_str()).unwrap_or("not connected");
    match item {
        Item::Pin(pin) => {
            let p = b.pin(pin);
            let mut s = format!("{}.{}", b.part(p.part).name, p.number);
            if let Some(name) = p.name.as_ref().filter(|n| **n != p.number) {
                s.push_str(&format!(" ({name})"));
            }
            s.push_str(&format!("  ·  {}", net(p.net)));
            s
        }
        Item::Part(id) => {
            let part = b.part(id);
            match &part.value {
                Some(v) => format!("{}  {}", part.name, v),
                None => part.name.clone(),
            }
        }
        Item::Via(i) => format!("Via  ·  {}", net(b.vias[i].net)),
        Item::Nail(i) => format!(
            "Test point {}  ·  {}",
            b.nails[i].probe,
            net(b.nails[i].net)
        ),
    }
}

pub(super) fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// What the user can do about a load error.
pub(super) fn error_hint(path: &Path, err: &str) -> String {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let formats: Vec<&str> = freebv_formats::Registry::builtin()
        .handlers()
        .map(|h| h.name())
        .collect();
    let later = match ext.as_str() {
        "kicad_pcb" => Some("KiCad"),
        "asc" => Some("PADS ASCII"),
        "hyp" => Some("HyperLynx"),
        "epro" => Some("EasyEDA Pro"),
        "cad" | "brd" | "bvr" | "bdv" | "fz" => None,
        _ => None,
    };
    if err.starts_with("unrecognised") {
        match later {
            Some(f) => format!(
                "{f} files are not supported yet. FreeBV reads {}.",
                formats.join(", ")
            ),
            None => format!(
                "This does not look like a boardview file FreeBV knows. It reads {}.",
                formats.join(", ")
            ),
        }
    } else if err.starts_with("could not read") {
        "Check that the file still exists and that you can read it.".into()
    } else {
        "The file may be damaged, or written by an exporter FreeBV does not handle yet. \
         If other viewers open it, please report it with the file."
            .into()
    }
}

/// A label that copies its text when clicked.
pub(super) fn copy_label(ui: &mut egui::Ui, text: &str, acts: &mut Vec<Action>) {
    let r = ui
        .add(egui::Label::new(RichText::new(text).monospace()).sense(Sense::click()))
        .on_hover_text("Click to copy");
    if r.clicked() {
        acts.push(Action::Copy(text.to_string()));
    }
}

/// Short text for a pad shape, sizes in mm.
pub(super) fn pad_description(shape: &freebv_core::PadShape) -> String {
    use freebv_core::PadShape;
    let mm = |v: f64| v * 0.0254;
    match *shape {
        PadShape::Circle { radius } => format!("round, {:.2} mm", mm(radius * 2.0)),
        PadShape::Rect { width, height, .. } => {
            format!("rectangle, {:.2} x {:.2} mm", mm(width), mm(height))
        }
        PadShape::Oval { width, height, .. } => {
            format!("oval, {:.2} x {:.2} mm", mm(width), mm(height))
        }
        PadShape::Octagon { width, height, .. } => {
            format!("octagon, {:.2} x {:.2} mm", mm(width), mm(height))
        }
        PadShape::Polygon(ref pts) => {
            let r = freebv_core::Rect::from_points(pts.iter().copied());
            match r {
                Some(r) => format!("custom, {:.2} x {:.2} mm", mm(r.width()), mm(r.height())),
                None => "custom".into(),
            }
        }
    }
}

pub(super) fn item_tooltip(ui: &mut egui::Ui, scene: &Scene, item: Item, notes: &Notes) {
    item_details(ui, scene, item);
    let mut targets: Vec<Target> = crate::notes::target_of(scene, item).into_iter().collect();
    let net = match item {
        Item::Pin(p) => scene.board.pin(p).net,
        _ => None,
    };
    if let Some(n) = net {
        targets.push(Target::net(&scene.board.net(n).name));
    }
    for t in targets {
        for (_, text) in notes.on(&t) {
            ui.separator();
            ui.label(
                RichText::new(format!("Note on {} {}", t.kind(), t.label()))
                    .small()
                    .strong(),
            );
            ui.set_max_width(320.0);
            ui.label(text);
        }
    }
}

pub(super) fn item_details(ui: &mut egui::Ui, scene: &Scene, item: Item) {
    let b = &scene.board;
    match item {
        Item::Pin(pin) => {
            let p = b.pin(pin);
            let part = b.part(p.part);
            ui.strong(format!("{}.{}", part.name, p.number));
            if let Some(n) = &p.name {
                ui.label(format!("Pin name: {n}"));
            }
            ui.label(format!(
                "Net: {}",
                b.pin_net_name(pin).unwrap_or("not connected")
            ));
            if let Some(net) = p.net {
                let n = b.net(net).pins.len();
                ui.label(if n == 1 {
                    "Only pin on this net".to_string()
                } else {
                    format!("{n} pins on this net")
                });
            }
            if let Some(probe) = p.probe {
                ui.label(format!("Probe: {probe}"));
            }
            if let Some(d) = p.diode {
                ui.label(format!("Diode (file): {}", crate::diode::text(d)));
            }
            if let Some(shape) = &p.shape {
                ui.label(format!("Pad: {}", pad_description(shape)));
            }
            if let Some(d) = p.drill {
                ui.label(format!("Drill: {:.1} mil ({:.2} mm)", d, d * 0.0254));
            }
            if let Some(v) = &part.value {
                ui.label(format!("Part value: {v}"));
            }
        }
        Item::Part(id) => {
            let part = b.part(id);
            ui.strong(&part.name);
            if let Some(v) = &part.value {
                ui.label(v);
            }
            if let Some(p) = &part.package {
                ui.label(format!("Package: {p}"));
            }
            ui.label(format!("{} pins, {:?} side", part.pins.len(), part.side));
        }
        Item::Via(i) => {
            let v = &b.vias[i];
            ui.strong("Via");
            ui.label(format!(
                "Net: {}",
                v.net
                    .map(|id| b.net(id).name.as_str())
                    .unwrap_or("not connected")
            ));
            if let Some((from, to)) = v.layers {
                let name = |l: freebv_core::CopperLayer| match l {
                    freebv_core::CopperLayer::Top => "top".to_owned(),
                    freebv_core::CopperLayer::Bottom => "bottom".to_owned(),
                    freebv_core::CopperLayer::Inner(n) => format!("inner {n}"),
                };
                ui.label(format!("Layers: {} to {}", name(from), name(to)));
            }
            if let Some(d) = v.drill {
                ui.label(format!("Drill: {:.1} mil ({:.2} mm)", d, d * 0.0254));
            }
        }
        Item::Nail(i) => {
            let n = &b.nails[i];
            ui.strong(format!("Test point {}", n.probe));
            ui.label(format!(
                "Net: {}",
                n.net
                    .map(|id| b.net(id).name.as_str())
                    .unwrap_or("not connected")
            ));
        }
    }
}

pub(super) fn context_menu(
    ui: &mut egui::Ui,
    scene: &Scene,
    target: Option<Item>,
    has_sch: bool,
    alt_hint: Option<&str>,
    acts: &mut Vec<Action>,
) {
    let b = &scene.board;
    // First: find it in the schematic (Alt/Option+click does it directly).
    if let Some(a) = target.and_then(|t| schematic_query(scene, t)) {
        let label = match &a {
            Action::FindInSchematic { source, .. } => format!("Find {source} in schematic"),
            _ => String::new(),
        };
        let r = ui
            .add_enabled(
                has_sch,
                egui::Button::new(label).shortcut_text(alt_hint.unwrap_or_default()),
            )
            .on_disabled_hover_text("No schematic is open. Open one with Schematic > Open PDF…");
        if r.clicked() {
            acts.push(a);
            ui.close();
        }
        ui.separator();
    }
    match target {
        Some(Item::Pin(pin)) => {
            let p = b.pin(pin);
            let name = format!("{}.{}", b.part(p.part).name, p.number);
            ui.label(RichText::new(&name).strong());
            if let Some(net) = p.net {
                if ui
                    .button(format!("Select net {}", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::SelectPin(pin));
                    ui.close();
                }
                if ui.button("Copy net name").clicked() {
                    acts.push(Action::Copy(b.net(net).name.clone()));
                    ui.close();
                }
            }
            if ui.button("Copy pin name").clicked() {
                acts.push(Action::Copy(name.clone()));
                ui.close();
            }
            if ui.button(format!("Add note to pin {name}…")).clicked() {
                acts.push(Action::AddNote(Target::pin(
                    &b.part(p.part).name,
                    &p.number,
                )));
                ui.close();
            }
            if let Some(net) = p.net {
                if ui
                    .button(format!("Add note to net {}…", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::AddNote(Target::net(&b.net(net).name)));
                    ui.close();
                }
            }
            if ui
                .button(format!("Select part {}", b.part(p.part).name))
                .clicked()
            {
                acts.push(Action::SelectPart {
                    part: p.part,
                    add: false,
                });
                ui.close();
            }
            ui.separator();
        }
        Some(Item::Part(part)) => {
            let name = &b.part(part).name;
            ui.label(RichText::new(name).strong());
            if ui.button("Select").clicked() {
                acts.push(Action::SelectPart { part, add: false });
                ui.close();
            }
            if ui.button("Add to selection").clicked() {
                acts.push(Action::SelectPart { part, add: true });
                ui.close();
            }
            if ui.button("Zoom to part").clicked() {
                acts.push(Action::ZoomPart(part));
                ui.close();
            }
            if ui.button("Copy name").clicked() {
                acts.push(Action::Copy(name.clone()));
                ui.close();
            }
            if ui.button(format!("Add note to {name}…")).clicked() {
                acts.push(Action::AddNote(Target::part(name)));
                ui.close();
            }
            if ui
                .button(format!(
                    "Highlight all {} parts",
                    scene.parts[part.index()].prefix
                ))
                .clicked()
            {
                acts.push(Action::PrefixGroup(part));
                ui.close();
            }
            ui.separator();
        }
        Some(Item::Via(i)) => {
            if let Some(net) = b.vias[i].net {
                if ui
                    .button(format!("Select net {}", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::SelectNet(net));
                    ui.close();
                }
                ui.separator();
            }
        }
        Some(Item::Nail(i)) => {
            if let Some(net) = b.nails[i].net {
                if ui
                    .button(format!("Select net {}", b.net(net).name))
                    .clicked()
                {
                    acts.push(Action::SelectNet(net));
                    ui.close();
                }
                ui.separator();
            }
        }
        None => {}
    }
    for (label, act) in [
        ("Flip side", Action::FlipSide(None)),
        ("Rotate left", Action::Rotate(1)),
        ("Rotate right", Action::Rotate(-1)),
        ("Fit board", Action::Fit),
        ("Search…", Action::ShowSearch),
        ("Clear selection", Action::ClearSelection),
    ] {
        if ui.button(label).clicked() {
            acts.push(act);
            ui.close();
        }
    }
}

/// This frame's scrolling and pinching, split into what zooms and what
/// pans (see [`scroll_input`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scroll {
    /// Scrolling that zooms, in points; up is positive (zoom in).
    pub zoom: f32,
    /// Scrolling that pans, in points, straight from the events: the
    /// content follows it.
    pub pan: Vec2,
    /// Pinch zoom factor; 1 is none.
    pub pinch: f32,
    /// Whether any scroll event came this frame.
    pub scrolled: bool,
    /// Whether the last scroll event this frame panned.
    pub panning: bool,
}

/// This frame's scroll events, each sent to zooming or panning.
///
/// A trackpad (two fingers) pans and a mouse wheel zooms, unless
/// `gesture` says otherwise. Trackpad scrolling with the command key held
/// zooms. `wheel_zooms` decides for wheel-like scrolling, given the
/// modifiers held. A pinch always zooms.
///
/// egui's `smooth_scroll_delta` spreads each wheel notch over about a
/// tenth of a second, and Ctrl+wheel goes through the same smoothing into
/// `zoom_delta`. On the board that read as zoom lagging behind the wheel,
/// so the wheel events are read directly. `line_px` is egui's
/// `line_scroll_speed`, points per wheel line.
pub(crate) fn scroll_input(
    i: &egui::InputState,
    line_px: f32,
    gesture: crate::settings::ScrollGesture,
    wheel_zooms: impl Fn(Modifiers) -> bool,
) -> Scroll {
    let mut s = Scroll {
        zoom: 0.0,
        pan: Vec2::ZERO,
        pinch: 1.0,
        scrolled: false,
        panning: false,
    };
    // The held modifiers, as egui sees them (synthetic events in tests
    // carry their own, which may differ).
    let mods = i.modifiers;
    for e in &i.events {
        match e {
            egui::Event::MouseWheel {
                unit,
                delta,
                phase: egui::TouchPhase::Move,
                source,
                ..
            } => {
                let d = match unit {
                    egui::MouseWheelUnit::Point => *delta,
                    egui::MouseWheelUnit::Line => *delta * line_px,
                    egui::MouseWheelUnit::Page => *delta * i.viewport_rect().height(),
                };
                let trackpad = gesture.pans(*source, *unit);
                let zooms = if trackpad {
                    mods.command
                } else {
                    wheel_zooms(mods)
                };
                s.scrolled = true;
                s.panning = !zooms;
                if zooms {
                    s.zoom += d.y;
                } else if !trackpad && mods.shift && d.x == 0.0 {
                    // Shift turns a vertical wheel sideways.
                    s.pan += Vec2::new(d.y, 0.0);
                } else {
                    s.pan += d;
                }
            }
            egui::Event::Zoom(f) => s.pinch *= f,
            _ => {}
        }
    }
    s.pinch = i.multi_touch().map_or(s.pinch, |t| t.zoom_delta);
    s
}

/// Draws rows `0..n` of a list with `row`, but only the rows inside the
/// clip rect: the others just take their height. A ground net's pin list
/// is thousands of labels that used to be laid out every frame.
///
/// Every row is assumed to be as tall as the first one.
pub(super) fn lazy_rows(ui: &mut egui::Ui, n: usize, mut row: impl FnMut(&mut egui::Ui, usize)) {
    if n == 0 {
        return;
    }
    let top = ui.cursor().min.y;
    row(ui, 0);
    let step = (ui.cursor().min.y - top).max(1.0);
    let mut i = 1;
    while i < n {
        let y = ui.cursor().min.y;
        let clip = ui.clip_rect();
        if y + step < clip.min.y {
            let k = (((clip.min.y - y) / step) as usize).clamp(1, n - i);
            ui.add_space(k as f32 * step);
            i += k;
        } else if y > clip.max.y {
            ui.add_space((n - i) as f32 * step);
            break;
        } else {
            row(ui, i);
            i += 1;
        }
    }
}

/// The schematic search for a board item: a part's name, or a pin's, test
/// point's or via's net.
pub(super) fn schematic_query(scene: &Scene, item: Item) -> Option<Action> {
    let b = &scene.board;
    let (text, source) = match item {
        Item::Part(p) => {
            let n = &b.part(p).name;
            (n.clone(), format!("Part {n}"))
        }
        Item::Pin(pin) => match b.pin(pin).net {
            Some(net) => {
                let n = &b.net(net).name;
                (n.clone(), format!("Net {n}"))
            }
            None => {
                let n = &b.part(b.pin(pin).part).name;
                (n.clone(), format!("Part {n}"))
            }
        },
        Item::Nail(i) => {
            let n = &b.net(b.nails[i].net?).name;
            (n.clone(), format!("Net {n}"))
        }
        Item::Via(i) => {
            let n = &b.net(b.vias[i].net?).name;
            (n.clone(), format!("Net {n}"))
        }
    };
    (!text.is_empty()).then_some(Action::FindInSchematic { text, source })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoardMatch {
    Part(PartId),
    /// The net, and whether only a name variant matched.
    Net(NetId, bool),
}

/// Finds a name from the schematic on the board.
pub(super) fn find_on_board(board: &freebv_core::Board, name: &str) -> Option<BoardMatch> {
    use freebv_pdf::search::{strip_marks, unescape, variants};
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(i) = board
        .parts
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(name))
    {
        return Some(BoardMatch::Part(PartId(i as u32)));
    }
    let norm = |s: &str| {
        let s = unescape(s);
        let s = strip_marks(&s);
        s.rsplit('/').next().unwrap_or(s).to_uppercase()
    };
    let key = norm(name);
    let nets = &board.nets;
    if let Some(i) = nets
        .iter()
        .position(|n| unescape(&n.name).eq_ignore_ascii_case(name))
        .or_else(|| nets.iter().position(|n| norm(&n.name) == key))
    {
        return Some(BoardMatch::Net(NetId(i as u32), false));
    }
    for v in variants(name) {
        let vk = v.name.to_uppercase();
        let found = nets.iter().position(|n| {
            let nn = norm(&n.name);
            if v.suffixed {
                nn.strip_prefix(&vk)
                    .is_some_and(|r| r.len() > 1 && r.starts_with('_'))
            } else {
                nn == vk
            }
        });
        if let Some(i) = found {
            return Some(BoardMatch::Net(NetId(i as u32), true));
        }
    }
    None
}

/// Asks for the next frame of an animation, no sooner than `max_fps`
/// allows (0: as soon as the display can).
pub(super) fn animate(ctx: &egui::Context, max_fps: u32) {
    if max_fps == 0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(1.0 / max_fps as f64));
    }
}

pub(crate) fn open_in_file_manager(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let cmd = "xdg-open";
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ())
}
