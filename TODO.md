# Minimal code implementation checklist

Scope is the current main checkout, including local changes. Checked items have implementation evidence.
Work in delegate branches stays open until integrated. See [PLAN.md](PLAN.md) for design and acceptance criteria.

## CLI and live testing

- [X] Build a standalone `mc` binary from `mc-cli` without linking GPUI ([manifest](crates/mc-cli/Cargo.toml)).
- [X] Run a one-shot prompt with `-p`, select a model, and emit plain output or JSONL ([CLI](crates/mc-cli/src/main.rs)).
- [X] Register read, search, write, edit, syntax outlines and explicitly approved shell commands.
- [X] Configure the local tnt-flo catalog and reuse local credentials ([models](models.toml)).
- [X] Verify a live Luna request that reads and summarizes README.md.
- [X] Show provider and tool activity and flush plain text as it streams.
- [X] Add `--interactive` and verify with live tnt-flo Luna that a follow-up recalls information from the first turn.
- [ ] Add a scripted multi-turn CLI test that checks reuse of a tool result.
- [X] Integrate the Ratatui `mc-tui` crate with prompt editing, streaming, scrollback, tool activity, usage, cancellation and terminal restoration.
- [ ] Verify the TUI end to end in a real terminal on each supported platform.
- [ ] Add process-level tests for arguments, EOF, interrupted commands, JSONL output and error exit codes.
- [ ] Add session IDs, replay and explicit resume across restarts.
- [ ] Publish a versioned JSONL contract with stable thread, turn and tool-call identifiers.
- [ ] Add explicit Plan and Build modes with dispatch-time enforcement and terminal controls.

## Task list, delegation and Git

- [X] Specify the session task list, stable IDs, statuses, revision checks and client views in [PLAN.md](PLAN.md).
- [ ] Implement task-list add, update, reorder and read operations with revision checks.
- [ ] Journal list updates and expose them in JSONL, `/tasks` and the GPUI task view.
- [ ] Link checklist items to child tasks and surface blockers and verification evidence.
- [ ] Review and integrate the task lifecycle crate, then add persistent request and attempt records.
- [ ] Add provider allowlists, task budget reservations and per-session and per-provider concurrency limits.
- [ ] Implement queued and background tasks, cancellation, routed questions, steering and follow-up.
- [ ] Pin task inputs to immutable commits and create isolated worktree leases.
- [ ] Journal Git mutations and recover interrupted operations against actual refs and worktrees.
- [ ] Bind review and approval to candidate, source and target revisions.
- [ ] Integrate selected commits locally with conflict recovery and concurrent promotion tests.
- [ ] Reconcile orphan workers, dirty worktrees and unused budget after restart.
- [ ] Expose bounded child reports and validate child anchors against parent content.

## Files, editing and search

- [X] Resolve workspace paths and protect generated files and Git metadata ([filesystem](crates/mc-fs/src/lib.rs)).
- [X] Track file versions, tag provenance, seen lines and exact line maps ([store](crates/mc-store/src/store.rs)).
- [X] Preserve history on rename and drop it on removal.
- [X] Parse and apply LinePatch with replace fallback and rollback on failure ([edit](crates/mc-edit/src/lib.rs)).
- [X] Render numbered reads, ranges and directory listings with ignore handling ([read](crates/mc-tools/src/read.rs)).
- [X] Preserve BOM and CRLF on writes and keep truncated read rows out of the fully seen set ([tool tests](crates/mc-tools/tests/tools.rs)).
- [X] Resolve literal paths before selectors and report ambiguous suffix matches ([resolver](crates/mc-tools/src/resolve.rs)).
- [ ] Add unchanged-read detection, `:fresh` and changed-range rereads.
- [X] Track search visibility separately from a full read ([search](crates/mc-tools/src/search.rs)).
- [X] Guard whole-file overwrites with workspace policy and prior-read checks ([write](crates/mc-tools/src/write.rs)).
- [X] Return tree-sitter outlines and symbol ranges with fallback for unsupported inputs ([syntax adapter](crates/mc-tools/src/outline_syntax.rs)).
- [ ] Extend syntax coverage to the additional languages listed in the plan.
- [ ] Add the planned regex fallback for search patterns requiring look-around.
- [ ] Connect edit results to formatter and language-server diagnostics.
- [ ] Persist snapshots and checkpoints with retention, quotas and integrity checks.
- [ ] Validate edit recovery and path policy across Windows, macOS and Linux.

