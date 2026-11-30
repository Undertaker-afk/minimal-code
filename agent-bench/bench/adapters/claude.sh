#!/usr/bin/env bash
# Adapter: Claude Code (headless). The gateway must serve the Anthropic Messages API (/v1/messages).
set -euo pipefail
if [[ "${1:-}" == "--version" ]]; then claude --version; exit 0; fi
# Isolated config dir: no user settings/MCP/memory, no claude.ai login — only the metered gateway.
export CLAUDE_CONFIG_DIR="$(mktemp -d)"; trap 'rm -rf "$CLAUDE_CONFIG_DIR"' EXIT
export ANTHROPIC_BASE_URL="$BENCH_BASE_URL" ANTHROPIC_AUTH_TOKEN="$BENCH_API_KEY" ANTHROPIC_API_KEY=""
export ANTHROPIC_MODEL="$BENCH_MODEL" ANTHROPIC_SMALL_FAST_MODEL="$BENCH_MODEL" DISABLE_TELEMETRY=1 DISABLE_AUTOUPDATER=1
claude -p "$(cat "$BENCH_PROMPT_FILE")" --model "$BENCH_MODEL" --output-format json \
  --dangerously-skip-permissions > "$BENCH_OUT_DIR/claude-result.json"
jq '{input: .usage.input_tokens, output: .usage.output_tokens, cacheRead: .usage.cache_read_input_tokens, cacheWrite: .usage.cache_creation_input_tokens, turns: .num_turns}' \
  "$BENCH_OUT_DIR/claude-result.json" > "$BENCH_OUT_DIR/agent-usage.json" 2>/dev/null || true
