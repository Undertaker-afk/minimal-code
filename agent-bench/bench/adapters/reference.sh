#!/usr/bin/env bash
# Pseudo-agent: applies the reference solution (solutions/<id>.patch). Uses no model and no tokens.
# Run it to validate the harness: every prompt must PASS. `--model` is ignored (use "none").
set -euo pipefail
if [[ "${1:-}" == "--version" ]]; then echo reference; exit 0; fi
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
id="${BENCH_TASK_ID:-$(basename "$BENCH_OUT_DIR")}"
patch -p1 -s --no-backup-if-mismatch < "$ROOT/solutions/$id.patch"
