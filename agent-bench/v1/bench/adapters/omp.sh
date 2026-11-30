#!/usr/bin/env bash
# Adapter: Oh My Pi (omp) — https://omp.sh
# Contract (all adapters): cwd = $BENCH_WORKDIR; read the task from $BENCH_PROMPT_FILE;
# talk to the model ONLY via $BENCH_BASE_URL (the meter proxy, OpenAI- and Anthropic-compatible
# paths are forwarded) with key $BENCH_API_KEY and model $BENCH_MODEL. Optionally write the agent's
# own usage numbers to $BENCH_OUT_DIR/agent-usage.json. `--version` prints the agent version.
set -euo pipefail
OMP="${OMP_BIN:-$(command -v omp || echo "$HOME/.bun/bin/omp")}"
if [[ "${1:-}" == "--version" ]]; then "$OMP" --version; exit 0; fi

# Isolated agent dir: no user skills/memory/extensions, only the metered provider.
AGENT_DIR="$(mktemp -d)"
trap 'rm -rf "$AGENT_DIR"' EXIT
cat > "$AGENT_DIR/models.yml" <<YML
providers:
  bench:
    baseUrl: ${BENCH_BASE_URL}/v1
    apiKey: BENCH_API_KEY
    api: openai-completions
    models:
      - id: ${BENCH_MODEL}
        name: ${BENCH_MODEL}
        supportsTools: true
        contextWindow: ${BENCH_CONTEXT_WINDOW:-128000}
        maxTokens: ${BENCH_MAX_TOKENS:-16384}
YML
export PI_CODING_AGENT_DIR="$AGENT_DIR"

status=0
"$OMP" -p --mode json --no-session --offline --no-extensions --no-skills --no-rules \
  --model "bench/${BENCH_MODEL}" --smol "bench/${BENCH_MODEL}" --slow "bench/${BENCH_MODEL}" --plan "bench/${BENCH_MODEL}" \
  ${BENCH_THINKING:+--thinking "$BENCH_THINKING"} \
  "$(cat "$BENCH_PROMPT_FILE")" > "$BENCH_OUT_DIR/omp-events.jsonl" || status=$?

# omp's own token accounting (summed over assistant messages), for cross-checking the meter.
bun -e '
const lines = require("fs").readFileSync(process.argv[1], "utf8").split("\n").filter(Boolean);
const seen = new Set(); const t = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, messages: 0 };
for (const l of lines) {
  let e; try { e = JSON.parse(l); } catch { continue; }
  const m = e.message ?? e.data?.message;
  if (e.type !== "message_end" || !m || m.role !== "assistant" || !m.usage) continue;
  const u = m.usage; t.messages++;
  t.input += u.input ?? 0; t.output += u.output ?? 0; t.cacheRead += u.cacheRead ?? 0; t.cacheWrite += u.cacheWrite ?? 0;
}
require("fs").writeFileSync(process.argv[2], JSON.stringify(t, null, 2));
' "$BENCH_OUT_DIR/omp-events.jsonl" "$BENCH_OUT_DIR/agent-usage.json" || true
exit $status
