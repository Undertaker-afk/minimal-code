#![allow(dead_code)]

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use mc_agent::{
    Agent, AgentConfig, AgentEvent, MemoryLedger, RunSummary, Tool, ToolCtx, ToolRegistry, ToolResult, WritePaths,
    testing::{Script, ScriptedProvider},
};
use mc_core::PathKey;
use mc_llm::{ContentBlock, Message};
use serde_json::{Value, json};
use tokio::sync::mpsc;

pub type Fut = Pin<Box<dyn Future<Output = ToolResult> + Send>>;

pub fn fut(f: impl Future<Output = ToolResult> + Send + 'static) -> Fut {
    Box::pin(f)
}

#[derive(Clone, Copy)]
pub enum Kind {
    Read,
    /// Writes `args.path`.
    Write,
    Global,
    /// Neither read-only nor path-declaring.
    Plain,
}

pub struct FnTool {
    name: &'static str,
    kind: Kind,
    f: Arc<dyn Fn(Value, ToolCtx) -> Fut + Send + Sync>,
}

#[async_trait]
impl Tool for FnTool {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "test tool"
    }
    fn schema(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn parallel_safe(&self) -> bool {
        matches!(self.kind, Kind::Read)
    }
    fn write_paths(&self, args: &Value) -> WritePaths {
        match self.kind {
            Kind::Write => WritePaths::Paths(vec![PathKey(args["path"].as_str().unwrap_or("?").to_owned())]),
            Kind::Global => WritePaths::Global,
            _ => WritePaths::None,
        }
    }
    async fn execute(&self, args: Value, ctx: ToolCtx) -> ToolResult {
        (self.f)(args, ctx).await
    }
}

pub fn tool(
    name: &'static str,
    kind: Kind,
    f: impl Fn(Value, ToolCtx) -> Fut + Send + Sync + 'static,
) -> Arc<dyn Tool> {
    Arc::new(FnTool {
        name,
        kind,
        f: Arc::new(f),
    })
}

/// A read tool that echoes `ok:<args.p>` and counts executions.
pub fn echo_read(name: &'static str, count: Arc<Mutex<u32>>) -> Arc<dyn Tool> {
    tool(name, Kind::Read, move |args, _| {
        let count = Arc::clone(&count);
        fut(async move {
            *count.lock().unwrap() += 1;
            ToolResult::ok(format!("ok:{}", args["p"].as_str().unwrap_or("")))
        })
    })
}

pub struct Rig {
    pub agent: Agent,
    pub provider: Arc<ScriptedProvider>,
    pub ledger: Arc<MemoryLedger>,
}

pub fn rig(scripts: Vec<Script>, tools: Vec<Arc<dyn Tool>>, tweak: impl FnOnce(&mut AgentConfig)) -> Rig {
    let provider = ScriptedProvider::new(scripts.into_iter().map(Script::build).collect());
    let mut registry = ToolRegistry::new();
    for t in tools {
        registry.register(t).unwrap();
    }
    let mut cfg = AgentConfig::new("test-model", "SYS");
    tweak(&mut cfg);
    let ledger = Arc::new(MemoryLedger::new());
    let agent = Agent::new(provider.clone(), registry, cfg, ledger.clone()).unwrap();
    Rig {
        agent,
        provider,
        ledger,
    }
}

/// Runs `input`, feeding every event to `on_event` as it arrives (so tests can steer/cancel mid-run).
pub async fn run_with(
    agent: &mut Agent,
    input: &str,
    mut on_event: impl FnMut(&AgentEvent),
) -> (RunSummary, Vec<AgentEvent>) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let consumer = async {
        let mut all = Vec::new();
        while let Some(ev) = rx.recv().await {
            on_event(&ev);
            let done = matches!(ev, AgentEvent::Finished(_));
            all.push(ev);
            if done {
                break;
            }
        }
        all
    };
    tokio::join!(agent.run(input, &tx), consumer)
}

pub async fn run(agent: &mut Agent, input: &str) -> (RunSummary, Vec<AgentEvent>) {
    run_with(agent, input, |_| {}).await
}

/// Text of every tool-result block in the `n`-th (0-based) message of a request, in order.
pub fn result_texts(messages: &[Message], n: usize) -> Vec<String> {
    match &messages[n] {
        Message::ToolResults { results, .. } => results.iter().map(|r| r.content.clone()).collect(),
        Message::User { content } => content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Opaque(o) if o.value["type"] == "tool_result" => {
                    Some(o.value["content"].as_str().unwrap().to_owned())
                }
                _ => None,
            })
            .collect(),
        other => panic!("message {n} is not a tool-result message: {other:?}"),
    }
}

pub fn texts(events: &[AgentEvent], id: &str) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolResult { id: i, text, .. } if i == id => Some(text.clone()),
            _ => None,
        })
        .collect()
}
