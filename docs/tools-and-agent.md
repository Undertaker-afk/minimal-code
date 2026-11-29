# Tools and agent flow

This page describes what runs today: the tool interface, how calls are scheduled, the edit pipeline, the loop and
its guards, and the event/ledger outputs. Planned tools and context features are listed at the end.

## The tool interface (`mc-agent`)

[`mc_agent::Tool`](../crates/mc-agent/src/tool.rs) is the only interface the loop knows:

| Method | Meaning |
|---|---|
| `name`, `description`, `schema` | Provider-facing definition. `name`/`description`/`schema` and `grammar` are frozen into the cached prompt prefix, so they **must be pure functions of configuration** — no timestamps or per-run ordering. |
| `grammar()` | Optional Lark grammar for OpenAI Responses custom (freeform) tools. |
| `parallel_safe()` | `true` means read-only and safe alongside other reads. |
| `write_paths(args)` | Paths this specific call writes; overrides `parallel_safe` when not `None`. `Global` means "may touch anything". |
| `execute(args, ctx)` | Async work. Returns `ToolResult { text, is_error, ledger, command }`. |

`ToolCtx` carries the provider call id, 1-based turn number, a cancellation token, and `progress(text)` for UI-only
partial output. Tools must be **cancel-safe**: the future is dropped on interrupt, so edits should be atomic and
child processes should die with their parent. `ToolResult::with_ledger` reports optional ledger facts (`fmt`, `ops`,
`files`, `remapped`, `seen_added`, ...); the loop fills the rest.

`ToolResult::with_command` attaches typed facts for developer commands: `CommandResult { state, exit_code, duration,
truncated, job_id }` where `state` is `exited`, `running`, `launch_failed`, `denied` or `cancelled`. Only `exited`
carries an `exit_code`; a denial or cancellation is never reported as an exit. The loop forwards these fields on
`AgentEvent::ToolResult.command`, and `--json` emits them under a nested `command` object. The rendered `text`
is unchanged and remains the single source of truth for the transcript.

[`classify`](../crates/mc-agent/src/tool.rs) turns a tool + args into an `Effect`:

- declared `WritePaths::Paths` → `Effect::Write(paths)`;
- `WritePaths::Global` → `Effect::Exclusive`;
- otherwise `parallel_safe()` → `Effect::Read`;
- otherwise `Effect::Exclusive`.

### Byte-stable registry

[`ToolRegistry`](../crates/mc-agent/src/registry.rs) is a `BTreeMap<String, Arc<dyn Tool>>`. Definitions come out
sorted by name with schema keys recursively sorted (`canonical`), so registration order cannot change request bytes.
`fingerprint()` is an FNV-1a hex digest of the definitions; a change means a prompt-cache miss. Duplicate or empty
names are rejected. `DefinitionOptions` sets `strict` and `eager_input_streaming` on all definitions.

### Scheduler

[`scheduler::dependencies`](../crates/mc-agent/src/scheduler.rs) derives a wait graph as if calls ran in message
order:

- reads run concurrently with other reads;
- a read waits for every earlier write/exclusive call;
- a write waits for earlier writes to overlapping paths, every earlier exclusive call, and every earlier read;
- an exclusive call waits for everything before it, and everything after waits for it.

`run_jobs` executes on Tokio, lets an `on_done` hook rewrite each result in completion order, keeps results that
finished before a cancellation and reports the rest as `Interrupted`. A panicking tool becomes an error result
rather than taking down the loop.

## The production tool set (`mc-runtime` → `mc-tools`)

[`workspace_registry`](../crates/mc-runtime/src/tools.rs) creates one `WorkspaceFs`, one `Store` and one shared
`ToolContext`, sets `outlines = Some(Box::new(SyntaxOutline::new()))`, and registers:

1. **`run`** — only when at least one exact command was approved (`--allow-run`). `ApprovedCommands` implements
   `RunApproval` with exact string equality; the default in `mc-tools` denies everything.
2. **`read`, `search`, `edit`, `write`** — `WorkspaceTool` adapters around the plain functions. `read` and `search`
   are `parallel_safe`; `edit` and `write` are exclusive by default. Registration order is fixed so the tool
   fingerprint matches between CLI and TUI.

