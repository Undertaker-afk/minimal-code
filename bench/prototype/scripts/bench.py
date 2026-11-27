"""Token cost of read formats and edit payload formats.

Usage: python -I bench.py <sample files...>
Counts with tiktoken o200k_base (GPT-4o/5 family) and cl100k_base. These are
exact for OpenAI models and a RELATIVE proxy only for Claude (Claude's
tokenizer typically yields more tokens, especially on code).
"""
import hashlib
import json
import re
import sys

import tiktoken

ENC = {"o200k": tiktoken.get_encoding("o200k_base"), "cl100k": tiktoken.get_encoding("cl100k_base")}


def tok(s, enc="o200k"):
    return len(ENC[enc].encode(s, disallowed_special=()))


def split_lines(text):
    ls = text.split("\n")
    if text.endswith("\n"):
        ls.pop()
    return ls


def h2(line):
    return hashlib.md5(line.encode()).hexdigest()[:2]


ALPHA = "ZPMQVRWSNKTXJBYH"


def h2_letters(line):
    d = hashlib.md5(line.encode()).digest()
    return ALPHA[d[0] & 15] + ALPHA[d[1] & 15]


# ---------------------------------------------------------------- read formats
def read_formats(path, ls):
    w = len(str(len(ls)))
    out = {
        "raw (no numbers)": "\n".join(ls),
        "omp v3  [p#TAG] + N:": f"[{path}#1A2B]\n" + "\n".join(f"{i}:{l}" for i, l in enumerate(ls, 1)),
        "hashline v1  N:hh|": "\n".join(f"{i}:{h2(l)}|{l}" for i, l in enumerate(ls, 1)),
        "hashline v2  N#XX:": "\n".join(f"{i}#{h2_letters(l)}:{l}" for i, l in enumerate(ls, 1)),
        "cat -n  %6d<TAB>": "\n".join(f"{i:>6}\t{l}" for i, l in enumerate(ls, 1)),
        "cat -n  %6d→ (arrow)": "\n".join(f"{i:>6}→{l}" for i, l in enumerate(ls, 1)),
        "padded  %Nd|": "\n".join(f"{i:>{w}}|{l}" for i, l in enumerate(ls, 1)),
    }
    return out


def structural_summary(ls, lang):
    """Crude stand-in for omp's tree-sitter summary: keep shallow lines, elide deep bodies."""
    kept = []
    elided = 0
    depth = 0
    run = 0

    def flush():
        nonlocal run
        if run:
            kept.append("…")
            run = 0

    for i, l in enumerate(ls, 1):
        if lang == "py":
            stripped = l.lstrip(" ")
            indent = len(l) - len(stripped)
            deep = stripped != "" and indent > 4
            blank = stripped == ""
            if deep or (blank and run):
                run += 1
                elided += 1
                continue
            flush()
            kept.append(f"{i}:{l}")
        else:
            line_depth = depth
            depth += l.count("{") - l.count("}")
            depth = max(depth, 0)
            if line_depth >= 2 and min(line_depth, depth) >= 2:
                run += 1
                elided += 1
                continue
            flush()
            kept.append(f"{i}:{l}")
    flush()
    return "\n".join(kept), elided


# ---------------------------------------------------------------- edit model
class Edit:
    def __init__(self, kind, start, end, new_lines):
        self.kind = kind  # replace | insert_after | delete
        self.start = start  # 1-based inclusive
        self.end = end
        self.new_lines = new_lines


def apply(ls, edits):
    out = list(ls)
    for e in sorted(edits, key=lambda e: e.start, reverse=True):
        if e.kind == "replace":
            out[e.start - 1 : e.end] = e.new_lines
        elif e.kind == "delete":
            out[e.start - 1 : e.end] = []
        elif e.kind == "insert_after":
            out[e.start:e.start] = e.new_lines
    return out


def unique_old(ls, e):
    """Minimal unique old_string (expand by whole lines until unique)."""
    text = "\n".join(ls)
    if e.kind == "insert_after":
        s, t = e.start, e.start  # anchor on the line we insert after
    else:
        s, t = e.start, e.end
    while True:
        old = "\n".join(ls[s - 1 : t])
        if old and text.count(old) == 1:
            return s, t, old
        s = max(1, s - 1)
        t = min(len(ls), t + 1)
        if s == 1 and t == len(ls):
            return s, t, "\n".join(ls[s - 1 : t])


def fmt_str_replace(path, ls, edits):
    calls = []
    for e in edits:
        s, t, old = unique_old(ls, e)
        before = ls[s - 1 : e.start - 1] if e.kind != "insert_after" else ls[s - 1 : e.start]
        if e.kind == "insert_after":
            after = ls[e.start : t]
            new = before + e.new_lines + after
        elif e.kind == "delete":
            new = ls[s - 1 : e.start - 1] + ls[e.end : t]
        else:
            new = ls[s - 1 : e.start - 1] + e.new_lines + ls[e.end : t]
        calls.append(json.dumps({"file_path": path, "old_string": old, "new_string": "\n".join(new)}, ensure_ascii=False))
    return calls  # one call per edit (Claude Code Edit)


