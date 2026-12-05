//! A background thread that owns one open schematic, so rendering and text
//! extraction never block the UI.
//!
//! The thread answers render requests first and extracts text in the gaps,
//! one page at a time, so the first page shows at once even for long
//! schematics. Stale requests are dropped: only the newest detail render is
//! kept, and previews are rendered once per page.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;

use crate::doc::{Document, Image, RenderOptions};
use crate::geom::{PRect, PageSize};
use crate::text::TextIndex;

/// What a render is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderKind {
    /// The whole page at a moderate size, shown while zooming and panning.
    Preview,
    /// The visible part of the page at screen resolution.
    Detail,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderRequest {
    pub id: u64,
    pub kind: RenderKind,
    pub page: usize,
    /// For previews, the region is ignored and `max_side` is used.
    pub region: PRect,
    pub scale: f32,
    pub max_side: u32,
    pub opts: RenderOptions,
}

#[derive(Debug)]
pub enum Event {
    Opened {
        pages: Vec<PageSize>,
    },
    /// Text extraction progress (pages done, of total).
    TextProgress(usize, usize),
    TextReady(Arc<TextIndex>),
    Rendered {
        request: RenderRequest,
        image: Image,
        region: PRect,
    },
    Failed(String),
}

enum Msg {
    Render(RenderRequest),
}

/// Handle to the thread. Dropping it stops the thread.
pub struct Worker {
    pub path: PathBuf,
    tx: Sender<Msg>,
    rx: Receiver<Event>,
}

impl Worker {
    /// Opens `path` on a new thread. `wake` is called after every event, so
    /// the UI can repaint.
    pub fn open(path: PathBuf, wake: impl Fn() + Send + 'static) -> Worker {
        let (tx, req_rx) = channel::<Msg>();
        let (ev_tx, rx) = channel::<Event>();
        let p = path.clone();
        std::thread::Builder::new()
            .name("freebv-pdf".into())
            .spawn(move || run(p, req_rx, ev_tx, wake))
            .expect("spawn pdf thread");
        Worker { path, tx, rx }
    }

    pub fn request(&self, r: RenderRequest) {
        let _ = self.tx.send(Msg::Render(r));
    }

    /// Events since the last call.
    pub fn poll(&self) -> Vec<Event> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(e) => out.push(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        out
    }
}

fn run(path: PathBuf, rx: Receiver<Msg>, tx: Sender<Event>, wake: impl Fn()) {
    let send = |e: Event| {
        let ok = tx.send(e).is_ok();
        wake();
        ok
    };
    let doc = match Document::open(&path) {
        Ok(d) => d,
        Err(e) => {
            send(Event::Failed(e.to_string()));
            return;
        }
    };
    if !send(Event::Opened {
        pages: doc.pages.clone(),
    }) {
        return;
    }
    let total = doc.pages.len();
    let mut text = TextIndex::default();
    let mut text_done = total == 0;
    if text_done {
        send(Event::TextReady(Arc::new(TextIndex::default())));
    }
    // Progress wakes the app, which redraws the whole window: on a big
    // board, a redraw for every page of a long schematic adds up.
    let mut last_progress: Option<std::time::Instant> = None;
    let mut detail: Option<RenderRequest> = None;
    let mut previews: Vec<RenderRequest> = Vec::new();
    loop {
        // Wait for work only when there is nothing else to do.
        let idle = detail.is_none() && previews.is_empty() && text_done;
        let first = if idle {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            }
        } else {
            match rx.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        };
        let mut msgs: Vec<Msg> = first.into_iter().collect();
        while let Ok(m) = rx.try_recv() {
            msgs.push(m);
        }
        for Msg::Render(r) in msgs {
            match r.kind {
                RenderKind::Detail => detail = Some(r),
                RenderKind::Preview => {
                    previews.retain(|p| p.page != r.page);
                    previews.push(r);
                }
            }
        }

        let job = detail.take().or_else(|| {
            if previews.is_empty() {
                None
            } else {
                Some(previews.remove(0))
            }
        });
        if let Some(r) = job {
            let res = match r.kind {
                RenderKind::Preview => doc.render_page(r.page, r.max_side, r.opts),
                RenderKind::Detail => doc.render(r.page, r.region, r.scale, r.opts),
            };
            let ok = match res {
                Ok((image, region)) => send(Event::Rendered {
                    request: r,
                    image,
                    region,
                }),
                Err(e) => send(Event::Failed(format!("page {}: {e}", r.page + 1))),
            };
            if !ok {
                return;
            }
            continue;
        }

        if !text_done {
            let i = text.pages.len();
            text.pages.push(doc.page_text(i).unwrap_or_default());
            if text.pages.len() == total {
                text_done = true;
                if !send(Event::TextReady(Arc::new(std::mem::take(&mut text)))) {
                    return;
                }
            } else if last_progress.is_none_or(|t| t.elapsed().as_millis() >= 100) {
                last_progress = Some(std::time::Instant::now());
                if !send(Event::TextProgress(text.pages.len(), total)) {
                    return;
                }
            }
        }
    }
}