## Execution and permissions

- [X] Start and poll local jobs with shared process supervision ([execution](crates/mc-exec/src/session.rs)).
- [X] Capture bounded output and shape developer command results ([run](crates/mc-tools/src/run.rs)).
- [X] Anchor compiler source rows that match the workspace file ([diagnostics](crates/mc-tools/src/diagnostics.rs)).
- [X] Gate CLI shell commands on an explicit exact-command allowlist.
- [ ] Implement brokered approvals and scoped environment, filesystem and egress controls.
- [ ] Require verified OS isolation for child shell execution and protect parent and shared Git state.
- [ ] Add durable shell-output spills and checkpoint shell-side workspace changes.
- [ ] Implement platform-specific sandbox acceptance tests, including process cancellation and cleanup.

## Agent, providers and longer sessions

- [X] Run the provider and tool loop with a registry, scheduler and scripted test provider ([agent](crates/mc-agent/src/agent.rs)).
- [X] Provide cancellation and steering handles at the agent layer ([control](crates/mc-agent/src/control.rs)).
- [X] Enforce turn and token budgets and guard against repeated tool calls ([budget](crates/mc-agent/src/budget.rs), [guard](crates/mc-agent/src/guard.rs)).
- [X] Classify tool effects and schedule safe concurrent reads ([scheduler](crates/mc-agent/src/scheduler.rs)).
- [X] Canonicalize tool schemas for stable request definitions ([registry](crates/mc-agent/src/registry.rs)).
- [X] Stream Anthropic, OpenAI Responses and OpenAI-compatible requests and preserve multi-turn tool history ([providers](crates/mc-llm/src/lib.rs)).
- [X] Implement model metadata, token estimates and ledger types ([tokens](crates/mc-tokens/src/lib.rs)).
- [ ] Wire persistent usage and replay into the CLI and GPUI.
- [X] Append token ledger events through the file sink ([ledger](crates/mc-agent/src/ledger.rs)).
- [ ] Implement provider-specific deferred tool loading and freeform tool arguments.
- [ ] Implement instruction discovery, skills, project and session knowledge, and scratchpads.
- [ ] Add context compaction, forgotten-seen handling and budget-aware pruning.
- [ ] Persist session events and snapshots, rebuild transcript projections, and add session search and export.
- [ ] Add storage quota enforcement, pruning and crash-safe blob reference accounting.
- [ ] Add structured questions, plan artifacts, goal mode and fresh-context review.
- [ ] Implement ACP over stdio and MCP client discovery and elicitation.

## Frontend and verification

- [X] Build the GPUI frontend crate with a sidebar, chat view and composer ([frontend](crates/mc-frontend/src/main.rs)).
- [X] Provide activity indicators using mock data ([activity](crates/mc-frontend/src/activity.rs)).
- [ ] Connect GPUI to live core events, model selection, permissions and session state.
- [ ] Add task history, diff review and local integration controls.
- [X] Provide prototype edit and token measurement scripts ([benchmarks](bench/prototype/README.md)).
- [X] Define workspace formatting, clippy, tests and dependency checks in [CI](.github/workflows/ci.yml).
- [ ] Run end-to-end benchmarks at equal task pass rate and record token cost, retries and wall time.
- [ ] Compare worktree cold builds with and without a warmed compiler cache under matched dependency conditions.
- [ ] Package and smoke-test CLI and desktop builds on supported platforms.
