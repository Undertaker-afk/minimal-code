//! Streaming clients for Anthropic Messages, OpenAI Responses, compatible chat APIs, and Ollama.

mod ollama;

pub use ollama::OllamaProvider;

use std::{collections::BTreeMap, pin::Pin, time::Duration};

use async_stream::try_stream;
use futures_util::{StreamExt, stream::BoxStream};
use reqwest::{Client, RequestBuilder, Response, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

pub use mc_settings::RetryPolicy;
type RetryPolicyResolver = std::sync::Arc<dyn Fn() -> RetryPolicy + Send + Sync>;

fn fixed_retry_policy(policy: RetryPolicy) -> RetryPolicyResolver {
    std::sync::Arc::new(move || policy.clone())
}

pub type ModelId = str;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub freeform_tools: bool,
    pub eager_streaming: bool,
    pub prompt_cache: bool,
    pub threads: bool,
    /// Whether the model accepts image content blocks. Callers must check this before sending images so an
    /// unsupported attachment is refused rather than silently dropped by a backend encoder.
    pub vision: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum ContentBlock {
    Text(String),
    Image {
        media_type: String,
        data: String,
    },
    /// A first-class assistant tool call. Its position in `content` is preserved on every backend.
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    Opaque(OpaqueBlock),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolResultBlock {
    pub tool_call_id: String,
    pub content: String,
    #[serde(default)]
    pub is_error: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpaqueBlock {
    /// Provider payload kept as parsed JSON and replayed without interpretation.
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub schema: Value,
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub eager_input_streaming: bool,
    /// Responses API-only custom-tool grammar, for example the Lark edit grammar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grammar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        content: Vec<ContentBlock>,
    },
    Assistant {
        content: Vec<ContentBlock>,
    },
    ToolResult {
        tool_call_id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
    /// Several tool results from one assistant turn, kept together in transcript order.
    ToolResults {
        results: Vec<ToolResultBlock>,
        #[serde(default)]
        content: Vec<ContentBlock>,
    },
    /// Provider-specific operator note. It remains in append-only history.
    System {
        content: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CacheBreakpoint {
    pub scope: CacheScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheScope {
    System,
    Message,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub model: String,
    #[serde(default)]
    pub system: Vec<ContentBlock>,
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub cache_breakpoints: Vec<CacheBreakpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub max_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_response_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u32,
    pub cache_write: u32,
    pub cache_read: u32,
    pub output: u32,
    pub reasoning: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    TextDelta(String),
    ThinkingDelta(String),
    ReasoningSummaryDelta(String),
    ThinkingBlock(OpaqueBlock),
    ToolCallStart {
        id: String,
        name: String,
    },
    ToolArgsDelta {
        id: String,
        delta: String,
    },
    ToolCallEnd {
        id: String,
        arguments: Value,
        recovered: bool,
    },
    Usage(Usage),
    Stop(StopReason),
    /// The request failed transiently and will be sent again after `delay_ms`. Emitted before the wait, so a
    /// front-end can show it live. Carries no model output.
    Retrying(RetryNotice),
}

/// One scheduled retry of a model request, see [`Event::Retrying`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryNotice {
    /// Which retry this is, starting at 1.
    pub attempt: u32,
    /// The policy's `max_retries`: the last retry has `attempt == max_retries`.
    pub max_retries: u32,
    /// How long the client waits before sending, in milliseconds.
    pub delay_ms: u64,
    /// Why the previous attempt failed: `HTTP 429`, `HTTP 503`, `timeout`, `connection error`, ... No body text.
    pub reason: String,
}

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("provider returned HTTP {status}: {body}")]
    Status { status: StatusCode, body: String },
    #[error("invalid provider event: {0}")]
    Decode(String),
    #[error("SSE stream ended before a complete event")]
    IncompleteSse,
}

pub type CountTokensFuture = Pin<Box<dyn futures_core::Future<Output = Result<u32, LlmError>> + Send>>;

pub trait Provider: Send + Sync {
    fn caps(&self, model: &ModelId) -> &Caps;
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>>;
    fn count_tokens(&self, _req: &Request) -> Option<CountTokensFuture> {
        None
    }
}

#[derive(Clone, Debug)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental SSE parser; handles UTF-8 split over chunks, CRLF, comments, and multi-line data.
#[derive(Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    data: Vec<String>,
    event: Option<String>,
}

#[derive(Default)]
struct AnthropicDecodeState {
    tool_ids: BTreeMap<String, String>,
    tool_arguments: BTreeMap<String, String>,
    pending_tool_ends: Vec<(String, Value, bool)>,
    thinking_blocks: BTreeMap<String, Value>,
}

#[derive(Default)]
struct ToolDecodeState {
    ids: BTreeMap<String, String>,
    arguments: BTreeMap<String, String>,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>, LlmError> {
        self.buffer.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') {
            let mut line = self.buffer.drain(..=pos).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = std::str::from_utf8(&line).map_err(|e| LlmError::Decode(e.to_string()))?;
            if line.is_empty() {
                if !self.data.is_empty() {
                    out.push(SseEvent {
                        event: self.event.take(),
                        data: self.data.join("\n"),
                    });
                    self.data.clear();
                } else {
                    self.event = None;
                }
            } else if !line.starts_with(':') {
                let (field, value) = line.split_once(':').unwrap_or((line, ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "data" => self.data.push(value.to_owned()),
                    "event" => self.event = Some(value.to_owned()),
                    _ => {}
                }
            }
        }
        Ok(out)
    }
    pub fn finish(&mut self) -> Result<Vec<SseEvent>, LlmError> {
        if !self.buffer.is_empty() {
            return Err(LlmError::IncompleteSse);
        }
        if self.data.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![SseEvent {
            event: self.event.take(),
            data: std::mem::take(&mut self.data).join("\n"),
        }])
    }
}

#[derive(Clone)]
pub struct AnthropicProvider {
    client: Client,
    endpoint: String,
    api_key: String,
    caps: Caps,
    retry_policy: RetryPolicyResolver,
}
impl AnthropicProvider {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_endpoint(api_key, "https://api.anthropic.com/v1/messages")
    }
    pub fn with_endpoint(api_key: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self {
            client: Client::new(),
            endpoint: endpoint.into(),
            api_key: api_key.into(),
            caps: Caps {
                eager_streaming: true,
                prompt_cache: true,
                vision: true,
                ..Caps::default()
            },
            retry_policy: fixed_retry_policy(RetryPolicy::default()),
        }
    }
    /// Set a fixed policy for requests made through this provider.
    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry_policy = fixed_retry_policy(policy);
        self
    }
    /// Resolve a current policy for each new request; retries within one request use its initial snapshot.
    pub fn with_retry_policy_resolver<F>(mut self, resolver: F) -> Self
    where
        F: Fn() -> RetryPolicy + Send + Sync + 'static,
    {
        self.retry_policy = std::sync::Arc::new(resolver);
        self
    }
    pub fn request_json(req: &Request) -> Value {
        anthropic_request(req)
    }
    fn connect(&self, req: &Request) -> BoxStream<'static, Result<Connect, LlmError>> {
        let payload = anthropic_request(req);
        let (client, endpoint, key) = (self.client.clone(), self.endpoint.clone(), self.api_key.clone());
        connect((self.retry_policy)(), move || {
            client
                .post(&endpoint)
                .header("x-api-key", &key)
                .header("anthropic-version", "2023-06-01")
                .header(header::CONTENT_TYPE, "application/json")
                .json(&payload)
        })
    }
    async fn count_tokens_request(&self, req: &Request) -> Result<u32, LlmError> {
        let endpoint = anthropic_count_tokens_endpoint(&self.endpoint);
        let payload = anthropic_count_tokens_request(req);
        let (client, key) = (self.client.clone(), self.api_key.clone());
        let response = send_with_retry((self.retry_policy)(), move || {
            client
                .post(&endpoint)
                .header("x-api-key", &key)
                .header("anthropic-version", "2023-06-01")
                .header(header::CONTENT_TYPE, "application/json")
                .json(&payload)
        })
        .await?;
        let payload: Value = response.json().await?;
        decode_anthropic_count_tokens(&payload)
    }
}
impl Provider for AnthropicProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(
            try_stream! { let mut connecting = this.connect(&req); let mut ready = None; while let Some(step) = connecting.next().await { match step? { Connect::Retrying(notice) => yield Event::Retrying(notice), Connect::Ready(response) => { ready = Some(response); break; } } } let response = ready.ok_or_else(|| LlmError::Decode("no response".into()))?; let mut bytes = response.bytes_stream(); let mut parser = SseParser::default(); let mut state = AnthropicDecodeState::default(); while let Some(chunk) = bytes.next().await { for ev in parser.push(&chunk?)? { for out in decode_anthropic(&ev, &mut state)? { yield out; } } } for ev in parser.finish()? { for out in decode_anthropic(&ev, &mut state)? { yield out; } } },
        )
    }
    fn count_tokens(&self, req: &Request) -> Option<CountTokensFuture> {
        let this = self.clone();
        let req = req.clone();
        Some(Box::pin(async move { this.count_tokens_request(&req).await }))
    }
}

