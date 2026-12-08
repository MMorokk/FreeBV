//! The schematic pane: a PDF viewer linked to the board.
//!
//! The pane renders pages on a background thread (see
//! `freebv_pdf::worker`): a whole-page preview first, then a sharp render
//! of the visible area once the view stops moving. It searches the PDF text
//! for part and net names from the board, and turns a right click on a
//! name in the PDF into a selection on the board.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{
    Color32, ColorImage, Key, Pos2, Rect as ScreenRect, RichText, Sense, Stroke, TextureHandle,
    TextureOptions, Vec2,
};
use freebv_pdf::partfind::{PartFind, PartFindEvent, PartFindHit, PartFindQuery};
use freebv_pdf::worker::{Event, RenderKind, RenderRequest, Worker};
use freebv_pdf::{PRect, PageSize, RenderOptions, SearchHit, SearchOptions, TextIndex};

use crate::settings::{Dock, HitStyle, SchematicSettings};

/// Longest side of a page preview, in pixels.
const PREVIEW_SIDE: u32 = 2048;
/// Previews kept in memory, nearest pages first.
const PREVIEW_CACHE: usize = 6;
/// Seconds the view has to rest before a sharp render is asked for.
const DETAIL_DELAY: f64 = 0.12;
/// Seconds a picked name flashes.
const FLASH_SECONDS: f64 = 1.2;
/// Page area (points) shown around a hit when zooming to it.
const HIT_VIEW_PT: f32 = 160.0;

/// What the pane asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SchAction {
    /// A name picked in the PDF: select it on the board.
    Pick(String),
    OpenDialog,
    /// Open a Part Find hit: its schematic, and the matching board if any.
    OpenHit(PartFindHit),
    PickFolder,
    /// A rectangle drawn in note mode: add a note on it.
    NoteRegion {
        page: usize,
        rect: freebv_store::PdfRect,
    },
    /// A region note's marker was clicked.
    EditNote(freebv_store::Id),
}

struct Detail {
    tex: TextureHandle,
    page: usize,
    region: PRect,
    opts: RenderOptions,
}

/// Everything about one open PDF.
struct Doc {
    worker: Worker,
    pages: Vec<PageSize>,
    text: Option<Arc<TextIndex>>,
    progress: (usize, usize),
    previews: HashMap<usize, (TextureHandle, RenderOptions)>,
    asked_previews: HashMap<usize, RenderOptions>,
    detail: Option<Detail>,
    last_detail: Option<(usize, PRect, f32, RenderOptions)>,
}

#[derive(Default)]
pub struct PartFindUi {
    pub open: bool,
    pub folder: String,
    pub terms: String,
    pub radius_mm: f32,
    pub depth: usize,
    pub mode: freebv_pdf::MatchMode,
    running: Option<PartFind>,
    pub hits: Vec<PartFindHit>,
    progress: (usize, usize, String),
    skipped: usize,
    pub finished: bool,
}

pub struct SchematicPane {
    doc: Option<Doc>,
    pub path: Option<PathBuf>,
    /// Shown on its own, filling the window (no board open): no dock or
    /// pop-out controls.
    pub standalone: bool,
    pub error: Option<String>,
    pub page: usize,
    /// Page point at the middle of the view.
    center: (f32, f32),
    /// Screen points per page point.
    zoom: f32,
    fit_pending: bool,
    view_changed: f64,
    last_view: Option<(usize, (f32, f32), f32, ScreenRect)>,
    viewport: ScreenRect,
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub current: usize,
    /// "part R12", "net PP3V3" or the typed query, for the status line.
    pub source: String,
    pub variant: Option<String>,
    /// A search asked for before the text was ready.
    pending_search: Option<(String, String)>,
    /// Where to go once the document has opened (Part Find hits).
    pending_goto: Option<(usize, PRect)>,
    flash: Option<(usize, PRect, f64)>,
    hover: Option<(usize, PRect)>,
    focus_query: bool,
    pub part_find: PartFindUi,
    next_id: u64,
    /// The open PDF's BLAKE3 hash, the id region notes refer to.
    pub doc_blob: Option<freebv_store::BlobId>,
    /// Dragging draws a rectangle for a note instead of panning.
    pub note_mode: bool,
    /// Region notes on this PDF: id, page, rectangle fractions, first line.
    pub regions: Vec<(freebv_store::Id, usize, [f32; 4], String)>,
    note_drag: Option<Pos2>,
}

impl Default for SchematicPane {
    fn default() -> Self {
        SchematicPane {
            doc: None,
            path: None,
            standalone: false,
            error: None,
            page: 0,
            center: (0.0, 0.0),
            zoom: 1.0,
            fit_pending: true,
            view_changed: 0.0,
            last_view: None,
            viewport: ScreenRect::from_min_size(Pos2::ZERO, Vec2::splat(400.0)),
            query: String::new(),
            hits: Vec::new(),
            current: 0,
            source: String::new(),
            variant: None,
            pending_search: None,
            pending_goto: None,
            flash: None,
            hover: None,
            focus_query: false,
            part_find: PartFindUi {
                radius_mm: 10.0,
                depth: 2,
                ..PartFindUi::default()
            },
            next_id: 1,
            doc_blob: None,
            note_mode: false,
            regions: Vec::new(),
            note_drag: None,
        }
    }
}

