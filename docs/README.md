# Developer documentation

Source-backed reference for the **current** `minimal code` workspace. These pages describe code that exists in
this repository today. The full design — including everything still to build — lives in
[PLAN.md](../PLAN.md); the implementation checklist lives in [TODO.md](../TODO.md).

> **Status legend.** Every page separates **Current** (verified against a source file linked in the page) from
> **Planned** (design only, with a link to the plan section). Do not treat a planned API as available.
>
> This guide covers the workspace crates under `crates/*`, including the storage and review foundations.
> Parallel work may add crates after that commit; the root [Cargo.toml](../Cargo.toml) is authoritative for the
> member list, and each crate's `Cargo.toml` for its dependencies.

## Read in this order

1. [Architecture and dependency direction](architecture.md) — the crate map, the layering rule, and which
   designed crates do not exist yet.
2. [Crate reference](crates.md) — one entry per current workspace crate: purpose, public surface, dependencies,
   tests.
3. [Tools and agent flow](tools-and-agent.md) — the `Tool` trait, registry, scheduler, edit pipeline, loop,
   budgets, guards, events and the ledger.
4. [CLI, TUI and GPUI](cli-tui-gpui.md) — the three front-ends and the `mc-runtime::Session` boundary.
   [Desktop frontend integration](frontend-integration.md) — what the GPUI app has, what the backend offers, and the gaps on each side.
5. [Models and configuration](models-config.md) (retries: [Retry settings](retry-settings.md)) — `models.toml`, provider resolution, tokenizers, prompt
   variants and costs (variable names only; no credentials).
6. [Build, test and CI](build-test-ci.md) — toolchain, commands, CI jobs, fuzzing and benchmarks.
7. [Contributor guide and extension points](contributing.md) — where to add a tool, provider, edit op, language,
   guard, front-end, etc., plus the invariants not to break.

## Where the truth lives

| Question | Source |
|---|---|
| What is the intended design? | [PLAN.md](../PLAN.md), [crates/mc-frontend/PLAN.md](../crates/mc-frontend/PLAN.md), [crates/mc-frontend/RESEARCH.md](../crates/mc-frontend/RESEARCH.md) |
| What is implemented / checked off? | [TODO.md](../TODO.md) and the linked source files in this set |
| What is the authoritative dependency graph? | each crate's `Cargo.toml` and the root [Cargo.toml](../Cargo.toml) |
| Where are the design laws? | [PLAN.md §6](../PLAN.md#6-design-laws-for-token-minimal-tools), §17.3, §21 |
| Fast semantic navigation | [graphify-out/GRAPH_REPORT.md](../graphify-out/GRAPH_REPORT.md) — generated; check its "Graph Freshness" section before relying on it |
| Project instructions for agents | [AGENTS.md](../AGENTS.md) |

The knowledge graph is a navigation aid, not a specification: it is built from a particular commit and contains
inferred edges. Verify any claim against code before acting on it.

## Conventions used here

- Paths are relative to the repository root unless a page says otherwise.
- "Model-facing" means text that enters the provider request transcript; "UI-only" means it is emitted to a
  front-end but never sent to the model.
- Code quotes are short and descriptive; line numbers are not pinned because files move. Follow the links.