#[derive(Clone)]
pub struct OpenAiResponsesProvider {
    client: Client,
    endpoint: String,
    api_key: String,
    caps: Caps,
    retry_policy: RetryPolicyResolver,
}
impl OpenAiResponsesProvider {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_endpoint(api_key, "https://api.openai.com/v1/responses")
    }
    pub fn with_endpoint(api_key: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self {
            client: Client::new(),
            endpoint: endpoint.into(),
            api_key: api_key.into(),
            caps: Caps {
                freeform_tools: true,
                prompt_cache: true,
                threads: true,
                vision: true,
                ..Caps::default()
            },
            retry_policy: fixed_retry_policy(RetryPolicy::default()),
        }
    }
    /// Set a fixed policy for requests made through this provider.
    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry_policy = fixed_retry_policy(policy);
        self
    }
    /// Resolve a current policy for each new request; retries within one request use its initial snapshot.
    pub fn with_retry_policy_resolver<F>(mut self, resolver: F) -> Self
    where
        F: Fn() -> RetryPolicy + Send + Sync + 'static,
    {
        self.retry_policy = std::sync::Arc::new(resolver);
        self
    }
    pub fn request_json(req: &Request) -> Value {
        responses_request(req)
    }
    fn connect(&self, req: &Request) -> BoxStream<'static, Result<Connect, LlmError>> {
        let payload = responses_request(req);
        let (client, endpoint, key) = (self.client.clone(), self.endpoint.clone(), self.api_key.clone());
        connect((self.retry_policy)(), move || {
            client
                .post(&endpoint)
                .bearer_auth(&key)
                .header(header::CONTENT_TYPE, "application/json")
                .json(&payload)
        })
    }
}
impl Provider for OpenAiResponsesProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(
            try_stream! { let mut connecting = this.connect(&req); let mut ready = None; while let Some(step) = connecting.next().await { match step? { Connect::Retrying(notice) => yield Event::Retrying(notice), Connect::Ready(response) => { ready = Some(response); break; } } } let response = ready.ok_or_else(|| LlmError::Decode("no response".into()))?; let mut bytes = response.bytes_stream(); let mut parser = SseParser::default(); let mut state = ToolDecodeState::default(); while let Some(chunk) = bytes.next().await { for ev in parser.push(&chunk?)? { for out in decode_responses(&ev, &mut state)? { yield out; } } } for ev in parser.finish()? { for out in decode_responses(&ev, &mut state)? { yield out; } } },
        )
    }
}

#[derive(Clone)]
pub struct OpenAiCompatibleProvider {
    client: Client,
    endpoint: String,
    api_key: Option<String>,
    caps: Caps,
    retry_policy: RetryPolicyResolver,
}
impl OpenAiCompatibleProvider {
    pub fn new(endpoint: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            client: Client::new(),
            endpoint: endpoint.into(),
            api_key,
            caps: Caps::default(),
            retry_policy: fixed_retry_policy(RetryPolicy::default()),
        }
    }
    pub fn with_retries(self, retries: usize) -> Self {
        let mut policy = (self.retry_policy)();
        policy.max_retries = retries.min(u32::MAX as usize) as u32;
        self.with_retry_policy(policy)
    }
    /// Set a fixed policy for requests made through this provider.
    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry_policy = fixed_retry_policy(policy);
        self
    }
    /// Resolve a current policy for each new request; retries within one request use its initial snapshot.
    pub fn with_retry_policy_resolver<F>(mut self, resolver: F) -> Self
    where
        F: Fn() -> RetryPolicy + Send + Sync + 'static,
    {
        self.retry_policy = std::sync::Arc::new(resolver);
        self
    }
    pub fn request_json(req: &Request) -> Value {
        compatible_request(req)
    }
    fn connect(&self, req: &Request) -> BoxStream<'static, Result<Connect, LlmError>> {
        let payload = compatible_request(req);
        let (client, endpoint, key) = (self.client.clone(), self.endpoint.clone(), self.api_key.clone());
        connect((self.retry_policy)(), move || {
            let mut builder = client
                .post(&endpoint)
                .header(header::CONTENT_TYPE, "application/json")
                .json(&payload);
            if let Some(key) = &key {
                builder = builder.bearer_auth(key);
            }
            builder
        })
    }
}
impl Provider for OpenAiCompatibleProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(
            try_stream! { let mut connecting = this.connect(&req); let mut ready = None; while let Some(step) = connecting.next().await { match step? { Connect::Retrying(notice) => yield Event::Retrying(notice), Connect::Ready(response) => { ready = Some(response); break; } } } let response = ready.ok_or_else(|| LlmError::Decode("no response".into()))?; let mut bytes = response.bytes_stream(); let mut parser = SseParser::default(); let mut state = ToolDecodeState::default(); while let Some(chunk) = bytes.next().await { for ev in parser.push(&chunk?)? { for out in decode_compatible(&ev, &mut state)? { yield out; } } } for ev in parser.finish()? { for out in decode_compatible(&ev, &mut state)? { yield out; } } },
        )
    }
}

/// Step of [`connect`]: a retry is about to wait, or the final response is here.
enum Connect {
    Retrying(RetryNotice),
    Ready(Response),
}

/// Sends the request `build` makes under `policy`. Transient failures (408, 429, 5xx, and with
/// `retry_on_network_errors` transport errors) are retried with backoff; each wait is announced first as
/// [`Connect::Retrying`]. The last step is `Ready` with a success response, or an error: a non-retryable status,
/// or the final failure once retries run out (or `Retry-After` exceeds `max_retry_after_ms`).
fn connect<F>(policy: RetryPolicy, mut build: F) -> BoxStream<'static, Result<Connect, LlmError>>
where
    F: FnMut() -> RequestBuilder + Send + 'static,
{
    Box::pin(try_stream! {
        let mut retries = 0;
        loop {
            let reason = match build().send().await {
                Ok(response) => {
                    let status = response.status();
                    if !retryable(status) || retries >= policy.max_retries {
                        yield Connect::Ready(checked(response).await?);
                        return;
                    }
                    let retry_after = if policy.respect_retry_after {
                        response.headers().get(header::RETRY_AFTER).and_then(retry_after_ms)
                    } else {
                        None
                    };
                    if retry_after.is_some_and(|ms| ms > policy.max_retry_after_ms) {
                        yield Connect::Ready(checked(response).await?);
                        return;
                    }
                    let delay = backoff(&policy, retries + 1).max(Duration::from_millis(retry_after.unwrap_or(0)));
                    retries += 1;
                    (format!("HTTP {}", status.as_u16()), delay)
                }
                Err(error) if policy.retry_on_network_errors && retries < policy.max_retries && !error.is_builder() => {
                    retries += 1;
                    (network_reason(&error).to_owned(), backoff(&policy, retries))
                }
                Err(error) => Err(error)?,
            };
            let (reason, delay) = reason;
            yield Connect::Retrying(RetryNotice {
                attempt: retries,
                max_retries: policy.max_retries,
                delay_ms: u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                reason,
            });
            tokio::time::sleep(delay).await;
        }
    })
}

