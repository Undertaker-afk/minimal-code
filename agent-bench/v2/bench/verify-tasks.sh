#!/usr/bin/env bash
# Harness self-check (0 tokens), Rust edition. For every task NN:
#   base suite green, hidden checks FAIL on base, reference solution applies,
#   and with the solution both the base suite and the hidden checks are green.
# Hidden checks live in checks/NN/ mirroring target/ paths (e.g. checks/03/crates/depot-store/tests/hidden_03.rs).
# Run from the repo root. Uses a shared CARGO_TARGET_DIR to keep rebuilds incremental.
set -uo pipefail
ROOT="$(pwd)"; ok=1
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/agent-bench-v2-target}" CARGO_TERM_COLOR=never
only="${1:-}"
runtests() { (cd "$1" && cargo test --workspace --quiet 2>&1); }
green() { ! grep -qE "test result: FAILED|error(\[E[0-9]+\])?:|could not compile" <<<"$1"; }
for d in "$ROOT"/checks/*/; do
  n=$(basename "$d"); [ -n "$only" ] && [ "$n" != "$only" ] && continue
  t=$(mktemp -d); cp -r "$ROOT/target/." "$t/"; rm -rf "$t/target"
  out=$(runtests "$t"); green "$out" && base=green || base=RED
  cp -r "$d." "$t/"; out=$(runtests "$t"); green "$out" && hb=PASS || { grep -q "could not compile" <<<"$out" && hb=FAIL-compile || hb=FAIL; }
  rm -rf "$t"; t=$(mktemp -d); cp -r "$ROOT/target/." "$t/"; rm -rf "$t/target"
  (cd "$t" && patch -p1 -s -F0 --no-backup-if-mismatch < "$ROOT/solutions/$n.patch") >/dev/null 2>&1 && ap=ok || ap=REJECT
  cp -r "$d." "$t/"; out=$(runtests "$t"); green "$out" && sv=PASS || sv=FAIL
  sum=$(grep -oE "[0-9]+ passed; [0-9]+ failed" <<<"$out" | awk '{p+=$1; f+=$3} END {print p" passed, "f" failed"}')
  echo "$n  base-suite:$base  hidden-on-base:$hb  patch:$ap  with-solution:$sv ($sum)"
  [[ $base = green && $hb = FAIL* && $ap = ok && $sv = PASS ]] || ok=0
  rm -rf "$t"
done
[[ $ok = 1 ]] && echo "ALL OK" || { echo "PROBLEMS"; exit 1; }
