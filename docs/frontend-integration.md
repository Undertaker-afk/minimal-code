# Desktop frontend integration plan

Status on 2026-11-28 at `067d69f`. This compares the GPUI app (`crates/mc-frontend`, owned by the frontend
maintainer) with the backend surface in `mc-runtime`. It lists what each side already has and what each side still
needs. Spec references: PLAN.md §12, §21 and §22.1.2.

> **Update 2026-11-29 (goal mode):** `Session::start_goal(GoalSpec{goal, verify_command, budgets})` / `stop_goal()` / `goal()` loop agent turns and a runtime-run verify command until it exits 0, a hard budget (iterations, turns, tokens, USD, wall time) is spent, or the no-progress guard fires. `SessionEvent::GoalChanged{goal: GoalStatus}` carries state, iteration, last verify (exit code plus a bounded tail), used vs limits; the reducer keeps it in `ChatView.goal`; `/goal` is in `composer::commands` and parses as `ParsedCommand::Goal(GoalCommand)`. The verify command goes through the `run` approval path (an `ApprovalRequested` with `call_id` `goal-verify-<iteration>`). `SessionSnapshot.goal` is serde-defaulted and the SQLite store keeps it in `goal_json` (chats schema v9, to be renumbered); a goal that was running resumes `Stopped{Restart}` and is never restarted. See `mc_runtime::goal`.
>
> **Update 2026-11-29 (wave 7):** pending questions and approvals now survive a restart (section 8, "Prompts across a restart").
>
> **Update 2026-11-29 (backend wave 6):** B1–B11 and B13 from section 6 are implemented on `main`. B12 (subagents and live task history) is implemented in a first read-only slice (see its row). Wave 7: the checklist is also persisted in the SQLite chat store (schema v3). B11 now includes store tag resolution (`SessionEvent::PatchResolved`). Each row in section 6 has an *Implemented:* note. In the matrix in section 4, every "BE" gap except subagents, `/btw`, goal mode, review, worktrees and per-hunk accept is now closed. The frontend can start milestone 1 (section 5, items 1–6). It should start from `mc_runtime::DesktopRuntime`, `SessionHandle`, the reference reducer `ChatView` + `apply`, and `mc_runtime::fixtures::build_turn()` for provider-free reducer tests. A second pass (items 1–8 under "Answers for the frontend" in section 8) added a cloneable `Session`, `ChatView::from_snapshot`, `registry_from_catalog`, one-stop re-exports, status per chat, delete tombstones, persisted titles and uncommitted changes that survive resume.

## 1. Verdict

- **The frontend is not connected to the backend at all.** `mc-frontend/Cargo.toml` depends only on `gpui-kit`.
  Every run, tool call, approval, diff and setting is a UI-local mirror type fed by `--mock` data. Without
  `--mock`, sending a prompt only appends the user's own message.
- **The backend covers most of what the frontend draws.** Its contracts are in `mc-runtime`: `Session`,
  `SessionEvent`/`AgentEvent`, approvals, uncommitted changes (but undo does not restore files yet), typed command results, settings and
  credentials, the provider catalog with a probe, SQLite chats, and attachments. Six of the seven §22.1.2 items are
  done.
- **The main gap is the wiring itself**: a runtime bridge between GPUI and the tokio session, and an event reducer
  that turns `SessionEvent`s into the frontend's `Chat`/`Message` model. After that, the frontend is missing a few
  views, and the backend is missing a few events and tools (sections 5 and 6).

## 2. What the frontend has today

