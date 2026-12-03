# CLI, TUI and GPUI

There are three front-ends over the same core, and all three are live: `mc-cli`, `mc-tui` and the GPUI app
`mc-frontend`. The desktop app runs real sessions through `mc-runtime::Session` (via `DesktopRuntime` and
`SessionHandle`); `--mock` only adds made-up sample chats for design review.

## Shared host setup

All live front-ends start from [`AgentHost`](../crates/mc-runtime/src/host.rs):

1. `load_registry(models_path)` parses and validates `models.toml`.
2. A model id is selected (`--model` or `MC_MODEL`).
3. `HostConfig` carries the workspace root, registry, model, `bare`, `max_usd` and `run_commands`.
4. `AgentHost::new` validates the id and reads the first existing instruction file from `AGENTS.md`, `CLAUDE.md`
   (skipped with `--bare`).
5. `build_agent()` builds the provider, registers the workspace tools, and creates an `Agent` with `NullLedger`.

Provider construction may read files and the environment, so call it off a UI thread; `Session::open` does this on
Tokio's blocking pool, and `AgentHost::prepare_switch` supports the same pattern for model changes.

## CLI (`mc`)

Source: [crates/mc-cli/src/main.rs](../crates/mc-cli/src/main.rs). The binary is named `mc` and does not link GPUI.

| Flag | Effect |
|---|---|
| `-p`, `--prompt` | One-shot task. A bare positional argument is also accepted (only one task allowed). |
| `-i`, `--interactive` | REPL on stdin with a `mc>` prompt when stdin is a terminal. EOF exits. |
| `--tui` | Enter the Ratatui front-end; requires a terminal and cannot be combined with `-i`, `--json` or a task. |
| `--json` | Emit the JSONL event contract instead of plain text. |
| `--model ID` | Select a model; `MC_MODEL` is the fallback. |
| `--models FILE` | Registry path (default `models.toml`). |
| `--max-usd USD` | Hard dollar cap; needs a priced model. |
| `--bare` | Skip `AGENTS.md` / `CLAUDE.md` project instructions. |
| `--allow-run COMMAND` | Repeatable; registers `run` with an exact-command allowlist. Without it, `run` is not registered. |
| `-h`, `--help` | Usage text (returned as an error string). |

In the REPL these commands are handled locally: `/help`, `/model` (show), `/model ID` (switch), `/plan`, `/build`,
`/thinking` (toggle reasoning summaries), `/clear`, `/quit`, `/exit`. Ordinary lines go through
`mc_tui::prepare_prompt` so `@file` mentions expand identically to the TUI before entering the agent.

### JSONL event contract (current)

Events are one JSON object per line on stdout. Errors and tool activity go to stderr in plain mode.

| `type` | Payload |
|---|---|
| `thread.started` | — |
| `turn.started` | — |
| `reasoning.started`, `reasoning.finished` | — |
| `reasoning.summary.delta` | `text` (only when summaries are enabled via `/thinking`) |
| `item.text.delta` | `text` |
| `item.tool.started`, `item.tool.running` | `id`, `name` |
| `item.tool.result` | `id`, `name`, `text`, `is_error` |
| `item.guard` | `kind`, `detail` |
| `turn.usage` | `turn`, `usage`, `usd` |
| `turn.completed` | `usage` (`input`, `cached`, `output`, `reasoning`, `usd`), `reason` |
| `error` | `message` |

