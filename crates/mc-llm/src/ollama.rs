//! Ollama native chat client (`POST /api/chat`, NDJSON).
//!
//! `endpoint` is the full request URL. This client does not choose a path by inspecting it.

use async_stream::try_stream;
use futures_util::{StreamExt, stream::BoxStream};
use reqwest::{Client, Response, header};
use serde_json::{Value, json};

use super::{Caps, ContentBlock, Event, LlmError, Message, ModelId, Provider, Request, StopReason, Tool, Usage};

/// Streaming client for the Ollama chat API.
#[derive(Clone)]
pub struct OllamaProvider {
    client: Client,
    endpoint: String,
    api_key: Option<String>,
    caps: Caps,
}

impl OllamaProvider {
    /// `endpoint` is used exactly as given. `api_key` is sent as a bearer token when present.
    pub fn new(endpoint: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            client: Client::new(),
            endpoint: endpoint.into(),
            api_key,
            caps: Caps::default(),
        }
    }

    /// JSON body for `req`. Public so tests can lock the wire shape without a socket.
    pub fn request_json(req: &Request) -> Value {
        ollama_request(req)
    }

    async fn send(&self, req: &Request) -> Result<Response, LlmError> {
        let mut builder = self
            .client
            .post(&self.endpoint)
            .header(header::CONTENT_TYPE, "application/json")
            .json(&ollama_request(req));
        if let Some(key) = &self.api_key {
            builder = builder.bearer_auth(key);
        }
        let response = builder.send().await?;
        let status = response.status();
        if status.is_success() {
            Ok(response)
        } else {
            let body = response.text().await.unwrap_or_default();
            Err(LlmError::Status { status, body })
        }
    }
}

impl Provider for OllamaProvider {
    fn caps(&self, _: &ModelId) -> &Caps {
        &self.caps
    }

    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        let this = self.clone();
        Box::pin(try_stream! {
            let response = this.send(&req).await?;
            let mut bytes = response.bytes_stream();
            let mut pending = Vec::new();
            while let Some(chunk) = bytes.next().await {
                pending.extend_from_slice(&chunk?);
                while let Some(pos) = pending.iter().position(|byte| *byte == b'\n') {
                    let mut line: Vec<u8> = pending.drain(..=pos).collect();
                    line.pop();
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    if line.is_empty() {
                        continue;
                    }
                    let text = std::str::from_utf8(&line).map_err(|err| LlmError::Decode(err.to_string()))?;
                    for event in decode_ollama_line(text)? {
                        yield event;
                    }
                }
            }
            if !pending.is_empty() {
                let text = std::str::from_utf8(&pending).map_err(|err| LlmError::Decode(err.to_string()))?;
                if !text.trim().is_empty() {
                    for event in decode_ollama_line(text.trim())? {
                        yield event;
                    }
                }
            }
        })
    }
}

fn text_of(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn tool_calls_of(blocks: &[ContentBlock]) -> Vec<Value> {
    blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::ToolUse { id, name, input } => Some(json!({
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": input }
            })),
            _ => None,
        })
        .collect()
}

fn ollama_tool(tool: &Tool) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": tool.name,
            "description": tool.description,
            "parameters": tool.schema
        }
    })
}

fn ollama_request(req: &Request) -> Value {
    let mut messages = Vec::new();
    let system = text_of(&req.system);
    if !system.is_empty() {
        messages.push(json!({"role": "system", "content": system}));
    }
    for message in &req.messages {
        match message {
            Message::User { content } => messages.push(json!({"role": "user", "content": text_of(content)})),
            Message::Assistant { content } => {
                let mut encoded = json!({"role": "assistant", "content": text_of(content)});
                let calls = tool_calls_of(content);
                if !calls.is_empty() {
                    encoded["tool_calls"] = json!(calls);
                }
                messages.push(encoded);
            }
            Message::System { content } => messages.push(json!({"role": "system", "content": content})),
            Message::ToolResult {
                tool_call_id, content, ..
            } => {
                messages.push(json!({"role": "tool", "tool_name": tool_call_id, "content": content}));
            }
            Message::ToolResults { results, content } => {
                for result in results {
                    messages.push(json!({
                        "role": "tool",
                        "tool_name": result.tool_call_id,
                        "content": result.content
                    }));
                }
                let extra = text_of(content);
                if !extra.is_empty() {
                    messages.push(json!({"role": "user", "content": extra}));
                }
            }
        }
    }
    let mut out = json!({
        "model": req.model,
        "messages": messages,
        "stream": true
    });
    if req.max_tokens > 0 {
        out["options"] = json!({"num_predict": req.max_tokens});
    }
    let tools: Vec<_> = req.tools.iter().map(ollama_tool).collect();
    if !tools.is_empty() {
        out["tools"] = json!(tools);
    }
    out
}