| Element | File | Behaviour today | Data source |
|---|---|---|---|
| Window, title bar, shortcuts (Ctrl+N/K/,/B, Enter, Shift+Enter, Esc) | `main.rs` | Working | Local |
| Sidebar: chats grouped by project folder, collapse, resize, hide | `sidebar.rs`, `sidebar_size.rs` | Working | In-memory `Chats` |
| Rename and delete chat dialogs | `chat_management.rs` | Working; delete needs a confirm click | In memory |
| Ctrl+K palette: New chat, Settings, search titles and messages | `main.rs` | Working | In memory |
| Start page: headline, dot-matrix background, "Choose project folder" | `chat_view.rs`, `dot_matrix.rs` | Working | Local |
| Composer: auto-grow, draft per chat, Send becomes Stop while running | `composer.rs` | Send appends text; Stop is local only | Mock |
| Attachments: file picker, chips, deduplication | `attachments.rs` | Collects paths only; nothing is sent | Local |
| Message rows: user and assistant markdown with syntect code blocks | `chat_view.rs` | Rendering works | Mock |
| Activity rows: Thinking, Subagent, Editing, Searching (dot animations) | `activity.rs` | Animations only | Mock |
| Tool rows: name, summary, args and output (bounded), exit code, state | `run.rs`, `run_view.rs` | Collapsible; Running/Succeeded/Failed | Mock `ToolCall` |
| Run outcome row with `FinishReason` labels | `run_view.rs` | Rendering works; **Resume button disabled** | Mock |
| Approval card: full command and cwd, Allow/Deny, Stop cancels | `approval.rs`, `approval_view.rs` | One answer per request, local | Mock `Approval` |
| Changes card and unified diff view (400 lines / 48 KB per file) | `changes.rs`, `changes_view.rs` | Rendering works; **Undo disabled** | Mock unified patches |
| Settings: Appearance (dark/light), Providers (base URL, key, model) | `settings.rs` | Validates URL; **memory only**; one provider | Local |
| Console preview (`examples/console.rs`): `/help /history /quit` | example | No agent | Local |

The mirror types already use the backend's vocabulary. `FinishReason` and `BudgetKind` match `mc_agent` exactly,
and `ToolCall.id` is meant to be the `ToolStarted`/`ToolResult` id. They can be swapped for the real types or mapped
one to one.

## 3. What the backend already offers (all through `mc-runtime`)

| Area | API | Notes |
|---|---|---|
| Open and close a session | `Session::open / open_with / open_blocking(HostConfig, tokio::Handle)`, `shutdown` | Needs a tokio runtime handle |
| Event stream | `SessionEvents::{recv, try_recv, drain, poll_recv}` | `poll_recv` lets a GPUI task poll without tokio |
| Prompt and attachments | `prompt(text)`, `submit(Vec<UserInput>)`, `submit_with_limits` | `UserInput`: Text, File, Image, ImageBytes; typed `AttachmentError` |
| Streaming | `AgentEvent::{TextDelta, Thinking, ReasoningSummaryDelta}` | |
| Tool lifecycle | `ToolStarted, ToolArgsDelta, ToolRunning, ToolProgress, ToolResult{is_error, origin, command}` | `command: CommandResult` holds the exit code, elapsed time, truncation, and the states exited/running/launch_failed/denied/cancelled |
| Run state | `SessionEvent::RunStarted / RunState{running, awaiting_approval, cancelling, finished, cancelled, failed}` | Then `AgentEvent::Finished(FinishReason)` |
| Steer, cancel | `steer`, `cancel`, `try_cancel`; `SteerUndelivered{text}` | |
| Queue | `queue, queued, move_queued, remove_queued, clear_queue, hold_queue, release_queue`; `QueueChanged`, `QueuedPromptStarted` | |
| Approvals | `ApprovalRequested{id, run, call_id, command, cwd}`, `respond_approval`, `ApprovalResolved{outcome}` | `Allowed / Denied / Cancelled`; late and duplicate replies are rejected |
| Changes | `uncommitted_changes()`, `SessionEvent::ChangesUpdated`, `undo_call`, `undo_path`; `rollback_uncommitted*` drops records only | `ChangesUpdated.changes` is the full projection after a successful edit/write and after an undo. `undo_call` / `undo_path` restore files through `mc-undo` and return `UndoReport` or `UndoFailure`. A conflict names the path and restores nothing. Rollback still does not touch files |
| Mode and model | `set_mode(Plan/Build)`, `set_model(id)`, `models()`; `ModeChanged`, `ModelChanged` | Plan mode is read-only at dispatch |
| Usage and cost | `AgentEvent::Usage{turn, usage, usd}`, `BudgetWarning`, `Guard`, `TurnDone`; `SessionInfo{usage, usd, turns}` | |
| Chats | `SqliteChatStore::{create, get, list, rename, set_archived, set_model, delete, reopen, transcript}` | `ChatRecord` holds the workspace, title, model, mode and totals |
| Resume | `Session::resume / resume_from_store`, `Resumed`, `SnapshotFailed` | An interrupted run comes back `failed`, with its prompt re-queued and the queue held |
| Settings and keys | `RuntimeSettings::{load, save, update, effective, host_config, set_provider_api_key, clear_provider_api_key, credential_status}` | `SecretString` is redacted; values are never shown in events |
| Providers and models | `Catalog`, `adapter_for`, `build_provider`, `probe_connection`, `probe_saved_provider` | Typed `ProbeFailure` values: DNS, Connect, TLS, Timeout, HTTP, Auth, WrongProtocol, ModelNotFound |

