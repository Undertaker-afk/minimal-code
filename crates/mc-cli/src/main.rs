use std::{
    env,
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use mc_agent::{
    Agent, AgentConfig, AgentEvent, Budget, FinishReason, NullLedger, Tool, ToolCtx, ToolRegistry, ToolResult,
};
use mc_edit::{EditCtx, PatchInput, apply as apply_patch};
use mc_fs::WorkspaceFs;
use mc_llm::{AnthropicProvider, OpenAiCompatibleProvider, OpenAiResponsesProvider, Provider};
use mc_store::{CallId, Store};
use mc_tokens::{ModelRegistry, ModelSpec};
use mc_tools::{RunApproval, RunTool, SyntaxOutline, ToolContext, read, search, write};
use serde_json::{Value, json};

#[derive(Debug)]
struct Args {
    task: Option<String>,
    tui: bool,
    json: bool,
    model: Option<String>,
    models: PathBuf,
    max_usd: Option<f64>,
    bare: bool,
    run_commands: Vec<String>,
}

fn args() -> Result<Args, String> {
    let mut task = None;
    let mut interactive = false;
    let mut tui = false;
    let mut json = false;
    let mut model = None;
    let mut models = PathBuf::from("models.toml");
    let mut max_usd = None;
    let mut bare = false;
    let mut run_commands = Vec::new();
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-p" | "--prompt" => task = Some(it.next().ok_or("-p requires a task")?),
            "--json" => json = true,
            "-i" | "--interactive" => interactive = true,
            "--tui" => tui = true,
            "--model" => model = Some(it.next().ok_or("--model requires a model id")?),
            "--models" => models = PathBuf::from(it.next().ok_or("--models requires a path")?),
            "--max-usd" => {
                max_usd = Some(
                    it.next()
                        .ok_or("--max-usd requires a number")?
                        .parse()
                        .map_err(|_| "invalid --max-usd")?,
                )
            }
            "--bare" => bare = true,
            "--allow-run" => {
                let command = it.next().ok_or("--allow-run requires an exact command")?;
                if command.trim().is_empty() {
                    return Err("--allow-run requires a non-empty command".into());
                }
                run_commands.push(command);
            }
            "-h" | "--help" => {
                return Err(
                    "usage: mc (-p <task> | --interactive | --tui) [--json] [--model ID] [--models FILE] [--max-usd USD] [--bare] [--allow-run COMMAND]...".into(),
                );
            }
            x if x.starts_with('-') => return Err(format!("unknown option: {x}")),
            x => {
                if task.replace(x.to_owned()).is_some() {
                    return Err("provide one task with -p or as a positional argument".into());
                }
            }
        }
    }
    if tui && (interactive || json || task.is_some()) {
        return Err("--tui requires its own terminal mode".into());
    }
    match (interactive || tui, task.is_some()) {
        (false, false) => return Err("missing task; use mc -p <task> or mc --interactive".into()),
        (true, true) => return Err("choose either a prompt or --interactive".into()),
        _ => {}
    }
    Ok(Args {
        task,
        tui,
        json,
        model,
        models,
        max_usd,
        bare,
        run_commands,
    })
}

fn provider(spec: &ModelSpec) -> Result<Arc<dyn Provider>, String> {
    let opencode = opencode_provider(&spec.provider);
    let endpoint_env = match spec.provider.as_str() {
        "anthropic" => "MC_ANTHROPIC_BASE_URL",
        "openai" => "MC_OPENAI_BASE_URL",
        _ => "MC_BASE_URL",
    };
    let endpoint = env::var(endpoint_env)
        .ok()
        .or_else(|| opencode.as_ref().and_then(|p| p.0.clone()));
    let key = env::var("MC_API_KEY")
        .ok()
        .or_else(|| match spec.provider.as_str() {
            "anthropic" => env::var("ANTHROPIC_API_KEY").ok(),
            "openai" => env::var("OPENAI_API_KEY").ok(),
            _ => env::var("TNT_FLO_API_KEY").ok(),
        })
        .or_else(|| opencode.and_then(|p| p.1));
    let missing = || {
        format!(
            "provider `{}` needs an API key (set MC_API_KEY or the provider-specific key variable)",
            spec.provider
        )
    };
    match spec.provider.as_str() {
        "anthropic" => {
            let key = key.ok_or_else(missing)?;
            let p = match endpoint {
                Some(u) => AnthropicProvider::with_endpoint(key, u),
                None => AnthropicProvider::new(key),
            };
            Ok(Arc::new(p) as Arc<dyn Provider>)
        }
        "openai" => {
            let key = key.ok_or_else(missing)?;
            let p = match endpoint {
                Some(u) => OpenAiResponsesProvider::with_endpoint(key, u),
                None => OpenAiResponsesProvider::new(key),
            };
            Ok(Arc::new(p) as Arc<dyn Provider>)
        }
        _ => {
            let url = endpoint
                .or_else(|| env::var("OPENAI_BASE_URL").ok())
                .ok_or_else(|| format!("provider `{}` needs MC_BASE_URL", spec.provider))?;
            Ok(Arc::new(OpenAiCompatibleProvider::new(chat_endpoint(&url), key)))
        }
    }
}

