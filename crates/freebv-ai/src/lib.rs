//! AI help for FreeBV.
//!
//! The crate does no I/O of its own. It holds:
//!
//! - [`Conversation`]: the message history and the tool loop as a small
//!   state machine. The app sends [`Conversation::request`] through a
//!   [`Provider`], hands the answer to [`Conversation::apply`], runs any
//!   tools Claude asked for and adds their results, and repeats until it
//!   gets a reply.
//! - [`Provider`]: who answers. [`anthropic::Anthropic`] calls the Messages
//!   API with the user's own key; a FreeBV_SRV provider (server-shared AI,
//!   planned) will implement the same trait.
//! - [`help`]: the system prompt and tool list, shared with FreeBV_SRV.
//! - [`Transport`]: one HTTPS POST, supplied by the app, so this crate
//!   needs no HTTP or TLS stack and tests can answer with canned JSON.
//!
//! Message content uses the Anthropic Messages API shape (content blocks as
//! JSON). Assistant content is kept exactly as returned, thinking blocks
//! included, and the history is only ever appended to.

pub mod anthropic;
mod conversation;
pub mod help;
mod models;

pub use conversation::{Conversation, Step, ToolCall, ToolOutput, Usage};
pub use models::{Model, MODELS};

use serde::Serialize;
use serde_json::Value;

/// A tool Claude may call: name, what it does, JSON schema of its input.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Everything a provider needs for one model call.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub model: &'static Model,
    pub system: String,
    pub tools: Vec<ToolSpec>,
    /// Messages API `messages`, oldest first.
    pub messages: Vec<Value>,
}

/// One model answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// Content blocks, exactly as returned.
    pub content: Vec<Value>,
    /// `end_turn`, `tool_use`, `max_tokens`, `refusal`, `pause_turn`, ...
    pub stop_reason: String,
    /// Set on refusals when the API names a category.
    pub refusal_category: Option<String>,
    /// The model that answered (a fallback model may differ).
    pub model: String,
    pub usage: Usage,
}

/// Why a call failed, in words a user can act on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("no API key is set")]
    NoKey,
    #[error("the API key was not accepted ({0})")]
    BadKey(String),
    #[error("this key has no access to that ({0})")]
    Forbidden(String),
    #[error("too many requests; try again in a minute ({0})")]
    RateLimited(String),
    #[error("the AI service is overloaded; try again shortly ({0})")]
    Overloaded(String),
    #[error("the request was refused by the API: {0}")]
    BadRequest(String),
    #[error("the AI service had an error ({0})")]
    Server(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("unexpected answer from the AI service: {0}")]
    Parse(String),
    /// A FreeBV server turned the call down (no credits, blocked, over a
    /// limit); the message says why, in words for the user.
    #[error("{0}")]
    Denied(String),
}

impl AiError {
    /// Worth trying again unchanged.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            AiError::RateLimited(_) | AiError::Overloaded(_) | AiError::Server(_)
        )
    }
}

/// Answers model calls.
pub trait Provider: Send + Sync {
    /// Shown to the user, e.g. "Anthropic (your key)".
    fn name(&self) -> &str;
    /// One model call (blocking; run it off the UI thread).
    fn send(&self, req: &Request) -> Result<Response, AiError>;
}

/// An HTTP answer: status and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpReply {
    pub status: u16,
    pub body: String,
    /// `retry-after` header in seconds, when sent.
    pub retry_after: Option<u64>,
}

/// One HTTPS POST of a JSON body (blocking). Non-2xx statuses are
/// replies, not errors; `Err` is for network failures only.
pub trait Transport: Send + Sync {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<HttpReply, String>;
}