## 4. Feature matrix

✅ done · 🟡 partial · ❌ missing. **FE** = frontend maintainer, **BE** = backend (us).

| Feature (spec) | Frontend | Backend | Gap and owner |
|---|---|---|---|
| Live chat: prompt → streamed reply | 🟡 view only | ✅ | Bridge and reducer (FE, BE helps, see §5.1) |
| Thinking and reasoning summary | 🟡 activity row | ✅ `Thinking`, `ReasoningSummaryDelta` | FE: map to the Thinking row and a collapsible summary |
| Tool rows with exit code and duration | 🟡 mock | ✅ `ToolResult.command` | FE: map `CommandResult`; show `launch_failed`, `denied` and `running` distinctly |
| Live tool output | ❌ | ✅ `ToolProgress` | FE |
| Activity kind (Editing/Searching/Subagent) | 🟡 mock | 🟡 derivable from the tool name | FE: derive it from `ToolRunning.name`; Subagent waits for BE subagents |
| Stop / interrupt | 🟡 local | ✅ `cancel` | FE |
| Steer (Enter while running) | ❌ Send is blocked while running | ✅ `steer`, `SteerUndelivered` | FE |
| Queue (Tab) with reorder/remove UI | ❌ | ✅ | FE |
| Resume a stopped run | 🟡 button disabled | 🟡 `Interrupted` + `release_queue`; no "continue" verb | **BE**: add `Session::continue_run()` or document "send 'continue'"; FE wires the button |
| Command approval | 🟡 mock | ✅ | FE: `Decision::Stopped` ↔ `ApprovalOutcome::Cancelled`; attach to the tool row via `call_id` |
| Editable command before approving; per-project allowlist (§12.6) | ❌ | ❌ | **BE**: `respond_approval` with an edited command and an "always allow" scope that persists to project settings; then FE |
| Changes card and diff | 🟡 mock patches | ✅ `ChangesUpdated` | FE: feed `changes` (the full projection) into `ChangedFile::from_patch` |
| Undo per call or per file | 🟡 disabled | ✅ `undo_call` / `undo_path` | FE: wire the button; show `UndoFailure::Conflict` on its path. Do not call `rollback_uncommitted` |
| Per-hunk accept/reject (§12.6) | ❌ | ❌ | BE then FE (later) |
| Streaming edit preview (§12.3 `PatchEvent`) | ❌ | ❌ `mc-patch` has the parser but `AgentEvent` does not carry it | **BE**: emit `PatchEvent`s from `ToolArgsDelta` of `edit`; FE: ghost lines in the diff view |
| Chats persisted across restarts | ❌ memory only | ✅ `SqliteChatStore` | FE: replace `Chats` storage; IDs: `ChatId(usize)` → `chat_id: String` |
| Rename and delete chat | ✅ local | ✅ | FE: call the store |
| Archive chat | ❌ | ✅ `set_archived` | FE |
| Search chats (Ctrl+K) | ✅ local scan | ❌ no FTS | **BE**: `SqliteChatStore::search` (FTS5, §21.8); FE switches to it once chats live in SQLite |
| Auto title from the first turn | ❌ first line of the prompt | ❌ | **BE**: title model role + `ChatTitled` event (§21.8) |
| Fork, rewind, export | ❌ | ❌ | BE then FE (later, §21.8) |
| Attachments sent with a prompt | 🟡 paths only | ✅ `submit` | FE: build `UserInput::File`/`Image`; show `AttachmentError` inline |
| Image paste, drag and drop | ❌ | ✅ `ImageBytes` | FE |
| `/` command palette and `@` file picker in the composer (§12.7) | ❌ | 🟡 command table and mention logic live in `mc-tui` | **BE**: move slash command metadata and workspace file completion into `mc-runtime` (shared with the TUI), then FE |
| Plan/Build mode switch | ❌ | ✅ | FE: toggle in the title bar or composer |
| Model picker | 🟡 free-text field | ✅ `models()`, `set_model`, catalog | FE: dropdown from `Catalog` + `models()` |
| Several providers, typed kind, probe button | ❌ one URL/key/model | ✅ | FE: provider list (kind, endpoint, key status); "Test connection" → `ProbeReport` |
| Settings saved to disk, keys in the OS keychain | ❌ memory only | ✅ (`os-keyring` is a default feature of `mc-runtime`) | FE: call `RuntimeSettings`. Linux needs a Secret Service at run time; without one `CredentialStatus::StoreUnavailable` is returned. Use an in-memory `CredentialStore` in tests |
| Base URL that already ends in `/v1` | – | 🟡 `ApiRoot` appends `/v1/...` again | **BE**: normalize a trailing `/v1` or warn in the probe |
| Token and cost meter (title bar $ / cache %, per turn, per tool) §12.5, §21.9 | ❌ | 🟡 per-turn `Usage` + usd; no per-tool tokens, no cache-miss cause | FE: session meter now; **BE**: tokens per `ToolResult`, cache-hit % and miss cause later |
| Budget warnings, guard interventions | ❌ | ✅ `BudgetWarning`, `Guard` | FE |
| `ask` questions as a modal (§21.2) | ❌ | ✅ `ask`, `QuestionAsked`, `answer_question` | FE: modal from the question prompt; waiting state is `awaiting_input` |
| `plan` checklist pinned in the header (§21.2.1) | ❌ | 🟡 `mc-checklist` exists but is not wired to the session | **BE**: plan tool + `ChecklistChanged{revision, items}` + edit APIs |
| Subagents, live task history (§21.3) | ❌ mock row | 🟡 `mc-task-history`, `mc-task-mailbox` exist; no subagent runner | BE (large) then FE |
| `/btw` side question (§21.5) | ❌ | ❌ | BE then FE |
| Goal mode (§21.6), `/review` (§21.7) | ❌ | 🟡 `mc-review` has git diff types; no session API | Later |
| Worktree per session (§21.10) | ❌ | ❌ | Later |
| OS notifications (approval, done, error) | ❌ | ✅ the events exist | FE |
| Write/network permission grants | ❌ | 🟡 in settings; not enforced through `HostConfig` | BE |