This is the **current** shape, not a versioned contract: stable thread/turn/tool-call identifiers, replay and
explicit resume are still planned ([TODO.md](../TODO.md#cli-and-live-testing),
[PLAN.md §22.3](../PLAN.md#223-headless-cli)).

Exit codes: `0` = `Done`, `2` = budget stop, `3` = needs-user, `1` = everything else (including argument errors).

## TUI (`mc-tui`)

Source: [crates/mc-tui/src/lib.rs](../crates/mc-tui/src/lib.rs), with `composer`, `input`, `state`, `terminal`,
`theme`, `view` and `icons` modules.

`run_tui(agent, model, initial_task, fs, models, switch_model)` runs a single event loop:

- a `TerminalGuard` enters raw/alternate-screen mode and restores the terminal on any exit path;
- one turn at a time: the agent is moved into a Tokio task, and `AgentEvent`s are folded into `TuiState`;
- key presses are handled with `tokio::select!` biased toward agent events, so UI updates are not starved;
- suggestions are recomputed when the draft changes: slash commands, `/model <id>` from the registry, and `@file`
  paths resolved through `WorkspaceFs`; Up/Down/Tab select a suggestion;
- `/plan` and `/build` are refused while a turn is running; `/model ID` is applied through the supplied factory
  closure (blocking setup belongs outside the UI thread);
- quitting cancels the agent handle and aborts the task.

`command_help()` and `prepare_prompt()` are public so the CLI's REPL shares the same command text and mention
expansion. Process-level tests for arguments, EOF, interrupted commands and terminal restoration are still planned.

## GPUI (`mc-frontend`)

Source: [crates/mc-frontend/src/main.rs](../crates/mc-frontend/src/main.rs), with the backend wiring in
[session_bridge.rs](../crates/mc-frontend/src/session_bridge.rs) and
[persistence.rs](../crates/mc-frontend/src/persistence.rs). Dependencies: `gpui-kit` (with `syntect`) and
`mc-runtime`; `winresource` is a build dependency for the Windows icon.

**Live wiring:**

- One `DesktopRuntime` for the app and one `SessionHandle` per chat. A chat's transcript is the runtime's own
  `ChatView` projection, updated from session events.
- Chats are stored in and reopened from `SqliteChatStore`; providers, models and settings come from
  `RuntimeSettings`.
- The app answers command and network approvals (`respond_approval`), questions (`answer_question`), steers a running
  turn, and undoes changes (`undo_path`).
- Settings pages cover providers (including keyless ones), retries and the sandbox; a badge shows the sandbox status
  from `Session::sandbox()`.
- `--scripted` is a hidden developer switch that opens a real session driven by the scripted provider.

**Views and controls:**

- `App` state: settings, chats (`Chats`/`ChatId`), textarea, focus and scroll handles, animated dot field,
  resizable sidebar, animation timer.
- Layout and widgets: custom title bar, start page, chat page, tool rows (`run_view`), approval card
  (`approval_view`), virtualised unified diff card (`changes_view`), searchable settings dialog.
- Actions/keybindings: `OpenPalette` (Ctrl+K), `OpenSettings` (Ctrl+,), `NewChat` (Ctrl+N), `ToggleSidebar`
  (Ctrl+B). `--theme light`, `--show settings`, `--show diff` and `--mock` are command-line switches.
- Limits live in the view code (for example per-file patch previews are bounded and labelled `truncated`).

`--mock` fills the app with sample chats from `mock::chats()` (and `--long` adds a very long one); these never
reach a provider. Local design notes are in
[crates/mc-frontend/PLAN.md](../crates/mc-frontend/PLAN.md) and
[crates/mc-frontend/RESEARCH.md](../crates/mc-frontend/RESEARCH.md).

## `mc-runtime::Session` — the live boundary

[`Session`](../crates/mc-runtime/src/session.rs) is **current code** and is exercised by
[tests/session.rs](../crates/mc-runtime/tests/session.rs). It is designed for UI threads:

- `open(config, tokio_handle)` / `open_blocking` build the host on the blocking pool. No synchronous method holds a
  lock across an await.
- `prompt(text)` returns a `RunId` immediately; a second prompt while one is running returns `SessionError::Busy`.
  Text is sent as written — mention expansion belongs to the front-end.
- `SessionEvents` is an unbounded channel: `try_recv`, `drain`, async `recv` and `poll_recv` are all available for
  GPUI ticks or tasks. `SessionEvent` wraps agent events with the run id, plus `ModeChanged`, `ModelChanged`,
  `RunStarted` and `Closed`.
- `cancel()`, `set_mode(Mode::Build | Plan)` (idle only), `async set_model(id)` (provider work off-thread), `info()`,
  and `async shutdown()` round out the lifecycle. Dropping the session cancels the run; `RunGuard` closes a session
  whose run task panicked.
- `Mode::Plan` mirrors `/plan` and is enforced in the dispatcher, not just the UI.

GPUI has no Tokio runtime. [`DesktopRuntime`](../crates/mc-runtime/src/desktop.rs) owns one shared multi-thread
runtime. [`SessionHandle::open`](../crates/mc-runtime/src/desktop.rs) and `resume_from_store` return futures any
executor can poll. `poll_event` / `try_recv` read the stream without entering Tokio. Drop sessions, then the
runtime; drop bounds shutdown to two seconds.

```rust
let runtime = mc_runtime::DesktopRuntime::start().expect("runtime");
let mut session = mc_runtime::SessionHandle::open(&runtime, config, options).await.expect("open");
session.session().prompt(text).expect("idle");
let mut view = mc_runtime::ChatView::new(&session.session().info().model);
view.push_prompt(text);
for event in session.drain() {
    mc_runtime::apply(&mut view, &event);
}
```

[`fixtures::build_turn`](../crates/mc-runtime/src/fixtures.rs) is a recorded Build turn (assistant text, an approved
`run` with `CommandResult`, an edit, `Finished`) for reducer tests. It does not open a provider.

`mc-frontend` uses this bridge as described above: one runtime, one session per chat, and mock data kept separate
from live state ([PLAN.md §22.1.1](../PLAN.md#2211-first-gpui-backend-handoff)).
