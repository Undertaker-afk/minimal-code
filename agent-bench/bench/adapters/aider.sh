#!/usr/bin/env bash
# Adapter: aider (pip install aider-chat). Uses the OpenAI-compatible endpoint.
set -euo pipefail
if [[ "${1:-}" == "--version" ]]; then aider --version; exit 0; fi
export OPENAI_API_BASE="$BENCH_BASE_URL/v1" OPENAI_API_KEY="$BENCH_API_KEY"
aider --model "openai/$BENCH_MODEL" --yes-always --no-auto-commits --no-show-model-warnings \
  --no-check-update --no-analytics --test-cmd "bun test" --auto-test \
  --message-file "$BENCH_PROMPT_FILE" $(git ls-files src tests README.md)
