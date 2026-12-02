//! Retry settings end to end: settings and `models.toml` -> provider factory -> requests against a local server.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use futures_util::StreamExt;
use mc_llm::{Provider, Request};
use mc_runtime::{
    CredentialStore, HostConfig, Paths, ProviderFactory, RetryPolicy, RetryPolicyOverrides, RuntimeSettings,
    RuntimeSettingsError, SessionOverrides, Settings, SettingsError,
};
use mc_settings::{MemoryCredentialBackend, ProviderDefinition, ProviderKind};
use mc_tokens::ModelRegistry;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// Answers 503 to everything and counts requests.
async fn failing_server() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}/v1", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut chunk = [0; 4096];
                loop {
                    let Ok(n) = socket.read(&mut chunk).await else { return };
                    if n == 0 {
                        return;
                    }
                    request.extend_from_slice(&chunk[..n]);
                    if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let body = "{}";
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 503 X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (origin, count)
}

fn runtime(dir: &Path) -> RuntimeSettings {
    RuntimeSettings::new(
        Paths::app_dirs(dir.join("data"), dir.join("config")),
        CredentialStore::new(Arc::new(MemoryCredentialBackend::default())),
    )
}

fn fast() -> RetryPolicy {
    RetryPolicy {
        max_retries: 1,
        initial_backoff_ms: 1,
        multiplier: 1.0,
        max_backoff_ms: 1,
        jitter: false,
        ..RetryPolicy::default()
    }
}

fn provider_def(url: &str) -> ProviderDefinition {
    ProviderDefinition {
        kind: Some(ProviderKind::Custom),
        base_url: Some(url.into()),
        models: vec!["m".into()],
        trusted: true,
        auth: mc_settings::ProviderAuth::None,
        ..Default::default()
    }
}

fn request() -> Request {
    Request {
        model: "m".into(),
        system: Vec::new(),
        tools: Vec::new(),
        messages: Vec::new(),
        cache_breakpoints: Vec::new(),
        effort: None,
        max_tokens: 8,
        prompt_cache_key: None,
        previous_response_id: None,
    }
}

async fn send(provider: &Arc<dyn Provider>) {
    let mut stream = provider.stream(request());
    while let Some(item) = stream.next().await {
        if item.is_err() {
            return;
        }
    }
}

fn factory(runtime: &RuntimeSettings, registry: &str, dir: &Path) -> ProviderFactory {
    let registry = ModelRegistry::from_toml_str(registry).unwrap();
    runtime
        .host_config(dir, registry, &SessionOverrides::default())
        .map(|config: HostConfig| config.providers)
        .unwrap()
}

fn spec(registry: &str, model: &str) -> mc_runtime::ModelSpec {
    ModelRegistry::from_toml_str(registry).unwrap().models[model].clone()
}

const REGISTRY: &str = "[models.m]\nprovider = \"a\"\n[models.n]\nprovider = \"b\"\n";

fn seed(runtime: &RuntimeSettings, url_a: &str, url_b: &str, edit: impl FnOnce(&mut Settings)) {
    let mut settings = Settings::default();
    settings.general.default_model = Some("m".into());
    settings.general.default_provider = Some("a".into());
    settings.retry = fast();
    settings.providers.insert("a".into(), provider_def(url_a));
    settings.providers.insert("b".into(), provider_def(url_b));
    edit(&mut settings);
    runtime.save(&settings, 0).unwrap();
}