fn chat_endpoint(url: &str) -> String {
    let base = url.trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        url.to_owned()
    }
}

/// Reads provider options from the OpenCode config used by the project's tnt-flo benchmarks.
/// Secret values stay in memory and are never formatted into errors or logs.
fn opencode_provider(name: &str) -> Option<(Option<String>, Option<String>)> {
    let home = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME"))?;
    let path = PathBuf::from(home)
        .join(".config")
        .join("opencode")
        .join("opencode.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let options = value.get("provider")?.get(name)?.get("options")?;
    Some((
        options.get("baseURL").and_then(Value::as_str).map(str::to_owned),
        options.get("apiKey").and_then(Value::as_str).map(str::to_owned),
    ))
}

struct ApprovedCommands(Vec<String>);

impl RunApproval for ApprovedCommands {
    fn approve(&self, command: &str, _cwd: &Path) -> bool {
        self.0.iter().any(|approved| approved == command)
    }
}

struct WorkspaceTool {
    name: &'static str,
    ctx: Arc<Mutex<ToolContext>>,
    next_call: Arc<AtomicU64>,
}
#[async_trait]
impl Tool for WorkspaceTool {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        match self.name {
            "read" => "Read files and ranges from the workspace.",
            "search" => "Search workspace files and return edit-ready lines.",
            "write" => "Create or overwrite a workspace file after it has been read.",
            _ => "Apply a LinePatch edit to workspace files.",
        }
    }
    fn schema(&self) -> Value {
        match self.name {
            "read" => json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
            "search" => {
                json!({"type":"object","properties":{"pattern":{"type":"string"},"path":{"type":"string"},"opts":{"type":"string"}},"required":["pattern"]})
            }
            "write" => {
                json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]})
            }
            _ => json!({"type":"object","properties":{"input":{"type":"string"}},"required":["input"]}),
        }
    }
    fn parallel_safe(&self) -> bool {
        self.name == "read" || self.name == "search"
    }
    async fn execute(&self, args: Value, call: ToolCtx) -> ToolResult {
        let Ok(mut ctx) = self.ctx.lock() else {
            return ToolResult::error("workspace tool lock poisoned");
        };
        let call_id = self.next_call.fetch_add(1, Ordering::Relaxed) + 1;
        let arg_json = args.to_string();
        let output = match self.name {
            "read" => {
                ctx.turn = call.turn;
                read(&mut ctx, &arg_json)
            }
            "search" => {
                ctx.turn = call.turn;
                search(&mut ctx, &arg_json)
            }
            "write" => {
                ctx.turn = call.turn;
                ctx.call_id = call_id;
                write(&mut ctx, &arg_json)
            }
            _ => {
                let mc_tools::ToolContext { fs, store, .. } = &mut *ctx;
                let mut edit = EditCtx::new(fs, store, CallId(call_id));
                let input = args.get("input").and_then(Value::as_str).unwrap_or("");
                let result = apply_patch(&mut edit, PatchInput::Text(input));
                let is_error = !result.is_ok();
                mc_tools::ToolOutput {
                    text: result.text,
                    is_error,
                    seen: Vec::new(),
                }
            }
        };
        if output.is_error {
            ToolResult::error(output.text)
        } else {
            ToolResult::ok(output.text)
        }
    }
}