/// [`connect`] without notices, for requests that are not streamed to the user.
async fn send_with_retry<F>(policy: RetryPolicy, build: F) -> Result<Response, LlmError>
where
    F: FnMut() -> RequestBuilder + Send + 'static,
{
    let mut steps = connect(policy, build);
    while let Some(step) = steps.next().await {
        if let Connect::Ready(response) = step? {
            return Ok(response);
        }
    }
    Err(LlmError::Decode("no response".into()))
}

fn network_reason(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection error"
    } else {
        "network error"
    }
}

/// Wait before retry number `retry_number` (1 for the first retry): `initial_backoff_ms * multiplier^(n-1)`,
/// capped at `max_backoff_ms`, plus up to 50% jitter when enabled.
fn backoff(policy: &RetryPolicy, retry_number: u32) -> Duration {
    use rand::Rng;
    let exponent = retry_number.saturating_sub(1) as f64;
    let scaled = (policy.initial_backoff_ms as f64) * policy.multiplier.powf(exponent);
    let base_ms = if !scaled.is_finite() || scaled >= policy.max_backoff_ms as f64 {
        policy.max_backoff_ms
    } else {
        scaled.round() as u64
    };
    let jitter_ms = if policy.jitter {
        rand::rng().random_range(0..=base_ms / 2)
    } else {
        0
    };
    Duration::from_millis(base_ms.saturating_add(jitter_ms))
}

fn retry_after_ms(value: &header::HeaderValue) -> Option<u64> {
    let value = value.to_str().ok()?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds.saturating_mul(1_000));
    }
    let when = httpdate::parse_http_date(value).ok()?;
    let duration = when.duration_since(std::time::SystemTime::now()).unwrap_or_default();
    Some(duration.as_millis().min(u64::MAX as u128) as u64)
}

fn retryable(status: StatusCode) -> bool {
    status == StatusCode::REQUEST_TIMEOUT || status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}
async fn checked(response: Response) -> Result<Response, LlmError> {
    if response.status().is_success() {
        Ok(response)
    } else {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        Err(LlmError::Status { status, body })
    }
}

fn block_text(block: &ContentBlock) -> Value {
    match block {
        ContentBlock::Text(t) => json!({"type":"text","text":t}),
        ContentBlock::Image { media_type, data } => {
            json!({"type":"image","source":{"type":"base64","media_type":media_type,"data":data}})
        }
        ContentBlock::ToolUse { id, name, input } => json!({"type":"tool_use","id":id,"name":name,"input":input}),
        ContentBlock::Opaque(o) => o.value.clone(),
    }
}

/// OpenAI Responses uses a bare data-URL string in an `input_image` item.
fn data_url(media_type: &str, data: &str) -> String {
    format!("data:{media_type};base64,{data}")
}

/// Responses API block encoding. Text stays identical to the Anthropic form; images become `input_image`.
fn responses_block(block: &ContentBlock) -> Value {
    match block {
        ContentBlock::Image { media_type, data } => {
            json!({"type":"input_image","image_url":data_url(media_type, data)})
        }
        other => block_text(other),
    }
}

/// Chat Completions accepts plain text as a string, but images require a multimodal content array. Switching
/// only when a non-text block is present keeps text-only requests byte-stable while never dropping an image.
fn compatible_content(blocks: &[ContentBlock]) -> Value {
    if blocks.iter().all(|block| matches!(block, ContentBlock::Text(_))) {
        let text = blocks
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Value::String(text);
    }
    Value::Array(
        blocks
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text(t) => Some(json!({"type":"text","text":t})),
                ContentBlock::Image { media_type, data } => {
                    Some(json!({"type":"image_url","image_url":{"url":data_url(media_type, data)}}))
                }
                _ => None,
            })
            .collect(),
    )
}

fn cache_control(req: &Request, scope: CacheScope, i: Option<usize>) -> bool {
    req.cache_breakpoints.iter().any(|b| b.scope == scope && b.index == i)
}
fn sorted_tools(req: &Request) -> Vec<&Tool> {
    let mut v = req.tools.iter().collect::<Vec<_>>();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

fn anthropic_request(req: &Request) -> Value {
    let tools = sorted_tools(req).into_iter().map(|t| { let mut v = json!({"name":t.name,"description":t.description,"input_schema":t.schema,"strict":t.strict,"eager_input_streaming":t.eager_input_streaming}); v["input_schema"]["additionalProperties"] = json!(false); v }).collect::<Vec<_>>();
    let system = req
        .system
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let mut v = block_text(b);
            if cache_control(req, CacheScope::System, Some(i)) {
                v["cache_control"] = json!({"type":"ephemeral"});
            }
            v
        })
        .collect::<Vec<_>>();
    let messages = req.messages.iter().enumerate().map(|(i, m)| match m {
        Message::User{content} => { let mut blocks = content.iter().map(block_text).collect::<Vec<_>>(); if let Some(last) = blocks.last_mut() && cache_control(req, CacheScope::Message, Some(i)) { last["cache_control"] = json!({"type":"ephemeral"}); } json!({"role":"user","content":blocks}) },
        Message::Assistant{content} => { let mut blocks = content.iter().map(block_text).collect::<Vec<_>>(); if let Some(last) = blocks.last_mut() && cache_control(req, CacheScope::Message, Some(i)) { last["cache_control"] = json!({"type":"ephemeral"}); } json!({"role":"assistant","content":blocks}) },
        Message::ToolResult{tool_call_id,content,is_error} => json!({"role":"user","content":[{"type":"tool_result","tool_use_id":tool_call_id,"content":content,"is_error":is_error}]}),
        Message::ToolResults{results,content} => {
            let mut blocks = results.iter().map(|r| json!({"type":"tool_result","tool_use_id":r.tool_call_id,"content":r.content,"is_error":r.is_error})).collect::<Vec<_>>();
            blocks.extend(content.iter().map(block_text));
            json!({"role":"user","content":blocks})
        },
        Message::System{content} => json!({"role":"system","content":content}),
    }).collect::<Vec<_>>();
    let out = json!({"model":req.model,"max_tokens":req.max_tokens,"stream":true,"messages":messages,"tools":tools,"tool_choice":{"type":"auto"},"thinking":{"type":"adaptive"},"output_config":{"effort":req.effort.as_deref().unwrap_or("medium")},"system":system});
    out
}

fn anthropic_count_tokens_request(req: &Request) -> Value {
    let mut request = anthropic_request(req);
    let object = request.as_object_mut().expect("request object");
    object.remove("stream");
    object.remove("thinking");
    object.remove("output_config");
    if let Some(tools) = object.get_mut("tools").and_then(Value::as_array_mut) {
        for tool in tools {
            if let Some(tool) = tool.as_object_mut() {
                tool.remove("strict");
                tool.remove("eager_input_streaming");
            }
        }
    }
    request
}

