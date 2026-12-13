//! Upload guard: an example server plugin for FreeBV_SRV.
//!
//! - `upload.validate`: refuses Windows and Linux executables.
//! - `submission.review`: notes submissions that bring files but no notes
//!   or readings, so a moderator looks at the files closely.
//! - `search.index`: adds the word `fbv-indexed` to every file.
//!
//! It counts the uploads it checked in its key-value store.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "server",
});

use exports::freebv::plugin::server_plugin::{
    Guest, IndexItem, Review, Submission, Upload, Verdict,
};
use freebv::plugin::server_host;
use freebv::plugin::types::Level;

struct Guard;

fn bump(key: &str) -> u64 {
    let n = match server_host::kv_get(key) {
        Ok(Some(b)) if b.len() == 8 => u64::from_le_bytes(b.try_into().unwrap_or([0; 8])),
        _ => 0,
    } + 1;
    let _ = server_host::kv_set(key, &n.to_le_bytes());
    n
}

impl Guest for Guard {
    fn hooks() -> Vec<String> {
        vec![
            "upload.validate".into(),
            "submission.review".into(),
            "search.index".into(),
        ]
    }

    fn validate_upload(u: Upload) -> Verdict {
        let n = bump("checked");
        server_host::log(Level::Info, &format!("checked {} ({n} so far)", u.hash));
        if u.head.starts_with(b"MZ") || u.head.starts_with(b"\x7fELF") {
            Verdict::Reject("programs are not allowed on this server".into())
        } else {
            Verdict::Accept
        }
    }

    fn review_submission(s: Submission) -> Review {
        Review {
            verdict: Verdict::Accept,
            note: (s.records == 0).then(|| "files only, no notes or readings".into()),
        }
    }

    fn index_terms(_item: IndexItem) -> Vec<String> {
        vec!["fbv-indexed".into()]
    }
}

export!(Guard);