fn emit(jsonl: bool, event: &AgentEvent) {
    if jsonl {
        let value = match event {
            AgentEvent::TextDelta(text) => json!({"type":"item.text.delta","text":text}),
            AgentEvent::ToolStarted { id, name } => json!({"type":"item.tool.started","id":id,"name":name}),
            AgentEvent::ToolRunning { id, name } => json!({"type":"item.tool.running","id":id,"name":name}),
            AgentEvent::ToolResult {
                id,
                name,
                text,
                is_error,
                ..
            } => json!({"type":"item.tool.result","id":id,"name":name,"text":text,"is_error":is_error}),
            AgentEvent::Usage { turn, usage, usd } => json!({"type":"turn.usage","turn":turn,"usage":usage,"usd":usd}),
            AgentEvent::Finished(summary) => {
                json!({"type":"turn.completed","usage":{"input":summary.usage.input,"cached":summary.usage.cache_read,"output":summary.usage.output,"reasoning":summary.usage.reasoning,"usd":summary.usd},"reason":format!("{:?}",summary.reason)})
            }
            AgentEvent::Error { message } => json!({"type":"error","message":message}),
            AgentEvent::Guard { kind, detail } => json!({"type":"item.guard","kind":kind,"detail":detail}),
            _ => return,
        };
        println!("{value}");
    } else {
        match event {
            AgentEvent::TextDelta(s) => {
                print!("{s}");
                let _ = io::stdout().flush();
            }
            AgentEvent::ToolStarted { name, .. } => eprintln!("Running {name}…"),
            AgentEvent::Error { message } => eprintln!("{message}"),
            AgentEvent::Finished(_) => println!(),
            _ => {}
        }
    }
}

async fn run(args: Args) -> Result<u8, String> {
    let registry = ModelRegistry::load(&args.models).map_err(|e| format!("models config: {e}"))?;
    let model = args
        .model
        .or_else(|| env::var("MC_MODEL").ok())
        .ok_or("select a model with --model or MC_MODEL")?;
    let spec = registry.require(&model).map_err(|e| e.to_string())?;
    let initial_provider = provider(spec)?;
    let instructions = if args.bare {
        None
    } else {
        ["AGENTS.md", "CLAUDE.md"]
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
    };
    let mut cfg = AgentConfig::from_registry(&registry, &model, instructions.clone()).map_err(|e| e.to_string())?;
    cfg.budget = Budget {
        max_usd: args.max_usd,
        ..Budget::default()
    };
    let root = env::current_dir().map_err(|e| e.to_string())?;
    let fs = WorkspaceFs::new(&root).map_err(|e| e.to_string())?;
    let mut tools_ctx = ToolContext::new(fs, Store::default());
    tools_ctx.outlines = Some(Box::new(SyntaxOutline::new()));
    let tools_ctx = Arc::new(Mutex::new(tools_ctx));
    let next_call = Arc::new(AtomicU64::new(0));
    let mut tools = ToolRegistry::new();
    if !args.run_commands.is_empty() {
        let run = RunTool::new(&root)
            .map_err(|e| e.to_string())?
            .with_approval(Arc::new(ApprovedCommands(args.run_commands)))
            .with_workspace(tools_ctx.clone());
        tools.register(Arc::new(run)).map_err(|e| e.to_string())?;
    }
    for name in ["read", "search", "edit", "write"] {
        tools
            .register(Arc::new(WorkspaceTool {
                name,
                ctx: tools_ctx.clone(),
                next_call: next_call.clone(),
            }))
            .map_err(|e| e.to_string())?;
    }
    let mut agent = Agent::new(initial_provider, tools, cfg, Arc::new(NullLedger)).map_err(|e| e.to_string())?;
    let switch_model = |agent: &mut Agent, id: &str| -> Result<(), String> {
        if agent.config().model == id {
            return Ok(());
        }
        let spec = registry.require(id).map_err(|e| e.to_string())?;
        let config = AgentConfig::from_registry(&registry, id, instructions.clone()).map_err(|e| e.to_string())?;
        agent.switch_model(provider(spec)?, config).map_err(|e| e.to_string())
    };
    if args.tui {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err("--tui requires an interactive terminal".into());
        }
        let models: Vec<_> = registry.models.keys().cloned().collect();
        let result = mc_tui::run_tui(
            agent,
            model,
            None,
            WorkspaceFs::new(&root).map_err(|e| e.to_string())?,
            &models,
            switch_model,
        )
        .await
        .map_err(|e| e.to_string())?;
        return Ok(result.summary.map_or(0, |summary| exit_code(summary.reason)));
    }
    let jsonl = args.json;
    if !jsonl {
        eprintln!("Using {} ({})", model, spec.provider);
    }
    println_if_json(jsonl, json!({"type":"thread.started"}));
    let fs = WorkspaceFs::new(&root).map_err(|e| e.to_string())?;
    let Some(task) = args.task else {
        let stdin = io::stdin();
        let show_prompt = !jsonl && stdin.is_terminal();
        let mut lines = stdin.lock().lines();
        let mut status = 0;
        let mut show_summary = false;
        loop {
            if show_prompt {
                eprint!("mc> ");
            }
            let Some(line) = lines.next() else {
                return Ok(status);
            };
            let line = line.map_err(|e| format!("read prompt: {e}"))?;
            match line.trim() {
                "" => {}
                "/quit" | "/exit" => return Ok(status),
                "/help" => eprintln!("{}", mc_tui::command_help()),
                "/model" => eprintln!(
                    "Current model: {}. Available: {}",
                    agent.config().model,
                    registry.models.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
                "/plan" => {
                    agent.set_plan_mode(true);
                    eprintln!("Plan mode");
                }
                "/build" => {
                    agent.set_plan_mode(false);
                    eprintln!("Build mode");
                }
                command if command.starts_with("/model ") => {
                    match switch_model(&mut agent, command["/model ".len()..].trim()) {
                        Ok(()) => eprintln!("Using {}", agent.config().model),
                        Err(error) => eprintln!("{error}"),
                    }
                }
                "/thinking" => {
                    show_summary = !show_summary;
                    eprintln!("Reasoning summaries: {}", if show_summary { "on" } else { "off" });
                }
                "/clear" if show_prompt => eprint!("\x1b[2J\x1b[H"),
                "/clear" => {}
                prompt if prompt.starts_with('/') => eprintln!("Unknown command. Use /help."),
                prompt => match mc_tui::prepare_prompt(prompt, &fs) {
                    Ok(prompt) => status = run_turn(&mut agent, prompt, jsonl, show_summary).await,
                    Err(error) => eprintln!("{error}"),
                },
            }
        }
    };
    Ok(run_turn(&mut agent, mc_tui::prepare_prompt(&task, &fs)?, jsonl, false).await)
}

