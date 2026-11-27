"""Aggregate bench_edit results. Usage: python -X utf8 analyze.py <results.jsonl>"""
import collections
import json
import statistics as st
import sys

recs = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
infra = [r for r in recs if r.get("error") and not r.get("calls")]
ok = [r for r in recs if r not in infra]
print(f"episodes: {len(recs)}  infra-failed (excluded): {len(infra)}")
if infra:
    c = collections.Counter((r.get("error") or "")[:60] for r in infra)
    for k, v in c.most_common(5):
        print(f"   {v:4d}  {k}")

FMTS = ["replace", "apply_patch", "hashline", "linerange"]
models = sorted({r["model"] for r in ok})


def agg(rs):
    if not rs:
        return None
    n = len(rs)
    s = sum(r["success"] for r in rs) / n
    f = sum(1 for r in rs if r.get("first_edit_ok")) / n
    ws = sum(1 for r in rs if r.get("ws_success")) / n
    arg = st.mean(r["edit_arg_tokens"] for r in rs)
    succ = [r for r in rs if r["success"]]
    arg_s = st.mean(r["edit_arg_tokens"] for r in succ) if succ else float("nan")
    comp = st.mean(r["completion_tokens"] for r in rs)
    reas = st.mean(r["reasoning_tokens"] for r in rs)
    calls = st.mean(r["calls"] for r in rs)
    errs = st.mean(r["edit_errors"] for r in rs)
    prompt = st.mean(r["prompt_tokens"] for r in rs)
    co = sum(r.get("coerced", 0) for r in rs)
    return dict(n=n, success=s, first=f, ws=ws, arg=arg, arg_s=arg_s, comp=comp, reas=reas, calls=calls, errs=errs, prompt=prompt, coerced=co)


print("\n== OVERALL by format (all models)")
print(f"{'format':12s} {'n':>4s} {'final%':>7s} {'1st-try%':>8s} {'ws-ok%':>7s} {'editArgTok':>10s} {'argTok|ok':>9s} {'complTok':>9s} {'reasTok':>8s} {'calls':>6s} {'errs':>5s} {'promptTok':>9s} {'coerced':>7s}")
for f in FMTS:
    a = agg([r for r in ok if r["fmt"] == f])
    if a:
        print(f"{f:12s} {a['n']:4d} {100*a['success']:6.1f}% {100*a['first']:7.1f}% {100*a['ws']:6.1f}% {a['arg']:10.0f} {a['arg_s']:9.0f} {a['comp']:9.0f} {a['reas']:8.0f} {a['calls']:6.2f} {a['errs']:5.2f} {a['prompt']:9.0f} {a['coerced']:7d}")

print("\n== FINAL SUCCESS % (first-try %) by model x format")
print(f"{'model':22s}" + "".join(f"{f:>18s}" for f in FMTS))
for m in models:
    row = f"{m:22s}"
    for f in FMTS:
        a = agg([r for r in ok if r["fmt"] == f and r["model"] == m])
        row += f"{'-':>18s}" if not a else f"{100*a['success']:8.0f}% ({100*a['first']:3.0f}%) n{a['n']:<2d}"
    print(row)

print("\n== MEAN EDIT-ARG TOKENS (o200k) by model x format")
print(f"{'model':22s}" + "".join(f"{f:>14s}" for f in FMTS))
for m in models:
    row = f"{m:22s}"
    for f in FMTS:
        a = agg([r for r in ok if r["fmt"] == f and r["model"] == m])
        row += f"{'-':>14s}" if not a else f"{a['arg']:14.0f}"
    print(row)

print("\n== MEAN COMPLETION TOKENS (incl. reasoning) by model x format")
print(f"{'model':22s}" + "".join(f"{f:>14s}" for f in FMTS))
for m in models:
    row = f"{m:22s}"
    for f in FMTS:
        a = agg([r for r in ok if r["fmt"] == f and r["model"] == m])
        row += f"{'-':>14s}" if not a else f"{a['comp']:14.0f}"
    print(row)

kinds = sorted({r["kind"] for r in ok})
print("\n== FINAL SUCCESS % by task kind x format")
print(f"{'kind':14s}" + "".join(f"{f:>13s}" for f in FMTS))
for k in kinds:
    row = f"{k:14s}"
    for f in FMTS:
        a = agg([r for r in ok if r["fmt"] == f and r["kind"] == k])
        row += f"{'-':>13s}" if not a else f"{100*a['success']:12.0f}%"
    print(row)

print("\n== MOST COMMON EDIT ERRORS per format")
for f in FMTS:
    c = collections.Counter()
    for r in ok:
        if r["fmt"] == f:
            for e in r.get("errors_seen", []):
                c[e[:90]] += 1
    print(f"-- {f}")
    for k, v in c.most_common(6):
        print(f"   {v:4d}  {k}")
