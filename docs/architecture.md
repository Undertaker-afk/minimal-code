# Architecture and dependency direction

## The one-sentence version

A UI-agnostic core holds the transcript, the snapshot store and the tools; a host layer composes it for a
front-end; the front-ends consume an event stream. The model never sees file contents that the harness can keep
for itself — it sends coordinates, and the harness remembers versions and shown lines.

See [README.md §The idea in one screen](../README.md#the-idea-in-one-screen) for the wire format and
[PLAN.md §6](../PLAN.md#6-design-laws-for-token-minimal-tools) for the design laws behind the layout.

## Current workspace members

The root manifest uses `resolver = "3"`, `edition = "2024"` and `members = ["crates/*"]`
([Cargo.toml](../Cargo.toml)). The table below is taken from each crate's `[dependencies]`; dev-dependencies are
not listed here.

| Crate | Workspace dependencies | Role |
|---|---|---|
| `mc-core` | — | Shared ids/types: `PathKey`, `Tag`, `VersionId`, `LineNo`, `Anchor`, `ErrorKind` |
| `mc-text` | `mc-core` | Line splitting, EOL/BOM, `N:` rows, column caps, elision, compact previews |
| `mc-patch` | `mc-core` | LinePatch streaming parser, AST, recoveries, JSON wire decoder, Lark grammar |
| `mc-store` | `mc-core`, `mc-text` | Version chains, tags, seen lines, line maps/remaps, registers, budgets |
| `mc-syntax` | `mc-core`, `mc-text` | tree-sitter registry, parse cache, outlines, block bounds, symbols, parse checks |
| `mc-fs` | `mc-core` | Workspace path policy, protected/generated paths, atomic writes, encodings, change detection |
| `mc-search` | `mc-core` | ripgrep-based search with anchored, edit-ready output |
| `mc-shape` | — | Pure output transforms: ANSI strip, dedupe, compressors, head/tail, redaction |
| `mc-exec` | — (platform libs only) | Fresh process per command, PTY, job supervision, environment hygiene, bounded capture |
| `mc-tokens` | — | Tokenizers, pricing registry, ledger types and indexes |
| `mc-llm` | — | Anthropic Messages, OpenAI Responses, OpenAI-compatible SSE providers |
| `mc-checklist` | — | Pure revision-checked task list model and replayable events |
| `mc-task-mailbox` | — | In-process bounded, correlated agent-to-agent message broker |
| `mc-edit` | `mc-core`, `mc-fs`, `mc-patch`, `mc-store`, `mc-syntax`, `mc-text` | Edit engine: resolve → remap → validate → stage → apply; results/messages |
| `mc-agent` | `mc-core`, `mc-llm`, `mc-tokens` | Tool trait, registry, loop, scheduler, budgets, guards, steering, transcript |
| `mc-tools` | `mc-core`, `mc-agent`, `mc-exec`, `mc-fs`, `mc-shape`, `mc-search`, `mc-store`, `mc-syntax`, `mc-text` | Plain tool functions (`read`, `search`, `write`, `run`, diagnostics, outlines) |
| `mc-runtime` | `mc-agent`, `mc-edit`, `mc-fs`, `mc-llm`, `mc-store`, `mc-tokens`, `mc-tools` | Shared host: tool registry, provider setup, `AgentHost`, UI-safe `Session` |
| `mc-tui` | `mc-fs`, `mc-agent`, `mc-tokens` | Ratatui/crossterm terminal front-end and shared composer helpers |
| `mc-cli` | `mc-tui`, `mc-agent`, `mc-fs`, `mc-runtime` | Headless `mc` binary (one-shot, REPL, JSONL, `--tui`) |
| `mc-frontend` | — (only `gpui-kit`) | GPUI desktop app; currently renders mock state |

`crates/mc-patch/fuzz` (`mc-patch-fuzz`) is a separate cargo-fuzz crate, not part of the normal
`cargo test --workspace` set. See [build-test-ci.md](build-test-ci.md#fuzzing).

## Dependency direction

Dependencies point **downward** only: front-ends → host → tools/engine → primitives. There are no cycles across
crates. Two details are easy to misread:

- **`mc-tools` depends on `mc-agent`, not the reverse.** `mc-agent` owns the `Tool` trait and the scheduler;
  `mc-tools` supplies plain functions over a `ToolContext`. `mc-runtime` composes the two into concrete
  `WorkspaceTool`s. This keeps the loop UI- and filesystem-agnostic.
- **`mc-frontend` has no workspace dependencies today.** It is a design-preview app driven by `mock::chats()`.
  The intended live boundary is [`mc_runtime::Session`](../crates/mc-runtime/src/session.rs), which exists and is
  tested but is not yet wired into the GPUI crate. See the GPUI section of [cli-tui-gpui.md](cli-tui-gpui.md).

```text
  mc-cli (bin mc)        mc-frontend (GPUI / --mock)
   ├── mc-tui                    └── gpui-kit only
   └── mc-runtime ─────────┐
         ├── mc-agent      │
         ├── mc-tools      │   ← tool functions + Tool impls
         ├── mc-edit       │
         └── mc-fs/store/tokens/llm
                    │
   primitives: mc-core · mc-text · mc-patch · mc-store · mc-syntax · mc-fs
               mc-search · mc-shape · mc-exec · mc-tokens · mc-llm
               mc-checklist · mc-task-mailbox
```

### The layering rule for new code

1. A primitive crate must not depend on `mc-agent`, `mc-runtime` or any front-end.
2. `mc-agent` must not learn about files, providers' HTTP details or UI widgets. It talks to `dyn Tool`,
   `dyn Provider` and `dyn LedgerSink`.
3. `mc-tools` may depend on the engine crates but stays trait-agnostic: its public functions take JSON arguments
   and return `ToolOutput`.
4. `mc-runtime` is the only place that builds production providers and registers the production tool set.
5. Front-ends consume events; they never reach into the transcript or the store.

## The two data planes

- **Model-facing plane.** `mc-llm::Event` stream → `mc-agent` transcript → provider request. Tool definitions are
  frozen once per session so the request prefix is byte-identical across turns
  ([registry.rs](../crates/mc-agent/src/registry.rs), [prompt.rs](../crates/mc-agent/src/prompt.rs)).
- **Harness-only plane.** `mc-store` keeps file versions, tags and seen lines; `mc-fs` enforces the workspace
  boundary; `mc-shape` compresses command output behind `out://` handles. None of this is re-sent to the model
  unless a result actually shows it.

The token ledger crosses both planes: [mc-agent/src/ledger.rs](../crates/mc-agent/src/ledger.rs) records rows from
the loop, and [mc-tokens/src/ledger.rs](../crates/mc-tokens/src/ledger.rs) defines the event/index types. The CLI
currently installs `NullLedger`; `MemoryLedger` and `FileLedger` exist for UI/tests and persistent JSONL.

## In progress on branches (not merged at this baseline)

Parallel work was underway when these docs were verified. The following API was reported by its owner with a local
commit and green tests, but was **not** in the baseline tree; treat it as "implemented, pending merge" until the root
manifest lists it.

| Crate | State and contract |
|---|---|
| `mc-db` | Local commit `46e2238`, `cargo test -p mc-db` green, clippy/fmt clean. Workspace crate `crates/mc-db`, depends only on `rusqlite` (bundled, FTS5) + `thiserror` (dev: `tempfile`). Owns database open/identity, versioned per-owner migrations in one `BEGIN IMMEDIATE`, the `mc_migrations` ledger, `Database::transaction`, and the `history` schema module (`history_records`, `history_seq`, `next_seq`). Public API: `Database::{open, open_in_memory, transaction, connection, applied_migrations, close}`, `Migration`, `SchemaModule`, `DbError`, `mc_db::rusqlite`, `FORMAT_VERSION = 1`. Authoritative prose will be `crates/mc-db/src/lib.rs` after merge. No workspace crate depends on it yet. |
| `mc-settings` | **Landed locally**, commit `91a7edb` on `t3/d4db0dee` (36/36 tests green, clippy clean), not pushed / not in baseline. Seven private modules, flat exports at the crate root. External deps only — no internal `mc-*` deps, no current consumers. `Paths::{platform, new, app_dirs}` + `data_dir/config_dir/config_file/database_file/artifacts_dir/blobs_dir/projects_dir/project_dir(_checked)` shared by CLI/TUI/GPUI; callers pass `database_file()` to `Database::open` (`impl AsRef<Path>`) — no cycle. Typed `Settings`, `CredentialRef` (references only — raw secrets cannot be deserialized), restricted `ProjectDefaults`, `EffectiveSettings::resolve` (session > project > user), `SettingsStore` with revision-checked atomic saves. `mc-db` has no platform/env logic and no schema from settings. |
| `mc-task-history` | Owner-reported API, local commit `2ce20cd`, `cargo test -p mc-task-history` green, clippy clean. Depends on no crate; no workspace crate depends on it yet; not wired to `mc-db` or the UI. No SQL: owns idempotency (`event_key` + identical payload → original seq; different payload → `Error::IdempotencyConflict`), keyset `query`/`tasks`/`get` (`limit` 1..=100, exclusive `after`, `Order::SeqAsc`/`SeqDesc`, session required) and the latest-task projection. Public: `HistoryStore`, `MemoryHistory`, ids, `Draft`/`Appended`/`Page`, `Query`/`TaskQuery`, rules, `columns`, `contract::check`. SQL/DDL and `next_seq` stay in `mc-db` owner `history`. |

## Planned — not in the workspace

These names appear in the design but are **not** current crates. Check [Cargo.toml](../Cargo.toml) before
assuming any of them landed; work may be in progress in parallel.

| Designed crate / area | Plan | What it would do |
|---|---|---|
| `mc-diff` | [§8.1](../PLAN.md#81-workspace-layout) | Histogram line diff, line-map composition, unified diff for UI. Diff/remap logic currently lives in `mc-store`/`mc-edit`. |
| `mc-lsp` | [§8.1](../PLAN.md#81-workspace-layout), [§7.6](../PLAN.md#76-lsp) | LSP client manager; diagnostics delta, rename/references through anchors. Today `mc-tools::anchor_diagnostics` only matches compiler rows against workspace text. |
| `mc-bench` | [§8.1](../PLAN.md#81-workspace-layout), [§13.2](../PLAN.md#132-benchmark-suites-mc-bench) | In-repo edit/cost benchmark and CI gates. The prototype scripts in `bench/prototype/` precede it. |
| "mc-app" (now `mc-frontend`) | [§8.1](../PLAN.md#81-workspace-layout), [§22.1](../PLAN.md#221-one-core-three-front-ends) | Desktop app; crate was named `mc-frontend` in code. |
| SQLite state + artifact storage | [§23](../PLAN.md#23-storage-and-footprint), [§25](../PLAN.md#25-runtime-sessions-and-state) | Sessions, tasks, reviews, journal and indexes; no durable store exists yet. |
| Shared settings / app paths | [§23.3](../PLAN.md#233-layout) | User preferences and data roots shared by CLI/TUI/GPUI. Today only `models.toml` and `AGENTS.md`/`CLAUDE.md` are read. |
| Task history / review / promotion | [§26](../PLAN.md#26-delegation-coordination-and-git), [§27](../PLAN.md#27-workspace-understanding-and-editing) | Persistent task attempts, Git leases, checkpoints, fresh review, local promotion. `mc-checklist` and `mc-task-mailbox` are the standalone in-memory pieces. |
| ACP host, MCP client, deferred `ask`/`plan`/`task`/`web`/`browser` tools | [§22.2](../PLAN.md#222-acp-agent), [§20.5](../PLAN.md#205-mcp-client-and-the-discovery-index), [§17.4](../PLAN.md#174-the-final-tool-inventory-and-its-preamble-budget) | Editor integration and on-demand tools; not present in the workspace. |