#[tokio::test]
async fn provider_override_beats_global_field_by_field() {
    let dir = tempfile::tempdir().unwrap();
    let (url_a, count_a) = failing_server().await;
    let (url_b, count_b) = failing_server().await;
    let runtime = runtime(dir.path());
    seed(&runtime, &url_a, &url_b, |settings| {
        settings.providers.get_mut("a").unwrap().retry = Some(RetryPolicyOverrides {
            max_retries: Some(3),
            ..Default::default()
        });
    });
    let factory = factory(&runtime, REGISTRY, dir.path());
    send(&factory(&spec(REGISTRY, "m")).unwrap()).await;
    send(&factory(&spec(REGISTRY, "n")).unwrap()).await;
    assert_eq!(count_a.load(Ordering::SeqCst), 4, "override: 3 retries");
    assert_eq!(count_b.load(Ordering::SeqCst), 2, "global: 1 retry");
    // The override only replaced max_retries; everything else is inherited.
    let effective = runtime.effective_provider_retry_policy("a").unwrap();
    assert_eq!(effective.max_retries, 3);
    assert_eq!(effective.initial_backoff_ms, fast().initial_backoff_ms);
    assert_eq!(runtime.effective_provider_retry_policy("b").unwrap(), fast());
}

#[tokio::test]
async fn saving_a_new_policy_applies_to_the_next_request_of_an_existing_provider() {
    let dir = tempfile::tempdir().unwrap();
    let (url_a, count) = failing_server().await;
    let runtime = runtime(dir.path());
    seed(&runtime, &url_a, &url_a, |_| {});
    let provider = factory(&runtime, REGISTRY, dir.path())(&spec(REGISTRY, "m")).unwrap();
    send(&provider).await;
    assert_eq!(count.load(Ordering::SeqCst), 2);

    runtime
        .set_retry_policy(RetryPolicy {
            max_retries: 0,
            ..fast()
        })
        .unwrap();
    send(&provider).await;
    assert_eq!(count.load(Ordering::SeqCst), 3, "retries disabled: one request");

    // Another RuntimeSettings over the same files (the desktop makes several) reaches the same provider.
    let other = self::runtime(dir.path());
    other
        .set_retry_policy(RetryPolicy {
            max_retries: 2,
            ..fast()
        })
        .unwrap();
    send(&provider).await;
    assert_eq!(count.load(Ordering::SeqCst), 6);
    assert_eq!(runtime.retry_policy().unwrap().max_retries, 2);

    // A provider override saved later wins for that provider only.
    runtime
        .set_provider_retry_overrides(
            "a",
            Some(RetryPolicyOverrides {
                max_retries: Some(0),
                ..Default::default()
            }),
        )
        .unwrap();
    send(&provider).await;
    assert_eq!(count.load(Ordering::SeqCst), 7);
    runtime.set_provider_retry_overrides("a", None).unwrap();
    assert_eq!(runtime.provider_retry_overrides("a").unwrap(), None);
    send(&provider).await;
    assert_eq!(count.load(Ordering::SeqCst), 10);
}

#[tokio::test]
async fn models_toml_override_sits_between_global_and_settings_provider() {
    let dir = tempfile::tempdir().unwrap();
    let (url_a, count_a) = failing_server().await;
    let (url_b, count_b) = failing_server().await;
    let runtime = runtime(dir.path());
    seed(&runtime, &url_a, &url_b, |settings| {
        // Provider "b" overrides what models.toml says; "a" only has the models.toml override.
        settings.providers.get_mut("b").unwrap().retry = Some(RetryPolicyOverrides {
            max_retries: Some(0),
            ..Default::default()
        });
    });
    let registry = "[models.m]\nprovider = \"a\"\n[models.n]\nprovider = \"b\"\n\
                    [providers.a]\nretry = { max_retries = 2 }\n[providers.b]\nretry = { max_retries = 4 }\n";
    let factory = factory(&runtime, registry, dir.path());
    send(&factory(&spec(registry, "m")).unwrap()).await;
    send(&factory(&spec(registry, "n")).unwrap()).await;
    assert_eq!(
        count_a.load(Ordering::SeqCst),
        3,
        "models.toml: 2 retries over global 1"
    );
    assert_eq!(
        count_b.load(Ordering::SeqCst),
        1,
        "settings override 0 beats models.toml 4"
    );
}

