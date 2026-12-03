# Minimal code implementation checklist

Scope is the current main checkout, including local changes. Checked items have implementation evidence.
Work in delegate branches stays open until integrated. See [PLAN.md](PLAN.md) for design and acceptance criteria.

## Next up (queued 2026-12-03, in this order)

1. [ ] Test sandboxed mode on Windows without administrator rights; if heel's proxy cannot start, decide how
   sandboxed mode behaves for normal users ([sandbox](docs/sandbox.md), PLAN §19.3).
2. [ ] Block the host's loopback (`127.0.0.1:<any port>`) from sandboxed commands by default and allow chosen ports.
3. [ ] Run goal mode's verify command through the same sandbox as `run` ([goal](crates/mc-runtime/src/goal.rs)).
4. [ ] Run the ignored sandbox tests on Linux (CI or WSL, kernel 6.7+) and macOS.
5. [ ] Add crabpot as the stronger second backend behind `SandboxBackend` (sandbox user + WFP, one admin install).

Later: remote environments, T3 Code style, over our own Nostr-based mesh (crate `mc-mesh`, `mc serve`,
`RemoteSessionHandle`); design and acceptance in [PLAN §22.4](PLAN.md#224-remote-environments-over-a-nostr-mesh).

Frontend (GPUI developer, done in `da6cc3b`): network approval prompt, sandbox and retries settings pages, sandbox
badge, keyless providers. Still to check end to end against the live runtime.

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
- [X] Add Plan and Build with dispatch-time enforcement in interactive CLI and TUI ([agent](crates/mc-agent/src/agent.rs)).
- [ ] Add one-shot mode selection and GPUI parity.

## Task list, delegation and Git

- [X] Specify the session task list, stable IDs, statuses, revision checks and client views in [PLAN.md](PLAN.md).
- [X] Implement task-list add, update, reorder and read operations with revision checks ([checklist](crates/mc-checklist/src/list.rs)).
- [X] Implement in-process session mailbox with bounded correlated messages ([broker](crates/mc-task-mailbox/src/broker.rs)).
- [ ] Journal list updates and expose them in JSONL, `/tasks` and the GPUI task view.
- [X] Model child outcome links, blockers and completion evidence ([checklist](crates/mc-checklist/src/list.rs)).
- [ ] Wire live supervisor completion events to checklist items.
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
- [X] Carry the model's reason for a command into the approval prompt (`run.why` → `ApprovalRequest.reason`) ([run](crates/mc-tools/src/run.rs), [approval](crates/mc-runtime/src/approval.rs)).
- [X] Run `run` inside an OS sandbox in sandboxed mode (heel: AppContainer, Landlock + seccomp, `sandbox-exec`), with no unsandboxed fallback and an honest jailed / rules-only status ([mc-sandbox](crates/mc-sandbox), [docs](docs/sandbox.md)).
- [X] Enforce network allow/deny in the sandbox's egress proxy, ask the user for unknown hosts (`ApprovalKind::Network`) and remember the answer ([policy](crates/mc-sandbox/src/policy.rs), [grants](crates/mc-sandbox/src/grants.rs)).
- [X] Add `sandbox_mode`, network allow/deny lists and the ask timeout to settings, with a per-session override ([settings](crates/mc-settings/src/settings.rs)).
- [ ] Implement brokered approvals and scoped environment, filesystem and egress controls. *Partial:* egress is enforced by `mc-sandbox`; environment and filesystem scoping inside the sandbox are partly done (private cargo home and target, MSVC variables passed through).
- [ ] Require verified OS isolation for child shell execution and protect parent and shared Git state. *Partial:* sandboxed mode refuses to run without the sandbox; the default mode is still unsandboxed.
- [ ] Add durable shell-output spills and checkpoint shell-side workspace changes.
- [ ] Implement platform-specific sandbox acceptance tests, including process cancellation and cleanup.

## Agent, providers and longer sessions

- [X] Run the provider and tool loop with a registry, scheduler and scripted test provider ([agent](crates/mc-agent/src/agent.rs)).
- [X] Provide cancellation and steering handles at the agent layer ([control](crates/mc-agent/src/control.rs)).
- [X] Enforce turn and token budgets and guard against repeated tool calls ([budget](crates/mc-agent/src/budget.rs), [guard](crates/mc-agent/src/guard.rs)).
- [X] Classify tool effects and schedule safe concurrent reads ([scheduler](crates/mc-agent/src/scheduler.rs)).
- [X] Canonicalize tool schemas for stable request definitions ([registry](crates/mc-agent/src/registry.rs)).
- [X] Stream Anthropic, OpenAI Responses and OpenAI-compatible requests and preserve multi-turn tool history ([providers](crates/mc-llm/src/lib.rs)).
- [X] Configure several providers at once, select models as `provider/model`, and support keyless providers (`auth = "none"`) ([provider](crates/mc-runtime/src/provider.rs)).
- [X] Discover models from OpenAI-compatible `/models` endpoints, opt-in, with a 24-hour cache and Models.dev metadata ([discovery](crates/mc-runtime/src/discovery.rs)).
- [X] Retry 408, 429, 5xx and network errors with a configurable global and per-provider `RetryPolicy`, `Retry-After` support and `AgentEvent::Retrying` ([retry docs](docs/retry-settings.md)).
- [ ] Add model fallbacks and deadlines to retries, and the disconnect-after-tool-result fixture (PLAN §28.3).
- [X] Implement model metadata, token estimates and ledger types ([tokens](crates/mc-tokens/src/lib.rs)).
- [ ] Wire persistent usage and replay into the CLI and GPUI.
- [X] Append token ledger events through the file sink ([ledger](crates/mc-agent/src/ledger.rs)).
- [ ] Implement provider-specific deferred tool loading and freeform tool arguments.
- [ ] Implement instruction discovery, skills, project and session knowledge, and scratchpads.
- [ ] Add context compaction, forgotten-seen handling and budget-aware pruning.
- [ ] Persist session events and snapshots, rebuild transcript projections, and add session search and export.
- [ ] Add storage quota enforcement, pruning and crash-safe blob reference accounting.
- [ ] Add structured questions, plan artifacts, goal mode and fresh-context review. *Partial:* goal mode is done in `mc-runtime` (`Session::start_goal` / `stop_goal`, `SessionEvent::GoalChanged`, `/goal`, snapshot + SQLite `goal_json`, reducer `ChatView.goal`; [goal](crates/mc-runtime/src/goal.rs), [tests](crates/mc-runtime/tests/goal.rs)); the final-summary turn after a pass, mid-run budget enforcement and the GPUI goal row are open.
- [ ] Implement ACP over stdio and MCP client discovery and elicitation.

## Frontend and verification

- [X] Implement one-shot live approval requests and responses, with cancellation and late-response tests ([approvals](crates/mc-runtime/src/approval.rs)).
- [X] Let an approval edit the command and remember it for the session or the project ([approval](crates/mc-runtime/src/approval.rs)).
- [X] Emit uncommitted edit/write diffs and provide version-checked Undo with conflict reporting ([changes](crates/mc-changes), [undo](crates/mc-undo)).
- [X] Emit `ChangesUpdated` and restore files from the session with `undo_call` / `undo_path` ([session undo](crates/mc-runtime/src/undo.rs)).
- [X] Expose command exit code, elapsed time and truncation as typed runtime data ([run](crates/mc-tools/src/run.rs)).
- [X] Connect runtime provider setup to TOML settings and add OS credential resolve/save/delete ([settings](crates/mc-runtime/src/settings.rs), [credentials](crates/mc-settings/src/credential_store.rs)).
- [X] Map provider kinds and external model metadata to runtime protocol and model configuration ([catalog](crates/mc-runtime/src/catalog.rs)).
- [X] Add an explicit provider connection probe with typed diagnostics ([probe](crates/mc-runtime/src/probe.rs)).
- [X] Expose explicit run state, steer, a follow-up queue and resume through the session facade ([session](crates/mc-runtime/src/session.rs), [snapshot](crates/mc-runtime/src/snapshot.rs), [tests](crates/mc-runtime/tests/controls.rs)).
- [X] Restore a question or command approval that was open at save time and continue the run from its answer ([tests](crates/mc-runtime/tests/restore_prompts.rs); persisted in the SQLite chat store, chats schema v8).
- [X] Continue a stopped run from the session facade (`/continue`) and skip a repeated `/v1` or `/api` on API-root URLs ([continue](crates/mc-runtime/src/session.rs), [catalog](crates/mc-runtime/src/catalog.rs), [composer](crates/mc-runtime/src/composer.rs)).
- [X] Persist and restore chats and wire `HistoryStore` to SQLite ([chat store](crates/mc-runtime/src/chat_store.rs), [history store](crates/mc-runtime/src/history_store.rs)).
- [X] Search stored chats with FTS5 and title them from the first turn via an optional title model role ([chat store](crates/mc-runtime/src/chat_store.rs), [titles](crates/mc-runtime/src/title.rs), [fixtures](crates/mc-runtime/tests/titles.rs)).
- [X] Validate and submit bounded file and image attachments ([attachment types](crates/mc-attach/src/lib.rs), [session submission](crates/mc-runtime/src/session.rs)).
- [X] Share slash command metadata and validated `@` workspace completion with every front-end ([composer](crates/mc-runtime/src/composer.rs), B7).
- [ ] Migrate `mc-tui` (`composer.rs`, `input.rs`, `state.rs`) and `mc-cli` (`main.rs`) to `mc_runtime::composer` — their owner does this.
- [ ] Expose questions, checklist updates and live task history through session events. *Partial:* questions (`ask`, `QuestionAsked`, `answer_question`) and checklist updates are done; live task history is done for `explore`/`review`/`implement` subagents (`SessionEvent::Task`, `start_task`, `tasks`, `cancel_task`, `task` tool), with `steer_task`, per-task worktrees (`apply_task`/`discard_task`) and history persisted across resume; branch-based integration, background wake-up and goal mode are open.
- [X] Expose the `plan` tool and revision-checked checklist updates (`ChecklistChanged`, `checklist()`, `edit_checklist`) and restore them from the snapshot, including through the SQLite chat store (schema v3 `checklist_json`) ([checklist](crates/mc-checklist), [session](crates/mc-runtime/src/session.rs)).
- [X] Expose per-tool token counts, cache-hit ratios with best-effort miss causes and expensive-result hints ([agent events](crates/mc-agent/src/event.rs), [session](crates/mc-runtime/src/session.rs), [token ledger](crates/mc-tokens/src/ledger.rs)).
- [X] Stream `edit` argument deltas through the patch parser and keep the latest preview on the desktop tool row ([agent](crates/mc-agent/src/agent.rs), [events](crates/mc-agent/src/event.rs), [desktop](crates/mc-runtime/src/desktop.rs)). The session resolves hex tags against the snapshot store (`SessionEvent::PatchResolved`: current, stale, unknown, unresolved, plus the current text of each op's lines; Block/AfterBlock resolve via `mc_edit::block_extent`, else `LineTarget::BlockUnresolved`); the `unseen` check stays with execution.
- [X] Queue file and image attachments on follow-ups and enforce `allow_write` / `allow_network` without changing tool definitions ([session](crates/mc-runtime/src/session.rs), [snapshot](crates/mc-runtime/src/snapshot.rs), [settings](crates/mc-runtime/src/settings.rs), B13).

- [X] Build the GPUI frontend crate with a sidebar, chat view and composer ([frontend](crates/mc-frontend/src/main.rs)).
- [X] Provide activity indicators using mock data ([activity](crates/mc-frontend/src/activity.rs)).
- [ ] Connect GPUI to live core events, model selection, permissions and session state.
- [X] Extract shared provider and workspace setup and expose a session with prompt, live events, mode, model, cancellation and shutdown ([runtime](crates/mc-runtime/src/session.rs)).
- [X] Exercise the session from a UI-style consumer with scripted providers ([session fixtures](crates/mc-runtime/tests/session.rs)).
- [X] Bridge desktop UIs with one Tokio runtime, a reference event reducer and a recorded Build-turn fixture ([desktop](crates/mc-runtime/src/desktop.rs), [fixtures](crates/mc-runtime/src/fixtures.rs)).
- [ ] Add task history, diff review and local integration controls.
- [X] Provide prototype edit and token measurement scripts ([benchmarks](bench/prototype/README.md)).
- [X] Define workspace formatting, clippy, tests and dependency checks in [CI](.github/workflows/ci.yml).
- [ ] Run end-to-end benchmarks at equal task pass rate and record token cost, retries and wall time.
- [ ] Compare worktree cold builds with and without a warmed compiler cache under matched dependency conditions.
- [ ] Package and smoke-test CLI and desktop builds on supported platforms.

### [25.1 Session identity](PLAN.md#251-session-identity)

- [ ] Deliver the end-to-end contract. Open a session for a canonical workspace and record its model, mode, config digest and creation time. A linked worktree is a separate workspace even when it shares a Git common directory.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Return the same identity on resume and reject a mismatched workspace.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.2 Event journal](PLAN.md#252-event-journal)

- [ ] Deliver the end-to-end contract. Commit ordered events and durable state together with a cursor and operation ID. A disconnected observer can reconnect at its last acknowledged cursor.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Inject a crash between commit and publish and recover each event once in the client projection.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.3 Turn lifecycle](PLAN.md#253-turn-lifecycle)

- [ ] Deliver the end-to-end contract. Track waiting, streaming, tools, blocked and terminal phases with stable turn IDs. A provider stop, tool failure, cancellation and budget stop are different outcomes.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Deliver one terminal record per accepted turn.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.4 Command idempotency](PLAN.md#254-command-idempotency)

- [ ] Deliver the end-to-end contract. Persist caller request keys along with the normalized operation and result. A reused key with a different payload is a conflict.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Replay the same key after process restart and verify that no duplicate side effect occurs.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.5 Resume and fork](PLAN.md#255-resume-and-fork)

- [ ] Deliver the end-to-end contract. Resume from the last committed transcript boundary or fork at a named event. The fork carries transcript provenance and its own subsequent history.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Recover interrupted turns without automatically re-running a write or shell call.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.6 Session navigation](PLAN.md#256-session-navigation)

- [ ] Deliver the end-to-end contract. Search sessions by title, project and date, and export a user-visible transcript. Opaque provider data and secrets stay outside public exports.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Export a mixed session and verify consistent ordering and exclusion rules.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.7 Storage maintenance](PLAN.md#257-storage-maintenance)

- [ ] Deliver the end-to-end contract. Measure disk consumption by session and enforce explicit retention quotas. Active sessions and pinned candidates are protected from cleanup.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Interrupt cleanup, reopen storage and verify all live references still resolve.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.8 Schema migration](PLAN.md#258-schema-migration)

- [ ] Deliver the end-to-end contract. Run versioned migrations with rollback or an inspectable backup. A new reader can open an older fixture and reports unsupported newer versions.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Interrupt each migration step and retry from a known durable state.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.9 Concurrent clients](PLAN.md#259-concurrent-clients)

- [ ] Deliver the end-to-end contract. Allow CLI and desktop observers to attach to one session with one write authority. A stale client cannot overwrite newer mode, checklist or approval state.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Submit competing requests and observe a deterministic revision conflict.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [25.10 Clean shutdown](PLAN.md#2510-clean-shutdown)

- [ ] Deliver the end-to-end contract. Stop accepting new work, cancel foreground runners and flush the journal. Pending approvals and interrupted operations remain visible next time.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Close the host with a turn running and recover the recorded disposition.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.1 Task lifecycle](PLAN.md#261-task-lifecycle)

- [ ] Deliver the end-to-end contract. Integrate the task model and persist stable task IDs, attempt IDs and leases. A retry changes the attempt identity and retains the task identity.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Resume once after interruption without a duplicate budget reservation.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.2 Admission scheduler](PLAN.md#262-admission-scheduler)

- [ ] Deliver the end-to-end contract. Reserve task cost and concurrency before dispatch. Waiting tasks release execution slots but retain their remaining budget.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Queue an owner behind blocked consumers and verify it can run.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.3 Role policy](PLAN.md#263-role-policy)

- [ ] Deliver the end-to-end contract. Intersect session, workspace and role permissions before constructing a child tool set. Repository rules cannot elevate permissions or provider access.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Start an explore child and verify that writes and shell calls are refused.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.4 Mailbox broker](PLAN.md#264-mailbox-broker)

- [X] Implement the standalone bounded mailbox and correlation checks.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Reject spoofed, unknown and cross-session recipients without revealing their state.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.5 Worker transport](PLAN.md#265-worker-transport)

- [ ] Deliver the end-to-end contract. Move versioned framed messages through an inherited host-owned endpoint. Validate lengths and version before reading the payload and prevent shell inheritance.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Exercise split frames, malformed frames, abandonment and disconnect without an unbounded allocation.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.6 Message delivery](PLAN.md#266-message-delivery)

- [ ] Deliver the end-to-end contract. Journal acceptance, queueing and consumption independently of connection lifetime. A stable message ID survives retries and a worker does not consume old history again.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Recover after the sender disconnects before an acknowledgement.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.7 Dependency waits](PLAN.md#267-dependency-waits)

- [ ] Deliver the end-to-end contract. Check a wait-for graph before parking the consumer and set a deadline. Timeout or owner termination wakes the consumer with a precise outcome.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Test self-wait, indirect cycle and pending owner retry.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.8 Task worktree leases](PLAN.md#268-task-worktree-leases)

- [ ] Deliver the end-to-end contract. Pin base commits and create task branch and worktree through the trusted Git service. The parent index, dirty files and untracked files are outside the lease.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Inject interruption after ref creation and before worktree creation.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.9 Selective checkpoint](PLAN.md#269-selective-checkpoint)

- [ ] Deliver the end-to-end contract. Build a checkpoint from explicitly selected workspace paths through an isolated index. Unselected staged, ignored and untracked files remain private to the parent checkout.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Compare the checkpoint tree with the caller tip and assert only selected paths differ.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.10 Pinned dependency apply](PLAN.md#2610-pinned-dependency-apply)

- [ ] Deliver the end-to-end contract. Verify full object ID and owner checkpoint before preparing the consumer candidate. An operation ID maps to the resulting candidate commit, including when cherry-pick changes the SHA.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Retry after the ref moves and verify that the change appears once.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.11 Fresh review](PLAN.md#2611-fresh-review)

- [ ] Deliver the end-to-end contract. Review immutable base and head SHAs with line anchors and evidence. Old findings remain readable and carry their original revision.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Advance the child head and require a new review against it.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.12 Local promotion](PLAN.md#2612-local-promotion)

- [ ] Deliver the end-to-end contract. Bind approval to candidate, target and ordered inputs, then revalidate before promotion. Dirty or moved checkouts and conflicts retain the candidate for inspection.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Race two promotions and verify one successful compare-and-swap.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.13 Cleanup](PLAN.md#2613-cleanup)

- [ ] Deliver the end-to-end contract. Expire only clean inactive leases after retention and retain unmerged task refs. Disposal is explicit for an unintegrated branch.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Test a dirty abandoned worktree and an unresolved integration candidate.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [26.14 Checklist](PLAN.md#2614-checklist)

- [X] Implement the standalone revision-checked checklist and in-memory event replay.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [X] Run the acceptance fixture. Verify: Restore a list with reorders and blocked items after reconnect.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.1 File inventory](PLAN.md#271-file-inventory)

- [ ] Deliver the end-to-end contract. Index workspace-relative paths with the same ignore and boundary policy as read. Untrusted symbolic links and external roots stay outside default search scope.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Create duplicate basenames and a path with spaces and verify deterministic picker results.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.2 Incremental indexing](PLAN.md#272-incremental-indexing)

- [ ] Deliver the end-to-end contract. Update file and symbol indexes after edits, rename and filesystem changes. Watcher overflow triggers a bounded rescan and keeps stale state explicit.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Apply a bulk rename and compare the recovered index with a fresh scan.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.3 Workspace orientation](PLAN.md#273-workspace-orientation)

- [ ] Deliver the end-to-end contract. Build a compact inventory of entry points, tests, build commands and language boundaries. Each observation carries a source and an index revision.
- [ ] Add integration coverage for the boundary and recovery rules specified in this section.
- [ ] Run the acceptance fixture. Verify: Change a manifest and verify the orientation map refreshes without rereading the whole repo.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.4 Versioned LSP documents](PLAN.md#274-versioned-lsp-documents)

- [ ] Deliver the end-to-end contract. Use monotonic document versions per server and workspace; send open/change/close notifications only for tracked documents.
- [ ] Verify the boundary condition. Reject diagnostics for a closed document and label versionless diagnostics as unverified.
- [ ] Run the acceptance fixture. Delay a diagnostic until after a second edit and verify the stale row cannot authorize a patch.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.5 Symbol and reference queries](PLAN.md#275-symbol-and-reference-queries)

- [ ] Deliver the end-to-end contract. Return qualified names, kinds, ranges, workspace paths and snapshot IDs; paginate deterministic results.
- [ ] Verify the boundary condition. Fallback to a text match where a grammar or language server is unavailable.
- [ ] Run the acceptance fixture. Find the same symbol name in two packages and verify each result opens the intended file.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.6 Selective rereads](PLAN.md#276-selective-rereads)

- [ ] Deliver the end-to-end contract. Expose fresh, unchanged and changed-range responses based on file content and previous reads.
- [ ] Verify the boundary condition. Search excerpts and truncated rows cannot substitute for a complete read.
- [ ] Run the acceptance fixture. Change one line externally and verify only reviewed lines become editable.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.7 Patch previews](PLAN.md#277-patch-previews)

- [ ] Deliver the end-to-end contract. Project incoming patches against the declared base version before touching disk.
- [ ] Verify the boundary condition. A streaming preview is provisional and can be invalidated by parser errors or version drift.
- [ ] Run the acceptance fixture. Split a patch across transport chunks and compare the final preview with the applied diff.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.8 Crash-safe edit transactions](PLAN.md#278-crash-safe-edit-transactions)

- [ ] Deliver the end-to-end contract. Journal old and intended content IDs, affected paths and an operation ID before the first file replacement.
- [ ] Verify the boundary condition. Stop and surface a conflict when actual content matches neither version.
- [ ] Run the acceptance fixture. Inject interruption after each file write and inspect recovery against user edits.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.9 Selective undo](PLAN.md#279-selective-undo)

- [X] Deliver the end-to-end contract. List changed files and restore selected revisions through the same protection checks as edits.
- [X] Verify the boundary condition. A later user edit blocks automatic restoration for that file.
- [X] Run the acceptance fixture. Undo two of three changes and verify unselected and externally modified files survive.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.10 Formatter integration](PLAN.md#2710-formatter-integration)

- [ ] Deliver the end-to-end contract. Use configured formatter commands and preview formatter changes with fresh tags.
- [ ] Verify the boundary condition. Preserve agent edits and expose formatter failure separately from test failure.
- [ ] Run the acceptance fixture. Exercise formatting, no-op, failure and cancellation with a local fixture.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.11 Binary and large inputs](PLAN.md#2711-binary-and-large-inputs)

- [ ] Deliver the end-to-end contract. Recognize supported encodings and attachment types before rendering or indexing.
- [ ] Verify the boundary condition. Bound reads and return typed limits with an available narrower selector.
- [ ] Run the acceptance fixture. Include invalid UTF-8, an oversized single line and an ignored generated file.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [27.12 Monorepo project discovery](PLAN.md#2712-monorepo-project-discovery)

- [ ] Deliver the end-to-end contract. Identify package roots, dependency edges and available task commands from declared manifests.
- [ ] Verify the boundary condition. Cache results per manifest snapshot and allow explicit workspace overrides.
- [ ] Run the acceptance fixture. Change one subpackage manifest and verify only dependent inventory entries refresh.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.1 Provider configuration](PLAN.md#281-provider-configuration)

- [ ] Deliver the end-to-end contract. Store model IDs, supported controls, endpoint rules and credential references separately.
- [ ] Verify the boundary condition. Resolve config precedence without echoing secrets; only explicit probes spend provider usage.
- [ ] Run the acceptance fixture. Test malformed config and a model that does not implement an optional control.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.2 Streaming transport](PLAN.md#282-streaming-transport)

- [ ] Deliver the end-to-end contract. Decode incremental frames into stable response, tool, summary and usage events.
- [ ] Verify the boundary condition. Reject unfinished tool arguments and bound malformed or oversized frames.
- [ ] Run the acceptance fixture. Replay fixtures split across byte boundaries and verify the same terminal event.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.3 Retry and fallbacks](PLAN.md#283-retry-and-fallbacks)

- [ ] Deliver the end-to-end contract. Classify rate limits, connection failures, cancellation and provider errors with distinct outcomes.
- [ ] Verify the boundary condition. Honor deadlines and permitted routing choices; retain committed tool effects across attempts.
- [ ] Run the acceptance fixture. Disconnect after a tool result and assert it is not executed twice.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.4 Model changes](PLAN.md#284-model-changes)

- [ ] Deliver the end-to-end contract. Preserve user-visible history, tool results and accumulated usage when a model changes between turns.
- [ ] Verify the boundary condition. Keep old opaque blocks restricted to their originating replay scope.
- [ ] Run the acceptance fixture. Switch between adapter types after a tool turn and inspect the next request.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.5 Public reasoning summaries](PLAN.md#285-public-reasoning-summaries)

- [ ] Deliver the end-to-end contract. Show waiting, thinking, responding and tool activity with separate summary display.
- [ ] Verify the boundary condition. Export only provider-designated summary text and report reasoning usage without double counting.
- [ ] Run the acceptance fixture. Interleave hidden and public events and verify both terminal and JSONL projections.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.6 Context allocation](PLAN.md#286-context-allocation)

- [ ] Deliver the end-to-end contract. Reserve capacity for instructions, recent turns, required tool pairs and the next response.
- [ ] Verify the boundary condition. Expose shortages before dispatch and preserve references when eliding large results.
- [ ] Run the acceptance fixture. Use a low-context fixture and verify important tool pairs stay together.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.7 Compaction and recall](PLAN.md#287-compaction-and-recall)

- [ ] Deliver the end-to-end contract. Record a compact summary with evidence handles and the original transcript range.
- [ ] Verify the boundary condition. Invalidate editable evidence removed from the live context and retain required opaque data separately.
- [ ] Run the acceptance fixture. Compact past a read and verify that an edit requests fresh source evidence.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.8 Instructions and skills](PLAN.md#288-instructions-and-skills)

- [ ] Deliver the end-to-end contract. Resolve layered project instructions, imports and explicitly selected skills with provenance.
- [ ] Verify the boundary condition. Reject cyclic imports and guard nested instruction discovery by workspace policy.
- [ ] Run the acceptance fixture. Test deterministic precedence on a monorepo with sibling instruction files.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.9 Project knowledge](PLAN.md#289-project-knowledge)

- [ ] Deliver the end-to-end contract. Store scoped notes with source, revision, author and expiry policy.
- [ ] Verify the boundary condition. A shared note does not grant permission or inherit unseen file access.
- [ ] Run the acceptance fixture. Expire a stale note and verify the transcript still identifies the evidence it used.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [28.10 Usage and budget](PLAN.md#2810-usage-and-budget)

- [ ] Deliver the end-to-end contract. Track spend and usage per request, attempt, worker and completed task.
- [ ] Verify the boundary condition. Keep estimates distinct from billed values and fail explicitly when a required price is unknown.
- [ ] Run the acceptance fixture. Reconcile cache and reasoning counters after a model switch and delegated retry.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.1 Action approvals](PLAN.md#291-action-approvals)

- [ ] Deliver the end-to-end contract. Bind grants to the canonical action, workspace, permissions, revision and expiry.
- [ ] Verify the boundary condition. Reject a stale grant before dispatch and retain a usable audit trail.
- [ ] Run the acceptance fixture. Modify one parameter after approval and verify a fresh decision is required.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.2 Process isolation](PLAN.md#292-process-isolation)

- [ ] Deliver the end-to-end contract. Enforce workspace and process boundaries for generic development jobs.
- [ ] Verify the boundary condition. Report each available platform guarantee and withhold child shell execution when its required isolation is unavailable.
- [ ] Run the acceptance fixture. Use benign fixtures for permitted reads, denied paths and descendant cleanup.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.3 Build environment](PLAN.md#293-build-environment)

- [ ] Deliver the end-to-end contract. Supply task-local targets and an explicit environment allowlist with an optional shared compiler cache.
- [ ] Verify the boundary condition. Keep provider credentials, unrelated user variables and mailbox endpoints out of build subprocesses.
- [ ] Run the acceptance fixture. Check an isolated child's environment and compare matched cold and warm build workloads.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.4 Output artifacts](PLAN.md#294-output-artifacts)

- [ ] Deliver the end-to-end contract. Store bounded output locally with stable handles and page offsets.
- [ ] Verify the boundary condition. Indicate truncation and expire artifacts according to session policy.
- [ ] Run the acceptance fixture. Run a verbose fixture with long and short rows and verify both memory cap and retained tail.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.5 Job control](PLAN.md#295-job-control)

- [ ] Deliver the end-to-end contract. Expose foreground and background jobs with owner, deadline, output cursor and termination state.
- [ ] Verify the boundary condition. Closing a terminal view cannot silently change the job ownership policy.
- [ ] Run the acceptance fixture. Cancel a process with descendants and confirm a terminal outcome and cleanup.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.6 Verification runner](PLAN.md#296-verification-runner)

- [ ] Deliver the end-to-end contract. Run configured build, lint and test checks with explicit project root and duration limits.
- [ ] Verify the boundary condition. Keep pass, fail, skipped and unverified results distinct.
- [ ] Run the acceptance fixture. Run multiple checks with one timeout and verify the candidate carries an incomplete result.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.7 Diagnostic provenance](PLAN.md#297-diagnostic-provenance)

- [ ] Deliver the end-to-end contract. Tie displayed compiler lines to matching file content and capture the exact visible bytes.
- [ ] Verify the boundary condition. Bare locations and stale or truncated text cannot grant full-line visibility.
- [ ] Run the acceptance fixture. Use matching, changed and truncated rows in one fixture.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.8 MCP client](PLAN.md#298-mcp-client)

- [ ] Deliver the end-to-end contract. Discover configured tools and resources with provenance, timeouts and permission checks.
- [ ] Verify the boundary condition. Server data does not modify client authority or authorize another tool.
- [ ] Run the acceptance fixture. Test a changed schema and declined elicitation without invoking the requested operation.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.9 ACP host](PLAN.md#299-acp-host)

- [ ] Deliver the end-to-end contract. Support editor prompt, cancellation, permissions, modes and ordered events over versioned stdio.
- [ ] Verify the boundary condition. Keep diagnostics separate from protocol output and preserve tool results across reconnect.
- [ ] Run the acceptance fixture. Drive a fake editor client through cancel and resume and validate events.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.10 Automation hooks](PLAN.md#2910-automation-hooks)

- [ ] Deliver the end-to-end contract. Run explicitly configured development hooks with declared inputs and a bounded runtime.
- [ ] Verify the boundary condition. Repository content cannot grant new hook permissions.
- [ ] Run the acceptance fixture. Run passing, denying and timed-out fixtures and inspect how each affects the turn.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [29.11 Attachment pipeline](PLAN.md#2911-attachment-pipeline)

- [ ] Deliver the end-to-end contract. Resolve text, images and allowed editor buffers into typed bounded inputs.
- [ ] Verify the boundary condition. Report unsupported types and unavailable media capability before submitting a turn.
- [ ] Run the acceptance fixture. Attach one saved file and one unsaved buffer and verify each version is labelled.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.1 Terminal composer](PLAN.md#301-terminal-composer)

- [ ] Deliver the end-to-end contract. Support slash commands, mentions, draft navigation, Unicode and paths containing spaces.
- [ ] Verify the boundary condition. Keep menu selection independent of prompt submission and preserve the draft on errors.
- [ ] Run the acceptance fixture. Complete a path while editing mid-line, dismiss suggestions and submit exactly once.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.2 Terminal lifecycle](PLAN.md#302-terminal-lifecycle)

- [ ] Deliver the end-to-end contract. Restore terminal state on successful exit, interruption and partial initialization failure.
- [ ] Verify the boundary condition. A narrow terminal must still provide input, status and a route to exit.
- [ ] Run the acceptance fixture. Exercise rendering at small sizes and run a real terminal smoke test on each platform.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.3 Desktop connection](PLAN.md#303-desktop-connection)

- [ ] Deliver the end-to-end contract. Consume ordered shared host events in GPUI and resume from an acknowledged cursor.
- [ ] Verify the boundary condition. Keep mock data visibly separate from live session and approval state.
- [ ] Run the acceptance fixture. Reconnect a window during a tool call and compare the state with headless replay.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.4 Workflow controls](PLAN.md#304-workflow-controls)

- [ ] Deliver the end-to-end contract. Show Plan or Build and the current model throughout the session.
- [ ] Verify the boundary condition. Apply changes at a safe boundary and enforce Plan restrictions in the dispatcher.
- [ ] Run the acceptance fixture. Switch mode during an active turn and verify mutations remain blocked until the transition.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.5 Diff review](PLAN.md#305-diff-review)

- [ ] Deliver the end-to-end contract. Show base, head, candidate, checks and approval scope on a unified review screen.
- [ ] Verify the boundary condition. Invalidate approval when any pinned input changes and retain historical findings.
- [ ] Run the acceptance fixture. Advance the target and verify the review can refresh without losing previous evidence.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.6 Accessibility](PLAN.md#306-accessibility)

- [ ] Deliver the end-to-end contract. Provide keyboard navigation, labelled focus, readable contrast and text status.
- [ ] Verify the boundary condition. Color and glyph shapes are supplementary to readable state.
- [ ] Run the acceptance fixture. Complete prompt, approval, review and exit workflows without color or mouse input.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.7 Diagnostics and support](PLAN.md#307-diagnostics-and-support)

- [ ] Deliver the end-to-end contract. Report version, config sources, workspace and verified runtime capabilities.
- [ ] Verify the boundary condition. Exclude secrets and provider-private reasoning from optional support bundles.
- [ ] Run the acceptance fixture. Simulate provider, journal and job errors and inspect the exported bundle.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.8 Deterministic benchmarks](PLAN.md#308-deterministic-benchmarks)

- [ ] Deliver the end-to-end contract. Run versioned tasks against scripted providers and fixture repositories.
- [ ] Verify the boundary condition. Score correct outcomes and verification before comparing cost.
- [ ] Run the acceptance fixture. Repeat the same suite from clean state and compare result manifests.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.9 Live evaluation](PLAN.md#309-live-evaluation)

- [ ] Deliver the end-to-end contract. Measure successful tasks, tokens, cost, wall time, retries and interventions across selected providers.
- [ ] Verify the boundary condition. Compare matched inputs and distinguish unknown usage from zero usage.
- [ ] Run the acceptance fixture. Publish a repeatable matrix and record outcome counts before reporting savings.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.10 Build performance](PLAN.md#3010-build-performance)

- [ ] Deliver the end-to-end contract. Measure queue, dependency, compile, link and test times with isolated target directories.
- [ ] Verify the boundary condition. Record cache warmness and use matched dependencies when comparing sccache and plain Cargo.
- [ ] Run the acceptance fixture. Run repeated cold and warm workloads and report dispersion as well as median.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.11 Packaging and updates](PLAN.md#3011-packaging-and-updates)

- [ ] Deliver the end-to-end contract. Produce platform-specific packages with build revision, checksums and supported schema versions.
- [ ] Verify the boundary condition. Failed upgrades preserve old sessions and provide a usable recovery path.
- [ ] Run the acceptance fixture. Install, upgrade, open a saved session and exercise rollback in an isolated fixture.
- [ ] Record the observed result, revision and supported entry point as completion evidence.

### [30.12 Release gates](PLAN.md#3012-release-gates)

- [ ] Deliver the end-to-end contract. Require formatting, lint, unit and integration tests plus platform-specific smoke evidence.
- [ ] Verify the boundary condition. Track skipped capabilities and fixtures as explicit release exclusions.
- [ ] Run the acceptance fixture. Rebuild a release candidate from its tag and compare the documented capabilities.
- [ ] Record the observed result, revision and supported entry point as completion evidence.
