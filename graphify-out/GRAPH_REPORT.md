# Graph Report - minimal-code  (2026-11-28)

## Corpus Check
- cluster-only mode — file stats not available

## Summary
- 211 nodes · 324 edges · 16 communities (11 shown, 5 thin omitted)
- Extraction: 87% EXTRACTED · 13% INFERRED · 0% AMBIGUOUS · INFERRED: 42 edges (avg confidence: 0.85)
- Token cost: 992 input · 156 output

## Graph Freshness
- Built from commit: `a9cb0ac2`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- Code Prototype Workspace
- Hashline Edit Engine
- Benchmark Format Tools
- Runtime Design Principles
- Tokenizer Calibration Tools
- MC Agent Components
- Logo Generation
- Benchmark Analysis
- AI Provider Integration
- Core Tool Descriptions
- Knowledge and Storage
- Execution and Safety
- Commands Tier
- File System Module
- Text Module
- Virtual Paths Tier

## God Nodes (most connected - your core abstractions)
1. `minimal code` - 16 edges
2. `mc-agent` - 11 edges
3. `EditErr` - 9 edges
4. `run_episode()` - 9 edges
5. `apply_ops()` - 8 edges
6. `tag_of()` - 7 edges
7. `main()` - 7 edges
8. `Appendix B — Draft tool descriptions (core set)` - 7 edges
9. `apply_hashline()` - 6 edges
10. `make_tasks()` - 6 edges

## Surprising Connections (you probably didn't know these)
- `Prototype Measurements` --cites--> `oh-my-pi`  [EXTRACTED]
  bench/prototype/README.md → README.md
- `minimal code` --references--> `Prototype Measurements`  [EXTRACTED]
  README.md → bench/prototype/README.md
- `minimal code` --references--> `Token Ledger`  [EXTRACTED]
  README.md → PLAN.md
- `mc Headless CLI` --references--> `mc-agent`  [INFERRED]
  PLAN.md → README.md
- `run_episode()` --calls--> `chat()`  [EXTRACTED]
  bench/prototype/scripts/bench_edit.py → bench/prototype/scripts/tnt.py

## Import Cycles
- None detected.

## Hyperedges (group relationships)
- **Core Tools** — plan_read_tool, plan_search_tool, plan_edit_tool, plan_write_tool, plan_run_tool, plan_lsp_tool [EXTRACTED 1.00]
- **Round 2 Design Laws** — plan_l14, plan_l15, plan_l16, plan_l17, plan_l18, plan_l19, plan_l20, plan_l21 [EXTRACTED 1.00]
- **mc-core Front-End Surfaces** — plan_mc_core, plan_gpui_app, plan_headless_cli, plan_acp_agent [EXTRACTED 1.00]
- **Round 2 Milestone Roadmap** — plan_m0, plan_m1, plan_m2, plan_m3, plan_m4, plan_m5, plan_m6, plan_m7, plan_m8 [EXTRACTED 1.00]
- **Core Tool Set** — plan_read, plan_search, plan_edit, plan_write, plan_run, plan_lsp [EXTRACTED 1.00]
- **Core Tool Suite** — plan_read_tool, plan_search_tool, plan_md_edit_tool, plan_write_tool, plan_run_tool, plan_lsp_tool [EXTRACTED 1.00]
- **LLM Provider Integrations** — plan_mc_llm, plan_anthropic_messages_api, plan_openai_responses_api, plan_openai_compatible_endpoints [EXTRACTED 1.00]
- **Tool Inventory Tiers** — plan_core_tools, plan_deferred_tools, plan_commands, plan_virtual_paths, plan_interceptions [EXTRACTED 1.00]
- **Edit-ready Anchor Producers** — plan_read, plan_search, plan_lsp [INFERRED 0.80]
- **Core Edit Pipeline** — plan_mc_patch, plan_mc_edit, plan_mc_store, plan_mc_diff, plan_mc_syntax [INFERRED 0.90]
- **Core Agent Architecture** — readme_mc_app, plan_headless_cli, readme_mc_agent, readme_mc_llm, readme_mc_tokens [INFERRED 0.90]
- **Core Tool Crates** — readme_mc_edit, readme_mc_patch, readme_mc_store, readme_mc_syntax, readme_mc_search, readme_mc_exec, readme_mc_lsp [INFERRED 0.90]

