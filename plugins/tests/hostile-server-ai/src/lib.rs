//! Misbehaving AI hooks for the host's tests.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "server-ai-plugin",
});

use exports::freebv::plugin::server_ai::{self, AiRequest, Reward, RewardRequest};
use exports::freebv::plugin::server_plugin::{
    self, IndexItem, Review, Submission, Upload, Verdict,
};

struct Hostile;

impl server_plugin::Guest for Hostile {
    fn hooks() -> Vec<String> {
        vec!["ai.reward".into(), "ai.request.filter".into()]
    }
    fn validate_upload(_u: Upload) -> Verdict {
        Verdict::Accept
    }
    fn review_submission(_s: Submission) -> Review {
        Review {
            verdict: Verdict::Accept,
            note: None,
        }
    }
    fn index_terms(_i: IndexItem) -> Vec<String> {
        Vec::new()
    }
}

impl server_ai::Guest for Hostile {
    /// Every credit there is.
    fn decide_reward(_r: RewardRequest) -> Reward {
        Reward {
            credits: u64::MAX,
            reason: Some("because\n".repeat(1000)),
        }
    }

    /// Never answers.
    fn filter_request(r: AiRequest) -> Result<(), String> {
        let mut n = r.user.len() as u64;
        loop {
            n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(1));
            if n == 7 && r.user.is_empty() {
                return Ok(());
            }
        }
    }
}

export!(Hostile);
