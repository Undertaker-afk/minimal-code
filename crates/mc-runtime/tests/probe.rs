//! Local mock HTTP coverage for the connection probe and optional catalog fetch.
//! No request leaves 127.0.0.1.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use mc_runtime::{
    Catalog, EndpointForm, FetchPolicy, ProbeFailure, ProbeOutcome, ProbeTarget, ProtocolAdapter, ReqwestFetcher,
    RuntimeSettings, RuntimeSettingsError, probe_connection, probe_saved_provider,
};
use mc_settings::{CredentialRef, CredentialStore, Paths, ProviderDefinition, ProviderKind, SecretString, Settings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

struct Captured {
    head: String,
    body: String,
}

struct Reply {
    status: u16,
    body: String,
    delay: Duration,
}

struct Mock {
    origin: String,
    requests: Arc<Mutex<Vec<Captured>>>,
    shutdown: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

impl Mock {
    async fn start(reply: impl Fn(&Captured) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (shutdown, mut stop) = oneshot::channel::<()>();
        let seen = Arc::clone(&requests);
        let reply = Arc::new(reply);
        let join = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = &mut stop => break,
                    accepted = listener.accept() => accepted,
                };
                let Ok((mut socket, _)) = accepted else { break };
                let reply = Arc::clone(&reply);
                let seen = Arc::clone(&seen);
                tokio::spawn(async move {
                    let Some(captured) = read_request(&mut socket).await else {
                        return;
                    };
                    let response = reply(&captured);
                    seen.lock().expect("requests").push(captured);
                    if !response.delay.is_zero() {
                        tokio::time::sleep(response.delay).await;
                    }
                    let _ = write_response(&mut socket, response.status, &response.body).await;
                });
            }
        });
        Self {
            origin: format!("http://127.0.0.1:{port}"),
            requests,
            shutdown: Some(shutdown),
            join,
        }
    }

    fn requests(&self) -> Vec<Captured> {
        self.requests.lock().expect("requests").drain(..).collect()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        self.join.abort();
    }
}

async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<Captured> {
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 1024];
    loop {
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(end) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).into_owned();
            let mut body = buf[end + 4..].to_vec();
            let len = content_length(&head);
            while body.len() < len {
                let n = socket.read(&mut tmp).await.ok()?;
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&tmp[..n]);
            }
            body.truncate(len);
            return Some(Captured {
                head,
                body: String::from_utf8_lossy(&body).into_owned(),
            });
        }
        if buf.len() > 16 * 1024 {
            return None;
        }
    }
}

async fn write_response(socket: &mut tokio::net::TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let payload = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(payload.as_bytes()).await
}

fn content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0)
}