## 5. What the frontend is missing (FE work, in order)

1. **Runtime bridge.** Add the `mc-runtime` dependency. Start one tokio runtime on a background thread and keep
   its `Handle`. Open the `Session` per chat with `open_blocking`, or `cx.background_spawn` + `open`. Read
   `SessionEvents::poll_recv` from a GPUI task and call `cx.notify()` once per frame. Drop the session or call
   `shutdown` when the chat closes.
2. **Event reducer.** Write a pure `fn apply(chat: &mut Chat, event: SessionEvent)` with unit tests:
   - `TextDelta` appends to the open assistant message.
   - `ToolStarted`/`ToolArgsDelta`/`ToolRunning`/`ToolProgress`/`ToolResult` build up `ToolCall` by id.
   - `ApprovalRequested` and `ApprovalResolved` drive the approval card.
   - `RunState` sets `active_run`; `Finished` pushes the outcome row; `UserMessage` shows steered text.
   Keep the reducer UI-free so it can be tested without GPUI. Mock mode becomes a recorded event list replayed
   through the same reducer.
3. **Composer controls.** While a run is active, Enter calls `steer`, Tab calls `queue`, and Esc or Stop calls
   `cancel`. A queue strip with reorder and remove. `SteerUndelivered` puts the text back in the draft.
4. **Attachments.** Turn draft paths into `UserInput` and submit them. Show `AttachmentError` and missing vision
   support on the chip before sending. Add image paste and drag and drop.
5. **Approvals.** Call `respond_approval`. Show `Cancelled` like today's Stopped state.
6. **Changes and Undo.** On `ChangesUpdated`, replace the change list with `changes` (the full projection) and
   build `ChangedFile::from_patch`. Undo per call calls `undo_call`; undo per file calls `undo_path`. Show
   `UndoFailure::Conflict` on the path it names. Do not wire Undo to `rollback_uncommitted`.
7. **Persistent chats.** Back the sidebar with `SqliteChatStore::list` (grouped by `workspace`). Wire rename,
   delete and archive. On reopen, render from `transcript()` and resume with `resume_from_store`.
8. **Settings.** Load and save through `RuntimeSettings`. A provider list with kind, endpoint and key status
   (`credential_status`), never the key itself. "Test connection" runs `probe_saved_provider` and shows the
   `ProbeFailure` kind. A model dropdown from `Catalog` with unknown values shown as "–".
