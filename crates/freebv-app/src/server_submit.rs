//! Sending a device for review, on servers where the user may submit but
//! not publish: files go up as staged (only the user and reviewers can see
//! them), then the device, its notes and its readings become a submission.

use std::path::PathBuf;

use freebv_client::api::submission::{SubmitRequest, MAX_RECORDS};
use freebv_client::api::sync::{SyncItem, SyncRecord};
use freebv_client::Client;
use freebv_store::{BoardRecords, Device, FileKind, Store};

use crate::servers_ui::describe;

/// The device's notes, reading sets and readings, ready to submit, and the
/// photo files those notes need. Deleted records are left out, and so are
/// notes whose photos are not on this computer.
pub fn records(store: &Store, device: &Device) -> (Vec<SyncItem>, Vec<PathBuf>, usize) {
    let mut items = Vec::new();
    let mut photos = Vec::new();
    let mut skipped = 0;
    for f in device
        .files
        .iter()
        .filter(|f| f.kind == FileKind::Boardview)
    {
        let Some(st) = store.load_for_id(&f.blob) else {
            continue;
        };
        let (got, mut need, left) = board_items(store, f.blob, &st.records);
        items.extend(got);
        photos.append(&mut need);
        skipped += left;
    }
    if items.len() > MAX_RECORDS {
        skipped += items.len() - MAX_RECORDS;
        items.truncate(MAX_RECORDS);
    }
    (items, photos, skipped)
}

fn board_items(
    store: &Store,
    board: freebv_store::BlobId,
    r: &BoardRecords,
) -> (Vec<SyncItem>, Vec<PathBuf>, usize) {
    let item = |record| SyncItem { board, record };
    let mut out = Vec::new();
    let mut photos = Vec::new();
    let mut skipped = 0;
    for n in r.live_notes() {
        let found: Option<Vec<PathBuf>> = n
            .photos
            .iter()
            .map(|p| store.cached_blob(&p.blob, &p.name))
            .collect();
        match found {
            Some(mut p) => {
                photos.append(&mut p);
                out.push(item(SyncRecord::Note(n.clone())));
            }
            None => skipped += 1,
        }
    }
    use freebv_store::Record;
    out.extend(
        r.sets
            .iter()
            .filter(|s| !s.is_deleted())
            .cloned()
            .map(|s| item(SyncRecord::Set(s))),
    );
    out.extend(
        r.readings
            .iter()
            .filter(|x| !x.is_deleted())
            .cloned()
            .map(|x| item(SyncRecord::Reading(x))),
    );
    (out, photos, skipped)
}

/// Uploads the files as staged and sends the submission. Returns a line
/// for the user.
pub fn submit(c: &Client, store: &Store, device: &Device, server: &str) -> Result<String, String> {
    let mut paths = Vec::new();
    for f in &device.files {
        let p = store
            .locate(f)
            .ok_or_else(|| format!("{} is not on this computer", f.name))?;
        paths.push((f, p));
    }
    for (f, p) in &paths {
        let stored = c
            .upload_staged(p)
            .map_err(|e| format!("{}: {}", f.name, describe(&e)))?;
        if stored.hash != f.blob {
            return Err(format!(
                "{} changed on disk since it was added to the device; add it again",
                f.name
            ));
        }
    }
    let (records, photos, skipped) = records(store, device);
    for p in &photos {
        c.upload_staged(p)
            .map_err(|e| format!("photo {}: {}", p.display(), describe(&e)))?;
    }
    // A device that is already on the server gets the files and notes added.
    let target = c.device(&device.id).ok().map(|_| device.id);
    let req = SubmitRequest {
        target,
        device: device.clone(),
        records,
        message: String::new(),
    };
    let sub = c.submit(&req).map_err(|e| describe(&e))?;
    let mut msg = format!(
        "Sent {} to {server} for review. You'll find it under Servers > Submissions.",
        sub.device.name
    );
    if skipped > 0 {
        msg.push_str(&format!(
            " {skipped} notes were left out (photos missing or too many)."
        ));
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_store::{Note, Target};

    #[test]
    fn deleted_notes_and_missing_photos_stay_out() {
        let dir = std::env::temp_dir().join(format!("fbv-submit-{}", std::process::id()));
        let store = Store::at(&dir);
        let board = freebv_store::BlobId::of(b"board");
        let mut r = BoardRecords {
            board: Some(board),
            ..Default::default()
        };
        r.notes.push(Note::new(Target::Board, "keep"));
        let mut gone = Note::new(Target::Board, "gone");
        gone.meta.delete();
        r.notes.push(gone);
        let mut photo = Note::new(Target::Board, "photo");
        photo.photos.push(freebv_store::Photo {
            blob: freebv_store::BlobId::of(b"nope"),
            name: "p.jpg".into(),
        });
        r.notes.push(photo);
        let (items, photos, skipped) = board_items(&store, board, &r);
        assert_eq!(items.len(), 1);
        assert!(photos.is_empty());
        assert_eq!(skipped, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
