//! Streaming clients for Anthropic Messages, OpenAI Responses, and compatible chat APIs.

use std::{collections::BTreeMap, pin::Pin};

use async_stream::try_stream;
use futures_util::{StreamExt, stream::BoxStream};
use reqwest::{Client, Response, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

pub type ModelId = str;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub freeform_tools: bool,
    pub eager_streaming: bool,
    pub prompt_cache: bool,
    pub threads: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum ContentBlock {
    Text(String),
    Image { media_type: String, data: String },
    Opaque(OpaqueBlock),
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
    ThinkingBlock(OpaqueBlock),
    ToolCallStart { id: String, name: String },
    ToolArgsDelta { id: String, delta: String },
    ToolCallEnd { id: String },
    Usage(Usage),
    Stop(StopReason),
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

pub type CountTokensFuture =
    Pin<Box<dyn futures_core::Future<Output = Result<u32, LlmError>> + Send>>;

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
    thinking_blocks: BTreeMap<String, Value>,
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
                ..Caps::default()
            },
        }
    }
    pub fn request_json(req: &Request) -> Value {
        anthropic_request(req)
    }
    async fn send(&self, req: &Request) -> Result<Response, LlmError> {
        let r = self
            .client
            .post(&self.endpoint)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .header(header::CONTENT_TYPE, "application/json")
            .json(&anthropic_request(req))
            .send()
            .await?;
        checked(r).await
    }
}
impl Provider for AnthropicProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(
            try_stream! { let response = this.send(&req).await?; let mut bytes = response.bytes_stream(); let mut parser = SseParser::default(); let mut state = AnthropicDecodeState::default(); while let Some(chunk) = bytes.next().await { for ev in parser.push(&chunk?)? { for out in decode_anthropic(&ev, &mut state)? { yield out; } } } for ev in parser.finish()? { for out in decode_anthropic(&ev, &mut state)? { yield out; } } },
        )
    }
}

#[derive(Clone)]
pub struct OpenAiResponsesProvider {
    client: Client,
    endpoint: String,
    api_key: String,
    caps: Caps,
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
                ..Caps::default()
            },
        }
    }
    pub fn request_json(req: &Request) -> Value {
        responses_request(req)
    }
    async fn send(&self, req: &Request) -> Result<Response, LlmError> {
        let r = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .header(header::CONTENT_TYPE, "application/json")
            .json(&responses_request(req))
            .send()
            .await?;
        checked(r).await
    }
}
impl Provider for OpenAiResponsesProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(
            try_stream! { let response = this.send(&req).await?; let mut bytes = response.bytes_stream(); let mut parser = SseParser::default(); let mut ids = BTreeMap::new(); while let Some(chunk) = bytes.next().await { for ev in parser.push(&chunk?)? { for out in decode_responses(&ev, &mut ids)? { yield out; } } } for ev in parser.finish()? { for out in decode_responses(&ev, &mut ids)? { yield out; } } },
        )
    }
}

