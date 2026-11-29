//! Offline coverage for typed attachment submission through the session facade: a scripted provider with an
//! explicit vision capability, a real workspace, no network.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use mc_agent::{
    AgentEvent,
    testing::{Script, ScriptedProvider},
};
use mc_llm::{Caps, ContentBlock, Message, StopReason};
use mc_runtime::{
    AttachmentError, AttachmentLimits, Capability, HostConfig, MemorySnapshotStore, QueuedInput, Session, SessionError,
    SessionEvent, SessionEvents, SessionOptions, SessionSnapshotStore, UserInput,
};
use mc_tokens::ModelRegistry;
use tokio::{runtime::Runtime, sync::mpsc::error::TryRecvError};

const REGISTRY: &str = "[models.mock]\nprovider = \"mock\"\n";
const WAIT: Duration = Duration::from_secs(20);

struct Harness {
    // Kept alive for the lifetime of the session and the temporary workspace.
    _rt: Runtime,
    session: Session,
    events: SessionEvents,
    provider: Arc<ScriptedProvider>,
    _dir: tempfile::TempDir,
}

fn harness(vision: bool, scripts: Vec<Script>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("note.txt"), "hello from disk").unwrap();
    let provider = ScriptedProvider::with_caps(
        Caps {
            vision,
            ..Caps::default()
        },
        scripts.into_iter().map(Script::build).collect(),
    );
    let built = provider.clone();
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(built.clone()));
    let rt = Runtime::new().unwrap();
    let (session, events) = rt.block_on(Session::open(config, rt.handle().clone())).unwrap();
    Harness {
        _rt: rt,
        session,
        events,
        provider,
        _dir: dir,
    }
}

fn done() -> Script {
    Script::new().text("done").stop(StopReason::EndTurn)
}

fn png() -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&2u32.to_be_bytes());
    bytes.extend_from_slice(&3u32.to_be_bytes());
    bytes
}

impl Harness {
    fn wait_finish(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            match self.events.try_recv() {
                Ok(SessionEvent::Agent {
                    event: AgentEvent::Finished(_),
                    ..
                }) => return,
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out waiting for the run");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryRecvError::Disconnected) => panic!("session closed before the run finished"),
            }
        }
    }

    fn user_content(&self) -> Vec<ContentBlock> {
        let requests = self.provider.requests();
        let Some(request) = requests.first() else {
            panic!("provider received no request");
        };
        let Some(Message::User { content }) = request.messages.first() else {
            panic!("first message is not a user turn: {:?}", request.messages);
        };
        content.clone()
    }
}

#[test]
fn text_and_workspace_file_attachments_reach_the_request() {
    let mut h = harness(true, vec![done()]);
    h.session
        .submit(vec![
            UserInput::Text("summarize".into()),
            UserInput::File {
                path: "note.txt".into(),
            },
        ])
        .unwrap();
    h.wait_finish();
    let content = h.user_content();
    let text = match &content[0] {
        ContentBlock::Text(text) => text.as_str(),
        other => panic!("expected text first, got {other:?}"),
    };
    assert!(text.contains("summarize"));
    assert!(text.contains("[attached file: note.txt]\nhello from disk"));
    assert_eq!(content.len(), 1);
}

#[test]
fn image_attachment_reaches_the_request_as_an_image_block() {
    let mut h = harness(true, vec![done()]);
    h.session
        .submit(vec![
            UserInput::Text("describe".into()),
            UserInput::ImageBytes {
                name: "shot.png".into(),
                bytes: png(),
            },
        ])
        .unwrap();
    h.wait_finish();
    let content = h.user_content();
    assert_eq!(content.len(), 2);
    assert!(matches!(&content[1], ContentBlock::Image { media_type, data }
        if media_type == "image/png" && !data.is_empty()));
}

#[test]
fn image_file_reference_is_resolved_through_workspace_policy() {
    let mut h = harness(true, vec![done()]);
    std::fs::write(h._dir.path().join("pixel.png"), png()).unwrap();
    h.session
        .submit(vec![UserInput::Image {
            path: "pixel.png".into(),
        }])
        .unwrap();
    h.wait_finish();
    let content = h.user_content();
    assert!(
        content
            .iter()
            .any(|block| matches!(block, ContentBlock::Image { media_type, .. } if media_type == "image/png"))
    );
}

