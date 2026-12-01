#!/usr/bin/env bash
# Harness self-check (0 tokens), .NET edition. For every task NN:
#   base suite green, hidden checks FAIL on base, reference solution applies,
#   and with the solution both the base suite and the hidden checks are green.
# Hidden checks live in checks/NN/ mirroring target/ paths (e.g. checks/04/tests/MiniSql.Wal.Tests/Hidden04.cs).
# Run from the repo root. Requires the .NET 10 SDK; usage: bench/verify-tasks.sh [NN]
set -uo pipefail
ROOT="$(pwd)"; ok=1; only="${1:-}"
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 MSBUILDDISABLENODEREUSE=1 DOTNET_CLI_USE_MSBUILD_SERVER=0
fresh() { local t; t=$(mktemp -d); cp -r "$ROOT/target/." "$t/"; find "$t" -type d \( -name bin -o -name obj \) -prune -exec rm -rf {} +; echo "$t"; }
runtests() { (cd "$1" && dotnet test MiniSql.slnx -v q 2>&1); }
summary() { grep -oE "(Passed|Failed)!? +- Failed: +[0-9]+, Passed: +[0-9]+" <<<"$1" | awk -F'[:,]' '{f+=$2; p+=$4} END {print p" passed, "f" failed"}'; }
for d in "$ROOT"/checks/*/; do
  n=$(basename "$d"); [ -n "$only" ] && [ "$n" != "$only" ] && continue
  t=$(fresh); runtests "$t" >/dev/null && base=green || base=RED
  cp -r "$d." "$t/"
  if out=$(runtests "$t"); then hb=PASS; elif grep -qE "error CS[0-9]+" <<<"$out"; then hb=FAIL-compile; else hb=FAIL; fi
  rm -rf "$t"; t=$(fresh)
  (cd "$t" && patch -p1 -s -F0 --no-backup-if-mismatch < "$ROOT/solutions/$n.patch") >/dev/null 2>&1 && ap=ok || ap=REJECT
  cp -r "$d." "$t/"; out=$(runtests "$t") && sv=PASS || sv=FAIL
  echo "$n  base-suite:$base  hidden-on-base:$hb  patch:$ap  with-solution:$sv ($(summary "$out"))"
  [[ $base = green && $hb = FAIL* && $ap = ok && $sv = PASS ]] || ok=0
  rm -rf "$t"
done
[[ $ok = 1 ]] && echo "ALL OK" || { echo "PROBLEMS"; exit 1; }
