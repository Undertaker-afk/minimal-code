#!/usr/bin/env bash
# Adapter: minimal-code (`mc`, https://github.com/Undertaker-afk/minimal-code) — headless one-shot mode
#   mc -p "<task>" --json [--model ID] [--models FILE] [--max-usd USD] [--bare] [--allow-run CMD]...
# STATUS: stub, filled in as far as the current CLI allows (PLAN.md §22.3.3). Untested end to end:
# build mc first (`cargo build --release -p mc-cli` in /workspace/minimal-code) or set MC_BIN.
# Endpoint/key: mc reads MC_BASE_URL (".../v1" → chat/completions) and MC_API_KEY; both point at the meter proxy.
set -euo pipefail
MC_REPO="${MC_REPO:-/workspace/minimal-code}"
MC_BIN="${MC_BIN:-$(command -v mc || echo "$MC_REPO/target/release/mc")}"
if [[ "${1:-}" == "--version" ]]; then
  [[ -x "$MC_BIN" ]] && echo "mc $(git -C "$MC_REPO" rev-parse --short HEAD 2>/dev/null || echo '?')" || echo "mc (not built)"
  exit 0
fi
[[ -x "$MC_BIN" ]] || { echo "mc binary not found: $MC_BIN (build it or set MC_BIN)" >&2; exit 127; }

export MC_BASE_URL="$BENCH_BASE_URL/v1" MC_API_KEY="$BENCH_API_KEY" MC_MODEL="$BENCH_MODEL"
# Keep mc from picking up ~/.config/opencode/opencode.json credentials: point HOME at an empty dir.
export HOME="$(mktemp -d)"; trap 'rm -rf "$HOME"' EXIT

# Generate a temporary models.toml (unquoted heredoc, so the variables expand) whose provider
# entry points mc at the meter proxy / mock with the benchmark key.
MC_MODELS="$HOME/models.toml"
cat > "$MC_MODELS" <<EOF
[providers."bench"]
base_url = "${BENCH_BASE_URL}/v1"
api_key = "${BENCH_API_KEY}"

[models."${BENCH_MODEL}"]
provider = "bench"
EOF

status=0
"$MC_BIN" -p "$(cat "$BENCH_PROMPT_FILE")" --json --bare \
  --model "$BENCH_MODEL" --models "${MC_MODELS:-$MC_REPO/models.toml}" \
  ${BENCH_MAX_USD:+--max-usd "$BENCH_MAX_USD"} \
  --allow-run "bun test" \
  > "$BENCH_OUT_DIR/mc-events.jsonl" || status=$?

# mc's own ledger: sum `turn.usage` events (field names per mc-tokens; adjust when the event schema is versioned).
bun -e '
const fs = require("fs");
const t = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0, usd: 0, turns: 0, tools: {} };
for (const l of fs.readFileSync(process.argv[1], "utf8").split("\n")) {
  let e; try { e = JSON.parse(l); } catch { continue; }
  if (e.type === "turn.usage") {
    const u = e.usage ?? {}; t.turns++;
    t.input += u.input ?? u.in ?? u.input_tokens ?? 0; t.output += u.output ?? u.out ?? u.output_tokens ?? 0;
    t.cacheRead += u.cache_read ?? u.cr ?? 0; t.cacheWrite += u.cache_write ?? u.cw ?? 0; t.reasoning += u.reasoning ?? u.think ?? 0;
    t.usd += e.usd ?? 0;
  }
  if (e.type === "item.tool.started") t.tools[e.name] = (t.tools[e.name] ?? 0) + 1;
}
fs.writeFileSync(process.argv[2], JSON.stringify(t, null, 2));
' "$BENCH_OUT_DIR/mc-events.jsonl" "$BENCH_OUT_DIR/agent-usage.json" || true
exit $status