#[test]
fn invalid_policies_are_rejected_with_the_field_named_and_nothing_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(dir.path());
    seed(&runtime, "http://127.0.0.1:9/v1", "http://127.0.0.1:9/v1", |_| {});
    let revision = runtime.load().unwrap().revision;
    for (policy, field) in [
        (
            RetryPolicy {
                multiplier: 0.5,
                ..fast()
            },
            "multiplier",
        ),
        (
            RetryPolicy {
                multiplier: f64::NAN,
                ..fast()
            },
            "multiplier",
        ),
        (
            RetryPolicy {
                initial_backoff_ms: 50,
                max_backoff_ms: 10,
                ..fast()
            },
            "max_backoff_ms",
        ),
        (
            RetryPolicy {
                max_retries: 1_000,
                ..fast()
            },
            "max_retries",
        ),
        (
            RetryPolicy {
                max_retry_after_ms: u64::MAX,
                ..fast()
            },
            "max_retry_after_ms",
        ),
    ] {
        let error = runtime.set_retry_policy(policy).unwrap_err();
        assert!(
            matches!(error, RuntimeSettingsError::Settings(SettingsError::Validation(_))),
            "{error:?}"
        );
        assert!(error.to_string().contains(field), "{error}");
    }
    let bad_override = RetryPolicyOverrides {
        max_backoff_ms: Some(0),
        ..Default::default()
    };
    let error = runtime
        .set_provider_retry_overrides("a", Some(bad_override))
        .unwrap_err();
    assert!(error.to_string().contains("provider `a`"), "{error}");
    assert!(matches!(
        runtime.set_provider_retry_overrides("missing", None),
        Err(RuntimeSettingsError::UnknownProvider(_))
    ));
    assert_eq!(
        runtime.load().unwrap().revision,
        revision,
        "rejected writes leave the file alone"
    );
}

#[test]
fn settings_toml_format_round_trips_and_rejects_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = runtime(dir.path());
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    let config = Paths::app_dirs(dir.path().join("data"), dir.path().join("config")).config_file();
    std::fs::write(
        &config,
        "[retry]\nmax_retries = 5\nmultiplier = 1.5\n\n[providers.a]\nretry = { max_retries = 0, jitter = false }\n",
    )
    .unwrap();
    let settings = runtime.load().unwrap();
    assert_eq!(settings.retry.max_retries, 5);
    assert_eq!(
        settings.retry.initial_backoff_ms, 200,
        "unset fields keep their defaults"
    );
    assert_eq!(settings.providers["a"].retry.as_ref().unwrap().jitter, Some(false));
    // A default policy (u64 delays within i64) serializes into TOML.
    runtime.save(&settings, settings.revision).unwrap();
    assert_eq!(runtime.load().unwrap().retry, settings.retry);

    std::fs::write(&config, "[retry]\nmax_retry = 5\n").unwrap();
    assert!(runtime.load().is_err(), "unknown retry fields are rejected");
}

#[test]
fn chat_view_shows_a_pending_retry_until_the_request_goes_through() {
    use mc_runtime::desktop::{ChatView, apply};
    use mc_runtime::{AgentEvent, RunState, SessionEvent};
    let mut view = ChatView::new("m");
    let retrying = |attempt| SessionEvent::Agent {
        run: 1,
        event: AgentEvent::Retrying {
            attempt,
            max_retries: 3,
            delay_ms: 400,
            reason: "HTTP 429".into(),
        },
    };
    apply(&mut view, &retrying(1));
    apply(&mut view, &retrying(2));
    let notice = view.retrying.clone().unwrap();
    assert_eq!((notice.attempt, notice.max_retries, notice.delay_ms), (2, 3, 400));
    assert_eq!(notice.reason, "HTTP 429");
    apply(
        &mut view,
        &SessionEvent::Agent {
            run: 1,
            event: AgentEvent::TextDelta("hi".into()),
        },
    );
    assert!(view.retrying.is_none(), "first model output clears the notice");
    apply(&mut view, &retrying(1));
    apply(
        &mut view,
        &SessionEvent::RunState {
            run: 1,
            state: RunState::Failed,
        },
    );
    assert!(view.retrying.is_none(), "a finished run clears it too");
}
