//! AI rules: an example of FreeBV_SRV's hooks for shared AI help.
//!
//! - `ai.reward`: a submission whose notes average under 20 characters
//!   earns nothing; one with reading sets earns double.
//! - `ai.request.filter`: refuses questions with an e-mail address in
//!   them, so members don't send customers' details to the AI.

wit_bindgen::generate!({
    path: "../../../wit",
    world: "server-ai-plugin",
});

use exports::freebv::plugin::server_ai::{self, AiRequest, PartKind, Reward, RewardRequest};
use exports::freebv::plugin::server_plugin::{
    self, IndexItem, Review, Submission, Upload, Verdict,
};

/// Characters a note needs, on average.
const SHORT_NOTE: u64 = 20;

struct Rules;

fn is_email(word: &str) -> bool {
    word.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty()
            && host
                .trim_end_matches(|c: char| !c.is_alphanumeric())
                .split_once('.')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
    })
}

impl server_ai::Guest for Rules {
    fn decide_reward(r: RewardRequest) -> Reward {
        if r.notes > 0 && r.note_chars < SHORT_NOTE * u64::from(r.notes) {
            Reward {
                credits: 0,
                reason: Some("notes too short to earn credits".into()),
            }
        } else if r.reading_sets > 0 {
            Reward {
                credits: r.credits.saturating_mul(2),
                reason: Some("double for reading sets".into()),
            }
        } else {
            Reward {
                credits: r.credits,
                reason: None,
            }
        }
    }

    fn filter_request(r: AiRequest) -> Result<(), String> {
        // The whole conversation, not just the last message: the app sends
        // it, so nothing says the earlier ones were checked before.
        let found = r
            .conversation
            .iter()
            .filter(|m| m.from_user)
            .flat_map(|m| &m.parts)
            .filter(|p| p.kind == PartKind::Text)
            .any(|p| p.text.split_whitespace().any(is_email));
        if found {
            Err("take the e-mail address out of the question; it would go to the AI service".into())
        } else {
            Ok(())
        }
    }
}

/// The hooks every server plugin has. This one names only its AI hooks, so
/// the server never calls the others.
impl server_plugin::Guest for Rules {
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

export!(Rules);
