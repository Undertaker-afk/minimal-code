<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img alt="minimal code" src="assets/logo-light.svg" width="680">
  </picture>
</p>

<p align="center">
  <b>A coding agent that spends the fewest tokens per finished task.</b><br>
  Rust · GPUI · edits by line coordinates instead of quoting old code
</p>

<p align="center">
  <a href="TODO.md"><img alt="status: early development" src="https://img.shields.io/badge/status-early%20development-000000?style=flat-square"></a>
  <img alt="Rust" src="https://img.shields.io/badge/rust-000000?style=flat-square&logo=rust&logoColor=white">
  <img alt="UI: GPUI" src="https://img.shields.io/badge/ui-GPUI-000000?style=flat-square">
  <a href="#license"><img alt="license: MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-000000?style=flat-square"></a>
</p>

---

Most coding agents spend their tokens on mechanics, not on thinking. They re-quote old code to change it, re-read whole files to get fresh line numbers, echo back what the model just wrote, and pay for every malformed edit with another full round trip.

**minimal code** treats tokens, round trips and seconds as the product. Every tool, prompt and result format is designed — and measured — to cost as little as possible without giving up reliability.

## Desktop frontend

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/frontend-dark.png">
  <img alt="Desktop chat with the review panel for file changes beside it" src="assets/frontend-light.png">
</picture>

The screenshots show the sample chat available with `--mock`.

## Try it

The workspace builds with stable Rust. The command-line agent `mc` does not link GPUI.

```sh
cargo run -p mc-cli -- --model <id> -p "Summarize README.md"     # one task
cargo run -p mc-cli -- --model <id> -i                           # interactive
cargo run -p mc-cli -- --model <id> --tui                        # terminal UI
cargo run -p mc-frontend -- --mock                               # desktop app with sample chats
```

Models and providers come from [`models.toml`](models.toml). Put keys in a git-ignored `models.local.toml` next to
it, or use `auth = "none"` for a provider that needs no key. Shell commands are off in the CLI unless you allow each
one with `--allow-run "<command>"`. See [CLI, TUI and GPUI](docs/cli-tui-gpui.md) and
[Models and configuration](docs/models-config.md).

## What works today

- **Line-anchored editing.** `read`, `search`, `edit`, `write`, tree-sitter outlines and `run`, with file versions,
  seen-line checks, rollback on failure, and diffs you can undo per call or per file.
- **Three front-ends over one core:** the `mc` CLI (plain text or JSONL), a Ratatui terminal UI and the GPUI desktop
  app, all on the same `mc-runtime` session.
- **Providers.** Anthropic Messages, OpenAI Responses, OpenAI-compatible endpoints and Ollama; several providers at
  once, models picked as `provider/model`, optional model discovery from `/models` with Models.dev metadata, and
  keyless providers.
- **Retries** with backoff, jitter and `Retry-After`, configurable globally and per provider
  ([retry settings](docs/retry-settings.md)).
- **Approvals.** Commands show the model's reason and can be edited and remembered for the session or the project.
- **Optional sandbox.** In sandboxed mode `run` executes inside an OS sandbox, and the sandbox itself allows, denies
  or asks about each new network host. The status says honestly whether commands are jailed
  ([sandbox](docs/sandbox.md)).
- **Sessions.** Plan and Build modes, steering, a follow-up queue, resume, a task list, questions, goal mode,
  subagents in their own worktrees, and chats stored in SQLite with full-text search.

What is missing or only partly done is tracked item by item in [TODO.md](TODO.md).

## The idea in one screen

The model reads a file. One tag per file names the version it saw; every line gets a bare number.

```text
[src/engine/apply.rs#7C1E]
120:	fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> {
121:		let base = self.base_lines();
122:		let ops = normalize(ops);
```

It edits by pointing at lines. It never re-types old code, never sends context rows, and can change any number of places — in any number of files — in one call.

```text
[src/engine/apply.rs#7C1E]
PUT 121.=122:
+		let base = self.base_lines()?;
+		let ops = normalize(ops)?;
CUT 140.=143
```

The result carries a fresh tag and fresh numbers for the changed region only — nothing the model already knows is echoed back, and no re-read is needed before the next edit.

```text
[src/engine/apply.rs#9F3E] ok
120:	fn apply_ops(&mut self, ops: &[Op]) -> Result<(), EditError> {
121:		let base = self.base_lines()?;
122:		let ops = normalize(ops)?;
123:		for op in ops.iter().rev() {
```

Verification lives in the harness, not in the context window: it keeps the exact version the model saw, knows which lines were actually shown, refuses edits to unseen or changed lines, and safely remaps line numbers across the model's own edits.

## Early numbers

Prototype benchmark: 7 models × 4 edit formats × 18 tasks = 504 episodes. Each task required a byte-exact result, and each model got one error-feedback retry.

| Edit format | Final success | First try | Median output tokens / edit |
|---|---:|---:|---:|
| **Line-anchored patch (this project)** | **98.4 %** | **96.0 %** | **49** |
| `str_replace` (Claude Code style) | 94.4 % | 90.5 % | 121 |
| Line-range JSON | 92.1 % | 94.4 % | 70 |
| `apply_patch` (Codex style) | 89.7 % | 88.9 % | 152 |

What reading costs, per line shown to the model:

| Read format | Extra tokens per line |
|---|---:|
| `120:code` (this project) | +2.0 |
| padded `cat -n` style | +3.3 to +4.1 |
| per-line content hashes | +4.2 |

