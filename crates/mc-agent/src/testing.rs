//! A scripted [`Provider`] for tests: no network, fully deterministic.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::stream::{self, BoxStream, StreamExt};
use mc_llm::{Caps, Event, LlmError, Provider, Request, StopReason, Usage};

/// One step of a scripted response stream.
#[derive(Clone, Debug)]
pub enum Step {
    Event(Event),
    /// The stream yields an error here.
    Fail(String),
    /// The stream stalls forever (until it is dropped).
    Hang,
    Delay(Duration),
}

/// Builds the stream of one response.
#[derive(Clone, Debug, Default)]
pub struct Script {
    steps: Vec<Step>,
}

impl Script {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(mut self, text: &str) -> Self {
        self.steps.push(Step::Event(Event::TextDelta(text.to_owned())));
        self
    }

    /// A complete tool call; the argument JSON is split in two deltas like a real stream.
    pub fn call(mut self, id: &str, name: &str, args: &str) -> Self {
        let mid = args.len() / 2;
        let mid = (0..=mid).rev().find(|i| args.is_char_boundary(*i)).unwrap_or(0);
        self = self.call_start(id, name);
        self.steps.push(Step::Event(Event::ToolArgsDelta {
            id: id.to_owned(),
            delta: args[..mid].to_owned(),
        }));
        self.steps.push(Step::Event(Event::ToolArgsDelta {
            id: id.to_owned(),
            delta: args[mid..].to_owned(),
        }));
        self.steps.push(Step::Event(Event::ToolCallEnd {
            id: id.to_owned(),
            arguments: serde_json::from_str(args).unwrap_or(serde_json::Value::Null),
            recovered: false,
        }));
        self
    }

    pub fn call_start(mut self, id: &str, name: &str) -> Self {
        self.steps.push(Step::Event(Event::ToolCallStart {
            id: id.to_owned(),
            name: name.to_owned(),
        }));
        self
    }

    pub fn args_delta(mut self, id: &str, delta: &str) -> Self {
        self.steps.push(Step::Event(Event::ToolArgsDelta {
            id: id.to_owned(),
            delta: delta.to_owned(),
        }));
        self
    }

    pub fn usage(mut self, input: u32, output: u32) -> Self {
        self.steps.push(Step::Event(Event::Usage(Usage {
            input,
            cache_write: 0,
            cache_read: 0,
            output,
            reasoning: 0,
        })));
        self
    }

    pub fn stop(mut self, reason: StopReason) -> Self {
        self.steps.push(Step::Event(Event::Stop(reason)));
        self
    }

    pub fn fail(mut self, message: &str) -> Self {
        self.steps.push(Step::Fail(message.to_owned()));
        self
    }

    pub fn hang(mut self) -> Self {
        self.steps.push(Step::Hang);
        self
    }

    pub fn delay(mut self, d: Duration) -> Self {
        self.steps.push(Step::Delay(d));
        self
    }

    pub fn event(mut self, event: Event) -> Self {
        self.steps.push(Step::Event(event));
        self
    }

    pub fn build(self) -> Vec<Step> {
        self.steps
    }
}

/// Replays one script per request and records every request it receives.
pub struct ScriptedProvider {
    caps: Caps,
    scripts: Mutex<VecDeque<Vec<Step>>>,
    requests: Mutex<Vec<Request>>,
}

impl ScriptedProvider {
    pub fn new(scripts: Vec<Vec<Step>>) -> Arc<Self> {
        Self::with_caps(Caps::default(), scripts)
    }

    /// Like [`new`](Self::new) with explicit provider capabilities, for tests that exercise capability gates.
    pub fn with_caps(caps: Caps, scripts: Vec<Vec<Step>>) -> Arc<Self> {
        Arc::new(Self {
            caps,
            scripts: Mutex::new(scripts.into()),
            requests: Mutex::new(Vec::new()),
        })
    }

    /// Every request received so far, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// Scripts not yet consumed.
    pub fn remaining(&self) -> usize {
        self.scripts.lock().map(|s| s.len()).unwrap_or(0)
    }
}

impl Provider for ScriptedProvider {
    fn caps(&self, _model: &mc_llm::ModelId) -> &Caps {
        &self.caps
    }

    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>> {
        if let Ok(mut r) = self.requests.lock() {
            r.push(req);
        }
        let steps = self.scripts.lock().ok().and_then(|mut s| s.pop_front());
        let Some(steps) = steps else {
            return stream::once(async { Err(LlmError::Decode("script exhausted".into())) }).boxed();
        };
        stream::unfold(steps.into_iter(), |mut it| async move {
            // Yield like a real network stream so event consumers interleave with the loop.
            tokio::task::yield_now().await;
            loop {
                match it.next()? {
                    Step::Event(e) => return Some((Ok(e), it)),
                    Step::Fail(m) => return Some((Err(LlmError::Decode(m)), it)),
                    Step::Delay(d) => tokio::time::sleep(d).await,
                    Step::Hang => std::future::pending::<()>().await,
                }
            }
        })
        .boxed()
    }
}