async fn run_turn(agent: &mut Agent, task: String, jsonl: bool, show_summary: bool) -> u8 {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<AgentEvent>();
    println_if_json(jsonl, json!({"type":"turn.started"}));
    let execute = async {
        let summary = agent.run(task, &tx).await;
        drop(tx);
        summary
    };
    let render = async {
        let mut thinking = false;
        while let Some(event) = rx.recv().await {
            match &event {
                AgentEvent::Thinking | AgentEvent::ReasoningSummaryDelta(_) if !thinking => {
                    thinking = true;
                    if jsonl {
                        println_if_json(true, json!({"type":"reasoning.started"}));
                    } else {
                        eprintln!("Thinking...");
                    }
                }
                AgentEvent::TextDelta(_) | AgentEvent::ToolStarted { .. } | AgentEvent::Finished(_) if thinking => {
                    thinking = false;
                    println_if_json(jsonl, json!({"type":"reasoning.finished"}));
                }
                _ => {}
            }
            if show_summary && let AgentEvent::ReasoningSummaryDelta(delta) = &event {
                if jsonl {
                    println_if_json(true, json!({"type":"reasoning.summary.delta","text":delta}));
                } else {
                    eprintln!("Reasoning summary: {delta}");
                }
            }
            emit(jsonl, &event);
        }
    };
    let (summary, ()) = tokio::join!(execute, render);
    exit_code(summary.reason)
}

fn exit_code(reason: FinishReason) -> u8 {
    match reason {
        FinishReason::Done => 0,
        FinishReason::Budget(_) => 2,
        FinishReason::NeedsUser(_) => 3,
        _ => 1,
    }
}
fn println_if_json(jsonl: bool, value: Value) {
    if jsonl {
        println!("{value}");
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    match run(args).await {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_agent::{
        AgentEvent,
        testing::{Script, ScriptedProvider},
    };
    use mc_llm::StopReason;

    #[tokio::test]
    async fn scripted_provider_reads_file_then_finishes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("note.txt"), "hello from fixture\n").unwrap();
        let scripts = vec![
            Script::new()
                .call("c1", "read", r#"{"path":"note.txt"}"#)
                .stop(StopReason::ToolUse)
                .build(),
            Script::new().text("done").stop(StopReason::EndTurn).build(),
        ];
        let provider = ScriptedProvider::new(scripts);
        let fs = WorkspaceFs::new(dir.path()).unwrap();
        let ctx = Arc::new(Mutex::new(ToolContext::new(fs, Store::default())));
        let counter = Arc::new(AtomicU64::new(0));
        let mut registry = ToolRegistry::new();
        registry
            .register(Arc::new(WorkspaceTool {
                name: "read",
                ctx,
                next_call: counter,
            }))
            .unwrap();
        let mut agent = Agent::new(
            provider,
            registry,
            AgentConfig::new("mock", "test"),
            Arc::new(NullLedger),
        )
        .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let summary = agent.run("read note.txt", &tx).await;
        let mut result = String::new();
        while let Ok(event) = rx.try_recv() {
            if let AgentEvent::ToolResult { text, .. } = event {
                result = text;
            }
        }
        assert!(matches!(summary.reason, FinishReason::Done));
        assert!(result.contains("hello from fixture"));
    }
}