/// Decode one Ollama NDJSON object into runtime events.
pub(crate) fn decode_ollama_line(line: &str) -> Result<Vec<Event>, LlmError> {
    let value: Value = serde_json::from_str(line).map_err(|err| LlmError::Decode(err.to_string()))?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        let detail = truncate(error, 512);
        return Err(LlmError::Decode(detail));
    }
    let mut out = Vec::new();
    let message = &value["message"];
    if let Some(text) = message["content"].as_str().filter(|text| !text.is_empty()) {
        out.push(Event::TextDelta(text.to_owned()));
    }
    let mut saw_tools = false;
    if let Some(calls) = message["tool_calls"].as_array() {
        saw_tools = !calls.is_empty();
        out.extend(tool_events(calls)?);
    }
    if value["done"].as_bool() == Some(true) {
        if let Some(usage) = usage_from(&value) {
            out.push(Event::Usage(usage));
        }
        out.push(Event::Stop(ollama_stop(value["done_reason"].as_str(), saw_tools)));
    }
    Ok(out)
}

fn tool_events(calls: &[Value]) -> Result<Vec<Event>, LlmError> {
    let mut out = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        let function = &call["function"];
        let name = function["name"].as_str().unwrap_or("").to_owned();
        let id = call["id"]
            .as_str()
            .map(str::to_owned)
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| format!("ollama-{index}"));
        out.push(Event::ToolCallStart { id: id.clone(), name });
        let (arguments, recovered) = match &function["arguments"] {
            Value::Null => (json!({}), false),
            Value::String(raw) => parse_arguments(raw)?,
            other => (other.clone(), false),
        };
        out.push(Event::ToolCallEnd {
            id,
            arguments,
            recovered,
        });
    }
    Ok(out)
}

fn parse_arguments(raw: &str) -> Result<(Value, bool), LlmError> {
    match serde_json::from_str::<Value>(raw) {
        Ok(value @ (Value::Object(_) | Value::Array(_))) => Ok((value, false)),
        Ok(value) => Ok((value, true)),
        Err(err) => Err(LlmError::Decode(format!("invalid tool arguments JSON: {err}"))),
    }
}

fn usage_from(value: &Value) -> Option<Usage> {
    let input = value.get("prompt_eval_count").and_then(Value::as_u64);
    let output = value.get("eval_count").and_then(Value::as_u64);
    if input.is_none() && output.is_none() {
        return None;
    }
    Some(Usage {
        input: u32::try_from(input.unwrap_or(0)).unwrap_or(u32::MAX),
        output: u32::try_from(output.unwrap_or(0)).unwrap_or(u32::MAX),
        cache_write: 0,
        cache_read: 0,
        reasoning: 0,
    })
}