def fmt_multiedit(path, ls, edits):
    items = []
    for c in fmt_str_replace(path, ls, edits):
        d = json.loads(c)
        items.append({"old_string": d["old_string"], "new_string": d["new_string"]})
    return [json.dumps({"file_path": path, "edits": items}, ensure_ascii=False)]


def fmt_apply_patch(path, ls, edits, ctx=3):
    out = ["*** Begin Patch", f"*** Update File: {path}"]
    for e in sorted(edits, key=lambda e: e.start):
        if e.kind == "insert_after":
            pre = ls[max(0, e.start - ctx) : e.start]
            post = ls[e.start : e.start + ctx]
            old, new = [], e.new_lines
        else:
            pre = ls[max(0, e.start - 1 - ctx) : e.start - 1]
            post = ls[e.end : e.end + ctx]
            old = ls[e.start - 1 : e.end]
            new = e.new_lines if e.kind == "replace" else []
        out.append("@@")
        out += [" " + l for l in pre] + ["-" + l for l in old] + ["+" + l for l in new] + [" " + l for l in post]
    out.append("*** End Patch")
    return ["\n".join(out)]


def fmt_unified(path, ls, edits, ctx=3):
    out = [f"--- a/{path}", f"+++ b/{path}"]
    for e in sorted(edits, key=lambda e: e.start):
        if e.kind == "insert_after":
            a = max(0, e.start - ctx)
            pre, old, new, post = ls[a : e.start], [], e.new_lines, ls[e.start : e.start + ctx]
        else:
            a = max(0, e.start - 1 - ctx)
            pre, old = ls[a : e.start - 1], ls[e.start - 1 : e.end]
            new = e.new_lines if e.kind == "replace" else []
            post = ls[e.end : e.end + ctx]
        out.append(f"@@ -{a + 1},{len(pre) + len(old) + len(post)} +{a + 1},{len(pre) + len(new) + len(post)} @@")
        out += [" " + l for l in pre] + ["-" + l for l in old] + ["+" + l for l in new] + [" " + l for l in post]
    return ["\n".join(out)]


def hl3_text(path, ls, edits):
    out = [f"[{path}#1A2B]"]
    for e in sorted(edits, key=lambda e: e.start):
        if e.kind == "replace":
            out.append(f"PUT {e.start}.={e.end}:")
            out += ["+" + l for l in e.new_lines]
        elif e.kind == "insert_after":
            out.append(f"PUT >{e.start}:")
            out += ["+" + l for l in e.new_lines]
        else:
            out.append(f"CUT {e.start}.={e.end}")
    return "\n".join(out)


def fmt_hl3_freeform(path, ls, edits):
    return [hl3_text(path, ls, edits)]


def fmt_hl3_json(path, ls, edits):
    return [json.dumps({"input": hl3_text(path, ls, edits)}, ensure_ascii=False)]


def fmt_hl1_json(path, ls, edits):
    ops = []
    for e in sorted(edits, key=lambda e: e.start):
        if e.kind == "replace":
            op = {"op": "replace", "pos": f"{e.start}:{h2(ls[e.start-1])}"}
            if e.end != e.start:
                op["end"] = f"{e.end}:{h2(ls[e.end-1])}"
            op["lines"] = e.new_lines
        elif e.kind == "insert_after":
            op = {"op": "append", "pos": f"{e.start}:{h2(ls[e.start-1])}", "lines": e.new_lines}
        else:
            op = {"op": "replace", "pos": f"{e.start}:{h2(ls[e.start-1])}", "end": f"{e.end}:{h2(ls[e.end-1])}", "lines": []}
        ops.append(op)
    return [json.dumps({"path": path, "edits": ops}, ensure_ascii=False)]


def fmt_linerange_json(path, ls, edits):
    ops = []
    for e in sorted(edits, key=lambda e: e.start):
        if e.kind == "insert_after":
            ops.append({"after": e.start, "text": "\n".join(e.new_lines)})
        elif e.kind == "delete":
            ops.append({"start": e.start, "end": e.end, "text": ""})
        else:
            ops.append({"start": e.start, "end": e.end, "text": "\n".join(e.new_lines)})
    return [json.dumps({"path": path, "tag": "1A2B", "edits": ops}, ensure_ascii=False)]


def fmt_lazy(path, ls, edits, marker):
    parts = []
    for e in sorted(edits, key=lambda e: e.start):
        a = ls[e.start - 2] if e.start >= 2 else ""
        if e.kind == "insert_after":
            body = [ls[e.start - 1]] + e.new_lines
        elif e.kind == "delete":
            body = [a, ls[e.end]] if e.end < len(ls) else [a]
        else:
            body = [a] + e.new_lines + ([ls[e.end]] if e.end < len(ls) else [])
        parts.append(marker)
        parts += body
    parts.append(marker)
    return [json.dumps({"target_file": path, "code_edit": "\n".join(parts)}, ensure_ascii=False)]


def fmt_write(path, ls, edits):
    return [json.dumps({"file_path": path, "content": "\n".join(apply(ls, edits)) + "\n"}, ensure_ascii=False)]


