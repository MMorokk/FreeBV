//! Keeps notes and readings in sync with the servers the user turned it on
//! for (Servers window, Account page).
//!
//! A sync runs in the background in three steps: send the records changed
//! here (and the photos they need), then fetch what changed on the server
//! since last time, then fetch photos of new notes. The board files on disk
//! and the open board are only touched on the UI thread, when the job is
//! done, so an edit made meanwhile is never lost: it differs from what the
//! server has and goes up next time.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use freebv_client::api::perm::builtin;
use freebv_client::api::sync::{SyncItem, SyncPush, SyncQuery, SyncRecord, MAX_ITEMS};
use freebv_client::Client;
use freebv_store::{BlobId, BoardRecords, Photo, Store};

use crate::servers_ui::{describe, poll, SavedServer, Task};

/// How often servers with sync on are synced while FreeBV runs.
const EVERY: Duration = Duration::from_secs(180);
/// A push stays well under the server's 1 MB request limit.
const PUSH_BYTES: usize = 600 << 10;
const PUSH_ITEMS: usize = 200;

/// The sync bookkeeping key: one per server and account.
pub fn key(s: &SavedServer) -> String {
    format!("{}#{}", s.address, s.username)
}

/// What the Account page shows for a server.
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub running: bool,
    /// When the last sync finished, ms since the epoch.
    pub last_ms: u64,
    pub error: Option<String>,
    /// Space used on the server and the limit.
    pub used: Option<(u64, u64)>,
    /// Records sent and received by the last sync.
    pub sent: usize,
    pub received: usize,
    /// Notes left out because their photos can't be uploaded.
    pub skipped: usize,
}

/// What the job needs from the UI thread.
struct Plan {
    key: String,
    cursor: u64,
    changes: Vec<BoardRecords>,
    /// Photos the server doesn't have from us yet, and where they are.
    photos: BTreeMap<BlobId, Option<PathBuf>>,
    store: Store,
}

struct Outcome {
    key: String,
    result: Result<Done, String>,
}

struct Done {
    pushed: Vec<BoardRecords>,
    pulled: Vec<BoardRecords>,
    cursor: u64,
    uploaded: Vec<BlobId>,
    used: Option<(u64, u64)>,
    skipped: usize,
}

#[derive(Default)]
pub struct NotesSync {
    task: Option<Task<Outcome>>,
    /// Servers waiting for a sync, by key.
    queue: Vec<String>,
    next_auto: Option<Instant>,
    pub status: HashMap<String, Status>,
}

impl NotesSync {
    /// Syncs this server soon.
    pub fn request(&mut self, s: &SavedServer) {
        let k = key(s);
        if !self.queue.contains(&k) {
            self.queue.push(k);
        }
    }

    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    /// Starts, finishes and schedules syncs. Call every frame.
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        servers: &[SavedServer],
        notes: &mut crate::notes::Notes,
        scene: Option<&crate::scene::Scene>,
    ) {
        let Some(store) = notes.store.clone() else {
            return;
        };
        if let Some(o) = poll(&mut self.task) {
            self.finish(&store, o, notes, scene);
        }
        let on: Vec<&SavedServer> = servers
            .iter()
            .filter(|s| s.sync && s.token.is_some())
            .collect();
        let now = Instant::now();
        if self.next_auto.is_none_or(|t| now >= t) {
            self.next_auto = Some(now + EVERY);
            for s in &on {
                self.request(s);
            }
        }
        if self.task.is_some() {
            return;
        }
        while let Some(k) = self.queue.first().cloned() {
            self.queue.remove(0);
            let Some(s) = on.iter().find(|s| key(s) == k) else {
                continue;
            };
            self.start(ctx, &store, s, notes);
            break;
        }
        // Wake up for the next automatic sync even when idle.
        if !on.is_empty() {
            ctx.request_repaint_after(EVERY);
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        s: &SavedServer,
        notes: &mut crate::notes::Notes,
    ) {
        let k = key(s);
        let st = self.status.entry(k.clone()).or_default();
        let client = match s.client() {
            Ok(c) => c,
            Err(e) => {
                st.error = Some(describe(&e));
                return;
            }
        };
        st.running = true;
        // What is on disk is what gets compared; the open board is saved
        // on every change already, this makes sure.
        if notes.board.is_some() {
            notes.save();
        }
        let sync = store.load_sync(&k);
        let changes = store.local_changes(&sync);
        let mut photos = BTreeMap::new();
        for b in &changes {
            for n in b.live_notes() {
                for p in &n.photos {
                    if !sync.photos.contains(&p.blob) {
                        photos.insert(p.blob, store.cached_blob(&p.blob, &p.name));
                    }
                }
            }
        }
        let plan = Plan {
            key: k,
            cursor: sync.cursor,
            changes,
            photos,
            store: store.clone(),
        };
        self.task = Some(Task::spawn(ctx, move || {
            let key = plan.key.clone();
            Outcome {
                key,
                result: run(&client, plan),
            }
        }));
    }

    fn finish(
        &mut self,
        store: &Store,
        o: Outcome,
        notes: &mut crate::notes::Notes,
        scene: Option<&crate::scene::Scene>,
    ) {
        let st = self.status.entry(o.key.clone()).or_default();
        st.running = false;
        let d = match o.result {
            Ok(d) => d,
            Err(e) => {
                st.error = Some(e);
                return;
            }
        };
        let mut error = None;
        let open = notes.state.records.board;
        for recs in &d.pulled {
            let Some(id) = recs.board else { continue };
            if open == Some(id) {
                if notes.state.records.merge(recs.clone()) > 0 {
                    notes.state.pick_sets();
                    notes.save();
                    if let Some(sc) = scene {
                        notes.rebuild_marks(sc);
                    }
                }
            } else if let Err(e) = store.merge_board(id, recs.clone()) {
                error = Some(format!("Could not save synced notes: {e}"));
            }
        }
        let mut sync = store.load_sync(&o.key);
        for r in d.pushed.iter().chain(&d.pulled) {
            sync.mark(r);
        }
        sync.cursor = d.cursor;
        sync.photos.extend(d.uploaded);
        sync.last_ms = freebv_store::proto::now_ms();
        if error.is_none() {
            if let Err(e) = store.save_sync(&o.key, &sync) {
                error = Some(format!("Could not save sync state: {e}"));
            }
        }
        *st = Status {
            running: false,
            last_ms: sync.last_ms,
            error,
            used: d.used.or(st.used),
            sent: d.pushed.iter().map(count).sum(),
            received: d.pulled.iter().map(count).sum(),
            skipped: d.skipped,
        };
    }
}

