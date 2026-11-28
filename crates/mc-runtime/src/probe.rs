//! User-triggered provider connection probe (PLAN.md §22.1.2).
//!
//! Nothing in catalog loading calls this. The caller supplies an explicit [`ProtocolAdapter`]
//! and, when a key is required, a [`ProbeKey`] such as the settings resolver's `SecretString`.
//! The key is copied only into the outgoing header and is stripped from every stored diagnostic.

use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::{Value, json};
use thiserror::Error;

use crate::catalog::{EndpointForm, ProbeKey, ProtocolAdapter, request_url};
use crate::settings::{RuntimeSettings, RuntimeSettingsError};

const MAX_BODY: usize = 8 * 1024;

/// What to ask the provider. Construct it with [`ProbeTarget::new`] and adjust the form or timeout.
#[derive(Clone, Debug)]
pub struct ProbeTarget {
    pub adapter: ProtocolAdapter,
    pub base_url: String,
    pub model: String,
    pub endpoint_form: EndpointForm,
    pub timeout: Duration,
}

impl ProbeTarget {
    /// Custom adapters default to [`EndpointForm::Exact`]. Every other adapter defaults to an API root.
    pub fn new(adapter: ProtocolAdapter, base_url: impl Into<String>, model: impl Into<String>) -> Self {
        let endpoint_form = match adapter {
            ProtocolAdapter::CustomCompatible => EndpointForm::Exact,
            _ => EndpointForm::ApiRoot,
        };
        Self {
            adapter,
            base_url: base_url.into(),
            model: model.into(),
            endpoint_form,
            timeout: Duration::from_secs(10),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_endpoint_form(mut self, endpoint_form: EndpointForm) -> Self {
        self.endpoint_form = endpoint_form;
        self
    }
}

/// Result of one probe, including how long it took to succeed or fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeReport {
    pub adapter: ProtocolAdapter,
    pub url: String,
    pub model: String,
    pub latency: Duration,
    pub outcome: ProbeOutcome,
}

impl ProbeReport {
    pub fn is_ready(&self) -> bool {
        matches!(self.outcome, ProbeOutcome::Ready { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    Ready { http_status: u16 },
    Failed(ProbeFailure),
}

/// Typed connection failure. Variants stay separate so the desktop can show them differently.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ProbeFailure {
    #[error("dns lookup failed: {detail}")]
    Dns { detail: String },
    #[error("connection failed: {detail}")]
    Connect { detail: String },
    #[error("tls handshake failed: {detail}")]
    Tls { detail: String },
    #[error("request timed out: {detail}")]
    Timeout { detail: String },
    #[error("http status {status}: {detail}")]
    HttpStatus { status: u16, detail: String },
    #[error("authentication failed (HTTP {status})")]
    Authentication { status: u16 },
    #[error("endpoint does not speak the selected protocol: {detail}")]
    WrongProtocol { status: Option<u16>, detail: String },
    #[error("model `{model}` was not found: {detail}")]
    ModelNotFound { model: String, detail: String },
    #[error("invalid probe target: {detail}")]
    InvalidTarget { detail: String },
    #[error("transport error: {detail}")]
    Transport { detail: String },
}

/// Probe the provider saved in `settings`.
///
/// The API key comes from [`RuntimeSettings::provider_api_key`] and the URL from
/// [`RuntimeSettings::provider_endpoint`]. `target.base_url` is replaced by that endpoint.
/// A missing `base_url` is an invalid target and does not open a socket. Credential and
/// unknown-provider errors are returned and do not open a socket either.
pub async fn probe_saved_provider(
    settings: &RuntimeSettings,
    provider_id: &str,
    mut target: ProbeTarget,
) -> Result<ProbeReport, RuntimeSettingsError> {
    let key = settings.provider_api_key(provider_id)?;
    let Some(endpoint) = settings.provider_endpoint(provider_id) else {
        return Ok(ProbeReport {
            adapter: target.adapter,
            url: String::new(),
            model: target.model,
            latency: Duration::ZERO,
            outcome: ProbeOutcome::Failed(ProbeFailure::InvalidTarget {
                detail: "provider has no base_url".into(),
            }),
        });
    };
    target.base_url = endpoint;
    let key_ref: Option<&dyn ProbeKey> = key.as_ref().map(|value| value as _);
    Ok(probe_connection(&target, key_ref).await)
}

/// Send one minimal request and classify the outcome.
///
/// `api_key` is optional. Pass `Some(secret as &dyn ProbeKey)` where `secret` is a
/// [`mc_settings::SecretString`] from [`RuntimeSettings::provider_api_key`]. A missing key is not
/// reported as HTTP 401; the server status is. Loopback URLs do not use an HTTP proxy.
pub async fn probe_connection(target: &ProbeTarget, api_key: Option<&dyn ProbeKey>) -> ProbeReport {
    let started = Instant::now();
    let secret = api_key.map(ProbeKey::expose_key).filter(|key| !key.is_empty());
    let (url, outcome) = run_probe(target, secret).await;
    ProbeReport {
        adapter: target.adapter,
        url,
        model: target.model.clone(),
        latency: started.elapsed(),
        outcome,
    }
}

async fn run_probe(target: &ProbeTarget, secret: Option<&str>) -> (String, ProbeOutcome) {
    if target.timeout.is_zero() {
        return (
            String::new(),
            ProbeOutcome::Failed(ProbeFailure::InvalidTarget {
                detail: "timeout must be positive".into(),
            }),
        );
    }
    if let Err(detail) = validate_model(&target.model) {
        return (
            String::new(),
            ProbeOutcome::Failed(ProbeFailure::InvalidTarget { detail }),
        );
    }
    let url = match request_url(target.adapter, &target.base_url, target.endpoint_form) {
        Ok(url) => url,
        Err(_) => {
            return (
                String::new(),
                ProbeOutcome::Failed(ProbeFailure::InvalidTarget {
                    detail: "endpoint must be an http(s) URL with no userinfo or whitespace".into(),
                }),
            );
        }
    };
    let client = match http_client(target.timeout, &url) {
        Ok(client) => client,
        Err(detail) => {
            return (
                url,
                ProbeOutcome::Failed(ProbeFailure::Transport {
                    detail: scrub(&detail, secret),
                }),
            );
        }
    };
    let headers = match headers(target.adapter, secret) {
        Ok(headers) => headers,
        Err(failure) => return (url, ProbeOutcome::Failed(failure)),
    };
    let request = client
        .post(&url)
        .headers(headers)
        .json(&probe_body(target.adapter, &target.model));
    let response = match request.send().await {
        Ok(response) => response,
        Err(err) => {
            let chain = scrub(&error_chain(&err), secret);
            return (
                url,
                ProbeOutcome::Failed(classify_transport(err.is_timeout(), err.is_connect(), &chain)),
            );
        }
    };
    let status = response.status().as_u16();
    let body = match read_limited(response).await {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(err) => {
            let chain = scrub(&error_chain(&err), secret);
            return (
                url,
                ProbeOutcome::Failed(classify_transport(err.is_timeout(), err.is_connect(), &chain)),
            );
        }
    };
    let body = scrub(&body, secret);
    (url, classify_http(target.adapter, &target.model, status, &body))
}

fn validate_model(model: &str) -> Result<(), String> {
    if model.is_empty() || model.trim() != model {
        return Err("model id must be non-empty and must not have surrounding whitespace".into());
    }
    if model.chars().any(char::is_control) {
        return Err("model id must not contain control characters".into());
    }
    Ok(())
}

fn http_client(timeout: Duration, url: &str) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .connect_timeout(timeout);
    if is_loopback(url) {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|err| err.to_string())
}

fn is_loopback(url: &str) -> bool {
    let host = host_of(url);
    host == "localhost" || host == "127.0.0.1" || host == "::1"
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let hostport = rest.split('/').next().unwrap_or("");
    if let Some(host) = hostport.strip_prefix('[') {
        host.split(']').next().unwrap_or(host)
    } else {
        hostport.split(':').next().unwrap_or(hostport)
    }
}

fn headers(adapter: ProtocolAdapter, secret: Option<&str>) -> Result<HeaderMap, ProbeFailure> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if adapter == ProtocolAdapter::AnthropicMessages {
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        if let Some(secret) = secret {
            let value = header_value(secret)?;
            headers.insert("x-api-key", value);
        }
    } else if let Some(secret) = secret {
        let value = header_value(&format!("Bearer {secret}"))?;
        headers.insert(AUTHORIZATION, value);
    }
    Ok(headers)
}

fn header_value(value: &str) -> Result<HeaderValue, ProbeFailure> {
    HeaderValue::from_str(value).map_err(|_| ProbeFailure::InvalidTarget {
        detail: "api key contains characters that cannot be sent as a header".into(),
    })
}

fn probe_body(adapter: ProtocolAdapter, model: &str) -> Value {
    match adapter {
        ProtocolAdapter::AnthropicMessages => json!({
            "model": model,
            "max_tokens": 1,
            "messages": [{"role": "user", "content": "ping"}]
        }),
        ProtocolAdapter::OpenAiResponses => json!({
            "model": model,
            "input": "ping",
            "max_output_tokens": 16
        }),
        ProtocolAdapter::OpenAiChatCompletions | ProtocolAdapter::CustomCompatible => json!({
            "model": model,
            "messages": [{"role": "user", "content": "ping"}],
            "max_tokens": 1
        }),
        ProtocolAdapter::Ollama => json!({
            "model": model,
            "messages": [{"role": "user", "content": "ping"}],
            "stream": false
        }),
    }
}

async fn read_limited(mut response: reqwest::Response) -> Result<Vec<u8>, reqwest::Error> {
    let mut buf = Vec::new();
    while buf.len() < MAX_BODY {
        match response.chunk().await? {
            Some(chunk) => {
                let room = MAX_BODY - buf.len();
                if chunk.len() > room {
                    buf.extend_from_slice(&chunk[..room]);
                    break;
                }
                buf.extend_from_slice(&chunk);
            }
            None => break,
        }
    }
    Ok(buf)
}

fn error_chain(err: &reqwest::Error) -> String {
    let mut parts = vec![err.to_string()];
    let mut source = std::error::Error::source(err);
    let mut guard = 0;
    while let Some(inner) = source {
        if guard == 8 {
            break;
        }
        guard += 1;
        parts.push(inner.to_string());
        source = inner.source();
    }
    parts.join(" | ")
}

pub(crate) fn classify_transport(is_timeout: bool, is_connect: bool, chain: &str) -> ProbeFailure {
    let lower = chain.to_ascii_lowercase();
    let detail = excerpt(chain);
    if is_timeout || lower.contains("timed out") || lower.contains("timeout") {
        return ProbeFailure::Timeout { detail };
    }
    if is_tls(&lower) {
        return ProbeFailure::Tls { detail };
    }
    if is_dns(&lower) {
        return ProbeFailure::Dns { detail };
    }
    if is_connect || lower.contains("connection refused") || lower.contains("actively refused") {
        return ProbeFailure::Connect { detail };
    }
    ProbeFailure::Transport { detail }
}

fn is_tls(lower: &str) -> bool {
    // `InvalidContentType` is what rustls reports when the peer speaks plaintext HTTP.
    // reqwest still labels that `is_connect`, so the needle has to win before that flag.
    [
        "tls",
        "certificate",
        "rustls",
        "handshake",
        "unknownissuer",
        "invalidcontenttype",
        "corrupt message",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn is_dns(lower: &str) -> bool {
    [
        "dns error",
        "failed to lookup",
        "name or service not known",
        "no such host",
        "nodename nor servname",
        "name resolution",
        "getaddrinfo",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub(crate) fn classify_http(adapter: ProtocolAdapter, model: &str, status: u16, body: &str) -> ProbeOutcome {
    if status == 401 || status == 403 {
        return ProbeOutcome::Failed(ProbeFailure::Authentication { status });
    }
    let parsed = parse_json_document(body);
    let success = (200..300).contains(&status);
    if success {
        if parsed.as_ref().is_some_and(|value| matches_success(adapter, value)) || sse_matches(adapter, body) {
            return ProbeOutcome::Ready { http_status: status };
        }
        if !looks_like_html(body) && is_model_not_found(model, body, parsed.as_ref()) {
            return model_not_found(model, body);
        }
        return ProbeOutcome::Failed(ProbeFailure::WrongProtocol {
            status: Some(status),
            detail: excerpt(body),
        });
    }
    if !looks_like_html(body) && is_model_not_found(model, body, parsed.as_ref()) {
        return model_not_found(model, body);
    }
    if looks_like_html(body) || status == 404 || status == 405 {
        return ProbeOutcome::Failed(ProbeFailure::WrongProtocol {
            status: Some(status),
            detail: excerpt(body),
        });
    }
    ProbeOutcome::Failed(ProbeFailure::HttpStatus {
        status,
        detail: excerpt(body),
    })
}

fn model_not_found(model: &str, body: &str) -> ProbeOutcome {
    ProbeOutcome::Failed(ProbeFailure::ModelNotFound {
        model: model.to_owned(),
        detail: excerpt(body),
    })
}

fn parse_json_document(body: &str) -> Option<Value> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Some(value);
    }
    for line in trimmed.lines() {
        let line = line.trim().trim_start_matches("data:").trim();
        if line.is_empty() || line == "[DONE]" {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            return Some(value);
        }
    }
    None
}

fn matches_success(adapter: ProtocolAdapter, value: &Value) -> bool {
    match adapter {
        ProtocolAdapter::AnthropicMessages => {
            matches!(
                value.get("type").and_then(Value::as_str),
                Some("message" | "message_start" | "content_block_start" | "content_block_delta")
            ) || value.pointer("/message/type").and_then(Value::as_str) == Some("message")
        }
        ProtocolAdapter::OpenAiResponses => {
            value.get("object").and_then(Value::as_str) == Some("response")
                || value.get("output").and_then(Value::as_array).is_some()
                || value
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.starts_with("response."))
        }
        ProtocolAdapter::OpenAiChatCompletions | ProtocolAdapter::CustomCompatible => {
            value.get("choices").and_then(Value::as_array).is_some()
                || value
                    .get("object")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.starts_with("chat.completion"))
        }
        ProtocolAdapter::Ollama => {
            value.get("message").and_then(Value::as_object).is_some()
                || (value.get("done").and_then(Value::as_bool).is_some()
                    && value.get("model").and_then(Value::as_str).is_some())
        }
    }
}

fn sse_matches(adapter: ProtocolAdapter, body: &str) -> bool {
    if !body.contains("data:") {
        return false;
    }
    match adapter {
        ProtocolAdapter::AnthropicMessages => body.contains("content_block_delta") || body.contains("message_start"),
        ProtocolAdapter::OpenAiResponses => {
            body.contains("response.output_text.delta") || body.contains("response.completed")
        }
        ProtocolAdapter::OpenAiChatCompletions | ProtocolAdapter::CustomCompatible => {
            body.contains("chat.completion.chunk") || body.contains("chat.completion")
        }
        ProtocolAdapter::Ollama => false,
    }
}

fn is_model_not_found(model: &str, body: &str, parsed: Option<&Value>) -> bool {
    if let Some(value) = parsed {
        if value.pointer("/error/code").and_then(Value::as_str) == Some("model_not_found") {
            return true;
        }
        let message = error_text(value);
        let type_name = value.pointer("/error/type").and_then(Value::as_str).unwrap_or("");
        if type_name == "not_found_error" && mentions_model(&message, model) && mentions_missing(&message) {
            return true;
        }
        if mentions_missing_model(&message, model) {
            return true;
        }
    }
    mentions_missing_model(body, model)
}

fn error_text(value: &Value) -> String {
    value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("error").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned()
}

fn mentions_missing_model(text: &str, model: &str) -> bool {
    mentions_model(text, model) && mentions_missing(text)
}

fn mentions_model(text: &str, model: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("model") || (!model.is_empty() && lower.contains(&model.to_ascii_lowercase()))
}

fn mentions_missing(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("not found")
        || lower.contains("does not exist")
        || lower.contains("no such model")
        || lower.contains("unknown model")
}

fn looks_like_html(body: &str) -> bool {
    let head: String = body
        .trim_start()
        .chars()
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    head.starts_with("<!doctype html") || head.starts_with("<html") || head.starts_with("<head")
}

fn scrub(text: &str, secret: Option<&str>) -> String {
    match secret {
        Some(secret) if secret.len() >= 4 && text.contains(secret) => text.replace(secret, "[redacted]"),
        _ => text.to_owned(),
    }
}

fn excerpt(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "(empty body)".into()
    } else {
        truncate(&collapsed, 240)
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
    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_classes_stay_distinct() {
        assert!(matches!(
            classify_transport(
                false,
                true,
                "dns error: failed to lookup address information: No such host is known"
            ),
            ProbeFailure::Dns { .. }
        ));
        assert!(matches!(
            classify_transport(false, true, "nodename nor servname provided, or not known"),
            ProbeFailure::Dns { .. }
        ));
        assert!(matches!(
            classify_transport(false, true, "Connection refused (os error 111)"),
            ProbeFailure::Connect { .. }
        ));
        assert!(matches!(
            classify_transport(
                false,
                true,
                "No connection could be made because the target machine actively refused it"
            ),
            ProbeFailure::Connect { .. }
        ));
        assert!(matches!(
            classify_transport(false, true, "tls handshake eof"),
            ProbeFailure::Tls { .. }
        ));
        assert!(matches!(
            classify_transport(false, true, "invalid peer certificate: UnknownIssuer"),
            ProbeFailure::Tls { .. }
        ));
        assert!(matches!(
            classify_transport(
                false,
                true,
                "client error (Connect) | received corrupt message of type InvalidContentType"
            ),
            ProbeFailure::Tls { .. }
        ));
        assert!(matches!(
            classify_transport(true, true, "operation timed out during tls handshake"),
            ProbeFailure::Timeout { .. }
        ));
    }

    #[test]
    fn http_classes_cover_auth_protocol_model_and_status() {
        let chat = r#"{"id":"c","object":"chat.completion","choices":[{"message":{"content":"ok"}}]}"#;
        assert!(matches!(
            classify_http(ProtocolAdapter::OpenAiChatCompletions, "m", 200, chat),
            ProbeOutcome::Ready { http_status: 200 }
        ));
        assert!(matches!(
            classify_http(ProtocolAdapter::AnthropicMessages, "m", 200, chat),
            ProbeOutcome::Failed(ProbeFailure::WrongProtocol { status: Some(200), .. })
        ));
        assert!(matches!(
            classify_http(
                ProtocolAdapter::AnthropicMessages,
                "m",
                401,
                r#"{"error":"bad key secret-value"}"#
            ),
            ProbeOutcome::Failed(ProbeFailure::Authentication { status: 401 })
        ));
        assert!(matches!(
            classify_http(ProtocolAdapter::OpenAiResponses, "m", 403, "forbidden"),
            ProbeOutcome::Failed(ProbeFailure::Authentication { status: 403 })
        ));
        assert!(matches!(
            classify_http(
                ProtocolAdapter::OpenAiChatCompletions,
                "missing-model",
                404,
                r#"{"error":{"code":"model_not_found","message":"The model does not exist"}}"#
            ),
            ProbeOutcome::Failed(ProbeFailure::ModelNotFound { .. })
        ));
        assert!(matches!(
            classify_http(
                ProtocolAdapter::Ollama,
                "llama",
                404,
                r#"{"error":"model 'llama' not found"}"#
            ),
            ProbeOutcome::Failed(ProbeFailure::ModelNotFound { .. })
        ));
        assert!(matches!(
            classify_http(
                ProtocolAdapter::AnthropicMessages,
                "m",
                404,
                "<html><body>not found</body></html>"
            ),
            ProbeOutcome::Failed(ProbeFailure::WrongProtocol { status: Some(404), .. })
        ));
        assert!(matches!(
            classify_http(ProtocolAdapter::OpenAiChatCompletions, "m", 500, r#"{"error":"boom"}"#),
            ProbeOutcome::Failed(ProbeFailure::HttpStatus { status: 500, .. })
        ));
        assert!(matches!(
            classify_http(
                ProtocolAdapter::OpenAiChatCompletions,
                "m",
                429,
                r#"{"error":"slow down"}"#
            ),
            ProbeOutcome::Failed(ProbeFailure::HttpStatus { status: 429, .. })
        ));
        let sse = "data: {\"type\":\"message_start\",\"message\":{\"type\":\"message\"}}\n\n";
        assert!(matches!(
            classify_http(ProtocolAdapter::AnthropicMessages, "m", 200, sse),
            ProbeOutcome::Ready { .. }
        ));
        assert!(matches!(
            classify_http(ProtocolAdapter::OpenAiChatCompletions, "m", 200, sse),
            ProbeOutcome::Failed(ProbeFailure::WrongProtocol { .. })
        ));
    }

    #[test]
    fn scrub_removes_the_key_from_diagnostics() {
        let scrubbed = scrub("token super-secret-key leaked", Some("super-secret-key"));
        assert!(!scrubbed.contains("super-secret-key"));
        assert!(scrubbed.contains("[redacted]"));
    }

    struct Key(&'static str);

    impl ProbeKey for Key {
        fn expose_key(&self) -> &str {
            self.0
        }
    }

    #[tokio::test]
    async fn invalid_targets_do_not_open_a_socket() {
        let empty = probe_connection(
            &ProbeTarget::new(ProtocolAdapter::Ollama, "http://127.0.0.1:1", " "),
            None,
        )
        .await;
        assert!(empty.url.is_empty());
        assert!(matches!(
            empty.outcome,
            ProbeOutcome::Failed(ProbeFailure::InvalidTarget { .. })
        ));

        let timeout = probe_connection(
            &ProbeTarget::new(ProtocolAdapter::Ollama, "http://127.0.0.1:1", "llama").with_timeout(Duration::ZERO),
            None,
        )
        .await;
        assert!(matches!(
            timeout.outcome,
            ProbeOutcome::Failed(ProbeFailure::InvalidTarget { .. })
        ));

        let key = Key("bad\nkey-value");
        let header = probe_connection(
            &ProbeTarget::new(ProtocolAdapter::AnthropicMessages, "http://127.0.0.1:1", "claude"),
            Some(&key as &dyn ProbeKey),
        )
        .await;
        assert!(matches!(
            header.outcome,
            ProbeOutcome::Failed(ProbeFailure::InvalidTarget { .. })
        ));
        let rendered = format!("{header:?}");
        assert!(!rendered.contains("bad"));
        assert!(!rendered.contains("key-value"));
    }
}
