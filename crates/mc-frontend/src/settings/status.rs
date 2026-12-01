//! Whether the saved provider connection works: one small real request, only
//! with a saved key, to exactly the address the chat uses. The result holds for
//! the moment of the test; nothing watches the connection afterwards.

use std::time::Duration;

use gpui_kit::{BorrowAppContext as _, Global};

use mc_runtime::{
    EndpointForm, ProbeFailure, ProbeKey, ProbeOutcome, ProbeReport, ProtocolAdapter, RuntimeSettings, SecretString,
    probe_connection,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Unknown,
    NotConfigured,
    Testing,
    Connected {
        model: String,
        millis: u128,
    },
    Failed(String),
}

impl Status {
    pub(crate) fn label(&self) -> String {
        match self {
            Status::Unknown => "Not tested yet.".into(),
            Status::NotConfigured => "Save a base URL, API key and model first.".into(),
            Status::Testing => "Testing the connection…".into(),
            Status::Connected { model, millis } => format!("Connected. {model} answered in {millis} ms."),
            Status::Failed(reason) => reason.clone(),
        }
    }
}

/// The status of this run, kept while Settings is closed.
#[derive(Default)]
struct Connection {
    status: Status,
    /// Counts the tests, so a late answer of an older one is dropped.
    run: u64,
}

impl Global for Connection {}

pub(crate) fn current(cx: &gpui_kit::App) -> Status {
    cx.try_global::<Connection>()
        .map_or(Status::Unknown, |connection| connection.status.clone())
}

/// Calls `changed` in the view whenever the status changes.
pub(crate) fn observe<T: 'static>(cx: &mut gpui_kit::Context<T>, changed: fn(&mut gpui_kit::Context<T>)) {
    cx.default_global::<Connection>();
    cx.observe_global::<Connection>(move |_, cx| changed(cx)).detach();
}

fn set(status: Status, cx: &mut gpui_kit::App) -> u64 {
    cx.default_global::<Connection>();
    cx.update_global::<Connection, _>(|connection, _| {
        connection.run += 1;
        connection.status = status;
        connection.run
    })
}

/// Forgets the result, for settings that changed without a test.
pub(crate) fn reset(cx: &mut gpui_kit::App) {
    set(Status::Unknown, cx);
}

/// Tests the saved connection in the background.
pub(crate) fn start(settings: RuntimeSettings, cx: &mut gpui_kit::App) {
    let run = set(Status::Testing, cx);
    let task = match crate::session_bridge::runtime(cx) {
        // On its own thread: the keychain blocks, and the request must stay on one.
        Ok(runtime) => {
            let handle = runtime.handle().clone();
            runtime
                .handle()
                .spawn_blocking(move || handle.block_on(check(&settings)))
        }
        Err(_) => {
            set(Status::Failed("The test could not be started.".into()), cx);
            return;
        }
    };
    cx.spawn(async move |cx| {
        let status = task
            .await
            .unwrap_or_else(|_| Status::Failed("The test stopped unexpectedly.".into()));
        cx.update(|cx| {
            if cx.global::<Connection>().run == run {
                set(status, cx);
            }
        });
    })
    .detach();
}

pub(crate) fn probe_target(provider_id: &str, base_url: &str, model: &str) -> mc_runtime::ProbeTarget {
    let timeout = Duration::from_secs(20);
    match provider_id {
        "anthropic" => mc_runtime::ProbeTarget::new(ProtocolAdapter::AnthropicMessages, base_url, model)
            .with_endpoint_form(EndpointForm::Exact)
            .with_timeout(timeout),
        "openai" => mc_runtime::ProbeTarget::new(ProtocolAdapter::OpenAiResponses, base_url, model)
            .with_endpoint_form(EndpointForm::Exact)
            .with_timeout(timeout),
        _ => {
            // same rule as the private `chat_endpoint` in mc-runtime/src/provider.rs
            let base = base_url.trim_end_matches('/');
            let url = if base.ends_with("/v1") {
                format!("{base}/chat/completions")
            } else {
                base_url.to_string()
            };
            mc_runtime::ProbeTarget::new(ProtocolAdapter::OpenAiChatCompletions, url, model)
                .with_endpoint_form(EndpointForm::Exact)
                .with_timeout(timeout)
        }
    }
}

