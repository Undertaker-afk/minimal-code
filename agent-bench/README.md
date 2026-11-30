# agent-bench

Benchmarks for measuring how efficiently coding agents use tokens against
deliberately large codebases that don't fit whole into a model's context
window. Each version is a different language/toolchain; same idea: 10 tasks
of rising difficulty, hidden checks, reference solutions, token metering.

- **v1/** — TypeScript (shopkeep commerce backend + storefront, ~21k LOC)
- **v2/** — Rust (planned)
- **v3/** — C# (planned)
- **v4/** — Assembly (planned)

Each `vN/` is self-contained with its own `README`, `prompts/`, `checks/`,
`solutions/`, `bench/` runner, and `target/` project.
