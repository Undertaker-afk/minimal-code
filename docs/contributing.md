# Contributor guide and extension points

Start with [AGENTS.md](../AGENTS.md), [README.md](../README.md), [PLAN.md](../PLAN.md) and the
[developer docs index](README.md). The design is the specification; the code is the truth about what is implemented.
This project is still a design-phase implementation, so "why" usually lives in `PLAN.md` and "how" in the linked
source files.

## Workflow

1. Read the relevant plan section and the crate page in [crate reference](crates.md). Check the current code before
   changing it — parallel work may have moved an interface.
2. Keep changes inside the layer you are extending. See the [layering rule](architecture.md#the-layering-rule-for-new-code).
3. Add or update tests next to the crate: `crates/<name>/tests/*.rs` for integration behaviour, inline `#[cfg(test)]`
   for small units. Use `ScriptedProvider` for anything involving an LLM; the suite must stay offline.
4. Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and
   `cargo test --workspace`. Commands and CI details are in [build-test-ci.md](build-test-ci.md).
5. If a change affects tokens, cache stability or edit reliability, include measurements from the prototype
   benchmark ([bench/prototype](../bench/prototype/README.md)) or explain why none are needed. This is the project's
   contribution rule in [README.md §Contributing](../README.md#contributing).
6. Commit locally with a short imperative subject. Do not push unless asked; the parent/merge owner handles
   integration. Never write credentials into code, fixtures, docs or commit messages.

## Invariants — do not break these

| Invariant | Where it is enforced |
|---|---|
| Tool definitions are byte-stable for a whole session; no timestamp or per-run ordering. | [`ToolRegistry`](../crates/mc-agent/src/registry.rs), [`build_system_prompt`](../crates/mc-agent/src/prompt.rs) |
| The transcript is append-only; a model switch keeps history, tool results and usage. | [`Agent`](../crates/mc-agent/src/agent.rs) |
| A tag names the exact version the model saw; unseen or stale lines cannot be edited. | [`mc-store`](../crates/mc-store/src/lib.rs), [`mc-edit`](../crates/mc-edit/src/lib.rs) |
| Edits are all-or-nothing and cancel-safe; writes are atomic with rollback. | [`mc-edit`](../crates/mc-edit/src/lib.rs), [`mc-fs::atomic_write`](../crates/mc-fs/src/atomic.rs) |
| Shown lines are tracked separately from full reads; elided output keeps a recovery handle. | [`mc-tools`](../crates/mc-tools/src/lib.rs), [`mc-shape`](../crates/mc-shape/src/lib.rs) |
| Core crates have no UI dependency; front-ends consume events. | [architecture.md](architecture.md) |
| Secrets are never logged and never enter the transcript from configuration. | [`mc-runtime::provider`](../crates/mc-runtime/src/provider.rs), [`mc-shape::redact`](../crates/mc-shape/src/redact.rs) |
| Commands need explicit approval; the default is deny. | [`RunTool`](../crates/mc-tools/src/run.rs), [`ApprovedCommands`](../crates/mc-runtime/src/tools.rs) |

## Extension points

| You want to add… | Start here | What else must change |
|---|---|---|
| **A tool** | Implement [`mc_agent::Tool`](../crates/mc-agent/src/tool.rs): pure name/description/schema/grammar, honest `parallel_safe`/`write_paths`, cancel-safe `execute`. | Register it in [`workspace_registry`](../crates/mc-runtime/src/tools.rs); keep schema keys stable; add tests in `mc-tools` or `mc-runtime`. If it shows file lines, record `seen` ranges in `ToolOutput`. |
| **A provider / wire format** | Implement [`mc_llm::Provider`](../crates/mc-llm/src/lib.rs) and the request/response decoders. | Add it to [`provider()`](../crates/mc-runtime/src/provider.rs); add golden request fixtures and an append-only opaque-block replay strategy; check `Caps` and [PLAN §10](../PLAN.md#10-provider-layer-caching-streaming-transport). |
| **A config field or model knob** | [`ModelSpec`](../crates/mc-tokens/src/model.rs), [`models.toml`](../models.toml). | Decide whether `AgentConfig::from_registry` actually consumes it; parsed-but-unused fields are documented as such in the `models.toml` table of [models-config.md](models-config.md). |
| **A tokenizer / pricing rule** | [`mc-tokens::tokenizer`](../crates/mc-tokens/src/tokenizer.rs), [`model.rs`](../crates/mc-tokens/src/model.rs). | Keep `lifetime_cost` and ledger counters consistent; add calibration tests. |
| **An edit operation or syntax** | [`mc-patch::ast`](../crates/mc-patch/src/ast.rs) and `parser.rs`. | Extend `mc-edit` resolve/apply and its error catalogue; update the fuzz target; add spec/property tests. |
| **A language for outlines / block ops** | [`mc-syntax::Lang`](../crates/mc-syntax/src/lang.rs) and `Cargo.toml` grammar deps. | Add outline/symbol tests and make sure unsupported files still fall back to a numbered read. |
| **A command-output compressor or redaction rule** | [`mc-shape::compress`](../crates/mc-shape/src/compress.rs) / [`redact`](../crates/mc-shape/src/redact.rs). | Record a `StepSaving` in `shape()` and keep the `out://` handle; add fixture tests. |
| **A guard, budget or scheduling rule** | [`mc-agent::guard`](../crates/mc-agent/src/guard.rs), [`budget`](../crates/mc-agent/src/budget.rs), [`scheduler`](../crates/mc-agent/src/scheduler.rs). | Emit an `AgentEvent` and a ledger row; add tests under `crates/mc-agent/tests/`. |
| **A front-end** | Consume [`mc_runtime::Session`](../crates/mc-runtime/src/session.rs) and its `SessionEvents`. | Keep provider/filesystem work off the UI thread; key events by run id; do not add core dependencies to UI-only logic (except the intended host boundary). |
| **Storage, settings or history** | See the in-progress boundary below. | Agree on ownership of the SQLite path and schema with the owners before editing; do not duplicate path resolution or DDL. |

## Storage / settings / history boundary (in progress at this baseline)

These areas were being implemented in parallel when this documentation set was written. They are **not** part of the
verified baseline tree, so check the current `Cargo.toml` before relying on them.

- **Storage (`mc-db`, implemented on a branch, pending merge, commit `46e2238`)** — owns opening the database, file
  identity (`application_id` "mcdb", `user_version = FORMAT_VERSION = 1`), the migration ledger
  (`mc_migrations`), per-owner append-only migrations, one `BEGIN IMMEDIATE` transaction for all pending migrations,
  and the `history` schema module. Public entry points: `Database::open(path, modules)`, `open_in_memory(modules)`,
  `transaction(|tx| ...)`, `connection()`, `applied_migrations()`, `close()`; `Migration`, `SchemaModule`,
  `DbError`, `mc_db::rusqlite`, and `mc_db::history::{MODULE, next_seq}`. See `crates/mc-db/src/lib.rs` once merged.
- **Settings (`mc-settings`, landed locally at commit `91a7edb` on `t3/d4db0dee`, 36/36 tests green, clippy clean, not pushed)** — owns app paths
  and typed `config.toml` preferences per [PLAN §23.3](../PLAN.md#233-layout). Exact API:
  `Paths::platform() -> Self`, `Paths::new(data_base, config_base) -> Self` (appends `minimal-code`),
  `Paths::app_dirs(data_dir, config_dir) -> Self`, `data_dir()/config_dir() -> &Path`, and `config_file()`,
  `database_file()`, `artifacts_dir()`, `blobs_dir()`, `projects_dir()`, `project_dir(id)` → `PathBuf` plus
  `project_dir_checked(id) -> Result<PathBuf>`. This is the shared path API for CLI/TUI/GPUI; callers pass
  `Paths::database_file()` to `Database::open` (which takes `impl AsRef<Path>`), so there is no dependency cycle.
  `Settings { revision, general, models, providers, theme, keybindings, permissions }` has `validate()` and
  `to_toml()`; `CredentialRef::{env, store, validate, resolve_with, resolve_env}` with `CredentialResolver` +
  `EnvCredentialResolver` handles references only — raw secrets cannot be deserialized. `ProjectDefaults` is
  restricted (`load`, `validate`, `deny_unknown_fields`, no providers/permissions/credential activation).
  `EffectiveSettings::resolve(user, project, session)` implements session > project > user precedence and exposes
  `credential()`. `SettingsStore::new(path)`, `load()`, `save(&settings, expected_revision)` and
  `update(expected_revision, |s| ...)` use validated atomic replacement and return
  `SettingsError::RevisionConflict { expected, actual }` for stale writers; readers never see partial TOML.
  All seven implementation modules are private with flat crate-root re-exports, and `mc-settings` has **no internal
  `mc-*` dependencies** (external `serde`/`toml`/`thiserror`, dev `tempfile`); no current crate depends on it.
  `mc-db` deliberately has no platform/env logic and defines no schema from settings: settings own `config.toml`,
  while SQLite owns mutable session state, task history, findings, integration intents and artifact indexes.
- **History (`mc-task-history`, owner-reported API, local commit `2ce20cd`)** — owns idempotency (`event_key` plus
  identical payload returns the original seq; a different payload is `Error::IdempotencyConflict`), keyset queries
  (`query`/`tasks`/`get`, session required, exclusive `after`, `limit` 1..=100, `Order::SeqAsc`/`SeqDesc`) and the
  latest-task projection (`MAX(seq)` per task). It depends on no crate, ships no SQL and never opens SQLite:
  `mc-db` owns `minimal.db`, the `history` schema module, `history_records` (PK `(session_id, seq)`, unique
  `history_records_event_key`, indexes on task/phase), `history_seq` and `mc_db::history::next_seq`. The future
  adapter, inside one `Database::transaction`, looks up `(session_id, event_key)` first: identical payload returns
  the existing row without calling `next_seq`; a different payload is a conflict that writes nothing; a new key
  calls `check_append`, then `next_seq`, then `INSERT`. `seq` starts at 1 per session and is never reused, queries
  never cross sessions, `attempt_id` is text, and retention `DELETE` stays with `mc-db`. Validation is app-level,
  not SQL CHECKs: empty title rejected, spent <= reserved tokens and usd micros, counters and recorded-at fit in
  `i64`. Validate any implementation with `mc_task_history::contract::check`; `MemoryHistory` is the reference.

Naming rule for future schema owners: name objects `<owner>` or `<owner>_*`; the `mc_` prefix is reserved for
`mc-db`.

## Current versus planned, in one list

**Current:** workspace build/test/CI; the `mc` binary (one-shot, REPL, JSONL, `--tui`); Ratatui TUI; GPUI design app
with mock state; `read`/`search`/`edit`/`write` and allowlisted `run`; LinePatch with remaps and seen-line checks;
tree-sitter outlines; shaped command output; Anthropic/Responses/OpenAI-compatible streaming; tokenizers, prices,
budgets and ledger sinks; steering/cancel; `mc-checklist` and `mc-task-mailbox` as standalone models; the
`mc-runtime::Session` facade with offline fixtures.

**Planned:** live GPUI integration, persistent sessions and replay, task/worktree orchestration, review and
promotion, `lsp`/`ask`/`task`/MCP tools, compaction and knowledge bases, ACP host, in-repo `mc-bench`, packaging
and release gates. Track progress in [TODO.md](../TODO.md) and [PLAN.md §14](../PLAN.md#14-roadmap--milestones).