fn ollama_stop(reason: Option<&str>, saw_tools: bool) -> StopReason {
    match reason {
        Some("length") => StopReason::MaxTokens,
        Some("stop") | None => {
            if saw_tools {
                StopReason::ToolUse
            } else {
                StopReason::EndTurn
            }
        }
        Some(other) => StopReason::Other(other.to_owned()),
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContentBlock, Event, LlmError, Message, Request, StopReason, Tool, Usage};
    use futures_util::StreamExt;
    use reqwest::StatusCode;

    fn sample_request() -> Request {
        Request {
            model: "llama".into(),
            system: vec![ContentBlock::Text("sys".into())],
            tools: vec![Tool {
                name: "ping".into(),
                description: "desc".into(),
                schema: json!({"type": "object"}),
                strict: false,
                eager_input_streaming: false,
                grammar: None,
            }],
            messages: vec![
                Message::User {
                    content: vec![ContentBlock::Text("hi".into())],
                },
                Message::Assistant {
                    content: vec![ContentBlock::ToolUse {
                        id: "call-1".into(),
                        name: "ping".into(),
                        input: json!({"message": "hi"}),
                    }],
                },
                Message::ToolResult {
                    tool_call_id: "call-1".into(),
                    content: "pong".into(),
                    is_error: false,
                },
            ],
            cache_breakpoints: Vec::new(),
            effort: Some("high".into()),
            max_tokens: 16,
            prompt_cache_key: None,
            previous_response_id: None,
        }
    }

    #[test]
    fn request_uses_native_chat_shape() {
        let body = OllamaProvider::request_json(&sample_request());
        assert_eq!(body["model"], "llama");
        assert_eq!(body["stream"], true);
        assert_eq!(body["options"]["num_predict"], 16);
        assert!(body.get("effort").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "hi");
        assert_eq!(body["messages"][2]["tool_calls"][0]["function"]["name"], "ping");
        assert_eq!(body["messages"][3]["role"], "tool");
        assert_eq!(body["messages"][3]["content"], "pong");
        assert_eq!(body["tools"][0]["function"]["name"], "ping");
    }

    #[test]
    fn decode_text_usage_and_stop() {
        let first = decode_ollama_line(r#"{"message":{"role":"assistant","content":"He"},"done":false}"#).unwrap();
        assert_eq!(first, vec![Event::TextDelta("He".into())]);
        let last = decode_ollama_line(
            r#"{"message":{"role":"assistant","content":"llo"},"done":true,"done_reason":"stop","prompt_eval_count":3,"eval_count":2}"#,
        )
        .unwrap();
        assert_eq!(
            last,
            vec![
                Event::TextDelta("llo".into()),
                Event::Usage(Usage {
                    input: 3,
                    cache_write: 0,
                    cache_read: 0,
                    output: 2,
                    reasoning: 0,
                }),
                Event::Stop(StopReason::EndTurn),
            ]
        );
    }

    #[test]
    fn decode_omits_usage_when_counts_are_absent() {
        let events = decode_ollama_line(r#"{"message":{"role":"assistant","content":""},"done":true}"#).unwrap();
        assert_eq!(events, vec![Event::Stop(StopReason::EndTurn)]);
    }

    #[test]
    fn decode_tool_call_and_invalid_line() {
        let events = decode_ollama_line(
            r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"ping","arguments":{"message":"hi"}}}]},"done":true,"done_reason":"stop"}"#,
        )
        .unwrap();
        assert!(matches!(events[0], Event::ToolCallStart { ref name, .. } if name == "ping"));
        assert!(matches!(
            &events[1],
            Event::ToolCallEnd { arguments, recovered: false, .. } if arguments["message"] == "hi"
        ));
        assert_eq!(events[2], Event::Stop(StopReason::ToolUse));
        assert!(decode_ollama_line("{").is_err());
        assert!(decode_ollama_line(r#"{"error":"model 'llama' not found"}"#).is_err());
    }

    #[test]
    fn length_stop_is_max_tokens() {
        let events = decode_ollama_line(r#"{"message":{"content":""},"done":true,"done_reason":"length"}"#).unwrap();
        assert_eq!(events, vec![Event::Stop(StopReason::MaxTokens)]);
    }

    async fn serve_once(status: u16, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0_u8; 2048];
            let _ = socket.read(&mut buf).await;
            let payload = format!(
                "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(payload.as_bytes()).await;
        });
        format!("http://{addr}/api/chat")
    }

    #[tokio::test]
    async fn stream_reads_ndjson_from_local_server() {
        let endpoint = serve_once(
            200,
            "{\"message\":{\"content\":\"He\"},\"done\":false}\n{\"message\":{\"content\":\"llo\"},\"done\":true,\"done_reason\":\"stop\",\"eval_count\":1}\n",
        )
        .await;
        let provider = OllamaProvider::new(endpoint, None);
        let mut stream = provider.stream(sample_request());
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.unwrap());
        }
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::TextDelta(text) if text == "He"))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::TextDelta(text) if text == "llo"))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Stop(StopReason::EndTurn)))
        );
    }

    #[tokio::test]
    async fn http_error_is_status_not_a_decoded_event() {
        let endpoint = serve_once(404, "{\"error\":\"model 'llama' not found\"}").await;
        let provider = OllamaProvider::new(endpoint, None);
        let mut stream = provider.stream(sample_request());
        let err = stream.next().await.unwrap().unwrap_err();
        match err {
            LlmError::Status { status, body } => {
                assert_eq!(status, StatusCode::NOT_FOUND);
                assert!(body.contains("not found"));
            }
            other => panic!("expected status, got {other}"),
        }
    }
}
