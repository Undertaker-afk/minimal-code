# agent-bench

Benchmarks for measuring how efficiently coding agents use tokens against
deliberately large codebases that don't fit whole into a model's context
window. Each version is a different language/toolchain; same idea: 10 tasks
of rising difficulty, hidden checks, reference solutions, token metering.

- **[v1/](v1/)** — TypeScript (shopkeep commerce backend + storefront, ~21k LOC)
- **[v2/](v2/)** — Rust (depot warehouse/fulfillment Cargo workspace, 11 crates, ~38k LOC, std only)
- **[v3/](v3/)** — C#/.NET (MiniSql embedded SQLite-style SQL database, .NET 10 solution, 11 projects, ~36k LOC, 745 xUnit tests, BCL + xUnit only)
- **v4/** — Assembly (planned)

Each `vN/` is self-contained with its own `README`, `prompts/` (v2/v3: `tasks/`), `checks/`,
`solutions/`, `bench/` runner, and `target/` project.