#[derive(Clone)]
pub struct OpenAiCompatibleProvider {
    client: Client,
    endpoint: String,
    api_key: Option<String>,
    caps: Caps,
    max_retries: usize,
}
impl OpenAiCompatibleProvider {
    pub fn new(endpoint: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            client: Client::new(),
            endpoint: endpoint.into(),
            api_key,
            caps: Caps::default(),
            max_retries: 3,
        }
    }
    pub fn with_retries(mut self, retries: usize) -> Self {
        self.max_retries = retries;
        self
    }
    pub fn request_json(req: &Request) -> Value {
        compatible_request(req)
    }
    async fn send(&self, req: &Request) -> Result<Response, LlmError> {
        let mut attempt = 0;
        loop {
            let mut builder = self
                .client
                .post(&self.endpoint)
                .header(header::CONTENT_TYPE, "application/json")
                .json(&compatible_request(req));
            if let Some(key) = &self.api_key {
                builder = builder.bearer_auth(key);
            }
            match builder.send().await {
                Ok(response) if retryable(response.status()) && attempt < self.max_retries => {
                    attempt += 1;
                    tokio_sleep(attempt).await;
                }
                Ok(response) => return checked(response).await,
                Err(error) if attempt < self.max_retries => {
                    attempt += 1;
                    tokio_sleep(attempt).await;
                    drop(error);
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}
impl Provider for OpenAiCompatibleProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(
            try_stream! { let response = this.send(&req).await?; let mut bytes = response.bytes_stream(); let mut parser = SseParser::default(); let mut ids = BTreeMap::new(); while let Some(chunk) = bytes.next().await { for ev in parser.push(&chunk?)? { for out in decode_compatible(&ev, &mut ids)? { yield out; } } } for ev in parser.finish()? { for out in decode_compatible(&ev, &mut ids)? { yield out; } } },
        )
    }
}

async fn tokio_sleep(attempt: usize) {
    tokio::time::sleep(std::time::Duration::from_millis(
        200_u64.saturating_mul(1 << (attempt.min(5) - 1)),
    ))
    .await;
}
fn retryable(status: StatusCode) -> bool {
    status == StatusCode::REQUEST_TIMEOUT
        || status == StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error()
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
        ContentBlock::Opaque(o) => o.value.clone(),
    }
}
fn cache_control(req: &Request, scope: CacheScope, i: Option<usize>) -> bool {
    req.cache_breakpoints
        .iter()
        .any(|b| b.scope == scope && b.index == i)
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
        Message::System{content} => json!({"role":"system","content":content}),
    }).collect::<Vec<_>>();
    let out = json!({"model":req.model,"max_tokens":req.max_tokens,"stream":true,"messages":messages,"tools":tools,"tool_choice":{"type":"auto"},"thinking":{"type":"adaptive"},"output_config":{"effort":req.effort.as_deref().unwrap_or("medium")},"system":system});
    out
}

fn responses_request(req: &Request) -> Value {
    let mut input = Vec::new();
    for m in &req.messages {
        match m {
            Message::User { content } => input.push(
                json!({"role":"user","content":content.iter().map(block_text).collect::<Vec<_>>()}),
            ),
            Message::Assistant { content } => {
                let mut standard = Vec::new();
                for block in content {
                    if let ContentBlock::Opaque(opaque) = block {
                        input.push(opaque.value.clone());
                    } else {
                        standard.push(block_text(block));
                    }
                }
                if !standard.is_empty() {
                    input.push(json!({"role":"assistant","content":standard}));
                }
            }
            Message::System { content } => input.push(json!({"role":"system","content":content})),
            Message::ToolResult {
                tool_call_id,
                content,
                ..
            } => input.push(
                json!({"type":"function_call_output","call_id":tool_call_id,"output":content}),
            ),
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
        Message::User{content} => messages.push(json!({"role":"user","content":content.iter().filter_map(|b| if let ContentBlock::Text(t)=b {Some(t.as_str())} else {None}).collect::<Vec<_>>().join("\n")})),
        Message::Assistant{content} => messages.push(json!({"role":"assistant","content":content.iter().filter_map(|b| if let ContentBlock::Text(t)=b {Some(t.as_str())} else {None}).collect::<Vec<_>>().join("\n")})),
        Message::System{content} => messages.push(json!({"role":"system","content":content})),
        Message::ToolResult{tool_call_id,content,..} => messages.push(json!({"role":"tool","tool_call_id":tool_call_id,"content":content})),
    }
    }
    let tools=sorted_tools(req).into_iter().map(|t| json!({"type":"function","function":{"name":t.name,"description":t.description,"parameters":t.schema,"strict":t.strict}})).collect::<Vec<_>>();
    let mut out = json!({"model":req.model,"messages":messages,"stream":true,"stream_options":{"include_usage":true},"tools":tools,"max_tokens":req.max_tokens});
    if let Some(e) = &req.effort {
        out["reasoning_effort"] = json!(e);
    }
    out
}