9. **Mode and model** in the title bar: Plan/Build toggle and model switcher. Session $ and turns from
   `SessionInfo`. Toasts for budget warnings and guard interventions.
10. Later: `/` and `@` pickers, the `ask` modal (`QuestionAsked` / `answer_question`), the pinned checklist (`ChecklistChanged`), subagent rows,
    the streaming edit preview, the cost panel, fork/rewind, and OS notifications.

## 6. What we (backend) are missing, in order

| # | Item | Proposed API | Unblocks |
|---|---|---|---|
| B1 | Desktop bridge helper | `DesktopRuntime` plus `SessionHandle::open` / `resume_from_store` (futures polled off Tokio), `ChatView` + `apply`, `fixtures::build_turn`. *Implemented:* shared runtime thread, non-Tokio open/resume/poll, reference reducer, recorded Build turn. | FE 1–2 without each UI re-solving threading |
| B2 | Changes as events + real undo | `SessionEvent::ChangesUpdated{run, call_id, changes: Vec<UncommittedChange>}`; `Session::undo_call(call_id)` / `undo_path(call_id, path)` that restores files through `mc-undo` and returns `UndoReport` or a typed conflict. Today's `rollback_uncommitted` does not touch files, although TODO.md ticks Undo as done. *Implemented:* `ChangesUpdated.changes` is the full projection after each successful edit/write and after `undo_call` / `undo_path`. Conflicts and in-flight runs restore nothing and keep the record. | FE 6 |
| B3 | Continue verb | `Session::continue_run()`: resumes after Interrupted/Budget/Truncated/NeedsUser/Error without new user text. *Implemented:* `continue_run()` while idle after those reasons (`NothingToContinue` otherwise, `Busy` while a run is active). Re-issues with `Agent::resume` when the transcript does not end on an assistant message; otherwise sends `"Continue."`. `last_finish` is on the snapshot (serde default) and on `RunRecord.finish` (SQLite keeps it in `runs_json`). A held queue stays held. `/continue` is in `composer::commands` (Plan+Build, not while running) and parses as `ParsedCommand::Continue`. FE: wire the Resume button. | Resume button |
| B4 | Approval scope and edit | `respond_approval(run, id, ApprovalReply)` (`ApprovalDecision` still converts). *Implemented:* an edited command runs as that exact text (`CommandResult.executed`, one system note); `Remember::Once/Session/Project`; project grants live in the user `Settings.command_allowlists` and copy into `run_commands` only when `allow_shell`. | §12.6 |
| B5 | `ask` tool + questions | `SessionEvent::QuestionAsked{id, run, call_id, questions}`, `Session::answer_question(id, answers)`; cancel and shutdown resolve it like approvals. *Implemented:* `ask` takes `{"q":[{"text","options?"}]}` (at most 4; options omitted means free text) and returns `1: yes · 2: keep wrapper`; `QuestionResolved` reports answered or cancelled; the run waits in `AwaitingInput`; Plan mode allows `ask`; headless registries omit the tool. | §21.2, last §22.1.2 item |
| B6 | `plan` tool + checklist | Wire `mc-checklist` into the session: `ChecklistChanged{revision, items}`, `checklist()`, `edit_checklist(op, expected_revision)`; persisted in the snapshot. *Implemented:* delta `plan` tool returns `plan: 1✓ 2▶ 3·` (blocked `✗`); `ChecklistChanged` is UI-only; `edit_checklist` is revision-checked and the next request gets one changed-row system note; snapshot field `checklist` uses serde default and `SqliteChatStore` persists it (chats schema v3); `/tasks` shows the list. | §21.2.1 |
| B7 | Shared composer metadata | Move slash command metadata and `@` workspace file completion from `mc-tui` into `mc-runtime` (`commands()`, `complete_path(prefix)` under the `mc-fs` policy)<br>*Implemented:* `mc_runtime::composer` exports `commands`, `filter_commands`, `parse_command`, `complete_path`, `parse_mentions`, `prompt_inputs` and typed metadata/errors, with tests | §12.7 in GPUI and TUI |
| B8 | Chat search and titles | `SqliteChatStore::search(query)` (FTS5); title model role + `ChatTitled{chat_id, title}` | Ctrl+K over stored chats, sidebar titles. *Implemented:* `search(&ChatSearchQuery)` -> `Vec<ChatSearchHit>` (FTS5 v2 migration, trigger sync, backfill, safe escaping); `[roles] title` + `HostConfig::title_model`; detached `TitleGenerator` with prompt-line fallback and `ChatTitled{chat_id, title}`. FE: wire Ctrl+K and the event. |
| B9 | `/v1` endpoint fix | Strip or detect a trailing `/v1` on `ApiRoot`; the probe reports it. *Implemented:* `request_url` with `ApiRoot` does not repeat a trailing `/v1` or Ollama `/api` (`https://h`, `https://h/`, `https://h/v1`, `https://h/v1/`, `https://h/openai/v1`). Exact form is unchanged. `probe_connection` reports the URL it posted. | Correct setup for tnt-flo-style URLs |
| B10 | Token visibility | Token count per `ToolResult`; cache-hit % and miss cause in `Usage` | §12.5 meter *Implemented:* `AgentEvent::ToolResult.tokens: Option<ToolTokens{call, result}>` (`TokenCount::Known/Unknown`, `is_expensive` > 2000), `SessionInfo.cache: CacheStats` with turn/session hit ratio and `CacheMissCause` (model switch, tool change, history replaced, TTL, else Unknown) |
| | *Implemented:* `AgentEvent::ToolResult { tokens: Option<ToolTokens { call, result }> }` (`Known`/`Unknown`, `is_expensive()`); `SessionInfo.cache: CacheStats` (turn/session ratios + `CacheMissCause`) | | |
| B11 | Streaming edit preview | Run the `mc-patch` streaming parser on `ToolArgsDelta` of `edit` and emit `AgentEvent::Patch(PatchEvent)`. *Implemented:* `AgentEvent::PatchPreview { id, event: PatchEvent }` while `edit` arguments stream; the desktop row keeps the latest event plus the section path and tag. The session then resolves hex tags against the snapshot store and sends `SessionEvent::PatchResolved { run, call_id, resolution }` after each section header and op line: `PatchResolution { target: SectionTarget { path, key, tag, version, line_count, state: Current/Stale{current}/Unknown/Unresolved{reason}/NoText }, lines: Option<LineTarget::{Range{start,end,text,truncated}, Gap{after}, OutOfRange, Unavailable (no retained text), BlockUnresolved{reason: OutOfRange|NoBlock}}> }`. Lookup runs once per `(path, tag)` per call; line text comes from the cached snapshot (200-line cap, 256 ops per call); `Block`/`AfterBlock` resolve through the edit engine's own `mc_edit::block_extent`. The reducer stores it on `ToolPreview.target` / `ToolPreview.ops`. The model never sees it; `unseen` stays with execution. | §12.3 |
| B12 | Live task history | Subagent runner on `mc-task-mailbox` + `TaskEvent`s from `mc-task-history` *Implemented:* `Session::start_task(TaskStart)` / `cancel_task` / `tasks()` / `task_history(id)`, `SessionEvent::Task{task_id, TaskEvent::Record(row) \| Report}`, model `task` tool (start/wait/status/cancel), `ChatView.tasks: Vec<TaskRow>`. `implement` role in its own detached git worktree (scratch copy outside git): `Session::apply_task(id)` (into the change log as call `apply-<id>`, undoable), `discard_task(id)`, `kept_task_workspaces()`, `TaskEvent::Workspace`, `TaskRow.workspace`; `steer_task(id, text)` and the tool's `steer` action; history persisted in `SessionSnapshot.tasks` (SQLite chats v9), a running task resumes as failed/interrupted. No goal mode. | §21.3, subagent rows |
| B13 | Deferred session items | Attachments in queued prompts; per-turn snapshots; keep uncommitted changes across resume (kept, see below); enforce `allow_write`/`allow_network`; decide on `os-keyring` for the desktop build. *Implemented:* `Session::queue_inputs` validates like `submit` and stores paths (bounded raw `ImageBytes`, not base64); `allow_write` denies `edit`/`write` at dispatch with tool definitions unchanged (`HostConfig::new` still allows writes); no network tool exists, so `allow_network` registers nothing. **Uncommitted changes are kept across resume:** `SessionSnapshot.changes` (serde default, so old snapshots still load) and the SQLite store's `changes_json` column hold the change log, `Session::resume*` restores it and emits `ChangesUpdated`, and `undo_call` / `undo_path` work on pre-resume changes (a file edited outside the app since still reports a conflict). Every undo and `rollback_uncommitted*` queues a new snapshot, so the stored log matches. | Robust restart |

