# AGENTS.md

## Project

**minimal code** is a design-phase project for a coding agent that spends the fewest tokens per finished task.
The planned implementation is Rust + GPUI; edits are anchored to file-version tags and line coordinates instead of
quoting old code. The Rust workspace is in crates/ (mc-* libraries; mc-frontend is the GPUI app); design, logo assets and Python prototype benchmarks are alongside.
`bench/prototype/samples/` is third-party reference code (oh-my-pi, MIT), not product code.

## Design — read first

The specification is [PLAN.md](PLAN.md). Read its table of contents, then jump to the section you need:
0 decisions (D1–D24) · 1 goals/metrics · 2 token cost model · 3 how oh-my-pi edits · 4 landscape · 5 measurements ·
6 design laws · 7 tool specs · 8 Rust edit engine · 9 agent loop · 10 providers · 11 long-session context · 12 GPUI app ·
13 evaluation · 14 roadmap · 15 risks · 16 experiments · 17 research round 2 (census, cost evidence, laws L14–L21,
final tool inventory, Rust stack) · 18 execution · 19 safety · 20 context and knowledge · 21 workflow · 22 integration
surfaces · 23 storage · 24 appendices. [README.md](README.md) is the short pitch; `bench/prototype/` holds the
measurement scripts and results.

## Knowledge graph

Start with `graphify-out/GRAPH_REPORT.md` (hubs, communities, surprising connections); `graphify-out/graph.json` is the
machine-readable graph. It covers the docs (PLAN.md, README.md, AGENTS.md) semantically and the Python code by AST.
Query it before reading large files:

- `graphify query "<question>"` — scoped subgraph for a natural-language question
- `graphify explain "PLAN.md::mc-agent"` — one node and its neighbours (prefix `file::` when a name exists in several files)
- `graphify path "A" "B"` — shortest connection between two nodes
- `graphify god-nodes` — the most-connected hubs

Excluded on purpose (`.graphifyignore`): the third-party samples, raw benchmark results, binary assets, licence texts.

## Regenerate after changes

Install once: `uv tool install "graphifyy[openai]"` (the official package is `graphifyy`, double y).

- Code only (no API key): `graphify extract . --code-only --out .`, then `graphify cluster-only . --no-viz --no-label`
- Docs too (any OpenAI-compatible endpoint; the maintainers use a fast flash model): set `OPENAI_BASE_URL`,
  `OPENAI_API_KEY`, `OPENAI_MODEL`, then `graphify extract . --backend openai --model "$OPENAI_MODEL" --token-budget 20000 --api-timeout 150 --out .`
  and `graphify cluster-only . --no-viz`

Only `graph.json` and `GRAPH_REPORT.md` are committed; caches and HTML are gitignored.