fn anthropic_count_tokens_endpoint(endpoint: &str) -> String {
    endpoint
        .strip_suffix("/messages")
        .map(|base| format!("{base}/messages/count_tokens"))
        .unwrap_or_else(|| format!("{}/count_tokens", endpoint.trim_end_matches('/')))
}

fn decode_anthropic_count_tokens(payload: &Value) -> Result<u32, LlmError> {
    payload["input_tokens"]
        .as_u64()
        .map(|n| n as u32)
        .ok_or_else(|| LlmError::Decode("Anthropic count_tokens response omitted input_tokens".into()))
}

fn parse_tool_arguments(raw: &str) -> Result<(Value, bool), LlmError> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| LlmError::Decode(format!("invalid tool arguments JSON: {e}")))?;
    fn coerce(value: Value, recovered: &mut bool) -> Value {
        match value {
            Value::Array(values) => Value::Array(values.into_iter().map(|v| coerce(v, recovered)).collect()),
            Value::Object(values) => {
                Value::Object(values.into_iter().map(|(k, v)| (k, coerce(v, recovered))).collect())
            }
            Value::String(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Array(values)) => {
                    *recovered = true;
                    coerce(Value::Array(values), recovered)
                }
                Ok(Value::Object(values)) => {
                    *recovered = true;
                    coerce(Value::Object(values), recovered)
                }
                _ => Value::String(text),
            },
            other => other,
        }
    }
    let mut recovered = false;
    Ok((coerce(value, &mut recovered), recovered))
}

