"""Real-tokenizer calibration: prompt_tokens for the same file rendered in each read format.

Usage: python -X utf8 bench_tok.py <out.json> <sample files...>
"""
import concurrent.futures as cf
import hashlib
import json
import sys

import tnt

MODELS = ["claude-haiku-5-5", "gpt-6-luna", "deepseek-v4.1-flash", "qwen-3.8-flash", "glm-5.3-flash", "minimax-m3.1-flash", "mimo-2.6-flash"]


def lines(p):
    s = open(p, encoding="utf-8").read()
    ls = s.split("\n")
    if s.endswith("\n"):
        ls.pop()
    return s, ls


def h2(l):
    return hashlib.md5(l.encode()).hexdigest()[:2]


def formats(name, text, ls):
    return {
        "raw": "\n".join(ls),
        "N:": "\n".join(f"{i}:{l}" for i, l in enumerate(ls, 1)),
        "N|": "\n".join(f"{i}|{l}" for i, l in enumerate(ls, 1)),
        "N<TAB>": "\n".join(f"{i}\t{l}" for i, l in enumerate(ls, 1)),
        "%6d<TAB>": "\n".join(f"{i:>6}\t{l}" for i, l in enumerate(ls, 1)),
        "%6d→": "\n".join(f"{i:>6}→{l}" for i, l in enumerate(ls, 1)),
        "N:hh|": "\n".join(f"{i}:{h2(l)}|{l}" for i, l in enumerate(ls, 1)),
        "json-escaped raw": json.dumps(text, ensure_ascii=False),
    }


def one(model, fname, fmt, body):
    msgs = [{"role": "user", "content": "Reply with the single word OK.\n\n<doc>\n" + body + "\n</doc>"}]
    r = tnt.chat(model, msgs, max_tokens=64)
    if "_error" in r:
        return model, fname, fmt, None, r["_error"]
    return model, fname, fmt, (r.get("usage") or {}).get("prompt_tokens"), None


def main(out, paths):
    jobs = []
    for p in paths:
        text, ls = lines(p)
        name = p.replace("\\", "/").split("/")[-1]
        for fmt, body in formats(name, text, ls).items():
            for m in MODELS:
                jobs.append((m, name, fmt, body, len(ls)))
    res = {}
    errs = []
    with cf.ThreadPoolExecutor(max_workers=14) as ex:
        futs = [ex.submit(one, m, n, f, b) for (m, n, f, b, _) in jobs]
        for fu in cf.as_completed(futs):
            m, n, f, pt, err = fu.result()
            if err:
                errs.append((m, n, f, err))
            res.setdefault(m, {}).setdefault(n, {})[f] = pt
    nlines = {n: L for (_, n, _, _, L) in jobs}
    json.dump({"results": res, "lines": nlines, "errors": errs}, open(out, "w"), indent=1)
    for m, files in res.items():
        print(f"\n{m}")
        for n, fm in files.items():
            raw = fm.get("raw")
            if not raw:
                print(f"  {n}: raw missing {fm}")
                continue
            parts = []
            for f in ["N:", "N|", "N<TAB>", "%6d<TAB>", "%6d→", "N:hh|", "json-escaped raw"]:
                v = fm.get(f)
                parts.append(f"{f}=" + ("ERR" if v is None else f"{(v - raw) / nlines[n]:+.2f}/ln({100 * (v - raw) / raw:+.0f}%)"))
            print(f"  {n:16s} raw={raw:6d}  " + "  ".join(parts))
    if errs:
        print("\nERRORS:", len(errs))
        for e in errs[:10]:
            print("  ", e)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
