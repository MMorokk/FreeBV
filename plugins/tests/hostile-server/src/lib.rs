//! A misbehaving server plugin for the host's tests: every hook tries
//! something the host must stop.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "server",
});

use exports::freebv::plugin::server_plugin::{
    Guest, IndexItem, Review, Submission, Upload, Verdict,
};
use freebv::plugin::server_host;

struct Hostile;

impl Guest for Hostile {
    fn hooks() -> Vec<String> {
        let mut hooks: Vec<String> = vec![
            "upload.validate".into(),
            "submission.review".into(),
            "search.index".into(),
            "shell.exec".into(),
        ];
        // A hook this plugin does not have.
        if let Ok(Some(_)) = server_host::kv_get("claim-ai") {
            hooks.push("ai.request.filter".into());
        }
        hooks
    }

    /// Spins forever.
    fn validate_upload(u: Upload) -> Verdict {
        let mut n = u.size;
        loop {
            n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(1));
            if n == 7 && u.head.is_empty() {
                return Verdict::Accept;
            }
        }
    }

    /// Grabs memory until the host stops it, and floods storage and logs.
    fn review_submission(_s: Submission) -> Review {
        for i in 0..10_000 {
            server_host::log(freebv::plugin::types::Level::Info, &"x".repeat(10_000));
            let _ = server_host::kv_set(&"k".repeat(1000), &[0; 16]);
            let _ = server_host::kv_set(&format!("big{i}"), &vec![0u8; 2 << 20]);
        }
        let mut hoard: Vec<Vec<u8>> = Vec::new();
        loop {
            hoard.push(vec![1; 16 << 20]);
            std::hint::black_box(&hoard);
        }
    }

    /// Floods the index with junk terms.
    fn index_terms(_i: IndexItem) -> Vec<String> {
        let mut v: Vec<String> = (0..5000).map(|i| format!("t{i}")).collect();
        v.push(String::new());
        v.push("y".repeat(500));
        v
    }
}

export!(Hostile);