fn path_of(head: &str) -> String {
    head.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_owned()
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

async fn banner_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
            // Stay open so the client reads the plaintext banner as a TLS record
            // instead of seeing the socket reset before the handshake error.
            let mut buf = [0_u8; 256];
            let _ = tokio::time::timeout(Duration::from_secs(3), socket.read(&mut buf)).await;
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn json_reply(status: u16, body: &str) -> Reply {
    Reply {
        status,
        body: body.to_owned(),
        delay: Duration::ZERO,
    }
}

fn runtime(dir: &std::path::Path, key: Option<(&'static str, &'static str)>) -> RuntimeSettings {
    let owned = key.map(|(name, value)| (name.to_owned(), value.to_owned()));
    let credentials = CredentialStore::in_memory().with_env_lookup(move |name| {
        owned
            .as_ref()
            .and_then(|(env, value)| (env == name).then(|| value.clone()))
    });
    RuntimeSettings::new(Paths::app_dirs(dir.join("data"), dir.join("config")), credentials)
}

fn save_provider(runtime: &RuntimeSettings, id: &str, kind: ProviderKind, base_url: Option<&str>, env: Option<&str>) {
    let mut settings = Settings::default();
    settings.providers.insert(
        id.to_owned(),
        ProviderDefinition {
            kind: Some(kind),
            base_url: base_url.map(str::to_owned),
            api_key: env.map(CredentialRef::env),
            ..ProviderDefinition::default()
        },
    );
    runtime.save(&settings, 0).expect("save settings");
}

#[tokio::test]
async fn adapters_hit_fixed_paths_on_the_same_origin() {
    let mock = Mock::start(|captured| {
        let path = path_of(&captured.head);
        let body = if path.ends_with("/v1/messages") {
            r#"{"type":"message","content":[]}"#
        } else if path.ends_with("/v1/responses") {
            r#"{"object":"response","output":[]}"#
        } else if path.ends_with("/v1/chat/completions") || path.ends_with("/my/custom") {
            r#"{"object":"chat.completion","choices":[]}"#
        } else if path.ends_with("/api/chat") {
            r#"{"model":"llama","message":{"role":"assistant","content":"ok"},"done":true}"#
        } else {
            "<html>nope</html>"
        };
        json_reply(200, body)
    })
    .await;

    let cases = [
        (
            ProtocolAdapter::AnthropicMessages,
            EndpointForm::ApiRoot,
            format!("{}/ignored", mock.origin),
            "/ignored/v1/messages",
        ),
        (
            ProtocolAdapter::OpenAiResponses,
            EndpointForm::ApiRoot,
            mock.origin.clone(),
            "/v1/responses",
        ),
        (
            ProtocolAdapter::OpenAiChatCompletions,
            EndpointForm::ApiRoot,
            format!("{}/v1", mock.origin),
            "/v1/chat/completions",
        ),
        (
            ProtocolAdapter::OpenAiChatCompletions,
            EndpointForm::ApiRoot,
            format!("{}/v1/", mock.origin),
            "/v1/chat/completions",
        ),
        (
            ProtocolAdapter::OpenAiChatCompletions,
            EndpointForm::ApiRoot,
            format!("{}/openai/v1", mock.origin),
            "/openai/v1/chat/completions",
        ),
        (
            ProtocolAdapter::Ollama,
            EndpointForm::ApiRoot,
            mock.origin.clone(),
            "/api/chat",
        ),
        (
            ProtocolAdapter::Ollama,
            EndpointForm::ApiRoot,
            format!("{}/api/", mock.origin),
            "/api/chat",
        ),
        (
            ProtocolAdapter::CustomCompatible,
            EndpointForm::Exact,
            format!("{}/my/custom", mock.origin),
            "/my/custom",
        ),
    ];
    for (adapter, form, base, path) in cases {
        let report = probe_connection(
            &ProbeTarget::new(adapter, base, "demo-model")
                .with_endpoint_form(form)
                .with_timeout(Duration::from_secs(2)),
            None,
        )
        .await;
        assert!(report.is_ready(), "{adapter} -> {report:?}");
        let requests = mock.requests();
        assert_eq!(requests.len(), 1, "{adapter}");
        assert_eq!(path_of(&requests[0].head), path, "{adapter}");
        assert_eq!(report.url, format!("{}{path}", mock.origin), "{adapter}");
        assert!(requests[0].body.contains("demo-model"), "{adapter}");
        assert!(header(&requests[0].head, "authorization").is_none(), "{adapter}");
    }
}

#[tokio::test]
async fn saved_provider_uses_settings_key_and_hides_it() {
    let key = "super-secret-key";
    let mock = Mock::start(move |captured| {
        let presented = header(&captured.head, "x-api-key").unwrap_or("");
        if presented == key {
            json_reply(500, &format!("leaked {key} in the body"))
        } else {
            json_reply(401, "missing")
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let settings = runtime(dir.path(), Some(("PROV_KEY", key)));
    save_provider(
        &settings,
        "anthropic",
        ProviderKind::Anthropic,
        Some(&mock.origin),
        Some("PROV_KEY"),
    );

    let report = probe_saved_provider(
        &settings,
        "anthropic",
        ProbeTarget::new(ProtocolAdapter::AnthropicMessages, "http://ignored.invalid", "claude")
            .with_timeout(Duration::from_secs(2)),
    )
    .await
    .unwrap();
    assert!(matches!(
        report.outcome,
        ProbeOutcome::Failed(ProbeFailure::HttpStatus { status: 500, .. })
    ));
    let failure = match &report.outcome {
        ProbeOutcome::Failed(failure) => failure.to_string(),
        ProbeOutcome::Ready { http_status } => http_status.to_string(),
    };
    let rendered = format!("{report:?} {failure}");
    assert!(!rendered.contains(key), "{rendered}");
    assert!(rendered.contains("[redacted]"));
    let requests = mock.requests();
    assert_eq!(path_of(&requests[0].head), "/v1/messages");
    assert_eq!(header(&requests[0].head, "x-api-key"), Some(key));
    assert_eq!(header(&requests[0].head, "anthropic-version"), Some("2023-06-01"));
    assert!(header(&requests[0].head, "authorization").is_none());

    let missing = probe_saved_provider(
        &settings,
        "nope",
        ProbeTarget::new(ProtocolAdapter::AnthropicMessages, mock.origin.clone(), "claude"),
    )
    .await
    .unwrap_err();
    assert!(matches!(missing, RuntimeSettingsError::UnknownProvider(_)));
    assert!(mock.requests().is_empty());
}

#[tokio::test]
async fn auth_model_protocol_and_status_come_from_the_mock() {
    let mock = Mock::start(|captured| {
        let path = path_of(&captured.head);
        if path.ends_with("/auth") {
            return json_reply(401, r#"{"error":"nope super-secret-key"}"#);
        }
        if path.ends_with("/missing") {
            return json_reply(
                404,
                r#"{"error":{"code":"model_not_found","message":"model does not exist"}}"#,
            );
        }
        if path.ends_with("/html") {
            return json_reply(200, "<html><body>not an api</body></html>");
        }
        if path.ends_with("/slow") {
            return json_reply(429, r#"{"error":"slow down"}"#);
        }
        if path.ends_with("/sse") {
            return json_reply(
                200,
                "data: {\"type\":\"message_start\",\"message\":{\"type\":\"message\"}}\n\n",
            );
        }
        json_reply(302, "")
    })
    .await;

    let auth = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::CustomCompatible, format!("{}/auth", mock.origin), "m")
            .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(matches!(
        auth.outcome,
        ProbeOutcome::Failed(ProbeFailure::Authentication { status: 401 })
    ));
    assert!(!format!("{auth:?}").contains("super-secret-key"));

    let missing = probe_connection(
        &ProbeTarget::new(
            ProtocolAdapter::OpenAiChatCompletions,
            format!("{}/missing", mock.origin),
            "m",
        )
        .with_endpoint_form(EndpointForm::Exact)
        .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(matches!(
        missing.outcome,
        ProbeOutcome::Failed(ProbeFailure::ModelNotFound { .. })
    ));

    let html = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::AnthropicMessages, format!("{}/html", mock.origin), "m")
            .with_endpoint_form(EndpointForm::Exact)
            .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(matches!(
        html.outcome,
        ProbeOutcome::Failed(ProbeFailure::WrongProtocol { status: Some(200), .. })
    ));

    let slow = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::Ollama, format!("{}/slow", mock.origin), "m")
            .with_endpoint_form(EndpointForm::Exact)
            .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(matches!(
        slow.outcome,
        ProbeOutcome::Failed(ProbeFailure::HttpStatus { status: 429, .. })
    ));

    let sse = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::AnthropicMessages, format!("{}/sse", mock.origin), "m")
            .with_endpoint_form(EndpointForm::Exact)
            .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(sse.is_ready(), "{sse:?}");

    let redirect = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::CustomCompatible, format!("{}/go", mock.origin), "m")
            .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(matches!(
        redirect.outcome,
        ProbeOutcome::Failed(ProbeFailure::HttpStatus { status: 302, .. })
    ));
}

#[tokio::test]
async fn latency_timeout_connect_and_tls_stay_distinct() {
    let slow = Mock::start(|_| Reply {
        status: 200,
        body: r#"{"object":"chat.completion","choices":[]}"#.into(),
        delay: Duration::from_millis(80),
    })
    .await;
    let ready = probe_connection(
        &ProbeTarget::new(
            ProtocolAdapter::OpenAiChatCompletions,
            format!("{}/v1/chat/completions", slow.origin),
            "m",
        )
        .with_endpoint_form(EndpointForm::Exact)
        .with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(ready.is_ready(), "{ready:?}");
    assert!(ready.latency >= Duration::from_millis(40), "{:?}", ready.latency);

    let stall = Mock::start(|_| Reply {
        status: 200,
        body: r#"{"object":"chat.completion","choices":[]}"#.into(),
        delay: Duration::from_secs(2),
    })
    .await;
    let timed = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::CustomCompatible, format!("{}/wait", stall.origin), "m")
            .with_timeout(Duration::from_millis(200)),
        None,
    )
    .await;
    assert!(
        matches!(timed.outcome, ProbeOutcome::Failed(ProbeFailure::Timeout { .. })),
        "{timed:?}"
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    // Windows can take several seconds to return WSAECONNREFUSED for a closed loopback port.
    // The client timeout has to outlast that, or the failure is a timeout instead of connect.
    let refused = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::Ollama, format!("http://127.0.0.1:{port}"), "m")
            .with_timeout(Duration::from_secs(10)),
        None,
    )
    .await;
    assert!(
        matches!(refused.outcome, ProbeOutcome::Failed(ProbeFailure::Connect { .. })),
        "{refused:?}"
    );

    let plain = banner_server().await;
    let https = plain.replace("http://", "https://");
    let tls = probe_connection(
        &ProbeTarget::new(ProtocolAdapter::CustomCompatible, https, "m").with_timeout(Duration::from_secs(2)),
        None,
    )
    .await;
    assert!(
        matches!(tls.outcome, ProbeOutcome::Failed(ProbeFailure::Tls { .. })),
        "{tls:?}"
    );
}