`mc-tools` stays trait-agnostic: each function takes JSON arguments and returns
`ToolOutput { text, is_error, seen }`, where `seen` lists inclusive 1-based line ranges that became editable by
that call. ToolContext's `turn` is stamped onto read/search snapshots; `call_id` is stamped onto writes.

### `read`

[`read.rs`](../crates/mc-tools/src/read.rs) accepts `{"path": "..."}`; `;`-separated targets are batched into one
result. Literal paths are statted before selectors are split, so a file literally named `a:1-2` is not misread.
Selectors ([selector.rs](../crates/mc-tools/src/selector.rs)):

- plain file → 300-line numbered window; plain directory → depth-2 tree;
- `:N`, `:N-`, `:A-B`, `:A+C`, `:-K`, `:A-B,C-D` → ranges/spans/counts/tails/multi;
- `:raw` → unsplit/raw variant; `:outline` → structural outline; `:sym:name` → a symbol block;
- directories: `:all`, `:all:N`, `:all:N-M` → paged listings (`DIR_PAGE` 300 rendered lines).

Code files of at least `OUTLINE_MIN_LINES` (100) ask the `OutlineSource` for a summary before falling back to a
numbered window. `:sym` must never dump the file: with no outline provider it is an error. A subsequent page
selector is emitted with the result so no re-read of known lines is needed.

### `search`

[`search.rs`](../crates/mc-tools/src/search.rs) executes a `SearchRequest { pattern, path, opts }` through
`mc-search`. Output is edit-ready: file headers carry tags, displayed lines carry line numbers, and matching or
context lines become *seen* independently of a full read. `next_skip` and `remaining_in_file` support pagination;
binary/non-UTF-8 files are counted and skipped.

### `write`

[`write.rs`](../crates/mc-tools/src/write.rs) creates or fully overwrites a file. It checks workspace path policy,
protected paths, generated-file status and prior-read state before writing, preserves BOM/CRLF through `mc-fs`,
and records an `Origin::OwnEdit` snapshot with the current `call_id`.

### `run`

[`run.rs`](../crates/mc-tools/src/run.rs) implements the `Tool` trait directly. Input is `{cmd, timeout_ms?, bg?}`;
`wait <jobid>` polls a background job and needs no approval. Otherwise `RunApproval::approve` must accept the exact
command. The command runs from the workspace root through `mc_exec::Session`; output is bounded by
`MAX_CAPTURE_BYTES`, shaped by `mc_shape::shape` (with an `out://` handle for elided text), and compiler source rows
are anchored into the snapshot store by [`anchor_diagnostics`](../crates/mc-tools/src/diagnostics.rs) when they
match workspace content. Timeout is clamped to 240 s.

## The edit pipeline (`mc-edit` + `mc-patch`)

One `apply` call ([src/lib.rs](../crates/mc-edit/src/lib.rs)) is all-or-nothing:

1. **Parse.** Lenient `mc-patch` parser; any parse error rejects the call. Streaming `PatchEvent`s let a UI preview
   a patch while it is still arriving.
2. **Load.** Every path is loaded once: path policy, protected/generated refusal, re-stat against the store. An
   external change becomes a new version rather than being silently edited.
3. **Resolve.** Each section's tag is resolved against the current version or remapped through the version chain
   (contiguity, gap adjacency, block identity, construct identity, authored-lines heuristic). Then the seen-line
   check runs and reveals unseen lines in its error.
4. **Plan.** Cuts are filled into registers in authored order across sections, same-path sections merge, overlaps
   are checked.
5. **Apply.** One pass per file using the gap model and authored order; boundary echoes are trimmed; no-ops and
   tree-sitter parse regressions are detected.
6. **Commit.** Any error → nothing written, all errors reported. Otherwise atomic writes (rolled back if a later
   write fails), new versions and seen lines recorded, named registers published.

