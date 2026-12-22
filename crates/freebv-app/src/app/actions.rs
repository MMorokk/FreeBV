//! Applying [`Action`]s: every state change the UI queues ends up here.

use super::*;

impl FreeBv {
    pub(super) fn apply(&mut self, ctx: &egui::Context, action: Action) {
        let (vp, vside) = self.active_vp.unwrap_or(self.main_vp);
        let centre = vp.center();
        // Jumps to a part, net or pin start a new Back / Forward entry
        // (normally caught for the whole frame, in `show`).
        if action.is_jump() {
            self.nav_begin();
        }
        match action {
            Action::NavMark => {}
            Action::Navigate(d) => self.nav_go(d),
            Action::CloseBoard => self.close_board(),
            Action::FindStep(d) => self.find_step(ctx, d),
            Action::ToggleFullScreen => {
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
            Action::RunCommand(id) => match self.commands.get(&id).map(|c| c.builtin) {
                Some(Some(cmd)) => {
                    if self.scene.is_some() || cmd.without_board() {
                        let a = builtin_action(cmd, self.settings.zoom_step, None);
                        self.apply(ctx, a);
                    }
                }
                Some(None) => self.events.emit(crate::ext::AppEvent::CommandInvoked(id)),
                None => {}
            },
            Action::TogglePanel(id) => self.panels.toggle(&id),
            Action::AddListedServer {
                address,
                fingerprint,
            } => self.servers.add_from_list(ctx, &address, fingerprint),
            Action::OpenDialog => {
                if self.headless {
                    return;
                }
                let mut dlg = rfd::FileDialog::new().set_title("Open board or PDF");
                let registry = crate::plugins::formats::registry();
                let mut exts: Vec<&str> = registry.extensions();
                // Some Linux file dialogs match case; Altium writes this one.
                exts.push("PcbDoc");
                exts.sort_unstable();
                exts.dedup();
                let mut all = exts.clone();
                all.push("pdf");
                all.push("fbvpack");
                dlg = dlg
                    .add_filter("Boards, PDFs and packs", &all)
                    .add_filter("Boardview files", &exts)
                    .add_filter("PDF documents", &["pdf"])
                    .add_filter("FreeBV packs", &["fbvpack"])
                    .add_filter("All files", &["*"]);
                if let Some(dir) = self.recent.first().and_then(|p| p.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                // Several files at once: a board and its schematic.
                if let Some(files) = dlg.pick_files() {
                    self.open_request(crate::assoc::OpenRequest::from_paths(files));
                }
            }
            Action::Open(p) => self.open_any(p),
            Action::SelectPin(pin) => {
                let Some(scene) = &self.scene else { return };
                let p = scene.board.pin(pin);
                let (net, part) = (p.net, p.part);
                self.sel.pin = Some(pin);
                self.sel.net = net;
                self.sel.parts = vec![part];
                if let Some(n) = net {
                    self.push_history(HistoryItem::Net(n));
                }
            }
            Action::SelectNet(net) => {
                // A net on its own: a part left from before would show in
                // the info panel as if it belonged to it.
                self.sel.net = Some(net);
                self.sel.pin = None;
                self.sel.parts.clear();
                self.push_history(HistoryItem::Net(net));
            }
            Action::SelectPart { part, add } => {
                if add {
                    if let Some(i) = self.sel.parts.iter().position(|p| *p == part) {
                        self.sel.parts.remove(i);
                        // The selected pin goes with its part; its net
                        // stays selected on its own.
                        let pin_part = (self.scene.as_ref())
                            .zip(self.sel.pin)
                            .map(|(s, pin)| s.board.pin(pin).part);
                        if pin_part == Some(part) {
                            self.sel.pin = None;
                        }
                    } else {
                        self.sel.parts.push(part);
                    }
                } else {
                    self.sel.parts = vec![part];
                    self.sel.pin = None;
                    self.sel.net = None;
                }
                self.push_history(HistoryItem::Part(part));
            }
            Action::ClearSelection => {
                self.sel = Selection::default();
                self.extra_parts.clear();
            }
            Action::ViewPart(part) => {
                let Some(scene) = &self.scene else { return };
                let r = scene.parts[part.index()].bounds;
                let side = scene.board.part(part).side;
                let _ = scene;
                self.show_side(side);
                self.cam.center = r.center();
            }
            Action::ZoomPart(part) => {
                let Some(scene) = &self.scene else { return };
                let r = scene.parts[part.index()].bounds;
                let side = scene.board.part(part).side;
                let _ = scene;
                self.show_side(side);
                self.zoom_to(ctx, r, 6.0);
            }
            Action::ZoomNet(net) => {
                let Some(scene) = &self.scene else { return };
                let board = &scene.board;
                // Pins, and the vias and test points of the net: some nets
                // have only those.
                let pads: Vec<(Point, Side)> = (board.net(net).pins.iter())
                    .map(|&p| (board.pin(p).position, board.pin(p).side))
                    .chain(
                        (board.vias.iter())
                            .filter(|v| v.net == Some(net))
                            .map(|v| (v.position, v.side)),
                    )
                    .chain(
                        (board.nails.iter())
                            .filter(|n| n.net == Some(net))
                            .map(|n| (n.position, n.side)),
                    )
                    .collect();
                let Some(r) = Rect::from_points(pads.iter().map(|(p, _)| *p)) else {
                    return;
                };
                let top = pads.iter().filter(|(_, s)| *s != Side::Bottom).count();
                let side = if top * 2 >= pads.len() {
                    Side::Top
                } else {
                    Side::Bottom
                };
                if !self.butterfly {
                    self.show_side(side);
                }
                self.zoom_to(ctx, r, 2.0);
            }
            Action::CentrePin(pin) => {
                let Some(scene) = &self.scene else { return };
                let p = scene.board.pin(pin);
                let (pos, side) = (p.position, p.side);
                let r = scene.pin_radius[pin.index()];
                self.show_side(side);
                self.cam.center = pos;
                self.zoom_ring = Some((pos, r, ctx.input(|i| i.time)));
            }
            Action::ZoomPin(pin) => {
                let Some(scene) = &self.scene else { return };
                let p = scene.board.pin(pin);
                let (pos, side, part) = (p.position, p.side, p.part);
                let r = scene.parts[part.index()].bounds;
                let pr = scene.pin_radius[pin.index()];
                self.show_side(side);
                self.zoom_to(ctx, r, 3.0);
                self.cam.center = pos;
                self.zoom_ring = Some((pos, pr * 2.0, ctx.input(|i| i.time)));
            }
            Action::PrefixGroup(part) => {
                let Some(scene) = &self.scene else { return };
                let prefix = scene.parts[part.index()].prefix.clone();
                self.extra_parts = (0..scene.board.parts.len())
                    .filter(|&i| scene.parts[i].prefix == prefix)
                    .map(|i| PartId(i as u32))
                    .collect();
                let n = self.extra_parts.len();
                self.toast(ctx, format!("{n} parts with prefix {prefix}"));
            }
            Action::Copy(text) => {
                ctx.copy_text(text.clone());
                self.toast(ctx, format!("Copied {text}"));
            }
            Action::Fit => self.fit(),
            Action::Rotate(q) => self.cam.rotate(q, vside, vp, centre),
            // The butterfly view shows both sides already, each half with a
            // fixed side: turning the board over there would only move the
            // camera sideways.
            Action::FlipSide(_) | Action::FlipVertical if self.butterfly => {}
            Action::FlipSide(at) => {
                let anchor = match (self.settings.flip_anchor, at) {
                    (FlipAnchor::Pointer, Some(p)) => p,
                    _ => self.main_vp.0.center(),
                };
                self.cam.flip_side(self.main_vp.0, anchor);
            }
            Action::DiveTo(pin, at) => {
                self.cam.flip_side(self.main_vp.0, at);
                self.apply(ctx, Action::SelectPin(pin));
            }
            Action::FlipVertical => self
                .cam
                .flip_vertical(self.main_vp.0, self.main_vp.0.center()),
            Action::Mirror => {
                // The side the main half really shows (always the top in
                // the butterfly view, whatever `cam.side` says).
                let (mvp, mside) = self.main_vp;
                self.cam.toggle_mirror(mside, mvp, mvp.center());
            }
            Action::ToggleButterfly => {
                self.butterfly = !self.butterfly;
                self.pending_fit = true;
            }
            Action::ShowView(v) => {
                let side = match v {
                    SideView::Both => {
                        if !self.butterfly {
                            self.butterfly = true;
                            self.pending_fit = true;
                        }
                        return;
                    }
                    SideView::Top => Side::Top,
                    SideView::Bottom => Side::Bottom,
                };
                if self.butterfly {
                    // Out of butterfly: the chosen side, fitted.
                    self.butterfly = false;
                    self.cam.side = side;
                    self.pending_fit = true;
                } else if self.cam.side != side {
                    self.cam.flip_side(self.main_vp.0, self.main_vp.0.center());
                }
            }
            Action::ToggleInspector => {
                self.settings.show_info_panel = !self.settings.show_info_panel;
            }
            Action::RemoveRecent(p) => self.remove_recent(&p),
            Action::RevealInFolder(p) => {
                let dir = p.parent().map(Path::to_path_buf).unwrap_or(p);
                if self.headless {
                    return;
                }
                if let Err(e) = open_in_file_manager(&dir) {
                    self.toast(ctx, format!("Could not open folder: {e}"));
                }
            }
            Action::Zoom(f) => self.cam.zoom_at(f, vside, vp, centre),
            Action::Pan(d) => self.cam.pan_pixels(vside, vp, d),
            Action::JumpTo(p) => self.cam.center = p,
            Action::Screenshot => {
                let (tx, rx) = channel();
                let c = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let _ = tx.send(img);
                    c.request_repaint();
                });
                self.screenshot = Some(rx);
            }
            Action::ExportSvg => {
                let Some(scene) = &self.scene else { return };
                if self.headless {
                    return;
                }
                let side = self.cam.side;
                let name = format!(
                    "{}-{}.svg",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy(),
                    if side == Side::Bottom {
                        "bottom"
                    } else {
                        "top"
                    }
                );
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("SVG", &["svg"])
                    .save_file()
                {
                    let msg = match std::fs::write(&p, crate::export::svg(scene, side)) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save {}: {e}", p.display()),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::ExportBvr => {
                let Some(scene) = &self.scene else { return };
                if self.headless {
                    return;
                }
                let name = format!(
                    "{}.bvr",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy()
                );
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("BVR3", &["bvr"])
                    .save_file()
                {
                    let text = freebv_formats::export::bvr3::write(&scene.board);
                    let msg = match std::fs::write(&p, text) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save {}: {e}", p.display()),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::OpenFolder => {
                let Some(dir) = self
                    .scene
                    .as_ref()
                    .and_then(|s| s.path.parent().map(Path::to_path_buf))
                else {
                    return;
                };
                if let Err(e) = open_in_file_manager(&dir) {
                    self.toast(ctx, format!("Could not open folder: {e}"));
                }
            }
            Action::SetTraceDepth(d) => {
                self.settings.trace.depth = d.min(TraceSettings::MAX_DEPTH);
            }
            Action::CycleTraceDepth => {
                let t = &mut self.settings.trace;
                t.depth = (t.depth + 1) % (TraceSettings::MAX_DEPTH + 1);
                let msg = match t.depth {
                    0 => "Net tracing off".to_string(),
                    d => format!(
                        "Net tracing: {d} link{} deep",
                        if d == 1 { "" } else { "s" }
                    ),
                };
                self.toast(ctx, msg);
            }
            Action::ToggleConstellation => {
                let t = &mut self.settings.trace;
                t.lines = match t.lines {
                    NetLines::Tree => NetLines::Constellation,
                    NetLines::Constellation => NetLines::Web,
                    NetLines::Web => NetLines::Tree,
                };
                let label = t.lines.label();
                self.toast(ctx, format!("Net lines: {label}"));
            }
            Action::ToggleDiodeValues => {
                let l = &mut self.settings.layers;
                l.diode_values = !l.diode_values;
                let on = l.diode_values;
                let has = self.scene.as_ref().map_or(0, |s| s.diode_pins);
                self.toast(ctx, crate::diode::toggle_message(on, has));
            }
            Action::AddNote(target) => self.notes.start_new(target),
            Action::EditNote(i) => self.notes.start_edit(i),
            Action::RecordMeter => {
                let now = ctx.input(|i| i.time);
                let live = self.meter.live(now, self.settings.meter.window);
                let (Some(scene), Some(net)) = (&self.scene, self.sel.net) else {
                    self.toast_warn(ctx, "Select a net first, then record the reading");
                    return;
                };
                match live {
                    Some(l) if l.stable && !l.stale => {
                        // The meter's unit wins when it cannot be the chosen
                        // quantity (Ω while set to diode).
                        let chosen = self.settings.meter.quantity;
                        let q = match l.unit {
                            Some(h) if !chosen.accepts(Some(h)) => h,
                            _ => chosen,
                        };
                        self.notes.record(scene, net, q, l.value, Source::Meter);
                        self.meter.flash_at = Some(now);
                        let msg = format!(
                            "{} {} recorded on {}",
                            q.label(),
                            q.format(l.value),
                            scene.board.net(net).name
                        );
                        self.toast(ctx, msg);
                        self.walk_recorded(ctx, net);
                    }
                    Some(_) => self.toast_warn(ctx, "The meter reading is not stable yet"),
                    None => {
                        self.toast_warn(ctx, "No meter reading (Settings > Advanced > Multimeter)")
                    }
                }
            }
            Action::RecordReading {
                net,
                quantity,
                value,
            } => {
                if let Some(scene) = &self.scene {
                    self.notes
                        .record(scene, net, quantity, value, Source::Manual);
                    self.walk_recorded(ctx, net);
                }
            }
            Action::ClearReading { net, quantity } => {
                if let Some(scene) = &self.scene {
                    self.notes.clear_reading(scene, net, quantity);
                }
            }
            Action::GoToTarget(target) => {
                let found = self
                    .scene
                    .as_ref()
                    .and_then(|sc| crate::notes::resolve(sc, &target));
                match found {
                    Some(Resolved::Item(Item::Part(p))) => {
                        self.apply(
                            ctx,
                            Action::SelectPart {
                                part: p,
                                add: false,
                            },
                        );
                        self.apply(ctx, Action::ViewPart(p));
                    }
                    Some(Resolved::Item(Item::Pin(p))) => {
                        self.apply(ctx, Action::SelectPin(p));
                        self.apply(ctx, Action::CentrePin(p));
                    }
                    Some(Resolved::Net(n)) => self.apply(ctx, Action::SelectNet(n)),
                    Some(Resolved::Board) => {}
                    None if matches!(target, Target::Pdf { .. }) => {
                        self.goto_pdf_note(ctx, &target)
                    }
                    _ => self.toast_warn(ctx, format!("{} is not on this board", target.label())),
                }
            }
            Action::CycleHidden => {
                self.settings.hidden_mode = self.settings.hidden_mode.next();
                let label = self.settings.hidden_mode.label();
                self.toast(ctx, label);
            }
            Action::ShowSearch => {
                self.search.open = true;
                self.search.focus = true;
            }
            Action::ShowMultisearch => {
                self.multi.open = true;
                self.multi.focus = true;
            }
            Action::ShowSettings => self.show_settings = true,
            Action::ShowFileTypes => self.assoc.window = true,
            Action::FindInSchematic { text, source } => {
                if !self.sch.is_open() {
                    self.toast_warn(ctx, "No schematic open: use Schematic > Open PDF");
                    return;
                }
                self.settings.schematic.show = true;
                self.sch.search(&text, &source, &self.settings.schematic);
                if self.sch.text().is_some() {
                    let msg = match (self.sch.hits.len(), &self.sch.variant) {
                        (0, _) => format!("{source} not found in the schematic"),
                        (n, Some(v)) => format!("{source}: {n} hits as {v}"),
                        (n, None) => format!("{source}: {n} hits in the schematic"),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::PickFromSchematic(name) => self.pick_from_schematic(ctx, &name),
            Action::OpenSchematicDialog => {
                if self.headless {
                    return;
                }
                let mut dlg = rfd::FileDialog::new()
                    .set_title("Open schematic")
                    .add_filter("PDF", &["pdf", "PDF"]);
                if let Some(dir) = self.scene.as_ref().and_then(|s| s.path.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(p) = dlg.pick_file() {
                    self.apply(ctx, Action::OpenSchematic(p));
                }
            }
            Action::OpenSchematic(p) => {
                if let Some(scene) = &self.scene {
                    let key = scene.path.to_string_lossy().into_owned();
                    self.settings.schematic.per_board.insert(key, p.clone());
                    self.pdf_without_board = false;
                } else {
                    self.pdf_without_board = true;
                }
                self.settings.schematic.show = true;
                self.sch.open(ctx, p);
            }
            Action::CloseSchematic => {
                if let Some(scene) = &self.scene {
                    let key = scene.path.to_string_lossy().into_owned();
                    self.settings.schematic.per_board.remove(&key);
                }
                self.pdf_without_board = false;
                self.sch.close();
            }
            Action::ToggleSchematic => {
                self.settings.schematic.show = !self.settings.schematic.show;
            }
            Action::ShowShortcuts => self.show_shortcuts = !self.show_shortcuts,
            Action::ShowLibrary => self.library.show(),
            Action::ShowServers => self.servers.show(),
            Action::ShowJobs => self.jobs.show(),
            Action::ShowDevice => self.device.open = !self.device.open,
            Action::CreateDevice => {
                let Some(scene) = &self.scene else { return };
                let sch = self.sch.path.clone();
                self.device.create(
                    self.notes.store.as_ref(),
                    &scene.path,
                    &mut self.notes.state,
                    sch.as_deref(),
                );
                self.notes.save();
            }
            Action::AddDeviceFiles(kind) => {
                if self.headless {
                    return;
                }
                let mut dlg = rfd::FileDialog::new().set_title("Add to the device");
                dlg = if kind.is_pdf() {
                    dlg.add_filter("PDF documents", &["pdf"])
                } else {
                    let mut exts = freebv_formats::Registry::builtin().extensions();
                    exts.push("PcbDoc");
                    dlg.add_filter("Boardview files", &exts)
                };
                if let Some(dir) = self.scene.as_ref().and_then(|s| s.path.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(files) = dlg.pick_files() {
                    self.device
                        .add_files(self.notes.store.as_ref(), &files, kind);
                }
            }
            Action::AddDeviceFile(p, kind) => {
                self.device.add_files(self.notes.store.as_ref(), &[p], kind);
            }
            Action::OpenDeviceFile(f) => {
                let Some(p) = self.notes.store.as_ref().and_then(|s| s.locate(&f)) else {
                    self.toast_warn(ctx, format!("{} is not on this computer", f.name));
                    return;
                };
                if f.kind.is_pdf() || crate::assoc::is_pdf(&p) {
                    self.apply(ctx, Action::OpenSchematic(p));
                } else if f.kind == freebv_store::FileKind::Boardview {
                    self.open(p);
                } else if let Some(dir) = p.parent() {
                    if let Err(e) = open_in_file_manager(dir) {
                        self.toast(ctx, format!("Could not open folder: {e}"));
                    }
                }
            }
            Action::UploadDevice { server, public } => {
                let (Some(store), Some(d), Some(srv)) = (
                    self.notes.store.as_ref(),
                    self.device.device.clone(),
                    self.servers.list.servers.get(server).cloned(),
                ) else {
                    return;
                };
                if self.device.busy().is_some() {
                    return;
                }
                let vis = if public {
                    freebv_client::api::device::Visibility::Public
                } else {
                    freebv_client::api::device::Visibility::Private
                };
                let job = crate::server_devices::upload_job(store.clone(), d.clone(), srv, vis);
                self.device.spawn(&format!("Uploading {}…", d.name), job);
            }
            Action::DeleteDevice => {
                if let (Some(store), Some(mut d)) =
                    (self.notes.store.as_ref(), self.device.device.take())
                {
                    d.meta.delete();
                    if let Err(e) = store.save_device(&d) {
                        self.toast(ctx, format!("Could not delete the device: {e}"));
                    }
                }
                self.notes.state.device = None;
                self.notes.save();
            }
            Action::ExportPack => {
                let (Some(scene), Some(store)) = (&self.scene, &self.notes.store) else {
                    return;
                };
                if self.headless || self.device.busy().is_some() {
                    return;
                }
                let (spec, missing) = crate::device_ui::export_spec(
                    store,
                    self.device.device.as_ref(),
                    &scene.path,
                    &self.notes.state,
                    self.sch.path.as_deref(),
                );
                let stem = match &self.device.device {
                    Some(d) => freebv_store::proto::safe_file_name(&d.name),
                    None => scene
                        .path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                };
                let Some(dest) = rfd::FileDialog::new()
                    .set_file_name(format!("{stem}.fbvpack"))
                    .add_filter("FreeBV pack", &["fbvpack"])
                    .save_file()
                else {
                    return;
                };
                if !missing.is_empty() {
                    self.toast(
                        ctx,
                        format!("Not on this computer, left out: {}", missing.join(", ")),
                    );
                }
                self.device
                    .spawn("Exporting pack…", crate::device_ui::export_job(spec, dest));
            }
            Action::ImportPackDialog => {
                if self.headless {
                    return;
                }
                if let Some(p) = rfd::FileDialog::new()
                    .set_title("Import a FreeBV pack")
                    .add_filter("FreeBV pack", &["fbvpack"])
                    .pick_file()
                {
                    self.apply(ctx, Action::ImportPack(p));
                }
            }
            Action::ImportPack(p) => {
                let Some(store) = self.notes.store.clone() else {
                    self.toast_warn(ctx, "FreeBV has no data folder to import into");
                    return;
                };
                if self.device.busy().is_some() {
                    self.toast_warn(ctx, "Wait for the current import or export to finish");
                    return;
                }
                // Save first so the import merges with the latest state.
                self.notes.save();
                self.device
                    .spawn("Importing pack…", crate::device_ui::import_job(store, p));
            }
            Action::EditReadings(edit) => {
                self.notes.edit_readings(self.scene.as_ref(), edit);
            }
            Action::ShowReadingSets => self.readings_ui.sets_open = !self.readings_ui.sets_open,
            Action::ExportSet(id) => {
                let (Some(scene), Some(board)) = (&self.scene, self.notes.state.records.board)
                else {
                    return;
                };
                if self.headless || self.device.busy().is_some() {
                    return;
                }
                let set_name = self
                    .notes
                    .state
                    .records
                    .set(id)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                let name = format!(
                    "{} - {}.fbvpack",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy(),
                    freebv_store::proto::safe_file_name(&set_name)
                );
                let Some(dest) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("FreeBV pack", &["fbvpack"])
                    .save_file()
                else {
                    return;
                };
                let spec = freebv_store::packs::Export {
                    boards: vec![(board, self.notes.state.records.only_sets(&[id]))],
                    ..Default::default()
                };
                self.device.spawn(
                    "Exporting reading set…",
                    crate::device_ui::export_job(spec, dest),
                );
            }
            Action::WalkStart(kind) => {
                let Some(scene) = &self.scene else { return };
                let nets = crate::readings_ui::walk_nets(kind, scene, &self.notes);
                if nets.is_empty() {
                    let msg = match kind {
                        crate::readings_ui::WalkKind::Unmeasured => {
                            "Nothing to walk: pick a reference set with readings this set lacks"
                        }
                        _ => "No nets to walk",
                    };
                    self.toast(ctx, msg);
                    return;
                }
                self.readings_ui.walk = Some(crate::readings_ui::Walk { kind, nets, pos: 0 });
                self.walk_show(ctx);
            }
            Action::WalkStep(d) => {
                if let Some(w) = self.readings_ui.walk.as_mut() {
                    let n = w.nets.len() as i64;
                    w.pos = (w.pos as i64 + d as i64).clamp(0, n - 1) as usize;
                    self.walk_show(ctx);
                }
            }
            Action::WalkStop => self.readings_ui.walk = None,
            Action::AttachPhoto => {
                if self.headless || self.notes.editor.is_none() {
                    return;
                }
                let Some(files) = rfd::FileDialog::new()
                    .set_title("Attach photos")
                    .add_filter("Photos", &["jpg", "jpeg", "png"])
                    .pick_files()
                else {
                    return;
                };
                self.attach_photos(ctx, &files);
            }
            Action::ExportCsv => {
                let Some(scene) = &self.scene else { return };
                if self.headless {
                    return;
                }
                let name = format!(
                    "{}-readings.csv",
                    scene.path.file_stem().unwrap_or_default().to_string_lossy()
                );
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name(&name)
                    .add_filter("CSV", &["csv"])
                    .save_file()
                {
                    let csv = self.notes.state.records.readings_csv(None);
                    let msg = match std::fs::write(&p, csv) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save {}: {e}", p.display()),
                    };
                    self.toast(ctx, msg);
                }
            }
            Action::ShowGuides => self.guides.show(),
            Action::GuideStep(d) => {
                let mut acts = Vec::new();
                self.guides.step(d, &mut acts);
                for a in acts {
                    self.apply(ctx, a);
                }
            }
            Action::ShowPartFind => {
                self.sch.part_find.open = true;
                if self.sch.part_find.folder.is_empty() {
                    if let Some(dir) = self
                        .sch
                        .path
                        .as_ref()
                        .or(self.scene.as_ref().map(|s| &s.path))
                        .and_then(|p| p.parent())
                    {
                        self.sch.part_find.folder = dir.display().to_string();
                    }
                }
            }
        }
    }

    /// Selects a name picked in the schematic on the board: a part with that
    /// name, else a net, else a net matching one of the name's variants.
    pub(super) fn pick_from_schematic(&mut self, ctx: &egui::Context, name: &str) {
        let Some(scene) = &self.scene else {
            self.toast_warn(ctx, format!("{name}: no board open"));
            return;
        };
        match find_on_board(&scene.board, name) {
            Some(BoardMatch::Part(part)) => {
                self.apply(ctx, Action::SelectPart { part, add: false });
                self.apply(ctx, Action::ZoomPart(part));
                self.toast(ctx, format!("Part {name}"));
            }
            Some(BoardMatch::Net(net, how)) => {
                self.apply(ctx, Action::SelectNet(net));
                self.apply(ctx, Action::ZoomNet(net));
                let shown = self.scene.as_ref().map(|s| s.board.net(net).name.clone());
                let msg = match (how, shown) {
                    (true, Some(n)) => format!("Net {n} (closest to {name})"),
                    (_, Some(n)) => format!("Net {n}"),
                    _ => String::new(),
                };
                self.toast(ctx, msg);
            }
            None => self.toast_warn(ctx, format!("{name} is not on this board")),
        }
    }

    /// File > Close board: saves its state and closes it and its
    /// schematic (or a PDF open on its own), back to the start page.
    pub(super) fn close_board(&mut self) {
        if self.scene.is_none() && !self.sch.is_open() {
            return;
        }
        self.save_board_state();
        self.notes.save();
        if let Some(scene) = self.scene.take() {
            self.events.emit(crate::ext::AppEvent::BoardClosed {
                path: scene.path.clone(),
            });
        }
        self.notes.board = None;
        self.notes.state = Default::default();
        self.notes.marks.clear();
        self.notes.net_marks.clear();
        self.notes.readings.clear();
        self.notes.editor = None;
        self.device.device = None;
        if self.sch.is_open() || self.sch.path.is_some() {
            self.sch.close();
        }
        self.pdf_without_board = false;
        self.pdf_for_board = None;
        self.pending_schematic = None;
        self.forget_board_items();
        self.search.open = false;
        self.multi.open = false;
        self.photos = [None, None];
        self.cam = Camera::default();
        self.butterfly = false;
    }

    /// Drops everything that holds part, pin or net ids of the current
    /// board. Ids are indices: kept across a board change they point at
    /// other items of the new board, or past its end.
    pub(super) fn forget_board_items(&mut self) {
        self.sel = Selection::default();
        self.extra_parts.clear();
        self.history.clear();
        self.nav.clear();
        self.net_lists = None;
        self.trace = None;
        self.hover_board = None;
        self.hover_panel = None;
        self.hover_panel_net = None;
        self.hover_search = None;
        self.hover_since = None;
        self.context_target = None;
        self.search.cache = Default::default();
        self.readings_ui.walk = None;
        self.readings_ui.quick = None;
        self.zoom_ring = None;
    }

    /// Find Next / Previous: the schematic's hits when there are any, else
    /// the board search's results.
    pub(super) fn find_step(&mut self, ctx: &egui::Context, d: i32) {
        if !self.sch.hits.is_empty() {
            self.settings.schematic.show = true;
            if d < 0 {
                self.sch.prev_hit(&self.settings.schematic);
            } else {
                self.sch.next_hit(&self.settings.schematic);
            }
            return;
        }
        let a = self.search.active;
        let hits: Vec<Hit> = self.search.cache[a]
            .as_ref()
            .map(|(_, h, _)| h.iter().take(SEARCH_LIMIT).copied().collect())
            .unwrap_or_default();
        if hits.is_empty() || self.scene.is_none() {
            self.toast_warn(ctx, "Nothing to step through: search first");
            return;
        }
        let n = hits.len() as i64;
        let cur = (self.search.cursor as i64 + d as i64).rem_euclid(n) as usize;
        self.search.cursor = cur;
        let h = hits[cur];
        let acts = match h {
            Hit::Part(p) => [
                Action::SelectPart {
                    part: p,
                    add: false,
                },
                Action::ZoomPart(p),
            ],
            Hit::Net(n) => [Action::SelectNet(n), Action::ZoomNet(n)],
            Hit::Pin(p) => [Action::SelectPin(p), Action::ZoomPin(p)],
        };
        self.nav_begin();
        for a in acts {
            self.apply(ctx, a);
        }
        if let Some(scene) = &self.scene {
            let name = h.name(&scene.board);
            self.toast(ctx, format!("{name}  ({} of {n})", cur + 1));
        }
    }

    /// Makes sure `side` is the one shown (single view only).
    pub(super) fn show_side(&mut self, side: Side) {
        if !self.butterfly && side != Side::Both {
            self.cam.side = side;
        }
    }

    pub(super) fn zoom_to(&mut self, ctx: &egui::Context, r: Rect, margin_factor: f64) {
        let size = r.width().max(r.height()).max(60.0);
        let rr = Rect {
            min: Point::new(
                r.center().x - size * margin_factor / 2.0,
                r.center().y - size * margin_factor / 2.0,
            ),
            max: Point::new(
                r.center().x + size * margin_factor / 2.0,
                r.center().y + size * margin_factor / 2.0,
            ),
        };
        let vp = self.main_vp.0;
        if self.settings.search_zoom {
            self.cam.fit(rr, vp);
        } else {
            self.cam.center = r.center();
        }
        self.zoom_ring = Some((r.center(), size / 2.0, ctx.input(|i| i.time)));
    }

    pub(super) fn fit(&mut self) {
        if let Some(scene) = &self.scene {
            self.cam.fit(scene.bounds, self.main_vp.0);
        }
    }

    // ------------------------------------------------------------------- frame
}
