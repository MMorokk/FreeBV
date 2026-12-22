//! The Anthropic Messages API with the user's own API key.
//!
//! Keys go straight from the user's machine to Anthropic; nothing passes
//! through a FreeBV server.

use std::time::Duration;

use serde_json::{json, Value};

use crate::stream::Accumulator;
use crate::{AiError, HttpReply, OnText, Provider, Request, Response, Transport, Usage};

pub const API_URL: &str = "https://api.anthropic.com/v1/messages";
pub const API_VERSION: &str = "2026-10-21";
/// Lets the API retry a refusal on its recommended fallback model.
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Room for a full answer; also a cap on what one can cost.
pub const MAX_TOKENS: u32 = 16_000;
/// Attempts per call for overloads, rate limits and server errors.
const ATTEMPTS: u32 = 3;

/// An API key. `Debug` never prints it.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Trims the key; `None` if nothing is left.
    pub fn new(key: &str) -> Option<ApiKey> {
        let k = key.trim();
        (!k.is_empty()).then(|| ApiKey(k.to_owned()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// For display: the start and the last four characters.
    pub fn masked(&self) -> String {
        let k = &self.0;
        let n = k.chars().count();
        if n <= 12 {
            return "\u{2022}".repeat(n.min(8));
        }
        let head: String = k.chars().take(7).collect();
        let tail: String = k.chars().skip(n - 4).collect();
        format!("{head}\u{2026}{tail}")
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

/// Calls the Messages API.
pub struct Anthropic {
    key: ApiKey,
    url: String,
    transport: Box<dyn Transport>,
    /// Sleeps between retries (replaced in tests).
    sleep: fn(Duration),
}

impl Anthropic {
    pub fn new(key: ApiKey, transport: Box<dyn Transport>) -> Anthropic {
        Anthropic {
            key,
            url: API_URL.to_owned(),
            transport,
            sleep: std::thread::sleep,
        }
    }

    #[cfg(test)]
    fn no_sleep(mut self) -> Anthropic {
        self.sleep = |_| {};
        self
    }
}

/// The JSON body for a request.
pub fn body(req: &Request) -> Value {
    let m = req.model;
    let mut tools: Vec<Value> = (req.tools.iter())
        .map(|t| serde_json::to_value(t).unwrap_or(Value::Null))
        .collect();
    // Cache the tools and system prompt: they stay the same for the
    // whole conversation.
    if let Some(last) = tools.last_mut() {
        last["cache_control"] = json!({"type": "ephemeral"});
    }
    let mut b = json!({
        "model": m.id,
        "max_tokens": MAX_TOKENS,
        "system": [{
            "type": "text",
            "text": req.system,
            "cache_control": {"type": "ephemeral"},
        }],
        "messages": req.messages,
        "thinking": {"type": "adaptive"},
        "output_config": {"effort": m.effort},
        // Also caches the conversation so far, for the next turn.
        "cache_control": {"type": "ephemeral"},
    });
    if !tools.is_empty() {
        b["tools"] = Value::Array(tools);
    }
    if m.server_fallback {
        b["fallbacks"] = json!("default");
    }
    b
}

/// The JSON body for a request whose answer is streamed (see
/// [`Accumulator`]).
pub fn stream_body(req: &Request) -> Value {
    let mut b = body(req);
    b["stream"] = json!(true);
    b
}

/// The `anthropic-beta` header a request needs, if any. A history in which
/// a fallback model once took over needs it whatever model is asked now.
pub fn beta(req: &Request) -> Option<&'static str> {
    let took_over = || {
        (req.messages.iter())
            .filter_map(|m| m["content"].as_array())
            .flatten()
            .any(|b| b["type"] == "fallback")
    };
    (req.model.server_fallback || took_over()).then_some(FALLBACK_BETA)
}

/// Reads a 2xx body.
pub fn parse(body: &str) -> Result<Response, AiError> {
    let v: Value = serde_json::from_str(body).map_err(|e| AiError::Parse(e.to_string()))?;
    response(&v)
}

/// Reads token counts.
pub(crate) fn usage(u: &Value) -> Usage {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    Usage {
        input: n("input_tokens"),
        output: n("output_tokens"),
        cache_read: n("cache_read_input_tokens"),
        cache_write: n("cache_creation_input_tokens"),
    }
}

/// Reads a whole message, plain or put together from a stream.
pub(crate) fn response(v: &Value) -> Result<Response, AiError> {
    let mut content = match &v["content"] {
        Value::Array(a) => a.clone(),
        _ => return Err(AiError::Parse("no content".into())),
    };
    let mut model = v["model"].as_str().unwrap_or_default().to_owned();
    // When another model took over partway, what the first one thought and
    // the tools it called must not go back to the API.
    if let Some(at) = content.iter().rposition(|b| b["type"] == "fallback") {
        if let Some(m) = content[at]["to"]["model"].as_str() {
            model = m.to_owned();
        }
        let mut i = 0;
        content.retain(|b| {
            i += 1;
            i > at || b["type"] == "text" || b["type"] == "fallback"
        });
    }
    Ok(Response {
        content,
        stop_reason: v["stop_reason"].as_str().unwrap_or("end_turn").to_owned(),
        refusal_category: v["stop_details"]["category"].as_str().map(str::to_owned),
        model,
        usage: usage(&v["usage"]),
    })
}

/// Turns a non-2xx reply into an error.
pub fn error(reply: &HttpReply) -> AiError {
    let v: Value = serde_json::from_str(&reply.body).unwrap_or(Value::Null);
    let msg = v["error"]["message"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("HTTP {}", reply.status));
    match reply.status {
        400 | 404 | 413 | 422 => AiError::BadRequest(msg),
        401 => AiError::BadKey(msg),
        402 | 403 => AiError::Forbidden(msg),
        429 => AiError::RateLimited(msg),
        529 => AiError::Overloaded(msg),
        _ => AiError::Server(msg),
    }
}

impl Provider for Anthropic {
    fn name(&self) -> &str {
        "Anthropic (your key)"
    }

    fn send(&self, req: &Request) -> Result<Response, AiError> {
        self.call(req, |h| {
            let r = (self
                .transport
                .post_json(&self.url, h, &body(req).to_string()))
            .map_err(AiError::Network)?;
            if (200..300).contains(&r.status) {
                return Ok(Ok(parse(&r.body)?));
            }
            Ok(Err(r))
        })
    }

    fn stream(&self, req: &Request, on_text: OnText<'_>) -> Result<Response, AiError> {
        self.call(req, |h| {
            let mut acc = Accumulator::new();
            let mut failed = None;
            let mut on_line = |line: &str| {
                match acc.line(line) {
                    Ok(Some(t)) if !on_text(&t) => failed = Some(AiError::Stopped),
                    // The rest of the connection holds nothing we need.
                    Ok(_) => return !acc.is_done(),
                    Err(e) => failed = Some(e),
                }
                false
            };
            let body = stream_body(req).to_string();
            let r = self
                .transport
                .post_stream(&self.url, h, &body, &mut on_line);
            if let Some(e) = failed {
                // Text already on screen can't be taken back by a retry.
                return Err(if acc.shown() { e.final_() } else { e });
            }
            let r = r.map_err(AiError::Network)?;
            if (200..300).contains(&r.status) {
                return Ok(Ok(acc.finish()?));
            }
            Ok(Err(r))
        })
    }
}

impl Anthropic {
    /// Makes a call, trying again while the service is busy. `once` gives
    /// the answer, or the reply that was not one.
    fn call(
        &self,
        req: &Request,
        mut once: impl FnMut(&[(&str, &str)]) -> Result<Result<Response, HttpReply>, AiError>,
    ) -> Result<Response, AiError> {
        let mut headers = vec![
            ("x-api-key", self.key.expose()),
            ("anthropic-version", API_VERSION),
            ("content-type", "application/json"),
        ];
        if let Some(b) = beta(req) {
            headers.push(("anthropic-beta", b));
        }
        let mut attempt = 0;
        loop {
            attempt += 1;
            let (err, retry_after) = match once(&headers) {
                Ok(Ok(r)) => return Ok(r),
                Ok(Err(reply)) => (error(&reply), reply.retry_after),
                Err(e) => (e, None),
            };
            if !err.retryable() || attempt >= ATTEMPTS {
                return Err(err);
            }
            let wait = retry_after.unwrap_or(2 << attempt).min(30);
            (self.sleep)(Duration::from_secs(wait));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::{Conversation, Model, OnLine, Step, ToolSpec, MODELS};

    type Sent = std::sync::Arc<Mutex<Vec<(Vec<(String, String)>, String)>>>;

    /// Answers with canned replies and remembers what was sent.
    struct Canned {
        replies: Mutex<Vec<HttpReply>>,
        sent: Sent,
    }

    impl Transport for Canned {
        fn post_json(
            &self,
            _url: &str,
            headers: &[(&str, &str)],
            body: &str,
        ) -> Result<HttpReply, String> {
            let h = (headers.iter())
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            self.sent.lock().unwrap().push((h, body.to_owned()));
            Ok(self.replies.lock().unwrap().remove(0))
        }
        fn post_stream(
            &self,
            url: &str,
            headers: &[(&str, &str)],
            body: &str,
            _: OnLine<'_>,
        ) -> Result<HttpReply, String> {
            self.post_json(url, headers, body)
        }
    }

    /// Streams canned lines, one list per call.
    struct Lines(Mutex<Vec<Vec<Value>>>, Mutex<Vec<String>>);

    impl Transport for std::sync::Arc<Lines> {
        fn post_json(&self, _: &str, _: &[(&str, &str)], _: &str) -> Result<HttpReply, String> {
            Err("not streamed".into())
        }
        fn post_stream(
            &self,
            _: &str,
            _: &[(&str, &str)],
            body: &str,
            on_line: OnLine<'_>,
        ) -> Result<HttpReply, String> {
            self.1.lock().unwrap().push(body.to_owned());
            for v in self.0.lock().unwrap().remove(0) {
                if !on_line(&format!("data: {v}")) {
                    break;
                }
            }
            Ok(reply(200, Value::Null))
        }
    }

    fn text_events(parts: &[&str]) -> Vec<Value> {
        let mut v = vec![
            json!({"type": "message_start", "message": {"model": "m", "content": [], "usage": {"input_tokens": 9}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        ];
        v.extend(parts.iter().map(|t| {
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": t}})
        }));
        v
    }

    #[test]
    fn streams_text_and_retries_only_before_any() {
        let busy =
            json!({"type": "error", "error": {"type": "overloaded_error", "message": "busy"}});
        let mut good = text_events(&["Hel", "lo"]);
        good.push(json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 2}}));
        good.push(json!({"type": "message_stop"}));
        good.push(json!("never read"));
        let mut late = text_events(&["Hel"]);
        late.push(busy.clone());
        let lines = std::sync::Arc::new(Lines(
            Mutex::new(vec![vec![busy], good, late, text_events(&["a", "b", "c"])]),
            Mutex::default(),
        ));
        let p = Anthropic::new(ApiKey::new("sk-test").unwrap(), Box::new(lines.clone())).no_sleep();
        let mut c = Conversation::new();
        c.ask("hi");
        let req = c.request(&MODELS[0], "s", &[]);
        // Busy at first, then the answer in two pieces.
        let mut got = Vec::new();
        let mut on = |t: &str| {
            got.push(t.to_owned());
            true
        };
        let r = p.stream(&req, &mut on).unwrap();
        assert_eq!(got, ["Hel", "lo"]);
        assert_eq!(r.content[0]["text"], "Hello");
        assert_eq!((r.usage.input, r.usage.output), (9, 2));
        assert!(lines.1.lock().unwrap()[0].contains("\"stream\":true"));
        // Failing after text was shown: an error, no second try.
        let e = p.stream(&req, &mut |_| true).unwrap_err();
        assert!(!e.retryable(), "{e:?}");
        assert!(e.to_string().contains("busy"), "{e}");
        assert_eq!(lines.0.lock().unwrap().len(), 1);
        // The reader stops it.
        assert_eq!(p.stream(&req, &mut |t| t != "b"), Err(AiError::Stopped));
    }

    #[test]
    fn a_refused_stream_is_named_like_a_refused_call() {
        let t = Canned {
            replies: Mutex::new(vec![reply(
                401,
                json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
            )]),
            sent: Default::default(),
        };
        let p = Anthropic::new(ApiKey::new("sk-test").unwrap(), Box::new(t)).no_sleep();
        let mut c = Conversation::new();
        c.ask("hi");
        let e = p.stream(&c.request(&MODELS[0], "s", &[]), &mut |_| true);
        assert_eq!(e, Err(AiError::BadKey("invalid x-api-key".into())));
    }

    #[test]
    fn a_history_with_a_takeover_keeps_its_beta() {
        let haiku = Model::by_id("claude-haiku-5-5");
        let mut c = Conversation::new();
        c.ask("hi");
        assert_eq!(beta(&c.request(haiku, "s", &[])), None);
        assert_eq!(beta(&c.request(&MODELS[0], "s", &[])), Some(FALLBACK_BETA));
        let fb = json!({"content": [{"type": "fallback", "to": {"model": "x"}}, {"type": "text", "text": "a"}]});
        c.apply(response(&fb).unwrap());
        c.ask("more");
        assert_eq!(beta(&c.request(haiku, "s", &[])), Some(FALLBACK_BETA));
    }

    fn reply(status: u16, body: Value) -> HttpReply {
        HttpReply {
            status,
            body: body.to_string(),
            retry_after: None,
        }
    }

    #[test]
    fn key_is_never_printed() {
        let k = ApiKey::new("  sk-ant-test-0123456789abcdef \n").unwrap();
        assert_eq!(k.expose(), "sk-ant-test-0123456789abcdef");
        assert_eq!(format!("{k:?}"), "ApiKey(..)");
        assert_eq!(k.masked(), "sk-ant-\u{2026}cdef");
        assert!(ApiKey::new("   ").is_none());
    }

    #[test]
    fn request_body_follows_the_api() {
        let mut c = Conversation::new();
        c.ask("hi");
        let tools = vec![ToolSpec {
            name: "get_net".into(),
            description: "d".into(),
            input_schema: json!({"type": "object"}),
        }];
        let b = body(&c.request(&MODELS[0], "sys", &tools));
        assert_eq!(b["model"], "claude-sonnet-5-5");
        assert_eq!(b["thinking"]["type"], "adaptive");
        assert_eq!(b["output_config"]["effort"], "medium");
        assert_eq!(b["fallbacks"], "default");
        assert_eq!(b["tools"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(b["system"][0]["text"], "sys");
        assert!(b.get("temperature").is_none());
        let haiku = Model::by_id("claude-haiku-5-5");
        let b = body(&c.request(haiku, "sys", &[]));
        assert!(b.get("fallbacks").is_none());
        assert!(b.get("tools").is_none());
    }

    #[test]
    fn sends_headers_retries_overloads_and_parses() {
        let sent = std::sync::Arc::new(Mutex::new(Vec::new()));
        let t = Canned {
            replies: Mutex::new(vec![
                reply(
                    529,
                    json!({"type": "error", "error": {"type": "overloaded_error", "message": "busy"}}),
                ),
                reply(
                    200,
                    json!({
                        "model": "claude-opus-5-5",
                        "content": [{"type": "text", "text": "Hello"}],
                        "stop_reason": "end_turn",
                        "usage": {"input_tokens": 7, "output_tokens": 3, "cache_read_input_tokens": 2}
                    }),
                ),
            ]),
            sent: sent.clone(),
        };
        let key = ApiKey::new("sk-test").unwrap();
        let p = Anthropic::new(key, Box::new(t)).no_sleep();
        let mut c = Conversation::new();
        c.ask("hi");
        let r = p.send(&c.request(&MODELS[0], "s", &[])).unwrap();
        assert_eq!(r.usage.cache_read, 2);
        assert_eq!(
            c.apply(r),
            Step::Reply {
                text: "Hello".into()
            }
        );
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        let h = &sent[0].0;
        let has = |k: &str, v: &str| h.iter().any(|(a, b)| a == k && b == v);
        assert!(has("x-api-key", "sk-test"));
        assert!(has("anthropic-version", API_VERSION));
        assert!(has("anthropic-beta", FALLBACK_BETA));
    }

    #[test]
    fn errors_are_named() {
        let r = |s, m: &str| {
            error(&reply(
                s,
                json!({"type": "error", "error": {"type": "x", "message": m}}),
            ))
        };
        assert_eq!(
            r(401, "invalid x-api-key"),
            AiError::BadKey("invalid x-api-key".into())
        );
        assert!(matches!(r(429, "slow"), AiError::RateLimited(_)));
        assert!(!r(400, "bad").retryable());
        assert_eq!(
            error(&HttpReply {
                status: 502,
                body: "<html>".into(),
                retry_after: None
            }),
            AiError::Server("HTTP 502".into())
        );
    }

    #[test]
    fn refusals_carry_their_category() {
        let r = parse(
            &json!({
                "content": [],
                "stop_reason": "refusal",
                "stop_details": {"type": "refusal", "category": "bio"},
                "usage": {}
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(r.refusal_category.as_deref(), Some("bio"));
    }
}
