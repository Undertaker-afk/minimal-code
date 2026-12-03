# minimal code — PLAN.md

**A token-minimal coding agent in Rust + GPUI.**

> **Goal:** build a really good GPUI-based, Rust-written coding agent whose defining property is that it
> spends the fewest tokens (and round trips, and seconds) per *completed* task, without giving up
> reliability.
>
> **Status:** design plan v0.1 — 2026-11-27. Nothing is implemented yet; the repo only contains `README.md`.
>
> **How this plan was made:** (1) a source-level study of oh-my-pi ("omp", `can1357/oh-my-pi`, MIT) —
> its Rust edit engine (`crates/edit`, ~29k LOC), its read/grep/edit docs, prompts, grammars and its edit
> benchmark; (2) a survey of other harnesses (Claude Code, Codex, Aider, Cursor/Morph, Zed, OpenCode, Gemini
> CLI, Cline/Roo, Amp); (3) our own measurements: tokenizer experiments (tiktoken o200k/cl100k, cross-checked
> through the `tnt-flo` provider's `usage` counters) and a **live edit-format benchmark: 7 models × 4 edit
> formats × 18 tasks = 504 episodes** on the `tnt-flo` OpenAI-compatible endpoint.

---

## Table of contents

0. [TL;DR — the decisions](#0-tldr--the-decisions)
1. [Goals, non-goals, success metrics](#1-goals-non-goals-success-metrics)
2. [Where tokens actually go: the cost model](#2-where-tokens-actually-go-the-cost-model)
3. [How omp does editing (deep dive)](#3-how-omp-does-editing-deep-dive)
4. [The rest of the landscape](#4-the-rest-of-the-landscape)
5. [Our measurements](#5-our-measurements)
6. [Design laws for token-minimal tools](#6-design-laws-for-token-minimal-tools)
7. [The tool suite — specifications](#7-the-tool-suite--specifications)
8. [The edit engine — Rust architecture](#8-the-edit-engine--rust-architecture)
9. [The agent around the tools](#9-the-agent-around-the-tools)
10. [Provider layer: caching, streaming, transport](#10-provider-layer-caching-streaming-transport)
    - [Thinking and reasoning display](#107-thinking-and-reasoning-display)
11. [Context management over long sessions](#11-context-management-over-long-sessions)
12. [GPUI application design](#12-gpui-application-design)
13. [Evaluation, benchmarks, token ledger](#13-evaluation-benchmarks-token-ledger)
14. [Roadmap & milestones](#14-roadmap--milestones)
15. [Risks & mitigations](#15-risks--mitigations)
16. [Experiment backlog](#16-experiment-backlog)
17. [Research round 2: what else a coding agent needs](#17-research-round-2-what-else-a-coding-agent-needs)
18. [Execution: shell sessions, environment, interception](#18-execution-shell-sessions-environment-interception)
19. [Safety without approval fatigue](#19-safety-without-approval-fatigue)
20. [Context and knowledge](#20-context-and-knowledge)
21. [Workflow and orchestration](#21-workflow-and-orchestration)
    - [Subagent subsystem](#213-subagents)
    - [Subagent workflow acceptance tests](#2135-workflow-acceptance-tests)
22. [Integration surfaces](#22-integration-surfaces)
    - [Headless CLI crate and live testing](#223-headless-cli)
    - [Remote environments over a Nostr mesh](#224-remote-environments-over-a-nostr-mesh)
23. [Storage and footprint](#23-storage-and-footprint)
24. [Appendices](#24-appendices)
25. [Runtime, sessions and state](#25-runtime-sessions-and-state)
26. [Delegation, coordination and Git](#26-delegation-coordination-and-git)
27. [Workspace understanding and editing](#27-workspace-understanding-and-editing)
28. [Providers, context and cost](#28-providers-context-and-cost)
29. [Execution, policy and integrations](#29-execution-policy-and-integrations)
30. [Clients, quality and release](#30-clients-quality-and-release)
31. [Delivery order and repository shape](#31-delivery-order-and-repository-shape)

---

## 0. TL;DR — the decisions

| # | Decision | Why (evidence) |
|---|----------|----------------|
| D1 | **Edit by coordinates, not by quotation.** The default edit tool is a line-anchored patch language in the lineage of omp's *hashline v3*: header `[path#TAG]`, ops `PUT N.=M:` / `PUT <N:` / `PUT >N:` / `CUT N.=M` (later: block `N*`, registers `@r`, `MV`, `REM`), body rows `+text`. The model never re-types old text. | Our live benchmark (504 episodes): **98.4 % final / 96.0 % first-try success at a median 49 output tokens per edit**, vs `str_replace` 94.4 % / 90.5 % / 121 tok and `apply_patch` 89.7 % / 88.9 % / 152 tok. Deleting a 4-line block: 17 tok vs 213 tok. omp's published benchmark: hashline beats patch in 14/16 models, +15 pts on average, output tokens −17…−61 % on most models (two models used more). |
| D2 | **Verification state lives in the harness, not in the context window.** No per-line hashes. One 4-hex snapshot tag per file + a session snapshot store + seen-line tracking + diff-based remapping. | Per-line hashes (`12:a3\|…`) cost **≈4.2 tokens/line on every read**; bare `12:` costs **≈2.0**. Claude-Code-style padded `cat -n` costs 3.3–4.1. omp itself migrated from per-line hashes to file tags for this reason. |
| D3 | **Anchors survive the model's own edits.** Every tag issued in the session stays usable; the engine remaps numbers through its recorded version chain when provably safe. Edit results return the new tag + a compact preview of only the changed region. | Kills the "read → edit → read → edit" loop that critics measured as hashline's "anchor tax". Compact preview ≈ 53 tok vs ≈ 162 tok for a `cat -n ±4` snippet and ≈ 5 300 tok for a whole-file echo. |
| D4 | **Search results are edit-ready.** `search` prints the same `[path#TAG]` + `N:` anchors and records seen lines, so the model can go search → edit without a read. | Removes a whole round trip + a full read for the most common "find it, fix it" flow. |
| D5 | **Summary-first reads.** Large code files return declarations with elided bodies and an exact footer listing elided ranges; explicit ranges; default 300-line window; long lines truncated with spill handles. | Crude prototype: summaries are 28–64 % of a full numbered read. omp ships this by default (`read.summarize.enabled = true`, ≥100 lines). |
| D6 | **Turns are the most expensive unit.** Batch (multi-op, multi-file edits; parallel reads), maximise first-try validity, make every error message contain its own fix, bundle verification (diagnostic deltas inside edit results). | Every extra turn re-reads the whole (cached) context and regenerates thinking; a retry costs more than any per-line micro-optimisation saves. |
| D7 | **Transport minimises escaping.** Freeform, grammar-constrained tool input where supported (OpenAI custom tools + Lark); a single `input: string` JSON field elsewhere; never arrays-of-objects for code. | JSON-escaping code costs **+11 % (space-indented Python) to +34 % (tab-indented Rust)**. Nested array schemas get sent as JSON strings by some models (seen in our run). |
| D8 | **Append-only transcript.** Never rewrite history; prune only with provider-native context editing / compaction. | Prompt caching is prefix-based; on current Claude models, editing history also invalidates preserved thinking (400s on Fable 5.2). |
| D9 | **Per-model routing, measured.** Edit format + prompt variant + read window per model family come from our own benchmark; `replace` with a fuzzy-match cascade stays the fallback. | No format wins everywhere (omp routes Kimi/MiMo/MiniMax/DeepSeek/StepFun/GLM-5.3-Flash to `replace`; JetBrains' Diff-XYZ found the same). Our run shows hashline ≥ others on 6/7 models. |
| D10 | **Everything is measured.** A per-call token ledger, a CI edit benchmark, and **cost per completed task** as the north-star metric. | Token optimisations interact (e.g. a cheaper format that causes retries is more expensive). |

**What we take from omp almost verbatim:** the v3 surface syntax (`[PATH#TAG]`, `N:TEXT`, `PUT`/`CUT`, `+` rows), the
snapshot store + seen-lines model, the compact post-edit preview, edit-ready grep output, summary-first reads, the
terse RFC-2119 prompt style, and the mutation-based benchmark methodology. omp's `omp-edit` crate is MIT-licensed
Rust, so vendoring/porting parts of it is legally straightforward (keep the copyright notice).

**What we add or do differently:** an explicit "tags stay valid" contract (D3) instead of recovery-as-afterthought,
a hard guard against runaway repeated tool calls (seen in 3/504 episodes), a token ledger as a first-class subsystem,
diff-only re-reads and read dedup (experimental), an `IND`/`DED` indentation op and literal `SUB` op (experimental,
gated by benchmark), and a GPUI front-end that renders streamed patches live without ever putting UI state into the
model's context.


### Round 2 decisions (research expansion, §17–§23)

Six parallel research tracks (feature census of 16 harnesses, context and integrations, execution and safety,
workflow and UX, token efficiency in the wild, the Rust ecosystem) added these decisions:

| # | Decision | Why (evidence) |
|---|----------|----------------|
| D11 | **`run` becomes an exec-session tool** (Codex-style): it returns at completion or after a yield window with a job id; one continuation form for stdin, polling and kill; optional PTY; background completions arrive as ~25-token events instead of polls. | Dev servers, watchers and REPLs stall synchronous shells; polls cost round trips. §18 |
| D12 | **The bill is startup tax × turns.** Preamble (system + core tools + always-loaded context) ≤ 2.5k tokens per request, tracked and CI-gated. | Same model, same tasks: harness cost differs up to 3–4× with per-step preambles of 0.8k–16.6k tokens and pass rates within noise (indep.). §17.2 |
| D13 | **Safety on two axes** (sandbox scope × approval policy) with deterministic layers first; per-OS sandbox tiers (Windows baseline: Job Object + restricted token + env allowlist + egress proxy); optional two-stage approval classifier. | Users rubber-stamp 93 % of prompts; sandboxing cut prompts 84 %; classifiers still miss 17 % (vendor). §19 |
| D14 | **Claude-Code-compatible hooks** (same events, exit codes and JSON contract). | Existing hook scripts work unchanged; zero token cost. §19.5 |
| D15 | **Checkpoints include shell side effects** (content-addressed snapshot of dirty files around write-capable commands). | Edit-only checkpoints miss shell and subagent changes. §19.8 |
| D16 | **Project KB + session KB + scratchpads as virtual paths** (`kb://`, `scratch://`) handled by `read`/`search`/`edit`/`write` — zero new tool definitions; KB index ≤ 300 tokens. | Re-reading a note beats re-exploring after compaction or in the next session. §20.2 |
| D17 | **Standards, not inventions:** AGENTS.md (+ compat), Agent Skills (= slash commands), MCP via `rmcp`, ACP via `agent-client-protocol`. | Converged across ≥ 13/16 harnesses. §20, §22 |
| D18 | **One discovery index for everything deferred** (MCP tools, extra tools, skills, KB, docs); provider tool search where cache-safe, `search opts=tools` + a generic `call` elsewhere. | −85 % definition tokens with higher accuracy (vendor); −46.9 % tokens in MCP runs (vendor A/B). §20.5 |
| D19 | **`ask` and `plan` join the core set** (`plan` off for models that don't need it); plan mode is an execution-time filter so tool definitions stay byte-stable. | Table stakes in the census; newest models track work without a todo list. §21.1–21.2 |
| D20 | **Prune by cache-aware observation masking** (mask iff M·R > 25·(C − M), preferably when the cache is cold) **plus model-callable `checkpoint`/`rewind`**. | Masking: −52 % cost, +2.6 % solve rate vs raw, better than summarisation (indep.). §21.4 |
| D21 | **Steering verbs** (interrupt, steer, queue, side question) and **goal mode** with a runtime-run verify command, hard budgets and a no-progress guard. | Mid-turn corrections avoid wasted turns; loops must be ended by the runtime. §21.5–21.6 |
| D22 | **One core, three front-ends:** GPUI app, headless `mc -p --json`, ACP agent over stdio. | ≈ 50 agents in the ACP registry; Zed and JetBrains host them natively. §22 |
| D23 | **Storage footprint:** LZ4 for hot data, zstd for archives, BLAKE3 content-addressed chunks with dedup. | Measured: 2× (code) / 7× (logs) with LZ4, 13–19× logs with zstd, 11× for file versions via dedup. §23 |
| D24 | **Pinned Rust stack:** `gpui-pre` 0.3.14 + `gpui-component` 0.11, `rmcp` 3.12, `agent-client-protocol` 5.6, `portable-pty` + `process-wrap`, `alacritty_terminal`, `gix` + git CLI, `keyring`, `rusqlite`, `lz4_flex`/`zstd`/`blake3`. | All permissive; Codex (Apache-2.0) as reference implementation; Zed GPL code off-limits. §17.5 |
| D25 | **Remote environments over our own Nostr mesh:** one app drives sessions on several machines (T3 Code style), connected by a Tailscale-style mesh with Nostr keys and relays for signaling, reimplemented in Rust after nostr-vpn. Planned, not started. | No account, no coordination server of our own, no admin install; each machine keeps its own workspace, sandbox and keys. §22.4 |

New laws L14–L21 (§17.3): startup tax × turns · compress only what is never needed verbatim · mask rarely and only when
it pays · discoverable, not loaded · interception before invention · deterministic safety first · the runtime ends loops ·
storage is a cost too.

---

## 1. Goals, non-goals, success metrics

### 1.1 Goals

1. **Minimise cost per completed task**, measured in: (a) dollars at list price, (b) output tokens, (c) total
   context-resident tokens, (d) number of model round trips, (e) wall-clock time.
2. **Be at least as reliable as the best mainstream harness** on edit tasks (first-try edit validity ≥ 95 %,
   zero silent corruption — every applied edit is the edit the model meant or it is rejected).
3. **Be model-agnostic**: Claude, GPT, and the long tail of OpenAI-compatible models (DeepSeek, Qwen, GLM,
   MiniMax, MiMo, …) through one provider abstraction, with per-model tuning.
4. **Native, fast, pleasant GPUI UI**: streaming previews of edits as they are generated, diff review,
   approvals, undo, follow-the-agent.
5. **Rust all the way down**: the edit engine, search, file IO, tokenizer accounting, and provider clients are
   Rust; no Node/Bun runtime required.

### 1.2 Non-goals (for v1)

- Not a general IDE. We embed an editor view for diffs/review, not a full Zed replacement.
- No fine-tuning/training of models. We optimise the harness; the model is a parameter.
- No hosted service. Local-first desktop app; providers are remote APIs (or local models). Remote environments
  (§22.4) connect the user's own machines peer to peer; we run no server for them.
- No exotic modalities in v1 (browser automation, computer use, voice) — designed for, not built.

### 1.3 Success metrics (tracked from M1 on, see §13)

| Metric | Definition | v1 target |
|---|---|---|
| **$ / completed task** | list-price cost of all requests in a task that ends with tests/acceptance passing | −40 % vs. a Claude-Code-like baseline harness on the same model |
| **Output tokens / edit** | tokens in edit tool-call arguments | median ≤ 60 on our edit suite |
| **First-try edit validity** | share of edit calls that parse + apply on first attempt | ≥ 95 % on every routed model |
| **Silent-wrong rate** | edits that applied but produced unintended content | ≤ 0.5 % (with post-edit preview + checks) |
| **Round trips / task** | model requests per completed task | −25 % vs. baseline |
| **Read tokens / task** | tokens of read/search output entering context | −35 % vs. baseline |
| **Cache hit ratio** | `cache_read / (cache_read + cache_write + uncached input)` | ≥ 90 % in agent loops |
| **Startup tax** | preamble tokens per request (system prompt + core tool definitions + always-loaded instructions + KB index) | ≤ 2.5k |

### 1.4 Glossary

| Term | Meaning |
|---|---|
| **Tag** | 4 uppercase hex chars identifying one *version* (snapshot) of one file, e.g. `[src/a.rs#1A2B]`. |
| **Snapshot store** | Session-scoped, harness-side memory of file versions the model has seen (text + seen lines). |
| **Seen lines** | Exact set of line numbers of a version that were actually displayed to the model. |
| **Anchor** | A `(tag, line number)` pair; the only thing the model needs to emit to locate an edit. |
| **Body rows** | `+text` lines in a patch: the final content to write. Never old content. |
| **Remap** | Translating anchors authored against an older version to the current version via the version chain. |
| **Turn / round trip** | One model request + its tool executions. |
| **Lifetime cost** | What a token costs from the moment it enters the context until the session ends (§2). |
| **LinePatch** | Working name for our edit language (hashline-v3-compatible core + extensions). |

---

## 2. Where tokens actually go: the cost model

"Use the least tokens" needs a precise cost function, otherwise we optimise the wrong thing. In an agent loop
every request re-sends the whole conversation; with prompt caching the re-sent prefix is cheap but not free.

### 2.1 Price structure (2026 list prices, per MTok)

| Model | input | output | cache write (5 min) | cache read | output ÷ input |
|---|---|---|---|---|---|
| Claude Opus 5.5 | $4.00 | $20.00 | 1.25× input = $5.00 | **0.05×** = $0.20 | 5× |
| Claude Sonnet 5.5 | $2.00 | $10.00 | $2.50 | 0.05× = $0.10 | 5× |
| Claude Haiku 5.5 | $0.10 | $0.50 | $0.125 | — | 5× |
| Claude Fable 5.2 | $8.00 | $40.00 | $10.00 | 0.025× = $0.20 | 5× |
| typical OpenAI/OSS | varies | 3–8× input | — | ~0.1× | 3–8× |

(Anthropic numbers from the current Claude API reference; other providers vary — encode them in the model
registry, §9.6, never in code.)

### 2.2 Lifetime cost of a token

A block of *n* tokens that enters the context and stays for *R* further requests costs:

```
input-side block  (tool results, user text):   n · p_in · (w + r·R)
output-side block (model-written tool args):    n · p_in · (o + w + r·R)

w = cache-write multiplier (1.25), r = cache-read multiplier (0.05 on Opus/Sonnet 5.5), o = output multiplier (5)
```

Computed for Opus 5.5 (our `bench2.py`):

| block stays for R more requests | $ per 1k input-side tokens | $ per 1k output-side tokens | output ÷ input |
|---|---|---|---|
| 0 | $0.0050 | $0.0250 | 5.0× |
| 10 | $0.0070 | $0.0270 | 3.9× |
| 30 | $0.0110 | $0.0310 | 2.8× |
| 60 | $0.0170 | $0.0370 | 2.2× |
| 100 | $0.0250 | $0.0450 | 1.8× |

**Consequences:**

1. Output tokens are 2–5× more expensive than input tokens *over a session* — not "5× always". Read output that
   sits in context for 60 turns costs almost half as much as the same number of output tokens.
2. **Context-resident tokens compound.** Trimming read output matters nearly as much as trimming edit output in
   long sessions. That is why D2/D5 (cheap reads) matter as much as D1 (cheap edits).
3. Output tokens are also **latency**: at 50–150 tok/s, a 150-token `apply_patch` vs a 50-token LinePatch is
   ~1–2 s of user waiting per edit, per edit, forever. In a GUI this is the most visible cost.

### 2.3 The cost of a round trip

Each extra request costs roughly:

```
turn_cost ≈ C_ctx · p_in · r            (re-reading the cached context)
          + T_think · p_in · o          (adaptive thinking / reasoning regenerated)
          + new_tokens · p_in · w       (the new tool result written to cache)
          + latency (TTFT + generation)
```

With a 60k-token context on Opus 5.5: 60k × $0.20/M = **$0.012** just to re-read, plus maybe 300–800 thinking
tokens (**$0.006–0.016**), plus 1–5 s. So **one avoided round trip ≈ 1–3 k output tokens saved**. That is
bigger than shaving a few tokens off every line of a read. Hence D3, D4, D6.

### 2.4 The cost of a failed edit

A failed edit costs: its own output tokens + the error result + a full round trip + the retry's output tokens,
and the failed attempt stays in context forever (append-only). In our run, `replace` averaged **1.83 edit errors
per episode** once runaway loops are counted and `apply_patch` silently applied wrong content 10× in 126
episodes. **First-try validity is the single most important property of an edit format.**

### 2.5 Anchor tax vs replay tax (the central trade-off)

- **Replay tax** (str_replace / diff formats): the model must output old text (`old_string`, `-` rows, context
  rows) on every edit. Paid in *output* tokens, per edit.
- **Anchor tax** (line-addressed formats): every read/search line carries an address (`12:`). Paid in *input*
  tokens, per line shown, for the rest of the session.

Break-even (edits per read needed for anchors to pay off), using our measurements (anchor 2.0 tok/line,
LinePatch saves ≈ 72 output tokens per edit vs `str_replace`, R = 30):

```
E* = (L · 2.0 · lifetime_in) / (72 · lifetime_out)
   = (300 · 2.0 · 0.0110) / (72 · 0.0310) ≈ 3.0 edits per 300 lines read
```

But: (a) practically every harness numbers its read output anyway (Claude Code's `cat -n` style costs *more*
than `N:`), so against a realistic baseline the anchor tax is negative; (b) retries saved by higher first-try
validity lower E* further; (c) we cut L with summaries/ranges and make search output double as anchors. The
remaining case where raw reads win — reading a large file only to look, never to edit — is served by `:raw`
reads (no anchors) and by summaries.

### 2.6 The cost-saving levers, ranked

| Rank | Lever | Typical saving | Section |
|---|---|---|---|
| 1 | Avoid round trips (batching, no read-after-edit, edit-ready search, diag in results) | 1–3k tok-equivalents per avoided turn | §6, §7 |
| 2 | First-try edit validity (format + error messages + recovery) | a full turn per avoided failure | §7.3, §8 |
| 3 | Don't replay old text (coordinates) | 40–90 % of edit output tokens | §7.3 |
| 4 | Summary-first / ranged reads | 35–70 % of read tokens | §7.1 |
| 5 | Prompt caching discipline (append-only, stable prefix) | 10–20× on re-read context | §10 |
| 6 | Cheap line addressing (`N:` not `%6d→` / hashes) | ~2 tok/line | §5.1 |
| 7 | No JSON escaping of code (freeform input) | 11–34 % of payload | §10.3 |
| 8 | Compact results (no echo of what the model wrote) | 100–5k tok per edit | §7.3.8 |
| 9 | Tool-definition diet (terse prompts, deferred tools) | 1–5k tok per request (cached) | §7.9 |
| 10 | Output shaping for bash/test/build (head/tail, dedupe, failures-only) | often 90 %+ of command output | §7.5 |


---

## 3. How omp does editing (deep dive)

Source studied: `github.com/can1357/oh-my-pi` at commit `1abf69e` (2026-11-27). Relevant code: `crates/edit/`
(Rust engine: `src/modes/hashline/*`, `src/store.rs`, `src/session.rs`, `src/diff_string.rs`, `src/fuzzy.rs`),
`crates/edit/prompts/*.md`, `crates/edit/grammars/*.lark`, `packages/coding-agent/src/edit/*`,
`docs/tools/{edit,read,grep,write}.md`, `packages/typescript-edit-benchmark/`, `.omp/skills/{tool-prompt-optimization,system-prompts}`.

### 3.1 The evolution: three generations of hashline

| Gen | When | Read output | Edit addressing | Why it changed |
|---|---|---|---|---|
| v1 | Feb 2026 (blog post "The Harness Problem") | `1:a3\|function hello() {` — every line tagged with a 2–3 char content hash | `replace 2:f1`, range `1:a3..3:0e`, `insert after 3:0e` (JSON ops) | Introduced: model proves it saw the line by recalling a pseudo-random tag; stale file → hash mismatch → reject. |
| v2 | spring 2026 | `N#XX:` (2-letter hashes) | same idea | Cheaper alphabet; still per-line. |
| **v3** | current | `[src/foo.ts#0A1B]` header once, then `41:def alpha():` | `PUT 41.=43:` etc. against the tagged snapshot | Per-line hashes are an **input-token tax on every read** (≈4.2 tok/line vs ≈2.0 for `N:`; §5.1). Staleness detection moved into a harness-side snapshot store keyed by a 16-bit file tag. |

The lesson that drives our design: **anything the harness can remember, the model should not have to carry in
its context.**

### 3.2 The read side

- **Header + numbered rows.** `[PATH#TAG]` then `LINE:TEXT` (no padding, colon separator). The tag is
  `xxh32(text with trailing spaces/tabs/CR stripped per line) & 0xFFFF`, printed as 4 uppercase hex
  (`store.rs::file_hash`). Immutable sources (skills, URLs, archives, agent outputs) and `:raw` reads get **no**
  header and no anchors — nothing to edit there.
- **Selectors in the path string**, not extra parameters: `file:50-100`, `:50+20`, `:-60` (tail), `:5-16,960-973`
  (multi-range), `:raw`, `:conflicts`. One string parameter keeps the schema tiny.
- **Default window** 300 lines (`read.defaultLimit`), hard caps 3 000 lines / 50 KiB per result.
- **Context around ranges:** a single bounded range adds 1 line before and 3 after (`:50-80` shows 49–83); raw and
  multi-range reads are exact.
- **Structural summaries by default** for code ≥ 100 lines (≤ 2 MiB, ≤ 20 000 lines): declarations are kept,
  bodies elided as `…` or merged `{ … }` lines, and a footer names the concrete elided ranges:
  `[…NNln elided; re-read needed ranges, e.g. <path>:5-16,40-80]`. Prose (`.md`, `.txt`) is not summarised by default.
- **Seen lines.** Each read records *exactly which line numbers were displayed* for that snapshot
  (`EditStore`, `seen_lines`). Elided lines are unseen.
- **Long lines** are cut at a display column cap (grep: 512 bytes) with `…` and a column marker; only lines that
  could have been shown cut are restricted when provenance is missing.
- **Spills.** Truncated outputs are saved as `local://N.log` artifacts readable with the same selectors.
- **Loop breaker.** From the third identical read result for a path, a hint suggests narrowing or proceeding.
- **Ordering.** A read issued in the same assistant message as an earlier write-capable call waits for that
  call to settle (`earlierEffectsSettled`) so parallel calls see a consistent file.

### 3.3 The edit language (hashline v3)

Tool input is a single string (`{ input: string }`), optionally wrapped in `*** Begin Patch` / `*** End Patch`
(required by the strict Lark grammar used for constrained decoding on providers that support custom tools).

```text
[greet.py#A1B2]          ← section header: path + tag copied from the latest read/search/edit result
PUT 1*:                  ← replace the syntactic block starting at line 1 (tree-sitter)
+@cache
+def greet(name):
+    print(f"Hi, {name}")
[lib/greet.py#3C4D]      ← another file in the same call
PUT <1 @fn               ← paste named register @fn before line 1
```

| Form | Effect |
|---|---|
| `PUT N.=M:` + `+` rows | replace inclusive lines N..M (`N.=N` for one line) |
| `PUT N*:` + rows | replace the multi-line syntactic block opening at N (tree-sitter node end) |
| `PUT <N:` / `PUT >N:` + rows | insert before / after N; `PUT <1:` file head; `PUT >$:` append |
| `PUT >N*:` + rows | insert after the block opening at N (sibling depth) |
| `CUT N.=M` / `CUT N*` [`@name`] | delete (and capture into a register) |
| `PUT <N [@name]` / `PUT >N [@name]` | paste a register into a gap (anonymous register allowed) |
| `PUT N.=M @name` / `PUT N* @name` | replace a range/block with a named register |
| `REM` | delete the file |
| `MV DEST` | write the edited file to DEST and delete the source |

Rules that matter for tokens and reliability:

1. **All line numbers refer to the original tagged snapshot**, never to positions shifted by earlier hunks in the
   same call. The model never does arithmetic.
2. **Body rows are final content only** — `+text`, lone `+` = blank line, literal leading `+`/`-` escaped as
   `++`/`+-`. Never `-` rows, never context rows. Body length is independent of range length.
3. **Tight ranges**: separate non-adjacent changes; never include unchanged "keeper" lines; never start/end a
   range mid-expression.
4. **Block ops anchor the opener line** (never a closer/blank/inner line); decorators/attributes/doc comments
   are included when the first one is anchored (Rust: first `#[...]`/`///` resolves through the item). Markdown
   heading blocks run to the next heading of equal or higher level.
5. **Registers** make moves nearly free: `CUT 40.=90 @f` + `PUT <12 @f` moves 51 lines for ~12 output tokens.
   Named registers persist for the session (published only after their writes land); the anonymous one is
   batch-local.
6. Multi-section calls are **parsed and staged completely before any write** (fail fast); same-path sections are
   merged so their original anchors apply together.

The grammar (`crates/edit/grammars/hashline.lark`, ~250 tokens) is shown in Appendix A.

### 3.4 The safety machinery (all harness-side, zero context cost)

| Mechanism | What it does | Where |
|---|---|---|
| **Snapshot store** | Per path up to 4 full versions (LF-normalised, BOM-stripped), 256 paths, 64 MiB global budget, LRU. Files > 4 MiB get a tag but no retained text; > 64 MiB no tag. Evicted versions keep their *seen-line provenance* (keyed by 64-bit text hash). | `store.rs` |
| **Tag validation** | Untagged or placeholder-tagged sections (`#AUTO`, `#????`, bare `#`) are rejected; the reply carries the current tag. A tag issued for *another* file is classified (`other_file_tag`). | `patcher.rs`, `mismatch.rs` |
| **Seen-lines enforcement** (`edit.enforceSeenLines=true`) | Edits touching lines never displayed (elided, out of window, collapsed) are rejected; the rejection **reveals** those lines, which then count as seen, so an identical resend succeeds. Multi-file: all files' unseen lines are revealed in one rejection. | `patcher.rs` |
| **Stale-tag recovery** | If the tag names an older retained version: build a line map from a text diff (only untouched lines map), remap every anchor, then verify (a) each anchor still sits in the *same enclosing construct* (tree-sitter node kind + opener text, innermost first), (b) the replacement body does not look "aimed at the authored lines" (heuristic for numbers copied from an untagged current view like `grep -n`), (c) the result does not break a file that parsed. Only a provably unique, safe result applies; otherwise a mismatch reply shows the current tag and anchored context. | `recovery.rs` |
| **Boundary-echo detection** | Bodies that restate the line just above/below their range ("opens by restating the N line(s) just above the range") — a classic line-range failure that duplicates lines. | `apply.rs`, `messages.rs` |
| **Overlap/order checks** | Conflicting overlapping ranges rejected; exactly repeated ranges coalesce to the later body with a warning; amplification limit 100 000 expanded lines. | `parser.rs`, `apply.rs` |
| **No-op guard** | A single byte-identical edit returns a no-change diagnostic; the **third consecutive identical no-op is an error**; in multi-section calls any no-op rejects the batch. | `store.rs` (`NOOP_HARD_LIMIT = 3`) |
| **Parse-regression check** | A newly introduced syntax error does not roll back, but warns; optional `edit.autoRepair` asks a small model to repair and accepts only a reparsed repair. | `packages/coding-agent/src/edit/auto-repair.ts` |
| **Generated-file block** | Files recognised as generated are refused (`edit.blockAutoGenerated`). | — |
| **Non-regular files** | FIFOs, sockets, devices refused in every mode (reading could block forever). | `files.rs` |

### 3.5 Results: what the model sees after an edit

A successful section returns a fresh `[path#TAG]` header, optional block-resolution/move lines, a **compact
post-edit preview** and a `Warnings:` block if recovery/normalisation happened. The preview
(`diff_string.rs::build_compact_diff_preview`):

- shows the **current** file's numbered lines around the change (`N:TEXT`, current numbering);
- shows **no removed lines** (the model knows what it removed);
- collapses long added runs to the first 2 and last 2 lines with `…` (`DEFAULT_ADDED_RUN_CONTEXT_LINES = 2`) —
  the model knows what it wrote;
- the full unified diff, `oldText`/`newText`, diagnostics etc. go to `details` for the UI only.

Error results carry `details.errorKind` from a closed taxonomy: `unseen_lines`, `stale_tag`, `unknown_tag`,
`other_file_tag`, `missing_tag`, `header_only`, `out_of_range`, `ambiguous_boundary`, `no_change`,
`file_not_found`, `parse`, `no_match`, `invalid_utf8`, `plan_mode`, `unresolved_url`, `io`, `write_failed`,
`apply` — counted per session. Error strings are kept byte-stable across the TS→Rust port ("models are trained on
them").

### 3.6 Streaming

`stream_json::ArgStream` turns raw tool-call argument deltas into `ArgSnapshot`s; `ModeEngine::preview` parses the
complete portion of an in-flight payload and computes read-only diffs for the TUI. Transient states (unresolved
blocks, stale tags, empty pastes) are skipped while streaming rather than shown as failures. Execution re-reads
and validates from scratch.

### 3.7 Other modes omp ships (and when it uses them)

| Mode | Wire | Notes |
|---|---|---|
| `replace` | `path, old_string, new_string, replace_all?` | Fuzzy whitespace matching (`fuzzy.rs`, threshold configurable). **Automatic fallback for Kimi, MiMo, MiniMax, DeepSeek, StepFun, Codex Spark, GLM-5.3-Flash** unless `PI_STRICT_EDIT_MODE`. |
| `patch` | `path, edits[{op, rename?, diff?}]` | Unified-diff-ish hunks with `@@ anchor` lines. |
| `apply_patch` | `input` (Codex V4A envelope) | Matching cascade: exact → trailing-ws trimmed → both-ends trimmed → Unicode-punctuation normalised; never substring/similarity. Also intercepts `apply_patch <<'EOF'` shell calls when no such binary exists. |
| `sloppy` | `input`: `*** Edit File:` + `*** Find`/`*** Replace`/`*** Insert Before/After`/`*** Cut`/`*** Paste …` | Text anchors with `…` captures (Find first line, `…`, last line → addresses a block; Replace re-emits captures). `*** Replace Block: <opener prefix>` locates a block by its first line. Applies the operations that match and reports the rest. |
| `magic` | `input`: `# path` + bullet descriptions | Main model describes changes in words; an auxiliary model (with `search`/`read` over the draft) performs exact `old_string → new_string` edits; drafts must still parse; written through the normal engine. |
| `none` | — | No edit tool; bash only. |

Mode resolution order: model-specific variant (`edit.modelVariants`, longest substring match) → env → setting →
default `hashline`. Models flagged `editPromptVariant: "compact"` get a 445-token prompt instead of 563.

### 3.8 How omp writes tool prompts (this is part of the token budget)

From `.omp/skills/tool-prompt-optimization` and `system-prompts`:

- **Dense, imperative, RFC-2119 keywords** (`MUST`, `NEVER`, `SHOULD`, `AVOID`) — `NEVER`/`AVOID` are single tokens
  in cl100k/o200k. Tactical bullets 5–12 words. `X? Y.` instead of "If X, then Y."
- **Surface, not machinery:** prompts teach *when* to use a tool, its input grammar, and agent-owned failure
  shapes. Never recovery heuristics, fuzz factors, internals — "if a detail cannot change agent behaviour, it does
  not belong".
- **Examples are the contract**; the canonical shape goes last (models anchor on the latest example).
- **Probe-based pruning:** predict a prompt's body from `(name, schema, blank outline)` with a panel of models;
  lines that are reliably recovered are *prune candidates* — but every cut line must survive `git blame` (many lines
  are "scar tissue" from real incidents).
- Measured sizes (o200k): hashline prompt 563 tok (compact 445), replace 269, apply_patch 628, patch 649, sloppy 451,
  read 543, grep 191.

### 3.9 omp's benchmark (and its published results)

`packages/typescript-edit-benchmark`: take real source files, apply a **mutation whose inverse is known** (operator
swaps, boolean flips, off-by-one, removed optional chaining, swapped call args, unicode-dash lookalikes,
**duplicate-line-flip** — change one copy of a line that repeats elsewhere, composite multi-edit), describe the
change precisely (it tests *edit precision*, not bug finding), plus **structural tasks** (case-label fallthrough,
delete duplicate block, move block, remove `if (true) {` wrapper and dedent, swap blocks/lines/if-else bodies).
Fresh session per task, 3 runs, compare before/after formatting.

Published (Feb 2026, 16 models × 3 formats × 180 tasks × 3 runs): hashline beat patch on 14/16 models, ~+15 pts on
average; Grok Code Fast 1 went 6.7 % → 68.3 %; MiniMax more than doubled; Grok 4 Fast output tokens −61 % (fewer
retry loops); Gemini 3 Flash +8 pts (78.3 %); Claude Sonnet 4.5 +14.4 pts vs patch, +3.3 vs replace; GPT-5.2 Codex
+4.6 vs patch; DeepSeek V3.2 was the exception (−5 vs patch, −8.3 vs replace).

### 3.10 The critique: "the anchor tax"

A June 2026 replication ("The Harness Problem Is Also A Training Problem", aaroncql.com) measured *dollars*, not
just pass rates, on 12 tasks × 5 models (GPT 5.5, Opus 4.8, Gemini 3.5 Flash, DeepSeek V4 Flash, Qwen 3.6 35B):

- `replace` was the most robust (≈ 100 % pass, near-zero invalid calls).
- `patch` (V4A) is first-try clean only for models trained on it (GPT 5.5, Opus 4.8); others had 0 % first-call
  validity and paid 6–22× input tokens recovering — or never recovered.
- hashline (per-line hash variant) was **8–38 % more expensive than replace in dollars**: "every read call
  injects the hash anchors, and every edit changes the anchors again", forcing read → edit → read → edit cycles.
  It only paid off at high edit density.

Our response to the critique is built into the design: per-line hashes are gone (v3, −52 % anchor cost), anchors
survive the model's own edits (D3), edit results carry fresh anchors so re-reads are unnecessary, search output
doubles as anchors (D4), and summaries/ranges shrink what is read (D5). The critique is also a reminder that
**format choice must be measured per model** (D9) and that **dollars per completed task** (D10), not pass rate, is
the metric.

### 3.11 What we will copy, adapt, or skip

| omp feature | Verdict | Notes |
|---|---|---|
| v3 surface syntax (`[P#T]`, `N:`, `PUT`/`CUT`, `+` rows, original numbering) | **Copy** | Possible transfer from models' exposure to omp traces; it tested best in our run. |
| Snapshot store, seen lines, reveal-on-reject | **Copy** | Core of D2. |
| Stale-tag recovery | **Adapt → first-class contract** (D3) | Same algorithms (diff line map + construct identity + safety heuristics), but documented to the model as "pair numbers with their tag". |
| Block ops `N*` via tree-sitter | **Copy in M3** | Saves the model from computing block ends; needs per-language grammars. |
| Registers / `CUT`+`PUT` moves | **Copy in M3** | Huge win for refactors (moves become O(1) tokens). |
| `REM` / `MV` | **Copy** | Cheap file ops without bash. |
| Compact post-edit preview | **Copy** | D3. |
| Edit-ready grep output | **Copy** | D4. |
| Summary-first reads | **Copy** | D5; tree-sitter based. |
| No-op guard, boundary-echo detection, overlap checks | **Copy** + extend with a *runaway-call guard* | We saw 160–255 identical calls in one turn. |
| `apply_patch` interception of shell heredocs | **Copy** | Codex-trained models will try it anyway. |
| `replace` fallback with fuzzy cascade | **Copy** | Per-model routing (D9). |
| `sloppy` mode | **Skip in v1** | Complex (6.5k LOC); revisit if a routed model needs text anchors. |
| `magic` mode (describe → aux model applies) | **Experiment (M6)** | With Haiku 5.5 at $0.10/$0.50 an apply model is nearly free; measure end-to-end $. |
| Lark grammars for constrained decoding | **Copy** | For OpenAI custom tools. |
| Terse RFC-keyed prompts + probe pruning | **Copy the discipline** | §7.9. |
| Mutation benchmark | **Copy & extend** | §13 (multi-turn, multi-file, sequential dependent edits to measure the anchor tax). |

---

## 4. The rest of the landscape

| Harness | Read | Edit | Strengths | Weaknesses / lessons |
|---|---|---|---|---|
| **Claude Code** | `cat -n` style numbered output (padded number + separator), offset/limit, must-read-before-edit | `Edit{file_path, old_string, new_string, replace_all}`, `Write`; rejects if file changed since read | Claude models are trained on it; simple mental model | Replay tax on every edit; "String to replace not found" is common enough to have its own issue megathread; non-unique matches; padded numbering costs 3.3–4.1 tok/line (§5.1) |
| **Anthropic text-editor tool** (`text_editor_20250728`, `str_replace_based_edit_tool`) | `view` (+`view_range`, `max_characters`) | `str_replace`, `insert` (after line N), `create` | Schema-less, built into Claude models (no schema tokens to tune) | Same replay tax; no multi-edit per call |
| **Codex CLI** | shell (`sed -n`, `rg`, `nl`) | `apply_patch` V4A envelope, sent as a freeform *custom tool* with a grammar on GPT-5 models | First-try clean on GPT/Codex models; no JSON escaping | Other models "don't speak the language": patch failure rates of 46–51 % (GLM-4.7, Grok 4) in omp's benchmark; 3 lines of context per hunk = replay tax |
| **Aider** | repo map (tree-sitter tags + graph ranking) as compressed context; whole files on request | `whole`, `diff` (SEARCH/REPLACE), `udiff`, `diff-fenced`, `editor-*`; architect/editor split (strong model plans, cheaper model edits) | Format chosen per model; repo map is an excellent context compressor | Format alone swung GPT-4 Turbo from 26 % to 59 %; weak models couldn't produce valid diffs at all |
| **Cursor** | — | Main model writes a *lazy* edit with `// ... existing code ...`; a fine-tuned 70B "apply" model merges it (speculative decoding) | Main model output is small; apply is fast | Needs a second model; Cursor itself notes full rewrites beat diffs for files under ~400 lines; Morph / Relace sell apply models as APIs |
| **Zed** (built on **GPUI**) | outline + ranged reads | `edit_file` = a *second request to the same model* reusing the cached conversation, streaming `<old_text>`/`<new_text>` XML; streaming fuzzy matcher (DP alignment) shows the located range live; exact-substring precedence then fuzzy fallback; `line=` hint for ambiguity; re-indentation of replacements | Great streaming UX in GPUI (follow the agent); eval-driven development — evals run 100–200× and gate CI | Still replays old text; residual malformed output (≈5 % mismatched tags after prompt fixes, 1–2 % empty `old_text`) handled in code; second request costs a turn |
| **OpenCode** | numbered read output | `edit` (old/new) through a cascade of ~9 "replacers" (exact, line-trimmed, block-anchor, whitespace-normalised, indentation-flexible, escape-normalised, trimmed-boundary, context-aware, multi-occurrence); LSP diagnostics after edits | Very forgiving matching | Forgiveness can apply an edit in the wrong place; replay tax |
| **Gemini CLI** | `read_file` | `replace{old_string, new_string, expected_replacements}` + an LLM "edit corrector" when matching fails | Recovers escaping mistakes | The corrector is another model call |
| **Cline / Roo** | numbered reads | SEARCH/REPLACE blocks (`replace_in_file`, `apply_diff` with `:start_line:` hints); fuzzy (Levenshtein threshold); multi-file | Line hints reduce ambiguity | Replay tax; fuzzy matching risks |
| **Amp** | — | `edit_file{old_str,new_str,replace_all}`, `create_file`, `undo_edit` | Simple | Replay tax |

Research signals:

- **JetBrains Diff-XYZ**: no single edit format dominates across models and tasks.
- **EDIT-Bench**: only one model exceeded 60 % pass@1 on realistic editing tasks.
- **Zed's experience**: prompt changes reduce malformed-output rates but never to zero — the parser must handle the
  residue deterministically and be tested with randomised chunk boundaries.

**Where the field agrees:** (1) the format matters as much as the model; (2) whatever the model was trained on wins
on that model; (3) errors must be cheap to recover from; (4) streaming matters for UX.
**Where we can beat it:** nobody but omp combines coordinate addressing with harness-side verification, and
nobody treats *round trips* and *context lifetime* as first-class costs in the tool design.

---

## 5. Our measurements

All scripts and raw data are in [`bench/prototype/`](bench/prototype/README.md)
(`scripts/{bench,bench2,bench_tok,bench_edit,analyze,tnt}.py`, `results/edit_results.jsonl`). M0 (§14) ports the edit
benchmark to the Rust `mc-bench` crate.

**Tokenizer caveat.** Counts are tiktoken `o200k_base` (exact for GPT-4o/5-family) with `cl100k_base` as a second
opinion. We also sent the same documents to 7 model ids on `tnt-flo` and read `usage.prompt_tokens`: all 7 agreed
with o200k within ±0.5 % — the proxy evidently computes `usage` with a single tokenizer, so this confirms the o200k
numbers but is **not** per-model ground truth. Claude's tokenizer typically yields ~15–35 % more tokens on code; the
*relative* rankings below are robust, absolute Claude numbers must be re-measured with `count_tokens` (M1 task).

### 5.1 Read-format overhead (tokens per line over raw content)

| Format | text.rs (517 ln, tabs) | issue_index.py (289 ln, spaces) | settings.ts (195 ln, tabs) | replace.rs (280 ln, tabs) |
|---|---|---|---|---|
| raw | 0 | 0 | 0 | 0 |
| **`N:` (omp v3, our default)** | **+1.99 (+24 %)** | **+1.98 (+23 %)** | **+2.02 (+26 %)** | **+2.02 (+28 %)** |
| `N\|` | +1.99 | +2.02 | +1.99 | +1.98 |
| `N<TAB>` | +1.55 | +1.21 | +1.63 | +1.26 |
| `N<SPACE>` | +1.41 | +1.16 | +1.49 | — |
| `N→` | +2.13 | +2.16 | +2.10 | — |
| `%6d<TAB>` (`cat -n`) | +3.55 (+43 %) | +3.21 (+37 %) | +3.63 (+46 %) | +3.26 (+46 %) |
| `%6d→` (Claude-Code-like) | +4.13 (+50 %) | +4.16 (+48 %) | +4.10 (+52 %) | +4.05 (+57 %) |
| `N:hh\|` (hashline v1) | +4.15 (+50 %) | +4.24 (+49 %) | +4.27 (+54 %) | +4.19 (+59 %) |
| `N#XX:` (hashline v2) | +4.15 | +4.07 | +4.22 | +4.16 |
| number on every 5th line only | +0.40 | +0.39 | +0.39 | — |

Other facts: line numbers up to 999 are one token, 1000+ are two (o200k groups digits by 3); the `[path#TAG]` header
costs ~11 tokens once per read; `#1A2B` alone is 5 tokens. A tab separator saves 0.4–0.8 tok/line over `:` but makes
indentation ambiguous for tab-indented files — an **experiment**, not a default (§16).

### 5.2 JSON-escaping overhead (code inside a JSON string)

| File | raw tokens | JSON-escaped | overhead |
|---|---|---|---|
| text.rs (tabs) | 4 274 | 5 336 | **+24.8 %** |
| replace.rs (tabs) | 2 000 | 2 680 | **+34.0 %** |
| settings.ts (tabs) | 1 543 | 1 946 | **+26.1 %** |
| issue_index.py (spaces) | 2 500 | 2 817 | **+12.7 %** |

Tabs (`\t`), quotes (`\"`), backslashes and newlines (`\n`) all escape into extra tokens. Freeform (non-JSON) tool
input saves this on every byte of code the model writes.

### 5.3 Structural summaries (crude brace/indent prototype — omp's tree-sitter version is better)

| File | full numbered read | summary | ratio |
|---|---|---|---|
| text.rs | 5 305 | 3 020 | 57 % |
| issue_index.py | 3 072 | 1 719 | 56 % |
| settings.ts | 1 937 | 1 233 | 64 % |
| replace.rs | 2 566 | 714 | **28 %** |

### 5.4 Synthetic edit payloads (model output tokens, o200k, minimal-but-valid payloads)

`text.rs` (517 lines):

| Format | 1-line fix | 6-line block | insert 12 lines | delete 5 lines | 3 scattered fixes |
|---|---|---|---|---|---|
| `str_replace` (1 call per edit) | 55 | 187 | 214 | 66 | 145 (3 calls) |
| multi-`str_replace` (1 call) | 60 | 192 | 219 | 71 | 134 |
| `apply_patch` V4A (freeform) | 94 | 209 | 219 | 90 | 224 |
| unified diff (freeform) | 98 | 214 | 224 | 95 | 247 |
| hashline v1 JSON ops | 50 | 127 | 181 | 39 | 117 |
| **LinePatch / hashline v3 freeform** | **33** | **95** | **152** | **13** | **71** |
| LinePatch in JSON `{input}` | 40 | 111 | 178 | 19 | 84 |
| line-range JSON (`start/end/text`) | 56 | 122 | 179 | 38 | 116 |
| lazy `... existing code ...` | 55 | 124 | 197 | 45 | 134 |
| whole-file rewrite (JSON) | 5 348 | 5 348 | 5 495 | 5 299 | 5 350 |

The other three files show the same ordering (e.g. `replace.rs` 1-line fix: str_replace 140 because the line was not
unique and needed context, LinePatch 29). LinePatch is cheapest in every cell; wrapping it in JSON costs +15–25 %.

### 5.5 Post-edit result shapes (6-line edit)

| Result | tokens |
|---|---|
| ack only (`Edited src/x.rs.`) | 5 |
| ack + new tag | 10 |
| **compact preview (new tag + changed lines ±1, current numbering)** | **53** |
| unified diff echo | 64 |
| `cat -n` snippet ±4 lines with a sentence (Claude-Code-like) | 162 |
| whole file echo | 5 297 |

"Ack + tag" is cheapest but forces a re-read when the model wants to continue nearby; the compact preview is the
sweet spot because it supplies fresh anchors for the next edit (D3).

### 5.6 Live benchmark on `tnt-flo` (504 episodes)

**Setup.** Models: `claude-haiku-5-5`, `gpt-6-luna`, `deepseek-v4.1-flash`, `qwen-3.8-flash`, `glm-5.3-flash`,
`minimax-m3.1-flash`, `mimo-2.6-flash`. Files: `settings.ts` (195 ln, tabs), `issue_index.py` (289 ln, spaces),
`text.rs` (517 ln, tabs). Six task kinds per file (operator swap; 6-line block with 2 changes; re-insert 4 deleted
lines; delete a duplicated 4-line block; two distant fixes; change one copy of a duplicated line). Each episode =
system prompt + task + a prior `read` tool result rendered as `[path#TAG]` + `N:TEXT` (identical for all formats) →
the model must call `edit`; one error-feedback retry; ≤ 4 requests; success = byte-identical file. All formats are
JSON tools (the proxy has no freeform tools), so LinePatch pays its JSON-escaping cost here.

**Overall (126 episodes per format):**

| Format | final success | first-try valid | whitespace-insensitive success | median edit-arg tokens | p90 | median completion tokens | silent wrong edits |
|---|---|---|---|---|---|---|---|
| `replace` | 94.4 % | 90.5 % | 94.4 % | 121 | 243 | 157 | 6 |
| `apply_patch` | 89.7 % | 88.9 % | 97.6 % | 152 | 336 | 188 | 10 |
| **LinePatch (hashline v3 subset)** | **98.4 %** | **96.0 %** | **99.2 %** | **49** | **82** | **83** | **2** |
| line-range JSON | 92.1 % | 94.4 % | 96.0 % | 70 | 142 | 107 | 3 |

**Final success (first-try) per model, n = 18 each:**

| Model | replace | apply_patch | LinePatch | line-range JSON |
|---|---|---|---|---|
| claude-haiku-5-5 | 100 (89) | 94 (94) | **100 (89)** | 94 (94) |
| deepseek-v4.1-flash | 94 (89) | 89 (78) | **100 (94)** | 83 (94) |
| glm-5.3-flash | 94 (89) | **100 (100)** | 94 (89) | **100 (100)** |
| gpt-6-luna | 94 (83) | 89 (83) | **100 (100)** | 89 (89) |
| mimo-2.6-flash | 94 (94) | 83 (94) | **94 (100)** | 94 (94) |
| minimax-m3.1-flash | 94 (89) | 89 (89) | **100 (100)** | 94 (94) |
| qwen-3.8-flash | 89 (100) | 83 (83) | **100 (100)** | 89 (94) |

**Per task kind — final success / median edit-arg tokens (successful episodes):**

| Kind | replace | apply_patch | LinePatch | line-range JSON |
|---|---|---|---|---|
| op-swap | 95 % / 35 | 86 % / 112 | **100 % / 29** | 81 % / 46 |
| block-6 | 100 % / 132 | 86 % / 210 | **100 % / 82** | 90 % / 98 |
| insert-4 | **71 %** / 84 | 90 % / 133 | 90 % / 60 | **100 %** / 71 |
| delete-dup-4 | 100 % / 213 | 95 % / 183 | **100 % / 17** | 100 % / 36 |
| two-sites | 100 % / 121 | 86 % / 194 | **100 % / 71** | 90 % / 98 |
| dup-line | 100 % / 104 | 95 % / 83 | **100 % / 26** | 90 % / 44 |

**Error anatomy:**

- `replace`: "old_string not found" (copying mistakes, incl. `N:` prefixes and tabs) and "matches K locations"
  (the duplicate-line problem). Insertion is its weak spot (71 %): there is no native insert, so the model must quote
  an anchor, re-emit it and place the new lines correctly.
- `apply_patch`: context lines that don't match (mostly whitespace: 97.6 % whitespace-insensitive vs 89.7 % exact)
  and hunk lines missing their prefix; **10 silent wrong edits** — the worst of all formats.
- LinePatch: malformed range spellings (`PUT 91.91:`, `PUT 190:=190:`), one missing header, one empty insert body,
  one invalid JSON. **All of them are mechanically recoverable** (omp's parser already recovers several range
  spellings with a warning) → expected first-try validity with recovery ≈ 99 %.
- line-range JSON: schema-shape mistakes (missing `lines`, wrong field names, `edits` not an array, the *path* written
  into the `tag` field) — nested JSON is harder for models than a flat string grammar.
- **Runaway calls:** in 3 of 504 episodes (all on one task, three different models/formats) a model emitted
  **161–255 identical edit calls in a single response**. Validation kept the files correct (later copies hit a stale
  tag / missing old text), but each runaway burned ~10–20k output tokens. → a runaway guard is mandatory (§9.4).

**Interpretation.**

1. LinePatch wins or ties on 6/7 models and is the cheapest format in every task kind — while paying JSON escaping
   here. With freeform transport it gets another ~15–25 % cheaper (§5.4).
2. Differences of one task (5.6 pts) per model are within noise at n = 18; the *pooled* ordering is the robust result.
3. omp routes DeepSeek/MiMo/MiniMax/GLM-5.3-Flash to `replace` by default. Our single-turn tasks did not reproduce a
   hashline weakness for those families (DeepSeek 100 %, MiniMax 100 %, MiMo 94 %, GLM 94 %). Per-model routing must be
   **data-driven and re-measured on multi-turn sessions** before adopting either default (§13).
4. Line-range JSON is a reasonable fallback where a provider can't take a free string, but the flat string DSL is
   both cheaper and more reliable.

**Limitations:** single file per task, ≤ 4 requests, tasks state the exact change (edit precision, not bug finding),
three files, one run per cell, synthetic `read` (no summaries), proxy-reported usage. The M1 benchmark (§13) fixes
these.

---

## 6. Design laws for token-minimal tools

These are the rules every tool, prompt, and result format in the agent must obey. Each one is traceable to a
measurement in §5 or a mechanism in §3.

**L1 — The harness remembers; the model points.** State that the harness can keep (file versions, what was
displayed, cut text, full command output, diffs) never travels through the context window. The model emits
*references* (tags, line numbers, register names, artifact handles).

**L2 — Never make the model repeat what it has seen.** No `old_string`, no `-` rows, no context rows. Address by
coordinates. (Replay tax: §2.5, §5.4.)

**L3 — Never show the model what it just wrote.** Results confirm and re-anchor; they do not echo bodies. Removed
lines are never echoed; long added runs collapse to their first/last 2 lines. (§5.5.)

**L4 — Coordinates must be stable across the model's own actions.** A `(tag, line)` pair stays meaningful until a
change the model has not seen touches those lines. (D3.)

**L5 — First-try validity beats every micro-optimisation.** One retry costs more than 2 tok/line of anchors on a
300-line read. Grammars must be small, regular, line-oriented; parsers must recover common slips with a warning;
errors must state the fix. (§2.4, §5.6.)

**L6 — Fewer turns beat fewer tokens per turn.** Batch: many ops, many files, one call; parallel read-only calls;
results that pre-answer the next question (fresh anchors, new diagnostics). (§2.3.)

**L7 — Context is a compounding cost.** Every token shown stays for the rest of the session (§2.2). Default to
summaries, windows and pages; spill large outputs behind handles; show nothing twice.

**L8 — The transcript is append-only.** Never rewrite earlier messages to save tokens (breaks prompt caching and
preserved thinking). Pruning happens only via provider-native context editing / compaction or at deliberate
compaction boundaries owned by the harness. (§10, §11.)

**L9 — Don't make the model escape code.** Prefer freeform tool input with a grammar; else one flat string field;
never arrays of strings for code lines. (§5.2, §5.6.)

**L10 — Every token in a tool description must change a decision.** Surface, not machinery; examples over prose;
RFC keywords; measured, versioned, frozen per session for caching. (§3.8.)

**L11 — Route per model, by measurement.** Format, prompt variant, read window and fallbacks are per-model
configuration derived from our benchmark, never hard-coded beliefs. (D9.)

**L12 — Measure everything in dollars per completed task.** A change that saves tokens per call but adds retries or
turns is a regression. (§13.)

**L13 — Zero silent corruption.** Cheapness never comes from guessing: every fuzzy/recovery path must prove
uniqueness or reject; every applied edit is shown back (compactly) so the model can notice a wrong landing.

---

## 7. The tool suite — specifications

### 7.0 Inventory

> Round 2 update: the final inventory (core / deferred / commands / virtual paths / interceptions) and its
> preamble budget are in §17.4; `ask`, `plan` and the discovery mechanism are specified in §20.5 and §21.2.

Core tools (always loaded, ≈ 1.8k tokens of definitions in total — budget enforced in CI):

| Tool | Purpose | Replaces |
|---|---|---|
| `read` | files, ranges, summaries, directories, images, documents, internal handles (`out://`, `job://`) | `cat`, `head`, `sed -n`, `ls`, `tree` |
| `search` | regex/literal content search, edit-ready anchored output; file-name search via `files:` mode | `grep`, `rg`, `find`, `fd`, `glob` |
| `edit` | LinePatch (default) / `replace` / `apply_patch` (per-model) | `sed -i`, heredocs, editors |
| `write` | create or fully overwrite a file | `cat > file` |
| `run` | shell commands, background jobs, with output shaping | bash |
| `lsp` | definition, references, rename, symbols, diagnostics, code actions — anchored output | text search for symbols, manual renames |

Deferred tools (loaded on demand via provider tool search / mid-conversation tool addition, §10.5): `task`
(subagent), `ask` (structured question to the user), `todo`, `web`, `ast` (structural search/rewrite), `notebook`,
`checkpoint`/`undo`, MCP tools.

Naming: short, verb-like, distinctive (`read`, `search`, `edit`, `write`, `run`, `lsp`). Parameter names are
emitted on *every* call, so keep them short but self-explanatory (`path`, `pattern`, `input`, `cmd`).

### 7.1 `read`

#### 7.1.1 Input

```json
{"path": "src/engine/apply.rs:120-180"}
```

One required string. Selectors are suffixes (omp-compatible), so the schema stays a single field:

| Suffix | Meaning |
|---|---|
| *(none)* | whole file; code files ≥ 100 lines → **summary** (§7.1.3); others → first 300 lines |
| `:N` / `:N-` | from line N (300-line window) |
| `:A-B` | inclusive range (adds 1 line before, 3 after when constrained) |
| `:A+C` | C lines from A |
| `:-K` | last K lines |
| `:A-B,C-D,…` | multiple ranges (exact, merged, sorted) |
| `:raw` / `:A-B:raw` | verbatim: no header, no numbers, no summary (for look-only reads; ~24 % cheaper) |
| `:outline` | force summary even for small files |
| `:sym:<name>` *(M3)* | the syntactic block of a symbol (tree-sitter / LSP) — "show me `fn apply_ops`" |

Literal paths win over selector parsing (a file really named `a:1-2` is read as such). A missing path gets a
unique-suffix match across the workspace (`[resolved 'apply.rs' → 'crates/edit/src/apply.rs']`), never a guess
among several.

#### 7.1.2 Output (editable text file)

```text
[crates/edit/src/apply.rs#7C1E]
120:	fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> {
121:		let base = self.base_lines();
…
183:	}
[1417 lines; more: :184-483]
```

- Header `[PATH#TAG]` exactly once per file (paths relative to the workspace root; absolute outside it).
- Rows `N:TEXT` — unpadded decimal, colon, then the line verbatim (tabs kept as tabs).
- Gaps inside a multi-range read are a single `…` row.
- Footer only when something was not shown: total line count + the next page selector. No footer when the whole
  requested range was shown.
- Lines longer than `max_cols` (default 400 bytes) are cut: `…[+2312 bytes; :raw]`; such lines are marked "seen
  truncated" and edits replacing them require a raw/ranged read first (prevents editing bytes the model never saw).
- CRLF files are displayed with LF; a trailing `[CRLF]` marker in the header (`[path#TAG crlf]`) only when the file
  uses CRLF, so the model doesn't emit `\r`. The engine restores line endings on write.
- BOM stripped for display, restored on write. Invalid UTF-8 → binary notice unless `:raw`.

#### 7.1.3 Structural summary (code files ≥ 100 lines, no selector)

Tree-sitter-based (languages: Rust, TS/JS/TSX, Python, Go, C/C++, Java/Kotlin, C#, Ruby, PHP, Swift, Lua, Bash, TOML/
YAML/JSON keys, Markdown headings). Keep: imports (collapsed to one line if > 5: `12-31:use … (20 lines)`), type/
struct/enum/trait/class/interface declarations with field lists (if short), function signatures, impl/class
headers, top-level constants, doc-comment first lines. Elide: function bodies longer than 3 lines, long literal
tables, test bodies.

```text
[crates/edit/src/apply.rs#7C1E] outline
1:use std::collections::BTreeSet;
2-14:use … (13 lines)
16:pub struct Applier {
17:	base: Vec<String>,
18:	seen: SeenSet,
19:}
21:impl Applier {
22:	pub fn new(base: Vec<String>, seen: SeenSet) -> Self { … }
27:	pub fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> { … }
96:	fn remap(&self, anchor: Anchor) -> Option<u32> { … }
…
[outline; 1417 lines, 1161 elided — read ranges e.g. :27-95,96-140]
```

Rules: elided lines are **unseen** (cannot be edited until displayed); the footer names concrete ranges (copy-able
selectors); a signature line carries its block's line span implicitly (the next numbered line), so the model can
read `:27-95` exactly. Prose files are never summarised by default.

#### 7.1.4 Directories

Depth-2 tree, ≤ 12 entries per directory (`… 31 more`), recent-first, sizes for files, `/` suffix for dirs,
gitignore respected. Optional `:all` for a full listing (paged).

#### 7.1.5 Dedup and re-reads

- **Identical re-read** of a range whose current tag equals the tag the model already saw, and whose previous output
  is still in context (not cleared/compacted): `[path#TAG] unchanged since your read of 120-183` (≈ 12 tokens) —
  *M2 experiment, default off until the benchmark proves models handle it.* Always honoured with `:fresh`.
- **Re-read after external change** (*M4 experiment*): return only changed hunks relative to the version the model
  last saw, numbered in the new version, plus the new tag:
  `[path#9F3E] changed since #7C1E: 3 hunks` then the hunks. Unchanged parts stay valid via remapping (L4).
- Third identical read → loop-breaking hint (omp behaviour).

#### 7.1.6 Bookkeeping (harness side)

Every editable read records: snapshot (text, tag), seen-line ranges (including the context lines), the display
column cap, and the turn index (for dedup and for compaction invalidation, §11.3).

### 7.2 `search`

#### 7.2.1 Input

```json
{"pattern": "fn apply_ops", "path": "crates/edit", "opts": "i,ctx=1"}
```

- `pattern`: Rust regex (fallback PCRE2 for look-around); literal when `opts` has `F`.
- `path`: file / dir / glob / `;`-separated list / `!exclusion` globs (default: workspace root, gitignore on).
- `opts` (one short string instead of many booleans — fewer schema tokens, fewer emitted keys):
  `i` (ignore case), `F` (fixed string), `w` (word), `ctx=N` (context lines, default 0), `files` (file names only),
  `skip=N` (pagination), `max=N`, `multiline`.

#### 7.2.2 Output (edit-ready)

```text
crates/edit/src/
 apply.rs#7C1E
  27:	pub fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> {
 modes/hashline/
  patcher.rs#11F0
   311:		applier.apply_ops(&ops)?;
[2 matches in 2 files]
```

- Prefix-folded directory tree; one `name#TAG` per file (the tag makes the hit directly editable).
- `N:TEXT` rows for matches; with `ctx>0`, context rows are ` N:TEXT` (leading space) and matches `*N:TEXT`.
- Caps: 20 files per page, 50 matches per page, 5 per file before "`+12 more in file; search path=<file>`", lines
  windowed around the match at 300 bytes (`…[col 1201]`).
- Records snapshot + seen lines for every displayed row → `edit` can target those lines immediately (D4).
- `files` mode prints paths only (tree-folded) — replaces `glob`/`find`.
- Zero matches: `No matches (searched 1 284 files; 3 skipped binary)` — the count tells the model whether its scope
  was right.

### 7.3 `edit` — LinePatch

#### 7.3.1 Wire formats

| Provider capability | Wire | Notes |
|---|---|---|
| Freeform/custom tools with grammar (OpenAI Responses `type: "custom"`, Lark) | raw patch text | Envelope `*** Begin Patch` … `*** End Patch` required by the strict grammar (Appendix A). No escaping. |
| JSON tools (Anthropic, OpenAI-compatible, everything else) | `{"input": "<patch>"}` | One flat string. Anthropic: `eager_input_streaming: true` (stream the body as it is generated) + `strict: true`. Envelope optional. |
| *(experiment E7)* text channel | fenced ```` ```patch ```` block in assistant text | Zero escaping on any provider; harness parses it like Aider/Zed. Loses tool-call ids and parallelism; measure before adopting. |

#### 7.3.2 Core grammar (v1, M1)

```text
patch     := ["*** Begin Patch" NL] section+ ["*** End Patch" NL]
section   := "[" PATH "#" TAG "]" NL op+
op        := "PUT " N ".=" M ":" NL row+        replace lines N..M (inclusive)
           | "PUT <" N ":" NL row+              insert before line N   ("<1" = file head)
           | "PUT >" (N | "$") ":" NL row+      insert after line N    (">$" = file end)
           | "CUT " N ".=" M NL                 delete lines N..M
row       := "+" TEXT NL                        final content; "+" alone = blank line
TAG       := 4 hex digits (uppercase canonical, case-insensitive on input)
```

Extensions (M3): `PUT N*:` / `CUT N*` / `PUT >N*:` (syntactic block at opener line N), registers
(`CUT … @name`, `PUT <N @name`, `PUT N.=M @name`), `REM`, `MV DEST`, and `[PATH#NEW]` (create file; error if it
exists). Experimental (M5+, benchmark-gated): `IND N.=M` / `DED N.=M` (shift indentation one unit),
`SUB N.=M "old" "new" [=COUNT]` and `SUB * …` (literal substitution with an optional expected-count guard),
`DUP N.=M >K` (copy lines). See §16.

Design notes on the grammar:
- Every op is one line with a fixed keyword — easy to emit, easy to parse incrementally, easy to constrain.
- `.=` (not `-`) as range separator: unambiguous next to negative-looking text and diff habits; omp-compatible.
- Body rows have exactly one marker (`+`). Text after it is verbatim — no escaping rules at all (`+- x` is the
  literal line `- x`, `++x` is `+x`).
- No `-` rows and no context rows exist in the language, so diff-trained models that emit them get a precise
  error (`body rows are final content; drop "-"/context rows`) rather than a silent misapply.

#### 7.3.3 Semantics

1. **Coordinates.** All numbers in a section refer to the version named by its tag. Sections for the same path in
   one call are merged and share that version's numbering; ops never see each other's shifts.
2. **Gap model.** Positions are *gaps* between original lines. `PUT >N:` inserts into the gap after original line N;
   if N is inside a replaced range, the insertion lands after that range's replacement. Several inserts into one gap
   keep authored order. Ranges must not overlap (`Error[overlap]`); exactly repeated ranges coalesce to the last body
   with a warning.
3. **Tag resolution** (the D3 contract — "pair numbers with the tag of the output you took them from"):
   - tag = current version → apply.
   - tag = an older version *of this path issued in this session* → compose the line maps along the version chain;
     every anchor line (both range ends, every line inside replaced/cut ranges, the neighbour line of each gap) must
     map to an unchanged line; then run the safety checks of §8.4 (construct identity, authored-lines heuristic,
     parse regression). Pass → apply with `Warnings: remapped from #7C1E`. Fail → `Error[stale]` with the current
     tag and a ±3-line window of current lines around each anchor (these count as seen, so a resend works).
   - tag issued for a different path → `Error[other_file_tag]`; unknown → `Error[unknown_tag]` (+ current tag and
     anchored context).
   - missing/placeholder tag → `Error[missing_tag]` (+ current tag). Tags are required: they cost ~5 tokens and are
     what makes remapping sound.
4. **Seen lines.** Every touched line (and each gap's neighbour) must have been displayed in the tagged version (or
   in a version that maps to it unchanged). Otherwise `Error[unseen]` **reveals** those lines in the error, marks
   them seen, and an identical resend succeeds.
5. **End of file.** The file's final-newline state is preserved unless the edit appends after the last line of a
   file lacking one (then the file gains a trailing newline only if the body ends with an explicit `+`).
6. **Line endings / BOM / encoding** are preserved per file (display is LF/BOM-less UTF-8).
7. **No-ops.** A section that changes nothing: single-section call → `no_change` result (nothing written); within a
   multi-section call → whole call rejected; third identical no-op in a row → hard error (omp's guard).
8. **Boundary echo.** If a body's first row equals the line just above the range (or its last row equals the line
   just below) *and* that neighbour is not part of the range, the engine trims the echo, applies, and warns
   (`Warnings: dropped echoed line 119 above PUT 120.=134`). If trimming would empty the body, or the echo is not an
   exact match, the body is applied literally with a warning. (Benchmark-tracked; omp learned this the hard way,
   issues #15035/#18234.)
9. **Atomicity.** All sections are parsed, resolved and staged in memory before any write; any failure → nothing is
   written and *all* failures are reported together (one retry fixes all). Writes then happen in order with
   temp-file + rename per file.
10. **Generated / protected files** (lockfiles, `target/`, `node_modules/`, files with "@generated" headers,
    paths outside the workspace without approval) are refused with a reason.

#### 7.3.4 Lenient parsing (recover, apply, warn)

Each recovery is counted in the token ledger; a recovery that fires often is a prompt bug.

| Input slip | Recovery |
|---|---|
| ```` ``` ```` fences around the whole input | strip |
| envelope present/absent, trailing blank lines | accept |
| `N.=M:` without `PUT` | treat as `PUT N.=M:` |
| `PUT N.N:`, `PUT N-M:`, `PUT N..M:`, `PUT N:=M:`, `PUT N:` (one line) | normalise to `PUT N.=M:` (seen in our run) |
| `CUT N.=M:` (trailing colon) | ignore colon |
| `PUT …:` with no body rows | `CUT` semantics + warning |
| body rows without `+` where unambiguous (between an op and the next op/header, not matching an op pattern) | auto-prefix + warning |
| copied read rows (`120:foo` as a body row) | **reject** with explanation — ambiguous between "keep line 120" and literal text |
| copied elision rows (`…`) | drop + warning |
| header variants: `./path`, absolute path inside workspace, `*** Update File: path` inside brackets, lowercase tag | normalise |
| `-` rows / ` ` context rows | reject: "body rows are final content only" |

#### 7.3.5 Results

Success (one block per file, ≈ 50 tokens for a typical edit):

```text
[crates/edit/src/apply.rs#9F3E] ok
119:		let base = self.base_lines();
120:		let ops = normalize(ops)?;
121:		for op in ops.iter().rev() {
…
140:		}
diag +1: 121:22 error[E0308] expected `u32`, found `usize`
```

- New tag first. Preview rows use **current** numbering and are recorded as seen in the new version.
- Changed region ±1 line; added runs longer than 5 collapse to first 2 / `…` / last 2.
- `diag +K:` only diagnostics *introduced* by this edit (delta vs. pre-edit, same file), ≤ 5, single line each;
  `diag -K` when the edit fixed K. No diagnostics section when nothing changed or no LSP is configured.
- `Warnings:` only when a recovery/remap/echo-trim happened (one line each).
- Formatter-on-write: if a formatter rewrote the file, the preview shows the *formatted* lines and says `fmt`.

Errors (one line of class + fix, then evidence):

```text
Error[stale] crates/edit/src/apply.rs: lines 120-134 changed after #7C1E (external edit). Current [apply.rs#A001]:
118:		let base = self.base_lines();
…
136:		}
Resend against #A001.
```

The full message catalogue (exact, byte-stable strings — models learn them) is Appendix C.

#### 7.3.6 Fallback modes (per-model, §9.6)

- **`replace`** — `{path, old_string, new_string, replace_all?}` with a matching cascade: exact → trailing-whitespace
  normalised → indentation-flexible (uniform indent delta, re-applied to `new_string`) → `N:`-prefix stripped (a
  model copied read rows) → unicode punctuation normalised. Every fuzzy stage must yield a *unique* match or the
  call fails with all candidate line numbers. Reads stay `N:`-numbered.
- **`apply_patch`** — Codex V4A for models trained on it, freeform when the provider allows; matching cascade as in
  omp (exact → rstrip → trim → unicode punctuation; never substring similarity); also accepted when such a model
  calls `run` with `apply_patch <<'EOF'`.
- Format switching mid-session is not allowed (tool definitions must stay byte-stable for caching, L8); routing is
  decided at session start.

#### 7.3.7 Streaming behaviour (UI-side, zero model cost)

Coordinates give us something str_replace harnesses cannot have: **the UI knows exactly where an edit lands as soon
as the op line is streamed** — before a single body token arrives (Zed needs a streaming fuzzy matcher to
approximate this). The GPUI view highlights `PUT 120.=134:` immediately, streams body rows into a ghost overlay, and
flags problems (stale tag, unseen lines, out of range) live. Validation for execution is redone from scratch on the
complete input.

*(Experiment E8: doomed-call early abort — if the header/op line is invalid and unrecoverable, cancel the stream,
discard the partial assistant turn (never appended, so the cache prefix is intact) and re-request with a
mid-conversation system note carrying the error. Saves the rest of a doomed body.)*

### 7.4 `write`

- Input `{path, content}`; freeform variant `*** Write File: path` + raw lines.
- New files: always allowed (inside the workspace). Overwrite: only if the model has read *some* version of the
  file in this session (else `Error[unread]: read it first, or use edit`).
- Result: `[path#TAG] created · 84 lines` / `[path#TAG] overwritten · 84 lines (was 61)` + `diag +K` — never an echo.
- Tool description guidance: "use `edit` for changes; `write` only for new files or when most lines change".

### 7.5 `run` (shell) and output shaping

> Round 2 update: the input model is superseded by exec sessions (§18.1) and environment hygiene (§18.2); the output-
> shaping pipeline below stays as specified.

Input `{cmd, timeout?, bg?}`. Output pipeline (each step logged in the ledger with tokens saved):

1. Header: `exit 1 · 12.4s` (or `job 3 running` for `bg`).
2. Strip ANSI/OSC, normalise `\r` progress lines (keep final state), drop spinner frames.
3. Collapse runs of identical lines: `warning: unused variable [×37]`.
4. Known-tool compressors (pluggable, by argv[0] + output sniffing): cargo/rustc (keep `error[...]`/`warning:` blocks
   with spans, drop `Compiling`/`Checking` lines), tsc/eslint/biome (group by file), pytest/jest/vitest/go test/cargo
   test/nextest (failures + final summary only), npm/pnpm/yarn/bun (drop progress, audit, funding), git (porcelain-ish).
5. Head/tail: if > 200 lines → first 40 + last 120 + `…[1 873 lines elided; read out://17:41-1913]`. Full output
   is always kept as artifact `out://N` (readable with selectors and searchable with `search`).
6. File references in tool output (`src/a.rs:120:9`) are normalised to workspace-relative paths; when the compressor
   prints the offending source line, it prints it as an anchored row (`[src/a.rs#7C1E] 120:…`) and records it as seen
   → compiler output becomes edit-ready (M4).
7. Soft redirect: first `cat`/`head`/`sed -n`/`grep` on a workspace file in a session appends
   `[tip: read/search return editable anchors]` once. `apply_patch <<EOF` is routed to the edit engine.

Background jobs: `bg: true` → `job 3 started`; output via `read job://3` (tail by default) or `run {"cmd":"wait 3"}`.

### 7.6 `lsp`

Input `{op, at?, sym?, to?, path?}` with `op ∈ {def, refs, rename, symbols, hover, diag, actions, apply}`;
`at` is an anchor `path#TAG:line[:col]` (or `sym: "Applier::apply_ops"`). Output rows are anchored and recorded as
seen (edit-ready). `rename` is applied through the edit engine as one atomic workspace edit and returns
`renamed 14 refs in 5 files` + the new tags — **O(1) output tokens for any rename**. `diag` returns anchored
diagnostics. Servers are configured per language (rust-analyzer, typescript-language-server, pyright/basedpyright,
gopls, clangd, …) and started lazily.

### 7.7 `ast` (deferred tool, M5)

ast-grep-style structural search/rewrite: `{"pattern": "foo($A, $B)", "rewrite": "foo($B, $A)", "path": "src"}` →
first call returns a count + 3 sample hits (anchored); `apply: true` executes via the engine. Codemods cost
O(pattern) tokens instead of O(occurrences).

### 7.8 `task` (subagent, M7)

One capability-gated tool exposes `start`, `wait`, `status`, `steer`, and `cancel` (§21.3).
`start` returns a durable task ID. `wait` returns a bounded report or a question that needs input.
The host handles approvals and Git integration through GPUI and the headless interface.

### 7.9 The tool-definition diet

- **Budget:** core definitions ≤ 1.8k o200k tokens total, measured in CI; each tool description ≤ 400 tokens
  (LinePatch ≤ 450).
- **Style:** omp house style (§3.8): one-line purpose, grammar, 2–4 runnable examples (canonical shape last),
  agent-owned failure shapes, 3–6 `critical` lines; RFC keywords; no machinery.
- **No duplication** between JSON-schema `description` fields and the prompt (probe-based pruning, §3.8).
- **Stable bytes:** definitions are rendered once per session, sorted deterministically, never edited mid-session
  (prefix cache, L8). Per-model variants (full/compact) are chosen at session start.
- **Deferred tools** are listed by name + one line in the system prompt and loaded on demand (provider tool search or
  mid-conversation tool addition) so their schemas don't sit in every request.
- Draft texts for every core tool: Appendix B.

---

## 8. The edit engine — Rust architecture

### 8.1 Workspace layout

> Round 2 update: crate prefix stays `mc-`; the pinned third-party stack (versions, licences, reference code) is §17.5.

Crate prefix `mc-` (*minimal code*).

```text
Cargo.toml                (workspace)
crates/
  mc-core/     ids & shared types: PathKey, Tag, VersionId, LineNo, Anchor, ErrorKind, Warning
  mc-text/     line splitting, EOL/BOM handling, N:-row rendering, column caps, elision, footers
  mc-store/    SnapshotStore: version chains, seen sets, line maps, registers, no-op guard, budgets
  mc-diff/     line diff (histogram), LineMap, map composition, compact preview, unified diff for UI
  mc-syntax/   tree-sitter: language registry, block resolution, outlines/summaries, construct identity, parse check
  mc-patch/    LinePatch: incremental parser, AST, recoveries, Lark/EBNF export; replace & apply_patch parsers
  mc-edit/     engine: resolve → remap → validate → stage → apply; results & message catalogue
  mc-fs/       workspace FS: path policy, ignore rules, atomic writes, watchers, encodings, generated-file detection
  mc-search/   search over ripgrep crates (ignore, grep-searcher, grep-regex) + anchored formatter
  mc-exec/     processes, background jobs, output shaping pipeline, compressors, artifacts (out://, job://)
  mc-lsp/      LSP client manager, diagnostics delta, rename/refs/def through anchors
  mc-llm/      providers (Anthropic Messages, OpenAI Responses + Chat, OpenAI-compatible), SSE, partial JSON
  mc-tokens/   tokenizers (o200k/cl100k local; Claude via count_tokens calibration), pricing, ledger
  mc-agent/    loop, tool registry, scheduler, approvals, runaway guard, context manager, model registry
  mc-bench/    edit benchmark (single- and multi-turn), cost reports, CI gates
  mc-app/      GPUI desktop app
bench/         fixtures, task generators, results (moved from the scratchpad scripts)
```

Key third-party crates: `tree-sitter` + grammars, `imara-diff` (histogram diff), `xxhash-rust`, `ignore`,
`grep-searcher`/`grep-regex`, `notify`, `tempfile`, `reqwest` + `eventsource-stream` (or hand-rolled SSE),
`serde`/`serde_json`, `tiktoken-rs`, `lsp-types` + an async LSP client, `tokio`, `gpui` (+ a component library),
`proptest`, `cargo-fuzz`/`libfuzzer-sys`, `insta` (snapshot tests).

### 8.2 Core data structures

```rust
/// 16-bit content tag shown as 4 uppercase hex chars.
#[derive(Copy, Clone, Eq, PartialEq, Hash)]
pub struct Tag(pub u16);

pub struct Snapshot {
    pub path: PathKey,
    pub text: Arc<str>,            // LF-normalised, BOM-stripped
    pub line_starts: Arc<[u32]>,   // byte offsets
    pub tag: Tag,
    pub hash64: u64,               // identity; the 16-bit tag is only a display handle
    pub eol: Eol,                  // Lf | Crlf | Mixed
    pub bom: bool,
    pub final_newline: bool,
}

pub enum Origin { Read { turn: u32 }, OwnEdit { call: CallId }, External, Lsp { call: CallId } }

pub struct Version {
    pub id: VersionId,
    pub snap: Arc<Snapshot>,
    pub seen: SeenSet,                       // interval set of displayed line numbers
    pub forgotten: bool,                     // its displays were cleared/compacted out of context (§11.3)
    pub parent: Option<VersionId>,
    pub from_parent: Option<LineMap>,        // unchanged-line map parent → self
    pub origin: Origin,
}

/// Run-length map of unchanged lines: (old_start, new_start, len).
pub struct LineMap { runs: Vec<(u32, u32, u32)> }

pub struct PathHistory { versions: VecDeque<Version>, by_tag: HashMap<Tag, VersionId>, touched: u64 }

pub struct Store {
    paths: HashMap<PathKey, PathHistory>,
    registers: HashMap<String, Arc<[String]>>,   // named; anonymous is per call
    noop: HashMap<PathKey, (u64 /*payload hash*/, u8 /*count*/)>,
    budget: Budget,                               // 256 paths, 4 versions/path, 64 MiB (omp defaults)
}
```

Patch AST:

```rust
pub enum Loc { Range(u32, u32), Before(u32), After(u32), Eof, Block(u32), AfterBlock(u32) }
pub enum Op {
    Put { loc: Loc, body: Vec<String> },
    Cut { loc: Loc, reg: Option<Reg> },
    Paste { loc: Loc, reg: Reg },
    Rem, Mv { dest: String },
    Ind { a: u32, b: u32, delta: i8 },              // experimental
    Sub { scope: Scope, old: String, new: String, expect: Option<u32> }, // experimental
}
pub struct Section { pub path: String, pub tag: TagRef, pub ops: Vec<Spanned<Op>>, pub warnings: Vec<Warning> }
pub enum TagRef { Hex(Tag), New, Missing, Placeholder(String) }
```

### 8.3 Tags

- `tag = (xxh3_64(normalised_text) & 0xFFFF)`, normalised = per-line trailing spaces/tabs/CR stripped (omp uses
  xxh32 the same way; either is fine — byte-compatibility with omp tags is not required).
- Content-derived ⇒ re-reading unchanged content yields the same tag (stable across processes).
- Uniqueness within a path's history: if a new, different text collides with a retained version's 16-bit tag
  (p ≈ 1/65 536 per pair), derive with a salt (`xxh3_64_with_seed(text, k)`) until unique, and remember the salt in
  the version. Collisions across paths don't matter (tags are always paired with a path).

### 8.4 Resolution, remapping and safety checks

```text
resolve(section):
  v_tag  = history(path).by_tag[tag]            → else unknown/other_file/missing errors
  v_cur  = current version (re-stat + hash the file; external change ⇒ new External version)
  if v_tag == v_cur: anchors as authored
  else:
     map = compose(from_parent along the chain v_tag → … → v_cur)     // only unchanged lines map
     for each op:
        range a..b   : every line in a..b maps, and the images are contiguous (no insertion inside)
        gap after N  : N maps, and N+1 maps to N'+1 (nothing inserted into the gap) — else ambiguous
        block N*     : the opener maps and the resolved node in v_cur starts at the image
     construct_identity: enclosing-node chain (kind + trimmed opener text, innermost first) equal in v_tag and v_cur
     authored_lines:    if offset ≠ 0 and a body resembles the *current* lines at the authored numbers more than
                        the remap target (kept-share ≥ 0.5 and margin ≥ 0.3, omp constants) → reject
     parse_check:       remapped edits must not turn a parsing file into a non-parsing one
  seen check (on v_tag's seen set, or v_cur's for lines mapped unchanged) → unseen ⇒ reveal + reject
```

All checks are pure functions over `(Snapshot, Snapshot, LineMap, ops)` → property-testable. **Soundness invariant
(tested):** a remapped op never touches a line whose content differs between `v_tag` and `v_cur`.

### 8.5 Application

Single pass: walk original lines 1..=L, emitting kept lines, replacement bodies at range starts, skipping cut
ranges, emitting gap insertions (authored order) between lines. O(L + Σbody). Then:

1. Boundary-echo trim (§7.3.3 rule 8).
2. Build the new `Snapshot`, `LineMap(old → new)` (known exactly from the ops — no diff needed), seen set of the new
   version = old seen lines carried through the map ∪ preview rows ∪ lines the model wrote itself.
3. Staging for all sections; then write (atomic), re-stat, and record versions.
4. Formatter-on-write / LSP format: if the written bytes differ from what we staged, record an extra `Lsp` version
   (map via diff) and show the formatted region in the preview.

### 8.6 Streaming parser

- Incremental, line-oriented state machine: `feed(&mut self, chunk: &str) -> impl Iterator<Item = PatchEvent>`
  emitting `SectionStart{path,tag}`, `OpStart{op_header}`, `BodyRow{text}`, `OpEnd`, `Recovered{warning}`,
  `Error{..}`. The same parser serves UI previews (§7.3.7) and execution (fed the complete input once).
- **JSON transport:** a streaming decoder for the `input` string value that yields unescaped text incrementally and
  handles escapes split across chunks (`\` at a chunk end, `\uD83D` + `\uDE00` surrogate pairs, `\n`).
- **Property tests** (Zed's lesson): for random inputs and *random chunk boundaries*, the event stream after
  `finish()` is identical to the one-shot parse. Fuzz the parser with `cargo-fuzz`.

### 8.7 `replace` and `apply_patch` engines

- `replace` cascade (§7.3.6); indentation-flexible stage: find a unique window whose lines equal `old_string`'s
  lines modulo a uniform leading-whitespace delta; re-indent `new_string` by that delta.
- `apply_patch`: parse V4A (Add/Delete/Update/Move, `@@` context headers, `*** End of File`); match hunks in order,
  each at or after the previous; cascade exact → rstrip → trim → unicode-punctuation; never similarity matching.
  Reuse omp's fixture corpus (`crates/edit/tests/fixtures/apply_patch/scenarios`) as golden tests (MIT, attributed).

### 8.8 File-system layer (`mc-fs`)

- Path policy: resolve against the workspace root; canonicalise; refuse escapes (`..`, symlinks out of root) unless
  approved; refuse non-regular files (FIFO/socket/device — reading can block forever).
- Atomic writes: temp file in the same directory → write → `fsync` → rename over target; preserve permissions.
  **Windows:** `std::fs::rename` uses `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`; retry on sharing violations (editors,
  antivirus, indexers hold handles), fall back to in-place write with a backup on persistent failure.
- External change detection: `notify` watcher + `(mtime, size, hash64)` check before every edit and on read.
- Encodings: UTF-8 (+BOM) editable; UTF-16 detected and refused for edit (offer conversion); invalid UTF-8 → binary.
- Generated-file detection: markers (`@generated`, `DO NOT EDIT`), lockfiles, configured globs.

### 8.9 Performance targets

| Operation | Target (10k-line file unless noted) |
|---|---|
| read + render 300-line window | < 2 ms |
| outline summary (tree-sitter parse + render) | < 20 ms (cache trees per version) |
| LinePatch parse + resolve + apply + preview | < 5 ms |
| remap through a 3-version chain | < 10 ms |
| search across 100k files (warm cache) | ripgrep-class (< 300 ms typical) |
| streaming parse per chunk | < 50 µs |

### 8.10 Testing strategy

- Unit + snapshot tests (`insta`) for every op, recovery, error message (byte-stable strings).
- Golden fixtures: a `fixtures/linepatch/<case>/{input,patch,expected}` layout (omp style).
- Property tests: random files × random op sets → engine result equals a naive reference applier; remap soundness;
  `apply(ops)` then `preview` lines equal the new file's lines.
- Fuzzing: parser, JSON-string streaming decoder, apply_patch parser.
- Parity: run omp's hashline fixtures where semantics coincide (attributed), to catch divergence early.

### 8.11 Build vs. reuse: omp's `omp-edit`

`omp-edit` is MIT-licensed Rust (≈29k LOC incl. sloppy/patch/apply_patch modes) with workspace deps (`omp-ast`,
`omp-diff`, `omp-xfs`). Options:

| Option | Pros | Cons |
|---|---|---|
| A. Vendor `omp-edit` (+ deps) and wrap it | battle-tested recovery heuristics, byte-stable messages, fastest to "works" | large surface we don't need (sloppy, notebook, URL schemes), TS-port idioms, contracts differ from D3/ledger/GPUI events, tracking upstream |
| B. Clean-room core (~6–9k LOC) reusing omp's *ideas, fixtures and message strings* (attributed) | exactly our contracts; smaller; easier to evolve (IND/SUB experiments) | must re-earn edge cases |

**Recommendation:** B, with a 2-day M0 spike that tries A's API. Keep omp's fixtures and messages as a parity oracle;
copy specific heuristics (recovery thresholds, summary rules) with attribution where it saves time. Either way, keep
the MIT notice for anything copied.

---

## 9. The agent around the tools

### 9.1 Loop

```text
loop:
  req = build_request(frozen_prefix, transcript, cache_hints, effort)
  stream = provider.stream(req)                     // text, thinking, tool-call deltas, usage
  for tool-call deltas → UI previews (edit streaming), runaway watchdog (§9.4)
  on stop:
     if refusal / max_tokens with tool_use → handle (never run a truncated call)
     calls = dedupe + cap (§9.4)
     results = scheduler.run(calls)                 // parallel-safe in parallel, writes serialized per path
     transcript.append(assistant_msg, tool_results_in_ONE_user_message)
     ledger.record(usage, per-result tokens, recoveries, errors)
  until no tool calls (or user interrupt / budget)
```

### 9.2 Scheduling

- Read-only tools (`read`, `search`, `lsp` queries) run concurrently; `edit`/`write`/`run` serialize per path (and
  `run` serializes globally unless marked read-only by an allowlist).
- A read in the same assistant message as an earlier write-capable call waits for it (omp's
  `earlierEffectsSettled`), so the model sees the post-write file.
- All tool results go back in **one** user message (splitting them teaches Claude to stop parallelising).
- The system prompt asks for batching explicitly: independent reads/searches in one turn; one `edit` call per
  coherent change set across files.

### 9.3 Error budget per call

Errors are cheap only if they are rare and self-explaining: every error result is ≤ ~40 tokens of text + the evidence
needed to resend (current tag + lines). Repeated identical failing calls trigger escalation (§9.4c).

### 9.4 Runaway guard (new — motivated by 3/504 runaway episodes)

a. **Duplicate calls in one message** (same tool + argument hash): execute once; the duplicates get
   `duplicate of call #1; skipped` (≈ 6 tokens each) — or, if > 3 duplicates, one aggregated result.
b. **Per-message cap**: at most 24 tool calls per assistant message; the rest get one `skipped: too many calls`.
c. **Cross-turn repetition**: the same failing call (same args) 3× in a row → result carries a hard stop:
   `same call failed 3×; change approach (re-read, use a different op)`; 5× → pause the agent and ask the user.
d. **Streaming watchdog**: while tool-call arguments stream, detect degenerate repetition (the same op/section
   repeating > 8×, or n-gram repetition over a window) and cancel the stream early, then re-request with a
   mid-conversation system note. Saves the 10–20k tokens a runaway burns.
e. **Read loops**: third identical read → hint (omp); fifth → refuse with "already shown at turn K".

### 9.5 Permissions and approvals

Tiers: `read` (auto), `write-workspace` (auto or ask, per-project setting), `exec` (allowlist + ask), `network`
(ask), `outside-workspace` (ask). Plan mode = read-only tools only. Approvals render in GPUI with the exact diff
(edit) or command (run); a rejection becomes a compact tool result (`rejected by user: <reason>`).

### 9.6 Model registry (`models.toml`)

```toml
[models."claude-opus-5-5"]
provider = "anthropic"
context = 1_000_000
max_output = 128_000
price = { input = 4.0, output = 20.0, cache_write = 5.0, cache_read = 0.20 }   # $/MTok
tokenizer = "claude"            # count_tokens-calibrated
edit_format = "linepatch"       # linepatch | replace | apply_patch
prompt_variant = "full"         # full | compact
freeform_tools = false
eager_input_streaming = true
effort = "medium"
read_window = 300
summary_min_lines = 100

[models."gpt-6-luna"]
provider = "tnt-flo"            # OpenAI-compatible
tokenizer = "o200k"
edit_format = "linepatch"       # measured: 100 % / 100 % first-try (n=18)
quirks = ["usage_from_proxy"]
```

Initial routing for the seven `tnt-flo` models we measured: `linepatch` for all (§5.6), `replace` as configured
fallback, re-validated by the multi-turn benchmark in M2. Unknown models default to `linepatch` + `compact` prompt,
with automatic demotion to `replace` if first-try validity over the session drops below 85 % (logged, user-visible).
Demotion takes effect at the next session start or compaction boundary, when the prefix is rebuilt anyway — or
immediately via mid-conversation tool replacement where the provider supports it without a cache reset (§10.2) —
never by editing `tools[]` mid-session (§7.3.6, L8).

### 9.7 System prompt

Small, frozen per session, RFC-keyed. Contents: role/agency (1 line), conventions (RFC keyword aliases), tool
routing rules (`read`/`search` instead of shell for files; batch independent calls; one `edit` per change set;
never re-read a file just to get fresh line numbers — edit results carry them), communication style (terse
progress notes, no code echoes in prose), project instructions (AGENTS.md/CLAUDE.md found at start, size-capped).
Volatile info (time, git state changes, user preferences changed mid-session) goes into mid-conversation system
messages or tool results — never into the cached prefix.

### 9.8 Undo and checkpoints

Every edit's pre-image lives in the snapshot store; additionally a lightweight journal (or shadow git repo under
`.mc/`) records each applied call. Undo is a UI action with zero model involvement; the model is told about it with
a one-line system note on its next turn (and the snapshot store records the revert as an `External` version, so its
anchors are handled by remapping).

### 9.9 Delegation and model roles

| Role | Default | Why |
|---|---|---|
| main | user's choice (e.g. Opus 5.5 at `medium`/`high` effort) | quality |
| scout (`task` subagent for exploration) | Haiku 5.5 / a flash model | reading-heavy, cheap ($0.10/$0.50 per MTok) |
| apply model (experiment E5: `magic`-style describe → apply) | Haiku 5.5 | cheap transformation of big but mechanical edits |
| summariser (compaction, big tool outputs) | Haiku 5.5 | cheap |

Caches are model-scoped: switching the *main* model mid-session resets the cache — use subagents instead.

---

## 10. Provider layer: caching, streaming, transport

### 10.1 Abstraction (`mc-llm`)

```rust
pub trait Provider: Send + Sync {
    fn caps(&self, model: &ModelId) -> &Caps;                    // freeform_tools, eager_streaming, cache, threads, …
    fn stream(&self, req: Request) -> BoxStream<'static, Result<Event, LlmError>>;
    fn count_tokens(&self, req: &Request) -> Option<BoxFuture<'static, Result<u32, LlmError>>>;
}

pub enum Event {
    TextDelta(String), ThinkingDelta(String), ThinkingBlock(OpaqueBlock),
    ToolCallStart { id: String, name: String }, ToolArgsDelta { id: String, delta: String }, ToolCallEnd { id: String },
    Usage(Usage), Stop(StopReason),
}

pub struct Usage { pub input: u32, pub cache_write: u32, pub cache_read: u32, pub output: u32, pub reasoning: u32 }
```

There is no official Anthropic Rust SDK; both Anthropic and OpenAI are implemented over raw HTTP + SSE with
`reqwest`. Opaque provider blocks (thinking signatures, encrypted reasoning, compaction blocks) are stored verbatim
and replayed unchanged.

### 10.2 Anthropic (Messages API)

| Lever | How we use it |
|---|---|
| **Prompt caching** (prefix match, order `tools → system → messages`, ≤ 4 breakpoints, 5-min TTL refreshed on read, optional 1-h TTL) | Explicit breakpoint on the last system block (caches tools + system) **plus** top-level automatic caching for the growing tail. Tool definitions and system prompt are byte-stable per session (sorted keys, no timestamps). Watch `usage.cache_read_input_tokens`; zero across turns = a silent invalidator → alarm in the ledger. Long single turns with many tool calls: add an intermediate breakpoint (20-block lookback window). |
| Cache economics on 5.5-generation models | Cache reads are **0.05×** input on Opus 5.5 / Sonnet 5.5 (0.025× on Fable 5.2) → re-reading context is cheap; misses are the expensive event. Pre-warm with a `max_tokens: 0` request when a session opens (optional). |
| **Eager input streaming** (`eager_input_streaming: true` per client tool) | On for every tool in streaming requests so LinePatch bodies stream token-by-token into the GPUI preview. Consequence: the client must validate the parsed input; never run a tool when `stop_reason` is `max_tokens`/`refusal`. |
| **Strict tools** (`strict: true`, `additionalProperties: false`) | On for all our tools (schemas are tiny). |
| Tool choice | `auto` only — forced `any`/`tool` returns 400 on Opus 5.5 / Sonnet 5.5 / Fable 5.x. Steer from the prompt. |
| Thinking / effort | Adaptive thinking (can't be disabled on Opus 5.5); set `output_config.effort` explicitly (Opus 5.5 default is `medium`). Effort is a token lever: lower effort ⇒ fewer, more consolidated tool calls (E22). |
| **Append-only history** | Required: on current models thinking blocks are bound to the conversation; editing/deleting earlier messages breaks the cache and can 400 (enforced for every account on Fable 5.2). Our transcript is append-only by construction (L8). |
| **Mid-conversation system messages** (`{"role":"system"}` in `messages[]`) | Operator notes (undo happened, file changed externally, runaway stop, budget warnings) without touching the cached system prompt. Per-turn reminders use `clear_at: "next_user_message"` (beta) and are never deleted afterwards. |
| **Context editing** (`clear_tool_uses_20250919`, beta `context-management-2025-06-27`) | Server-side clearing of old tool results past a threshold — the sanctioned way to drop stale reads without rewriting history (§11). Harness invalidates the corresponding seen sets (§11.3). |
| **Compaction** (beta `compact-2026-01-12`) | For sessions approaching the window; append the full `response.content` (compaction blocks included). |
| **Message threads** (beta `message-threads-2026-08-12`) | Send only new messages (smaller requests, lower TTFT, same price). Not combinable with compaction / most context editing / token counting → a per-session mode chosen at start (E21). Keep our own transcript copy for replay. |
| **Tool search + `defer_loading`**, **mid-conversation tool additions** (beta `inline-tools-2026-09-15`) | Deferred tools (`task`, `ask`, `web`, `ast`, MCP) don't sit in every request; adding them later doesn't invalidate the cache. Never defer everything. |
| **Text-editor tool** (`text_editor_20250728`, schema-less, trained into Claude) | Candidate Claude-native implementation of the `replace` fallback (E19): zero schema tokens and trained behaviour (`view`/`str_replace`/`insert`/`create`) mapped onto our engine. |
| **`count_tokens`** (free endpoint) | Ground-truth token accounting for Claude; calibrate the local estimator per content type (code / prose / JSON). |
| Fast mode (Opus 5.5, 2× price, up to 2.5× output speed) | A latency knob for interactive sessions; never default. |
| Task budgets (beta) | Optional per-task token budget so the model paces itself. |

### 10.3 OpenAI (Responses API)

- **Custom (freeform) tools with a Lark grammar** for `edit` (LinePatch, Appendix A) and `apply_patch`: zero JSON
  escaping (−11…−34 % on code payloads, §5.2) and constrained decoding (invalid op lines become impossible).
- Automatic prompt caching for stable prefixes (≥ 1 024 tokens); set a stable `prompt_cache_key` per session;
  keep tools + instructions byte-stable.
- `previous_response_id` (stateful) or full replay with encrypted reasoning items
  (`include: ["reasoning.encrypted_content"]` when `store: false`) — reasoning must be passed back between tool calls.
- Parallel tool calls on; reasoning effort per role (E22).

### 10.4 OpenAI-compatible endpoints (e.g. `tnt-flo`)

- Chat Completions with JSON function tools only → LinePatch as `{input: string}`.
- `stream_options: {include_usage: true}` for usage in streams; `completion_tokens_details.reasoning_tokens` when
  present.
- **Usage may be computed by the proxy** (our 7 model ids reported identical token deltas) — never use it as
  per-model tokenizer truth; keep it for cost only if the proxy bills by it.
- Retry 408/429/5xx and Cloudflare 52x with backoff (we hit a 524 during the smoke test).
- Provider-specific reasoning fields (`reasoning_content` etc.) handled per provider rules (some must not be sent
  back).
- Argument decoder coerces common slips (nested array sent as a JSON string) — counted as a recovery.

### 10.5 Deferred tools across providers

| Provider | Mechanism |
|---|---|
| Anthropic | `defer_loading: true` + tool search tool, or `tool_addition` system blocks (beta) |
| OpenAI | add tools on later requests (prefix up to tools changes → cache miss; prefer declaring core tools only and routing rare capabilities through `task`) |
| compatible | declare core tools only; deferred capabilities via `task`/subagents |

### 10.6 Token accounting (`mc-tokens`)

- Local tokenizers: `tiktoken-rs` (o200k, cl100k) for OpenAI-family and as a generic estimator.
- Claude: `count_tokens` on sampled payloads → per-content-type multipliers (e.g. code ≈ 1.2–1.35× o200k) refreshed
  per model generation.
- Every request, tool call and tool result gets a ledger entry (§13.1).

---

### 10.7 Thinking and reasoning display

Track three distinct types of data. Provider adapters classify them before events reach the UI.

| Data | Handling |
|---|---|
| Reasoning activity | Emit a phase change when the provider explicitly signals reasoning. While awaiting the first event, show `Waiting for model`. Show `Thinking` with elapsed time once reasoning is signalled. Clear it when the response or tool activity begins, or when the attempt ends. |
| User-visible summary | Stream only content the provider explicitly exposes as a reasoning summary. Keep it separate from answer text and tool output. Allow users to expand it during or after a turn. |
| Private reasoning and replay data | Keep raw reasoning, signatures, encrypted payloads and other opaque blocks on the provider replay path. Keep them out of renderer events, JSONL exports, debug logs, clipboard actions and child reports. |

- Normalize public events as `reasoning.started`, `reasoning.summary.delta` and `reasoning.finished` with turn,
  attempt and block identifiers. Detect missing or terminated blocks on disconnect, retry or cancellation. Never
  infer thinking from silence or synthesize a summary from private fields. Compatible endpoints may send fields
  such as `reasoning_content`. Treat them as private unless the adapter has an explicit summary contract.
- Keep replay blocks in their original order and replay only as required by the originating provider and model.
  Store them in provider-scoped session state if durable resume requires them. Keep UI visibility settings separate
  from the replay decision. Follow §11 for compaction and resume.
- **GPUI and Ratatui:** show one compact activity row for the active turn. If a summary is available, offer a
  collapsed `Reasoning summary` section. Expansion preserves the user's scroll position. Show child reasoning
  status in its own task view, with optional summaries there. Keep parent chat focused on child outcomes.
- **Line-oriented CLI and JSONL:** write optional phase notifications to stderr. Keep answer text on stdout.
  JSONL can stream public phase events and opt-in summary deltas on stdout. Coalesce short deltas to limit redraws
  and event traffic. Carry no private reasoning in the public event schema.
- Show model-specific reasoning effort options only when supported. Apply effort changes on the next request.
  Display provider-reported reasoning tokens when available and leave the value unavailable otherwise. If reasoning
  tokens are already included in output, display them as a breakdown and charge them only once.
- Test with scripted streams that provide status only, public summaries, opaque-only replay, interleaved tool calls,
  cancellation and retry. Assert that private block contents never appear in client events or exports, and verify
  that provider round trips preserve required replay blocks exactly.

## 11. Context management over long sessions

> Round 2 update: cache-aware observation masking and model-callable `checkpoint`/`rewind` are in §21.4; project and
> session knowledge bases (§20.2) carry what compaction would otherwise lose.

### 11.1 Budget thresholds

| Threshold (of the model's window or a configured budget) | Action |
|---|---|
| 40 % | start *preferring* ranged reads (prompt nudge via system message), shrink default windows to 200 lines |
| 60 % | enable server-side context editing (Anthropic) to clear old tool results, keeping the last N tool uses and never clearing `edit` results of the last K turns |
| 80 % | compaction (provider-native where available; else harness compaction at a turn boundary — a deliberate one-time cache reset) |

### 11.2 Stale content is known exactly

Because every read/search/edit result is tied to a version, the harness knows which outputs are *superseded*
(their version is no longer current *and* the displayed lines changed). This drives: (a) what context editing should
prefer to clear, (b) the compaction summary (only current tags and ranges matter), (c) the "unchanged since your
read" dedup (E4).

### 11.3 Seen-lines must follow the context, not the store

When outputs leave the model's context (cleared by context editing, summarised by compaction, or truncated by a
provider), the corresponding seen sets are marked **forgotten**. An edit that targets forgotten lines gets
`Error[unseen]` with the lines revealed (a cheap re-show) — so "the model only edits what it can currently see"
stays true across compaction (L13). (omp ties seen lines to the store; this is our addition.)

### 11.4 Compaction summary format

```text
## Task
<goal, constraints, user preferences>
## Done
- <decisions/changes, with files and current tags: crates/edit/src/apply.rs#9F3E (lines 27-140 rewritten)>
## Open
- <next steps, failing tests with anchors>
## Files in play
crates/edit/src/apply.rs#9F3E  · relevant: 27-140, 300-340
```

The snapshot store survives compaction, so the tags in the summary remain valid; seen sets are forgotten (§11.3), so
the first edit after compaction may need one cheap reveal.

### 11.5 Handles instead of content

Large outputs live behind handles: `out://N` (command output), `job://N` (background jobs), `search` pages
(`skip=N`), read windows (`:301-600`). Every truncation footer prints the exact handle + selector to continue.

### 11.6 Subagents as context firewalls

Exploration-heavy work goes to `task` subagents (cheap model, own context); the main context receives only the
bounded report (§7.8).

---

## 12. GPUI application design

### 12.1 Layout

```text
┌──────────────────────────── title bar · model · effort · $ this session · cache-hit % ───────────────────────────┐
│ sessions │  transcript (virtualised)                     │  workspace view                                      │
│  list    │  user / assistant / tool cards                 │  ┌ file tabs ──────────────────────────────────────┐  │
│          │  • read  [apply.rs#7C1E] 120-183  · 812 tok    │  │ editor/diff view: streaming LinePatch overlay   │  │
│          │  • edit  apply.rs  +12 −4  · 49 tok   ✓        │  │ (target range highlighted at the op header,     │  │
│          │  • run   cargo test  exit 0 · 3.1s · 140 tok   │  │  body rows as ghost lines, accept/reject hunks)  │  │
│          │                                                │  └──────────────────────────────────────────────────┘  │
│          │  composer (prompt, @file mentions, attachments)│  token meter: per turn in/cached/out/think · $       │
└──────────┴────────────────────────────────────────────────┴──────────────────────────────────────────────────────┘
```

### 12.2 State architecture

- GPUI entities (`Entity<T>` created with `cx.new(...)`): `Session` (transcript, model, settings), `Workspace`
  (files, open buffers, snapshot-store view), `Ledger` (token/cost events), `Approvals`, `Jobs`.
- The agent loop runs on GPUI's async executors (`cx.spawn` / `background_executor`), communicating with the UI via
  channels of `AgentEvent`s (`TextDelta`, `ToolStarted`, `PatchEvent` from the streaming parser, `ToolResult`,
  `Usage`, `ApprovalRequested`). UI entities update and call `cx.notify()`; rendering is batched per frame.
- **UI state never enters the model's context** (what the user scrolled to, which hunks are expanded, etc.).
  Only explicit user actions (approve/reject/undo/edit-by-hand) produce compact system notes.

### 12.3 Streaming edit rendering

Driven by `PatchEvent`s (§8.6): `SectionStart` → open/focus the file at `TAG`'s version; `OpStart(PUT 120.=134)` →
highlight lines 120–134 immediately and scroll there in follow mode; `BodyRow` → append ghost lines; `OpEnd` → show
the hunk diff; errors (stale/unseen/out-of-range) are shown inline before the call even finishes. On execution the
real result replaces the preview.

### 12.4 Components and licensing

- GPUI (Apache-2.0) for the UI; a component library such as `gpui-component` for inputs, lists, tabs, popovers.
- **Do not copy Zed editor/agent code** into this project without checking licences: most of Zed's crates are
  GPL-licensed, GPUI itself is Apache-2.0. Build our own lightweight code view (syntax highlighting via tree-sitter
  highlights we already parse in `mc-syntax`) — we need a diff/review view, not a full editor.
- Pin GPUI to a known-good revision; isolate it in `mc-app` so the core crates stay UI-agnostic (and the agent can
  run headless for benchmarks and CI).

### 12.5 Token-cost UX

- Per tool card: tokens of the result (and of the call); colour when expensive (e.g. a 4k-token read) with a hint
  ("ranged read would cost ~600").
- Per turn: input uncached / cache write / cache read / output / thinking, and $.
- Session: $ so far, cache-hit %, recoveries and errors by kind, runaway-guard interventions.
- "Why was this expensive?" panel: top 10 context-resident blocks by lifetime cost (§2.2).

### 12.6 Review, approvals, undo

- Per-hunk accept/reject on edits (in auto-apply mode, reject = revert + system note to the model).
- Command approval with editable command line; allowlists per project.
- Undo/redo per tool call from the journal (§9.8); the model learns about it via a system note and remapping keeps
  its anchors valid where possible.

### 12.7 Headless first

The GPUI composer offers a keyboard-accessible palette when a prompt starts with `/` and a workspace file picker
when the user types `@`. Filter commands by name and description. Filter files by workspace-relative path and
show the parent directory for duplicate filenames. Arrow keys select, Enter or Tab inserts, and Escape dismisses
without submitting the prompt. Slash commands execute locally. File selections reference validated workspace paths
and can be removed from the draft. Let the agent use the normal read tool for file contents and version tags.
Reuse the terminal command metadata and workspace path policy. Report unsupported attachments and invalid mentions
in the composer before submission. Test keyboard and mouse selection, paths with spaces, and workspace boundaries.

`mc-agent` + `mc-llm` + tools run without GPUI (`mc` CLI) for: the benchmark harness, CI regression gates,
reproducing bugs from recorded sessions (JSONL replay), and scripting.

---

## 13. Evaluation, benchmarks, token ledger

### 13.1 The token ledger (`mc_tokens::Ledger`)

One append-only JSONL stream per session (and an in-memory index for the UI):

```json
{"t":"req","turn":12,"model":"claude-opus-5-5","in":812,"cw":1430,"cr":58211,"out":96,"think":311,"usd":0.0249,"latency_ms":3810}
{"t":"call","turn":12,"tool":"edit","fmt":"linepatch","arg_tok":49,"ops":2,"files":1,"recoveries":["range_spelling"],"ok":true}
{"t":"result","turn":12,"tool":"edit","tok":53,"kind":"ok","remapped":false,"diag_new":1}
{"t":"result","turn":11,"tool":"read","tok":812,"lines":180,"summary":false,"dedup":false,"seen_added":184}
{"t":"guard","turn":9,"kind":"duplicate_calls","dropped":41,"saved_tok_est":2050}
{"t":"task","id":"fix-overflow","done":true,"usd":0.41,"turns":14,"out":2304,"ctx_peak":61230}
```

Derived metrics (per session, per model, per tool, per format): $/completed task, output tok/edit, first-try
validity, recoveries by kind, error kinds, re-read-after-own-edit rate, remap rate, cache-hit ratio, context-lifetime
cost per tool (§2.2), guard interventions. The ledger is the source of truth for every decision in this plan.

### 13.2 Benchmark suites (`mc-bench`)

| Suite | What it measures | Shape |
|---|---|---|
| **B1 — edit precision** (extends §5.6) | first-try validity, final success, output tokens per edit, silent-wrong rate | 10+ files (Rust, TS/TSX, Python, Go, Markdown, JSON/YAML/TOML), mutation tasks (omp's list incl. duplicate-line flip, unicode lookalikes) + structural tasks (move block, delete duplicate, swap blocks, remove wrapper + dedent, case fallthrough), 3 runs, fresh session each |
| **B2 — multi-turn edit sessions** | the *anchor tax*: re-reads, remaps, turns, $ for 5–15 dependent edits ("add a parameter, update 6 call sites in 3 files, add a test") | scripted task sequences with verification; includes external edits between turns (simulated formatter/user) to exercise remapping |
| **B3 — end-to-end tasks** | $ per completed task, turns, wall time, pass rate | 30–50 real bug-fix/feature tasks with tests (own repos + public sets such as SWE-style subsets, polyglot exercises) |
| **B4 — find/read efficiency** | tokens to locate information (summaries, search, dedup) | questions with known answers over medium repos |
| **B5 — robustness** | parser/engine behaviour under adversarial input | CRLF, tabs vs spaces, huge/minified lines, duplicate lines, unicode, binary, random stream chunking |

Baselines in every report: (1) a **Claude-Code-like baseline** implemented inside our harness (`replace` +
`%6d→` reads + `cat -n ±4` results), (2) our current default, (3) the variant under test. Optional: omp itself on the
same tasks/models for calibration.

### 13.3 Statistics and gates

- ≥ 3 runs per cell; report bootstrap 95 % CIs; never conclude from per-model n < 30 alone (§5.6 caveat).
- **CI gate (nightly, free `tnt-flo` models + one paid model weekly):** no drop > 2 pts in B1 success and no
  increase > 5 % in median output tokens/edit or B2 $/task, at 95 % confidence; prompt/tool-definition token budget
  (§7.9) enforced on every PR.
- Every experiment in §16 is decided by B1+B2 (+B3 for anything user-visible).

### 13.4 Benchmark cost control

- Breadth on free/cheap models (`tnt-flo` flash models, Haiku 5.5); depth on paid frontier models only with an
  explicit budget and user approval.
- Cache-friendly benchmark design: shared prefixes (system + tools) across tasks; parallelism capped to respect
  provider rate limits (16 workers worked on `tnt-flo`).

---

## 14. Roadmap & milestones

Durations assume one focused developer with an agent; adjust freely. Each milestone ends with its acceptance check.

### M0 — Foundations (week 1)

- Cargo workspace (§8.1), CI (fmt, clippy, tests, token-budget check), `bench/` with the scripts and data from this
  plan's measurements ported to Rust or kept as Python tooling.
- `mc-llm`: OpenAI-compatible client (tnt-flo) + Anthropic Messages (raw HTTP, SSE); model registry TOML.
- `mc-tokens`: o200k/cl100k counting, ledger skeleton.
- Spike: evaluate vendoring `omp-edit` (§8.11) — decision recorded.
- **Accept:** headless `mc` can run a one-tool echo loop against two providers; ledger records usage.

### M1 — Core tools (weeks 2–3)

- `mc-text`, `mc-store` (versions, seen sets, tags), `mc-patch` (core grammar + streaming parser + recoveries),
  `mc-edit` (core ops, atomic staging, results, message catalogue), `mc-fs`, `mc-search`.
- Tools: `read` (windows, ranges, raw, directories), `search` (edit-ready), `edit` (LinePatch core + `replace`
  fallback), `write`.
- B1 in CI.
- **Accept:** B1 ≥ 97 % final / ≥ 94 % first-try on 5 models; median ≤ 55 output tokens/edit; zero silent-wrong
  edits in B5's targeted cases; property tests + fuzzers green.

### M2 — Stable anchors and guards (weeks 4–5)

- Version chains + remapping (D3) with all safety checks; seen-line enforcement with reveal; boundary-echo trimming;
  no-op guard; runaway guard (§9.4); `run` with output shaping v1 (ANSI, CR, dedupe, head/tail, artifacts).
- B2 suite.
- **Accept:** re-read-after-own-edit rate < 10 % on B2; B2 $/task ≥ 30 % below the Claude-Code-like baseline on the
  same model; remap soundness property test passes 10⁶ cases.

### M3 — Syntax-aware features (weeks 6–8)

- `mc-syntax`: outline summaries (D5), block ops `N*`, construct identity for remapping, parse-regression checks.
- Registers, `MV`, `REM`, `[PATH#NEW]`.
- `mc-lsp`: diagnostics delta in edit results, `lsp` tool (def/refs/rename/symbols/diag).
- **Accept:** B4 read tokens −35 % vs. no-summary; B1 structural tasks ≥ 95 %; renames via `lsp` cost ≤ 40 output tokens.

### M4 — GPUI MVP (weeks 8–10)

- `mc-app`: sessions, transcript, composer, streaming edit overlay, diff review/approvals, token meter, settings
  (model routing), undo.
- Compiler-output anchors in `run` (cargo/tsc/pytest).
- **Accept:** daily-driver usable on this repo; edit target highlighted within one frame of the op header arriving.

### M5 — Provider excellence (weeks 10–12)

- Anthropic: breakpoints + automatic caching, eager streaming + validation, strict tools, mid-conversation system
  messages, context editing, compaction, threads (mode), tool search/deferred tools, `count_tokens` calibration.
- OpenAI: Responses API, custom tools with Lark grammars (LinePatch, apply_patch), encrypted reasoning replay,
  `prompt_cache_key`.
- **Accept:** cache-hit ratio ≥ 90 % in agent loops; freeform LinePatch shows the expected −15–25 % payload tokens
  vs JSON on GPT models.

### M6 — Experiments wave 1 (weeks 12–14)

- E4 read dedup, E6 diff-only re-reads, E9 `IND`/`DED`, E10 `SUB`, E5 apply model, E8 doomed-call abort, E19
  text-editor fallback for Claude. Each ships behind a flag; promoted only by B1/B2/B3 results.

### M7 — Subagents and long sessions (weeks 14–16)

- Deliver the task supervisor, role and model routing, bounded reports and budgets first. Add sandboxed worktrees,
  local branch review and integration, then recovery and GPUI controls (§21.3).
- Compaction summary format and forgotten-seen-set handling.
- **Accept:** run two independent edit tasks in parallel, review and integrate them locally, and recover from an
  interrupted worker or conflicting integration with the parent checkout intact. Pass sandbox tests on each platform
  that advertises shell support.
- B3 end-to-end evaluation across 3 paid + 5 free models; routing table finalised.
- **Accept:** B3 $/completed task ≥ 40 % below the baseline harness at equal or better pass rate.

### M8 — Hardening and release (weeks 16–18)

- Windows/macOS/Linux file-system edge cases, large repos, crash recovery (journal replay), packaging, docs,
  telemetry opt-in for the ledger (local by default).


### 14.1 Round 2 additions per milestone

| Milestone | Adds (sections) |
|---|---|
| M0 | pin the Rust stack + `cargo-deny` (§17.5); storage layer skeleton: blobs, LZ4, event log (§23); startup-tax metric in the ledger (§17.3) |
| M1 | `ask` tool, batched `read` targets, AGENTS.md loading (§20.1, §18.5, §21.2); environment hygiene (§18.2) |
| M2 | `run` v2 exec sessions + background events (§18.1); interception layer incl. `gix` git fast path (§18.4); protected paths, rules, compound-command parsing (§19.1–19.2); hooks v1 (§19.5); checkpoints with shell side effects (§19.8); secrets redaction (§19.6) |
| M3 | project/session KB and scratchpads (§20.2–20.3); skills = commands (§20.4); MCP client + discovery index (§20.5); `plan` tool + plan mode (§21.1–21.2) |
| M4 | GPUI: steering verbs, sessions (resume/fork/rewind/search), notifications, worktree per session, review UI, storage panel, cost meter with cache-miss causes (§21) |
| M5 | ACP agent + headless JSONL (§22); MCP OAuth + elicitation; `web` tool (§20.6); sandbox tier 1 on all three OSes (§19.3); provider web tools where available |
| M6 | goal mode (§21.6); cache-aware masking + `checkpoint`/`rewind` (§21.4); approval classifier (§19.4); experiments E25–E38 |
| M7 | custom/parallel subagents + `/review` (§21.3, §21.7); orientation map / semantic search experiments (§20.8) |
| M8 | Windows sandbox tier 2 evaluation; `browser` tool (§18.7); DAP `debug` tool (§18.6); plugin install (§20.4) |

---

## 15. Risks & mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Models trained on `str_replace`/`apply_patch` underperform with LinePatch in long multi-turn sessions | lower success, more retries | per-model routing (D9), B2/B3 gating, automatic demotion on low first-try validity, keep fallbacks first-class |
| Remapping applies an edit to the wrong place (silent corruption) | trust destroyed | conservative rules (contiguity, gap adjacency, construct identity, authored-lines heuristic, parse check); soundness property tests; previews always returned (L13) |
| Seen-line enforcement causes friction | extra rejections | reveal-on-reject makes the resend identical; measure reject rate; summaries list exact ranges |
| Prompt cache misses from nondeterminism | 10–20× context cost | byte-stable tool/system rendering, sorted JSON, ledger alarm on zero cache reads, provider cache diagnostics |
| History edits break preserved thinking | 400 errors on new Claude models | append-only transcript by construction; pruning only via context editing/compaction |
| Proxy-reported usage misleads tokenizer studies | wrong conclusions | calibrate with `count_tokens` / local tokenizers; flag providers with `usage_from_proxy` |
| Runaway tool-call loops | 10–20k wasted tokens per incident | runaway guard (§9.4) incl. streaming watchdog |
| GPUI API churn / sparse docs | UI delays | pin revision, isolate in `mc-app`, headless-first core |
| Licensing (Zed GPL code, omp MIT attribution) | legal risk | don't copy Zed editor/agent code; keep MIT notices for anything taken from omp |
| Windows file locking (editors, AV) | failed writes | retries, fallback write strategy, clear error kind `write_failed` |
| tree-sitter grammar gaps | summaries/blocks unavailable | graceful fallback to windows/ranges; block ops error with guidance |
| Overfitting to our benchmark | real-world regressions | B3 on real repos, rotating fixtures, held-out test split |
| Prompt injection via file contents / tool output | unsafe actions | approvals for exec/network/outside-workspace; tool output never treated as instructions; no auto-run of commands found in files |
| Approval classifier misses risky actions (17 % on real over-eager actions, vendor) | damage in `auto` mode | deterministic layers + sandbox first (L19); classifier opt-in; circuit breakers |
| Windows sandbox immaturity (alpha tooling, TLS stacks failing inside jails, kill-on-close side effects) | broken builds or false sense of safety | tiered design; honest "jailed vs rules only" UI; test cargo/git/node inside the jail before enabling |
| MCP and ACP spec churn (MCP 2026-07-28 removed sessions/handshake; ACP draft capabilities) | integration breakage | pinned `rmcp` / `agent-client-protocol`; capability negotiation; conformance tests |
| GPUI snapshot churn (`gpui-pre` pins break APIs) | UI rework | exact pins, upgrade as a planned task, UI isolated in `mc-app` |
| Persistent prompt injection through KB entries | poisoned future sessions | KB writes shown as diffs; `source: web` entries need approval; KB content treated as data |
| Repo-provided hooks / skills are arbitrary code | code execution on clone | one trust prompt per project; hooks run outside the model sandbox but behind approval |
| Compressed-store corruption | lost history/checkpoints | BLAKE3 checksums on read, journaled writes, refcount GC with dry-run |

---

## 16. Experiment backlog

Each experiment: hypothesis, metric, decision rule. All gated by B1/B2 (and B3 when user-visible).

| ID | Experiment | Hypothesis | Decide by |
|---|---|---|---|
| E1 | `N<TAB>` separator instead of `N:` | −0.4…−0.8 tok/line on reads without hurting indentation accuracy | B1 whitespace-exact success on tab-indented files; read tokens |
| E2 | numbers only every k-th line | −1.6 tok/line, but counting errors | B1 first-try validity (expect a loss) |
| E3 | version-counter tags (`#v7`) vs 4-hex | −3 tok/edit; risk of guessed tags | fabricated-tag rate, stale-edit incidents |
| E4 | read dedup (`unchanged since your read`) | −10…30 % read tokens in long sessions | B2 $/task, re-read loops |
| E5 | apply model (`magic`-style, Haiku 5.5) for large mechanical edits | big rewrites become cheap for the main model | B3 $/task incl. apply-model cost, latency |
| E6 | diff-only re-reads after external changes | O(changed) instead of O(file) | B2 with simulated external edits |
| E7 | text-channel patches (fenced block in assistant text) on JSON-only providers | −15…25 % payload tokens (no escaping) | B1 success + tokens on OpenAI-compatible models |
| E8 | doomed-call early abort | saves the remainder of invalid calls | tokens saved vs. extra request overhead |
| E9 | `IND`/`DED N.=M` ops | wrap/unwrap/re-indent costs ~20 tok instead of ~350 | B1 structural "remove wrapper + dedent", "wrap in if" |
| E10 | `SUB` literal substitution op (+ expected count) | in-file renames O(1) | B1 rename tasks; wrong-substitution rate |
| E11 | `DUP` copy op | duplicating blocks without retyping | B1 duplicate/copy tasks |
| E12 | compact vs. full edit prompt per model | −120 tokens of definitions | B1 per model |
| E13 | summary threshold 60 / 100 / 200 lines | read tokens vs. extra ranged reads | B4 |
| E14 | range context 1/3 vs 0/0 vs 2/2 | fewer follow-up reads vs. tokens | B2 |
| E15 | preview context ±1 vs ±0 | next-edit accuracy vs. tokens | B2 |
| E16 | diagnostics delta inline vs. separate `lsp diag` | fewer turns | B2/B3 turns |
| E17 | search `ctx` default 0 vs 1 | fewer follow-up reads | B4 |
| E18 | symbol locators (`PUT apply_ops()*:`) | edit known symbols without reading line numbers | B1/B2 tokens and mis-targeting |
| E19 | Anthropic text-editor tool as the Claude fallback | trained-in behaviour, zero schema tokens | B1 on Claude models |
| E20 | 1-h cache TTL when the user idles | fewer cold misses | ledger cache-write share |
| E21 | Anthropic message threads vs. full replay | lower TTFT, smaller requests | latency, $ (same price) |
| E22 | effort per phase (explore `low`, edit `medium`, debug `high`) | fewer thinking tokens at equal success | B3 |
| E23 | auto-demotion threshold (85 % first-try) | protects weak models | B1/B2 per model |
| E24 | "never re-read to renumber" prompt line on/off | measures whether D3 needs prompting | B2 re-read rate |
| E25 | generic `call` dispatcher vs native tool search vs loading all tools | discovery saves definition tokens without hurting tool choice | B1/B3 with 5+ MCP servers |
| E26 | masking rule constants; masking only at cache-cold moments | masking pays only with many remaining turns | B2 $/task, cache-write share |
| E27 | model-callable `checkpoint`/`rewind` | exploration detours stop costing the rest of the session | B2/B3 tokens and success |
| E28 | code mode: scripts over MCP stubs via `run` | fewer round trips for multi-call workflows | B3 on integration-heavy tasks |
| E29 | session orientation map in the prefix | fewer exploration turns on large repos | B4 tokens to answer |
| E30 | semantic search via an MCP indexer vs grep-only | better recall on conceptual queries | B4 |
| E31 | project KB on/off over repeated sessions in one repo | fewer turns rediscovering quirks | turns and $ for session 2..n |
| E32 | two-stage approval classifier | fewer prompts at an acceptable miss rate | red-team set + prompt counts |
| E33 | exec yield window 5 / 15 / 30 s | round trips vs latency | B3 wall time and turns |
| E34 | `plan` tool on/off per model | todo lists help weaker models only | B3 per model |
| E35 | web fetch: prompt-guided extraction vs outline + handle | smaller fetch results without re-fetches | web-heavy tasks |
| E36 | batched `read` targets vs parallel calls | latency without extra tokens | B2 wall time |
| E37 | FastCDC chunk dedup vs per-file zstd deltas for checkpoints | disk vs CPU | storage benchmark |
| E38 | warm `pwsh` process pool on Windows | hide 200+ ms start-up per command | command latency |

---

## 17. Research round 2: what else a coding agent needs

**Method.** Six research subagents (Claude Sonnet 5.5) ran in parallel on 2026-11-27, each on one track:
**A** a feature census of 16 harnesses (Claude Code, Codex, Gemini CLI, OpenCode, Aider, Cline, Roo, Cursor, Copilot
CLI, Zed, Amp, Goose, Crush, Factory Droid, Auggie, oh-my-pi) checked against source code and docs; **B** context,
knowledge and integrations; **C** execution, verification and safety; **D** workflow, orchestration and UX; **E** token
efficiency in the wild, with measured numbers; **F** the Rust implementation landscape. Primary sources were preferred;
vendor claims are marked *(vendor)*, independent measurements *(indep.)*. The orchestrator reformulated the findings into
this plan's design language: decisions, laws, specs with token costs, milestones. Sources: Appendix F.

### 17.1 The census, condensed

Adoption counts are out of 16 harnesses (✓ and "✓, unverified" counted; unknown counted as absent), so they are lower
bounds.

| Capability | Adoption | Status in the field | minimal code | Spec |
|---|---|---|---|---|
| shell | 16/16 | table stakes | `run` v2: exec sessions | §18.1 |
| read with ranges | 14/16 (Codex reads via shell) | table stakes | `read` + batched targets | §7.1, §18.5 |
| grep / glob | 13/16 (Claude Code moved them into Bash except on Windows) | table stakes, drifting into the shell | dedicated `search` stays: edit-ready anchors are the point | §7.2 |
| edit / write | 16/16 | table stakes | LinePatch | §7.3 |
| instruction files | 16/16 | table stakes (AGENTS.md converging) | AGENTS.md first, compat readers | §20.1 |
| permission modes | 16/16 | table stakes | two axes: sandbox × approval | §19.1 |
| cost display | 16/16 | table stakes | the product's identity | §21.9 |
| MCP client | 15/16 | table stakes | `rmcp` + discovery index | §20.5 |
| headless / CI | 14/16 | table stakes | `mc -p --json` | §22.3 |
| compaction | 13/16 | table stakes | §11 + masking/rewind | §21.4 |
| image input | 13/16 | table stakes | composer paste, resized | §20.7 |
| skills / custom slash commands | 13/16 | table stakes (Agent Skills converging) | one concept | §20.4 |
| subagents | 12/16 | table stakes | `task` + custom definitions | §21.3 |
| ask-user tool | 11/16 | table stakes | `ask` (core) | §21.2 |
| web fetch | 11/16 | table stakes | `web` (deferred) | §20.6 |
| todo / plan list | 10/16 | table stakes, but newest models no longer need it | `plan` (per model) | §21.2 |
| plan mode | 9/16 | table stakes | execution-time filter | §21.1 |
| checkpoints / undo | 9/16 | table stakes | including shell side effects | §19.8 |
| hooks | 8/16 | near table stakes | Claude-Code-compatible | §19.5 |
| background processes | 8/16 | emerging → table stakes | exec sessions + events | §18.2 |
| web search | 8/16 | common | `web` (deferred) | §20.6 |
| code review | 7/16 | emerging | `/review` subagent | §21.7 |
| worktrees / parallel agents | 7/16 | emerging | worktree per session | §21.10 |
| LSP | 6/16 | differentiator | `lsp` | §7.6 |
| long-term memory | 6/16 | emerging | project / session KB | §20.2 |
| sandboxing | 6/16 | emerging | tiered per OS | §19.3 |
| browser automation | ≈6/16 | differentiator | `browser` (deferred) | §18.7 |
| goal / autopilot loops | Codex, Cursor, Copilot, Claude Code | newest | goal mode, runtime-checked | §21.6 |
| deferred tool search | Claude Code, Codex (+ Anthropic API) | emerging, high value | one discovery index | §20.5 |
| code mode (model writes code that calls tools) | OpenCode, Claude Code, Codex, Goose | emerging | experiment | E28 |
| batched tool inputs | Cline SDK, Gemini, OpenCode, Codex | emerging | `;`-lists in `read`/`search` | §18.5 |
| ACP | ≈50 agents in the registry; Zed, JetBrains clients | emerging standard | ACP agent side | §22.2 |
| model-callable context tools (rewind, new context) | Codex, oh-my-pi | rare | `checkpoint` / `rewind` | §21.4 |
| DAP debugger | oh-my-pi only | rare | later; printf helper first | §18.6 |
| notebook editing | Claude Code only | rare | later | — |

Things a newcomer would miss: **per-model tool routing is normal** (Gemini ships model-family tool sets, Cline has a
model-tool router, OpenCode's `patch` is GPT-only, Copilot swaps in `apply_patch` per model) — exactly D9;
**tool results are shaped for re-sending, not for display** (Cline's source comment: oversized output "costs
quadratically"); **an explicit "I'm done" tool is common in autonomous modes** (`attempt_completion`,
`submit_and_exit`, `task_complete`).

### 17.2 What the evidence says about cost

1. **The bill is "startup tax × turns".** On the same model and tasks, harness cost differs by < 10 % up to 3–4×,
   with pass rates inside rerun noise; per-step preamble: Claude Code 16 581 tokens, OpenCode 7 025, mini-SWE-agent
   829 *(indep., arXiv 2610.04433)*. A 12-configuration study found 3.5k–292k tokens per solved task, with startup tax
   × turns explaining it at R² = 0.99 *(secondary, single run)*.
2. **Cache reads are ≈ 87 % of a reconstructed Claude Code bill**; the ceiling for visible-token compression is ≈ 5 %
   *(indep., PointFive, arXiv 2607.12161)*.
3. **The compression paradox.** RTK (shell-output compressor): −2.7 % billed cost, success unchanged. A more aggressive
   variant cut tool-output tokens 38 % but *raised* cost 6.8 %; a proxy compressor raised it 48 %, because compression
   caused extra retrieval turns. Compressing SEARCH/REPLACE context cut patch applicability from 27/40 to 15/40
   *(indep., same study)*. → never compress what the model must reproduce; coordinate edits (D1) sidestep this.
4. **Masking beats summarisation.** Replacing old observations with placeholders: −52 % cost and +2.6 % solve rate vs
   the raw agent; LLM summarisation did not beat it; a hybrid saved a further 7 % *(indep., arXiv 2508.21433)*.
5. **Lazy tool loading:** −85 % tool-definition tokens with MCP accuracy up (Opus 4: 49 → 74 %) *(vendor)*; Cursor
   −46.9 % tokens in runs that used MCP *(vendor A/B)*.
6. **Programmatic tool calling:** −37 % tokens and up to 19 fewer inference passes for 20-call workflows *(vendor)*.
7. **Stacked harness techniques:** 0.77× cost at 0.97× accuracy, but 17–29 % of tasks got *more* expensive;
   batching cut steps 19 % yet added 19 % new input → 1.02× cost (a latency win, not a token win)
   *(academic, arXiv 2611.12122)*. Cursor's whole-harness tuning yielded −7 % *(vendor)*.
8. **Terse-style prompts barely help agents:** −8.5 % output tokens vs a claimed 65 % *(indep., JetBrains)*.
9. **Agents don't paginate:** production MCP logs showed zero second-chunk requests; models fabricate content after
   a silent truncation instead of re-reading → the first chunk must be the good chunk and carry an explicit handle.
10. **Approval fatigue is real:** users accept 93 % of permission prompts; sandboxing cut prompts 84 % *(vendor)*. A
    two-stage approval classifier cut false positives 8.5 % → 0.4 %, but missed 17 % of real over-eager actions
    *(vendor, self-reported)*.

### 17.3 New design laws

**L14 — The bill is startup tax × turns.** Keep the per-request preamble (system prompt + tool definitions +
always-loaded context) small and byte-stable; the ledger reports it per step.

**L15 — Compress only what the model will never need verbatim.** Every compression carries a recovery handle; a
compression that causes a re-fetch is a regression.

**L16 — Mask, don't summarise — and only when it pays.** Rewrite history rarely, in big batches, preferably when the
cache is cold anyway (rule in §21.4).

**L17 — Discoverable, not loaded.** Anything not needed on most turns (MCP tools, extra tools, skills, KB entries,
docs) sits behind one discovery index.

**L18 — Interception before invention.** Before adding a tool, improve or reroute the shell command the model already
writes (`git status` → compact porcelain, `apply_patch <<EOF` → the edit engine). Fewer tools = smaller preamble.

**L19 — Deterministic safety first, models last.** Sandbox, rules and protected paths come before any classifier; a
model-based check is never the only defence.

**L20 — The runtime ends loops, not the model.** Budgets, verify commands and no-progress guards are enforced by
the harness.

**L21 — Storage is a cost too.** Everything the harness remembers is compressed and deduplicated; the user's disk is
not free (§23).

### 17.4 The final tool inventory and its preamble budget

| Tier | Tools | Definition budget |
|---|---|---|
| **Core** (every request, byte-stable) | `read`, `search`, `edit`, `write`, `run`, `lsp`, `ask`, `task`, `plan` *(per model)* | ≤ 1.6k tokens total |
| **Deferred** (discovery index, §20.5) | `web`, `browser`, `notebook`, MCP tools, extra/plugin tools | 0 until used |
| **Commands** (user-invoked skills, zero model cost until used) | `/review`, `/init`, `/goal`, `/btw`, `/compact`, custom skills | 0 |
| **Virtual paths** (reuse `read`/`search`/`edit`/`write`) | `kb://project/…`, `kb://session/…`, `scratch://…`, `out://N`, `job://N`, `skill://name` | 0 |
| **Interceptions** (no tool at all, L18) | git read commands, `apply_patch` heredocs, test/build runners, `cat`/`grep` hints | 0 |

The preamble target (system prompt + core definitions + always-loaded instructions + KB index) is **≤ 2.5k tokens per
request** — vs 7–17k in mainstream harnesses (§17.2 #1). It is tracked as *startup tax* in the ledger and gated in CI.

### 17.5 The Rust stack (Track F, pinned in M0)

| Capability | Crate(s) | Version (2026-11) | Licence | Notes |
|---|---|---|---|---|
| UI | `gpui-pre` (Zed snapshot) + `gpui-component` | 0.3.14 / 0.11.0 | Apache-2.0 | crates.io `gpui` 0.2.2 is stale; pin exact versions; `gpui-component` already has virtual list, code input with tree-sitter highlighting, diff, dock, sidebar, chat bubbles |
| ACP | `agent-client-protocol` (+ `-rmcp`) | 5.6.1 | Apache-2.0 | used by Zed (5.5.1) and Goose |
| MCP | `rmcp` (client, child-process, streamable-HTTP, auth) | 3.12.0 | Apache-2.0 | used by Codex and Goose; `default-features = false` |
| PTY / processes | `portable-pty` + `process-wrap` (+ `win32job`) | 0.9.0 / 11.0.0 / 2.1.0 | MIT / Apache-2.0 OR MIT | ConPTY; Job Objects; read Codex `utils/pty/win/` |
| Terminal pane | `alacritty_terminal` (full pane) or `vt100` (render output only) | 0.26.0 / 0.18.1 | Apache-2.0 / MIT | Zed's terminal *view* is GPL — write our own renderer |
| Sandbox | `landlock`, `seccompiler`; Seatbelt via `sandbox-exec`; Windows from Codex's design | 0.4.8 | MIT OR Apache-2.0 | `birdcage` is GPL — avoid |
| Git | `gix` for reads/status/diff; `git` CLI for writes and worktree management | 0.91.0 | MIT OR Apache-2.0 | gix lacks reset/merge/rebase/stash/push |
| Search / files | `ignore`, `grep-searcher`, `grep-regex`, `globset`, `notify` (debounced, rescan on overflow), `nucleo` | current | Unlicense/MIT, CC0, MPL-2.0 | MPL is fine unmodified |
| Diff / hash | `similar` or `imara-diff`; `xxhash-rust`; `blake3` | current | Apache-2.0; BSL-1.0; CC0/Apache-2.0 | |
| Syntax | `tree-sitter` 0.27 + statically linked grammars | 0.27.2 | MIT | check each grammar's licence |
| LSP | thin JSON-RPC client over stdio (+ `lsp-types` fork or `async-lsp`) | — | MIT | `lsp-types` 0.97 is stale |
| LLM transport | hand-rolled `reqwest` + SSE (~100 lines) | — | — | no maintained Anthropic crate; Codex/Goose hand-roll too |
| Tokens | `tiktoken-rs` (OpenAI family); provider `usage` + `count_tokens` for Claude | 0.12.1 | MIT | |
| Storage | `rusqlite` (bundled, FTS5), `lz4_flex`, `zstd`, `fastcdc` | current | MIT / BSD | §23 |
| Secrets / config / logs | `keyring` (Windows Credential Manager), `toml`, `tracing` | 4.2.0 | MIT OR Apache-2.0 | |

Reference code to *read* (licence-compatible): Codex `codex-rs` (Apache-2.0: `rmcp-client`, `utils/pty`, `sandboxing`,
`linux-sandbox`, `windows-sandbox-rs`, `execpolicy`, `git-utils`, `utils/output-truncation`), oh-my-pi `crates/*` (MIT),
Goose (Apache-2.0), `agentclientprotocol/rust-sdk`, `gpui-component` stories. Zed (GPL except `gpui`): design ideas only.
Run `cargo-deny` from M0 (allow CC0, BSL-1.0, MPL-2.0, Unicode-3.0 explicitly).

---

## 18. Execution: shell sessions, environment, interception

### 18.1 `run` v2 — exec sessions (replaces the input model of §7.5; its output shaping stays)

One small schema covers starting, continuing and stopping a process (Codex's `exec_command` + `write_stdin`, merged):

```json
{"cmd": "cargo test -p mc-edit", "cwd": "crates/edit"}
{"cmd": "npm run dev", "wait": 5, "notify": "ready|error"}
{"job": 3, "stdin": "y\n", "wait": 10}
{"job": 3, "kill": true}
```

- A **fresh process per command** with an explicit `cwd` (default: workspace root) — no hidden shell state, no
  `cd x &&`. `tty: true` gives a PTY (ConPTY on Windows) for interactive programs; default is pipes.
- **Yield window** `wait` (seconds, default 15): a command that finishes inside it returns in one call (most do); one
  that doesn't returns its output so far plus `job N running`. Never block longer than **≈ 240 s**, safely under the
  5-minute prompt-cache TTL — otherwise the next request starts cold (§2.3).
- Output (unchanged §7.5 pipeline): `exit 1 · 12.4s` or `job 3 running · 15s`, then shaped output, with handles.
- **No polling:** when a background job exits, or prints a line matching `notify`, the harness shows a GPUI
  notification and appends a compact note to the next request:
  `[job 3 exited 1 after 94s · tail: error[E0599]: no method named … · out://17]` (~25 tokens instead of N polls).
- Limits: 16 live jobs per session; process trees killed on session end (Job Object `KILL_ON_JOB_CLOSE` /
  process groups); Ctrl-C first, then kill.

### 18.2 Environment hygiene (cheaper output before any compression)

Every child starts from an allowlist (`PATH`, `HOME`/`USERPROFILE`, `TEMP`/`TMP`, `LANG`, `SystemRoot`, `ComSpec`,
`PATHEXT`, plus project-declared variables) — secrets are never inherited — and gets `NO_COLOR=1`, `CI=1`,
`TERM=dumb` (pipes), `GIT_PAGER=cat`, `PAGER=cat`, `GIT_EDITOR=true`, `GIT_TERMINAL_PROMPT=0`,
`PYTHONUNBUFFERED=1`, `CARGO_TERM_COLOR=never`. Stdin is closed for pipe-mode commands so prompts fail fast instead of
hanging. No ANSI, pagers or progress bars ever reach the shaping pipeline.

### 18.3 Windows and PowerShell

- Shell order: `pwsh.exe` → `powershell.exe` 5.1 → Git Bash (opt-in); the model is told which in one line.
- Invocation: `pwsh -NoProfile -NonInteractive -EncodedCommand <base64 UTF-16LE>` (no quoting corruption), UTF-8
  output encoding prelude, exit code from `$LASTEXITCODE`.
- Paths shown to the model are workspace-relative with `/` separators: a `\` costs an extra escape token inside JSON
  (§5.2), and `\\?\` prefixes are stripped.
- Dangerous-command parsing uses the PowerShell AST (`Invoke-Expression`, `-EncodedCommand`, `iex (iwr …)`,
  `Remove-Item -Recurse -Force` on root paths).
- Experiment E38: a warm `pwsh` pool to hide 200+ ms start-up.

### 18.4 Interception before invention (L18)

| The model writes | The harness does | Why |
|---|---|---|
| `git status` / `git diff` / `git log -n` | answers via `gix`: `M src/a.rs (+12 −4)`, diffs as anchored hunks | far fewer tokens than raw porcelain; no process spawn on Windows |
| `apply_patch <<'EOF' …` | routes the patch to the edit engine | Codex-trained models do this anyway |
| `cargo test`, `pytest`, `npm test`, `tsc`, … | compressors (failures + summary; full log in `out://N`) | §7.5 |
| `cat`/`head`/`sed -n` on a workspace file | runs it, then once per session appends `[tip: read returns editable anchors]` | soft redirect, never blocking |
| a command it guessed wrong (`npm test` in a pnpm repo) | verify commands auto-detected per project (Cargo.toml, package.json scripts, pyproject) and listed in the system prompt | no failed guesses |

The shell version is never blocked; it is improved or rerouted.

### 18.5 Batched targets

`read` accepts `;`-separated targets: `{"path": "src/a.rs:10-40; src/b.rs:outline; Cargo.toml"}` returns one result
with one `[PATH#TAG]` section per target. `search` already accepts `;` paths and regex alternation. Batching is a
latency win, roughly cost-neutral (§17.2 #7) — still worth it because round trips are what users wait for.

### 18.6 Debugging

- **Printf helper (v1):** debug lines carry the marker `MCDBG` in a comment; the end-of-task diff review flags any that
  remain, and one LinePatch call removes them. Cheap and works in every language.
- **DAP (later):** a deferred `debug` tool with one macro action — *break at → locals + top N frames* — rather than
  28 raw actions (oh-my-pi's doc lists adapters and safe defaults worth copying). No evidence yet that debuggers beat
  printf debugging on tokens per task.

### 18.7 Browser verification (deferred `browser` tool)

- CDP from Rust (`chromiumoxide`) against the installed Chrome/Edge — no Node dependency.
- Default result: console errors + failed network requests (highest signal, smallest).
- Snapshot: interactive elements only, `[ref] role "name"`, depth-limited, **diffed against the previous snapshot**;
  full tree spilled to `out://N`. Target ≤ 1.5k tokens (a raw accessibility snapshot measured ≈ 10k, a viewport
  screenshot ≈ 1.9k *(secondary)*).
- Screenshots only on request, downscaled to ≤ 1024 px wide; never full-page on tall pages.
- Loaded via the discovery index only when a UI task is detected.

---

## 19. Safety without approval fatigue

### 19.1 Two axes

| Axis | Values | Default |
|---|---|---|
| **Sandbox scope** — what is physically possible | `read-only`, `workspace-write`, `full` | `workspace-write` |
| **Approval policy** — when to ask | `plan` (read-only tools), `ask`, `auto-edit` (edits auto; commands ask unless allowlisted), `auto` (deterministic allow + optional classifier), `full` (no prompts; only inside a sandbox) | `auto-edit` |

Rules use Claude-Code-compatible `Tool(specifier)` syntax — `run(git push *)`, `edit(.mc/**)`, `web(domain:docs.rs)` —
with allow / ask / deny lists. Deny wins in every mode; project settings can never enable `full`; "always allow"
answers are persisted as the narrowest rule that matches.

### 19.2 Deterministic layers (zero tokens, prevent catastrophic turns)

- **Protected paths** even inside the workspace: `.git/` (writes only through approved git commands), `.mc/` (agent
  settings, hooks, shared KB), CI configuration on request. The agent cannot edit its own permissions or hooks.
- **Read-only allowlist** auto-approved: `git status|diff|log|show`, `ls`/`dir`, `cargo check|build|clippy|test`,
  `npm|pnpm test`, `pytest`, … (per project, editable).
- **Compound commands** are parsed (tree-sitter-bash, PowerShell AST) and split; every part must pass; wrappers (`env`,
  `timeout`, `nohup`, `cmd /c`) are stripped first.
- **Always ask:** recursive deletes outside the workspace or on root-like paths (`/`, `~`, `C:\`), variables inside
  deletions (`rm -rf "$VAR"`), `git push --force`, `git reset --hard`, `git clean -fd`, `curl … | sh`, `iex`,
  model-written `-EncodedCommand`, registry `Run` keys, `schtasks`, `sc create`, `net user`, startup-folder writes.
- A **"recently blocked — approve to retry"** list in the UI turns a block into one click.

### 19.3 OS sandbox tiers

| OS | Tier 1 (default) | Tier 2 (optional) |
|---|---|---|
| macOS | Seatbelt profile via `sandbox-exec`: workspace + temp writable, `.git`/`.mc` read-only, network through our proxy | — |
| Linux | bubblewrap + seccomp (Codex design); Landlock as fallback | devcontainer / container |
| Windows | Job Object (kill-on-close, UI limits) + restricted token with write-restricted SIDs + ACEs on the workspace + env allowlist + egress through our proxy | Codex `windows-sandbox-rs` design (sandbox user, WFP filters; needs one elevated setup); Windows MXC isolation on builds ≥ 26100.9278 |

- Network: default deny + allowlist (crates.io, static.crates.io, index.crates.io, registry.npmjs.org, pypi.org,
  files.pythonhosted.org, github.com, …); first-seen domain → one prompt, then remembered; private, link-local and
  metadata addresses (`169.254.169.254`) always blocked.
- Known Windows caveats: Schannel-based TLS clients (`curl.exe`, `Invoke-WebRequest`, cargo's default TLS) fail inside
  Anthropic's alpha sandbox; kill-on-close can take detached dev servers down with the job. The UI states the
  guarantee level honestly: **jailed** vs **rules only**.
- Pay-off: fewer prompts (−84 % at Anthropic) = fewer stalled turns.

*Implemented (2026-12-03, crate `mc-sandbox`, [docs/sandbox.md](docs/sandbox.md)):* Tier 1 uses heel 0.10.7 (feature
`heel`) instead of the hand-built per-OS tiers above: AppContainer on Windows, Landlock + seccomp on Linux,
`sandbox-exec` on macOS, behind a `SandboxBackend` seam. `sandbox_mode` is `unsandboxed` (default) or `sandboxed`, per
user/project setting and per session (`SessionOverrides.sandbox_mode`). Egress goes through heel's proxy, and every new
destination is decided by the sandbox, not by the agent: blocked addresses (loopback, private, link-local, metadata,
also names that resolve to them) > user deny list > allow list (`DEFAULT_NETWORK_ALLOW` + user) > ask the user
(`ApprovalKind::Network`, answers allow/deny once/always). No answer within `network_ask_timeout_secs` (120) denies.
If the sandbox cannot start, `run` fails with the reason; it never falls back to unsandboxed. `SandboxStatus` reports
`jailed` only while the OS sandbox actually runs, otherwise `rules_only`. Observed deviations from this section:
Schannel TLS (cargo, curl) works through the proxy on Windows 11 build 26200; PowerShell and Git Bash do not start in
the AppContainer, so commands run through `cmd.exe`.
*Open:* the Windows proxy's loopback exemption probably needs administrator rights (not tested unelevated); that
exemption also lets sandboxed commands reach any `127.0.0.1` port directly; goal mode's verify command runs
unsandboxed; Linux and macOS compile but were never run; Tier 2 (crabpot: sandbox user + WFP, one admin install) is
not built.

### 19.4 Optional auto-approval classifier (`auto` mode)

Two stages: a fast yes/no that errs toward blocking, then reasoning only on flagged actions with a cached prompt. It
sees **only user messages and tool-call inputs** — never tool output or assistant prose, so hostile file content can't
argue with it. Cheap model (Haiku-class), fail closed, circuit breaker (3 consecutive or 20 total blocks → ask the
human), opt-in, costed in the ledger. With a 17 % miss rate on real over-eager actions it is a convenience layer, not a
defence (L19).

### 19.5 Hooks (Claude-Code-compatible)

- Events v1: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`; later `PreCompact`,
  `SubagentStop`, `Notification`, `FileChanged`.
- Contract copied exactly, so existing hook scripts run unchanged: JSON on stdin (`session_id`, `transcript_path`,
  `cwd`, `permission_mode`, `hook_event_name`, `tool_name`, `tool_input`, `tool_use_id`); exit 0 = ok (stdout JSON
  parsed), exit 2 = block (stderr is the reason), anything else = non-blocking error; JSON controls `decision: "block"`
  + `reason`, `hookSpecificOutput.permissionDecision` (`allow|deny|ask`) and `additionalContext`.
- Matchers (`run|edit`, regex) plus `if:` rule filters so hooks don't spawn on every call; 600 s timeout; fail-open by
  default, `onFailure: "block"` for security hooks.
- Repo-provided hooks are arbitrary code → one trust prompt per project.
- Token cost: zero unless a hook injects `additionalContext` (ledger category *hook context*).

### 19.6 Secrets

Environment allowlist (§18.2); redaction in the output-shaping stage with a small high-precision set (AWS keys,
`gh[pousr]_` tokens, JWTs, PEM private keys, `sk-` keys, high-entropy values after `KEY=`/`TOKEN=`); ask-before-read for
`.env*`, `~/.ssh`, cloud credentials; model API keys only in the OS keychain (`keyring`). Best effort — paired with egress
control.

### 19.7 Prompt-injection posture

Cut one leg of the trifecta (private data × untrusted content × outbound channel). After untrusted web or MCP content
enters the context, the policy tightens for the rest of the turn (no shell network, no unlisted domains, approvals for
writes outside the workspace). Fetched text is delimited and stripped of invisible/HTML-comment content (hygiene, not a
defence). Approval dialogs show the exact command or diff — never a model-written summary. KB writes derived from web
content need approval (persistent injection, §15).

### 19.8 Checkpoints that include shell side effects

- Edit-tool writes: the pre-image is already in the snapshot store (§8).
- Before every write-capable `run` command (anything not on the read-only allowlist): record the dirty and untracked,
  non-ignored files (via `gix` status) as content-addressed blobs — O(changed files), not O(repo). After the command,
  diff again: the turn's checkpoint now knows which files the *shell* changed (Claude Code's checkpoints miss these, as
  well as subagent edits).
- Rewind restores code, conversation, or both; the user's prompt returns to the composer.
- Not restorable, and the UI says so: files outside the workspace, databases, network effects, ignored directories
  (optional "include ignored" toggle).
- Storage: deduplicated chunks (§23).

---

## 20. Context and knowledge

### 20.1 Instruction files

- **Names:** `AGENTS.md` (primary; the converged standard, ≈ 60k projects) plus read-only compatibility for `CLAUDE.md`,
  `GEMINI.md`, `.github/copilot-instructions.md` and `.cursor/rules` (identical content deduplicated).
- **Load order:** user level (`~/.mc/AGENTS.md`) → repository root and the ancestors of the working directory, all in
  the cached prefix; **nested files load on first touch** of a path below them, appended as a note (never by editing
  the cached system prompt). `@import` up to 4 levels, with approval for paths outside the repo. Path-scoped rules
  (`paths:` glob frontmatter) load only when matching files are touched.
- **Budget:** always-loaded instructions are capped at 32 KiB (≈ 8k tokens) with a UI warning, and appear in the ledger
  as startup tax (L14); guidance is "under 200 lines". Instruction files are context, not enforcement — anything that
  must hold goes into permission rules or hooks.
- **`/init`:** one cheap-model call proposes a short AGENTS.md from detected build/test/lint commands.

### 20.2 Knowledge bases: project-wide and session-wide

Two durable notebooks that the harness keeps **outside** the context window and the model reaches by path — the
memory feature of other harnesses, split by lifetime:

| | Project KB `kb://project/<topic>.md` | Session KB `kb://session/<topic>.md` |
|---|---|---|
| Lifetime | all sessions of the project | one session; survives compaction, masking and rewind |
| Holds | non-derivable facts: build/test quirks, decisions and their reasons, gotchas, the user's preferences for this repo, external references | working memory: the task's file map, hypotheses, what was tried and failed, subagent findings, the plan (`kb://session/plan.md`) |
| Written by | the model (shown to the user as a diff), the user (KB panel), optional background consolidation by a cheap model | the model; subagent reports land here automatically |
| In context | **index only** — `topic — one-line summary`, ≤ 300 tokens, in the cached prefix at session start | its index is re-announced after compaction, masking or rewind |
| Stored | app data, private (default) — or `.mc/kb/` in the repo to share with the team through git | app data |
| Soft limits | 64 entries × 4 KB | 32 entries × 4 KB |

- **Zero new tools:** `read`, `search`, `edit` and `write` work on `kb://` paths, and LinePatch tags apply as usual.
  A user-level `kb://user/` holds cross-project preferences (optional).
- **Entry format:** Markdown with frontmatter (`summary`, `updated`, `source: user|agent|subagent|web`, `confidence`).
  Secrets are redacted on write, and entries sourced from web content need approval (persistent prompt injection,
  §19.7).
- **What not to store:** anything `search` can find in the code. Only facts that cost turns to rediscover.
- **Cache-safety:** a KB change mid-session is announced as an appended note; the next session's prefix carries the
  updated index.
- **Why it saves tokens:** after compaction or a rewind the model re-reads a 1–2k-token session note instead of
  re-exploring (often tens of thousands of tokens); across sessions, the project KB stops repeated rediscovery of build
  quirks (several turns each); subagent reports are stored once and referenced by a one-line handle instead of being
  copied through the parent's context.

### 20.3 Scratchpads

- `scratch://project/…` and `scratch://session/…`: the agent's own place for downloaded docs, intermediate data,
  generated test inputs and raw notes. `out://N` spills and `job://N` logs live in the session scratchpad.
- Never inside the repository (no git noise), never in the OS temp directory (cleared unpredictably), **always
  LZ4-compressed at rest** (§23).
- `read`/`search` stream-decompress transparently; when a `run` command references a `scratch://` path, the harness
  materialises the files in a per-session temp directory, rewrites the path, and stores changes back compressed.
- Retention: session scratch is archived with the session; project scratch is LRU-capped (default 256 MB compressed).

### 20.4 Skills and commands — one concept

- **Agent Skills format:** `SKILL.md` with `name` (≤ 64 chars) and `description` (≤ 1 024 chars), optional `scripts/`,
  `references/`, `assets/`; discovery from `.agents/skills/`, `.claude/skills/`, `~/.mc/skills/`, and nested
  directories on first touch.
- **A slash command is a skill** with `disable-model-invocation: true`: user-invoked only, zero model tokens until used.
- **Model-invocable skills** appear only as name + first sentence in the discovery index (§20.5), capped at ≈ 600
  tokens in total, never as full bodies; the body is fetched with `read skill://<name>` when needed.
- `` !`cmd` `` dynamic injection runs only under permission rules; skill scripts run through `run`.
- **Plugins (v1):** "install a git repo of skills + MCP configs + hooks". No marketplace yet.

### 20.5 MCP client and the discovery index

**MCP client** (`rmcp`, spec 2026-07-28):
- Transports: stdio and streamable HTTP only (SSE/WebSocket are legacy). OAuth 2.1 + PKCE with a
  `localhost:PORT/callback` listener, CIMD client registration preferred and DCR as fallback, issuer validation,
  tokens in the OS keychain keyed by issuer.
- Elicitation (form and URL modes) rendered natively in GPUI; resources become `@` mention targets; prompts become
  slash commands; sampling and roots are skipped (deprecated).
- Names `mcp__<server>__<tool>`; deterministic tool ordering (cache-stable); per-server allow/deny and per-tool
  `alwaysLoad`.
- Results: inline cap ≈ 8k tokens, beyond that head + `out://N` handle (L15 — and "agents don't paginate", so the
  first chunk must be the useful one). Startup is non-blocking; tool lists are cached with their TTL.

**Discovery index (D17, L17):** one BM25 + regex index over deferred built-in tools, MCP tools, skills, KB entries and
cached docs (`llms.txt`).
- **Anthropic:** deferred tools use the native tool search (`defer_loading: true`) — it appends definitions instead of
  rewriting the prefix, keeps strict schemas, and Anthropic measured −85 % definition tokens with accuracy gains.
- **OpenAI and OpenAI-compatible providers:** the tools array must stay byte-stable (adding a tool rewrites the cached
  prefix), so deferred tools go through `search` with `opts=tools` (returns names, one-liners or a full schema) plus one
  generic dispatcher `call {"tool": "mcp__jira__create_issue", "args": {…}}`. Schemas only enter the context when
  looked up; the harness validates `args` against the real schema and returns precise errors.
- The system prompt carries one line: `Deferred tools: web, browser, notebook, mcp__* — find with search opts=tools`.
- Default switch-over: tools beyond the core are deferred once there are ≥ 10 of them or their definitions exceed
  ≈ 10k tokens (Anthropic's guidance for tool search).

### 20.6 Web (`web`, deferred)

- **Search:** `{"q": "tokio select cancel safety"}` → ≤ 5 results × (title, URL, ≤ 200-char snippet) ≈ 250 tokens.
- **Fetch:** `{"url": "…", "prompt": "how is X configured?"}` → fetch, HTML → Markdown (scripts and navigation
  stripped), cached 15–60 min. Above ≈ 3k tokens: the page outline + the section(s) matching `prompt` + an `out://N`
  handle for the full text (selectors work on it).
- **Docs first:** try `<site>/llms.txt` and `.md` variants; map dependencies from manifests (`Cargo.toml` → docs.rs at
  the locked version); Context7 is an optional MCP server, not built in.
- **Provider-native** web tools (Anthropic's server-side search/fetch with dynamic filtering) are preferred when the
  model has them: no definition tokens for us and fewer round trips.
- **Safety:** fetch only URLs that came from the user, a tool result or a search result; refuse private IPs;
  same-origin redirects only; results are untrusted (§19.7).

### 20.7 @-mentions, attachments, images

- Mentions are **resolved client-side into the user message**, saving the `read` round trip: `@file` → outline if ≥ 100
  lines, else full, always with `[path#TAG]` anchors (edit-ready); `@file:10-40`; `@dir` → listing; `@symbol` → its
  syntactic block (tree-sitter/LSP); `@url` → bounded fetch; `@kb:topic`.
- Images are resized on paste (≤ 1 456 px long side) and the token estimate is shown before sending (≈ w·h/784
  tokens on Claude; 1092×1092 ≈ 1.5k).
- Deny rules are enforced at mention time — in other harnesses, mentions bypass tool hooks.

### 20.8 Codebase orientation

- **Default:** grep + outlines + LSP. No head-to-head evidence shows embeddings beat agentic search at an equal token
  budget; Cursor's own A/B gives +12.5 % answer accuracy for semantic + grep *(vendor)*.
- **Orientation map (E29):** for large repos without one in AGENTS.md, a session-start map of the top-ranked files with
  signatures (≤ 1.5k tokens, Aider-style ranking), placed in the cached prefix.
- **Semantic search (E30):** through MCP indexers first; build our own local index only if the benchmark says so.
- **Knowledge-graph artifacts** for contributors' agents (graphify output in the repo, referenced from AGENTS.md) — a
  cheap, static orientation layer; regenerated on demand.

---

## 21. Workflow and orchestration

### 21.1 Modes

Expose two workflow modes initially. Enforce them in the shared tool dispatcher so CLI, TUI, GPUI, ACP and
subagents use the same rules. Keep tool definitions stable across mode changes to preserve the cached prefix.

| Mode | Behavior |
|---|---|
| **Plan** | Read and search the workspace, ask questions and draft the proposed changes and verification steps. Deny workspace edits, shell execution and write-capable delegation at dispatch. Store the draft in `kb://session/plan.md`. The user can explicitly export it to a repository file. |
| **Build** | Carry out the task or accepted plan using read, search, edit, write and approved commands. Existing filesystem policy, command approvals and sandbox checks still apply (§19). |

Switch modes only on an explicit user action. Apply the switch at the next safe turn boundary, preserving history and
the draft plan. A request from the model to switch to Build is shown for user approval. Read-only children inherit the
parent's restrictions, and a child cannot gain capabilities by switching modes. ACP's `session/set_mode` maps to the
same host transition.

### 21.2 `ask` and `plan` (core tools)

```json
{"q": [{"text": "Keep the old API as a deprecated wrapper?", "options": ["yes", "no"]}]}
```

`ask` — at most 4 questions per call, options or free text, rendered as a GPUI modal; the result is the answer string.
The description says: never ask what the code can answer.

```json
{"add": ["parse ops", "apply", "preview"], "doing": 1}
{"done": [1], "doing": 2}
```

`plan` — **delta-based**; the result is one line (`plan: 1✓ 2▶ 3·`), the checklist is pinned in the transcript header,
and it maps to ACP plan updates. A full-list rewrite (TodoWrite style) resends every item on every update; the delta form
costs ≈ 8 tokens per update. It is **disabled for models that track work without it** — Claude Code already turns its
todo tools off for newer models.

#### 21.2.1 Session task list

Provide a persistent checklist for the current session, visible in the CLI, TUI and GPUI. Give each item a stable ID,
title, status (`pending`, `in_progress`, `done`, `blocked`), and optional evidence or blocker. Items can reference a
subagent task ID. The list tracks steps the user can inspect and edit. The supervisor retains ownership of execution
state, Git operations and approvals.

Use incremental add, update and reorder operations with a list revision to reject stale updates from another client.
Journal changes and emit compact events so reconnecting clients can restore the list. Keep the full list available
on demand and send the model only the requested items or changed rows. Plans can draft checklist items in Plan mode.
Mark a step done when its result is verified. A failed child leaves its item open with the reason.

Add a `/tasks` view in interactive mode and include task-list updates in JSONL. Test status transitions, stale
revisions, restart recovery, and linking a completed child without automatically approving Git integration.

### 21.3 Subagents

#### 21.3.1 Task contract and scheduling

- A host-owned supervisor runs each child through the standard `mc-agent` loop. It owns the queue, cancellation,
  event journal, budgets, workspace leases and Git operations. `mc-exec` enforces the process policy and `mc-store`
  keeps version tags local to each workspace. GPUI and headless clients consume the same supervisor events.
- `start` takes a brief, role, optional approved model, optional local base ref, and budget overrides within the
  session limits. Resolve the base to an immutable commit before queueing. A dependent task can explicitly name a
  completed task's commit. Send the brief, applicable workspace instructions and selected artifacts in a fresh context.
  A caller-supplied request ID makes a repeated submission resolve to the original task instead of launching a duplicate.
- Built-ins are `explore` (read-only), `review` (read-only against a fixed base and head), and
  `implement` (isolated worktree). Allow Markdown definitions under `.mc/agents/` and import supported fields from
  Claude and OpenCode definitions. Effective permissions are the intersection of role, session and workspace policy.
  Repository definitions cannot grant permissions or select a provider outside the user's allowlist.
- Default to four concurrent tasks per session and one generation of delegation. Apply per-provider concurrency
  caps and reserve each child's token, cost and wall-time budget from the session budget before dispatch.
  Schedule tasks with different write scopes in parallel. Dependent tasks wait for their pinned input commit.
  Record provider, model, usage and elapsed time for every attempt. Surface quota errors and request authorization
  before switching outside configured fallback choices.
- Persist task IDs separately from attempt IDs. States are queued, starting, running, waiting for input or approval,
  cancelling, succeeded, failed, cancelled and interrupted. Persist transitions before publishing them with a monotonic
  event cursor. `wait` yields on a terminal result, a blocking question or timeout. `status` gives a snapshot.
  `steer` appends a bounded message at a turn boundary. `cancel` is idempotent and terminates the worker process tree.
  Retry transient provider failures from the last safe boundary. Reconcile side effects before retrying interrupted
  tool calls. A restart marks orphaned workers interrupted and reconciles their leases and branches.
- Support a blocking launch for a short scout and a background launch for implementation through the same task ID.
  Background completion wakes the parent once. Deduplicate by terminal event ID and keep delivery pending across
  crashes. An input or approval request pauses the child and releases its execution slot. A reply resumes the same
  task, retaining its transcript and workspace. Route the reply by task and question ID.
- Distinguish steering, retry, and follow-up. Steering changes a running task's brief at a turn boundary. Retry starts
  a new attempt under the existing task, displaying any retained changes before resuming. A follow-up can reuse the
  completed task's workspace and transcript with explicitly refreshed budgets. A fresh review gets its own context
  and immutable inputs. Require the worker to acknowledge its brief before reporting success. If a provider returns
  a greeting or asks for the brief again before doing work, replay the original brief once on that provider and task,
  then report a startup failure if it recurs. Keep provider context limits separate from task budgets.

#### 21.3.2 Local Git branches and integration

1. A trusted Git service reserves `mc/task/<id>` and creates a private worktree from the pinned local commit.
   Default to the session's local branch tip. Dirty index, untracked and working-tree changes stay with the caller.
   To delegate unpublished edits, first create an explicitly selected local checkpoint or commit and pass its SHA.
   Read-only tasks use a fixed snapshot. Writing tasks require a Git repository.
2. The child edits and tests inside its worktree. The host validates paths and policy before staging or committing
   changes. Journal the task's base, branch, worktree, checkpoint commits, and final head. Keep partial work from
   failed or cancelled tasks available for inspection. Task Git operations are local.
3. Review uses immutable base and head SHAs, changed paths, diff, and test results. Approval binds the selected commits,
   target ref and expected target SHA. New child commits or target movement invalidate that approval. Integrate through
   an explicit host action, with model proposals shown for confirmation. Serialize integrations by target ref.
4. Apply selected commits to the current target in a separate integration worktree, run requested checks there,
   then verify the expected target SHA again. Update an unchecked-out target through a compare-and-swap ref update.
   For a checked-out target, require a clean index and worktree and use a verified fast-forward in that checkout.
   A dirty checkout or moved target leaves the candidate available for review. On conflict, retain the integration
   worktree for resolve-and-review or abort. Preserve the original target and task branch throughout.
5. Journal Git operations so recovery can identify the outcome by inspecting refs and worktrees. Refuse cleanup of
   active leases, unresolved integration worktrees and worktrees with uncommitted changes. Remove clean worktrees
   when requested or after retention expires. Preserve unintegrated branches until explicit disposal.

**Implementation sequence.** Start with a repository-scoped Git service and fixture repositories. Parse
`git worktree list --porcelain -z`, resolve local refs to commit IDs, and identify linked checkouts by their
canonical Git common directory. Use argument arrays for Git calls. Journal a unique operation ID and the intended
branch, path and base before allocating a worktree. On restart, reconcile the actual branch and worktree against the
recorded intent. Surface mismatches for inspection.

- Persist task, attempt, request ID, lease, Git operation, approval and event records. Reserve the request ID and
  budget in one transaction before allocating a branch. Persist each state change with its event in the same
  transaction. Reuse `Agent::run`, `Agent::resume` and `AgentHandle` for execution and controls. Attribute usage to
  the attempt and release unused reservations once on terminal transition.
- Use `gix` for inspection and the trusted host Git service for mutations. Sanitize ambient Git configuration,
  disable interactive prompts, and use a host-owned hook policy. Account for other executable Git configuration
  such as filters when checking out or staging repository content. Validate staged paths against workspace policy.
  Reserve task refs with a create-only ref transaction and refuse an occupied worktree path.
- Give each worker its own `WorkspaceFs`, `Store`, and build target directory. A brokered compiler cache can be
  shared when policy permits. The existing `RunApproval` allowlist and process-tree controls do not isolate the
  shell from the parent checkout or Git common directory. Child shell access requires the sandbox in §21.3.3.

Next add review candidates. Pin the target and ordered source commits, prepare the candidate in a separate
worktree, and show the resulting diff and checks before approval. Bind approval to the candidate SHA as well as its
inputs. Journal promotion intent before modifying the target. On restart, compare the target with both the expected
old tip and the approved candidate. If the target points elsewhere, stop and require a new review. For checked-out
targets, also verify index and working-tree state before reporting successful recovery.

Test with real local repositories and injected interruption points before and after worktree creation and ref
promotion. Include two concurrent promotions from the same target SHA, a target checked out in a sibling worktree,
staged and untracked changes, a conflict after one successful cherry-pick, and worktree paths containing spaces.
Verify the losing operation preserves its candidate and the parent checkout stays intact.
Also verify duplicate launches reserve one branch and budget, source or target movement invalidates approval,
and recovery after a successful ref update completes the journal without applying commits again. Verify an explicit
checkpoint passes only selected unpublished changes to the child and that stale child excerpts do not update the
parent's seen set.

#### 21.3.3 Sandbox and approvals

- All workers use workspace-relative file policy. A worktree is a Git boundary. Shell access also requires a verified
  OS sandbox from §19.3. If filesystem, process or egress guarantees for the requested command cannot be enforced,
  block shell execution and expose the reason. Read and edit tools can still use their own restricted interfaces.
- Expose the assigned checkout, task-local temp and output folders, and read-only toolchain inputs. Protect the
  parent checkout, shared Git metadata and session storage. Validate paths on access, including symlinks, Windows
  junctions and case aliases. The host performs Git mutations with controlled config and hooks. Give shell commands
  an allowlisted environment and a bounded lifetime, output size and resource budget.
- Deny shell egress by default. Route approved dependency access through the sandbox's supported egress control.
  Provider requests run through the host with secrets outside the worker environment. Broker requests for expanded
  access through the parent session, scoped to the task and operation. Files, tool output and child reports are
  untrusted data and carry no authority to grant permissions.

#### 21.3.4 Results, GPUI and evaluation

- Return a report of up to 300 tokens with outcome, findings, immutable refs, test status and optional artifact handles.
  Keep detailed transcripts, logs and diffs fetch-on-demand. Child anchors carry their snapshot identity. Mark
  excerpts seen by the parent only after delivery and validation against the parent's file content. Include child
  usage in comparisons of tokens and elapsed time per completed task (§13).
- Keep the latest frontend's sidebar and chat flow. Since the status panel above the input was removed, surface task
  progress as compact chat activity and put persistent task history in a sidebar view. Selecting a task opens its
  transcript, budget, model, sandbox status, branch, checks and diff. Expose cancel, retry, approve, integrate, resolve
  and discard when applicable. Existing frontend activity indicators can render the same task events.
- Headless clients get the same task states and review actions via structured events and explicit commands (§22).
  Test resume after crashes, duplicate requests, provider exhaustion, budget limits, cancellation of descendants,
  dirty checkout refusal, concurrent integration, conflicts, and enforced sandbox boundaries. Measure queue time,
  compile time, cache reuse and total cost across equivalent single-agent and delegated tasks. Use those results
  to tune concurrency and delegation thresholds.

#### 21.3.5 Workflow acceptance tests

Use T3 Code as the reference for durable child conversations and local worktree handoffs, and oh-my-pi as the
reference for compact task calls, bounded results and parallel exploration. Validate the observable workflows below
through both GPUI and headless acceptance tests before calling M7 complete.

| Workflow | Passing behavior |
|---|---|
| Parallel scout batch | Start multiple read-only tasks in one request with per-item IDs and partial results. Aggregate reports in request order on demand. A slow or failed scout leaves useful siblings available. |
| Background handoff | Keep working in the parent while an implementation child runs. Open the child from an activity item, inspect its transcript and return to the same parent location. Each completion appears once after reconnect. |
| Question and steering | Two children can ask questions concurrently. Answers and approval decisions reach the intended child. A queued steering message survives reload and appears in the child transcript when applied. |
| Provider startup and retry | Replay a missed brief once on the same provider. Preserve model choice, branch and partial work across transient failures. Show the original failure and the next attempt without double-counting usage. |
| Review and re-review | Review two immutable SHAs in a fresh task, attach findings to file and line, then launch a fresh review against the revised head. Display which findings refer to an older revision. |
| Local integration | Inspect two implementation branches, select and order commits, and review the resulting candidate. A conflict can be resolved or abandoned without losing either branch or changing the target. Retrying a completed integration does not apply commits twice. |
| Restart and cleanup | Reopen the app during a wait, an approval, or an integration. Recover the visible state from the journal. Cancel the task group with one action and inspect any remaining branches or dirty worktrees before cleanup. |
| Build contention | Run two children without serializing them on one writable Cargo target directory. Measure separate target directories with a shared compiler cache when available. Report queue, build, and provider time separately. |

#### 21.3.6 Agent-to-agent requests

Give sibling tasks a session-scoped inbox managed by the supervisor. A task can request an API change, ask a
question or offer help while another task is running. Keep child identity, permissions and budget attached to
each request. The recipient can accept, propose an alternative, decline or resolve the request with evidence.
The parent can inspect the exchange and resolve ownership disputes.

- Expose a bounded send/reply operation through the task interface. For separate worker processes, use framed
  messages over a host-owned pipe or inherited stdio. In-process workers use the same protocol over channels.
  Derive the sender from its authenticated worker connection. Validate the recipient and session, cap payloads
  and queue depth, and journal message IDs, correlation IDs and delivery acknowledgements for restart recovery.
- Deliver requests at safe turn boundaries. Support a dependency wait that releases the execution slot.
  Detect cycles before blocking and notify the parent if the owner is unavailable or the request exceeds its
  deadline. Deliver the relevant request and replies to the model instead of replaying the whole inbox.
- For an API dependency, include the affected path or symbol, proposed signature, required behavior and acceptance
  check. The owning task retains control of its files. It replies with the immutable commit and verification
  result. The consumer can request that pinned commit through the host Git service, which checks ownership,
  policy and worktree state before applying it. Messages carry no approval or permission to access another checkout.
- Acceptance test: two isolated workers agree on a missing API, the owner commits it, and the consumer builds
  against the pinned revision in the same wave. Also test duplicate delivery, invalid recipients, cancellation,
  restart while waiting, and a dependency cycle.

### 21.4 Pruning: cache-aware masking and model-callable rewind

**(a) When masking pays.** Replacing M tokens of old tool output with placeholders, at context size C, with R requests
still to come:

```text
saving = M · r · R            (cache reads avoided)
cost   = (C − M) · w          (worst case: the cache after the edit point is written again)
mask iff  M · r · R  >  (C − M) · w        with r = 0.05, w = 1.25:   M · R > 25 · (C − M)
```

Example: C = 120k, M = 60k → worthwhile only if more than 25 requests remain. Hence: mask rarely, in large batches,
oldest first, and preferably at **cache-cold moments** — after the user was idle longer than the TTL the cache has to be
rewritten anyway, so masking is then free. Placeholder:
`[elided: read crates/edit/src/apply.rs:1-300 #7C1E · 4.1k tok · read again if needed]`. Masked reads mark their seen
lines as forgotten (§11.3). On Anthropic, masking is done with server-side context editing (`clear_tool_uses`), which is
compatible with preserved thinking; on other providers the harness rewrites the history itself at those boundaries.

**(b) `checkpoint` / `rewind` (model-callable, M6).** Before an exploration detour the model calls
`checkpoint "why does the flaky test fail?"`; afterwards `rewind` with a ≤ 300-token report. The harness drops the
messages after the checkpoint — the prefix before it stays byte-identical, so its cache survives — appends the report,
and keeps the full detour in the session KB. Saving ≈ detour tokens × r × remaining requests for the cost of writing the
report: a 30k-token detour with 40 requests left saves ≈ 60k token-equivalents for ≈ 1.3k. Cutting the tail is the same
operation as a user rewind, so thinking blocks before the checkpoint stay valid (to be verified per provider).

### 21.5 Steering

| Verb | Key | Behaviour |
|---|---|---|
| Interrupt | Esc | stop the stream; background jobs keep running unless killed; interrupted calls get synthetic results so the history stays valid |
| Steer | Enter (while running) | delivered after the current tool results — no wasted turn |
| Queue | Tab | delivered after the turn ends |
| Side question | `/btw` | one-shot request on the cached prefix with no tools; the answer shows in a side panel and never enters the main transcript |

Notifications: OS toasts for *needs approval*, *done* and *error*, plus a taskbar badge.

### 21.6 Goal mode

A goal is `{objective, verify, max_usd, max_tokens, max_turns}`, for example
`verify: "cargo test -p mc-edit"`, stored on the session. After each turn **the runtime** runs `verify` (no model call):
pass → `achieved` (the model writes a short final summary); fail → the next turn starts with
`[verify failed: 3 tests · out://41]`. It stops on any budget, on three identical consecutive verify failures (no
progress), or when a continuation turn makes no tool call (spin guard). States: active, paused, achieved, unmet,
budget-limited. Codex's goal budgets are advisory; ours are hard (L20).

### 21.7 Review

`/review [uncommitted | base <branch> | commit <sha>]` starts the read-only `review` subagent with a fresh context,
optionally on a different model family. Input: the diff as anchored hunks plus outlines of the touched files. Output:
≤ 10 findings `{severity, path#TAG:line, problem, fix}`, shown as inline comments in the diff view; one click sends
selected findings back to the main agent. It remembers the last reviewed commit, so the next review is incremental. Cost
scales with diff size; a lower effort level reports fewer, higher-confidence findings.

### 21.8 Sessions

- Storage: an append-only event log per session (SQLite, LZ4-compressed event payloads); the transcript is a projection
  of the events.
- **Resume** (warns that the first request rewrites a cold cache), **fork** at any turn (pointer to parent + turn,
  copy-on-write), **rewind** (code, conversation or both; prompt restored to the composer), rename, titles by a cheap
  model on the first turn, FTS5 search across sessions (also by branch or PR URL), export to Markdown/JSON.
- Archived sessions move to zstd (§23).

### 21.9 Models, money and visibility

- **Roles:** main, explore, review, title, compact, classifier, apply (experiment) — one model id each. Switching the
  main model mid-session shows the cache-rewrite cost first (context tokens × write price).
- **Fallback:** an ordered list on provider error or refusal (Anthropic's server-side fallbacks where available).
- **Meter:** context %, session $, cache-hit %, cold/warm with TTL countdown, startup tax per request, per-tool and
  per-subagent breakdown, and the **cause of every cache miss** (tool definitions changed, history edited, TTL expired,
  model switched).
- **Budgets:** hard per-session and per-goal caps ($, tokens, turns) enforced by the runtime; warning at 80 %.

### 21.10 Git workflow

- Read-only git is auto-approved and answered through `gix` (§18.4); writes are gated.
- Rules: never force-push, never push the default branch without asking, never `--no-verify`, never `git add -A`
  (stage named files), never amend pushed commits; commit messages from the diff summary at task end; `Co-Authored-By`
  trailer configurable.
- **Worktree per session** in the desktop app: each parallel session gets `git worktree add` on its own branch; archived
  sessions without changes are cleaned up; merging goes through the review UI.
- PRs through `gh` via `run` (with compressors), not a dedicated tool (L18).

---

## 22. Integration surfaces

### 22.1 One core, three front-ends

```text
                 mc-core  (agent loop · tools · snapshot store · ledger)
                    │  event bus: thread / turn / item events
     ┌──────────────┼──────────────────────────┐
  mc-app (GPUI)   mc -p "task" --json        mc acp  (JSON-RPC 2.0 over stdio)
  desktop          headless / CI / replay     → Zed, JetBrains, Neovim, Emacs, …
```

#### 22.1.1 First GPUI backend handoff

Use `mc-runtime` as the in-process boundary for the first live desktop integration. The desktop owns window,
composer and chat view state. A runtime session owns the agent, workspace tools, provider and conversation.
Select the workspace root and model explicitly when opening a live chat. Keep one session per chat to prevent
tool events or file references crossing project boundaries.

Drive turns on a Tokio runtime and relay events to GPUI through its entity update mechanism. Keep provider,
filesystem and process work off the UI thread. Begin with one prompt in flight per chat. The send action submits
a turn, text deltas update the current assistant row, tool events update rows by call ID, and the terminal result
releases the composer. The stop action cancels the current turn. Closing a chat detaches its event consumer and
shuts down its runtime session. A late event from a closed session must not update a newly opened chat.

Keep the initial desktop integration read-only with Plan mode until approval handling is connected. Preserve the
runtime's execution policy across clients. Public reasoning summaries may be projected as an optional activity row.
Private reasoning and provider replay material stay behind the runtime boundary.

The first acceptance fixture opens a temporary workspace with a scripted provider, sends a prompt, reads a file,
streams the response, and uses that result in a follow-up. A second fixture stops an active turn and verifies a
terminal outcome. Keep persistence, editor integrations and delegated task views as subsequent milestones.

**GPUI wiring.** Connect the existing `App::send` and `App::stop_run` handlers. Capture the chat ID,
project folder and draft before submitting. On submission failure, keep the draft and surface the error.
On acceptance, append the user row, set `active_run` and clear the submitted draft. Route each event
to the originating chat and run, even if the user has switched tabs. A live Stop requests cancellation.
Keep the existing mock stop behavior for mock chats. For live chats, only the runtime's terminal event
clears the active run and adds its finish row.

| Runtime event | First live projection |
|---|---|
| `TextDelta` | Append to the current assistant response for that run. |
| `Thinking` | Show thinking activity until text, tool activity or a terminal result arrives. |
| `ToolStarted`, `ToolArgsDelta`, `ToolRunning` | Create or update a tool row by call ID. Treat argument previews as provisional. |
| `ToolProgress`, `ToolResult` | Update the existing tool row and show the result's success or failure. |
| `Finished` | Finalize the run once, clear `active_run`, and preserve any unsent draft or undelivered input. |

Keep the first integration to text prompts and workspace reads. The current mock approval and diff views need
dedicated backend events before use in live chats. Preserve attachment paths in the draft and report unsupported
attachments before submitting.

**Runtime API.** Add `mc-runtime = { path = "../mc-runtime" }` to the desktop crate. Pass an absolute models
file path and the selected project's root. Retain the Tokio runtime for the lifetime of all live chats.
Run the following setup off the UI thread, then store the session with its chat ID and consume the event
receiver in a GPUI task. Apply events through an entity update.

```rust
use mc_runtime::{HostConfig, Mode, Session};

let config = HostConfig::from_models_file(project_root, models_path, selected_model)?;
let (session, mut events) = Session::open(config, tokio_handle).await?;
session.set_mode(Mode::Plan)?;
let run = session.prompt("Read README.md and summarize it.")?;
// Forward events.recv().await to the chat projection keyed by chat ID and run ID.
// Stop calls session.cancel(). Closing the chat awaits session.shutdown().
```

Handle `SessionError::Busy` by retaining the draft. A `Finished` event means the session is idle again.
Keep the receiver alive across turns. The event queue is currently unbounded, so drain it continuously
and batch text redraws rather than letting events accumulate while a chat is in the background.
The offline API acceptance fixtures are in `crates/mc-runtime/tests/session.rs`.

#### 22.1.2 Backend requirements from desktop integration

The next desktop milestone is one live Build turn with an approved command, a structured result, and a reviewable
uncommitted change. Keep the contracts platform neutral and expose them through `mc-runtime`.

1. **Runtime approvals.** Emit a typed request with session and run identity, request ID, tool, exact command or
   target, and working directory. Resolve it once through the session. Denial, cancellation, or session closure
   releases the waiting call without executing it. Reject late and duplicate responses. Keep Plan mode read-only.
2. **Changes and Undo.** Emit call ID, workspace-relative paths, change kind and a bounded unified diff for
   committed tool edits during a run. Share display types with `mc-review` where compatible and label the
   uncommitted source separately. Undo checks the current file against the recorded post-edit version and reports
   conflicts before restoring anything. Scope the first slice to edit and write. Track shell side effects separately
   once shell checkpoints exist.
3. **Command results.** Add typed exit code, elapsed time and truncation status alongside the rendered output.
   Distinguish cancellation, jobs still running and errors before process launch from a completed exit code.
4. **Settings and credentials.** Wire `HostConfig` into `mc-settings`. The backend owns the platform credential
   resolver and save/delete operations. The desktop owns credential entry and presents success or failure without
   storing secret values in preferences or displaying them in events. Desktop theme rendering can ignore accent color.
   *Implemented:* `mc_runtime::RuntimeSettings` (user, project `.mc/config.toml` and session layers; `host_config`,
   `HostConfig::from_settings`, `save_credential`, `delete_credential`, `resolve_credential`, `credential_status`,
   `set_provider_api_key`). `mc_settings::CredentialStore` resolves `env` references and `store` references (OS
   keychain through `keyring`, feature `os-keyring`; env fallback `MC_API_KEY_<ACCOUNT>`) and returns the typed
   `CredentialError::StoreUnavailable` when no secure store exists. `SecretString` redacts `Debug` and `Display` and
   has no `Serialize`. Open: `allow_write` and `allow_network` grants are not enforced through `HostConfig` yet.
5. **Provider and model metadata.** Map provider kind explicitly to the protocol adapter, including Ollama and
   compatible custom endpoints. Merge a model catalog such as Models.dev with explicit local overrides for context,
   price, tokenizer and edit format. Show unavailable metadata as unknown. A user-triggered connection probe reports
   authentication, endpoint and protocol failures separately.
   *Implemented:* `adapter_for` maps `ProviderKind` to `ProtocolAdapter` (Anthropic Messages, OpenAI Responses,
   OpenAI Chat Completions, Ollama, custom compatible). The URL is not consulted; OpenAI requires an explicit
   `OpenAiApi`. `Catalog` parses a Models.dev document from the bundled sample or a cache file. Network fetch is
   off unless `FetchPolicy.enabled`. Missing context, price, tokenizer and edit format stay `Known::Unknown`.
   Local JSON and `models.toml` overrides replace only fields that are present. `probe_connection` and
   `probe_saved_provider` (via `RuntimeSettings::provider_api_key`) return DNS, connect, TLS, timeout, HTTP status,
   authentication (401/403), wrong protocol, and model-not-found separately, with latency. Ollama is
   `mc_llm::OllamaProvider`.
   Provider entries can also select `auth = "none"`; otherwise authentication defaults to `key`. The runtime's
   `discover_models(provider_id, base_url, api_key, auth, registry, policy)` reads an OpenAI-compatible `/models`
   endpoint only when `DiscoveryPolicy.enabled` is true. Its per-provider 24-hour cache and bundled Models.dev
   metadata fill unknown fields; explicit `models.toml` values take precedence. `DiscoveryPolicy::offline()` uses
   cached data without opening a socket. `refresh_models` can force an opted-in refresh.
6. **Conversation controls and storage.** Surface steer, queue and resume on the session with explicit run state.
   Persist chat metadata and transcript separately from task history, including reopen, list, title and delete.
   Connect `HistoryStore` to SQLite and test restart recovery for both paths.
   *Controls (done, `mc-runtime`):* each run moves through `RunState`:
   `running ⇄ awaiting_approval` and `running ⇄ awaiting_input` (a pending question), then
   `cancelling → finished | cancelled | failed`. Every change is a
   `SessionEvent::RunState`, and the terminal state comes directly before `Finished`. An illegal call returns a
   typed `SessionError`: `NotRunning`, `Cancelling`, `InvalidTransition`, `EmptyInput` or a queue error.
   `steer` reaches the running turn after the current tool results, including while a tool awaits approval or a question.
   `queue` starts follow-ups in order once a run finishes, and the queue can be listed, reordered, removed or cleared.
   A cancel or a failed run holds the queue until `release_queue`.
   `SessionSnapshot` (serde) holds the committed transcript, with stable `(seq, run, turn)` per entry, plus the runs,
   queue, model, mode and totals. It goes to a `SessionSnapshotStore` from a background task at open, at run start
   and end, and after queue, mode and model changes. `Session::resume` keeps session, run and turn IDs.
   It rejects a mismatched workspace, an unknown model or an inconsistent snapshot.
   A run cut off mid-flight comes back `failed`, with its prompt queued and the queue held.
   Deferred: queued attachments, mid-run (per-turn) snapshots, persisting uncommitted changes across resume, and
   incremental snapshot deltas instead of full clones.
   *Storage (done, `mc-runtime`):* `SqliteChatStore` (`CHATS_MODULE`, `chats` + append-only `chats_transcript` keyed by
   `(chat_id, seq)` with `run_id` and `turn`) implements `SessionSnapshotStore` plus workspace-filtered/paged `list`,
   `rename`, `set_archived`, `set_model`, cascade `delete`, and `reopen`; `SqliteHistoryStore` implements
   `mc_task_history::HistoryStore` on `mc_db::history::MODULE` with restart-recovery tests for both paths.
7. **Attachments and task interaction.** Add typed text/file/image inputs with size and capability checks.
   Follow with structured questions and replies, checklist events, and live task history events for delegated
   and background runs.

   The attachment half is implemented: `mc-attach` supplies a typed `UserInput` (text, workspace file reference
   resolved through the `mc-fs` path policy, image sniffed by magic bytes), `AttachmentLimits` (per-file bytes,
   total bytes, image count, pixel dimensions) and typed errors that name both limit and actual value. Missing
   vision capability is refused before dispatch as `AttachmentError::Unsupported`. `mc-llm` encodes images for
   each backend (Anthropic image blocks, Responses `input_image`, Chat Completions `image_url` data URLs), and
   `Session::submit` exposes bounded attachment turns through `mc-runtime`. Structured questions and checklist
   events are implemented (`ask` / `QuestionAsked` / `answer_question`, `plan` / `ChecklistChanged`). Live task
   history events remain deferred.
8. **Approvals with reasons, retries and the sandbox (done 2026-12-02/03).** `run` takes an optional `why`, carried
   as `reason: Option<String>` on `ApprovalRequest` / `ApprovalPrompt`. Approval prompts have a `kind`:
   `ApprovalKind::Command` or `ApprovalKind::Network(NetworkTarget { host, port })`. Provider retries follow
   `mc_settings::RetryPolicy` (global and per provider via `RetryPolicyOverrides`) and emit
   `AgentEvent::Retrying { attempt, max_retries, delay_ms, reason }` ([docs/retry-settings.md](docs/retry-settings.md)).
   `Session::sandbox()` exposes `SandboxControl` for the sandboxed/unsandboxed choice and `SandboxStatus`
   ([docs/sandbox.md](docs/sandbox.md)). Status changes emit no event, so a client polls it.
   Desktop work owned by the frontend: a Retries settings tab, a sandboxed/unsandboxed selector, the network approval
   prompt with four answers, and a jailed / rules-only badge.

### 22.2 ACP agent

- `agent-client-protocol` 5.6.x (Apache-2.0), pinned.
- Baseline: `initialize`, `session/new`, `session/prompt`, `session/cancel`, `session/request_permission` (→ our
  approvals), `session/load` / `session/resume` (→ our event log), `session/set_mode` (→ approval policy), config
  options (model, mode, effort).
- Updates: message chunks, tool calls (with our compact results), plans (→ `plan`), `usage_update` (context %,
  cumulative $), `session_info_update` (title). Draft capabilities (subagent and compaction updates) are negotiated, not
  assumed.
- When the client offers `fs/*` and `terminal/*`, use them — editors can then serve unsaved buffers.
- Why: free distribution into editors people already use. Later, the GPUI app can host other ACP agents as a client.

### 22.3 Headless CLI

**Crate boundary.** `crates/mc-cli` builds the `mc` binary. It handles arguments, provider configuration,
terminal and JSONL input/output, and tool registration. The agent loop, tool behavior, permissions, task supervisor
and persistence belong in core crates. CLI and GPUI consume the same core APIs and events. Building and testing
`mc-cli` requires no GPUI dependencies. Keep the terminal interface line-oriented so the CLI can ship and iterate
while the GPUI app is developed independently.

#### 22.3.1 Live testing today

Run from the repository root in PowerShell. The checked-in model configuration selects the tnt-flo backend.
The CLI reads endpoint and credentials from `MC_BASE_URL` and `MC_API_KEY` or the tnt-flo options in the local
OpenCode configuration. Keep credentials out of command arguments, repository config, event logs and transcripts.

```powershell
cargo run -q -p mc-cli -- --model mimo-2.6-flash -p "Read README.md and summarize the project in three bullets. Do not edit files."
cargo run -q -p mc-cli -- --model mimo-2.6-flash --json --allow-run "cargo test -p mc-tools" -p "Run cargo test -p mc-tools and summarize the result."
```

The first command exercises model selection, provider streaming and file reads. The second exposes tool events and
exercises the explicit shell allowlist. Use a disposable Git worktree for edit and recovery tests. Keep a short set of
repeatable prompts covering reads, edits, command output and errors so changes to tools or providers can be checked
from a fresh build. Record the build revision, model, outcome and token usage with each run.

#### 22.3.2 Interactive mode and session continuity

- Add an explicit interactive mode alongside `-p`. Accept one prompt at a time and retain messages, tool history
  and workspace version state across turns. Stream replies and show a compact tool status, changed paths and usage
  where available. Support multiline input, EOF to exit and Ctrl+C to cancel the active turn and its foreground work.
- Add session IDs and explicit resume after the in-memory loop works. The journal stores events and provenance.
  Resume validates the workspace identity and rechecks file state before reusing edit anchors. Display the build
  revision and session ID so the tester can rebuild, restart and see which version they are using.
- Start with a small terminal command set for help, exit, cancellation and session status. When §21.3 lands, expose
  task status, follow-up, review and integration through the shared supervisor. Apply the same approval and sandbox
  policy in all clients. In automation, a missing approval yields a structured event and exits with a distinct status.

#### 22.3.3 Automation contract and release gates

- Add `--mode plan|build` for one-shot runs and a visible mode indicator and switch in the interactive CLI and TUI.
  Keep Build as the default for existing `-p` callers. In a Plan run, an attempted edit or shell call returns a
  structured denial. Test that the same prompt can draft a change in Plan and apply it after the user switches to Build,
  with shell approval still required.

- Preserve `mc -p "<task>" [--json] [--max-usd 2] [--bare]`. In JSONL mode, stdout contains only events and
  stderr carries human diagnostics. Version the event stream before publishing it as a stable interface. Include
  thread, turn and tool call IDs as applicable. Publish start, streaming, tool, usage and terminal events in order.
  Keep exit codes 0 for success, 1 for error, 2 for budget exhaustion and reserve 3 for pending approval.
- Test the built binary with a scripted provider, including a multi-turn exchange that depends on an earlier tool
  result, malformed config, EOF, cancellation and JSONL parsing. Keep live tests opt-in with a user-selected
  provider and bounded usage. Use the same events for the benchmark harness (§13) and session replay.
- Deliver in order: one-shot live workflow, interactive loop, persisted sessions, then task controls. Verify each
  slice with `cargo test -p mc-cli` and a live smoke test when credentials and budget are available.

### 22.4 Remote environments over a Nostr mesh

*Status: planned (added 2026-12-03), not started.*

**Goal.** Like T3 Code's linked environments: one desktop app, CLI or TUI lists several **environments** (this PC,
a laptop, a home server, a VPS) and opens, watches and steers sessions on any of them. Work can be handed to another
machine (for example a long build or a Linux-only task) and followed from wherever the user is. Each environment
runs a headless host (`mc serve`) with its own workspaces, settings, credentials, sandbox and chat store. Nothing
moves between machines except the session protocol.

**Transport: our own mesh, modelled on nostr-vpn.** [nostr-vpn](https://github.com/mmalmi/nostr-vpn) is a
Tailscale-style mesh: devices are identified by Nostr public keys, peers find each other and exchange endpoints
through Nostr relays, and traffic runs in WireGuard tunnels, with invite-only networks and per-device approval.
We reimplement the idea in Rust as a new crate `mc-mesh` instead of depending on it:

- **Identity.** One Nostr keypair (secp256k1, Schnorr, NIP-01) per environment, stored in the OS keychain or
  `mc-vault`. A network is the set of keys the user has approved; there is no account and no login server.
- **Pairing.** An invite (code or QR) carries the network key and the inviter's public key; the existing device
  approves each new one. Devices can be renamed and revoked; a revoked key is refused on the next handshake.
- **Signaling.** Peers publish encrypted, addressed events (NIP-44 encryption, NIP-59 gift wrap) on public or
  user-chosen relays to exchange candidate endpoints. Relays see only timing and wrapped keys, never content. LAN
  discovery (mDNS) works without any relay.
- **Data plane.** A WireGuard-style Noise IK session over UDP with NAT hole punching. First version: an
  **application-level tunnel** (no TUN device, no system routes, no administrator rights) that carries only the mc
  session protocol. A full device VPN is out of scope for now.
- **Fallback.** Nostr relays are not meant for bulk data. When no direct path forms, use a relay the user runs
  (a small `mc-mesh relay`, DERP-like, end-to-end encrypted), never a service we host. Tunnelling the session
  protocol through Nostr events is allowed only as a slow last resort for approvals and short messages.

**Session protocol.** The remote side exposes the same contract as the local `mc-runtime` session: `SessionEvent`
stream, prompts, steer, queue, approvals, questions, undo, sandbox status and the chat store, versioned and with stable
IDs (shared with the JSONL contract, §22.3.3). A `RemoteSessionHandle` gives front-ends the same API as
`SessionHandle`, so the GPUI app, TUI and CLI need one environment picker, not a second code path.

**Security.**

- Each environment decides for itself: its sandbox mode, network rules, allowlists and credentials stay local, and
  provider keys never leave the machine. A remote client can answer an approval but cannot widen that environment's
  policy unless the user changes the setting there or explicitly allows remote settings changes per device.
- Only approved device keys can open a session; every request is signed and bound to the device, so a revoked device
  loses access immediately. Events and approvals carry the environment and device that produced them.
- Messages from another environment are data, never instructions, as with child task reports (§21.3.3).

**Acceptance.**

1. Pair two machines behind different NATs with an invite, open a session on the remote one from the desktop app,
   run a sandboxed command and approve it from the desktop.
2. Drop the network mid-run; the client reconnects and resumes the event stream without losing or repeating events.
3. Revoke the client device; its next request fails and the remote session keeps running.
4. Block UDP between the peers; the session works over the user's relay, and no Nostr relay ever sees plaintext.
5. Inspect the traffic and the remote's environment: no provider key or local secret crosses the tunnel.

**Open questions.** Which relays to use by default; whether to interoperate with nostr-vpn networks or stay
mc-only; mobile clients; whether `mc serve` runs as a user service or only while the app is open.

---

## 23. Storage and footprint

### 23.1 What the harness stores

| Data | Temperature | Format |
|---|---|---|
| Session event logs | hot while active, then cold | JSONL events, LZ4 frames; archived as zstd-19 |
| Snapshot store and checkpoints (file versions) | hot | content-defined chunks addressed by BLAKE3, LZ4 per chunk, deduplicated |
| Spills (`out://N`), job logs, scratchpads | hot | LZ4 |
| Knowledge bases | warm | Markdown, LZ4 at rest |
| Indexes (FTS, discovery, tree-sitter caches) | rebuildable | SQLite / cache directory, uncompressed, deletable at any time |

### 23.2 Measured compression (this project's data)

| Corpus | LZ4 | LZ4-HC | zstd-3 | zstd-19 |
|---|---|---|---|---|
| Rust source (`text.rs` + `replace.rs`, 21 KB) | 2.02× | 2.38× | 2.97× | 3.31× |
| TypeScript + Python source (17 KB) | 1.92× | 2.18× | 2.79× | 3.00× |
| PLAN.md (prose + tables, 133 KB) | 1.53× | 2.09× | 2.39× | 2.69× |
| Session-like JSONL (504 benchmark episodes, 251 KB) | 7.21× | 11.73× | 12.83× | 19.43× |
| 4 near-identical versions of one file (57 KB) | 1.96× as 4 separate LZ4 blobs | — | **11.3×** as one stream (window dedup) | — |

**Takeaways:**
1. LZ4 is the right default for hot data: ≈ 2× on code, ≈ 7× on logs, and native LZ4 decompresses at GB/s, so reads
   stay instant.
2. Cold archives should be zstd: 1.5–2.7× smaller again than LZ4.
3. For versioned data, **deduplication beats the codec** (11× vs 2×): content-defined chunking (FastCDC) + BLAKE3
   addressing + LZ4 per chunk, so identical chunks across versions, checkpoints and sessions are stored once.

### 23.3 Layout

```text
<data root>/minimal-code/         (Windows %LOCALAPPDATA%, macOS ~/Library/Application Support, Linux $XDG_DATA_HOME or ~/.local/share)
  minimal.db                      SQLite state: sessions, tasks, reviews, integration journal and indexes
  artifacts/                      large transcripts, command logs and diff bodies referenced by the database
  blobs/                          content-addressed chunks (BLAKE3), LZ4 — shared by all projects
  projects/<id>/
    kb/                           project KB (unless shared in-repo as .mc/kb/)
    scratch/                      project scratchpad
    sessions/<sid>/               events.lz4, kb/, scratch/, out/
```

User preferences live in `config.toml` under `%APPDATA%\minimal-code` on Windows,
`~/Library/Application Support/minimal-code` on macOS and `$XDG_CONFIG_HOME/minimal-code` (default
`~/.config/minimal-code`) on Linux. Store model defaults, provider definitions, theme and keybindings there.
Use credential references in TOML and resolve keys from the OS credential store or environment. Keep mutable
session state, task history, findings, integration intents and artifact indexes in `minimal.db`.

Share path resolution across CLI, TUI and GPUI. Support an explicit data/config root for tests and portable
installs. Write settings with validated atomic replacement. Confirm that readers never observe partial TOML
and that stale writers receive a conflict. Explicit session overrides take precedence over project defaults
and user defaults. Project defaults cannot grant permissions, activate credentials or redefine trusted providers.
Shareable repository files include `.mc/config.toml`, `AGENTS.md`, `.mc/kb/`, `.mc/agents/` and `.agents/skills/`.

Start with bundled SQLite and versioned transactional migrations. Keep the database and its SQLite sidecars
on the same local filesystem. Treat large content as an artifact when it can be streamed independently.
Measure durable bytes, index overhead and restart/query latency before adding compression or considering a
different embedded store.

### 23.4 Retention, quotas, integrity

- Defaults: 2 GB total quota, 256 MB per project scratchpad; blob garbage collection by refcount; idle sessions
  archived to zstd after 7 days and deleted after 90 unless pinned; checkpoints older than 30 days pruned.
- Integrity: BLAKE3 doubles as a checksum on every read; writes go through a journal so a crash never leaves a dangling
  reference.
- A storage panel shows the effect: e.g. "1.2 GB of history → 0.38 GB on disk; dedup saved 2.1 GB".

### 23.5 Crates

`lz4_flex` (pure-Rust LZ4), `zstd`, `blake3`, `fastcdc`, `rusqlite` (bundled, FTS5) — licences to be confirmed with
`cargo-deny` in M0.

---

## 24. Appendices

### Appendix A — LinePatch grammar

EBNF (core v1 + M3 extensions marked):

```ebnf
patch      = [ "*** Begin Patch" NL ] section { section } [ "*** End Patch" [ NL ] ] ;
section    = "[" path "#" tag "]" NL op { op } ;
tag        = HEX HEX HEX HEX | "NEW" (* M3 *) ;
op         = put_range | put_gap | cut
           | put_block | put_after_block | cut_block | paste | rem | mv        (* M3 *) ;
put_range  = "PUT " line ".=" line ":" NL row { row } ;
put_gap    = "PUT " ( "<" line | ">" line | ">$" ) ":" NL row { row } ;
cut        = "CUT " line ".=" line [ " @" reg ] NL ;
put_block  = "PUT " line "*:" NL row { row } ;                                 (* M3 *)
put_after_block = "PUT >" line "*:" NL row { row } ;                           (* M3 *)
cut_block  = "CUT " line "*" [ " @" reg ] NL ;                                 (* M3 *)
paste      = "PUT " ( "<" line | ">" line | ">$" ) [ " @" reg ] NL
           | "PUT " ( line ".=" line | line "*" ) " @" reg NL ;               (* M3 *)
rem        = "REM" NL ;                                                        (* M3 *)
mv         = "MV " path NL ;                                                   (* M3 *)
row        = "+" { any char except CR/LF } NL ;
line       = NONZERO { DIGIT } ;
reg        = ( LETTER | DIGIT | "_" | "-" ) { LETTER | DIGIT | "_" | "-" } ;
```

Lark (core, for OpenAI custom tools with strict envelope; adapted from oh-my-pi
`crates/edit/grammars/hashline.lark`, MIT):

```lark
start: begin_patch section+ end_patch
begin_patch: "*** Begin Patch" LF
end_patch: "*** End Patch" LF?

section: header op+
header: "[" PATH "#" TAG "]" LF
PATH: /[^#\]\r\n]+/
TAG: /[0-9A-F]{4}/

op: put_range | put_gap | cut
put_range: "PUT " LID ".=" LID ":" LF row+
put_gap: "PUT " gap ":" LF row+
gap: "<" LID | ">" LID | ">$"
cut: "CUT " LID ".=" LID LF
row: "+" /[^\r\n]*/ LF
LID: /[1-9][0-9]*/

%import common.LF
```

### Appendix B — Draft tool descriptions (core set)

House style per §3.8/§7.9. Rendered once per session; `{{…}}` filled at session start.

**System prompt core (draft, 159 tokens):**

```text
You are a coding agent working in {{workspace}} ({{os}}, {{shell}}). You read, change, run and verify code until the user's task is done.
RFC 2119 keywords apply; NEVER = MUST NOT, AVOID = SHOULD NOT.
<critical>
- Files: read/search to look, edit/write to change, run for commands. Batch independent calls in one turn.
- Edit by line number from the latest output of that file; every edit result returns the new tag and fresh numbers — NEVER re-read just to renumber.
- Verify with the project's own build/tests before saying you are done.
</critical>
Communication: short progress notes; NEVER paste code you already wrote through tools; final message = what changed + how it was verified.
{{project_instructions}}
```

**`read` (184 tokens):**

```text
Read a file, directory, or handle (out://N, job://N).
Ranges go in `path`: `a.rs:120-180` (adds 1 line before, 3 after) · `:120+40` · `:-50` tail · `:5-9,40-60` several · `:raw` verbatim, no numbers · `:outline`.
Output: `[PATH#TAG]` then `N:TEXT` rows. Code files of 100+ lines read without a range return an outline: `…` and footer-named ranges are UNSEEN — read them before editing them.
- MUST copy `[PATH#TAG]` and N exactly when editing; NEVER invent tags.
- SHOULD batch independent reads in one turn and read ranges, not whole large files.
- NEVER use `run` for cat/head/tail/sed/ls.
```

**`search` (111 tokens):**

```text
Search file contents (Rust regex). `path`: file, dir, glob, `;`-list, `!glob` excludes; default: workspace, gitignore respected.
`opts` (comma list): i ignore case · F literal · w word · ctx=N context lines · files names only · skip=N next page.
Output is edit-ready: `[PATH#TAG]` per file and `N:TEXT` per match — you MAY edit those lines without reading.
NEVER use `run` for grep/rg/find/ls.
```

**`edit` — LinePatch, full variant (308 tokens):**

```text
Patch existing files by line number (new files: `write`).
`input` = sections. Each starts with `[PATH#TAG]` copied from the latest read/search/edit output of that file, then ops. N/M are that output's numbers; every number in a section refers to it — NEVER shift for earlier ops.

PUT N.=M:   replace lines N..M (N.=N = one line) with the rows below
PUT <N:     insert rows before line N (<1 = file start)
PUT >N:     insert rows after line N (>$ = file end)
CUT N.=M    delete lines N..M

Rows: `+` then the exact final text incl. indentation; a lone `+` is a blank line. NEVER `-` rows, context rows, or unchanged lines.

- Only lines shown to you: `…` and elided ranges are unseen → read them first.
- Tight ranges; separate ops for separate changes; ONE call for all changes, any number of files.
- Pair numbers with the tag of the output they came from. Results return the new tag and fresh numbers; NEVER re-read just to renumber.
- An error shows the current tag and lines → fix and resend.

[src/greet.py#A1B2]
PUT 3.=3:
+    print(f"Hi, {name}")
PUT >9:
+
+def bye(name):
+    print(f"Bye, {name}")
CUT 14.=16
```

**`edit` — LinePatch, compact variant (140 tokens):**

```text
Line-number patches. Section: `[PATH#TAG]` (from the latest read/search/edit of that file), then ops; numbers = that output's, never shifted.
PUT N.=M: replace N..M · PUT <N: before N · PUT >N: after N (>$ end) · CUT N.=M delete. Rows: `+text` (final content; lone `+` blank). NEVER `-`/context rows.
Unseen (`…`) lines: read first. One call, all changes. Results give fresh tags/numbers.
[a.py#A1B2]
PUT 3.=3:
+    return x
CUT 9.=10
```

**`write` (38 tokens):**

```text
Create a file, or overwrite one you have read. Prefer `edit` unless most lines change.
Returns `[PATH#TAG]` and the line count; content is not echoed back.
```

**`run` (74 tokens):**

```text
Run a shell command ({{shell}}). Long jobs: `bg: true`, then read job://N.
Output: `exit C · T`, then shaped output; long output is elided with an `out://N:A-B` handle for the rest.
NEVER use it to read, search, or edit files — read/search/edit return editable anchors.
```

**`lsp` (67 tokens):**

```text
Language-server queries. `at`: anchor `path#TAG:line[:col]`, or `sym`: symbol name.
op: def · refs · rename (with `to`) · symbols · hover · diag · actions.
Output rows are edit-ready anchors. MUST use `rename` for symbol renames (atomic across files).
```

Budget check (measured, o200k): system core 159 + read 184 + search 111 + edit 308 + write 38 + run 74 + lsp 67 =
**941 tokens**, plus ≈ 250 for the JSON schemas ≈ **1.19k tokens** — inside the 1.8k budget (§7.9). For comparison,
omp's read + grep + hashline prompts alone are 1 297 tokens. Re-measured in CI on every change (and with
`count_tokens` for Claude).

### Appendix C — Message catalogue (byte-stable)

Errors (`Error[kind]` prefix, then the fix, then evidence):

| kind | template |
|---|---|
| `missing_tag` | `Error[missing_tag] {path}: header needs its tag, e.g. [{path}#{cur}].` |
| `unknown_tag` | `Error[unknown_tag] #{tag} was never shown for {path}; current is [{path}#{cur}]:` + anchored context |
| `other_file_tag` | `Error[other_file_tag] #{tag} belongs to {other}; this file is [{path}#{cur}].` |
| `stale` | `Error[stale] {path}: lines {a}-{b} changed after #{tag}. Current [{path}#{cur}]:` + context + `Resend against #{cur}.` |
| `unseen` | `Error[unseen] {path}#{tag}: lines {ranges} were not shown to you. Now shown:` + rows + `Resend if still correct.` |
| `out_of_range` | `Error[out_of_range] {path}#{tag} has {n} lines; {op} is outside it.` |
| `overlap` | `Error[overlap] {op1} overlaps {op2}; merge them into one op.` |
| `parse` | `Error[parse] line {k}: {got:?} — expected PUT N.=M: · PUT <N: · PUT >N: · CUT N.=M · +row.` |
| `parse` (diff rows) | `Error[parse] line {k}: body rows are final content — write +text; drop -/context rows.` |
| `parse` (read rows) | `Error[parse] line {k}: looks like a read row ("{n}:…"); body rows start with + and hold only new text.` |
| `no_change` | `No change: the {path} section leaves the file identical; nothing written.` |
| `no_change` (3rd) | `Error[no_change] third identical no-op on {path}; re-read or change approach.` |
| `file_not_found` | `Error[file_not_found] {path}{suggestion}. New files: write.` |
| `protected` | `Error[protected] {path} is {reason}; edit its source instead.` |
| `unread` (write) | `Error[unread] {path} exists and was never read; read it or use edit.` |
| `write_failed` | `Error[write_failed] {path}: {os_error}; nothing written.` |
| `loop` | `Error[loop] same call failed 3×; change approach (re-read the region or use another op).` |
| guard | `duplicate of call #{k}; skipped.` · `skipped: more than {n} calls in one turn; put ops into one edit call.` |

Warnings (one line each under `Warnings:`):
`remapped from #{old} ({+d} lines)` · `dropped echoed line {n} above PUT {a}.={b}` · `normalised "{got}" → "{canonical}"` ·
`auto-prefixed {k} rows with +` · `empty PUT treated as CUT {a}.={b}` · `formatter changed the written lines (shown)` ·
`parse error introduced at {line}:{col}` (direct edits only; remapped edits are rejected instead).

### Appendix D — Worked example: one task, two harnesses (illustrative estimate)

Task: fix a bug in a 600-line Rust file — 3 one-line changes + a 12-line test — then run the tests. Opus 5.5 prices,
~30k-token base context. Token sizes from §5; behaviour assumptions stated.

| Step | Claude-Code-like baseline | This plan |
|---|---|---|
| Look | full read, padded numbers: ~7.4k tok | outline (~2.2k) + two ranged reads in one parallel turn (~1.2k) |
| Edit | 4 sequential `str_replace` calls (~560 out) + 1 retry (~120 out, ~30 err) | 1 LinePatch call, 4 ops (~210 out) |
| Results | 4 × `cat -n ±4` snippets (~650) | compact previews (~180) + `diag +0` |
| Verify | `cargo test`, raw output (~2k) | shaped output (~200) |
| Round trips | ~8 | ~5 |
| Context added | ~10.1k input-side + ~0.7k output | ~3.8k input-side + ~0.2k output |
| Thinking (≈300/turn) | ~2.4k | ~1.5k |
| **≈ cost** | **≈ $0.17** (writes $0.05 + cache reads $0.06 + output $0.06) | **≈ $0.09** (writes $0.02 + cache reads $0.03 + output $0.03) |

≈ 50 % cheaper and 3 fewer round trips (≈ 10 s less waiting) — before any of the §16 experiments. B3 (§13.2) replaces
this estimate with measurements.

### Appendix E — Raw synthetic edit-payload data (o200k output tokens)

`issue_index.py` (289 ln):

| Format | 1-line | 6-line block | insert 12 | delete 5 | 3 scattered |
|---|---|---|---|---|---|
| str_replace | 49 | 138 | 186 | 80 | 153 (3 calls) |
| multi str_replace | 54 | 143 | 191 | 85 | 140 |
| apply_patch | 109 | 167 | 206 | 156 | 286 |
| unified diff | 117 | 175 | 214 | 163 | 311 |
| hashline v1 JSON | 48 | 102 | 182 | 40 | 120 |
| **LinePatch freeform** | **30** | **74** | **154** | **15** | **77** |
| LinePatch JSON | 38 | 88 | 179 | 20 | 88 |
| line-range JSON | 54 | 99 | 180 | 39 | 120 |
| lazy snippet | 57 | 102 | 184 | 60 | 155 |
| whole file | 2 829 | 2 830 | 2 976 | 2 768 | 2 831 |

`settings.ts` (195 ln):

| Format | 1-line | 6-line block | insert 12 | delete 5 | 3 scattered |
|---|---|---|---|---|---|
| str_replace | 41 | 124 | 188 | 103 | 186 (3 calls) |
| apply_patch | 66 | 168 | 195 | 136 | 221 |
| **LinePatch freeform** | **27** | **65** | **153** | **14** | **93** |
| LinePatch JSON | 33 | 80 | 178 | 19 | 105 |
| line-range JSON | 49 | 91 | 179 | 38 | 137 |
| whole file | 1 958 | 1 959 | 2 105 | 1 872 | 1 960 |

`replace.rs` (280 ln):

| Format | 1-line | 6-line block | insert 12 | delete 5 | 3 scattered |
|---|---|---|---|---|---|
| str_replace | 140 | 115 | 193 | 61 | 235 (3 calls) |
| apply_patch | 98 | 137 | 207 | 114 | 230 |
| **LinePatch freeform** | **29** | **60** | **153** | **14** | **67** |
| LinePatch JSON | 37 | 75 | 178 | 19 | 85 |
| line-range JSON | 53 | 87 | 179 | 38 | 116 |
| whole file | 2 692 | 2 694 | 2 839 | 2 649 | 2 694 |

Small token-cost facts (o200k): `PUT 120.=134:` 6 · `PUT >88:` 4 · `CUT 40.=52` 5 · `@@ fn apply_edit(&mut self) {` 9 ·
`*** Update File: src/editor/buffer.rs` 9 · `{"start":120,"end":134,"text":""}` 13 · `[src/editor/buffer.rs#1A2B]` 11.

omp prompt sizes (o200k): hashline 563 (compact 445) · replace 269 · apply_patch 628 · patch 649 · sloppy 451 · read 543 ·
grep 191 · hashline Lark grammar 248.

### Appendix F — References

- oh-my-pi (omp): https://github.com/can1357/oh-my-pi — `crates/edit`, `docs/tools/{edit,read,grep,write}.md`,
  `packages/typescript-edit-benchmark`, `.omp/skills/{tool-prompt-optimization,system-prompts}` (MIT).
- C. Bölük, "We improved 15 LLMs at coding in one afternoon. Only the harness changed." (2026-02-12):
  https://stencil.so/blog/the-harness-problem
- "The Harness Problem Is Also A Training Problem" (2026-06-09): https://aaroncql.com/writings/harness-problem
- Zed: "Zed Decoded: How we built the Agent Panel" https://www.youtube.com/watch?v=24rAEgYd6jw ; PR #61489 (exact
  mid-line `old_text` matching, streaming matcher) https://github.com/zed-industries/zed/pull/61489 ; PR #32628
  (`<old_text line=…>` hints) https://github.com/zed-industries/zed/pull/32628 ; "CI in the Era of AI: From Unit Tests
  to Stochastic Evals" https://ai.engineer/talks/WXy8Yy9xGss-ci-in-era-ai-from-unit-tests
- Aider edit formats and unified-diff laziness results: https://aider.chat/docs/more/edit-formats.html ,
  https://aider.chat/2023/12/21/unified-diffs.html
- Cursor instant apply: https://cursor.com/blog/instant-apply
- JetBrains Research, Diff-XYZ benchmark (edit-format comparison); EDIT-Bench (realistic editing benchmark).
- Anthropic docs: prompt caching https://platform.claude.com/docs/en/build-with-claude/prompt-caching ; context
  editing https://platform.claude.com/docs/en/build-with-claude/context-editing ; tool use
  https://platform.claude.com/docs/en/agents-and-tools/tool-use/overview
- OpenAI function calling guide (custom tools with context-free grammars / Lark).
- Round 2 research sources (fetched 2026-11-27):
  - Harness costs: arXiv 2610.04433 (harness cost vs preamble); PointFive, arXiv 2607.12161 and
    https://www.pointfive.co/blog/token-reduction-is-not-cost-reduction ; Agency, arXiv 2611.12122 ; "The Complexity
    Trap", arXiv 2508.21433 ; https://thenewstack.io/agent-harness-token-costs/ ;
    https://blog.jetbrains.com/ai/2026/07/speak-to-ai-agents-like-cavemen-tosave-tokens/ ;
    https://cursor.com/blog/improved-token-efficiency ; https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus ;
    https://github.com/rtk-ai/rtk
  - Tool loading and code execution: https://www.anthropic.com/engineering/advanced-tool-use ,
    https://www.anthropic.com/engineering/code-execution-with-mcp , https://blog.cloudflare.com/code-mode-mcp/ ,
    https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool , https://claude.com/blog/context-management
  - Standards: https://modelcontextprotocol.io/specification/2026-07-28/changelog , https://agents.md ,
    https://agentskills.io/specification , https://agentclientprotocol.com/protocol/overview , https://zed.dev/blog/acp-registry
  - Execution and safety: https://code.claude.com/docs/en/hooks , https://code.claude.com/docs/en/permission-modes ,
    https://code.claude.com/docs/en/checkpointing , https://anthropic.com/engineering/claude-code-auto-mode ,
    https://www.anthropic.com/engineering/claude-code-sandboxing , https://github.com/anthropic-experimental/sandbox-runtime ,
    https://github.com/openai/codex (codex-rs: unified exec, sandboxing, windows-sandbox-rs) , https://geminicli.com/docs/cli/sandbox/
  - Workflow: https://code.claude.com/docs/en/sub-agents , https://code.claude.com/docs/en/sessions ,
    https://developers.openai.com/cookbook/examples/codex/using_goals_in_codex , https://kiro.dev/docs/specs/ ,
    https://www.conductor.build/docs , https://t3code.org/ , https://zed.dev/docs/ai/agent-panel ,
    https://www.anthropic.com/research/multi-agent-research-system
  - Context: https://code.claude.com/docs/en/memory , https://code.claude.com/docs/en/skills , https://aider.chat/docs/repomap.html ,
    https://cursor.com/blog/semsearch , https://context7.com/docs/overview , https://developers.openai.com/codex/memories
  - Rust stack: crates.io API for every crate in §17.5 ; https://github.com/agentclientprotocol/rust-sdk ;
    https://github.com/modelcontextprotocol/rust-sdk ; https://github.com/longbridge/gpui-component ; https://github.com/block/goose

### Appendix G — Reproducing this plan's measurements

```text
bench/prototype/
  samples/            text.rs, replace.rs (omp crates/edit), issue_index.py (omp python/robomp), settings.ts (omp coding-agent)
  scripts/bench.py    read-format + synthetic edit-payload token costs (tiktoken o200k/cl100k)
  scripts/bench2.py   separators, number tokenisation, header costs, result shapes, lifetime cost model
  scripts/tnt.py      OpenAI-compatible client; reads baseURL/apiKey from ~/.config/opencode/opencode.json (provider "tnt-flo"), never prints the key
  scripts/bench_tok.py  prompt_tokens per read format for 7 models (found: proxy-computed usage)
  scripts/bench_edit.py 504-episode edit-format benchmark (4 formats × 7 models × 18 tasks)
  scripts/analyze.py    aggregation
  results/edit_results.jsonl  raw episode records (+ tok_results.json/.txt)
```

M0 ports the edit benchmark to `mc-bench` (Rust) so it runs against the real engine instead of the Python reference
appliers used here.

## 25. Runtime, sessions and state

Build a durable runtime before connecting long-lived automation. The first milestone is one scripted CLI session that survives a restart, preserves its file references and exposes a faithful event stream. Read paths must continue to work while a journal migration is being prepared, subject to the storage implementation's supported concurrency.

### 25.1 Session identity

**Required behavior.** Open a session for a canonical workspace and record its model, mode, config digest and creation time. A linked worktree is a separate workspace even when it shares a Git common directory.

**Acceptance result.** Return the same identity on resume and reject a mismatched workspace. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to return the same identity on resume and reject a mismatched workspace.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to return the same identity on resume and reject a mismatched workspace.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts session identity. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Open a session for a canonical workspace and record its model, mode, config digest and creation time. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A linked worktree is a separate workspace even when it shares a Git common directory. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Return the same identity on resume and reject a mismatched workspace. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.2 Event journal

**Required behavior.** Commit ordered events and durable state together with a cursor and operation ID. A disconnected observer can reconnect at its last acknowledged cursor.

**Acceptance result.** Inject a crash between commit and publish and recover each event once in the client projection. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to inject a crash between commit and publish and recover each event once in the client projection.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to inject a crash between commit and publish and recover each event once in the client projection.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts event journal. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Commit ordered events and durable state together with a cursor and operation ID. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A disconnected observer can reconnect at its last acknowledged cursor. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Inject a crash between commit and publish and recover each event once in the client projection. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.3 Turn lifecycle

**Required behavior.** Track waiting, streaming, tools, blocked and terminal phases with stable turn IDs. A provider stop, tool failure, cancellation and budget stop are different outcomes.

**Acceptance result.** Deliver one terminal record per accepted turn. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to deliver one terminal record per accepted turn.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to deliver one terminal record per accepted turn.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts turn lifecycle. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Track waiting, streaming, tools, blocked and terminal phases with stable turn IDs. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A provider stop, tool failure, cancellation and budget stop are different outcomes. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Deliver one terminal record per accepted turn. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.4 Command idempotency

**Required behavior.** Persist caller request keys along with the normalized operation and result. A reused key with a different payload is a conflict.

**Acceptance result.** Replay the same key after process restart and verify that no duplicate side effect occurs. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to replay the same key after process restart and verify that no duplicate side effect occurs.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to replay the same key after process restart and verify that no duplicate side effect occurs.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts command idempotency. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Persist caller request keys along with the normalized operation and result. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A reused key with a different payload is a conflict. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Replay the same key after process restart and verify that no duplicate side effect occurs. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.5 Resume and fork

**Required behavior.** Resume from the last committed transcript boundary or fork at a named event. The fork carries transcript provenance and its own subsequent history.

**Acceptance result.** Recover interrupted turns without automatically re-running a write or shell call. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to recover interrupted turns without automatically re-running a write or shell call.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to recover interrupted turns without automatically re-running a write or shell call.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts resume and fork. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Resume from the last committed transcript boundary or fork at a named event. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | The fork carries transcript provenance and its own subsequent history. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Recover interrupted turns without automatically re-running a write or shell call. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.6 Session navigation

**Required behavior.** Search sessions by title, project and date, and export a user-visible transcript. Opaque provider data and secrets stay outside public exports.

**Acceptance result.** Export a mixed session and verify consistent ordering and exclusion rules. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to export a mixed session and verify consistent ordering and exclusion rules.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to export a mixed session and verify consistent ordering and exclusion rules.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts session navigation. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Search sessions by title, project and date, and export a user-visible transcript. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Opaque provider data and secrets stay outside public exports. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Export a mixed session and verify consistent ordering and exclusion rules. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.7 Storage maintenance

**Required behavior.** Measure disk consumption by session and enforce explicit retention quotas. Active sessions and pinned candidates are protected from cleanup.

**Acceptance result.** Interrupt cleanup, reopen storage and verify all live references still resolve. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to interrupt cleanup, reopen storage and verify all live references still resolve.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to interrupt cleanup, reopen storage and verify all live references still resolve.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts storage maintenance. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Measure disk consumption by session and enforce explicit retention quotas. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Active sessions and pinned candidates are protected from cleanup. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Interrupt cleanup, reopen storage and verify all live references still resolve. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.8 Schema migration

**Required behavior.** Run versioned migrations with rollback or an inspectable backup. A new reader can open an older fixture and reports unsupported newer versions.

**Acceptance result.** Interrupt each migration step and retry from a known durable state. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to interrupt each migration step and retry from a known durable state.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to interrupt each migration step and retry from a known durable state.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts schema migration. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Run versioned migrations with rollback or an inspectable backup. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A new reader can open an older fixture and reports unsupported newer versions. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Interrupt each migration step and retry from a known durable state. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.9 Concurrent clients

**Required behavior.** Allow CLI and desktop observers to attach to one session with one write authority. A stale client cannot overwrite newer mode, checklist or approval state.

**Acceptance result.** Submit competing requests and observe a deterministic revision conflict. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to submit competing requests and observe a deterministic revision conflict.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to submit competing requests and observe a deterministic revision conflict.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts concurrent clients. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Allow CLI and desktop observers to attach to one session with one write authority. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A stale client cannot overwrite newer mode, checklist or approval state. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Submit competing requests and observe a deterministic revision conflict. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 25.10 Clean shutdown

**Required behavior.** Stop accepting new work, cancel foreground runners and flush the journal. Pending approvals and interrupted operations remain visible next time.

**Acceptance result.** Close the host with a turn running and recover the recorded disposition. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to close the host with a turn running and recover the recorded disposition.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to close the host with a turn running and recover the recorded disposition.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts clean shutdown. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Stop accepting new work, cancel foreground runners and flush the journal. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Pending approvals and interrupted operations remain visible next time. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Close the host with a turn running and recover the recorded disposition. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.

## 26. Delegation, coordination and Git

Make a single same-wave API exchange the first delegation milestone. Use two named workers, one repository and two clean worktrees. Compare the host journal, Git refs and user-visible transcript at the end. The owner publishes evidence and the consumer continues against the reviewed local revision.


### 26.1 Task lifecycle

**Required behavior.** Integrate the task model and persist stable task IDs, attempt IDs and leases. A retry changes the attempt identity and retains the task identity.

**Acceptance result.** Resume once after interruption without a duplicate budget reservation. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to resume once after interruption without a duplicate budget reservation.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to resume once after interruption without a duplicate budget reservation.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts task lifecycle. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Integrate the task model and persist stable task IDs, attempt IDs and leases. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A retry changes the attempt identity and retains the task identity. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Resume once after interruption without a duplicate budget reservation. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.2 Admission scheduler

**Required behavior.** Reserve task cost and concurrency before dispatch. Waiting tasks release execution slots but retain their remaining budget.

**Acceptance result.** Queue an owner behind blocked consumers and verify it can run. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to queue an owner behind blocked consumers and verify it can run.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to queue an owner behind blocked consumers and verify it can run.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts admission scheduler. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Reserve task cost and concurrency before dispatch. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Waiting tasks release execution slots but retain their remaining budget. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Queue an owner behind blocked consumers and verify it can run. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.3 Role policy

**Required behavior.** Intersect session, workspace and role permissions before constructing a child tool set. Repository rules cannot elevate permissions or provider access.

**Acceptance result.** Start an explore child and verify that writes and shell calls are refused. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to start an explore child and verify that writes and shell calls are refused.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to start an explore child and verify that writes and shell calls are refused.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts role policy. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Intersect session, workspace and role permissions before constructing a child tool set. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Repository rules cannot elevate permissions or provider access. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Start an explore child and verify that writes and shell calls are refused. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.4 Mailbox broker

**Required behavior.** Bind sender and recipient to a session, correlate requests and replies, and limit queue occupancy. A reply is evidence and carries no approval authority.

**Acceptance result.** Reject spoofed, unknown and cross-session recipients without revealing their state. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to reject spoofed, unknown and cross-session recipients without revealing their state.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to reject spoofed, unknown and cross-session recipients without revealing their state.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts mailbox broker. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Bind sender and recipient to a session, correlate requests and replies, and limit queue occupancy. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A reply is evidence and carries no approval authority. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Reject spoofed, unknown and cross-session recipients without revealing their state. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.5 Worker transport

**Required behavior.** Move versioned framed messages through an inherited host-owned endpoint. Validate lengths and version before reading the payload and prevent shell inheritance.

**Acceptance result.** Exercise split frames, malformed frames, abandonment and disconnect without an unbounded allocation. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to exercise split frames, malformed frames, abandonment and disconnect without an unbounded allocation.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to exercise split frames, malformed frames, abandonment and disconnect without an unbounded allocation.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts worker transport. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Move versioned framed messages through an inherited host-owned endpoint. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Validate lengths and version before reading the payload and prevent shell inheritance. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Exercise split frames, malformed frames, abandonment and disconnect without an unbounded allocation. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.6 Message delivery

**Required behavior.** Journal acceptance, queueing and consumption independently of connection lifetime. A stable message ID survives retries and a worker does not consume old history again.

**Acceptance result.** Recover after the sender disconnects before an acknowledgement. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to recover after the sender disconnects before an acknowledgement.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to recover after the sender disconnects before an acknowledgement.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts message delivery. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Journal acceptance, queueing and consumption independently of connection lifetime. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | A stable message ID survives retries and a worker does not consume old history again. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Recover after the sender disconnects before an acknowledgement. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.7 Dependency waits

**Required behavior.** Check a wait-for graph before parking the consumer and set a deadline. Timeout or owner termination wakes the consumer with a precise outcome.

**Acceptance result.** Test self-wait, indirect cycle and pending owner retry. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to test self-wait, indirect cycle and pending owner retry.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to test self-wait, indirect cycle and pending owner retry.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts dependency waits. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Check a wait-for graph before parking the consumer and set a deadline. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Timeout or owner termination wakes the consumer with a precise outcome. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Test self-wait, indirect cycle and pending owner retry. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.8 Task worktree leases

**Required behavior.** Pin base commits and create task branch and worktree through the trusted Git service. The parent index, dirty files and untracked files are outside the lease.

**Acceptance result.** Inject interruption after ref creation and before worktree creation. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to inject interruption after ref creation and before worktree creation.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to inject interruption after ref creation and before worktree creation.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts task worktree leases. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Pin base commits and create task branch and worktree through the trusted Git service. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | The parent index, dirty files and untracked files are outside the lease. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Inject interruption after ref creation and before worktree creation. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.9 Selective checkpoint

**Required behavior.** Build a checkpoint from explicitly selected workspace paths through an isolated index. Unselected staged, ignored and untracked files remain private to the parent checkout.

**Acceptance result.** Compare the checkpoint tree with the caller tip and assert only selected paths differ. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to compare the checkpoint tree with the caller tip and assert only selected paths differ.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to compare the checkpoint tree with the caller tip and assert only selected paths differ.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts selective checkpoint. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Build a checkpoint from explicitly selected workspace paths through an isolated index. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Unselected staged, ignored and untracked files remain private to the parent checkout. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Compare the checkpoint tree with the caller tip and assert only selected paths differ. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.10 Pinned dependency apply

**Required behavior.** Verify full object ID and owner checkpoint before preparing the consumer candidate. An operation ID maps to the resulting candidate commit, including when cherry-pick changes the SHA.

**Acceptance result.** Retry after the ref moves and verify that the change appears once. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to retry after the ref moves and verify that the change appears once.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to retry after the ref moves and verify that the change appears once.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts pinned dependency apply. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Verify full object ID and owner checkpoint before preparing the consumer candidate. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | An operation ID maps to the resulting candidate commit, including when cherry-pick changes the SHA. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Retry after the ref moves and verify that the change appears once. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.11 Fresh review

**Required behavior.** Review immutable base and head SHAs with line anchors and evidence. Old findings remain readable and carry their original revision.

**Acceptance result.** Advance the child head and require a new review against it. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to advance the child head and require a new review against it.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to advance the child head and require a new review against it.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts fresh review. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Review immutable base and head SHAs with line anchors and evidence. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Old findings remain readable and carry their original revision. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Advance the child head and require a new review against it. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.12 Local promotion

**Required behavior.** Bind approval to candidate, target and ordered inputs, then revalidate before promotion. Dirty or moved checkouts and conflicts retain the candidate for inspection.

**Acceptance result.** Race two promotions and verify one successful compare-and-swap. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to race two promotions and verify one successful compare-and-swap.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to race two promotions and verify one successful compare-and-swap.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts local promotion. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Bind approval to candidate, target and ordered inputs, then revalidate before promotion. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Dirty or moved checkouts and conflicts retain the candidate for inspection. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Race two promotions and verify one successful compare-and-swap. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.13 Cleanup

**Required behavior.** Expire only clean inactive leases after retention and retain unmerged task refs. Disposal is explicit for an unintegrated branch.

**Acceptance result.** Test a dirty abandoned worktree and an unresolved integration candidate. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to test a dirty abandoned worktree and an unresolved integration candidate.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to test a dirty abandoned worktree and an unresolved integration candidate.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts cleanup. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Expire only clean inactive leases after retention and retain unmerged task refs. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Disposal is explicit for an unintegrated branch. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Test a dirty abandoned worktree and an unresolved integration candidate. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 26.14 Checklist

**Required behavior.** Persist the existing revision-checked list and project it into client views. Task outcome links do not implicitly approve Git integration.

**Acceptance result.** Restore a list with reorders and blocked items after reconnect. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to restore a list with reorders and blocked items after reconnect.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to restore a list with reorders and blocked items after reconnect.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts checklist. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Persist the existing revision-checked list and project it into client views. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Task outcome links do not implicitly approve Git integration. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Restore a list with reorders and blocked items after reconnect. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.

## 27. Workspace understanding and editing

Keep editing anchored to verified content. Separate indexing, presentation and authority. Search hits, editor buffers and diagnostic rows can describe different versions of a path. Every feature in this section carries enough provenance to resolve that ambiguity before an edit reaches the filesystem.


### 27.1 File inventory

**Required behavior.** Index workspace-relative paths with the same ignore and boundary policy as read. Untrusted symbolic links and external roots stay outside default search scope.

**Acceptance result.** Create duplicate basenames and a path with spaces and verify deterministic picker results. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to create duplicate basenames and a path with spaces and verify deterministic picker results.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to create duplicate basenames and a path with spaces and verify deterministic picker results.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts file inventory. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Index workspace-relative paths with the same ignore and boundary policy as read. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Untrusted symbolic links and external roots stay outside default search scope. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Create duplicate basenames and a path with spaces and verify deterministic picker results. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 27.2 Incremental indexing

**Required behavior.** Update file and symbol indexes after edits, rename and filesystem changes. Watcher overflow triggers a bounded rescan and keeps stale state explicit.

**Acceptance result.** Apply a bulk rename and compare the recovered index with a fresh scan. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to apply a bulk rename and compare the recovered index with a fresh scan.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to apply a bulk rename and compare the recovered index with a fresh scan.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts incremental indexing. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Update file and symbol indexes after edits, rename and filesystem changes. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Watcher overflow triggers a bounded rescan and keeps stale state explicit. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Apply a bulk rename and compare the recovered index with a fresh scan. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.


### 27.3 Workspace orientation

**Required behavior.** Build a compact inventory of entry points, tests, build commands and language boundaries. Each observation carries a source and an index revision.

**Acceptance result.** Change a manifest and verify the orientation map refreshes without rereading the whole repo. Capture the returned state and the relevant external evidence together so a reviewer can trace the outcome to the fixture that produced it.

**Implementation handoff.** The owner identifies the existing crate and normal call site before introducing an interface. Include the accepted inputs, returned fields, authority checks and state transitions in the first implementation review. Expose rejection reasons through typed results so clients can display the next available action. Add a feature-specific fixture before merging the client wiring.

**Verification cases**

1. **First use.** A clean fixture contains only the minimum required state. Run the operation through its normal entry point. Inspect the immediate response and the committed state. Verify that the result remains available to the same caller on a second read. For this feature the reference assertion is to change a manifest and verify the orientation map refreshes without rereading the whole repo.

2. **Invalid input.** Change one required input while keeping the remaining fixture valid. Capture state before submission. Assert a typed error with a field or operation identifier. Compare state after rejection with the baseline and verify that the caller can correct the request.

3. **Duplicate submission.** Submit the same request twice, including a retry after the first response is deliberately dropped. Keep request and result identifiers stable where the operation has side effects. Verify that a different request with the same key returns a conflict where keys are supported.

4. **Concurrent observation.** Attach a second observer before starting the operation. Pause it between related updates, then reconnect at its saved position. Verify that the observer sees a coherent result with ordered evidence. Record whether it resumed from a cursor or had to request a fresh snapshot.

5. **Cancellation.** Hold the operation at its first externally visible boundary using a test barrier. Request cancellation from the owning session. Record whether the operation had already committed. Keep completed effects visible and prevent unfinished effects from being reported as complete.

6. **Interruption and recovery.** Stop the owning process after the first recorded state transition and before the final response. Reopen the same fixture. Reconcile the observed state before permitting a retry. Compare identifiers, resource ownership and the terminal disposition with the uninterrupted reference run.

7. **Resource limit.** Repeat with an intentionally small configured resource or payload budget. Include a fixture that fits exactly at the documented boundary. Verify the boundary case succeeds and the excess is rejected, paginated or truncated according to the contract. Include the applied limit in the result.

8. **Client parity.** Exercise the same fixture through a scriptable adapter and the relevant user-facing client. Capture results before presentation formatting. Compare identifiers, outcome and evidence across clients. Confirm that an unavailable capability is described consistently in both projections.

9. **Release evidence.** Run the fixture twice in a clean workspace and then on a supported second platform when platform behavior matters. Record command, revision, platform, expected result, actual result and limitations. Keep flaky or skipped cases visible in the release report. For this feature the reference assertion is to change a manifest and verify the orientation map refreshes without rereading the whole repo.

**Completion evidence.** Provide the fixture, invocation, observed result and an explanation of any platform dependency. Link the implementation and tests from the checklist. A partial slice can close its own item once it is exercised through the supported entry point. Leave the end-to-end gate open until the acceptance result above is reproducible.

**Implementation review packet**

| Review item | Evidence to provide |
|---|---|
| Entry point | Name the client command, public method or event that starts workspace orientation. Include the fixture inputs and the expected response in the test. |
| Contract | Capture a passing trace for this requirement. Build a compact inventory of entry points, tests, build commands and language boundaries. Identify the code that owns each mutation and the state that remains available after it. |
| Invariant | Each observation carries a source and an index revision. Exercise the invariant in a negative test with all unrelated options held constant. Include a snapshot or assertion that shows the constrained state. |
| Compatibility | Verify an existing caller can still use the baseline flow. Introduce an explicit capability, schema version or opt-in when the new behavior needs client cooperation. |
| Failure evidence | Preserve enough context to tell whether the operation was rejected, partially progressed or completed. Use IDs and a concise reason so users can locate the relevant result without reading debug logs. |
| Resource evidence | Record the bounded resource at the component that owns it. If the result spans provider, worker and client, record which component generated the count and what was excluded. |
| Review artifact | Change a manifest and verify the orientation map refreshes without rereading the whole repo. Capture the exact inputs, relevant configuration and observed output. A reviewer should be able to rerun the check with a local fixture and compare the same state. |

**Implementation order.** Pin the contract in a scripted test. Add the smallest core path that exercises it, then add client presentation and restart handling where applicable. When an earlier subsystem is required, record the missing interface and its owner in the checklist. Keep the later gate open until the complete path can be tested without substituting an unrelated mock for the dependency.

### 27.4 Versioned LSP documents

**Contract.** Use monotonic document versions per server and workspace; send open/change/close notifications only for tracked documents.

**Boundary.** Reject diagnostics for a closed document and label versionless diagnostics as unverified.

**Acceptance.** Delay a diagnostic until after a second edit and verify the stale row cannot authorize a patch.

### 27.5 Symbol and reference queries

**Contract.** Return qualified names, kinds, ranges, workspace paths and snapshot IDs; paginate deterministic results.

**Boundary.** Fallback to a text match where a grammar or language server is unavailable.

**Acceptance.** Find the same symbol name in two packages and verify each result opens the intended file.

### 27.6 Selective rereads

**Contract.** Expose fresh, unchanged and changed-range responses based on file content and previous reads.

**Boundary.** Search excerpts and truncated rows cannot substitute for a complete read.

**Acceptance.** Change one line externally and verify only reviewed lines become editable.

### 27.7 Patch previews

**Contract.** Project incoming patches against the declared base version before touching disk.

**Boundary.** A streaming preview is provisional and can be invalidated by parser errors or version drift.

**Acceptance.** Split a patch across transport chunks and compare the final preview with the applied diff.

### 27.8 Crash-safe edit transactions

**Contract.** Journal old and intended content IDs, affected paths and an operation ID before the first file replacement.

**Boundary.** Stop and surface a conflict when actual content matches neither version.

**Acceptance.** Inject interruption after each file write and inspect recovery against user edits.

### 27.9 Selective undo

**Contract.** List changed files and restore selected revisions through the same protection checks as edits.

**Boundary.** A later user edit blocks automatic restoration for that file.

**Acceptance.** Undo two of three changes and verify unselected and externally modified files survive.

### 27.10 Formatter integration

**Contract.** Use configured formatter commands and preview formatter changes with fresh tags.

**Boundary.** Preserve agent edits and expose formatter failure separately from test failure.

**Acceptance.** Exercise formatting, no-op, failure and cancellation with a local fixture.

### 27.11 Binary and large inputs

**Contract.** Recognize supported encodings and attachment types before rendering or indexing.

**Boundary.** Bound reads and return typed limits with an available narrower selector.

**Acceptance.** Include invalid UTF-8, an oversized single line and an ignored generated file.

### 27.12 Monorepo project discovery

**Contract.** Identify package roots, dependency edges and available task commands from declared manifests.

**Boundary.** Cache results per manifest snapshot and allow explicit workspace overrides.

**Acceptance.** Change one subpackage manifest and verify only dependent inventory entries refresh.

## 28. Providers, context and cost

### 28.1 Provider configuration

**Contract.** Store model IDs, supported controls, endpoint rules and credential references separately.

**Boundary.** Resolve config precedence without echoing secrets; only explicit probes spend provider usage.

**Acceptance.** Test malformed config and a model that does not implement an optional control.

### 28.2 Streaming transport

**Contract.** Decode incremental frames into stable response, tool, summary and usage events.

**Boundary.** Reject unfinished tool arguments and bound malformed or oversized frames.

**Acceptance.** Replay fixtures split across byte boundaries and verify the same terminal event.

### 28.3 Retry and fallbacks

**Contract.** Classify rate limits, connection failures, cancellation and provider errors with distinct outcomes.

**Boundary.** Honor deadlines and permitted routing choices; retain committed tool effects across attempts.

**Acceptance.** Disconnect after a tool result and assert it is not executed twice.

*Status (2026-12-02):* `mc_settings::RetryPolicy` retries HTTP 408, 429 and 5xx, and, when
`retry_on_network_errors` is on, timeouts and connection errors, with exponential backoff, optional jitter and
`Retry-After` (capped by `max_retry_after_ms`). Each provider can override the global policy. Every wait emits
`AgentEvent::Retrying`. Open: model fallbacks, deadlines and the disconnect-after-tool-result acceptance fixture.

### 28.4 Model changes

**Contract.** Preserve user-visible history, tool results and accumulated usage when a model changes between turns.

**Boundary.** Keep old opaque blocks restricted to their originating replay scope.

**Acceptance.** Switch between adapter types after a tool turn and inspect the next request.

### 28.5 Public reasoning summaries

**Contract.** Show waiting, thinking, responding and tool activity with separate summary display.

**Boundary.** Export only provider-designated summary text and report reasoning usage without double counting.

**Acceptance.** Interleave hidden and public events and verify both terminal and JSONL projections.

### 28.6 Context allocation

**Contract.** Reserve capacity for instructions, recent turns, required tool pairs and the next response.

**Boundary.** Expose shortages before dispatch and preserve references when eliding large results.

**Acceptance.** Use a low-context fixture and verify important tool pairs stay together.

### 28.7 Compaction and recall

**Contract.** Record a compact summary with evidence handles and the original transcript range.

**Boundary.** Invalidate editable evidence removed from the live context and retain required opaque data separately.

**Acceptance.** Compact past a read and verify that an edit requests fresh source evidence.

### 28.8 Instructions and skills

**Contract.** Resolve layered project instructions, imports and explicitly selected skills with provenance.

**Boundary.** Reject cyclic imports and guard nested instruction discovery by workspace policy.

**Acceptance.** Test deterministic precedence on a monorepo with sibling instruction files.

### 28.9 Project knowledge

**Contract.** Store scoped notes with source, revision, author and expiry policy.

**Boundary.** A shared note does not grant permission or inherit unseen file access.

**Acceptance.** Expire a stale note and verify the transcript still identifies the evidence it used.

### 28.10 Usage and budget

**Contract.** Track spend and usage per request, attempt, worker and completed task.

**Boundary.** Keep estimates distinct from billed values and fail explicitly when a required price is unknown.

**Acceptance.** Reconcile cache and reasoning counters after a model switch and delegated retry.

## 29. Execution, policy and integrations

### 29.1 Action approvals

**Contract.** Bind grants to the canonical action, workspace, permissions, revision and expiry.

**Boundary.** Reject a stale grant before dispatch and retain a usable audit trail.

**Acceptance.** Modify one parameter after approval and verify a fresh decision is required.

*Status (2026-12-03):* command approvals carry the model's stated reason (`run.why` → `reason`) and can be edited
and remembered per session or project. Network approvals (`ApprovalKind::Network`) are decided by the sandbox and
remembered in its grants; the sandbox writes an audit log of host, port and verdict. Grant binding to revision and
expiry is open.

### 29.2 Process isolation

**Contract.** Enforce workspace and process boundaries for generic development jobs.

**Boundary.** Report each available platform guarantee and withhold child shell execution when its required isolation is unavailable.

**Acceptance.** Use benign fixtures for permitted reads, denied paths and descendant cleanup.

*Status (2026-12-03):* see §19.3. The `run` tool runs inside `mc-sandbox` in sandboxed mode and reports `jailed` or
`rules_only` honestly; ignored integration tests cover allowed and denied hosts, the metadata address, direct
connections, `git status`, a cargo fetch and host loopback on Windows. Open: non-admin Windows, Linux and macOS
runs, loopback port blocking, sandboxing goal-mode verify, and descendant-cleanup fixtures.

### 29.3 Build environment

**Contract.** Supply task-local targets and an explicit environment allowlist with an optional shared compiler cache.

**Boundary.** Keep provider credentials, unrelated user variables and mailbox endpoints out of build subprocesses.

**Acceptance.** Check an isolated child's environment and compare matched cold and warm build workloads.

### 29.4 Output artifacts

**Contract.** Store bounded output locally with stable handles and page offsets.

**Boundary.** Indicate truncation and expire artifacts according to session policy.

**Acceptance.** Run a verbose fixture with long and short rows and verify both memory cap and retained tail.

### 29.5 Job control

**Contract.** Expose foreground and background jobs with owner, deadline, output cursor and termination state.

**Boundary.** Closing a terminal view cannot silently change the job ownership policy.

**Acceptance.** Cancel a process with descendants and confirm a terminal outcome and cleanup.

### 29.6 Verification runner

**Contract.** Run configured build, lint and test checks with explicit project root and duration limits.

**Boundary.** Keep pass, fail, skipped and unverified results distinct.

**Acceptance.** Run multiple checks with one timeout and verify the candidate carries an incomplete result.

### 29.7 Diagnostic provenance

**Contract.** Tie displayed compiler lines to matching file content and capture the exact visible bytes.

**Boundary.** Bare locations and stale or truncated text cannot grant full-line visibility.

**Acceptance.** Use matching, changed and truncated rows in one fixture.

### 29.8 MCP client

**Contract.** Discover configured tools and resources with provenance, timeouts and permission checks.

**Boundary.** Server data does not modify client authority or authorize another tool.

**Acceptance.** Test a changed schema and declined elicitation without invoking the requested operation.

### 29.9 ACP host

**Contract.** Support editor prompt, cancellation, permissions, modes and ordered events over versioned stdio.

**Boundary.** Keep diagnostics separate from protocol output and preserve tool results across reconnect.

**Acceptance.** Drive a fake editor client through cancel and resume and validate events.

### 29.10 Automation hooks

**Contract.** Run explicitly configured development hooks with declared inputs and a bounded runtime.

**Boundary.** Repository content cannot grant new hook permissions.

**Acceptance.** Run passing, denying and timed-out fixtures and inspect how each affects the turn.

### 29.11 Attachment pipeline

**Contract.** Resolve text, images and allowed editor buffers into typed bounded inputs.

**Boundary.** Report unsupported types and unavailable media capability before submitting a turn.

**Acceptance.** Attach one saved file and one unsaved buffer and verify each version is labelled.

## 30. Clients, quality and release

### 30.1 Terminal composer

**Contract.** Support slash commands, mentions, draft navigation, Unicode and paths containing spaces.

**Boundary.** Keep menu selection independent of prompt submission and preserve the draft on errors.

**Acceptance.** Complete a path while editing mid-line, dismiss suggestions and submit exactly once.

### 30.2 Terminal lifecycle

**Contract.** Restore terminal state on successful exit, interruption and partial initialization failure.

**Boundary.** A narrow terminal must still provide input, status and a route to exit.

**Acceptance.** Exercise rendering at small sizes and run a real terminal smoke test on each platform.

### 30.3 Desktop connection

**Contract.** Consume ordered shared host events in GPUI and resume from an acknowledged cursor.

**Boundary.** Keep mock data visibly separate from live session and approval state.

**Acceptance.** Reconnect a window during a tool call and compare the state with headless replay.

### 30.4 Workflow controls

**Contract.** Show Plan or Build and the current model throughout the session.

**Boundary.** Apply changes at a safe boundary and enforce Plan restrictions in the dispatcher.

**Acceptance.** Switch mode during an active turn and verify mutations remain blocked until the transition.

### 30.5 Diff review

**Contract.** Show base, head, candidate, checks and approval scope on a unified review screen.

**Boundary.** Invalidate approval when any pinned input changes and retain historical findings.

**Acceptance.** Advance the target and verify the review can refresh without losing previous evidence.

### 30.6 Accessibility

**Contract.** Provide keyboard navigation, labelled focus, readable contrast and text status.

**Boundary.** Color and glyph shapes are supplementary to readable state.

**Acceptance.** Complete prompt, approval, review and exit workflows without color or mouse input.

### 30.7 Diagnostics and support

**Contract.** Report version, config sources, workspace and verified runtime capabilities.

**Boundary.** Exclude secrets and provider-private reasoning from optional support bundles.

**Acceptance.** Simulate provider, journal and job errors and inspect the exported bundle.

### 30.8 Deterministic benchmarks

**Contract.** Run versioned tasks against scripted providers and fixture repositories.

**Boundary.** Score correct outcomes and verification before comparing cost.

**Acceptance.** Repeat the same suite from clean state and compare result manifests.

### 30.9 Live evaluation

**Contract.** Measure successful tasks, tokens, cost, wall time, retries and interventions across selected providers.

**Boundary.** Compare matched inputs and distinguish unknown usage from zero usage.

**Acceptance.** Publish a repeatable matrix and record outcome counts before reporting savings.

### 30.10 Build performance

**Contract.** Measure queue, dependency, compile, link and test times with isolated target directories.

**Boundary.** Record cache warmness and use matched dependencies when comparing sccache and plain Cargo.

**Acceptance.** Run repeated cold and warm workloads and report dispersion as well as median.

### 30.11 Packaging and updates

**Contract.** Produce platform-specific packages with build revision, checksums and supported schema versions.

**Boundary.** Failed upgrades preserve old sessions and provide a usable recovery path.

**Acceptance.** Install, upgrade, open a saved session and exercise rollback in an isolated fixture.

### 30.12 Release gates

**Contract.** Require formatting, lint, unit and integration tests plus platform-specific smoke evidence.

**Boundary.** Track skipped capabilities and fixtures as explicit release exclusions.

**Acceptance.** Rebuild a release candidate from its tag and compare the documented capabilities.


## 31. Delivery order and repository shape

1. Deliver restartable sessions and stable runtime events, then connect the checklist and terminal controls.
2. Connect the existing in-process mailbox and integrate the task lifecycle, Git leases and review.
3. Introduce verified worker isolation, durable pipe delivery and same-wave dependency handoffs.
4. Build language and context integration, then bring the desktop and editor adapters onto the same runtime.
5. Publish reproducible evaluations and platform support evidence before packaging a release.

The inventory at this planning baseline is 149 tracked Rust files under `crates/`, including tests.
As the runtime grows, split it by ownership and testability: journal transactions, migrations, transcript
projection, provider decoders, worker transports, platform isolation, Git reconciliation and client widgets
each have independently testable responsibilities. Put platform-specific implementations behind shared
contracts and keep protocol and failure-injection fixtures beside the integration tests. Judge progress by
working features, verification coverage and cost per completed task.

Mailbox and checklist libraries already exist. The next integration gate is one end-to-end session in which a
worker asks a sibling for an API, receives a verified local commit, applies it through the host and tests against
it. Record the source checkpoint, operation ID and resulting consumer commit. A cherry-pick changes object
identity, so recovery uses the recorded operation and resulting commit to prevent a second application.

For portable acceptance, use local fixture repositories and a scripted provider. Run live provider and real
terminal checks as separate evidence. Keep the checked-in fixture manifest free of credentials and private traces.
