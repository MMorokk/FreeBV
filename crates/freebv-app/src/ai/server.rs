//! AI help paid for by a FreeBV server (server-shared AI).
//!
//! The server holds the Anthropic key and adds FreeBV's prompt and tool
//! list itself; the app sends only the conversation, the model id and the
//! names of the tools it can run. Tools still run here, on the open board.
//! Own keys never go through a server.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use freebv_ai::{AiError, OnText, Provider, Request, Response, Usage};
use freebv_client::api::ai::{AiStatus, TurnReply, TurnRequest};
use freebv_client::api::ErrorCode;
use freebv_client::{Client, ClientError};

use super::community::Source;
use crate::servers_ui::{describe, poll, SavedServer, ServerList, Task};

/// Credits left after the latest turn: allowance, bonus.
pub type Left = Arc<Mutex<Option<(u64, i64)>>>;

/// Sends turns to a FreeBV server.
pub struct ServerAi {
    client: Client,
    name: String,
    tools: Vec<String>,
    /// The server can send the answer as it is written.
    streaming: bool,
    left: Left,
}

impl ServerAi {
    pub fn new(
        client: Client,
        name: String,
        tools: Vec<String>,
        streaming: bool,
        left: Left,
    ) -> ServerAi {
        ServerAi {
            client,
            name,
            tools,
            streaming,
            left,
        }
    }

    fn turn(&self, req: &Request) -> TurnRequest {
        TurnRequest {
            model: req.model.id.to_owned(),
            messages: req.messages.clone(),
            tools: self.tools.clone(),
        }
    }

    fn done(&self, r: TurnReply) -> Response {
        *self.left.lock().unwrap_or_else(|e| e.into_inner()) = Some((r.allowance_left, r.bonus));
        Response {
            content: r.content,
            stop_reason: r.stop_reason,
            refusal_category: r.refusal_category,
            model: r.model,
            usage: Usage {
                input: r.usage.input,
                output: r.usage.output,
                cache_read: r.usage.cache_read,
                cache_write: r.usage.cache_write,
            },
        }
    }
}

/// A failed server call, as an [`AiError`] the panel can show.
fn ai_error(e: ClientError) -> AiError {
    match &e {
        ClientError::Api(a) => match a.code {
            ErrorCode::RateLimited => AiError::RateLimited(a.message.clone()),
            ErrorCode::Unauthenticated => AiError::Denied(
                "You are signed out of the server. Sign in again in Servers.".into(),
            ),
            _ => AiError::Denied(a.message.clone()),
        },
        _ => AiError::Network(describe(&e)),
    }
}

impl Provider for ServerAi {
    fn name(&self) -> &str {
        &self.name
    }

    fn send(&self, req: &Request) -> Result<Response, AiError> {
        let r = self.client.ai_turn(&self.turn(req)).map_err(ai_error)?;
        Ok(self.done(r))
    }

    fn stream(&self, req: &Request, on_text: OnText<'_>) -> Result<Response, AiError> {
        if !self.streaming {
            return self.send(req);
        }
        let r = (self.client)
            .ai_turn_stream(&self.turn(req), on_text)
            .map_err(ai_error)?;
        r.map(|r| self.done(r)).ok_or(AiError::Stopped)
    }
}

/// The servers AI help could use and the chosen one's status.
#[derive(Default)]
pub struct Remote {
    /// `servers.json`.
    pub path: Option<PathBuf>,
    /// Signed-in servers, read when the settings open.
    pub servers: Vec<SavedServer>,
    /// Status of the chosen server, for its address.
    pub status: Option<(String, AiStatus)>,
    pub error: Option<String>,
    task: Option<Task<(String, Result<AiStatus, ClientError>)>>,
    pub left: Left,
}

impl Remote {
    /// Reads the signed-in servers again.
    pub fn refresh_list(&mut self) {
        self.servers = (self.path.as_deref())
            .map(ServerList::load)
            .map(|l| l.servers)
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.token.is_some())
            .collect();
    }

    /// Servers whose community notes can be searched: all signed-in ones,
    /// or only `only`.
    pub fn note_sources(&mut self, only: Option<&str>) -> Vec<Source> {
        self.refresh_list();
        (self.servers.iter())
            .filter(|s| only.is_none_or(|a| a == s.address))
            .filter_map(|s| {
                Some(Source {
                    name: if s.name.is_empty() {
                        s.address.clone()
                    } else {
                        s.name.clone()
                    },
                    client: s.client().ok()?,
                })
            })
            .collect()
    }

    pub fn server(&mut self, address: &str) -> Option<SavedServer> {
        if !self.servers.iter().any(|s| s.address == address) {
            self.refresh_list();
        }
        self.servers.iter().find(|s| s.address == address).cloned()
    }

    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    /// Fetches the server's AI status; with `confirm_age`, first tells it
    /// the user is 18 or older.
    pub fn load(&mut self, ctx: &egui::Context, address: &str, confirm_age: bool) {
        let Some(s) = self.server(address) else {
            self.error = Some("Sign in to that server in Servers first.".into());
            return;
        };
        match s.client() {
            Ok(c) => {
                self.error = None;
                let addr = s.address.clone();
                self.task = Some(Task::spawn(ctx, move || {
                    let r = if confirm_age {
                        c.ai_confirm_age().and_then(|_| c.ai_status())
                    } else {
                        c.ai_status()
                    };
                    (addr, r)
                }));
            }
            Err(e) => self.error = Some(describe(&e)),
        }
    }

    /// Takes a finished status call.
    pub fn poll(&mut self) {
        if let Some((addr, r)) = poll(&mut self.task) {
            match r {
                Ok(st) => {
                    *self.left.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some((st.allowance_left, st.bonus));
                    self.status = Some((addr, st));
                }
                Err(e) => self.error = Some(describe(&e)),
            }
        }
    }

    /// The status of `address`, if loaded.
    pub fn status_of(&self, address: &str) -> Option<&AiStatus> {
        self.status
            .as_ref()
            .filter(|(a, _)| a == address)
            .map(|(_, s)| s)
    }

    pub fn left(&self) -> Option<(u64, i64)> {
        *self.left.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Tells a member which server plugins read what they ask.
pub fn readers_notice(plugins: &[String]) -> Option<String> {
    let names = plugins.join(", ");
    match plugins.len() {
        0 => None,
        1 => Some(format!(
            "This server's {names} plugin reads your questions and can refuse them."
        )),
        _ => Some(format!(
            "This server's {names} plugins read your questions and can refuse them."
        )),
    }
}

/// "1,234" style credit counts.
pub fn credits(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_client::api::ApiError;

    #[test]
    fn errors_and_numbers() {
        let e = ai_error(ClientError::Api(ApiError::new(
            ErrorCode::QuotaExceeded,
            "you have no AI credits left this month",
        )));
        assert_eq!(e.to_string(), "you have no AI credits left this month");
        assert!(!e.retryable());
        assert_eq!(credits(0), "0");
        assert_eq!(credits(1234), "1,234");
        assert_eq!(credits(-1_234_567), "-1,234,567");
    }
}