These are early prototype numbers: Python reference appliers, single-turn tasks, and a small sample per model. Method, caveats and raw data are in [PLAN.md §5](PLAN.md#5-our-measurements) and [`bench/prototype`](bench/prototype/README.md).

## Principles

- **The harness remembers; the model points.** File versions, shown lines, cut text and full command output stay outside the context window. The model sends references.
- **Never replay old text, never echo new text.** Edits are coordinates plus final content. Results are compact previews.
- **Line numbers survive the model's own edits.** Any tag the session issued stays usable when the remap is provably safe.
- **Round trips are the expensive unit.** Many ops and many files go in one call. Search results are edit-ready. Diagnostics come back inside the edit result.
- **Context compounds.** Large files read as outlines, then ranges. Big outputs live behind handles. Nothing is shown twice.
- **The transcript is append-only,** so prompt caching stays hot and preserved reasoning stays valid.
- **Formats are routed per model, by measurement,** with `str_replace` and `apply_patch` as first-class fallbacks.
- **The metric is dollars per finished task,** recorded by a token ledger on every request, tool call and result.

## Architecture

```text
      mc-frontend (GPUI)        mc-tui (Ratatui)        mc-cli → mc (plain text · JSONL)
                     \                 |                 /
                      mc-runtime   sessions · approvals · settings · chat store · goal mode
                          │        mc-settings · mc-db · mc-sandbox · mc-git · mc-review
                          │
                       mc-agent ─────────── mc-llm   Anthropic · OpenAI · OpenAI-compatible · Ollama
              loop · scheduler · guards ── mc-tokens  tokenizers · pricing · ledger
                          │
            mc-tools: read (+ outlines) · search · edit · write · run · ask · plan · task
                          │
   mc-edit ── mc-patch ── mc-store ── mc-syntax ── mc-search ── mc-exec ── mc-fs
   engine     LinePatch   versions    tree-sitter  ripgrep      jobs and  workspace
              parser      seen lines  outlines     crates       output    paths
```

The full list of the 30 crates is in the [crate reference](docs/crates.md). The core crates have no UI dependency. The agent runs headless for benchmarks and CI, and the GPUI app renders streamed edits live. Because an edit names its target lines up front, the UI highlights where it will land before the first new line has even arrived.

## Status

Early development. The core works end to end, but no milestone has passed its acceptance check yet: those checks are
benchmark targets (edit success, tokens and dollars per task) that have not been run against the Rust
implementation.

| Milestone | Built | Not yet |
|---|---|---|
| **M0** Workspace, providers, ledger, CI | done | |
| **M1** Core tools | read · search · edit · write | edit benchmark in CI |
| **M2** Anchors and guards | versions, seen lines, repeat guard, shaped `run` output | remapping across edits, B2 suite |
| **M3** Syntax features | tree-sitter outlines | block ops, registers, moves, LSP |
| **M4** GPUI app | chat, approvals, diff review, undo, settings | streaming edit overlay, daily-driver check |
| **M5** Provider features | streaming for four APIs, retries, model discovery | caching tuning, compaction, freeform tools |
| **M6** Experiments | | all |
| **M7** Subagents and long sessions | subagents in worktrees, resume, goal mode, sandbox | integration with recovery, end-to-end benchmark |
| **M8** Hardening and release | | all |

The full roadmap, with acceptance criteria for each milestone, is in [PLAN.md §14](PLAN.md#14-roadmap--milestones);
the item-by-item state is in [TODO.md](TODO.md).

## Activity

<p align="center">
  <a href="https://gitgraph.tnt-flo.fyi/Undertaker-afk/minimal-code"><img src="https://gitgraph.tnt-flo.fyi/Undertaker-afk/minimal-code.svg" alt="Git graph" width="840"></a>
</p>

## Repository

```text
crates/             the Rust workspace (mc-* crates; mc-frontend is the GPUI app, mc-cli builds `mc`)
docs/               developer guides to the current code
PLAN.md             the design: cost model, oh-my-pi deep dive, tool specs, engine, providers, GPUI, roadmap
TODO.md             implementation checklist with evidence links
models.toml         model and provider catalog
assets/             logo, screenshots and the logo generator — python assets/logo.py --png
bench/prototype/    prototype measurements: token costs and the 504-episode edit benchmark
agent-bench/        end-to-end agent benchmark tasks and adapters
```

Regenerate the logo with:

```sh
python assets/logo.py          # SVG, standard library only
python assets/logo.py --png    # adds PNGs and the social preview (needs Pillow)
```

## Developer documentation

Source-backed guides to the current code, with current and planned features kept separate:

- [Docs index](docs/README.md)
- [Architecture and dependency direction](docs/architecture.md)
- [Crate reference](docs/crates.md)
- [Tools and agent flow](docs/tools-and-agent.md)
- [CLI, TUI and GPUI](docs/cli-tui-gpui.md)
- [Models and configuration](docs/models-config.md)
- [Retry settings](docs/retry-settings.md)
- [Sandbox and network approvals](docs/sandbox.md)
- [Frontend integration](docs/frontend-integration.md)
- [Local Git integration](docs/local-git-integration.md)
- [Vault](docs/vault.md)
- [Build, test and CI](docs/build-test-ci.md)
- [Contributor guide and extension points](docs/contributing.md)

## Acknowledgements

- [oh-my-pi](https://github.com/can1357/oh-my-pi) by Can Bölük. Its hashline edit format, snapshot tags, seen-line tracking and edit benchmark are the foundation this project builds on (MIT).
- [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) and the Zed team, for the UI framework and their lessons on streaming edits.
- Aider, Codex, Claude Code and OpenCode, for years of public prior art on how models edit code.

## Contributing

Issues and design discussion are welcome. Please read [PLAN.md](PLAN.md) first. Changes that affect tokens or reliability should come with numbers from the benchmark.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.

The sample files in `bench/prototype/samples/` come from [oh-my-pi](https://github.com/can1357/oh-my-pi) and remain under its MIT license.