fn count(r: &BoardRecords) -> usize {
    r.notes.len() + r.sets.len() + r.readings.len()
}

fn items(r: &BoardRecords) -> Vec<SyncItem> {
    let Some(board) = r.board else {
        return Vec::new();
    };
    let item = |record| SyncItem { board, record };
    r.notes
        .iter()
        .cloned()
        .map(|n| item(SyncRecord::Note(n)))
        .chain(r.sets.iter().cloned().map(|s| item(SyncRecord::Set(s))))
        .chain(
            r.readings
                .iter()
                .cloned()
                .map(|x| item(SyncRecord::Reading(x))),
        )
        .collect()
}

/// Groups items by board.
fn group(items: Vec<SyncItem>) -> Vec<BoardRecords> {
    let mut by: BTreeMap<BlobId, BoardRecords> = BTreeMap::new();
    for i in items {
        let b = by.entry(i.board).or_insert_with(|| BoardRecords {
            board: Some(i.board),
            ..BoardRecords::default()
        });
        match i.record {
            SyncRecord::Note(n) => b.notes.push(n),
            SyncRecord::Set(s) => b.sets.push(s),
            SyncRecord::Reading(r) => b.readings.push(r),
        }
    }
    by.into_values().collect()
}

/// The network part of a sync. Runs on a background thread.
fn run(c: &Client, mut plan: Plan) -> Result<Done, String> {
    let me = c.me().map_err(|e| describe(&e))?;
    let can_files = me
        .permissions
        .iter()
        .any(|p| p == builtin::PRIVATE_FILES || p == builtin::UPLOAD);

    // Photos first: a note naming a photo the server can't give back to us
    // is refused. Notes whose photos can't go up wait for later.
    let mut uploaded = Vec::new();
    let mut failed: Vec<BlobId> = Vec::new();
    for (blob, path) in &plan.photos {
        match path {
            Some(p) if can_files => match c.upload_file(p, true) {
                Ok(_) => uploaded.push(*blob),
                Err(e) => return Err(format!("Uploading a photo: {}", describe(&e))),
            },
            _ => failed.push(*blob),
        }
    }
    let mut skipped = 0;
    for b in &mut plan.changes {
        b.notes.retain(|n| {
            let ok = n.meta.is_deleted() || !n.photos.iter().any(|p| failed.contains(&p.blob));
            if !ok {
                skipped += 1;
            }
            ok
        });
    }
    plan.changes.retain(|b| !b.is_empty());

    // Send in batches under the request size limit.
    let mut used = None;
    let all: Vec<SyncItem> = plan.changes.iter().flat_map(items).collect();
    let mut batch: Vec<SyncItem> = Vec::new();
    let mut bytes = 0;
    let send = |batch: &mut Vec<SyncItem>, used: &mut Option<(u64, u64)>| -> Result<(), String> {
        if batch.is_empty() {
            return Ok(());
        }
        let r = c
            .sync_push(&SyncPush {
                items: std::mem::take(batch),
            })
            .map_err(|e| describe(&e))?;
        *used = Some((r.used, r.quota));
        Ok(())
    };
    for it in all {
        let n = serde_json::to_vec(&it).map(|v| v.len()).unwrap_or(0);
        if !batch.is_empty() && (bytes + n > PUSH_BYTES || batch.len() >= PUSH_ITEMS) {
            send(&mut batch, &mut used)?;
            bytes = 0;
        }
        bytes += n;
        batch.push(it);
    }
    send(&mut batch, &mut used)?;

    // Then everything that changed on the server since last time.
    let mut pulled = Vec::new();
    let mut cursor = plan.cursor;
    loop {
        let page = c
            .sync_pull(&SyncQuery {
                since: cursor,
                limit: Some(MAX_ITEMS as u32),
            })
            .map_err(|e| describe(&e))?;
        pulled.extend(page.items);
        cursor = page.cursor;
        if !page.more {
            break;
        }
    }
    let pulled = group(pulled);

    // Photos of notes from elsewhere, so they show offline. A photo that
    // fails to download is only missing from view; the note is kept.
    for b in &pulled {
        for n in b.live_notes() {
            for p in &n.photos {
                fetch_photo(c, &plan.store, p);
            }
        }
    }
    Ok(Done {
        pushed: plan.changes,
        pulled,
        cursor,
        uploaded,
        used,
        skipped,
    })
}

fn fetch_photo(c: &Client, store: &Store, p: &Photo) {
    if store.cached_blob(&p.blob, &p.name).is_some() {
        return;
    }
    let dest = store.blob_path(&p.blob, &p.name);
    if let Some(d) = dest.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if c.download(&p.blob, &dest, crate::notes_ui::MAX_PHOTO_BYTES)
        .is_err()
    {
        let _ = std::fs::remove_file(&dest);
    }
}
