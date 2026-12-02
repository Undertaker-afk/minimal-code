//! Retry behaviour of all three HTTP providers against a local scripted server (no real network).

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use mc_llm::{
    AnthropicProvider, Event, LlmError, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider, Request,
    RetryNotice, RetryPolicy,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[derive(Clone)]
struct Reply {
    status: u16,
    retry_after: Option<&'static str>,
}

fn status(status: u16) -> Reply {
    Reply {
        status,
        retry_after: None,
    }
}

/// Serves `script` in order, repeating the last reply. Returns the origin and the arrival times of every request.
async fn serve(script: Vec<Reply>, success_body: &'static str) -> (String, Arc<Mutex<Vec<Instant>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let arrivals = Arc::new(Mutex::new(Vec::new()));
    let seen = arrivals.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let index = {
                let mut seen = seen.lock().unwrap();
                seen.push(Instant::now());
                seen.len() - 1
            };
            let reply = script[index.min(script.len() - 1)].clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut chunk = [0; 4096];
                loop {
                    let Ok(count) = socket.read(&mut chunk).await else {
                        return;
                    };
                    if count == 0 {
                        return;
                    }
                    request.extend_from_slice(&chunk[..count]);
                    // Headers plus the whole body, so the client is never reset mid-upload.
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
                let body = if reply.status == 200 {
                    success_body
                } else {
                    "{\"error\":\"scripted\"}"
                };
                let extra = reply
                    .retry_after
                    .map(|v| format!("Retry-After: {v}\r\n"))
                    .unwrap_or_default();
                let response = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: text/event-stream\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    reply.status,
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (origin, arrivals)
}

const COMPAT_OK: &str =
    "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n";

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

fn fast(max_retries: u32) -> RetryPolicy {
    RetryPolicy {
        max_retries,
        initial_backoff_ms: 5,
        multiplier: 2.0,
        max_backoff_ms: 40,
        jitter: false,
        ..RetryPolicy::default()
    }
}

/// Drains a stream, returning the events and the final error if any.
async fn run(provider: &dyn Provider) -> (Vec<Event>, Option<LlmError>) {
    let mut events = Vec::new();
    let mut stream = provider.stream(request());
    while let Some(item) = stream.next().await {
        match item {
            Ok(event) => events.push(event),
            Err(error) => return (events, Some(error)),
        }
    }
    (events, None)
}

fn notices(events: &[Event]) -> Vec<RetryNotice> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Retrying(notice) => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

fn compat(origin: &str, policy: RetryPolicy) -> OpenAiCompatibleProvider {
    OpenAiCompatibleProvider::new(format!("{origin}/v1/chat/completions"), None).with_retry_policy(policy)
}

#[tokio::test]
async fn retries_up_to_max_then_fails_with_the_last_status() {
    let (origin, arrivals) = serve(vec![status(503)], COMPAT_OK).await;
    let (events, error) = run(&compat(&origin, fast(3))).await;
    assert_eq!(arrivals.lock().unwrap().len(), 4, "one request plus three retries");
    assert!(matches!(error, Some(LlmError::Status { status, .. }) if status.as_u16() == 503));
    let notices = notices(&events);
    assert_eq!(notices.len(), 3);
    assert_eq!(
        notices.iter().map(|n| (n.attempt, n.max_retries)).collect::<Vec<_>>(),
        [(1, 3), (2, 3), (3, 3)]
    );
    assert!(notices.iter().all(|n| n.reason == "HTTP 503"));
}

#[tokio::test]
async fn succeeds_when_a_retry_gets_through() {
    let (origin, arrivals) = serve(vec![status(500), status(429), status(200)], COMPAT_OK).await;
    let (events, error) = run(&compat(&origin, fast(3))).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(arrivals.lock().unwrap().len(), 3);
    assert!(events.iter().any(|e| matches!(e, Event::TextDelta(t) if t == "hi")));
    assert_eq!(notices(&events).len(), 2);
}

#[tokio::test]
async fn zero_max_retries_sends_exactly_one_request() {
    let (origin, arrivals) = serve(vec![status(503)], COMPAT_OK).await;
    let (events, error) = run(&compat(&origin, fast(0))).await;
    assert_eq!(arrivals.lock().unwrap().len(), 1);
    assert!(matches!(error, Some(LlmError::Status { .. })));
    assert!(notices(&events).is_empty());
}

#[tokio::test]
async fn client_errors_are_not_retried() {
    for code in [400, 401, 403, 404] {
        let (origin, arrivals) = serve(vec![status(code)], COMPAT_OK).await;
        let (_, error) = run(&compat(&origin, fast(3))).await;
        assert_eq!(arrivals.lock().unwrap().len(), 1, "HTTP {code}");
        assert!(matches!(error, Some(LlmError::Status { status, .. }) if status.as_u16() == code));
    }
}

#[tokio::test]
async fn backoff_grows_and_is_capped_between_real_requests() {
    let policy = RetryPolicy {
        initial_backoff_ms: 30,
        multiplier: 2.0,
        max_backoff_ms: 60,
        ..fast(4)
    };
    let (origin, arrivals) = serve(vec![status(503)], COMPAT_OK).await;
    let (events, _) = run(&compat(&origin, policy)).await;
    // Announced delays: 30, 60, then capped at 60.
    assert_eq!(
        notices(&events).iter().map(|n| n.delay_ms).collect::<Vec<_>>(),
        [30, 60, 60, 60]
    );
    let times = arrivals.lock().unwrap().clone();
    let gaps: Vec<u128> = times.windows(2).map(|w| (w[1] - w[0]).as_millis()).collect();
    assert!(gaps[0] >= 30 && gaps[1] >= 60, "{gaps:?}");
    assert!(
        gaps.iter().all(|g| *g < 1_000),
        "waited far longer than the cap: {gaps:?}"
    );
}

#[tokio::test]
async fn retry_after_is_a_minimum_delay() {
    let (origin, arrivals) = serve(
        vec![
            Reply {
                status: 429,
                retry_after: Some("1"),
            },
            status(200),
        ],
        COMPAT_OK,
    )
    .await;
    let (events, error) = run(&compat(&origin, fast(2))).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(notices(&events)[0].delay_ms, 1_000);
    let times = arrivals.lock().unwrap().clone();
    assert!(times[1] - times[0] >= Duration::from_millis(1_000));
}

#[tokio::test]
async fn retry_after_can_be_ignored() {
    let (origin, _) = serve(
        vec![
            Reply {
                status: 429,
                retry_after: Some("30"),
            },
            status(200),
        ],
        COMPAT_OK,
    )
    .await;
    let policy = RetryPolicy {
        respect_retry_after: false,
        ..fast(2)
    };
    let started = Instant::now();
    let (events, error) = run(&compat(&origin, policy)).await;
    assert!(error.is_none());
    assert_eq!(notices(&events)[0].delay_ms, 5);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn retry_after_beyond_the_limit_gives_up_without_waiting() {
    let (origin, arrivals) = serve(
        vec![Reply {
            status: 429,
            retry_after: Some("120"),
        }],
        COMPAT_OK,
    )
    .await;
    let policy = RetryPolicy {
        max_retry_after_ms: 5_000,
        ..fast(3)
    };
    let started = Instant::now();
    let (events, error) = run(&compat(&origin, policy)).await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "must not sleep for Retry-After"
    );
    assert_eq!(arrivals.lock().unwrap().len(), 1);
    assert!(notices(&events).is_empty());
    assert!(matches!(error, Some(LlmError::Status { status, .. }) if status.as_u16() == 429));
}

#[tokio::test]
async fn network_errors_follow_retry_on_network_errors() {
    // Nothing listens on this port any more.
    let dead = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let (events, error) = run(&compat(&dead, fast(1))).await;
    assert!(matches!(error, Some(LlmError::Http(_))));
    let notices = notices(&events);
    assert_eq!(notices.len(), 1);
    assert!(notices.iter().all(|n| n.reason == "connection error"));

    let policy = RetryPolicy {
        retry_on_network_errors: false,
        ..fast(1)
    };
    let (events, error) = run(&compat(&dead, policy)).await;
    assert!(matches!(error, Some(LlmError::Http(_))));
    assert!(notices_empty(&events));
}

fn notices_empty(events: &[Event]) -> bool {
    notices(events).is_empty()
}

#[tokio::test]
async fn policy_resolver_applies_to_the_next_request_without_rebuilding() {
    let (origin, arrivals) = serve(vec![status(503)], COMPAT_OK).await;
    let shared = Arc::new(Mutex::new(fast(1)));
    let handle = shared.clone();
    let provider = OpenAiCompatibleProvider::new(format!("{origin}/v1/chat/completions"), None)
        .with_retry_policy_resolver(move || handle.lock().unwrap().clone());
    run(&provider).await;
    assert_eq!(arrivals.lock().unwrap().len(), 2);
    shared.lock().unwrap().max_retries = 3;
    run(&provider).await;
    assert_eq!(arrivals.lock().unwrap().len(), 2 + 4);
    shared.lock().unwrap().max_retries = 0;
    run(&provider).await;
    assert_eq!(arrivals.lock().unwrap().len(), 2 + 4 + 1);
}

#[tokio::test]
async fn anthropic_and_responses_providers_use_the_policy_too() {
    let (origin, arrivals) = serve(vec![status(529)], "").await;
    let anthropic = AnthropicProvider::with_endpoint("k", format!("{origin}/v1/messages")).with_retry_policy(fast(2));
    let (events, error) = run(&anthropic).await;
    assert_eq!(arrivals.lock().unwrap().len(), 3);
    assert!(error.is_some());
    assert_eq!(notices(&events).len(), 2);

    let (origin, arrivals) = serve(vec![status(502)], "").await;
    let responses =
        OpenAiResponsesProvider::with_endpoint("k", format!("{origin}/v1/responses")).with_retry_policy(fast(1));
    let (_, error) = run(&responses).await;
    assert_eq!(arrivals.lock().unwrap().len(), 2);
    assert!(error.is_some());

    let (origin, arrivals) = serve(vec![status(400)], "").await;
    let responses =
        OpenAiResponsesProvider::with_endpoint("k", format!("{origin}/v1/responses")).with_retry_policy(fast(5));
    run(&responses).await;
    assert_eq!(arrivals.lock().unwrap().len(), 1);
}