fn decode_anthropic(
    ev: &SseEvent,
    state: &mut AnthropicDecodeState,
) -> Result<Vec<Event>, LlmError> {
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
                    state.tool_ids.insert(i, id.clone());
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
                        block["signature"] = json!(format!(
                            "{current}{}",
                            d["signature"].as_str().unwrap_or("")
                        ));
                    }
                }
                "input_json_delta" => out.push(Event::ToolArgsDelta {
                    id,
                    delta: d["partial_json"].as_str().unwrap_or("").into(),
                }),
                _ => {}
            }
        }
        "content_block_stop" => {
            let i = v["index"].as_u64().unwrap_or(0).to_string();
            if let Some(block) = state.thinking_blocks.remove(&i) {
                out.push(Event::ThinkingBlock(OpaqueBlock { value: block }));
            }
            if let Some(id) = state.tool_ids.remove(&i) {
                out.push(Event::ToolCallEnd { id });
            }
        }
        "message_delta" => {
            let d = &v["delta"];
            if let Some(r) = d["stop_reason"].as_str() {
                out.push(Event::Stop(stop_reason(r)));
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
fn decode_responses(
    ev: &SseEvent,
    ids: &mut BTreeMap<String, String>,
) -> Result<Vec<Event>, LlmError> {
    let v: Value = serde_json::from_str(&ev.data).map_err(|e| LlmError::Decode(e.to_string()))?;
    let typ = v["type"].as_str().or(ev.event.as_deref()).unwrap_or("");
    let mut out = Vec::new();
    match typ {
        "response.output_text.delta" => {
            out.push(Event::TextDelta(v["delta"].as_str().unwrap_or("").into()))
        }
        "response.reasoning_summary_text.delta" => out.push(Event::ThinkingDelta(
            v["delta"].as_str().unwrap_or("").into(),
        )),
        "response.reasoning.delta" => {
            out.push(Event::ThinkingBlock(OpaqueBlock { value: v.clone() }))
        }
        "response.output_item.added" => {
            let item = &v["item"];
            if item["type"] == "function_call" {
                let key = item["id"].as_str().unwrap_or("").to_owned();
                let id = item["call_id"].as_str().unwrap_or(&key).to_owned();
                ids.insert(key, id.clone());
                out.push(Event::ToolCallStart {
                    id,
                    name: item["name"].as_str().unwrap_or("").into(),
                });
            }
        }
        "response.function_call_arguments.delta" => {
            let key = v["item_id"].as_str().unwrap_or("");
            let id = ids
                .get(key)
                .cloned()
                .or_else(|| v["call_id"].as_str().map(str::to_owned))
                .unwrap_or_default();
            out.push(Event::ToolArgsDelta {
                id,
                delta: v["delta"].as_str().unwrap_or("").into(),
            });
        }
        "response.output_item.done" => {
            let item = &v["item"];
            if item["type"] == "function_call" {
                let key = item["id"].as_str().unwrap_or("");
                if let Some(id) = ids.remove(key) {
                    out.push(Event::ToolCallEnd { id });
                }
            } else if item["type"] == "reasoning" {
                out.push(Event::ThinkingBlock(OpaqueBlock {
                    value: item.clone(),
                }));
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
                    cache_read: u["input_tokens_details"]["cached_tokens"]
                        .as_u64()
                        .unwrap_or(0) as u32,
                    output: u["output_tokens"].as_u64().unwrap_or(0) as u32,
                    reasoning: u["output_tokens_details"]["reasoning_tokens"]
                        .as_u64()
                        .unwrap_or(0) as u32,
                }));
            }
        }
        "response.failed" => return Err(LlmError::Decode(v.to_string())),
        _ => {}
    }
    Ok(out)
}
fn decode_compatible(
    ev: &SseEvent,
    ids: &mut BTreeMap<String, String>,
) -> Result<Vec<Event>, LlmError> {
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
                ids.insert(index.clone(), call_id.to_owned());
                out.push(Event::ToolCallStart {
                    id: call_id.into(),
                    name: f["name"].as_str().unwrap_or("").into(),
                });
            }
            let id = ids.get(&index).map(String::as_str).unwrap_or(call_id);
            if let Some(args) = f["arguments"].as_str() {
                out.push(Event::ToolArgsDelta {
                    id: id.into(),
                    delta: args.into(),
                });
            } else if let Some(args) = f["arguments"].as_object() {
                out.push(Event::ToolArgsDelta {
                    id: id.into(),
                    delta: Value::Object(
                        args.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                    )
                    .to_string(),
                });
            }
        }
    }
    if let Some(reason) = choice["finish_reason"].as_str() {
        if reason == "tool_calls" {
            out.extend(ids.values().cloned().map(|id| Event::ToolCallEnd { id }));
            ids.clear();
        }
        out.push(Event::Stop(stop_reason(reason)));
    }
    if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
        out.push(Event::Usage(Usage {
            input: u["prompt_tokens"].as_u64().unwrap_or(0) as u32,
            cache_write: 0,
            cache_read: u["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0) as u32,
            output: u["completion_tokens"].as_u64().unwrap_or(0) as u32,
            reasoning: u["completion_tokens_details"]["reasoning_tokens"]
                .as_u64()
                .unwrap_or(0) as u32,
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
        let ev=SseEvent{event:None,data:r#"{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{}"}}"#.into()};
        assert_eq!(
            decode_anthropic(&ev, &mut ids).unwrap(),
            vec![Event::ToolArgsDelta {
                id: "call-2".into(),
                delta: "{}".into()
            }]
        );
        let ev=SseEvent{event:None,data:r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":8}}"#.into()};
        assert_eq!(
            decode_anthropic(&ev, &mut ids).unwrap()[0],
            Event::Stop(StopReason::MaxTokens)
        );
    }
    #[test]
    fn anthropic_thinking_fixture_preserves_signature_for_replay() {
        let mut state = AnthropicDecodeState::default();
        let start = SseEvent { event: None, data: r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#.into() };
        decode_anthropic(&start, &mut state).unwrap();
        let thinking = SseEvent { event: None, data: r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"reason"}}"#.into() };
        assert_eq!(
            decode_anthropic(&thinking, &mut state).unwrap(),
            vec![Event::ThinkingDelta("reason".into())]
        );
        let signature = SseEvent { event: None, data: r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed"}}"#.into() };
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
        let mut ids = BTreeMap::new();
        let start=SseEvent{event:None,data:r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"item1","call_id":"c1","name":"edit"}}"#.into()};
        assert_eq!(
            decode_responses(&start, &mut ids).unwrap(),
            vec![Event::ToolCallStart {
                id: "c1".into(),
                name: "edit".into()
            }]
        );
        let ev=SseEvent{event:None,data:r#"{"type":"response.function_call_arguments.delta","item_id":"item1","delta":"{}"}"#.into()};
        assert_eq!(
            decode_responses(&ev, &mut ids).unwrap(),
            vec![Event::ToolArgsDelta {
                id: "c1".into(),
                delta: "{}".into()
            }]
        );
        let ev=SseEvent{event:None,data:r#"{"type":"response.output_item.done","item":{"type":"reasoning","encrypted_content":"secret"}}"#.into()};
        assert!(
            matches!(&decode_responses(&ev,&mut ids).unwrap()[0],Event::ThinkingBlock(b) if b.value["encrypted_content"]=="secret")
        );
    }
    #[test]
    fn compatible_fixture_decodes_string_args_usage_and_reasoning() {
        let ev=SseEvent{event:None,data:r#"{"choices":[{"delta":{"reasoning_content":"hmm","tool_calls":[{"id":"c","function":{"name":"edit","arguments":"{\"x\":1}"}}]},"finish_reason":null}],"usage":{"prompt_tokens":5,"completion_tokens":2,"completion_tokens_details":{"reasoning_tokens":1}}}"#.into()};
        let out = decode_compatible(&ev, &mut BTreeMap::new()).unwrap();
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
}