fn render_opts(s: &SchematicSettings) -> RenderOptions {
    RenderOptions {
        invert: s.invert,
        antialias: s.antialias,
    }
}

fn to_texture(ctx: &egui::Context, name: &str, img: &freebv_pdf::Image) -> TextureHandle {
    let ci =
        ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
    ctx.load_texture(name, ci, TextureOptions::LINEAR)
}

impl SchematicPane {
    pub fn is_open(&self) -> bool {
        self.doc.is_some()
    }

    /// The document's text, once extracted.
    pub fn text(&self) -> Option<&Arc<TextIndex>> {
        self.doc.as_ref().and_then(|d| d.text.as_ref())
    }

    pub fn page_count(&self) -> usize {
        self.doc.as_ref().map_or(0, |d| d.pages.len())
    }

    /// Opens a PDF, replacing the current one.
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let c = ctx.clone();
        let worker = Worker::open(path.clone(), move || c.request_repaint());
        self.doc = Some(Doc {
            worker,
            pages: Vec::new(),
            text: None,
            progress: (0, 0),
            previews: HashMap::new(),
            asked_previews: HashMap::new(),
            detail: None,
            last_detail: None,
        });
        // Hashing is fast (BLAKE3, a few ms for a big schematic).
        self.doc_blob = freebv_store::file_id(&path);
        self.path = Some(path);
        self.error = None;
        self.page = 0;
        self.fit_pending = true;
        self.hits.clear();
        self.current = 0;
        self.variant = None;
        self.flash = None;
        self.hover = None;
        self.last_view = None;
    }

    pub fn close(&mut self) {
        self.doc = None;
        self.path = None;
        self.doc_blob = None;
        self.note_mode = false;
        self.error = None;
        self.hits.clear();
        self.pending_search = None;
        self.pending_goto = None;
    }

    pub fn file_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------ background

    /// Takes in rendered pages and text. Call once per frame.
    pub fn poll(&mut self, ctx: &egui::Context, s: &SchematicSettings) {
        if let Some(pf) = &self.part_find.running {
            for e in pf.poll() {
                match e {
                    PartFindEvent::Progress {
                        done,
                        total,
                        current,
                    } => {
                        self.part_find.progress = (
                            done,
                            total,
                            current
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        )
                    }
                    PartFindEvent::Hit(h) => self.part_find.hits.push(h),
                    PartFindEvent::Skipped(..) => self.part_find.skipped += 1,
                    PartFindEvent::Finished { .. } => self.part_find.finished = true,
                }
            }
            if self.part_find.finished {
                self.part_find.running = None;
            }
        }

        let Some(doc) = &mut self.doc else { return };
        let mut text_ready = false;
        for e in doc.worker.poll() {
            match e {
                Event::Opened { pages } => {
                    doc.pages = pages;
                    self.fit_pending = true;
                    if self.page >= doc.pages.len() {
                        self.page = 0;
                    }
                }
                Event::TextProgress(d, t) => doc.progress = (d, t),
                Event::TextReady(ix) => {
                    doc.progress = (ix.pages.len(), ix.pages.len());
                    doc.text = Some(ix);
                    text_ready = true;
                }
                Event::Rendered {
                    request,
                    image,
                    region,
                } => match request.kind {
                    RenderKind::Preview => {
                        let tex = to_texture(ctx, "schematic-preview", &image);
                        doc.previews.insert(request.page, (tex, request.opts));
                    }
                    RenderKind::Detail => {
                        doc.detail = Some(Detail {
                            tex: to_texture(ctx, "schematic-detail", &image),
                            page: request.page,
                            region,
                            opts: request.opts,
                        });
                    }
                },
                Event::Failed(e) => self.error = Some(e),
            }
        }
        // Keep previews of nearby pages only.
        if doc.previews.len() > PREVIEW_CACHE {
            let page = self.page;
            let mut keys: Vec<usize> = doc.previews.keys().copied().collect();
            keys.sort_by_key(|k| k.abs_diff(page));
            for k in keys.into_iter().skip(PREVIEW_CACHE) {
                doc.previews.remove(&k);
                doc.asked_previews.remove(&k);
            }
        }
        if text_ready {
            if let Some((q, src)) = self.pending_search.take() {
                self.search(&q, &src, s);
            }
        }
        if let Some((page, rect)) = self.pending_goto {
            if !self.doc.as_ref().is_some_and(|d| d.pages.is_empty()) {
                self.pending_goto = None;
                self.goto_rect(page, rect, s);
                self.flash = Some((page, rect, ctx.input(|i| i.time)));
            }
        }
    }

    // --------------------------------------------------------------- search

    /// Searches the schematic for `query`. `source` describes it for the
    /// status line ("part R12"). Jumps to the first hit.
    pub fn search(&mut self, query: &str, source: &str, s: &SchematicSettings) {
        self.query = query.to_string();
        self.source = source.to_string();
        let Some(text) = self.text().cloned() else {
            self.pending_search = Some((query.to_string(), source.to_string()));
            self.hits.clear();
            self.variant = None;
            return;
        };
        let opts = SearchOptions {
            mode: s.match_mode,
            case_sensitive: s.case_sensitive,
            variants: s.variants,
        };
        let r = freebv_pdf::search(&text, query, &opts);
        self.hits = r.hits;
        self.variant = r.variant;
        self.current = 0;
        if !self.hits.is_empty() {
            self.goto_hit(0, s);
        }
    }

    pub fn goto_hit(&mut self, i: usize, s: &SchematicSettings) {
        if self.hits.is_empty() {
            return;
        }
        self.current = i % self.hits.len();
        let h = self.hits[self.current].clone();
        self.goto_rect(h.page, h.rect, s);
    }

    pub fn next_hit(&mut self, s: &SchematicSettings) {
        if !self.hits.is_empty() {
            self.goto_hit((self.current + 1) % self.hits.len(), s);
        }
    }

    pub fn prev_hit(&mut self, s: &SchematicSettings) {
        if !self.hits.is_empty() {
            self.goto_hit((self.current + self.hits.len() - 1) % self.hits.len(), s);
        }
    }

    fn goto_rect(&mut self, page: usize, r: PRect, s: &SchematicSettings) {
        self.set_page(page);
        self.fit_pending = false;
        self.center = r.center();
        if s.zoom_to_hit {
            let vp = self.viewport;
            let want = vp.width().min(vp.height()) / HIT_VIEW_PT.max(r.width() * 3.0);
            self.zoom = want.max(self.fit_zoom());
        }
    }

    pub fn set_page(&mut self, page: usize) {
        let n = self.page_count();
        if n == 0 {
            return;
        }
        let page = page.min(n - 1);
        if page != self.page {
            self.page = page;
            self.fit_pending = true;
        }
    }

    // ----------------------------------------------------------------- view

    /// Page point at the view's middle, and the zoom.
    #[cfg(test)]
    pub fn view(&self) -> ((f32, f32), f32) {
        (self.center, self.zoom)
    }

    #[cfg(test)]
    pub fn viewport(&self) -> ScreenRect {
        self.viewport
    }

    fn page_size(&self) -> Option<PageSize> {
        self.doc.as_ref()?.pages.get(self.page).copied()
    }

    fn fit_zoom(&self) -> f32 {
        let Some(p) = self.page_size() else {
            return 1.0;
        };
        let vp = self.viewport;
        (vp.width() / p.width).min(vp.height() / p.height) * 0.97
    }

    pub fn fit_page(&mut self) {
        if let Some(p) = self.page_size() {
            self.zoom = self.fit_zoom();
            self.center = (p.width / 2.0, p.height / 2.0);
            self.fit_pending = false;
        }
    }

    pub fn fit_width(&mut self) {
        if let Some(p) = self.page_size() {
            self.zoom = self.viewport.width() / p.width * 0.98;
            self.center.0 = p.width / 2.0;
            self.fit_pending = false;
        }
    }

    pub fn zoom_by(&mut self, f: f32, at: Option<Pos2>) {
        let at = at.unwrap_or(self.viewport.center());
        let before = self.to_page(at);
        self.zoom = (self.zoom * f).clamp(0.02, 200.0);
        let after = self.to_page(at);
        self.center.0 += before.0 - after.0;
        self.center.1 += before.1 - after.1;
    }

    fn xf(&self) -> ViewXf {
        ViewXf {
            center: self.center,
            zoom: self.zoom,
            vp: self.viewport,
        }
    }

    fn to_page(&self, p: Pos2) -> (f32, f32) {
        self.xf().to_page(p)
    }

    fn rect_to_screen(&self, r: &PRect) -> ScreenRect {
        self.xf().rect(r)
    }

    /// The token under a screen position on the current page.
    fn token_at(&self, p: Pos2) -> Option<(String, PRect)> {
        let text = self.text()?;
        let page = text.pages.get(self.page)?;
        let (x, y) = self.to_page(p);
        let slack = 3.0 / self.zoom;
        page.word_at(x, y, slack)?.token_at(x, y)
    }

    // ------------------------------------------------------------------- UI

    /// The whole pane: header with controls, then the page.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut SchematicSettings,
        popped: bool,
    ) -> Vec<SchAction> {
        let mut acts = Vec::new();
        self.header(ui, s, popped, &mut acts);
        ui.separator();
        self.page_view(ui, s, &mut acts);
        acts
    }

    fn header(
        &mut self,
        ui: &mut egui::Ui,
        s: &mut SchematicSettings,
        popped: bool,
        acts: &mut Vec<SchAction>,
    ) {
        ui.horizontal(|ui| {
            let tip = if self.standalone {
                "Open another PDF"
            } else {
                "Open a schematic for this board"
            };
            if ui.button("Open PDF…").on_hover_text(tip).clicked() {
                acts.push(SchAction::OpenDialog);
            }
            let standalone = self.standalone;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if standalone {
                    self.options_button(ui, s);
                    return;
                }
                let (label, tip) = if popped {
                    ("Dock", "Put the schematic back in the main window")
                } else {
                    ("Pop out", "Show the schematic in its own window")
                };
                if ui.button(label).on_hover_text(tip).clicked() {
                    s.popped_out = !popped;
                }
                if !popped {
                    egui::ComboBox::from_id_salt("sch-dock")
                        .selected_text(s.dock.label())
                        .width(70.0)
                        .show_ui(ui, |ui| {
                            for d in Dock::ALL {
                                ui.selectable_value(&mut s.dock, d, d.label());
                            }
                        })
                        .response
                        .on_hover_text("Where the pane docks");
                }
                self.options_button(ui, s);
            });
        });
        if let Some(path) = &self.path {
            ui.add(egui::Label::new(RichText::new(self.file_name()).strong()).truncate())
                .on_hover_text(path.display().to_string());
        }
        if self.doc.is_none() {
            return;
        }
        ui.horizontal(|ui| {
            let n = self.page_count();
            if ui
                .add_enabled(self.page > 0, egui::Button::new("<"))
                .on_hover_text("Previous page (PgUp)")
                .clicked()
            {
                self.set_page(self.page.saturating_sub(1));
            }
            let mut p = self.page + 1;
            let r = ui.add(
                egui::DragValue::new(&mut p)
                    .range(1..=n.max(1))
                    .suffix(format!(" / {n}")),
            );
            if r.changed() {
                self.set_page(p.saturating_sub(1));
            }
            if ui
                .add_enabled(self.page + 1 < n, egui::Button::new(">"))
                .on_hover_text("Next page (PgDn)")
                .clicked()
            {
                self.set_page(self.page + 1);
            }
            ui.separator();
            ui.toggle_value(&mut self.note_mode, "Add note")
                .on_hover_text("Draw a rectangle on the page to add a note there");
            if ui.button("Fit").on_hover_text("Fit the page").clicked() {
                self.fit_page();
            }
            if ui
                .button("Width")
                .on_hover_text("Fit the page width")
                .clicked()
            {
                self.fit_width();
            }
            if ui.button("+").clicked() {
                self.zoom_by(s.zoom_rate * s.zoom_rate, None);
            }
            if ui.button("-").clicked() {
                self.zoom_by(1.0 / (s.zoom_rate * s.zoom_rate), None);
            }
        });
        ui.horizontal(|ui| {
            let te = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search the schematic")
                    .desired_width(150.0),
            );
            if self.focus_query {
                te.request_focus();
                self.focus_query = false;
            }
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter || ui.button("Find").clicked() {
                let q = self.query.clone();
                if enter && q == self.source && !self.hits.is_empty() {
                    self.next_hit(s);
                } else {
                    self.search(&q, &q, s);
                }
                if enter {
                    te.request_focus();
                }
            }
            let n = self.hits.len();
            if ui
                .add_enabled(n > 1, egui::Button::new("Prev"))
                .on_hover_text("Previous hit (Shift+F3)")
                .clicked()
            {
                self.prev_hit(s);
            }
            if ui
                .add_enabled(n > 1, egui::Button::new("Next"))
                .on_hover_text("Next hit (F3)")
                .clicked()
            {
                self.next_hit(s);
            }
            if n > 0 {
                ui.label(format!("{} / {n}", self.current + 1));
            } else if !self.source.is_empty() && self.pending_search.is_none() {
                ui.label(RichText::new("no hits").italics());
            }
        });
        if let Some(doc) = &self.doc {
            if doc.text.is_none() && doc.progress.1 > 0 {
                ui.label(
                    RichText::new(format!(
                        "Reading text: page {} of {}",
                        doc.progress.0, doc.progress.1
                    ))
                    .small(),
                );
            }
        }
        if let Some(v) = &self.variant {
            ui.label(
                RichText::new(format!("{} not found as is; showing {v}", self.source))
                    .small()
                    .italics(),
            );
        }
        if self.hits.len() > 1 {
            let pages = n_pages_with_hits(&self.hits);
            egui::CollapsingHeader::new(format!(
                "{} hits on {pages} page{}",
                self.hits.len(),
                if pages == 1 { "" } else { "s" }
            ))
            .id_salt("sch-hits")
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(120.0)
                    .show(ui, |ui| {
                        let mut go = None;
                        for (i, h) in self.hits.iter().enumerate() {
                            let label = format!("p{}  {}", h.page + 1, h.text);
                            if ui.selectable_label(i == self.current, label).clicked() {
                                go = Some(i);
                            }
                        }
                        if let Some(i) = go {
                            self.goto_hit(i, s);
                        }
                    });
            });
        }
    }

    /// The Options menu is full of checkboxes, a slider and a combo box, so
    /// it stays open while they are used and closes on a click outside it.
    fn options_button(&mut self, ui: &mut egui::Ui, s: &mut SchematicSettings) {
        egui::containers::menu::MenuButton::new("Options")
            .config(
                egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            )
            .ui(ui, |ui| self.options_menu(ui, s));
    }

    fn options_menu(&mut self, ui: &mut egui::Ui, s: &mut SchematicSettings) {
        ui.checkbox(&mut s.invert, "Invert colours (dark schematic)");
        ui.checkbox(&mut s.antialias, "Anti-aliasing");
        ui.horizontal(|ui| {
            ui.label("Hits");
            ui.radio_value(&mut s.hit_style, HitStyle::Filled, "Filled");
            ui.radio_value(&mut s.hit_style, HitStyle::Outline, "Outline");
        });
        ui.separator();
        ui.checkbox(&mut s.wheel_zooms, "Wheel zooms (Ctrl+wheel scrolls)");
        ui.horizontal(|ui| {
            ui.label("Zoom rate");
            ui.add(egui::Slider::new(&mut s.zoom_rate, 1.05..=2.0));
        });
        ui.checkbox(&mut s.zoom_to_hit, "Zoom in on hits");
        ui.separator();
        egui::ComboBox::from_label("Match")
            .selected_text(s.match_mode.label())
            .show_ui(ui, |ui| {
                for m in freebv_pdf::MatchMode::ALL {
                    ui.selectable_value(&mut s.match_mode, m, m.label());
                }
            });
        ui.checkbox(&mut s.case_sensitive, "Match case");
        ui.checkbox(
            &mut s.variants,
            "Try name variants (PP3V3_S5 / PP3V3_S5_REG)",
        );
        ui.separator();
        ui.checkbox(&mut s.auto_load, "Open a same-named PDF with the board");
        ui.checkbox(
            &mut s.right_click_search,
            "Right click on the board searches here (Shift+right click: menu)",
        );
        ui.separator();
        if ui.button("Part Find…").clicked() {
            self.part_find.open = true;
            ui.close();
        }
        if self.doc.is_some() && ui.button("Close schematic").clicked() {
            self.close();
            ui.close();
        }
    }

    fn page_view(&mut self, ui: &mut egui::Ui, s: &SchematicSettings, acts: &mut Vec<SchAction>) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let dark = ui.visuals().dark_mode;
        let th = crate::theme::Theme::of(ui);
        painter.rect_filled(rect, 0.0, th.sch_backdrop);
        self.viewport = rect;

        let Some(doc) = &self.doc else {
            let msg = match &self.error {
                Some(e) => e.clone(),
                None => "No schematic.\n\nOpen a PDF with the button above, or from the\n\
                         Schematic menu. A PDF named like the board opens by itself."
                    .to_string(),
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(14.0),
                ui.visuals().weak_text_color(),
            );
            return;
        };
        let Some(size) = doc.pages.get(self.page).copied() else {
            let msg = self.error.clone().unwrap_or_else(|| "Opening…".into());
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(14.0),
                ui.visuals().weak_text_color(),
            );
            return;
        };
        if self.fit_pending && rect.width() > 10.0 {
            self.fit_page();
        }

        // Navigation; in note mode the left button draws a rectangle.
        let note_drawing = self.note_mode && response.dragged_by(egui::PointerButton::Primary);
        if self.note_mode {
            if response.drag_started_by(egui::PointerButton::Primary) {
                self.note_drag = response.interact_pointer_pos();
            }
            if response.drag_stopped() {
                if let (Some(a), Some(b)) = (self.note_drag.take(), response.interact_pointer_pos())
                {
                    if (a - b).length() > 6.0 {
                        let (ax, ay) = self.to_page(a);
                        let (bx, by) = self.to_page(b);
                        let f =
                            |x: f32, y: f32| [x / size.width.max(1.0), y / size.height.max(1.0)];
                        acts.push(SchAction::NoteRegion {
                            page: self.page,
                            rect: freebv_store::PdfRect::from_fractions(f(ax, ay), f(bx, by)),
                        });
                        self.note_mode = false;
                    }
                }
            }
        }
        if (response.dragged_by(egui::PointerButton::Primary) && !note_drawing)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            let d = response.drag_delta();
            self.center.0 -= d.x / self.zoom;
            self.center.1 -= d.y / self.zoom;
        }
        let hover = response.hover_pos();
        if let Some(p) = hover {
            let line_px = ui.ctx().options(|o| o.input_options.line_scroll_speed);
            let (wheel, pinch, smooth, raw, ctrl) = ui.input(|i| {
                let (wheel, pinch) = crate::app::wheel_and_pinch(i, line_px);
                (
                    wheel,
                    pinch,
                    i.smooth_scroll_delta,
                    raw_wheel_delta(i, line_px),
                    i.modifiers.command,
                )
            });
            // A trackpad pinch always zooms. It arrives as its own zoom
            // event, not as a wheel with Ctrl held.
            if (pinch - 1.0).abs() > 1e-4 {
                self.zoom_by(pinch, Some(p));
            }
            // Wheel zoom follows the wheel at once; wheel panning keeps
            // egui's smoothing, except with Ctrl held, where egui turns the
            // wheel into zoom and leaves no scroll delta: then pan by the
            // raw wheel.
            if wheel_zooms(s.wheel_zooms, ctrl) {
                if wheel != 0.0 {
                    self.zoom_by(s.zoom_rate.powf(wheel / 50.0), Some(p));
                }
            } else {
                let scroll = if ctrl { raw } else { smooth };
                if scroll != Vec2::ZERO {
                    self.center.0 -= scroll.x / self.zoom;
                    self.center.1 -= scroll.y / self.zoom;
                }
            }
        }
        if response.hovered() || response.has_focus() {
            ui.input(|i| {
                if i.key_pressed(Key::Home) {
                    self.fit_pending = true;
                }
            });
        }

        // Keep the page from leaving the view entirely.
        self.center.0 = self.center.0.clamp(0.0, size.width);
        self.center.1 = self.center.1.clamp(0.0, size.height);

        let now = ui.input(|i| i.time);
        let view = (self.page, self.center, self.zoom, rect);
        if self.last_view != Some(view) {
            self.last_view = Some(view);
            self.view_changed = now;
        }
        let opts = render_opts(s);
        let ppp = ui.ctx().pixels_per_point();
        let page_rect = self.rect_to_screen(&size.rect());

        // Paper, preview, then the sharp render on top.
        painter.rect_filled(
            page_rect,
            0.0,
            if opts.invert {
                Color32::BLACK
            } else {
                Color32::WHITE
            },
        );
        let xf = self.xf();
        let doc = self.doc.as_mut().expect("checked");
        let uv = ScreenRect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        // A preview drawn with old options stays up until the new one lands.
        if let Some((tex, _)) = doc.previews.get(&self.page) {
            painter.image(tex.id(), page_rect, uv, Color32::WHITE);
        }
        for p in [self.page, self.page + 1, self.page.saturating_sub(1)] {
            if p < doc.pages.len() && doc.asked_previews.get(&p) != Some(&opts) {
                doc.asked_previews.insert(p, opts);
                let id = self.next_id;
                self.next_id += 1;
                doc.worker.request(RenderRequest {
                    id,
                    kind: RenderKind::Preview,
                    page: p,
                    region: PRect::default(),
                    scale: 1.0,
                    max_side: PREVIEW_SIDE,
                    opts,
                });
            }
        }
        if let Some(d) = &doc.detail {
            if d.page == self.page && d.opts == opts {
                let r = xf.rect(&d.region);
                painter.image(d.tex.id(), r, uv, Color32::WHITE);
            }
        }
        // Ask for a sharp render of the visible area once the view rests
        // and the preview would be upscaled.
        let preview_scale = PREVIEW_SIDE as f32 / size.width.max(size.height);
        let scale = self.zoom * ppp;
        if now - self.view_changed >= DETAIL_DELAY && scale > preview_scale * 1.05 {
            let (x0, y0) = xf.to_page(rect.min);
            let (x1, y1) = xf.to_page(rect.max);
            let m = ((x1 - x0) * 0.15, (y1 - y0) * 0.15);
            let region = PRect::new(x0 - m.0, y0 - m.1, x1 + m.0, y1 + m.1);
            if let Some(region) = region.intersect(&size.rect()) {
                let want = (self.page, region, scale, opts);
                let covered = doc.detail.as_ref().is_some_and(|d| {
                    d.page == self.page
                        && d.opts == opts
                        && d.region.intersect(&region) == Some(region)
                }) && doc
                    .last_detail
                    .as_ref()
                    .is_some_and(|l| (l.2 - scale).abs() < scale * 0.01);
                if !covered && doc.last_detail.as_ref() != Some(&want) {
                    doc.last_detail = Some(want);
                    let id = self.next_id;
                    self.next_id += 1;
                    doc.worker.request(RenderRequest {
                        id,
                        kind: RenderKind::Detail,
                        page: self.page,
                        region,
                        scale,
                        max_side: 0,
                        opts,
                    });
                }
            }
        } else if now - self.view_changed < DETAIL_DELAY {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(DETAIL_DELAY));
        }

        // Hits.
        let hit_col = th.sch_hit;
        let cur_col = th.sch_hit_current;
        for (i, h) in self.hits.iter().enumerate() {
            if h.page != self.page {
                continue;
            }
            let r = self.rect_to_screen(&h.rect.expand(1.0));
            let col = if i == self.current { cur_col } else { hit_col };
            match s.hit_style {
                HitStyle::Filled => {
                    painter.rect_filled(r, 2.0, col.gamma_multiply(0.45));
                    if i == self.current {
                        painter.rect_stroke(
                            r.expand(2.0),
                            3.0,
                            Stroke::new(2.0, col),
                            egui::StrokeKind::Outside,
                        );
                    }
                }
                HitStyle::Outline => {
                    let w = if i == self.current { 3.0 } else { 2.0 };
                    painter.rect_stroke(r, 2.0, Stroke::new(w, col), egui::StrokeKind::Outside);
                }
            }
        }

        // Region notes, and the rectangle being drawn.
        let note_col = th.sch_note;
        let mut clicked_note = None;
        let click_pos = response
            .clicked()
            .then(|| response.interact_pointer_pos())
            .flatten();
        for (id, page, fr, first) in &self.regions {
            if *page != self.page {
                continue;
            }
            let pr = PRect::new(
                fr[0] * size.width,
                fr[1] * size.height,
                fr[2] * size.width,
                fr[3] * size.height,
            );
            let r = self.rect_to_screen(&pr);
            painter.rect_filled(r, 2.0, note_col.gamma_multiply(0.18));
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.5, note_col),
                egui::StrokeKind::Outside,
            );
            let tag = ScreenRect::from_min_size(
                r.left_top() - Vec2::new(0.0, 16.0),
                Vec2::new(16.0, 16.0),
            );
            painter.rect_filled(tag, 2.0, note_col);
            painter.text(
                tag.center(),
                egui::Align2::CENTER_CENTER,
                "N",
                egui::FontId::proportional(11.0),
                Color32::BLACK,
            );
            if let Some(p) = click_pos {
                if tag.contains(p)
                    || (!self.note_mode && r.contains(p) && self.token_at(p).is_none())
                {
                    clicked_note = Some(*id);
                }
            }
            if hover.is_some_and(|p| tag.contains(p) || r.contains(p)) && !first.is_empty() {
                painter.text(
                    r.left_bottom() + Vec2::new(0.0, 4.0),
                    egui::Align2::LEFT_TOP,
                    first,
                    egui::FontId::proportional(12.0),
                    if dark { Color32::WHITE } else { Color32::BLACK },
                );
            }
        }
        if let Some(id) = clicked_note {
            acts.push(SchAction::EditNote(id));
        }
        if let (Some(a), Some(b)) = (self.note_drag, hover.filter(|_| note_drawing)) {
            let r = ScreenRect::from_two_pos(a, b);
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(1.5, note_col),
                egui::StrokeKind::Outside,
            );
        }

        // Hover and picking.
        self.hover = hover
            .and_then(|p| self.token_at(p))
            .map(|(_, r)| (self.page, r));
        if let Some((_, r)) = self.hover {
            let sr = self.rect_to_screen(&r.expand(0.8));
            painter.line_segment(
                [sr.left_bottom(), sr.right_bottom()],
                Stroke::new(1.5, th.sch_hover),
            );
        }
        if response.secondary_clicked() || response.double_clicked() {
            if let Some(p) = response.interact_pointer_pos() {
                if let Some((t, r)) = self.token_at(p) {
                    self.flash = Some((self.page, r, now));
                    acts.push(SchAction::Pick(t));
                }
            }
        }
        if let Some((page, r, t0)) = self.flash {
            let t = ((now - t0) / FLASH_SECONDS) as f32;
            if t > 1.0 {
                self.flash = None;
            } else if page == self.page {
                // Blink three times.
                let on = ((t * 6.0) as u32).is_multiple_of(2);
                if on {
                    let sr = self.rect_to_screen(&r.expand(1.5));
                    painter.rect_filled(sr, 2.0, {
                        let c = th.sch_flash;
                        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 110)
                    });
                    painter.rect_stroke(
                        sr,
                        2.0,
                        Stroke::new(2.0, th.sch_flash),
                        egui::StrokeKind::Outside,
                    );
                }
                ui.ctx().request_repaint();
            }
        }
        if let Some(e) = &self.error {
            painter.text(
                rect.left_bottom() + Vec2::new(6.0, -6.0),
                egui::Align2::LEFT_BOTTOM,
                e,
                egui::FontId::proportional(12.0),
                th.sch_error,
            );
        }
        if self.hover.is_some() {
            response.on_hover_text_at_pointer("Right click or double click: select on the board");
        }
    }

    /// Keys that work wherever the pointer is: PgUp/PgDn and F3.
    pub fn handle_keys(&mut self, ctx: &egui::Context, s: &SchematicSettings) {
        if self.doc.is_none() || ctx.egui_wants_keyboard_input() {
            return;
        }
        let (up, down, f3, shift) = ctx.input(|i| {
            (
                i.key_pressed(Key::PageUp),
                i.key_pressed(Key::PageDown),
                i.key_pressed(Key::F3),
                i.modifiers.shift,
            )
        });
        if up {
            self.set_page(self.page.saturating_sub(1));
        }
        if down {
            self.set_page(self.page + 1);
        }
        if f3 {
            if shift {
                self.prev_hit(s);
            } else {
                self.next_hit(s);
            }
        }
    }

    /// Screen position of the current hit, when it is on the shown page.
    #[cfg(test)]
    pub fn current_hit_screen(&self) -> Option<Pos2> {
        let h = self.hits.get(self.current)?;
        (h.page == self.page).then(|| {
            let (x, y) = h.rect.center();
            self.xf().to_screen(x, y)
        })
    }

    pub fn focus_search(&mut self) {
        self.focus_query = true;
    }

    /// Opens `path` and, once loaded, shows `rect` on `page`.
    pub fn open_at(&mut self, ctx: &egui::Context, path: PathBuf, page: usize, rect: PRect) {
        if self.path.as_deref() != Some(path.as_path()) {
            self.open(ctx, path);
        }
        self.pending_goto = Some((page, rect));
    }

    // ------------------------------------------------------------ Part Find

    pub fn part_find_window(&mut self, ctx: &egui::Context, acts: &mut Vec<SchAction>) {
        if !self.part_find.open {
            return;
        }
        let mut open = true;
        let pf = &mut self.part_find;
        egui::Window::new("Part Find")
            .open(&mut open)
            .default_width(420.0)
            .show(ctx, |ui| {
                ui.label("Find places in a folder of schematics where several strings sit close together, like a part's value, voltage and size.");
                egui::Grid::new("pf").num_columns(2).show(ui, |ui| {
                    ui.label("Folder");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut pf.folder).desired_width(260.0));
                        if ui.button("…").clicked() {
                            acts.push(SchAction::PickFolder);
                        }
                    });
                    ui.end_row();
                    ui.label("Strings");
                    ui.add(
                        egui::TextEdit::singleline(&mut pf.terms)
                            .hint_text("1uF 16V 0201")
                            .desired_width(260.0),
                    );
                    ui.end_row();
                    ui.label("Within");
                    ui.add(egui::DragValue::new(&mut pf.radius_mm).range(0.5..=200.0).suffix(" mm"));
                    ui.end_row();
                    ui.label("Subfolder depth");
                    ui.add(egui::DragValue::new(&mut pf.depth).range(0..=10));
                    ui.end_row();
                    ui.label("Match");
                    egui::ComboBox::from_id_salt("pf-mode")
                        .selected_text(pf.mode.label())
                        .show_ui(ui, |ui| {
                            for m in freebv_pdf::MatchMode::ALL {
                                ui.selectable_value(&mut pf.mode, m, m.label());
                            }
                        });
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    let running = pf.running.is_some();
                    let terms: Vec<String> = pf
                        .terms
                        .split([' ', ',', ';'])
                        .filter(|t| !t.is_empty())
                        .map(str::to_string)
                        .collect();
                    let ready = !running && !terms.is_empty() && Path::new(&pf.folder).is_dir();
                    if ui.add_enabled(ready, egui::Button::new("Search")).clicked() {
                        pf.hits.clear();
                        pf.skipped = 0;
                        pf.finished = false;
                        pf.progress = (0, 0, String::new());
                        let c = ui.ctx().clone();
                        pf.running = Some(PartFind::start(
                            PathBuf::from(&pf.folder),
                            pf.depth,
                            PartFindQuery {
                                terms,
                                radius: pf.radius_mm / 25.4 * 72.0,
                                mode: pf.mode,
                                case_sensitive: false,
                            },
                            move || c.request_repaint(),
                        ));
                    }
                    if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                        if let Some(r) = &pf.running {
                            r.stop();
                        }
                    }
                    if running {
                        ui.spinner();
                        ui.label(format!(
                            "{} / {}  {}",
                            pf.progress.0, pf.progress.1, pf.progress.2
                        ));
                    } else if pf.finished {
                        let mut msg = format!("{} hits", pf.hits.len());
                        if pf.skipped > 0 {
                            msg += &format!(", {} files unreadable", pf.skipped);
                        }
                        ui.label(msg);
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for h in &pf.hits {
                        let name = h
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let label = format!("{name}  p{}  {}", h.page + 1, h.cluster.texts.join(" "));
                        if ui
                            .selectable_label(false, label)
                            .on_hover_text(h.path.display().to_string())
                            .clicked()
                        {
                            acts.push(SchAction::OpenHit(h.clone()));
                        }
                    }
                });
            });
        if !open {
            if let Some(r) = &self.part_find.running {
                r.stop();
            }
        }
        self.part_find.open = open;
    }
}

