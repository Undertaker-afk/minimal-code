# Prototype measurements behind PLAN.md

Python prototypes used to produce the numbers in PLAN.md §5 and Appendices D–G.

- `scripts/bench.py`, `scripts/bench2.py` — read-format / edit-payload / result-shape token costs (tiktoken o200k, cl100k).
- `scripts/bench_tok.py` — prompt_tokens per read format on 7 tnt-flo models (finding: the proxy computes usage with one tokenizer).
- `scripts/bench_edit.py` + `scripts/analyze.py` — 504-episode edit-format benchmark (replace / apply_patch / LinePatch / line-range JSON × 7 models × 18 tasks).
- `scripts/tnt.py` — OpenAI-compatible client. It reads `baseURL`/`apiKey` of provider `tnt-flo` from `~/.config/opencode/opencode.json` at runtime and never prints the key. No secrets are stored in this folder.
- `results/` — raw outputs (`edit_results.jsonl` = one JSON record per episode).
- `samples/` — test files taken from oh-my-pi (https://github.com/can1357/oh-my-pi, MIT License, © Mario Zechner, Can Bölük, Stencil Labs): `text.rs`, `replace.rs` (crates/edit/src), `issue_index.py` (python/robomp/src), `settings.ts` (packages/coding-agent/src/edit).

Run (Python 3.11+, `pip install tiktoken`):

    python -X utf8 scripts/bench.py samples/*.rs samples/*.py samples/*.ts
    python -X utf8 scripts/bench_edit.py results/new.jsonl claude-haiku-5-5,gpt-6-luna all samples/settings.ts
    python -X utf8 scripts/analyze.py results/new.jsonl

Milestone M0 (PLAN.md §14) ports the edit benchmark to the Rust `tm-bench` crate so it runs against the real engine.
