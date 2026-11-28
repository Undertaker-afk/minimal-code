//! Offline coverage for B8 chat titles: a scripted provider, real workspace, no network.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use mc_agent::{
    AgentEvent,
    testing::{Script, ScriptedProvider},
};
use mc_llm::StopReason;
use mc_runtime::{HostConfig, Session, SessionEvent, SessionEvents, SessionOptions, TitleGenerator, title_from_prompt};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock-a]\nprovider = \"prov-a\"\n";
const WAIT: Duration = Duration::from_secs(10);
const PROMPT: &str = "Write a haiku about rain\nand a second line";

struct Harness {
    // Keeps the runtime (and the session's detached tasks) alive for the test.
    _rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
}

fn harness(scripts: Vec<Script>, title_model: Option<&str>, generator: Option<Arc<dyn TitleGenerator>>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock-a");
    config.bare = true;
    config.title_model = title_model.map(str::to_owned);
    let provider_for_factory = provider.clone();
    config.providers = Arc::new(move |_| Ok(provider_for_factory.clone()));
    let rt = Runtime::new().unwrap();
    let options = SessionOptions {
        title_generator: generator,
        ..Default::default()
    };
    let (session, events) = rt
        .block_on(Session::open_with(config, rt.handle().clone(), options))
        .unwrap();
    Harness {
        _rt: rt,
        session,
        events,
        provider,
    }
}

fn done(text: &str) -> Script {
    Script::new().text(text).stop(StopReason::EndTurn)
}

impl Harness {
    fn until(&mut self, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => {
                    let hit = pred(&event);
                    seen.push(event);
                    if hit {
                        return seen;
                    }
                }
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out; saw {seen:#?}");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryRecvError::Disconnected) => panic!("event stream closed; saw {seen:#?}"),
            }
        }
    }

    fn finish(&mut self) {
        self.until(|event| {
            matches!(
                event,
                SessionEvent::Agent {
                    event: AgentEvent::Finished(_),
                    ..
                }
            )
        });
    }

    fn titled(&mut self) -> String {
        let seen = self.until(|event| matches!(event, SessionEvent::ChatTitled { .. }));
        let Some(SessionEvent::ChatTitled { chat_id, title }) = seen.last().cloned() else {
            unreachable!()
        };
        assert_eq!(chat_id, self.session.id());
        title
    }

    fn drain(&mut self) -> Vec<SessionEvent> {
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }
}

struct FailingTitle;

#[async_trait]
impl TitleGenerator for FailingTitle {
    async fn generate(&self, _prompt: &str, _reply: &str) -> Option<String> {
        None
    }
}

struct CustomTitle;

#[async_trait]
impl TitleGenerator for CustomTitle {
    async fn generate(&self, _prompt: &str, _reply: &str) -> Option<String> {
        Some("Custom title".into())
    }
}

#[test]
fn fallback_title_is_local_and_only_emitted_for_the_first_turn() {
    let mut h = harness(vec![done("first answer"), done("second answer")], None, None);
    h.session.prompt(PROMPT).unwrap();
    h.finish();
    assert_eq!(h.titled(), "Write a haiku about rain");
    assert_eq!(h.provider.requests().len(), 1, "no title model means no provider call");

    h.session.prompt("A follow-up prompt").unwrap();
    h.finish();
    assert!(
        !h.drain()
            .iter()
            .any(|event| matches!(event, SessionEvent::ChatTitled { .. })),
        "only the first finished turn names the chat"
    );
    assert_eq!(h.provider.requests().len(), 2);
}

#[test]
fn configured_title_model_names_the_chat() {
    let mut h = harness(vec![done("The answer"), done("A fine title")], Some("mock-a"), None);
    h.session.prompt(PROMPT).unwrap();
    h.finish();
    assert_eq!(h.titled(), "A fine title");

    let requests = h.provider.requests();
    assert_eq!(requests.len(), 2);
    let title_request = &requests[1];
    assert_eq!(title_request.model, "mock-a");
    assert!(title_request.tools.is_empty());
    assert!(title_request.max_tokens <= 64);
    let system = title_request
        .system
        .iter()
        .filter_map(|block| match block {
            mc_llm::ContentBlock::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(system.to_lowercase().contains("title"));
    let Some(mc_llm::Message::User { content }) = title_request.messages.first() else {
        panic!("title request has no user message");
    };
    let body = content
        .iter()
        .filter_map(|block| match block {
            mc_llm::ContentBlock::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(body.contains("Write a haiku about rain"));
    assert!(body.contains("The answer"));
}

#[test]
fn failed_title_model_keeps_the_prompt_fallback() {
    let mut h = harness(
        vec![done("The answer"), Script::new().fail("provider down")],
        Some("mock-a"),
        None,
    );
    h.session.prompt(PROMPT).unwrap();
    h.finish();
    assert_eq!(h.titled(), title_from_prompt(PROMPT));
}

#[test]
fn custom_generator_failure_and_success_are_respected() {
    let mut failing = harness(vec![done("The answer")], None, Some(Arc::new(FailingTitle)));
    failing.session.prompt(PROMPT).unwrap();
    failing.finish();
    assert_eq!(failing.titled(), title_from_prompt(PROMPT));

    let mut custom = harness(vec![done("The answer")], None, Some(Arc::new(CustomTitle)));
    custom.session.prompt(PROMPT).unwrap();
    custom.finish();
    assert_eq!(custom.titled(), "Custom title");
    assert_eq!(custom.provider.requests().len(), 1);
}

#[test]
fn title_event_does_not_block_the_run() {
    // A slow title model must not delay Finished or the next prompt.
    struct SlowTitle;

    #[async_trait]
    impl TitleGenerator for SlowTitle {
        async fn generate(&self, _prompt: &str, _reply: &str) -> Option<String> {
            tokio::time::sleep(Duration::from_secs(2)).await;
            Some("Later".into())
        }
    }

    let mut h = harness(vec![done("first"), done("second")], None, Some(Arc::new(SlowTitle)));
    h.session.prompt("one").unwrap();
    h.finish();
    h.session.prompt("two").unwrap();
    h.finish();
    assert!(
        h.drain()
            .iter()
            .all(|event| !matches!(event, SessionEvent::ChatTitled { .. }))
    );
}