LinePatch sections are `[path#TAG]` headers with `PUT`/`CUT`/paste/`REM`/`MV` ops (see
[mc-patch AST](../crates/mc-patch/src/ast.rs) and [PLAN Appendix A](../PLAN.md#appendix-a--linepatch-grammar)).
`replace` is the fallback mode for models that cannot emit LinePatch; it keeps the same result shape and records
fuzzy matches as recoveries.

## The agent loop (`mc-agent`)

[`Agent::run`](../crates/mc-agent/src/agent.rs) appends a user entry then drives the loop:

```text
budget check → request (frozen prefix + transcript) → stream events
             → guard/truncation handling → parse tool calls → scheduler
             → append tool results → repeat until stop, budget, cancel or guard pause
```

Key facts:

- **Frozen prefix.** System prompt + sorted tool definitions are built once. `AgentConfig::from_registry` takes
  `price`, `effort`, `max_output` and the prompt variant from `models.toml`, and chooses `WireFormat::Anthropic` for
  `provider = "anthropic"` else `WireFormat::Responses`.
- **Plan mode.** `set_plan_mode(true)` is enforced at dispatch (only `read`/`search`), mirrored by `/plan` and
  `/build` in the terminal front-ends.
- **Budgets.** [`Budget`](../crates/mc-agent/src/budget.rs) caps USD, total tokens and turns; caps are checked
  before each request and are hard limits. A USD cap requires a priced model (`AgentError::PriceRequired`).
  Warnings fire once at `warn_fraction` (default 0.8).
- **Guards.** Duplicate-call cap, repeat guard (`repeat_hint_at`, `repeat_pause_at`) and a streaming repetition
  watchdog; aborted responses are discarded and replaced by a system note, with bounded retries.
- **Steering.** [`AgentHandle`](../crates/mc-agent/src/control.rs) supports cancel, steer (delivered after current
  tool results) and queue (delivered as a new user message after the turn). Undelivered messages come back in
  `RunSummary::undelivered` so the UI can restore the composer.
- **Model switch.** `switch_model` keeps the conversation, usage and budget and marks opaque provider blocks from
  the old adapter as replay-only.
- **Transcript.** Append-only `Transcript` of user/assistant/tool-result/system entries; tool results carry their
  origin (`Tool`, `Guard`, `Interrupted`, `Rejected`).

### Events and finish reasons

[`AgentEvent`](../crates/mc-agent/src/event.rs) is the single stream a front-end renders: `TextDelta`, `Thinking`,
`ReasoningSummaryDelta`, `ToolStarted`, `ToolArgsDelta`, `ToolRunning`, `ToolProgress`, `ToolResult`, `Usage`,
`TurnDone`, `UserMessage`, `Guard`, `BudgetWarning`, `Error`, `Finished`. The sink is unbounded so a slow UI cannot
stall the model stream. `FinishReason` distinguishes `Done`, `Interrupted`, `Budget`, `Refused`, `Truncated`,
`NeedsUser` and `Error`; the CLI maps these to exit codes.

### Ledger

`LedgerSink` has three current implementations: `NullLedger` (installed by `AgentHost`), `MemoryLedger` (live UI
meter/tests) and `FileLedger` (JSONL append + live `LedgerIndex`). A failing ledger never stops the agent.

## Planned — not current

From the design, not the code:

- **`lsp` tool, formatter integration, selective rereads/freshness** — [PLAN.md §7.6](../PLAN.md#76-lsp),
  [§27.4–§27.10](../PLAN.md#27-workspace-understanding-and-editing). Only compiler-row anchoring exists today.
- **Deferred tools** `task`, `ask`, `web`, `ast`, `notebook`, `checkpoint`/`undo`, MCP tools —
  [§17.4](../PLAN.md#174-the-final-tool-inventory-and-its-preamble-budget), [§20.5](../PLAN.md#205-mcp-client-and-the-discovery-index).
- **Brokered approvals, OS isolation, hooks, secrets policy in the loop** — [§19](../PLAN.md#19-safety-without-approval-fatigue).
  Today `run` uses an exact-command allowlist only.
- **Context compaction, forgotten-seen handling, budget-aware pruning, knowledge bases, scratchpads** —
  [§11](../PLAN.md#11-context-management-over-long-sessions), [§20](../PLAN.md#20-context-and-knowledge).
- **Persistent usage/replay in CLI and GPUI** — [TODO.md](../TODO.md#agent-providers-and-longer-sessions).
