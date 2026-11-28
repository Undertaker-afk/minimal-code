mod composer;
mod icons;
pub use composer::{command_help, prepare_prompt};
mod input;
mod state;
mod terminal;
mod theme;
mod view;

use crate::{
    input::handle_key,
    state::{Phase, TuiState},
    terminal::TerminalGuard,
};
use crossterm::event::{Event as CEvent, EventStream, KeyCode, KeyEventKind};
use futures_util::StreamExt;
use mc_agent::{Agent, AgentEvent, RunSummary};
use std::io;
use tokio::sync::mpsc;

#[derive(Debug)]
pub struct TuiOutcome {
    pub summary: Option<RunSummary>,
}

pub async fn run_tui(
    agent: Agent,
    model: String,
    initial_task: Option<String>,
    fs: mc_fs::WorkspaceFs,
    models: &[String],
    switch_model: impl Fn(&mut Agent, &str) -> Result<(), String>,
) -> io::Result<TuiOutcome> {
    let mut guard = TerminalGuard::enter()?;
    let mut state = TuiState::new(model);
    let mut events = EventStream::new();
    let (agent_tx, mut agent_rx) = mpsc::unbounded_channel::<AgentEvent>();
    let handle = agent.handle();

    let mut agent = Some(agent);
    let mut run_task = None;
    let mut last_summary = None;
    let mut next_prompt = initial_task;
    let mut last_input = String::new();

    loop {
        if let Some(prompt) = next_prompt.take() {
            let prepared = match prepare_prompt(&prompt, &fs) {
                Ok(text) => text,
                Err(error) => {
                    state.push_line(&error);
                    continue;
                }
            };
            state.summary.clear();
            let mut worker = agent.take().expect("idle agent");
            let tx = agent_tx.clone();
            state.phase = Phase::Running;
            state.status = "Waiting for model…".to_owned();
            state.push_line(&format!("> {prompt}"));
            run_task = Some(tokio::spawn(async move {
                let summary = worker.run(prepared, &tx).await;
                (worker, summary)
            }));
        }
        if state.input != last_input {
            state.suggestions = composer::suggestions(&state.input, &fs, models);
            state.selected = 0;
            last_input.clone_from(&state.input);
        }
        guard.draw(&mut state)?;
        tokio::select! {
            biased;
            Some(event) = agent_rx.recv() => state.on_event(event),
            result = async { run_task.as_mut().expect("active turn").await }, if run_task.is_some() => {
                let (worker, summary) = result.map_err(io::Error::other)?;
                agent = Some(worker);
                last_summary = Some(summary);
                run_task = None;
            }
            event = events.next() => match event {
                Some(Ok(CEvent::Key(key))) if key.kind == KeyEventKind::Press => {
                    if !state.suggestions.is_empty() && matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Tab) {
                        match key.code {
                            KeyCode::Up => state.selected = state.selected.saturating_sub(1),
                            KeyCode::Down => state.selected = (state.selected + 1).min(state.suggestions.len() - 1),
                            KeyCode::Tab => {
                                let choice = &state.suggestions[state.selected];
                                if state.input.starts_with("/model ") {
                                    state.input = format!("/model {choice}");
                                } else if state.input.starts_with('/') {
                                    state.input = choice.split_whitespace().next().unwrap_or_default().to_owned();
                                } else {
                                    state.input.truncate(state.input.rfind('@').unwrap_or_default());
                                    state.input.push_str(&format!("@\"{choice}\" "));
                                }
                                state.cursor = state.input.chars().count();
                            }
                            _ => {}
                        }
                    } else if key.code == KeyCode::Enter && state.input.starts_with('/') {
                        if let Some(command) = state.take_input() {
                            match command.as_str() {
                                "/help" => state.push_line(&command_help()),
                                "/model" => state.push_line(&format!("Current model: {}. Use /model <id>. Available: {}", state.model, models.join(", "))),
                                "/plan" | "/build" if run_task.is_some() => state.push_line("Wait for the current turn to finish before switching modes."),
                                "/plan" | "/build" => {
                                    state.plan_mode = command == "/plan";
                                    agent.as_mut().expect("idle agent").set_plan_mode(state.plan_mode);
                                    state.status = "Ready".into();
                                }
                                command if command.starts_with("/model ") => {
                                    if let Some(worker) = agent.as_mut() {
                                        let id = command["/model ".len()..].trim();
                                        match switch_model(worker, id) {
                                            Ok(()) => {
                                                state.model = id.to_owned();
                                                state.status = "Ready".into();
                                            }
                                            Err(error) => state.push_line(&error),
                                        }
                                    } else {
                                        state.push_line("Wait for the current turn to finish before switching models.");
                                    }
                                }
                                "/thinking" => state.show_summary = !state.show_summary,
                                "/clear" => { state.output.clear(); state.tools.clear(); state.scroll = 0; }
                                "/quit" | "/exit" => state.should_quit = true,
                                _ => state.push_line("Unknown command. Use /help."),
                            }
                        }
                    } else if key.code == KeyCode::Enter && run_task.is_none() {
                        next_prompt = state.take_input();
                    } else {
                        handle_key(key, &mut state, &handle);
                    }
                }
                Some(Err(_)) | None => { state.should_quit = true; }
                _ => {}
            }
        }
        if state.should_quit {
            break;
        }
    }

    if let Some(task) = run_task {
        handle.cancel();
        task.abort();
    }
    drop(guard);
    Ok(TuiOutcome { summary: last_summary })
}
