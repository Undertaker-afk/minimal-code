# Crate reference

One entry per current workspace member. "Public surface" names the exports that other crates actually use; it is
not an exhaustive API dump. Dependency direction and the layering rule are in [architecture.md](architecture.md).

## Primitives

### `mc-core`

- **Purpose:** shared ids and a closed error taxonomy, deliberately with no behaviour
  ([src/lib.rs](../crates/mc-core/src/lib.rs)).
- **Public surface:** `PathKey` (workspace-relative `/`-separated path), `Tag(u16)` (4 hex digits, `Tag::parse`),
  `VersionId(u32)`, `LineNo` (u32, 1-based), `Anchor { path, tag, line }`, `ErrorKind` with byte-stable
  `as_str()` names (`missing_tag`, `stale`, `unseen`, `protected`, …).
- **Used by:** almost every other crate. Keeping it dependency-free is the base of the layering rule.
- **Tests:** inline `tag_roundtrip`.

### `mc-text`

- **Purpose:** turn raw bytes into the compact numbered text the model sees, while preserving enough metadata to
  write the original framing back ([src/lib.rs](../crates/mc-text/src/lib.rs)).
- **Public surface:** `Normalized`, `Eol`, `DecodeError`; `LineRange`, `ReadOpts`, `ReadHeader`, `ReadOutput`,
  `Continuation`, `format_header`, `format_read_row`, `merge_ranges`, `render_read`, `next_page_selector`;
  `render_preview`, `PreviewEdit`, `PreviewOutput` and the `ADDED_RUN_*` limits.
- **Semantics:** display text is LF without BOM; `Eol` and the BOM flag are retained so a later write restores the
  original framing. Mixed endings are normalised to LF. Column-capped rows are *not* marked fully seen.
- **Modules:** `normalize`, `render`, `preview`.

### `mc-patch`

- **Purpose:** parse LinePatch without knowing anything about files
  ([src/lib.rs](../crates/mc-patch/src/lib.rs)).
- **Public surface:** `parse`, `parse_events`, `Parser`, `PatchBuilder`; the AST `Patch`, `Section`, `Op`,
  `OpHeader`, `Loc`, `Span`, `Reg`, `TagRef`, `Warning`, `WarningKind`, `ParseError`; streaming `PatchEvent`;
  `JsonInputDecoder`, `JsonPatchStream`, `parse_json`; and `LARK_GRAMMAR` for OpenAI custom tools.
- **Ops:** `Put` (range/block/gap plus `+` rows), `Cut` (optionally into a named register), `Paste` (from a
  register), `Rem` (delete file), `Mv` (move/rename). See [ast.rs](../crates/mc-patch/src/ast.rs).
- **Invariant:** `Parser::feed(chunk)`/`finish()` must produce the same event stream for any chunking of the same
  text; `PatchBuilder` folds those events into a `Patch`.
- **Tests:** [tests/parser.rs](../crates/mc-patch/tests/parser.rs), [tests/spec.rs](../crates/mc-patch/tests/spec.rs),
  [tests/stream.rs](../crates/mc-patch/tests/stream.rs), plus proptest and a separate fuzz target.

### `mc-store`

- **Purpose:** the harness-side memory of file versions and visibility
  ([src/lib.rs](../crates/mc-store/src/lib.rs)).
- **Public surface:** `Store`, `Snapshot`, `Version`, `Origin`, `Provenance`, `CallId`, `RecordOutcome`,
  `NoopVerdict`, `Budget`, `ResolveError`, `StoreError` and the `DEFAULT_*`/`NOOP_HARD_LIMIT` constants;
  `SeenSet`; `LineMap`, `AnchorLoc`, `MappedLoc`, `MappedKind`, `RemapFail`; `mint_tag`, `content_hash`,
  `canonical_bytes`, `payload_hash`, `is_register_name`, `Minted`.
- **Facts worth knowing:** tags are the low 16 bits of xxh3-64 over text with trailing whitespace/CR stripped per
  line; a path keeps at most four versions; the store caps paths, versions and retained text (64 MiB default).