/// Page points to screen and back, copied out so it can be used while the
/// document is borrowed.
#[derive(Debug, Clone, Copy)]
struct ViewXf {
    center: (f32, f32),
    zoom: f32,
    vp: ScreenRect,
}

impl ViewXf {
    fn to_screen(self, x: f32, y: f32) -> Pos2 {
        let c = self.vp.center();
        Pos2::new(
            c.x + (x - self.center.0) * self.zoom,
            c.y + (y - self.center.1) * self.zoom,
        )
    }

    fn to_page(self, p: Pos2) -> (f32, f32) {
        let c = self.vp.center();
        (
            self.center.0 + (p.x - c.x) / self.zoom,
            self.center.1 + (p.y - c.y) / self.zoom,
        )
    }

    fn rect(self, r: &PRect) -> ScreenRect {
        ScreenRect::from_min_max(self.to_screen(r.x0, r.y0), self.to_screen(r.x1, r.y1))
    }
}

fn n_pages_with_hits(hits: &[SearchHit]) -> usize {
    let mut pages: Vec<usize> = hits.iter().map(|h| h.page).collect();
    pages.dedup();
    pages.sort_unstable();
    pages.dedup();
    pages.len()
}

/// Whether the wheel zooms the page: the setting, swapped while the
/// command key (Ctrl, or Cmd on a Mac) is held.
fn wheel_zooms(setting: bool, command: bool) -> bool {
    setting != command
}

