#!/usr/bin/env bash
# Harness self-check (0 tokens): for every task, base suite green, hidden checks FAIL on base,
# reference solution applies and makes base suite + hidden checks green. Run from the repo root.
set -uo pipefail
ROOT="$(pwd)"; ok=1
for d in "$ROOT"/checks/*/; do
  n=$(basename "$d"); t=$(mktemp -d)
  cp -r "$ROOT/target/." "$t/"
  base=$(cd "$t" && bun test 2>&1 | grep -cE "^ *[1-9][0-9]* fail")
  mkdir -p "$t/tests/hidden" && cp "$d"* "$t/tests/hidden/"
  (cd "$t" && bun test tests/hidden >/dev/null 2>&1) && hb=PASS || hb=FAIL
  rm -rf "$t"; t=$(mktemp -d); cp -r "$ROOT/target/." "$t/"
  (cd "$t" && patch -p1 -s -F0 --no-backup-if-mismatch < "$ROOT/solutions/$n.patch") >/dev/null 2>&1 && ap=ok || ap=REJECT
  mkdir -p "$t/tests/hidden" && cp "$d"* "$t/tests/hidden/"
  out=$(cd "$t" && bun test 2>&1); sol=$(echo "$out" | grep -E "^ *[0-9]+ (pass|fail)" | tr -s ' \n' ' ')
  echo "$out" | grep -qE "^ *[1-9][0-9]* fail" && sv=FAIL || sv=PASS
  echo "$n  base-suite:$([ "$base" = 0 ] && echo green || echo RED)  hidden-on-base:$hb  patch:$ap  with-solution:$sv ($sol)"
  [[ "$base" = 0 && $hb = FAIL && $ap = ok && $sv = PASS ]] || ok=0
  rm -rf "$t"
done
[[ $ok = 1 ]] && echo "ALL OK" || { echo "PROBLEMS"; exit 1; }
