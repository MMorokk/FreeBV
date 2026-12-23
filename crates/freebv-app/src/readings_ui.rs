//! Readings v2 in the app: the readings box of a net (reading sets, power
//! state, comparison with a reference set), the Reading sets window, quick
//! entry by typing over a net, and walk mode, which steps through a list
//! of nets so a whole rail list can be probed without the mouse.

use egui::{Key, RichText};
use freebv_core::{NetId, PartId, PinId};
use freebv_store::jobs::Jobs;
use freebv_store::{deviation_within, parse_reading, Lead, PowerState, Quantity, SetKind, Target};

use crate::app::Action;
use crate::edited::Edited;
use crate::notes::{percent, Notes, ReadingsEdit};
use crate::scene::Scene;

/// Which nets a walk goes through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkKind {
    /// Nets named like power rails.
    PowerRails,
    /// Every net on the selected part's pins.
    PartPins(PartId),
    /// Nets the reference set has and the active set does not yet.
    Unmeasured,
    /// Measured nets off the reference set, far off first.
    OffReference,
}

impl WalkKind {
    pub fn label(self, scene: &Scene) -> String {
        match self {
            WalkKind::PowerRails => "power rails".into(),
            WalkKind::PartPins(p) => format!("pins of {}", scene.board.part(p).name),
            WalkKind::Unmeasured => "nets still to measure".into(),
            WalkKind::OffReference => "readings off the reference".into(),
        }
    }
}

/// A walk in progress.
#[derive(Debug, Clone)]
pub struct Walk {
    pub kind: WalkKind,
    pub nets: Vec<NetId>,
    pub pos: usize,
}

impl Walk {
    pub fn current(&self) -> Option<NetId> {
        self.nets.get(self.pos).copied()
    }
}

/// A value typed straight onto the board over a net.
#[derive(Debug, Clone)]
pub struct Quick {
    pub net: NetId,
    pub text: String,
    pub at: egui::Pos2,
    pub focus: bool,
}

#[derive(Debug, Default)]
pub struct ReadingsUi {
    /// The value box in the net panel.
    pub text: String,
    new_set: String,
    custom_state: String,
    pub sets_open: bool,
    pub walk: Option<Walk>,
    pub quick: Option<Quick>,
}

/// Names that look like a power rail: `PP3V3_S5`, `VCC`, `+5V`, `VBUS`,
/// `1V8_AON`, `P12V`. Never ground.
pub fn is_power_name(name: &str) -> bool {
    let n = name
        .trim_start_matches(['/', '+', '\\'])
        .to_ascii_uppercase();
    if n.is_empty() || n.contains("GND") || n == "VSS" || n.starts_with("VSS") {
        return false;
    }
    const PREFIXES: [&str; 12] = [
        "PP", "VCC", "VDD", "VIN", "VBUS", "VBAT", "VSYS", "VCORE", "VREG", "PWR", "VOUT", "VPP",
    ];
    if PREFIXES.iter().any(|p| n.starts_with(p)) {
        return true;
    }
    // A voltage written into the name: 3V3, 1V8, 5V, 12V, P5V.
    let b = n.as_bytes();
    b.iter().enumerate().any(|(i, &c)| {
        c == b'V'
            && i > 0
            && b[i - 1].is_ascii_digit()
            && b.get(i + 1)
                .is_none_or(|n| n.is_ascii_digit() || *n == b'_' || *n == b'-')
    })
}