/// This frame's wheel movement in points, both axes, straight from the
/// wheel events. egui's own scroll delta is empty while Ctrl is held, as
/// it turns the wheel into zoom. Shift turns a vertical wheel sideways.
fn raw_wheel_delta(i: &egui::InputState, line_px: f32) -> Vec2 {
    let mut sum = Vec2::ZERO;
    for e in &i.events {
        if let egui::Event::MouseWheel {
            unit,
            delta,
            modifiers,
            phase: egui::TouchPhase::Move,
            ..
        } = e
        {
            let d = match unit {
                egui::MouseWheelUnit::Point => *delta,
                egui::MouseWheelUnit::Line => *delta * line_px,
                egui::MouseWheelUnit::Page => *delta * i.viewport_rect().height(),
            };
            sum += if modifiers.shift && d.x == 0.0 {
                Vec2::new(d.y, 0.0)
            } else {
                d
            };
        }
    }
    sum
}

#[cfg(test)]
mod wheel_tests {
    use super::wheel_zooms;

    #[test]
    fn ctrl_swaps_the_wheel_setting() {
        assert!(wheel_zooms(true, false));
        assert!(!wheel_zooms(true, true));
        assert!(!wheel_zooms(false, false));
        assert!(wheel_zooms(false, true));
    }
}