#[test]
fn missing_vision_is_a_typed_error_and_no_run_starts() {
    let mut h = harness(false, vec![done()]);
    let error = h
        .session
        .submit(vec![UserInput::ImageBytes {
            name: "shot.png".into(),
            bytes: png(),
        }])
        .unwrap_err();
    assert_eq!(
        error,
        SessionError::Attachment(AttachmentError::Unsupported {
            capability: Capability::Vision,
            model: "mock".into(),
        })
    );
    assert!(h.session.info().running.is_none());
    assert!(h.provider.requests().is_empty());
    assert!(matches!(h.events.try_recv(), Err(TryRecvError::Empty)));
}

#[test]
fn oversized_file_is_refused_before_dispatch() {
    let h = harness(true, vec![done()]);
    let limits = AttachmentLimits {
        max_file_bytes: 4,
        ..AttachmentLimits::default()
    };
    let error = h
        .session
        .submit_with_limits(
            vec![UserInput::File {
                path: "note.txt".into(),
            }],
            limits,
        )
        .unwrap_err();
    assert_eq!(
        error,
        SessionError::Attachment(AttachmentError::FileTooLarge {
            path: "note.txt".into(),
            actual: 15,
            limit: 4,
        })
    );
    assert!(h.provider.requests().is_empty());
    assert!(h.session.info().running.is_none());
}

#[test]
fn invalid_attachment_is_rejected_at_queue_time_and_nothing_is_queued() {
    let mut h = harness(false, vec![done()]);
    let error = h
        .session
        .queue_inputs(vec![UserInput::ImageBytes {
            name: "shot.png".into(),
            bytes: png(),
        }])
        .unwrap_err();
    assert_eq!(
        error,
        SessionError::Attachment(AttachmentError::Unsupported {
            capability: Capability::Vision,
            model: "mock".into(),
        })
    );
    assert!(h.session.queued().is_empty());
    assert!(h.session.info().running.is_none());
    assert!(h.provider.requests().is_empty());
    assert!(matches!(h.events.try_recv(), Err(TryRecvError::Empty)));

    let h = harness(true, vec![done()]);
    let error = h
        .session
        .queue_inputs_with_limits(
            vec![UserInput::File {
                path: "note.txt".into(),
            }],
            AttachmentLimits {
                max_file_bytes: 4,
                ..AttachmentLimits::default()
            },
        )
        .unwrap_err();
    assert!(matches!(
        error,
        SessionError::Attachment(AttachmentError::FileTooLarge { limit: 4, .. })
    ));
    assert!(h.session.queued().is_empty());
    assert!(h.session.info().running.is_none());
}

#[test]
fn text_only_queue_stays_plain_text() {
    let mut h = harness(true, vec![done(), done()]);
    h.session.hold_queue().unwrap();
    h.session.prompt("one").unwrap();
    let id = h.session.queue("follow up").unwrap();
    let queued = h.session.queued();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].id, id);
    assert!(queued[0].inputs.is_empty());
    assert_eq!(queued[0].text, "follow up");
    h.wait_finish();
    assert_eq!(h.session.queued().len(), 1, "a held queue does not start on its own");
    h.session.release_queue().unwrap();
    h.wait_finish();
    let requests = h.provider.requests();
    assert_eq!(requests.len(), 2);
    let Some(Message::User { content }) = requests[1].messages.last() else {
        panic!("queued turn is not a user message: {:?}", requests[1].messages);
    };
    assert_eq!(content, &vec![ContentBlock::Text("follow up".into())]);
}

