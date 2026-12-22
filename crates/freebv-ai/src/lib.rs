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
//! - [`stream`]: answers as they are written, for both of the above.
//! - [`Transport`]: one HTTPS POST, supplied by the app, so this crate
//!   needs no HTTP or TLS stack and tests can answer with canned JSON.
//!
//! Message content uses the Anthropic Messages API shape (content blocks as
//! JSON). Assistant content is kept as returned, thinking blocks included
//! (except what the API says to leave out after another model took over),
//! and the history is only ever appended to.

pub mod anthropic;
mod conversation;
pub mod help;
mod models;
mod photo;
pub mod stream;

pub use conversation::{Conversation, Step, ToolCall, ToolOutput, Usage};
pub use models::{Model, MODELS};
pub use photo::{photo_size, photo_tokens, Photo, MAX_PHOTO_SIDE, MAX_PHOTO_TOKENS};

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
    /// It failed after part of the answer had been shown.
    #[error("the answer was cut off: {0}")]
    CutOff(String),
    /// The reader of a stream asked to stop.
    #[error("stopped")]
    Stopped,
}

impl AiError {
    /// Worth trying again unchanged.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            AiError::RateLimited(_) | AiError::Overloaded(_) | AiError::Server(_)
        )
    }

    /// The same failure once part of the answer is on screen: not to be
    /// tried again on its own.
    pub(crate) fn final_(self) -> AiError {
        if self.retryable() {
            AiError::CutOff(self.to_string())
        } else {
            self
        }
    }
}

/// Gets new answer text; returns false to stop the answer.
pub type OnText<'a> = &'a mut dyn FnMut(&str) -> bool;

/// Gets a line of a streamed reply; returns false to hang up.
pub type OnLine<'a> = &'a mut dyn FnMut(&str) -> bool;

/// Answers model calls.
pub trait Provider: Send + Sync {
    /// Shown to the user, e.g. "Anthropic (your key)".
    fn name(&self) -> &str;
    /// One model call (blocking; run it off the UI thread).
    fn send(&self, req: &Request) -> Result<Response, AiError>;
    /// One model call, handing over the answer's text while it is written.
    /// The returned answer is complete; the text is only for showing.
    /// Providers that can't stream answer in one piece.
    fn stream(&self, req: &Request, _on_text: OnText<'_>) -> Result<Response, AiError> {
        self.send(req)
    }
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

    /// Like [`Transport::post_json`], but a 2xx body goes to `on_line` line
    /// by line as it arrives, and the reply's body is then empty.
    fn post_stream(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &str,
        on_line: OnLine<'_>,
    ) -> Result<HttpReply, String>;
}