pub(crate) fn from_report(report: &ProbeReport) -> Status {
    match &report.outcome {
        ProbeOutcome::Ready { http_status: _ } => Status::Connected {
            model: report.model.clone(),
            millis: report.latency.as_millis(),
        },
        ProbeOutcome::Failed(failure) => Status::Failed(match failure {
            ProbeFailure::Dns { .. } => "The server name was not found. Check the base URL.".into(),
            ProbeFailure::Tls { .. } => "The secure connection failed.".into(),
            ProbeFailure::Connect { .. } => "The server could not be reached.".into(),
            ProbeFailure::Timeout { .. } => "The server did not answer in time.".into(),
            ProbeFailure::Authentication { status } => format!("The API key was rejected (HTTP {status})."),
            ProbeFailure::HttpStatus { status: 429, .. } => {
                "The provider is rate limiting (HTTP 429). Try again later.".into()
            }
            ProbeFailure::HttpStatus { status, .. } => format!("The server answered with HTTP {status}."),
            ProbeFailure::WrongProtocol { .. } => {
                "The address answered, but not like a chat API. Check the base URL.".into()
            }
            ProbeFailure::ModelNotFound { .. } => "The model was not found at this provider.".into(),
            ProbeFailure::InvalidTarget { .. } => "The base URL or model name is not valid.".into(),
            ProbeFailure::Transport { .. } => "The connection failed.".into(),
        }),
    }
}