FORMATS = {
    "str_replace (1 JSON call/edit)": fmt_str_replace,
    "multi str_replace (1 JSON call)": fmt_multiedit,
    "apply_patch V4A freeform": fmt_apply_patch,
    "unified diff freeform": fmt_unified,
    "hashline v1 JSON ops": fmt_hl1_json,
    "omp hashline v3 freeform": fmt_hl3_freeform,
    "omp hashline v3 in JSON": fmt_hl3_json,
    "line-range JSON (tag+N..M)": fmt_linerange_json,
    "lazy '... existing code ...'": None,
    "whole-file write JSON": fmt_write,
}


def pick_code_line(ls, lo, hi):
    for i in range(lo, hi):
        l = ls[i - 1]
        s = l.strip()
        if len(s) > 25 and not s.startswith(("//", "#", "*", "/*", '"""')):
            return i
    return lo


def mutate(line):
    for a, b in (("==", "!="), (" < ", " <= "), (" > ", " >= "), ("true", "false"), ("True", "False"), ("+ 1", "- 1")):
        if a in line:
            return line.replace(a, b, 1)
    m = re.search(r"[A-Za-z_][A-Za-z0-9_]{3,}", line.strip())
    if m:
        w = m.group(0)
        return line.replace(w, w + "Fixed", 1)
    return line + " // fixed"


def scenarios(ls, filler):
    n = len(ls)
    mid = pick_code_line(ls, n // 2, n)
    s = {}
    s["1-line fix"] = [Edit("replace", mid, mid, [mutate(ls[mid - 1])])]
    b = pick_code_line(ls, n // 3, n)
    blk = ls[b - 1 : b + 5]
    newblk = list(blk)
    newblk[1] = mutate(newblk[1])
    newblk[4] = mutate(newblk[4])
    s["6-line block rewrite"] = [Edit("replace", b, b + 5, newblk)]
    ins = pick_code_line(ls, (2 * n) // 3, n)
    s["insert 12 new lines"] = [Edit("insert_after", ins, ins, filler[:12])]
    d = pick_code_line(ls, n // 4, n)
    s["delete 5 lines"] = [Edit("delete", d, d + 4, [])]
    picks = [pick_code_line(ls, max(1, n * k // 4), n) for k in (1, 2, 3)]
    picks = sorted(set(picks))
    s["3 scattered 1-line fixes"] = [Edit("replace", p, p, [mutate(ls[p - 1])]) for p in picks]
    return s


def main(paths):
    texts = {p: open(p, encoding="utf-8").read() for p in paths}
    filler_src = split_lines(texts[paths[0]])
    filler = [l for l in filler_src if l.strip()][40:60]

    print("=" * 100)
    print("READ OUTPUT COST (whole file)  [o200k / cl100k]")
    for p, t in texts.items():
        ls = split_lines(t)
        name = p.replace("\\", "/").split("/")[-1]
        lang = "py" if name.endswith(".py") else "brace"
        fm = read_formats(name, ls)
        raw = tok(fm["raw (no numbers)"])
        print(f"\n{name}: {len(ls)} lines, {len(t)} bytes")
        for k, v in fm.items():
            a, c = tok(v), tok(v, "cl100k")
            print(f"  {k:28s} {a:6d} / {c:6d}   +{(a - raw) / len(ls):5.2f} tok/line   ({100 * (a - raw) / raw:5.1f}% over raw)")
        summ, elided = structural_summary(ls, lang)
        a = tok(summ)
        print(f"  {'structural summary (crude)':28s} {a:6d}            elided {elided} lines -> {100 * a / tok(fm['omp v3  [p#TAG] + N:']):5.1f}% of numbered read")
        # space-indented variant if tabs
        if "\t" in t:
            sp = t.replace("\t", "    ")
            print(f"  {'(tabs->4 spaces raw)':28s} {tok(sp):6d}            tabs are {100 * (tok(sp) - raw) / raw:+.1f}% cheaper/costlier vs spaces")
        js = json.dumps(t, ensure_ascii=False)
        print(f"  {'raw JSON-escaped':28s} {tok(js):6d}            JSON escaping overhead {100 * (tok(js) - raw) / raw:+.1f}%")

    print("\n" + "=" * 100)
    print("EDIT PAYLOAD COST (model OUTPUT tokens, o200k)")
    for p, t in texts.items():
        ls = split_lines(t)
        name = p.replace("\\", "/").split("/")[-1]
        marker = "# ... existing code ..." if name.endswith(".py") else "// ... existing code ..."
        print(f"\n--- {name}")
        header = f"  {'format':34s}" + "".join(f"{k[:22]:>24s}" for k in scenarios(ls, filler))
        print(header)
        for fname, fn in FORMATS.items():
            row = f"  {fname:34s}"
            for sname, edits in scenarios(ls, filler).items():
                calls = fmt_lazy(name, ls, edits, marker) if fn is None else fn(name, ls, edits)
                n = sum(tok(c) for c in calls)
                row += f"{n:>18d} ({len(calls)}c)"
            print(row)


if __name__ == "__main__":
    main(sys.argv[1:])
