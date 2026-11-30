#!/usr/bin/env bash
# Adapter: OpenAI Codex CLI (npm i -g @openai/codex), custom provider via -c overrides.
set -euo pipefail
if [[ "${1:-}" == "--version" ]]; then codex --version; exit 0; fi
codex exec --skip-git-repo-check --dangerously-bypass-approvals-and-sandbox \
  -c model_provider=bench -c "model=\"$BENCH_MODEL\"" \
  -c "model_providers.bench={name=\"bench\",base_url=\"$BENCH_BASE_URL/v1\",env_key=\"BENCH_API_KEY\",wire_api=\"chat\"}" \
  "$(cat "$BENCH_PROMPT_FILE")"
