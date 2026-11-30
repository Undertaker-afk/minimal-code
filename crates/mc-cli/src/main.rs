use std::{
    env,
    io::{self, BufRead, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

use mc_agent::{Agent, AgentEvent, FinishReason};
use mc_fs::WorkspaceFs;
use mc_runtime::{AgentHost, HostConfig, load_registry};
use serde_json::{Value, json};

mod vault_cmd;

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
                    "usage: mc (-p <task> | --interactive | --tui) [--json] [--model ID] [--models FILE] [--max-usd USD] [--bare] [--allow-run COMMAND]...
       mc vault <command>   (mc vault --help)".into(),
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

/// JSONL form of an event, or `None` for events not sent to JSONL clients.
fn event_json(event: &AgentEvent) -> Option<Value> {
    Some(match event {
        AgentEvent::TextDelta(text) => json!({"type":"item.text.delta","text":text}),
        AgentEvent::ToolStarted { id, name } => json!({"type":"item.tool.started","id":id,"name":name}),
        AgentEvent::ToolRunning { id, name } => json!({"type":"item.tool.running","id":id,"name":name}),
        AgentEvent::ToolResult {
            id,
            name,
            text,
            is_error,
            command,
            ..
        } => {
            let mut value = json!({"type":"item.tool.result","id":id,"name":name,"text":text,"is_error":is_error});
            if let Some(command) = command {
                value["command"] = json!({
                    "state": command.state.label(),
                    "exit_code": command.exit_code,
                    "duration_ms": command.duration_ms(),
                    "truncated": command.truncated,
                    "job_id": command.job_id,
                });
            }
            value
        }
        AgentEvent::Usage { turn, usage, usd } => json!({"type":"turn.usage","turn":turn,"usage":usage,"usd":usd}),
        AgentEvent::Finished(summary) => {
            json!({"type":"turn.completed","usage":{"input":summary.usage.input,"cached":summary.usage.cache_read,"output":summary.usage.output,"reasoning":summary.usage.reasoning,"usd":summary.usd},"reason":format!("{:?}",summary.reason)})
        }
        AgentEvent::Error { message } => json!({"type":"error","message":message}),
        AgentEvent::Guard { kind, detail } => json!({"type":"item.guard","kind":kind,"detail":detail}),
        _ => return None,
    })
}

fn emit(jsonl: bool, event: &AgentEvent) {
    if jsonl {
        if let Some(value) = event_json(event) {
            println!("{value}");
        }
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
    let registry = load_registry(&args.models)?;
    let model = args
        .model
        .or_else(|| env::var("MC_MODEL").ok())
        .ok_or("select a model with --model or MC_MODEL")?;
    let root = env::current_dir().map_err(|e| e.to_string())?;
    let mut config = HostConfig::new(&root, registry, model.clone());
    config.bare = args.bare;
    config.max_usd = args.max_usd;
    config.run_commands = args.run_commands;
    // Not loaded from settings. PermissionSettings::allow_write defaults to denied;
    // this host keeps edits on. from_settings is what copies the user grant.
    config.allow_write = true;
    let host = AgentHost::new(config)?;
    let mut agent = host.build_agent()?;
    let switch_model = |agent: &mut Agent, id: &str| host.switch_model(agent, id);
    if args.tui {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err("--tui requires an interactive terminal".into());
        }
        let models = host.model_ids();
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
        eprintln!("Using {} ({})", model, host.spec().provider);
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
                    host.model_ids().join(", ")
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
    let argv: Vec<String> = env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("vault") {
        if argv[1..].iter().any(|arg| arg == "--help" || arg == "-h") {
            println!("{}", vault_cmd::USAGE);
            return ExitCode::SUCCESS;
        }
        let result = vault_cmd::parse(&argv[1..]).and_then(|args| vault_cmd::run(args, &mut io::stdout()));
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(1)
            }
        };
    }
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
    use std::sync::Arc;
    use std::time::Duration;

    use mc_agent::testing::{Script, ScriptedProvider};
    use mc_agent::{CommandResult, ResultOrigin};
    use mc_llm::StopReason;
    use mc_tokens::ModelRegistry;

    use super::*;

    #[test]
    fn jsonl_tool_result_carries_typed_command_metadata() {
        let event = AgentEvent::ToolResult {
            id: "c1".into(),
            name: "run".into(),
            text: "exit 7 · 2.5s\nfailed".into(),
            is_error: false,
            origin: ResultOrigin::Tool,
            command: Some(CommandResult::exited(7, Duration::from_millis(2_500), true)),
            tokens: None,
        };
        let value = event_json(&event).expect("jsonl value");
        assert_eq!(value["type"], "item.tool.result");
        assert_eq!(value["text"], "exit 7 · 2.5s\nfailed");
        assert_eq!(value["command"]["state"], "exited");
        assert_eq!(value["command"]["exit_code"], 7);
        assert_eq!(value["command"]["duration_ms"], 2_500);
        assert_eq!(value["command"]["truncated"], true);
        assert!(value["command"]["job_id"].is_null());

        let denied = AgentEvent::ToolResult {
            id: "c2".into(),
            name: "run".into(),
            text: "command needs user approval before it can run".into(),
            is_error: true,
            origin: ResultOrigin::Rejected,
            command: Some(CommandResult::denied(Duration::ZERO)),
            tokens: None,
        };
        let value = event_json(&denied).expect("jsonl value");
        assert_eq!(value["command"]["state"], "denied");
        assert!(value["command"]["exit_code"].is_null());
    }

    #[tokio::test]
    async fn host_agent_reads_file_then_finishes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("note.txt"), "hello from fixture\n").unwrap();
        let provider = ScriptedProvider::new(vec![
            Script::new()
                .call("c1", "read", r#"{"path":"note.txt"}"#)
                .stop(StopReason::ToolUse)
                .build(),
            Script::new().text("done").stop(StopReason::EndTurn).build(),
        ]);
        let registry = ModelRegistry::from_toml_str("[models.mock]\nprovider = \"mock\"\n").unwrap();
        let mut config = HostConfig::new(dir.path(), registry, "mock");
        config.bare = true;
        let scripted = provider.clone();
        config.providers = Arc::new(move |_| Ok(scripted.clone()));
        let mut agent = AgentHost::new(config).unwrap().build_agent().unwrap();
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