fn responses_request(req: &Request) -> Value {
    let mut input = Vec::new();
    let custom_calls = req
        .messages
        .iter()
        .flat_map(|message| match message {
            Message::Assistant { content } => content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::ToolUse { id, name, .. }
                        if req
                            .tools
                            .iter()
                            .any(|tool| tool.name == *name && tool.grammar.is_some()) =>
                    {
                        Some(id.as_str())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect::<std::collections::BTreeSet<_>>();
    for m in &req.messages {
        match m {
            Message::User { content } => {
                input.push(json!({"role":"user","content":content.iter().map(responses_block).collect::<Vec<_>>()}))
            }
            Message::Assistant { content } => {
                let mut standard = Vec::new();
                for block in content {
                    match block {
                        ContentBlock::Opaque(opaque) => input.push(opaque.value.clone()),
                        ContentBlock::ToolUse { id, name, input: args } => {
                            let custom = req
                                .tools
                                .iter()
                                .any(|tool| tool.name == *name && tool.grammar.is_some());
                            if custom {
                                input.push(json!({"type":"custom_tool_call","call_id":id,"name":name,"input":args.to_string()}));
                            } else {
                                input.push(json!({"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()}));
                            }
                        }
                        _ => standard.push(responses_block(block)),
                    }
                }
                if !standard.is_empty() {
                    input.push(json!({"role":"assistant","content":standard}));
                }
            }
            Message::System { content } => input.push(json!({"role":"system","content":content})),
            Message::ToolResult {
                tool_call_id, content, ..
            } => {
                let typ = if custom_calls.contains(tool_call_id.as_str()) {
                    "custom_tool_call_output"
                } else {
                    "function_call_output"
                };
                input.push(json!({"type":typ,"call_id":tool_call_id,"output":content}));
            }
            Message::ToolResults { results, content } => {
                for result in results {
                    let typ = if custom_calls.contains(result.tool_call_id.as_str()) {
                        "custom_tool_call_output"
                    } else {
                        "function_call_output"
                    };
                    input.push(json!({"type":typ,"call_id":result.tool_call_id,"output":result.content}));
                }
                if !content.is_empty() {
                    input
                        .push(json!({"role":"user","content":content.iter().map(responses_block).collect::<Vec<_>>()}));
                }
            }
        }
    }
    let tools=sorted_tools(req).into_iter().map(|t| if let Some(grammar)=&t.grammar { json!({"type":"custom","name":t.name,"description":t.description,"format":{"type":"grammar","syntax":"lark","definition":grammar}}) } else { json!({"type":"function","name":t.name,"description":t.description,"parameters":t.schema,"strict":t.strict}) }).collect::<Vec<_>>();
    let mut out = json!({"model":req.model,"input":input,"tools":tools,"stream":true,"store":false,"max_output_tokens":req.max_tokens,"parallel_tool_calls":true,"include":["reasoning.encrypted_content"]});
    if !req.system.is_empty() {
        out["instructions"] = Value::String(
            req.system
                .iter()
                .filter_map(|b| {
                    if let ContentBlock::Text(t) = b {
                        Some(t.as_str())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    if let Some(e) = &req.effort {
        out["reasoning"] = json!({"effort":e});
    }
    if let Some(k) = &req.prompt_cache_key {
        out["prompt_cache_key"] = json!(k);
    }
    if let Some(id) = &req.previous_response_id {
        out["previous_response_id"] = json!(id);
    }
    out
}

fn compatible_request(req: &Request) -> Value {
    let mut messages = Vec::new();
    if !req.system.is_empty() {
        messages.push(json!({"role":"system","content":req.system.iter().filter_map(|b| if let ContentBlock::Text(t)=b {Some(t.as_str())} else {None}).collect::<Vec<_>>().join("\n")}));
    }
    for m in &req.messages {
        match m {
            Message::User { content } => messages.push(json!({"role":"user","content":compatible_content(content)})),
            Message::Assistant { content } => {
                let text = content
                    .iter()
                    .filter_map(|b| {
                        if let ContentBlock::Text(t) = b {
                            Some(t.as_str())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let calls = content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::ToolUse { id, name, input } => Some(
                            json!({"id":id,"type":"function","function":{"name":name,"arguments":input.to_string()}}),
                        ),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let mut message = json!({"role":"assistant","content":if text.is_empty() { Value::Null } else { Value::String(text) }});
                if !calls.is_empty() {
                    message["tool_calls"] = json!(calls);
                }
                for opaque in content.iter().filter_map(|block| match block {
                    ContentBlock::Opaque(opaque) => opaque.value.as_object(),
                    _ => None,
                }) {
                    if let Some(fields) = message.as_object_mut() {
                        for (key, value) in opaque {
                            if !matches!(key.as_str(), "role" | "content" | "tool_calls") {
                                fields.insert(key.clone(), value.clone());
                            }
                        }
                    }
                }
                messages.push(message);
            }
            Message::System { content } => messages.push(json!({"role":"system","content":content})),
            Message::ToolResult {
                tool_call_id, content, ..
            } => messages.push(json!({"role":"tool","tool_call_id":tool_call_id,"content":content})),
            Message::ToolResults { results, content } => {
                for result in results {
                    messages.push(json!({"role":"tool","tool_call_id":result.tool_call_id,"content":result.content}));
                }
                if !content.is_empty() {
                    messages.push(json!({"role":"user","content":compatible_content(content)}));
                }
            }
        }
    }
    let tools=sorted_tools(req).into_iter().map(|t| json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.schema,"strict":t.strict}})).collect::<Vec<_>>();
    let mut out = json!({"model":req.model,"messages":messages,"stream":true,"stream_options":{"include_usage":true},"tools":tools,"max_tokens":req.max_tokens});
    if let Some(e) = &req.effort {
        out["reasoning_effort"] = json!(e);
    }
    out
}

fn decode_anthropic(ev: &SseEvent, state: &mut AnthropicDecodeState) -> Result<Vec<Event>, LlmError> {
    let v: Value = serde_json::from_str(&ev.data).map_err(|e| LlmError::Decode(e.to_string()))?;
    let typ = v["type"].as_str().or(ev.event.as_deref()).unwrap_or("");
    let mut out = Vec::new();
    match typ {
        "content_block_start" => {
            let b = &v["content_block"];
            let i = v["index"].as_u64().unwrap_or(0).to_string();
            match b["type"].as_str().unwrap_or("") {
                "tool_use" => {
                    let id = b["id"].as_str().unwrap_or(&i).to_owned();
                    state.tool_ids.insert(i.clone(), id.clone());
                    state.tool_arguments.insert(i.clone(), String::new());
                    out.push(Event::ToolCallStart {
                        id,
                        name: b["name"].as_str().unwrap_or("").to_owned(),
                    })
                }
                "thinking" => {
                    state.thinking_blocks.insert(i, b.clone());
                }
                _ => {}
            }
        }
        "content_block_delta" => {
            let i = v["index"].as_u64().unwrap_or(0).to_string();
            let id = state.tool_ids.get(&i).cloned().unwrap_or(i.clone());
            let d = &v["delta"];
            match d["type"].as_str().unwrap_or("") {
                "text_delta" => out.push(Event::TextDelta(d["text"].as_str().unwrap_or("").into())),
                "thinking_delta" => {
                    let delta = d["thinking"].as_str().unwrap_or("");
                    if let Some(block) = state.thinking_blocks.get_mut(&i) {
                        let current = block["thinking"].as_str().unwrap_or("").to_owned();
                        block["thinking"] = json!(format!("{current}{delta}"));
                    }
                    out.push(Event::ThinkingDelta(delta.into()));
                }
                "signature_delta" => {
                    if let Some(block) = state.thinking_blocks.get_mut(&i) {
                        let current = block["signature"].as_str().unwrap_or("").to_owned();
                        block["signature"] = json!(format!("{current}{}", d["signature"].as_str().unwrap_or("")));
                    }
                }
                "input_json_delta" => {
                    let delta = d["partial_json"].as_str().unwrap_or("");
                    state.tool_arguments.entry(i).or_default().push_str(delta);
                    out.push(Event::ToolArgsDelta {
                        id,
                        delta: delta.into(),
                    });
                }
                _ => {}
            }
        }
        "content_block_stop" => {
            let i = v["index"].as_u64().unwrap_or(0).to_string();
            if let Some(block) = state.thinking_blocks.remove(&i) {
                out.push(Event::ThinkingBlock(OpaqueBlock { value: block }));
            }
            if let Some(id) = state.tool_ids.remove(&i) {
                let raw = state.tool_arguments.remove(&i).unwrap_or_default();
                let (arguments, recovered) = parse_tool_arguments(&raw)?;
                state.pending_tool_ends.push((id, arguments, recovered));
            }
        }
        "message_delta" => {
            let d = &v["delta"];
            if let Some(r) = d["stop_reason"].as_str() {
                let reason = stop_reason(r);
                if !matches!(reason, StopReason::MaxTokens | StopReason::Refusal) {
                    out.extend(state.pending_tool_ends.drain(..).map(|(id, arguments, recovered)| {
                        Event::ToolCallEnd {
                            id,
                            arguments,
                            recovered,
                        }
                    }));
                } else {
                    state.pending_tool_ends.clear();
                    state.tool_ids.clear();
                    state.tool_arguments.clear();
                }
                out.push(Event::Stop(reason));
            }
            if let Some(u) = v.get("usage") {
                out.push(Event::Usage(Usage {
                    input: 0,
                    cache_write: 0,
                    cache_read: 0,
                    output: u["output_tokens"].as_u64().unwrap_or(0) as u32,
                    reasoning: 0,
                }));
            }
        }
        "message_start" => {
            let u = &v["message"]["usage"];
            out.push(Event::Usage(Usage {
                input: u["input_tokens"].as_u64().unwrap_or(0) as u32,
                cache_write: u["cache_creation_input_tokens"].as_u64().unwrap_or(0) as u32,
                cache_read: u["cache_read_input_tokens"].as_u64().unwrap_or(0) as u32,
                output: 0,
                reasoning: 0,
            }));
        }
        "message_stop" => {}
        "error" => return Err(LlmError::Decode(v.to_string())),
        _ => {}
    }
    Ok(out)
}
fn decode_responses(ev: &SseEvent, state: &mut ToolDecodeState) -> Result<Vec<Event>, LlmError> {
    let v: Value = serde_json::from_str(&ev.data).map_err(|e| LlmError::Decode(e.to_string()))?;
    let typ = v["type"].as_str().or(ev.event.as_deref()).unwrap_or("");
    let mut out = Vec::new();
    match typ {
        "response.output_text.delta" => out.push(Event::TextDelta(v["delta"].as_str().unwrap_or("").into())),
        "response.reasoning_summary_text.delta" => {
            out.push(Event::ReasoningSummaryDelta(v["delta"].as_str().unwrap_or("").into()))
        }
        "response.reasoning.delta" => out.push(Event::ThinkingBlock(OpaqueBlock { value: v.clone() })),
        "response.output_item.added" => {
            let item = &v["item"];
            if item["type"] == "function_call" {
                let key = item["id"].as_str().unwrap_or("").to_owned();
                let id = item["call_id"].as_str().unwrap_or(&key).to_owned();
                state.ids.insert(key.clone(), id.clone());
                state.arguments.insert(key, String::new());
                out.push(Event::ToolCallStart {
                    id,
                    name: item["name"].as_str().unwrap_or("").into(),
                });
            }
        }
        "response.function_call_arguments.delta" => {
            let key = v["item_id"].as_str().unwrap_or("");
            let id = state
                .ids
                .get(key)
                .cloned()
                .or_else(|| v["call_id"].as_str().map(str::to_owned))
                .unwrap_or_default();
            let delta = v["delta"].as_str().unwrap_or("");
            state.arguments.entry(key.to_owned()).or_default().push_str(delta);
            out.push(Event::ToolArgsDelta {
                id,
                delta: delta.into(),
            });
        }
        "response.output_item.done" => {
            let item = &v["item"];
            if item["type"] == "function_call" {
                let key = item["id"].as_str().unwrap_or("");
                if let Some(id) = state.ids.remove(key) {
                    let raw = item["arguments"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| state.arguments.remove(key))
                        .unwrap_or_default();
                    let (arguments, recovered) = parse_tool_arguments(&raw)?;
                    out.push(Event::ToolCallEnd {
                        id,
                        arguments,
                        recovered,
                    });
                }
            } else if item["type"] == "reasoning" {
                out.push(Event::ThinkingBlock(OpaqueBlock { value: item.clone() }));
            }
        }
        "response.completed" => {
            let r = v["response"]["status"].as_str().unwrap_or("completed");
            out.push(Event::Stop(if r == "completed" {
                StopReason::EndTurn
            } else {
                StopReason::Other(r.into())
            }));
            let u = &v["response"]["usage"];
            if !u.is_null() {
                out.push(Event::Usage(Usage {
                    input: u["input_tokens"].as_u64().unwrap_or(0) as u32,
                    cache_write: 0,
                    cache_read: u["input_tokens_details"]["cached_tokens"].as_u64().unwrap_or(0) as u32,
                    output: u["output_tokens"].as_u64().unwrap_or(0) as u32,
                    reasoning: u["output_tokens_details"]["reasoning_tokens"].as_u64().unwrap_or(0) as u32,
                }));
            }
        }
        "response.failed" => return Err(LlmError::Decode(v.to_string())),
        _ => {}
    }
    Ok(out)
}
fn decode_compatible(ev: &SseEvent, state: &mut ToolDecodeState) -> Result<Vec<Event>, LlmError> {
    if ev.data == "[DONE]" {
        return Ok(vec![Event::Stop(StopReason::EndTurn)]);
    }
    let v: Value = serde_json::from_str(&ev.data).map_err(|e| LlmError::Decode(e.to_string()))?;
    let mut out = Vec::new();
    let choice = &v["choices"][0];
    let d = &choice["delta"];
    if let Some(t) = d["content"].as_str() {
        out.push(Event::TextDelta(t.into()));
    }
    if let Some(t) = d["reasoning_content"].as_str().or(d["reasoning"].as_str()) {
        out.push(Event::ThinkingDelta(t.into()));
    }
    if let Some(calls) = d["tool_calls"].as_array() {
        for call in calls {
            let index = call["index"].as_u64().unwrap_or(0).to_string();
            let call_id = call["id"].as_str().unwrap_or("");
            let f = &call["function"];
            if !call_id.is_empty() {
                state.ids.insert(index.clone(), call_id.to_owned());
                state.arguments.entry(index.clone()).or_default();
                out.push(Event::ToolCallStart {
                    id: call_id.into(),
                    name: f["name"].as_str().unwrap_or("").into(),
                });
            }
            let id = state.ids.get(&index).map(String::as_str).unwrap_or(call_id);
            if let Some(args) = f["arguments"].as_str() {
                state.arguments.entry(index.clone()).or_default().push_str(args);
                out.push(Event::ToolArgsDelta {
                    id: id.into(),
                    delta: args.into(),
                });
            } else if let Some(args) = f["arguments"].as_object() {
                let serialized = Value::Object(args.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).to_string();
                state.arguments.entry(index.clone()).or_default().push_str(&serialized);
                out.push(Event::ToolArgsDelta {
                    id: id.into(),
                    delta: serialized,
                });
            }
        }
    }
    if let Some(reason) = choice["finish_reason"].as_str() {
        if reason == "tool_calls" {
            for (index, id) in std::mem::take(&mut state.ids) {
                let raw = state.arguments.remove(&index).unwrap_or_default();
                let (arguments, recovered) = parse_tool_arguments(&raw)?;
                out.push(Event::ToolCallEnd {
                    id,
                    arguments,
                    recovered,
                });
            }
        }
        out.push(Event::Stop(stop_reason(reason)));
    }
    if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
        out.push(Event::Usage(Usage {
            input: u["prompt_tokens"].as_u64().unwrap_or(0) as u32,
            cache_write: 0,
            cache_read: u["prompt_tokens_details"]["cached_tokens"].as_u64().unwrap_or(0) as u32,
            output: u["completion_tokens"].as_u64().unwrap_or(0) as u32,
            reasoning: u["completion_tokens_details"]["reasoning_tokens"].as_u64().unwrap_or(0) as u32,
        }));
    }
    Ok(out)
}
fn stop_reason(s: &str) -> StopReason {
    match s {
        "end_turn" | "stop" | "completed" => StopReason::EndTurn,
        "tool_use" | "tool_calls" => StopReason::ToolUse,
        "max_tokens" | "length" => StopReason::MaxTokens,
        "refusal" => StopReason::Refusal,
        x => StopReason::Other(x.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn req() -> Request {
        Request {
            model: "m".into(),
            system: vec![ContentBlock::Text("sys".into())],
            tools: vec![Tool {
                name: "z_tool".into(),
                description: "desc".into(),
                schema: json!({"type":"object","properties":{}}),
                strict: true,
                eager_input_streaming: true,
                grammar: Some("start: \"x\"".into()),
            }],
            messages: vec![Message::User {
                content: vec![ContentBlock::Text("hi".into())],
            }],
            cache_breakpoints: vec![CacheBreakpoint {
                scope: CacheScope::System,
                index: Some(0),
            }],
            effort: Some("low".into()),
            max_tokens: 123,
            prompt_cache_key: Some("session".into()),
            previous_response_id: None,
        }
    }
    fn two_turn_tool_req() -> Request {
        Request {
            model: "m".into(),
            system: vec![],
            tools: vec![
                Tool {
                    name: "ping".into(),
                    description: "Ping".into(),
                    schema: json!({"type":"object","properties":{"message":{"type":"string"}}}),
                    strict: false,
                    eager_input_streaming: false,
                    grammar: None,
                },
                Tool {
                    name: "edit".into(),
                    description: "Edit".into(),
                    schema: json!({"type":"object","properties":{"input":{"type":"string"}}}),
                    strict: false,
                    eager_input_streaming: false,
                    grammar: Some("start: \"x\"".into()),
                },
            ],
            messages: vec![
                Message::User {
                    content: vec![ContentBlock::Text("call ping".into())],
                },
                Message::Assistant {
                    content: vec![ContentBlock::ToolUse {
                        id: "call-1".into(),
                        name: "ping".into(),
                        input: json!({"message":"hi"}),
                    }],
                },
                Message::ToolResults {
                    results: vec![ToolResultBlock {
                        tool_call_id: "call-1".into(),
                        content: "pong".into(),
                        is_error: false,
                    }],
                    content: vec![],
                },
                Message::User {
                    content: vec![ContentBlock::Text("now edit".into())],
                },
                Message::Assistant {
                    content: vec![ContentBlock::ToolUse {
                        id: "call-2".into(),
                        name: "edit".into(),
                        input: json!({"input":"x"}),
                    }],
                },
                Message::ToolResults {
                    results: vec![ToolResultBlock {
                        tool_call_id: "call-2".into(),
                        content: "edited".into(),
                        is_error: false,
                    }],
                    content: vec![],
                },
            ],
            cache_breakpoints: vec![],
            effort: None,
            max_tokens: 64,
            prompt_cache_key: None,
            previous_response_id: None,
        }
    }
    #[test]
    fn sse_handles_split_utf8_crlf_and_multiline() {
        let mut p = SseParser::default();
        assert!(p.push(b"data: \xE2").unwrap().is_empty());
        assert!(p.push(b"\x82\xAC\r\ndata: second\r\n\r\n").unwrap()[0].data == "€\nsecond");
    }
    #[test]
    fn sse_ignores_comments_and_dispatches_event() {
        let mut p = SseParser::default();
        let v = p.push(b": ping\nevent: delta\ndata: x\n\n").unwrap();
        assert_eq!(v[0].event.as_deref(), Some("delta"));
        assert_eq!(v[0].data, "x");
    }
    #[test]
    fn anthropic_request_golden() {
        assert_eq!(
            AnthropicProvider::request_json(&req()),
            json!({"model":"m","max_tokens":123,"stream":true,"messages":[{"role":"user","content":[{"type":"text","text":"hi"}]}],"tools":[{"name":"z_tool","description":"desc","input_schema":{"type":"object","properties":{},"additionalProperties":false},"strict":true,"eager_input_streaming":true}],"tool_choice":{"type":"auto"},"thinking":{"type":"adaptive"},"output_config":{"effort":"low"},"system":[{"type":"text","text":"sys","cache_control":{"type":"ephemeral"}}]})
        );
    }
    #[test]
    fn responses_request_golden() {
        assert_eq!(
            OpenAiResponsesProvider::request_json(&req()),
            json!({"model":"m","input":[{"role":"user","content":[{"type":"text","text":"hi"}]}],"tools":[{"type":"custom","name":"z_tool","description":"desc","format":{"type":"grammar","syntax":"lark","definition":"start: \"x\""}}],"stream":true,"store":false,"max_output_tokens":123,"parallel_tool_calls":true,"include":["reasoning.encrypted_content"],"instructions":"sys","reasoning":{"effort":"low"},"prompt_cache_key":"session"})
        );
    }
    #[test]
    fn compatible_request_golden() {
        assert_eq!(
            OpenAiCompatibleProvider::request_json(&req()),
            json!({"model":"m","messages":[{"role":"system","content":"sys"},{"role":"user","content":"hi"}],"stream":true,"stream_options":{"include_usage":true},"tools":[{"type":"function","function":{"name":"z_tool","description":"desc","parameters":{"type":"object","properties":{}},"strict":true}}],"max_tokens":123,"reasoning_effort":"low"})
        );
    }
    #[test]
    fn two_turn_tool_conversation_request_json_golden_per_backend() {
        let req = two_turn_tool_req();
        assert_eq!(
            AnthropicProvider::request_json(&req),
            json!({
                "model":"m","max_tokens":64,"stream":true,"system":[],"tool_choice":{"type":"auto"},"thinking":{"type":"adaptive"},"output_config":{"effort":"medium"},
                "tools":[
                    {"name":"edit","description":"Edit","input_schema":{"type":"object","properties":{"input":{"type":"string"}},"additionalProperties":false},"strict":false,"eager_input_streaming":false},
                    {"name":"ping","description":"Ping","input_schema":{"type":"object","properties":{"message":{"type":"string"}},"additionalProperties":false},"strict":false,"eager_input_streaming":false}
                ],
                "messages":[
                    {"role":"user","content":[{"type":"text","text":"call ping"}]},
                    {"role":"assistant","content":[{"type":"tool_use","id":"call-1","name":"ping","input":{"message":"hi"}}]},
                    {"role":"user","content":[{"type":"tool_result","tool_use_id":"call-1","content":"pong","is_error":false}]},
                    {"role":"user","content":[{"type":"text","text":"now edit"}]},
                    {"role":"assistant","content":[{"type":"tool_use","id":"call-2","name":"edit","input":{"input":"x"}}]},
                    {"role":"user","content":[{"type":"tool_result","tool_use_id":"call-2","content":"edited","is_error":false}]}
                ]
            })
        );
        assert_eq!(
            OpenAiResponsesProvider::request_json(&req),
            json!({
                "model":"m","input":[
                    {"role":"user","content":[{"type":"text","text":"call ping"}]},
                    {"type":"function_call","call_id":"call-1","name":"ping","arguments":"{\"message\":\"hi\"}"},
                    {"type":"function_call_output","call_id":"call-1","output":"pong"},
                    {"role":"user","content":[{"type":"text","text":"now edit"}]},
                    {"type":"custom_tool_call","call_id":"call-2","name":"edit","input":"{\"input\":\"x\"}"},
                    {"type":"custom_tool_call_output","call_id":"call-2","output":"edited"}
                ],"tools":[
                {"type":"custom","name":"edit","description":"Edit","format":{"type":"grammar","syntax":"lark","definition":"start: \"x\""}},
                {"type":"function","name":"ping","description":"Ping","parameters":{"type":"object","properties":{"message":{"type":"string"}}},"strict":false}
                ],"stream":true,"store":false,"max_output_tokens":64,"parallel_tool_calls":true,"include":["reasoning.encrypted_content"]
            })
        );
        assert_eq!(
            OpenAiCompatibleProvider::request_json(&req),
            json!({
                "model":"m","messages":[
                    {"role":"user","content":"call ping"},
                    {"role":"assistant","content":null,"tool_calls":[{"id":"call-1","type":"function","function":{"name":"ping","arguments":"{\"message\":\"hi\"}"}}]},
                    {"role":"tool","tool_call_id":"call-1","content":"pong"},
                    {"role":"user","content":"now edit"},
                    {"role":"assistant","content":null,"tool_calls":[{"id":"call-2","type":"function","function":{"name":"edit","arguments":"{\"input\":\"x\"}"}}]},
                    {"role":"tool","tool_call_id":"call-2","content":"edited"}
                ],"stream":true,"stream_options":{"include_usage":true},"tools":[
                    {"type":"function","function":{"name":"edit","description":"Edit","parameters":{"type":"object","properties":{"input":{"type":"string"}}},"strict":false}},
                    {"type":"function","function":{"name":"ping","description":"Ping","parameters":{"type":"object","properties":{"message":{"type":"string"}}},"strict":false}}
                ],"max_tokens":64
            })
        );
    }
    #[test]
    fn compatible_request_replays_opaque_assistant_fields_verbatim() {
        let mut request = two_turn_tool_req();
        if let Message::Assistant { content } = &mut request.messages[1] {
            content.push(ContentBlock::Opaque(OpaqueBlock {
                value: json!({"reasoning_content":"provider reasoning","encrypted_reasoning":"ciphertext"}),
            }));
        }
        let encoded = OpenAiCompatibleProvider::request_json(&request);
        assert_eq!(encoded["messages"][1]["reasoning_content"], "provider reasoning");
        assert_eq!(encoded["messages"][1]["encrypted_reasoning"], "ciphertext");
    }
    #[test]
    fn anthropic_fixture_decodes_text_tool_usage_stop() {
        let mut ids = AnthropicDecodeState::default();
        let start=SseEvent{event:None,data:r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"call-2","name":"edit"}}"#.into()};
        assert_eq!(
            decode_anthropic(&start, &mut ids).unwrap(),
            vec![Event::ToolCallStart {
                id: "call-2".into(),
                name: "edit".into()
            }]
        );
        let ev = SseEvent {
            event: None,
            data: r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{}"}}"#
                .into(),
        };
        assert_eq!(
            decode_anthropic(&ev, &mut ids).unwrap(),
            vec![Event::ToolArgsDelta {
                id: "call-2".into(),
                delta: "{}".into()
            }]
        );
        let ev = SseEvent {
            event: None,
            data: r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":8}}"#.into(),
        };
        assert_eq!(
            decode_anthropic(&ev, &mut ids).unwrap()[0],
            Event::Stop(StopReason::MaxTokens)
        );
    }
    #[test]
    fn anthropic_thinking_fixture_preserves_signature_for_replay() {
        let mut state = AnthropicDecodeState::default();
        let start = SseEvent {
            event: None,
            data: r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#
                .into(),
        };
        decode_anthropic(&start, &mut state).unwrap();
        let thinking = SseEvent {
            event: None,
            data: r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"reason"}}"#
                .into(),
        };
        assert_eq!(
            decode_anthropic(&thinking, &mut state).unwrap(),
            vec![Event::ThinkingDelta("reason".into())]
        );
        let signature = SseEvent {
            event: None,
            data: r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed"}}"#
                .into(),
        };
        assert!(decode_anthropic(&signature, &mut state).unwrap().is_empty());
        let stop = SseEvent {
            event: None,
            data: r#"{"type":"content_block_stop","index":0}"#.into(),
        };
        assert!(
            matches!(&decode_anthropic(&stop, &mut state).unwrap()[0], Event::ThinkingBlock(block) if block.value["thinking"] == "reason" && block.value["signature"] == "signed")
        );
    }
    #[test]
    fn responses_fixture_decodes_reasoning_and_args() {
        let mut ids = ToolDecodeState::default();
        let start=SseEvent{event:None,data:r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"item1","call_id":"c1","name":"edit"}}"#.into()};
        assert_eq!(
            decode_responses(&start, &mut ids).unwrap(),
            vec![Event::ToolCallStart {
                id: "c1".into(),
                name: "edit".into()
            }]
        );
        let ev = SseEvent {
            event: None,
            data: r#"{"type":"response.function_call_arguments.delta","item_id":"item1","delta":"{}"}"#.into(),
        };
        assert_eq!(
            decode_responses(&ev, &mut ids).unwrap(),
            vec![Event::ToolArgsDelta {
                id: "c1".into(),
                delta: "{}".into()
            }]
        );
        let ev = SseEvent {
            event: None,
            data: r#"{"type":"response.output_item.done","item":{"type":"reasoning","encrypted_content":"secret"}}"#
                .into(),
        };
        assert!(
            matches!(&decode_responses(&ev,&mut ids).unwrap()[0],Event::ThinkingBlock(b) if b.value["encrypted_content"]=="secret")
        );
    }
    #[test]
    fn compatible_fixture_decodes_string_args_usage_and_reasoning() {
        let ev=SseEvent{event:None,data:r#"{"choices":[{"delta":{"reasoning_content":"hmm","tool_calls":[{"id":"c","function":{"name":"edit","arguments":"{\"x\":1}"}}]},"finish_reason":null}],"usage":{"prompt_tokens":5,"completion_tokens":2,"completion_tokens_details":{"reasoning_tokens":1}}}"#.into()};
        let out = decode_compatible(&ev, &mut ToolDecodeState::default()).unwrap();
        assert!(out.contains(&Event::ThinkingDelta("hmm".into())));
        assert!(out.contains(&Event::ToolArgsDelta {
            id: "c".into(),
            delta: r#"{"x":1}"#.into()
        }));
        assert!(out.contains(&Event::Usage(Usage {
            input: 5,
            cache_write: 0,
            cache_read: 0,
            output: 2,
            reasoning: 1
        })));
    }

    #[test]
    fn anthropic_count_tokens_fixture_uses_count_endpoint_payload() {
        let payload = anthropic_count_tokens_request(&req());
        assert!(payload.get("stream").is_none());
        assert!(payload.get("thinking").is_none());
        assert_eq!(
            payload["tools"][0],
            json!({"name":"z_tool","description":"desc","input_schema":{"type":"object","properties":{},"additionalProperties":false}})
        );
        assert_eq!(payload["model"], "m");
        assert_eq!(
            anthropic_count_tokens_endpoint("https://api.anthropic.com/v1/messages"),
            "https://api.anthropic.com/v1/messages/count_tokens"
        );
        assert_eq!(decode_anthropic_count_tokens(&json!({"input_tokens":37})).unwrap(), 37);
        assert!(decode_anthropic_count_tokens(&json!({})).is_err());
    }

    #[test]
    fn tool_arguments_validate_and_recover_nested_json_containers() {
        assert_eq!(
            parse_tool_arguments(r#"{"nested":"[{\"x\":1}]"}"#).unwrap(),
            (json!({"nested":[{"x":1}]}), true)
        );
        assert!(parse_tool_arguments("{broken").is_err());
        assert_eq!(parse_tool_arguments("{}").unwrap(), (json!({}), false));
    }

    #[test]
    fn compatible_tool_end_contains_validated_and_recovered_arguments() {
        let event = SseEvent {
            event: None,
            data: r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c","function":{"name":"edit","arguments":"{\"nested\":\"{\\\"x\\\":1}\"}"}}]},"finish_reason":"tool_calls"}]}"#.into(),
        };
        let out = decode_compatible(&event, &mut ToolDecodeState::default()).unwrap();
        assert!(out.iter().any(|event| matches!(event, Event::ToolCallEnd { id, arguments, recovered: true } if id == "c" && arguments == &json!({"nested":{"x":1}}))));
    }

    #[test]
    fn anthropic_truncated_tool_never_emits_tool_call_end() {
        let mut state = AnthropicDecodeState::default();
        let start = SseEvent {
            event: None,
            data:
                r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"c","name":"edit"}}"#
                    .into(),
        };
        let delta = SseEvent {
            event: None,
            data: r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}}"#
                .into(),
        };
        let block_stop = SseEvent {
            event: None,
            data: r#"{"type":"content_block_stop","index":0}"#.into(),
        };
        let message_stop = SseEvent {
            event: None,
            data: r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#.into(),
        };
        decode_anthropic(&start, &mut state).unwrap();
        decode_anthropic(&delta, &mut state).unwrap();
        assert!(decode_anthropic(&block_stop, &mut state).unwrap().is_empty());
        let out = decode_anthropic(&message_stop, &mut state).unwrap();
        assert!(out.contains(&Event::Stop(StopReason::MaxTokens)));
        assert!(!out.iter().any(|event| matches!(event, Event::ToolCallEnd { .. })));
    }

    fn image_req() -> Request {
        let mut request = req();
        request.messages = vec![Message::User {
            content: vec![
                ContentBlock::Text("describe".into()),
                ContentBlock::Image {
                    media_type: "image/png".into(),
                    data: "YWJj".into(),
                },
            ],
        }];
        request
    }

    #[test]
    fn anthropic_encodes_image_as_base64_source_block() {
        let json = AnthropicProvider::request_json(&image_req());
        assert_eq!(
            json["messages"][0]["content"],
            json!([
                {"type":"text","text":"describe"},
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"YWJj"}}
            ])
        );
    }

    #[test]
    fn responses_encodes_image_as_input_image_data_url() {
        let json = OpenAiResponsesProvider::request_json(&image_req());
        assert_eq!(
            json["input"][0]["content"],
            json!([
                {"type":"text","text":"describe"},
                {"type":"input_image","image_url":"data:image/png;base64,YWJj"}
            ])
        );
    }

    #[test]
    fn chat_completions_encodes_image_as_image_url_data_url() {
        let json = OpenAiCompatibleProvider::request_json(&image_req());
        assert_eq!(
            json["messages"][1]["content"],
            json!([
                {"type":"text","text":"describe"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,YWJj"}}
            ])
        );
        // Images in tool-result notes must not be dropped either.
        let mut request = req();
        request.messages = vec![Message::ToolResults {
            results: vec![],
            content: vec![ContentBlock::Image {
                media_type: "image/webp".into(),
                data: "eA==".into(),
            }],
        }];
        let json = OpenAiCompatibleProvider::request_json(&request);
        assert_eq!(
            json["messages"][1]["content"][0]["image_url"]["url"],
            "data:image/webp;base64,eA=="
        );
    }

    #[test]
    fn text_only_content_stays_a_plain_string() {
        let json = OpenAiCompatibleProvider::request_json(&req());
        assert_eq!(json["messages"][1]["content"], "hi");
    }

    #[test]
    fn vision_capability_is_explicit_and_defaults_off() {
        assert!(!Caps::default().vision);
        assert!(AnthropicProvider::new("k").caps("m").vision);
        assert!(OpenAiResponsesProvider::new("k").caps("m").vision);
        assert!(!OpenAiCompatibleProvider::new("http://h/v1", None).caps("m").vision);
        let caps = Caps {
            vision: true,
            ..Caps::default()
        };
        assert!(caps.vision);
    }

    #[test]
    fn retry_policy_covers_transient_statuses_and_honors_retry_after() {
        for status in [
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::from_u16(520).unwrap(),
            StatusCode::from_u16(529).unwrap(),
        ] {
            assert!(retryable(status));
        }
        for status in [StatusCode::BAD_REQUEST, StatusCode::UNAUTHORIZED, StatusCode::NOT_FOUND] {
            assert!(!retryable(status));
        }
        assert_eq!(retry_after_ms(&header::HeaderValue::from_static("3")), Some(3_000));
        assert_eq!(retry_after_ms(&header::HeaderValue::from_static("soon")), None);
    }

    #[test]
    fn backoff_grows_by_the_multiplier_and_is_capped() {
        let policy = RetryPolicy {
            initial_backoff_ms: 100,
            multiplier: 3.0,
            max_backoff_ms: 1_000,
            jitter: false,
            ..RetryPolicy::default()
        };
        let delays: Vec<u64> = (1..=5).map(|n| backoff(&policy, n).as_millis() as u64).collect();
        assert_eq!(delays, [100, 300, 900, 1_000, 1_000]);
    }

    #[test]
    fn jitter_adds_at_most_half_the_backoff() {
        let policy = RetryPolicy {
            initial_backoff_ms: 200,
            ..RetryPolicy::default()
        };
        for _ in 0..200 {
            let ms = backoff(&policy, 1).as_millis() as u64;
            assert!((200..=300).contains(&ms), "{ms}");
        }
    }
}