## 7. Suggested sequence

1. **Wave A (backend, now):** B1, B2, B3, B9, then B5 + B6 (closes §22.1.2 item 7), B7. Each comes with a recorded
   `SessionEvent` fixture so the frontend can write reducer tests before wiring live.
2. **Frontend milestone 1 (FE):** items 1–6 of §5. Goal from §22.1.2: one live Build turn with an approved
   command, a structured result and a reviewable, undoable change.
3. **Frontend milestone 2 (FE):** items 7–9 (persistent chats, settings, mode and model).
4. **Wave B (backend):** B4, B8, B10, B11. **Wave C:** B12, plus goal mode, review and worktrees.

## 8. Contract notes for the frontend maintainer

- **Threading:** `Session` is `Clone`: clones share one session, only dropping the last clone closes it, and
  `shutdown()` works from any clone. Exactly which calls do what:
  - *Return immediately (memory only; they may wait a moment on the session lock, and a background task writes the
    snapshot):* `prompt`, `continue_run`, `steer`, `cancel`, `try_cancel`, `queue`, `queued`, `move_queued`,
    `remove_queued`, `clear_queue`, `hold_queue`, `release_queue`, `set_mode`, `answer_question`,
    `respond_approval` (except `Remember::Project`), `session_allowlist`, `remove_session_allowance`,
    `checklist`, `edit_checklist`, `info`, `models`, `id`, `root`, `uncommitted_changes`, `rollback_uncommitted*`,
    and on the event stream `try_recv`, `drain`, `poll_recv`. `snapshot()` is also memory only but copies the whole
    transcript, so do not call it per frame.
  - *Blocking file IO, call off the UI thread:* `submit` and `submit_with_limits` and `queue_inputs*` (read and
    validate attachments), `respond_approval` with `Remember::Project` and `forget_project_command` (write the user
    `config.toml`), `undo_call` and `undo_path` (write workspace files and hold the session lock until done),
    `open_blocking` (opens the whole workspace), every `RuntimeSettings` and credential-store call (keyring may show
    an OS dialog), every `SqliteChatStore` call (SQLite), `probe_*` (network), and the `Catalog` loaders.
  - *Async (need the Tokio runtime; the UI never blocks on them):* `Session::open`, `open_with`, `resume`,
    `resume_from_store`, `set_model`, `flush_snapshots`, `shutdown`, and `SessionEvents::recv`. From a non-Tokio
    executor use `SessionHandle::open` / `resume_from_store` / `shutdown_on`, which return a `BridgeFuture` any
    executor can poll, and `SessionHandle::into_parts` to move the event stream to its own task.
  - Snapshot and title writes never run on the caller's thread: the session sends them to one background task.