## Communities (16 total, 5 thin omitted)

### Community 0 - "Code Prototype Workspace"
Cohesion: 0.08
Nodes (34): bench/prototype, graphify, PLAN.md, README.md, PLAN.md, Prototype Measurements, tm-bench, ast (deferred) (+26 more)

### Community 1 - "Hashline Edit Engine"
Cohesion: 0.13
Nodes (23): any_mutate(), apply_hashline(), apply_linerange(), apply_ops(), apply_patch_v4a(), apply_replace(), check_tag(), edit_tool() (+15 more)

### Community 2 - "Benchmark Format Tools"
Cohesion: 0.11
Nodes (21): apply(), fmt_hl1_json(), fmt_hl3_freeform(), fmt_hl3_json(), fmt_lazy(), fmt_multiedit(), fmt_str_replace(), fmt_write() (+13 more)

### Community 3 - "Runtime Design Principles"
Cohesion: 0.11
Nodes (22): Core Tools Tier, Deferred Tools Tier, Discovery Index, Interceptions Tier, L14 — The bill is startup tax × turns, L15 — Compress only what the model will never need verbatim, L16 — Mask, don't summarise — and only when it pays, L17 — Discoverable, not loaded (+14 more)

### Community 4 - "Tokenizer Calibration Tools"
Cohesion: 0.17
Nodes (8): formats(), h2(), lines(), main(), one(), chat(), list_models(), _req()

### Community 5 - "MC Agent Components"
Cohesion: 0.13
Nodes (15): mc ACP Agent, mc-app (GPUI Desktop), mc Headless CLI, mc-core, mc-agent, mc-app (GPUI), mc-edit, mc-exec (+7 more)

### Community 6 - "Logo Generation"
Cohesion: 0.27
Nodes (7): dots(), frame_geometry(), layout(), main(), pad(), png(), svg()

### Community 8 - "AI Provider Integration"
Cohesion: 0.20
Nodes (11): Anthropic Messages API, mc-agent, mc-app, mc-bench, mc-llm, mc-tokens, OpenAI-Compatible Endpoints, OpenAI Responses API (+3 more)

### Community 9 - "Core Tool Descriptions"
Cohesion: 0.57
Nodes (8): Appendix B — Draft tool descriptions (core set), edit tool (LinePatch), lsp tool, read tool, run tool, search tool, System Prompt Core, write tool

### Community 10 - "Knowledge and Storage"
Cohesion: 0.50
Nodes (4): Knowledge Bases and Scratchpads, MCP Client and Discovery Index, Storage and Footprint, Workflow and Orchestration

### Community 11 - "Execution and Safety"
Cohesion: 0.67
Nodes (3): Run v2 Exec Sessions, Rust Stack (Track F), Safety Without Approval Fatigue

## Ambiguous Edges - Review These
- `mc-lsp` → `mc-syntax`  [AMBIGUOUS]
  PLAN.md · relation: references

## Knowledge Gaps
- **53 isolated node(s):** `bench/prototype`, `mc-exec`, `mc-lsp`, `mc-search`, `graphify` (+48 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 84 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **5 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `minimal code` connect `Code Prototype Workspace` to `AI Provider Integration`?**
  _High betweenness centrality (0.032) - this node is a cross-community bridge._
- **Are the 11 inferred relationships involving `mc-agent` (e.g. with `mc Headless CLI` and `mc-edit`) actually correct?**
  _`mc-agent` has 11 INFERRED edges - model-reasoned connections that need verification._
- **What connects `bench/prototype`, `mc-exec`, `mc-lsp` to the rest of the system?**
  _53 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Code Prototype Workspace` be split into smaller, more focused modules?**
  _Cohesion score 0.0766488413547237 - nodes in this community are weakly interconnected._
- **Why does `Token Ledger` connect `AI Provider Integration` to `Code Prototype Workspace`?**
  _High betweenness centrality (0.015) - this node is a cross-community bridge._
- **Should `Hashline Edit Engine` be split into smaller, more focused modules?**
  _Cohesion score 0.13012477718360071 - nodes in this community are weakly interconnected._

### Low-confidence Hints
_AMBIGUOUS edges — the extractor was unsure. Verify before acting on these._

- **What is the exact relationship between `mc-lsp` and `mc-syntax`?**
  _Edge tagged AMBIGUOUS (relation: references) - confidence is low._