- **Tests:** [mc-edit's engine tests](../crates/mc-edit/tests/spec.rs) exercise the store end-to-end; remap and
  register cases are also covered there.

### `mc-syntax`

- **Purpose:** tree-sitter structure without UI concerns
  ([src/lib.rs](../crates/mc-syntax/src/lib.rs)).
- **Public surface:** `Lang`, `SyntaxCache`, `Outline`, `Symbol`, `LineRange` (re-export), the cache constants,
  and thread-local convenience functions `outline`, `block_end`, `enclosing_chain`, `has_parse_errors`,
  `first_parse_error`, `symbols`, `find_symbols`.
- **Languages wired in `Cargo.toml`:** Bash, C, C++, Go, JavaScript, JSON, Markdown, Python, Rust, TOML,
  TypeScript and YAML.
- **Contracts:** `symbols`/`find_symbols` return `None` when no tree is produced, `Some([])` when the file parses
  but nothing matches. Qualified symbol queries treat `.` and `::` as the same separator and allow a longer
  matching path suffix.
- **Tests:** [syntax_tests.rs](../crates/mc-syntax/tests/syntax_tests.rs),
  [outline_tokens.rs](../crates/mc-syntax/tests/outline_tokens.rs), [symbols.rs](../crates/mc-syntax/tests/symbols.rs).

### `mc-fs`

- **Purpose:** the workspace boundary for every file operation
  ([src/lib.rs](../crates/mc-fs/src/lib.rs)).
- **Public surface:** `WorkspaceFs` with `new`, `with_config`, `resolve_path`, `resolve_existing_file`,
  `resolve_suffix`, `check_writable`, `read_file[_with_policy]`, `write_file[_with_policy]`, `list_directory`,
  `delete_file_with_policy`, `rename_file_with_policy`, `check_external_change`, `detect_generated`;
  `FsConfig`, `AccessPolicy`, `ResolvedPath`, `ProtectedConfig`, `GeneratedConfig`, `GeneratedReason`,
  `GeneratedDetector`, `AtomicWriteOptions`, `WriteStrategy`, `WriteResult`, `FileMeta`, `ReadResult`,
  `ExternalChange`, `FileEncoding`, `FsError`.
- **Invariants:** paths are workspace-relative with `/` separators; `.git/` and `.mc/` are protected by default;
  writes are atomic; generated files and external changes are detected before an edit is allowed.
- **Tests:** [tests/fs_tests.rs](../crates/mc-fs/tests/fs_tests.rs).

### `mc-search`

- **Purpose:** ripgrep-family search whose output is directly edit-ready
  ([src/lib.rs](../crates/mc-search/src/lib.rs)).
- **Public surface:** `SearchRequest { pattern, path, opts }`, `SearchResult`, `FileHits`, `DisplayedLine`,
  `SearchOpts`, `SearchError`, `TagProvider`, `Xxh3TagProvider`, `default_tag`, `search`, `search_with_tags`.
- **Opts string:** `i`, `F` (literal), `w`, `ctx=N`, `files`, `skip=N`, `max=N`, `multiline`. Results carry displayed
  line numbers, remaining counts, binary-file skips and a `next_skip` for pagination.
- **Visibility rule:** shown match/context lines are recorded as seen separately from a full file read.
- **Tests:** [tests/search_tests.rs](../crates/mc-search/tests/search_tests.rs).

### `mc-shape`

- **Purpose:** pure, process-free shaping of captured command output
  ([src/lib.rs](../crates/mc-shape/src/lib.rs)).
- **Public surface:** `shape`, `ShapingRequest`, `ShapedOutput`, `ShapingReport`, `Step`, `StepSaving`,
  `RunStatus`, `format_header`; modules `pipeline`, `compress`, `redact`.
- **Pipeline order:** strip ANSI → normalise carriage-return progress → redact secrets → collapse duplicates →
  select/command compressor → head/tail with an `out://N:A-B` recovery handle. Every step records before/after
  byte and line counts for the ledger.
- **Law:** only output the model will never need verbatim is compressed; the handle always remains.

### `mc-exec`

- **Purpose:** run local processes with a scrubbed environment and bounded output
  ([src/lib.rs](../crates/mc-exec/src/lib.rs)).
- **Public surface:** `Session`, `Config`, `Event`, `Outcome`, `JobId`, `Output`, `OutputLine`, `Stream`,
  `ShellInfo`, `ShellKind`, `Error`, `DEFAULT_WAIT`, `MAX_WAIT`, `MAX_LIVE_JOBS`, `MAX_CAPTURE_BYTES`.
- **Platform detail:** Unix uses `process-wrap` process groups with `libc`; Windows uses `win32job` with
  `KILL_ON_JOB_CLOSE`. Versions are pinned with `=` in `Cargo.toml`. Shaping is deliberately *not* here.
- **Tests:** [tests/session.rs](../crates/mc-exec/tests/session.rs) covers capture caps, cwd, environment
  scrubbing, exit codes and killing sleepers.

### `mc-tokens`

- **Purpose:** tokenizers, prices and the ledger types
  ([src/lib.rs](../crates/mc-tokens/src/lib.rs)).
- **Public surface:** `ModelRegistry`, `ModelSpec`, `ModelPrice`, `PricePerMillionTokens`, `TokenizerKind`,
  `LifetimeCost`, `cost`, `lifetime_cost`; `Tokenizer`, `TiktokenTokenizer`, `TiktokenEncoding`,
  `ClaudeEstimator`, `ClaudeMultipliers`, `ClaudeContentKind`; `Ledger`, `LedgerEvent`, `LedgerIndex`, `Usage`,
  `ToolAggregate`, `TaskAggregate`; `TokenError`, `Result`.
- **Facts:** registry validation parses the tokenizer string and rejects unknown tokenizers and non-finite/negative
  prices. `lifetime_cost` implements the input/output lifetime model in [PLAN.md §2.2](../PLAN.md#22-lifetime-cost-of-a-token).
- **See:** [models-config.md](models-config.md).

### `mc-llm`

- **Purpose:** provider clients and a common event stream
  ([src/lib.rs](../crates/mc-llm/src/lib.rs)).
- **Public surface:** `Provider` trait (`caps`, `stream`, optional `count_tokens`), `Request`, `Message`,
  `ContentBlock`, `Tool`, `ToolResultBlock`, `OpaqueBlock`, `Usage`, `Event`, `StopReason`, `Event` variants,
  `Caps`, `CacheBreakpoint`, `CacheScope`, `SseParser`, `SseEvent`, `LlmError`, `ModelId`; providers
  `AnthropicProvider`, `OpenAiResponsesProvider`, `OpenAiCompatibleProvider` with `*_request_json` helpers.
- **Contracts:** `ToolUse` blocks keep their position in `content` on every backend; tool arguments are parsed and
  recovered from stringified JSON (`recovered: bool` on `ToolCallEnd`); opaque provider blocks are replayed
  without interpretation; the SSE parser handles split UTF-8, CRLF, comments and multi-line data.
- **Tests:** request-shape golden tests for all three backends and two-turn tool conversations live in
  [src/lib.rs](../crates/mc-llm/src/lib.rs); `examples/smoke.rs` is a manual example.

### `mc-checklist`

- **Purpose:** pure, transport-free task-list model
  ([src/lib.rs](../crates/mc-checklist/src/lib.rs)).
- **Public surface:** `Checklist`, `ChecklistItem`, `ItemId`, `Status`, `TaskRef`, `ChildOutcome`, `Op`,
  `Update`, `Revision`, `Event`, `EventKind`, `Error`.
- **Invariants:** stable ids, four statuses, revision-checked add/update/reorder; a stale revision is rejected
  rather than merged; each accepted op emits one self-contained replay event. Persistence, JSONL, transport and
  UI are explicitly out of scope.
- **Tests:** inline unit tests in [list.rs](../crates/mc-checklist/src/list.rs).

### `mc-task-mailbox`

- **Purpose:** in-process, bounded, session-scoped agent-to-agent broker
  ([src/lib.rs](../crates/mc-task-mailbox/src/lib.rs)).
- **Public surface:** `Broker`, `TaskHandle`, `Clock`, `ManualClock`, `SystemClock`, `Error`, `Result` and the
  message/event types re-exported from `types`.
- **Model:** the handle authenticates the sender; requests open an exchange keyed by `MessageId`; replies are
  accept/propose/decline/resolve; delivery is two-phase (`poll` then `ack`) so unacked items can be requeued with a
  higher attempt. Sends/replies are idempotent on a client key; dependency waits are explicit and cycles rejected.
- **Out of scope here:** framing/transport, journal recovery, Git promotion, orchestration. See
  [PLAN.md §21.3.6](../PLAN.md#213-subagents).
- **Tests:** [tests/broker.rs](../crates/mc-task-mailbox/tests/broker.rs).

## Engine and loop

### `mc-edit`

- **Purpose:** apply a LinePatch call, atomically
  ([src/lib.rs](../crates/mc-edit/src/lib.rs)).
- **Public surface:** `apply`, `EditCtx`, `EditOptions`, `PatchInput`, `replace`, `ReplaceRequest`, `EditOutcome`,
  `Status`, `FileChange`, `WrittenFile`, `FileReport`, `Ledger`, `Recovery`, `EditError`, `FailKind`,
  `DEFAULT_MAX_EXPANDED_LINES`; module `messages` for byte-stable error text.
- **Pipeline:** parse → load/re-stat every path → resolve tags and remap through version chains → seen-line check →
  fill registers and merge same-path sections → apply in authored order → all-or-nothing atomic writes with rollback
  → record new versions and seen lines. A parse error rejects the whole call.
- **Options:** seen-line enforcement, generated-file blocking, column cap, `AccessPolicy`, amplification limit,
  tree-sitter identity/parse-regression checks (all on by default).
- **Tests:** [ops.rs](../crates/mc-edit/tests/ops.rs), [safety.rs](../crates/mc-edit/tests/safety.rs),
  [spec.rs](../crates/mc-edit/tests/spec.rs), [replace.rs](../crates/mc-edit/tests/replace.rs),
  [prop.rs](../crates/mc-edit/tests/prop.rs).

### `mc-agent`

- **Purpose:** UI-agnostic loop, tool registry and scheduling
  ([src/lib.rs](../crates/mc-agent/src/lib.rs)).
- **Public surface:** `Agent`, `AgentConfig`, `AgentError`; `Tool`, `ToolCtx`, `ToolResult`, `LedgerInfo`,
  `WritePaths`, `Effect`, `classify`; `ToolRegistry`, `canonical`, `canonical_string`, `DefinitionOptions`;
  `scheduler::{dependencies, run_jobs, Job, Outcome}`; `Budget`, `BudgetKind`, `BudgetState`; `AgentHandle`;
  `AgentEvent`, `EventSink`, `FinishReason`, `RunSummary`, `ResultOrigin`, `InjectKind`; `Transcript` and entry
  types; `LedgerSink`, `NullLedger`, `MemoryLedger`, `FileLedger`; `build_system_prompt`, `PromptParts`,
  `PromptVariant`; guards and `testing::{Script, ScriptedProvider}`.
- **Loop:** request → stream → guard → schedule → append results → repeat. The system prompt and tool definitions
  are frozen into a prefix for prompt caching; the transcript is append-only across turns and model switches.
- **Tests:** [loop_basic.rs](../crates/mc-agent/tests/loop_basic.rs), [budget.rs](../crates/mc-agent/tests/budget.rs),
  [guards.rs](../crates/mc-agent/tests/guards.rs), [scheduling.rs](../crates/mc-agent/tests/scheduling.rs),
  [steering.rs](../crates/mc-agent/tests/steering.rs).
- **See:** [tools-and-agent.md](tools-and-agent.md).

### `mc-tools`

- **Purpose:** the concrete tool functions over a shared `ToolContext`
  ([src/lib.rs](../crates/mc-tools/src/lib.rs)).
- **Public surface:** `read`, `search`, `write`, `RunTool`, `RunApproval`, `integrate_run_output`,
  `anchor_diagnostics`, `SyntaxOutline`, `OutlineSource`, `OutlineRequest`, `OutlineRendered`, `ToolContext`,
  `ToolOutput`, `SeenRecord`, `LineSpan`, and constants `READ_WINDOW` (300), `DIR_ENTRY_CAP`, `DIR_DEPTH`,
  `DIR_PAGE`, `OUTLINE_MIN_LINES`.
- **Shape:** functions take JSON argument strings and return `ToolOutput { text, is_error, seen }`; the `Tool`
  trait lives in `mc-agent`. `ToolContext` holds `WorkspaceFs`, `Store`, `turn`, `call_id` and an optional
  `OutlineSource`.
- **Internal modules:** `resolve` (literal paths before selectors), `selector`, `dirlist`, `outline_syntax`,
  `diagnostics`, `messages`.
- **Tests:** [tools.rs](../crates/mc-tools/tests/tools.rs),
  [outline_syntax.rs](../crates/mc-tools/tests/outline_syntax.rs).

### `mc-runtime`

- **Purpose:** the shared host for front-ends
  ([src/lib.rs](../crates/mc-runtime/src/lib.rs)).
- **Public surface:** `AgentHost`, `HostConfig`, `ModelSwitch`, `load_registry`; `ProviderFactory`,
  `default_provider_factory`, `provider`; `WorkspaceTool`, `ApprovedCommands`, `workspace_registry`; `Session`,
  `SessionEvents`, `SessionEvent`, `SessionError`, `SessionInfo`, `Mode`, `RunId`.
- **Division of labour:** `host.rs` validates the model, reads `AGENTS.md`/`CLAUDE.md` and builds the agent;
  `provider.rs` resolves endpoints from environment or the OpenCode config; `tools.rs` registers `run` (opt-in),
  `read`, `search`, `edit`, `write`; `session.rs` is the UI-safe facade.
- **Tests:** [tests/session.rs](../crates/mc-runtime/tests/session.rs) drives the facade with scripted providers —
  this is the reference for a future GPUI integration.

## Front-ends

### `mc-cli`

- **Purpose:** headless `mc` binary; no GPUI link
  ([Cargo.toml](../crates/mc-cli/Cargo.toml), [src/main.rs](../crates/mc-cli/src/main.rs)).
- **Modes:** one-shot (`-p` or positional), interactive REPL (`-i`), terminal UI (`--tui`), plain or `--json`
  output. `--max-usd`, `--bare` and repeated `--allow-run` feed `HostConfig`.
- **Output:** plain mode streams text deltas to stdout and tool/errors to stderr; JSONL mode emits the event
  contract described in the JSONL section of [cli-tui-gpui.md](cli-tui-gpui.md). Exit codes: `0` done, `1`
  error/other, `2` budget, `3` needs-user.
- **Tests:** one inline test builds an agent with a scripted provider and reads a fixture file.

### `mc-tui`

- **Purpose:** Ratatui/crossterm front-end and shared prompt helpers
  ([src/lib.rs](../crates/mc-tui/src/lib.rs)).
- **Public surface:** `run_tui`, `TuiOutcome`, `command_help`, `prepare_prompt`; internal `composer`, `input`,
  `state`, `terminal`, `theme`, `view`, `icons`.
- **Behaviour:** one prompt in flight; agent events drive the view; suggestions for `/model`, slash commands and
  `@file` paths; `TerminalGuard` restores the terminal on exit; cancel on quit. The CLI uses the same
  `prepare_prompt` so both terminal modes expand mentions identically.
- **Tests:** none yet at process level (see [TODO.md](../TODO.md#cli-and-live-testing)).

### `mc-frontend`

- **Purpose:** GPUI desktop design app, currently mock-driven
  ([src/main.rs](../crates/mc-frontend/src/main.rs)).
- **Modules:** `theme`, `chat`, `chat_view`, `sidebar`, `sidebar_size`, `settings`, `composer`, `attachments`,
  `activity`, `dot_matrix`, `mock`, `run`, `run_view`, `approval`, `approval_view`, `changes`, `changes_view`,
  `chat_management`.
- **Flags:** `--mock` fills the app with sample chats, `--show settings|diff`, `--theme light`. Keybindings:
  Ctrl+K palette, Ctrl+, settings, Ctrl+N new chat, Ctrl+B sidebar.
- **Status:** **Current** — UI state, mock activity, approval cards, diff preview and composer are implemented in
  memory. **Planned** — live events, model selection, permissions and session state via `mc-runtime::Session`
  ([PLAN.md §22.1.1](../PLAN.md#2211-first-gpui-backend-handoff)); the crate has no dependency on the core today.
  Local design notes: [PLAN.md](../crates/mc-frontend/PLAN.md) and [RESEARCH.md](../crates/mc-frontend/RESEARCH.md).

### `mc-patch-fuzz` (separate crate)

- **Purpose:** libfuzzer target for `mc_patch::parse`
  ([Cargo.toml](../crates/mc-patch/fuzz/Cargo.toml)).
- **Status:** present in the tree but not a workspace member; run it with cargo-fuzz, not `cargo test --workspace`.

## In progress on a branch — not in the baseline tree

### `mc-db`

- **Status:** **Implemented, pending merge** at local commit `46e2238` (owner-reported: `cargo test -p mc-db` green,
  clippy `-D warnings` and fmt clean). It was not a workspace member in the verified baseline; check
  [Cargo.toml](../Cargo.toml) before treating it as present. Authoritative prose: `crates/mc-db/src/lib.rs` after
  merge.
- **Purpose:** SQLite database open/identity, migration framework/ledger, transaction boundary, and the history DDL.
- **Dependencies:** none on workspace crates; `rusqlite` 0.43 (bundled, FTS5) and `thiserror` 2; dev `tempfile`.
- **Public surface:** `Database::{open, open_in_memory, transaction, connection, applied_migrations, close}`,
  `Migration { version, name, sql }`, `SchemaModule::new(owner, migrations)`, `latest_version`, `DbError`
  (with `is_busy()`), re-exported `mc_db::rusqlite`, `FORMAT_VERSION = 1`, and `mc_db::history::{OWNER, MODULE,
  next_seq}`.
- **Behaviour:** explicit path (no `""` or `":memory:"` through `open`), parent dirs created, `application_id`
  "mcdb" and `user_version = FORMAT_VERSION`; foreign/garbage files rejected untouched; newer files refused.
  Migrations are per-owner, contiguous from 1 and append-only with a checksum of SQL ignoring CR; all pending
  migrations run in one `BEGIN IMMEDIATE` transaction. Files use WAL + `synchronous=FULL`, foreign keys on and a
  5 s busy timeout. Naming: objects are `<owner>` or `<owner>_*`; `mc_` is reserved for `mc-db`.
- **Consumers (planned):** history via `Database::transaction` + `mc_db::rusqlite`; hosts via a path supplied by the
  settings crate. No current crate depends on `mc-db` yet.

### `mc-settings`

- **Status:** **landed locally** at commit `91a7edb` on `t3/d4db0dee` (`cargo test -p mc-settings` 36/36 green,
  clippy `-D warnings` clean, `cargo check --workspace --all-targets` green), not pushed and not in the verified
  baseline tree; its `Cargo.lock` entry exists on that branch. Check [Cargo.toml](../Cargo.toml) before treating it
  as present in your checkout. Crate root `crates/mc-settings/src/lib.rs`; per [PLAN §23.3](../PLAN.md#233-layout).
- **Purpose:** shared app paths and typed user preferences, independent of SQLite. All seven implementation modules
  (`credential`, `error`, `paths`, `project`, `session`, `settings`, `store`) are **private**; everything public is
  re-exported flat at the crate root, so callers use `mc_settings::Paths`, `use mc_settings::*`, etc. — there is no
  `mc_settings::paths::…` path.
- **Public surface:** `Paths::platform() -> Self`, `Paths::new(data_base, config_base) -> Self` (appends
  `minimal-code`), `Paths::app_dirs(data_dir, config_dir) -> Self`, `data_dir()/config_dir() -> &Path`, and
  `config_file()`, `database_file()`, `artifacts_dir()`, `blobs_dir()`, `projects_dir()`, `project_dir(id)` →
  `PathBuf`, `project_dir_checked(id) -> Result<PathBuf>`; constants `APP_DIR`, `CONFIG_FILE`, `DATABASE_FILE`.
  `Settings { revision, general, models, providers, theme, keybindings, permissions }` — obtained via
  `SettingsStore::load`/`save`/`update` or `toml::from_str` — with `validate()`/`to_toml()`; supporting types
  `GeneralSettings`, `ModelDefaults` (`overlay`), `ProviderDefinition`, `ProviderKind`, `ThemeSettings`,
  `PermissionSettings`, `DEFAULT_REVISION`. `CredentialRef::{env, store, validate, resolve_with, resolve_env}` +
  `CredentialResolver`/`EnvCredentialResolver`. `ProjectDefaults::{load, validate}` (`deny_unknown_fields`; a
  missing file yields `Default`). `SessionOverrides` + `EffectiveSettings::resolve(user, project, session)` and
  `EffectiveSettings::credential()`. `SettingsStore::{new, path, load, save, update}`; `SettingsError`
  (`Io`, `Parse`, `Serialize`, `Validation`, `RevisionConflict { expected, actual }`, `Credential`,
  `InvalidProjectId`) and `Result<T>`.
- **Guarantees:** raw secrets cannot be deserialized into `Settings`; writes use validated atomic replacement with
  expected-revision checks, so readers never observe partial TOML and stale writers get a conflict.
- **Dependencies:** only external crates (`serde` with derive, `toml`, `thiserror`, dev `tempfile`) — zero internal
  `mc-*` dependencies, and no current crate declares a dependency on `mc-settings`. Intended consumers are
  CLI/TUI/GPUI and the host that opens the database.
- **Boundary:** `mc-db` takes `impl AsRef<Path>` and has no platform/env logic; callers pass
  `Paths::database_file()`, so there is no dependency cycle. Settings own `config.toml`; SQLite owns mutable session
  state, task history, findings, integration intents and artifact indexes in `minimal.db`. `Paths` exposes
  `artifacts/`, `blobs/` and `projects/<id>/` locations, but `mc-settings` defines no `SchemaModule` and no tables.

### `mc-task-history`

- **Status:** owner-reported API, local commit `2ce20cd` (`cargo test -p mc-task-history` green, clippy `-D warnings`
  clean), not merged at baseline. Check [Cargo.toml](../Cargo.toml) before treating it as present.
- **Purpose:** task-event history queries and idempotent appends. **No SQL of its own, no SQLite open**: `mc-db` owns
  owner `history`, `history_records`, `mc_db::history::MODULE` and `next_seq`.
- **Public surface:** `HistoryStore`, in-memory `MemoryHistory::{new, with_capacity}` (`DEFAULT_CAPACITY` 10_000),
  `Draft`, `HistoryRecord`, `Appended { record, duplicate }`, `Page { records, applied_limit, next_seq }`, `Query`,
  `TaskQuery`, `Order::{SeqAsc, SeqDesc}`, `Error`, ids `SessionId`/`TaskId`/`AttemptId`/`EventKey`/`Seq`,
  rules `check_append`/`can_follow`/`open_reserved_tokens`; public modules `columns` (with `columns::ALL`) and
  `contract` (`contract::check`). Constants: `QUERY_CONTRACT_VERSION = 1`, `SCHEMA_OWNER = "history"`, `TABLE =
  "history_records"`. Private modules are re-exported at the crate root.
- **Behaviour:** `append(session, draft)` treats the same `event_key` with an identical payload as a duplicate and
  returns the original seq **without calling `next_seq`**; a different payload is `Error::IdempotencyConflict`.
  Reads are `query(&Query)`, `tasks(&TaskQuery)` and `get(&SessionId, Seq)`. `Query::new(session)` defaults to
  `limit` 50 (`DEFAULT_PAGE`) and `SeqAsc`; `TaskQuery::new(session)` defaults to `SeqDesc`. Filters are `task_id`,
  `attempt_id`, `phases`, `kinds`, `roles` (`None` = all, `Some(empty)` = none); cursor `after` is an exclusive seq
  and `limit` must be 1..=100 (`PAGE_MIN`/`PAGE_MAX`; `0`/`101` → `Error::PageLimit`). `tasks()` selects `MAX(seq)`
  per `task_id` then applies the same keyset pagination. Ids allow 1..=64 ASCII alphanumerics plus `. _ - :`;
  `Seq::from_raw` rejects 0 and values above `i64::MAX`. `contract::check` needs room for at least 12 new rows.
- **Spellings:** kind `transition|usage|annotation`; phase `queued|starting|running|waiting_input|waiting_approval|
  cancelling|succeeded|failed|cancelled|interrupted`; role `explore|review|implement`; sandbox `off|pending|
  enforced|unavailable`; checks `none|pending|passed|failed`. `attempt_id` is text; a retry keeps `task_id` and uses a
  new `attempt_id` at phase `queued`.