#[test]
fn queued_attachments_round_trip_through_snapshot_and_resume() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("note.txt"), "hello from disk").unwrap();
    std::fs::write(dir.path().join("pixel.png"), png()).unwrap();
    let pasted = png();
    let open_provider = ScriptedProvider::with_caps(
        Caps {
            vision: true,
            ..Caps::default()
        },
        Vec::new(),
    );
    let store = Arc::new(MemorySnapshotStore::new());
    let rt = Runtime::new().unwrap();
    let config = {
        let built = open_provider.clone();
        let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
        config.bare = true;
        config.providers = Arc::new(move |_| Ok(built.clone()));
        config
    };
    let (session, _events) = rt
        .block_on(Session::open_with(
            config,
            rt.handle().clone(),
            SessionOptions {
                id: Some("chat-q".into()),
                store: Some(store.clone()),
                title_generator: None,
            },
        ))
        .unwrap();
    session.hold_queue().unwrap();
    let id = session
        .queue_inputs(vec![
            UserInput::Text("summarize".into()),
            UserInput::File {
                path: "note.txt".into(),
            },
            UserInput::Image {
                path: "pixel.png".into(),
            },
            UserInput::ImageBytes {
                name: "shot.png".into(),
                bytes: pasted.clone(),
            },
        ])
        .unwrap();
    assert!(session.info().running.is_none(), "a held queue does not start");
    rt.block_on(session.flush_snapshots());
    rt.block_on(session.shutdown());

    let saved = store.load_snapshot("chat-q").unwrap().unwrap();
    assert_eq!(saved.queue.len(), 1);
    assert_eq!(saved.queue[0].id, id);
    let json = serde_json::to_string(&saved.queue[0]).unwrap();
    assert!(json.contains("note.txt") && json.contains("pixel.png"), "{json}");
    assert!(!json.contains("hello from disk"), "file bytes stay on disk: {json}");
    assert!(json.contains("\"bytes\":["), "pasted images are raw bytes: {json}");
    assert!(!json.contains("iVBOR"), "png base64 is not stored: {json}");
    assert!(saved.queue[0].inputs.iter().any(|input| matches!(
        input,
        QueuedInput::File { path } if path == "note.txt"
    )));
    assert!(saved.queue[0].inputs.iter().any(|input| matches!(
        input,
        QueuedInput::ImageBytes { name, bytes } if name == "shot.png" && *bytes == pasted
    )));

    let provider = ScriptedProvider::with_caps(
        Caps {
            vision: true,
            ..Caps::default()
        },
        vec![done().build()],
    );
    let built = provider.clone();
    let mut config = HostConfig::new(dir.path(), ModelRegistry::from_toml_str(REGISTRY).unwrap(), "mock");
    config.bare = true;
    config.providers = Arc::new(move |_| Ok(built.clone()));
    let (session, mut events) = rt
        .block_on(Session::resume(config, rt.handle().clone(), saved, Some(store)))
        .unwrap();
    let run = session.release_queue().unwrap().unwrap();
    let deadline = Instant::now() + WAIT;
    loop {
        match events.try_recv() {
            Ok(SessionEvent::Agent {
                event: mc_agent::AgentEvent::Finished(_),
                ..
            }) => break,
            Ok(_) => {}
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "timed out waiting for the resumed queue");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryRecvError::Disconnected) => panic!("session closed before the queued run finished"),
        }
    }
    assert_eq!(session.info().running, None);
    let requests = provider.requests();
    let Some(request) = requests.first() else {
        panic!("provider received no request for run {run}");
    };
    let Some(Message::User { content }) = request.messages.last() else {
        panic!("queued turn is not a user message: {:?}", request.messages);
    };
    let text = match &content[0] {
        ContentBlock::Text(text) => text.as_str(),
        other => panic!("expected text first, got {other:?}"),
    };
    assert!(text.contains("summarize"), "{text}");
    assert!(text.contains("[attached file: note.txt]\nhello from disk"), "{text}");
    assert_eq!(content.len(), 3, "{content:?}");
    assert!(content.iter().skip(1).all(|block| matches!(
        block,
        ContentBlock::Image { media_type, data } if media_type == "image/png" && !data.is_empty()
    )));
    rt.block_on(session.shutdown());
}

#[test]
fn a_queued_file_that_disappears_is_rejected_when_it_would_start() {
    let mut h = harness(true, vec![done()]);
    h.session.hold_queue().unwrap();
    std::fs::write(h._dir.path().join("gone.txt"), "temp").unwrap();
    h.session
        .queue_inputs(vec![UserInput::File {
            path: "gone.txt".into(),
        }])
        .unwrap();
    std::fs::remove_file(h._dir.path().join("gone.txt")).unwrap();
    assert_eq!(h.session.release_queue().unwrap(), None);
    assert!(h.session.queued().is_empty());
    assert!(h.session.info().running.is_none());
    assert!(h.provider.requests().is_empty());
    let mut saw = false;
    while let Ok(event) = h.events.try_recv() {
        if matches!(event, SessionEvent::QueueRejected { .. }) {
            saw = true;
        }
    }
    assert!(saw, "the disappeared file is a typed queue rejection");
}

#[test]
fn a_second_attachment_run_is_busy_until_the_first_finishes() {
    let mut h = harness(
        true,
        vec![
            Script::new()
                .delay(Duration::from_millis(150))
                .text("first")
                .stop(StopReason::EndTurn),
            done(),
        ],
    );
    h.session.submit(vec![UserInput::Text("one".into())]).unwrap();
    assert_eq!(
        h.session.submit(vec![UserInput::Text("two".into())]),
        Err(SessionError::Busy)
    );
    h.wait_finish();
    h.session.submit(vec![UserInput::Text("two".into())]).unwrap();
    h.wait_finish();
    assert_eq!(h.provider.requests().len(), 2);
}
