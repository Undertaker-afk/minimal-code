#!/usr/bin/env bash
# Wrapper: bench/run.sh <agent> <model> [prompts] [extra args]
#   bench/run.sh omp glm-5.3-flash 01,02
#   AGENT=omp MODEL=glm-5.3-flash PROMPTS=all bench/run.sh
set -euo pipefail
cd "$(dirname "$0")/.."
AGENT="${1:-${AGENT:-}}"; MODEL="${2:-${MODEL:-}}"; PROMPTS="${3:-${PROMPTS:-all}}"
shift $(( $# < 3 ? $# : 3 )) || true
if [[ -z "${BENCH_API_KEY:-}" && -n "${BENCH_API_KEY_FILE:-}" ]]; then BENCH_API_KEY="$(cat "$BENCH_API_KEY_FILE")"; export BENCH_API_KEY; fi
exec bun bench/run.ts --agent "$AGENT" --model "$MODEL" --prompts "$PROMPTS" "$@"