- **IDs:** a chat's identity is `ChatRecord.chat_id` (String). Keep `ChatId(usize)` only as a view key, or replace
  it. A tool row is keyed by the tool call id. Approvals are keyed by `ApprovalId` and questions by `QuestionId`;
  both attach to the row through `call_id`.
- **Order:** `RunStarted` → `RunState(Running)` → agent events → terminal `RunState` → `Finished`. A queued
  follow-up announces itself with `QueuedPromptStarted` before its `RunStarted`.
- **Display limits** stay in the UI (`run::bounded`, `changes::bounded_patch`). The backend already bounds diffs.
  Keep both.
- **Prompts across a restart:** a question or command approval that is open when a snapshot is saved is stored in
  `SessionSnapshot::pending_prompts` (serde default; old snapshots load unchanged). On `Session::resume` the run is
  still recorded as `Failed` (`INTERRUPTED_BY_RESTART`), but its prompt is not requeued; instead `QuestionAsked` /
  `ApprovalRequested` fire again with the original run and ids, so the reducer shows the card as usual. The tool
  future is gone, so there is no true continuation: `answer_question` / `respond_approval` start a **new run** whose
  user message is the original prompt plus a note with the question and answer (or the approval verdict; an allowed
  command is granted once, or as remembered, so the model's rerun does not ask again). Starting any other run first
  cancels the card (`*Resolved` with `Cancelled`; a late answer is `Stale`) and puts the original prompt back at the
  front of the held queue. An unanswered prompt survives further restarts. The SQLite chat store persists them in
  `pending_prompts_json` (chats schema v8).
- **Secrets:** never put an API key into `Settings` or the UI state. Use `set_provider_api_key` and show only
  `CredentialStatus`.

### Answers for the frontend

1. **Sharing a session.** `Session` is `Clone` (an `Arc`); the session closes when the last clone is dropped, and
   `shutdown().await` from any clone closes it for all. `SessionHandle::into_parts() -> (Session, SessionEvents)`
   and `SessionHandle::from_parts` split and rejoin a handle: keep the `Session` clone for blocking calls and give
   the `SessionEvents` to one pump task.
2. **Model registry.** `registry_from_catalog(&Catalog, &EffectiveSettings) -> Result<ModelRegistry, RegistryError>`
   and `HostConfig::from_catalog(root, &catalog, &effective, &credentials)` turn the catalog plus settings into a
   registry and a host config in one call. Apply local overrides (`Catalog::apply_override`) first; a custom
   provider's model enters the catalog that way. Errors are typed: `UnknownProvider`, `UnknownModel`,
   `ModelNotFound`, `AmbiguousModel`, `DuplicateModel`, `InvalidValue`. A price is only set when all four prices are
   known.
3. **One dependency.** `mc_runtime` re-exports `AgentEvent`, `FinishReason`, `Usage`, `ToolTokens`, `TokenCount`,
   `PatchEvent` (with `Span`, `Op`, `OpHeader`, `Warning`), `TagRef`, `CommandResult`, `CommandState`,
   `InjectKind`, `BudgetKind`, `ResultOrigin`, `RunSummary`, `Entry`, `AssistantBlock`, `CallRecord`,
   `CallResult`, `ContentBlock`, `StopReason`, `PathKey`, `Tag`, `VersionId`, `ModelRegistry` and friends in one
   block in `lib.rs`.
4. **Stored chats without resuming.** `ChatView::from_snapshot(&SessionSnapshot)` (from `reopen` or
   `load_snapshot`) and `ChatView::from_records(model, &runs, &records)` rebuild user, assistant, tool, outcome and
   notice rows. Tool rows have arguments, output, state and the error flag; elapsed time, exit code, tokens and
   edit previews were never stored and stay empty. A trailing run that never finished shows as failed with
   `INTERRUPTED_BY_RESTART`. Nothing is live (no approvals, questions or active run); `title` is `None`.
5. **Uncommitted changes survive resume.** See B13. Undo and conflict detection work after resume, and `Resumed` is
   followed by `ChangesUpdated` when there are changes.
6. **Sidebar status.** `ChatRecord.status: ChatStatus` (`Idle`, `Running`, `AwaitingApproval`, `AwaitingInput`,
   `Failed`, `Interrupted`) comes from the last run of the last saved snapshot. A chat with no live session that
   still reads `Running` or `Awaiting*` lost its process: show `status.at_rest()` (`Interrupted`). A live chat's
   state is `ChatView::run_state`, which can be ahead of the stored value, because not every approval or question
   triggers a save.
7. **Deleting a chat.** Recommended order: `shutdown`, then `SqliteChatStore::delete`. Delete is also safe the other
   way round: it records the id as deleted, a later `save_snapshot` for it is dropped without an error (no
   `SnapshotFailed`), and `create` refuses the id with `ChatStoreError::Deleted`. Deleting an id twice, or before
   its first save, is fine.
8. **Titles.** The session stores the generated title through `SessionSnapshotStore::set_title` (default no-op;
   the SQLite chat store implements it) before it emits `SessionEvent::ChatTitled`. A title the user set with
   `SqliteChatStore::rename` is never overwritten: the store keeps it and the session sends no `ChatTitled`. The app
   only updates its UI from `ChatTitled`; it must not call `rename` for it, because `rename` marks a title as the
   user's own.
9. **Provider config and "Import keys from models.local.toml".** The desktop path now sees the registry's
   `[providers."<id>"]` tables (`models.toml` + git-ignored `models.local.toml`, from `load_registry`) with no extra
   wiring, because `HostConfig::from_settings` reads them from the registry it is given. Per field (endpoint, key)
   the order is: settings provider definition (key via the credential store) > registry `[providers]` entry > `MC_*`
   env > OpenCode config. For a one-click import offer a button that calls
   `RuntimeSettings::import_registry_providers(&registry)`: it creates settings providers (with `base_url`) for
   registry providers not yet in settings and stores each key in the credential store, never in `config.toml`. It
   returns `ImportReport { imported, skipped }` (provider ids only) and is idempotent, so it is safe to run again
   after editing `models.local.toml`; providers already in settings are left alone (use `set_provider_api_key` to
   rotate a key). Errors never contain a key.