/// The nets a walk visits, in a useful order.
pub fn walk_nets(kind: WalkKind, scene: &Scene, notes: &Notes) -> Vec<NetId> {
    let b = &scene.board;
    let usable = |n: NetId| !scene.ground[n.index()] && !scene.nc[n.index()];
    let mut out: Vec<NetId> = match kind {
        WalkKind::PowerRails => {
            let mut v: Vec<NetId> = (0..b.nets.len() as u32)
                .map(NetId)
                .filter(|&n| usable(n) && is_power_name(&b.net(n).name))
                .collect();
            v.sort_by_key(|&n| b.net(n).name.to_lowercase());
            v
        }
        WalkKind::PartPins(p) => {
            let mut v: Vec<NetId> = Vec::new();
            for &pin in &b.part(p).pins {
                if let Some(n) = b.pin(pin).net.filter(|&n| usable(n)) {
                    if !v.contains(&n) {
                        v.push(n);
                    }
                }
            }
            v
        }
        WalkKind::OffReference => off_reference(scene, notes),
        WalkKind::Unmeasured => {
            let st = &notes.state;
            let (Some(rf), Some(act)) = (st.reference(), st.active()) else {
                return Vec::new();
            };
            let mut names: Vec<&str> = st
                .records
                .readings_in(rf.id)
                .filter_map(|r| match &r.target {
                    Target::Net { net } => Some(net.as_str()),
                    _ => None,
                })
                .filter(|name| {
                    !st.records
                        .readings_in(act.id)
                        .any(|r| matches!(&r.target, Target::Net { net } if net == name))
                })
                .collect();
            names.sort_unstable();
            names.dedup();
            names
                .into_iter()
                .filter_map(|n| b.find_net(n))
                .filter(|&n| usable(n))
                .collect()
        }
    };
    out.truncate(2000);
    out
}