pub(crate) async fn check(settings: &RuntimeSettings) -> Status {
    let settings_data = match settings.load() {
        Ok(data) => data,
        Err(_) => return Status::Failed("The settings could not be read.".to_string()),
    };

    let Some(provider_id) = settings_data.general.default_provider.as_deref() else {
        return Status::NotConfigured;
    };
    let Some(model) = settings_data.general.default_model.as_deref() else {
        return Status::NotConfigured;
    };
    let Some(provider) = settings_data.providers.get(provider_id) else {
        return Status::NotConfigured;
    };
    let Some(base_url) = provider.base_url.as_deref() else {
        return Status::NotConfigured;
    };

    let key: Option<SecretString> = match settings.provider_api_key(provider_id) {
        Ok(key) => key,
        Err(_) => return Status::Failed("The saved API key could not be read.".to_string()),
    };
    let Some(key) = key else {
        return Status::Failed("No API key is saved for this provider.".to_string());
    };

    let target = probe_target(provider_id, base_url, model);
    from_report(&probe_connection(&target, Some(&key as &dyn ProbeKey)).await)
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::sync::Arc;
    use std::time::Duration;

    use mc_runtime::{
        CredentialStore, DesktopRuntime, EndpointForm, Paths, ProbeFailure, ProbeOutcome, ProbeReport, ProtocolAdapter,
        RuntimeSettings, SecretString,
    };
    use mc_settings::MemoryCredentialBackend;

    use super::{Status, check, from_report, probe_target};
    use crate::settings::save_connection_for_test;

    #[test]
    fn probe_target_rules() {
        let desktop_v1 = probe_target("desktop", "https://h/v1/", "m");
        assert_eq!(desktop_v1.base_url, "https://h/v1/chat/completions");
        assert_eq!(desktop_v1.adapter, ProtocolAdapter::OpenAiChatCompletions);
        assert_eq!(desktop_v1.endpoint_form, EndpointForm::Exact);
        assert_eq!(desktop_v1.timeout, Duration::from_secs(20));

        let desktop_custom = probe_target("desktop", "https://h/custom", "m");
        assert_eq!(desktop_custom.base_url, "https://h/custom");
        assert_eq!(desktop_custom.adapter, ProtocolAdapter::OpenAiChatCompletions);
        assert_eq!(desktop_custom.endpoint_form, EndpointForm::Exact);

        let anthropic = probe_target("anthropic", "https://h/v1", "m");
        assert_eq!(anthropic.base_url, "https://h/v1");
        assert_eq!(anthropic.adapter, ProtocolAdapter::AnthropicMessages);
        assert_eq!(anthropic.endpoint_form, EndpointForm::Exact);

        let openai = probe_target("openai", "https://api.openai.com/v1", "gpt-test");
        assert_eq!(openai.base_url, "https://api.openai.com/v1");
        assert_eq!(openai.adapter, ProtocolAdapter::OpenAiResponses);
        assert_eq!(openai.endpoint_form, EndpointForm::Exact);
        assert_eq!(openai.timeout, Duration::from_secs(20));
    }

    #[test]
    fn from_report_maps_outcomes() {
        let ready = ProbeReport {
            adapter: ProtocolAdapter::OpenAiChatCompletions,
            url: "https://h/v1/chat/completions".to_string(),
            outcome: ProbeOutcome::Ready { http_status: 200 },
            model: "test-model".to_string(),
            latency: Duration::from_millis(42),
        };
        assert_eq!(
            from_report(&ready),
            Status::Connected {
                model: "test-model".to_string(),
                millis: 42,
            }
        );

        let auth = ProbeReport {
            adapter: ProtocolAdapter::OpenAiChatCompletions,
            url: "https://h/v1/chat/completions".to_string(),
            outcome: ProbeOutcome::Failed(ProbeFailure::Authentication { status: 401 }),
            model: "m".to_string(),
            latency: Duration::from_millis(1),
        };
        assert_eq!(
            from_report(&auth),
            Status::Failed("The API key was rejected (HTTP 401).".to_string())
        );

        let rate_limited = ProbeReport {
            adapter: ProtocolAdapter::OpenAiChatCompletions,
            url: "https://h/v1/chat/completions".to_string(),
            outcome: ProbeOutcome::Failed(ProbeFailure::HttpStatus {
                status: 429,
                detail: "secret-detail".to_string(),
            }),
            model: "m".to_string(),
            latency: Duration::from_millis(1),
        };
        let status = from_report(&rate_limited);
        assert_eq!(
            status,
            Status::Failed("The provider is rate limiting (HTTP 429). Try again later.".to_string())
        );
        let Status::Failed(text) = status else {
            panic!("expected failed status");
        };
        assert!(!text.contains("secret-detail"));

        let timeout = ProbeReport {
            adapter: ProtocolAdapter::OpenAiChatCompletions,
            url: "https://h/v1/chat/completions".to_string(),
            outcome: ProbeOutcome::Failed(ProbeFailure::Timeout {
                detail: "timed out".to_string(),
            }),
            model: "m".to_string(),
            latency: Duration::from_millis(1),
        };
        assert_eq!(
            from_report(&timeout),
            Status::Failed("The server did not answer in time.".to_string())
        );
    }

    /// Settings in a temporary folder with an in-memory keychain.
    fn store(dir: &std::path::Path) -> RuntimeSettings {
        let credentials = CredentialStore::new(Arc::new(MemoryCredentialBackend::default()));
        RuntimeSettings::new(Paths::app_dirs(dir.join("data"), dir.join("config")), credentials)
    }

    /// The whole check against a local server: it must post where the chat
    /// posts, with the saved key, and without one it must not connect at all.
    #[test]
    fn the_check_posts_the_saved_key_where_the_chat_does_and_nothing_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let settings = store(dir.path());
        let runtime = DesktopRuntime::start().unwrap();
        let run = |settings: &RuntimeSettings| runtime.handle().block_on(check(settings));
        assert_eq!(run(&settings), Status::NotConfigured);

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        save_connection_for_test(&settings, &url, "test-model", None);
        assert_eq!(
            run(&settings),
            Status::Failed("No API key is saved for this provider.".into())
        );
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err(), "nothing may be sent without a key");
        listener.set_nonblocking(false).unwrap();

        save_connection_for_test(&settings, &url, "test-model", Some(SecretString::new("sk-test")));
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !String::from_utf8_lossy(&request).contains("test-model") {
                let read = socket.read(&mut buffer).unwrap();
                assert!(read > 0, "the request ended early");
                request.extend_from_slice(&buffer[..read]);
            }
            let body = r#"{"choices":[]}"#;
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        let status = run(&settings);
        let request = server.join().unwrap();
        assert!(
            matches!(&status, Status::Connected { model, .. } if model == "test-model"),
            "{status:?}"
        );
        assert!(request.starts_with("POST /v1/chat/completions "), "{request}");
        assert!(request.to_ascii_lowercase().contains("authorization: bearer sk-test"));
    }

    #[test]
    fn default_status_label() {
        assert_eq!(Status::default().label(), "Not tested yet.");
    }
}