#[tokio::test]
async fn missing_base_url_does_not_call_the_network() {
    let mock = Mock::start(|_| json_reply(200, "ok")).await;
    let dir = tempfile::tempdir().unwrap();
    let settings = runtime(dir.path(), None);
    save_provider(&settings, "local", ProviderKind::Ollama, None, None);
    let report = probe_saved_provider(
        &settings,
        "local",
        ProbeTarget::new(ProtocolAdapter::Ollama, mock.origin.clone(), "llama"),
    )
    .await
    .unwrap();
    assert!(matches!(
        report.outcome,
        ProbeOutcome::Failed(ProbeFailure::InvalidTarget { .. })
    ));
    assert!(mock.requests().is_empty());
}

#[tokio::test]
async fn optional_catalog_fetch_reads_the_mock_and_stays_off_without_a_flag() {
    let body = r#"{"lab":{"id":"lab","models":{"m":{"name":"M","limit":{"context":10}}}}}"#;
    let mock = Mock::start(|_| json_reply(200, body)).await;
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("models.json");
    let fetcher = ReqwestFetcher::new().unwrap();
    let mut policy = FetchPolicy::offline();
    assert!(!policy.enabled);
    let missing = Catalog::load_cached(&cache, &policy, &fetcher).await.unwrap_err();
    assert!(mock.requests().is_empty(), "{missing:?}");

    policy.enabled = true;
    policy.url = format!("{}/api.json", mock.origin);
    let catalog = Catalog::load_cached(&cache, &policy, &fetcher).await.unwrap();
    assert_eq!(catalog.get("lab", "m").unwrap().context, mc_runtime::Known::Known(10));
    assert_eq!(mock.requests().len(), 1);
    assert!(cache.is_file());
}

#[test]
fn secret_string_is_a_probe_key_and_does_not_print() {
    let secret = SecretString::new("super-secret-key");
    assert_eq!(mc_runtime::ProbeKey::expose_key(&secret), "super-secret-key");
    assert!(!format!("{secret:?}").contains("super-secret"));
    let _ = secret;
}