/// Measured nets whose readings are off the reference set: far off
/// first, then somewhat off, each by name.
pub fn off_reference(scene: &Scene, notes: &Notes) -> Vec<NetId> {
    use freebv_store::Deviation;
    let b = &scene.board;
    let mut v: Vec<(std::cmp::Reverse<Deviation>, String, NetId)> = notes
        .readings
        .iter()
        .filter_map(|(&n, m)| match m.deviation {
            Some(d @ (Deviation::Off | Deviation::Bad)) => {
                Some((std::cmp::Reverse(d), b.net(n).name.to_lowercase(), n))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, _, n)| n).collect()
}

/// The pin to probe for a net: a pin of a two-pin part (a capacitor or
/// resistor is easy to reach) if there is one, else the first pin.
pub fn probe_pin(scene: &Scene, net: NetId) -> Option<PinId> {
    let b = &scene.board;
    let pins = &b.net(net).pins;
    pins.iter()
        .copied()
        .find(|&p| b.part(b.pin(p).part).pins.len() == 2)
        .or_else(|| pins.first().copied())
}

impl ReadingsUi {
    /// The readings box for the selected net.
    #[allow(clippy::too_many_arguments)]
    pub fn panel(
        &mut self,
        ui: &mut egui::Ui,
        notes: &Notes,
        quantity: &mut Quantity,
        net: NetId,
        name: &str,
        acts: &mut Vec<Action>,
    ) {
        let st = &notes.state;
        let target = Target::net(name);
        let latest = st.latest(&target);
        egui::CollapsingHeader::new(if latest.is_empty() {
            "Readings".to_string()
        } else {
            format!("Readings ({})", latest.len())
        })
        .id_salt("readings")
        .default_open(true)
        .show(ui, |ui| {
            self.set_pickers(ui, notes, acts);
            self.context_row(ui, notes, *quantity, acts);
            if !latest.is_empty() {
                egui::Grid::new("readings-grid")
                    .num_columns(5)
                    .striped(true)
                    .show(ui, |ui| {
                        for r in &latest {
                            ui.label(r.quantity.label());
                            ui.label(RichText::new(r.quantity.format(r.value)).monospace().strong())
                                .on_hover_text(format!(
                                    "{}{}{}",
                                    r.state.as_ref().map_or("No power state".into(), |s| format!("Power: {s}")),
                                    if r.quantity == Quantity::Diode { format!(", {}", r.lead.label()) } else { String::new() },
                                    if r.meter.is_empty() { String::new() } else { format!(", {}", r.meter) },
                                ));
                            match st.reference_for(r) {
                                Some(rf) => {
                                    let (d, rel) = deviation_within(r.quantity, r.value, rf.value, notes.tolerance);
                                    let pal = if ui.visuals().dark_mode { crate::render::Palette::dark() } else { crate::render::Palette::light() };
                                    let col = crate::render::deviation_color(Some(d), &pal);
                                    ui.label(RichText::new(format!("ref {}", r.quantity.format(rf.value))).weak());
                                    ui.colored_label(col, rel.map_or("short".into(), percent));
                                }
                                None => {
                                    ui.label("");
                                    ui.label("");
                                }
                            }
                            if ui.small_button("Clear").on_hover_text("Forget this reading").clicked() {
                                acts.push(Action::ClearReading { net, quantity: r.quantity });
                            }
                            ui.end_row();
                        }
                    });
            }
            // Reference values not measured yet in this set.
            if let Some(rf) = st.reference().filter(|rf| Some(rf.id) != st.active_set) {
                let refs = st.records.latest(rf.id, &target);
                let missing: Vec<String> = refs
                    .iter()
                    .filter(|r| !latest.iter().any(|l| l.quantity == r.quantity))
                    .map(|r| r.short_label())
                    .collect();
                if !missing.is_empty() {
                    ui.label(RichText::new(format!("{}: {}", rf.name, missing.join("  "))).small().weak());
                }
            }
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("reading-quantity")
                    .selected_text(quantity.label())
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for q in Quantity::ALL {
                            ui.selectable_value(quantity, q, q.label());
                        }
                    });
                let r = ui.add_sized(
                    [80.0, 20.0],
                    egui::TextEdit::singleline(&mut self.text).hint_text(quantity.hint()),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let parsed = parse_reading(&self.text);
                // A typed unit picks the quantity: `3.3V` on diode stays
                // diode, `10uF` switches to capacitance.
                let q = match parsed {
                    Some((_, Some(h))) if !quantity.accepts(Some(h)) => h,
                    _ => *quantity,
                };
                let save = ui
                    .add_enabled(parsed.is_some(), egui::Button::new("Save").small())
                    .on_disabled_hover_text("Type a value such as 0.45, 452mV, 1.2k, 10uF or OL")
                    .clicked();
                if (save || enter) && parsed.is_some() {
                    let (value, _) = parsed.unwrap_or_default();
                    acts.push(Action::RecordReading { net, quantity: q, value });
                    *quantity = q;
                    self.text.clear();
                }
            });
            ui.label(
                RichText::new("Tip: hover a net on the board and type a value; R takes the meter's stable value.")
                    .small()
                    .weak(),
            );
        });
    }

    fn set_pickers(&mut self, ui: &mut egui::Ui, notes: &Notes, acts: &mut Vec<Action>) {
        let st = &notes.state;
        let sets = notes.sets();
        ui.horizontal_wrapped(|ui| {
            ui.label("Set");
            let cur = st.active().map_or("(new)".to_string(), |s| s.name.clone());
            egui::ComboBox::from_id_salt("active-set")
                .selected_text(cur)
                .width(130.0)
                // The popup holds a text field, so a click inside it must not
                // close it; picking a set or adding one closes it by hand.
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    for (id, name, kind, n) in &sets {
                        let label = format!("{name} ({n}){}", if *kind == SetKind::Reference { " · reference" } else { "" });
                        if ui.selectable_label(st.active_set == Some(*id), label).clicked() {
                            acts.push(Action::EditReadings(ReadingsEdit::ActiveSet(*id)));
                            ui.close();
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        let field = ui.add(egui::TextEdit::singleline(&mut self.new_set).hint_text("New set name").desired_width(120.0));
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let enter = enter && !self.new_set.trim().is_empty();
                        if ui.button("Add").clicked() || enter {
                            let name = std::mem::take(&mut self.new_set);
                            acts.push(Action::EditReadings(ReadingsEdit::NewSet(name, SetKind::Repair)));
                            ui.close();
                        }
                    });
                })
                .response
                .on_hover_text("New readings go into this set");
            ui.label("Compare with");
            let rname = st.reference().map_or("nothing".to_string(), |s| s.name.clone());
            egui::ComboBox::from_id_salt("reference-set")
                .selected_text(rname)
                .width(110.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(st.reference_set.is_none(), "nothing").clicked() {
                        acts.push(Action::EditReadings(ReadingsEdit::Reference(None)));
                    }
                    for (id, name, _, n) in &sets {
                        if ui.selectable_label(st.reference_set == Some(*id), format!("{name} ({n})")).clicked() {
                            acts.push(Action::EditReadings(ReadingsEdit::Reference(Some(*id))));
                        }
                    }
                })
                .response
                .on_hover_text("The board colours each measured net by how far it is from this set: green within 10%, amber 10 to 30%, red beyond");
            if ui.small_button("Sets…").clicked() {
                acts.push(Action::ShowReadingSets);
            }
        });
    }

    fn context_row(
        &mut self,
        ui: &mut egui::Ui,
        notes: &Notes,
        q: Quantity,
        acts: &mut Vec<Action>,
    ) {
        let e = &notes.state.entry;
        ui.horizontal_wrapped(|ui| {
            ui.label("Power");
            let cur = e
                .state
                .as_ref()
                .map_or("not set".to_string(), |s| s.label().to_string());
            egui::ComboBox::from_id_salt("power-state")
                .selected_text(cur)
                .width(80.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(e.state.is_none(), "not set").clicked() {
                        acts.push(Action::EditReadings(ReadingsEdit::State(None)));
                    }
                    for s in PowerState::COMMON {
                        if ui
                            .selectable_label(e.state.as_ref() == Some(&s), s.label())
                            .clicked()
                        {
                            acts.push(Action::EditReadings(ReadingsEdit::State(Some(s))));
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.custom_state)
                                .hint_text("other, e.g. S3")
                                .desired_width(90.0),
                        );
                        if ui.button("Use").clicked() {
                            if let Some(s) = PowerState::parse(&self.custom_state) {
                                acts.push(Action::EditReadings(ReadingsEdit::State(Some(s))));
                            }
                        }
                    });
                })
                .response
                .on_hover_text(
                    "Readings only compare with reference readings taken in the same power state",
                );
            let id = ui.make_persistent_id("meter-name");
            let mut meter = Edited::start(ui, id, &e.meter);
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut meter.text)
                        .id(id)
                        .hint_text("meter")
                        .desired_width(70.0),
                )
                .on_hover_text("The meter used, saved with each reading");
            if let Some(meter) = meter.finish(ui, &r) {
                acts.push(Action::EditReadings(ReadingsEdit::Meter(meter)));
            }
            if q == Quantity::Diode {
                let mut lead = e.lead;
                egui::ComboBox::from_id_salt("diode-lead")
                    .selected_text(lead.label())
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for l in [Lead::RedOnGround, Lead::BlackOnGround] {
                            if ui.selectable_value(&mut lead, l, l.label()).clicked() {
                                acts.push(Action::EditReadings(ReadingsEdit::Lead(l)));
                            }
                        }
                    });
            }
        });
    }

    /// The Reading sets window: rename, retype, link to a job, delete,
    /// export one set.
    pub fn sets_window(
        &mut self,
        ctx: &egui::Context,
        notes: &Notes,
        jobs: &Jobs,
        acts: &mut Vec<Action>,
    ) {
        if !self.sets_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Reading sets")
            .open(&mut open)
            .default_width(560.0)
            .show(ctx, |ui| {
                let st = &notes.state;
                ui.label(
                    RichText::new(
                        "A set is a group of readings: values from a working board (reference), \
                         or one repair (before, after). Pick the set to compare with in a net's \
                         readings box.",
                    )
                    .small(),
                );
                egui::Grid::new("sets-grid")
                    .num_columns(6)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Name");
                        ui.strong("Kind");
                        ui.strong("Repair job");
                        ui.strong("Readings");
                        ui.label("");
                        ui.label("");
                        ui.end_row();
                        for s in st.records.live_sets() {
                            let id = ui.make_persistent_id(("set-name", s.id));
                            let mut name = Edited::start(ui, id, &s.name);
                            let r = ui.add_sized(
                                [180.0, ui.spacing().interact_size.y],
                                egui::TextEdit::singleline(&mut name.text).id(id),
                            );
                            if let Some(name) = name.finish(ui, &r) {
                                acts.push(Action::EditReadings(ReadingsEdit::RenameSet(
                                    s.id, name,
                                )));
                            }
                            let mut kind = s.kind;
                            egui::ComboBox::from_id_salt(("set-kind", s.id))
                                .selected_text(kind_label(kind))
                                .width(90.0)
                                .show_ui(ui, |ui| {
                                    for k in [SetKind::Reference, SetKind::Repair] {
                                        if ui
                                            .selectable_value(&mut kind, k, kind_label(k))
                                            .clicked()
                                        {
                                            acts.push(Action::EditReadings(ReadingsEdit::SetKind(
                                                s.id, k,
                                            )));
                                        }
                                    }
                                });
                            let job_name = s
                                .job
                                .and_then(|j| jobs.jobs.iter().find(|x| x.id == j))
                                .map_or("none".to_string(), |j| j.title.clone());
                            egui::ComboBox::from_id_salt(("set-job", s.id))
                                .selected_text(job_name)
                                .width(120.0)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(s.job.is_none(), "none").clicked() {
                                        acts.push(Action::EditReadings(ReadingsEdit::SetJob(
                                            s.id, None,
                                        )));
                                    }
                                    for j in jobs.jobs.iter().rev().take(50) {
                                        if ui
                                            .selectable_label(s.job == Some(j.id), &j.title)
                                            .clicked()
                                        {
                                            acts.push(Action::EditReadings(ReadingsEdit::SetJob(
                                                s.id,
                                                Some(j.id),
                                            )));
                                        }
                                    }
                                });
                            ui.label(st.records.readings_in(s.id).count().to_string());
                            ui.horizontal(|ui| {
                                if ui
                                    .small_button("Export…")
                                    .on_hover_text(
                                        "Save this set as a .fbvpack to share (no notes, no files)",
                                    )
                                    .clicked()
                                {
                                    acts.push(Action::ExportSet(s.id));
                                }
                            });
                            if ui
                                .small_button("Delete")
                                .on_hover_text("Delete the set and its readings")
                                .clicked()
                            {
                                acts.push(Action::EditReadings(ReadingsEdit::DeleteSet(s.id)));
                            }
                            ui.end_row();
                        }
                    });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_set)
                            .hint_text("New set name")
                            .desired_width(160.0),
                    );
                    if ui.button("Add reference set").clicked() {
                        let name = std::mem::take(&mut self.new_set);
                        let name = if name.trim().is_empty() {
                            "Known-good".to_string()
                        } else {
                            name
                        };
                        acts.push(Action::EditReadings(ReadingsEdit::NewSet(
                            name,
                            SetKind::Reference,
                        )));
                    }
                    if ui.button("Add repair set").clicked() {
                        let name = std::mem::take(&mut self.new_set);
                        acts.push(Action::EditReadings(ReadingsEdit::NewSet(
                            name,
                            SetKind::Repair,
                        )));
                    }
                });
            });
        self.sets_open = open;
    }

    /// The bar shown while walking: where we are, the reference value to
    /// expect, and buttons to move on.
    pub fn walk_bar(
        &mut self,
        ctx: &egui::Context,
        scene: &Scene,
        notes: &Notes,
        acts: &mut Vec<Action>,
    ) {
        let Some(w) = &self.walk else { return };
        let Some(net) = w.current() else { return };
        let name = &scene.board.net(net).name;
        egui::Window::new("Walk")
            .id(egui::Id::unique("walk-bar"))
            .title_bar(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 36.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Walk {}: {}/{}",
                            w.kind.label(scene),
                            w.pos + 1,
                            w.nets.len()
                        ))
                        .weak(),
                    );
                    ui.label(RichText::new(name).strong().monospace());
                    let st = &notes.state;
                    let t = Target::net(name.as_str());
                    if let Some(rf) = st.reference() {
                        let exp: Vec<String> = st
                            .records
                            .latest(rf.id, &t)
                            .iter()
                            .map(|r| r.short_label())
                            .collect();
                        if !exp.is_empty() {
                            ui.label(
                                RichText::new(format!("expect {}", exp.join("  ")))
                                    .color(crate::theme::Theme::of(ui).expected),
                            );
                        }
                    }
                    let have: Vec<String> = st.latest(&t).iter().map(|r| r.short_label()).collect();
                    if !have.is_empty() {
                        ui.label(RichText::new(have.join("  ")).monospace());
                    }
                    if ui
                        .small_button("Back")
                        .on_hover_text("Previous net (Shift+N)")
                        .clicked()
                    {
                        acts.push(Action::WalkStep(-1));
                    }
                    if ui
                        .small_button("Next")
                        .on_hover_text("Next net (N); recording a reading also moves on")
                        .clicked()
                    {
                        acts.push(Action::WalkStep(1));
                    }
                    if ui.small_button("Stop").clicked() {
                        acts.push(Action::WalkStop);
                    }
                });
            });
    }

    /// The small box for a value typed over a net.
    pub fn quick_window(
        &mut self,
        ctx: &egui::Context,
        scene: &Scene,
        quantity: Quantity,
        acts: &mut Vec<Action>,
    ) {
        let Some(q) = self.quick.as_mut() else { return };
        let mut done = false;
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        egui::Area::new(egui::Id::unique("quick-reading"))
            .order(egui::Order::Foreground)
            .fixed_pos(q.at + egui::vec2(12.0, 12.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new(&scene.board.net(q.net).name).strong());
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut q.text)
                            .desired_width(110.0)
                            .hint_text(quantity.hint()),
                    );
                    if q.focus {
                        r.request_focus();
                        // Put the cursor after the first typed character.
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                            let end = egui::text::CCursor::new(q.text.chars().count());
                            state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::one(end)));
                            state.store(ui.ctx(), r.id);
                        }
                        q.focus = false;
                    }
                    let parsed = parse_reading(&q.text);
                    let kind = match parsed {
                        Some((_, Some(h))) if !quantity.accepts(Some(h)) => h,
                        _ => quantity,
                    };
                    ui.label(
                        RichText::new(match parsed {
                            Some((v, _)) => {
                                format!("{} {} · Enter saves", kind.label(), kind.format(v))
                            }
                            None => format!("{} · Enter saves, Esc cancels", kind.label()),
                        })
                        .small()
                        .weak(),
                    );
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        if let Some((value, _)) = parsed {
                            acts.push(Action::RecordReading {
                                net: q.net,
                                quantity: kind,
                                value,
                            });
                        }
                        done = true;
                    } else if esc || (r.lost_focus() && !q.focus) {
                        done = true;
                    }
                });
            });
        if done {
            self.quick = None;
        }
    }
}

fn kind_label(k: SetKind) -> &'static str {
    match k {
        SetKind::Reference => "Reference",
        SetKind::Repair => "Repair",
    }
}

/// The first character of a value typed with no text box focused: a
/// digit or `.` (`-` zooms out, so a negative value is typed in the box).
pub fn typed_value_start(ctx: &egui::Context) -> Option<String> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Text(t)
                if !i.modifiers.command
                    && t.chars().count() == 1
                    && t.chars().all(|c| c.is_ascii_digit() || c == '.') =>
            {
                Some(t.clone())
            }
            _ => None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_names() {
        for n in [
            "PP3V3_S5",
            "+5V",
            "/+3V3",
            "VCC",
            "vdd_core",
            "1V8_AON",
            "P12V",
            "VBUS",
            "PPBUS_G3H",
            "12V",
            "VIN",
        ] {
            assert!(is_power_name(n), "{n}");
        }
        for n in [
            "GND", "PGND", "VSS", "I2C_SDA", "USB_DP", "LED1", "NET123", "AVSS", "SV1", "V1X",
        ] {
            assert!(!is_power_name(n), "{n}");
        }
    }
}
