"""Edit-format reliability + token benchmark against the tnt-flo provider.

Usage: python -X utf8 bench_edit.py <out.jsonl> <models,comma> <formats,comma|all> <sample files...>

Each episode: system + task + a prior `read` tool result ([path#TAG] + N:TEXT), then the model
must perform the change with the format's `edit` tool. One error-feedback retry is allowed.
Success = final file byte-identical to expected.
"""
import concurrent.futures as cf
import difflib
import hashlib
import json
import random
import re
import sys
import threading
import time

import tiktoken

import tnt

ENC = tiktoken.get_encoding("o200k_base")


def otok(s):
    return len(ENC.encode(s, disallowed_special=()))


def split_lines(text):
    ls = text.split("\n")
    if text.endswith("\n"):
        ls.pop()
    return ls


def tag_of(ls):
    return hashlib.md5("\n".join(l.rstrip() for l in ls).encode()).hexdigest()[:4].upper()


def render_read(path, ls):
    return f"[{path}#{tag_of(ls)}]\n" + "\n".join(f"{i}:{l}" for i, l in enumerate(ls, 1))


# ------------------------------------------------------------------ mutations
SWAPS = [("==", "!="), ("!=", "=="), ("<=", "<"), (">=", ">"), (" < ", " <= "), (" > ", " >= "), ("&&", "||"),
         ("||", "&&"), (" and ", " or "), (" or ", " and "), ("true", "false"), ("false", "true"), ("True", "False"),
         ("False", "True"), ("+ 1", "- 1"), ("- 1", "+ 1"), ("is not ", "is "), ("Some(", "None.or(")]


def op_mutate(line):
    for a, b in SWAPS:
        if a in line:
            return line.replace(a, b, 1)
    return None


KW = {"self", "None", "True", "False", "return", "const", "let", "pub", "def", "async", "await", "import", "from", "export", "function", "string"}


def any_mutate(line):
    m = op_mutate(line)
    if m and m != line:
        return m
    mm = re.search(r"\b\d+\b", line)
    if mm:
        return line[: mm.start()] + str(int(mm.group(0)) + 1) + line[mm.end():]
    for mm in re.finditer(r"\b[A-Za-z_][A-Za-z0-9_]{3,}\b", line):
        if mm.group(0) not in KW:
            return line[: mm.end()] + "X" + line[mm.end():]
    return None


def good(l):
    s = l.strip()
    return len(s) > 12 and not s.startswith(("//", "#", "*", "/*", '"""', "'''", "import ", "use "))


def make_tasks(path, text, rng):
    ls = split_lines(text)
    n = len(ls)
    tasks = []
    fence = "```"

    # a) single operator swap
    cands = [i for i in range(n // 5, n) if good(ls[i]) and op_mutate(ls[i]) not in (None, ls[i])]
    if cands:
        i = rng.choice(cands)
        mut = list(ls)
        mut[i] = op_mutate(ls[i])
        tasks.append(("op-swap", mut, ls, f"A boolean/comparison operator is wrong. Replace this line (line {i + 1}):\n{fence}\n{mut[i]}\n{fence}\nwith:\n{fence}\n{ls[i]}\n{fence}"))

    # b) 6-line block, two lines changed
    for _ in range(200):
        s = rng.randrange(n // 6, n - 7)
        win = list(range(s, s + 6))
        changeable = [j for j in win if good(ls[j]) and any_mutate(ls[j]) not in (None, ls[j])]
        if len(changeable) >= 2 and sum(1 for j in win if ls[j].strip()) >= 4:
            a, b = changeable[0], changeable[-1]
            mut = list(ls)
            mut[a] = any_mutate(ls[a])
            mut[b] = any_mutate(ls[b])
            old = "\n".join(mut[s : s + 6])
            new = "\n".join(ls[s : s + 6])
            tasks.append(("block-6", mut, ls, f"Two lines in this region are wrong. Replace these lines (lines {s + 1}-{s + 6}):\n{fence}\n{old}\n{fence}\nwith:\n{fence}\n{new}\n{fence}"))
            break

    # c) restore 4 deleted lines
    for _ in range(200):
        s = rng.randrange(n // 4, n - 6)
        if good(ls[s]) and good(ls[s - 1]) and sum(1 for j in range(s, s + 4) if ls[j].strip()) >= 3:
            mut = ls[:s] + ls[s + 4 :]
            block = "\n".join(ls[s : s + 4])
            tasks.append(("insert-4", mut, ls, f"These 4 lines were accidentally deleted. Insert them back directly after line {s} (the line `{mut[s - 1].strip()}`):\n{fence}\n{block}\n{fence}"))
            break

    # d) remove a duplicated 4-line block
    for _ in range(200):
        s = rng.randrange(n // 4, n - 6)
        if good(ls[s]) and sum(1 for j in range(s, s + 4) if ls[j].strip()) >= 3:
            mut = ls[: s + 4] + ls[s : s + 4] + ls[s + 4 :]
            block = "\n".join(ls[s : s + 4])
            tasks.append(("delete-dup-4", mut, ls, f"Lines {s + 1}-{s + 4} were accidentally duplicated: lines {s + 5}-{s + 8} are an exact copy. Delete the second copy (lines {s + 5}-{s + 8}) and keep the first:\n{fence}\n{block}\n{fence}"))
            break

    # e) two separated operator swaps
    if len(cands) >= 2:
        far = sorted(rng.sample(cands, min(len(cands), 12)))
        i, j = far[0], far[-1]
        if j - i > 20:
            mut = list(ls)
            mut[i] = op_mutate(ls[i])
            mut[j] = op_mutate(ls[j])
            tasks.append(("two-sites", mut, ls, f"Two operators are wrong.\n\nChange 1 - replace line {i + 1}:\n{fence}\n{mut[i]}\n{fence}\nwith:\n{fence}\n{ls[i]}\n{fence}\n\nChange 2 - replace line {j + 1}:\n{fence}\n{mut[j]}\n{fence}\nwith:\n{fence}\n{ls[j]}\n{fence}"))

    # f) change one copy of a line that appears more than once
    seen = {}
    for idx, l in enumerate(ls):
        if len(l.strip()) >= 10:
            seen.setdefault(l, []).append(idx)
    dups = [v for v in seen.values() if len(v) >= 2 and any_mutate(ls[v[-1]]) not in (None, ls[v[-1]])]
    if dups:
        occ = rng.choice(dups)
        i = occ[-1]
        mut = list(ls)
        mut[i] = any_mutate(ls[i])
        # after mutation, the *original* text still appears elsewhere; fixing means changing line i back
        tasks.append(("dup-line", mut, ls, f"Line {i + 1} is wrong. Replace line {i + 1} (only this occurrence; similar lines exist elsewhere):\n{fence}\n{mut[i]}\n{fence}\nwith:\n{fence}\n{ls[i]}\n{fence}"))
    return [(path, kind, m, e, instr) for (kind, m, e, instr) in tasks]


# ------------------------------------------------------------------ tool definitions
READ_TOOL = {"type": "function", "function": {"name": "read", "description": "Read a file. Output: header [PATH#TAG] then one `N:TEXT` row per line.",
             "parameters": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}}

DESC = {
    "replace": """Replace exact text in one file.
- old_string MUST match the file exactly, including indentation, WITHOUT the `N:` prefixes that read shows.
- old_string MUST be unique in the file: include surrounding lines if needed, or set replace_all=true to change every occurrence.
- For several separate changes, call edit once per change.""",
    "apply_patch": """Edit a file with a patch. Pass the whole patch as `input`:
*** Begin Patch
*** Update File: <path>
@@ <optional: an exact line near the change, e.g. its function signature>
 <unchanged context line, prefixed by one space>
-<old line to remove>
+<new line to add>
 <unchanged context line>
*** End Patch
Rules: context and `-` lines MUST match the file exactly, WITHOUT the `N:` prefixes that read shows. Use 3 context lines before and after each change (more, or an `@@` line, if needed to be unique). Several `@@` hunks may follow one Update File header.""",
    "hashline": """Patch a file by line number. Pass the patch as `input`:
[PATH#TAG]
<ops>
Copy PATH and TAG from the read header, e.g. [src/a.rs#1A2B]. N/M are the `N:` numbers from that read; within one patch every number refers to that read, never shifted by earlier ops.
Ops:
PUT N.=M:  replace lines N..M (inclusive; N.=N for one line) with the body rows below it
PUT <N:    insert body rows before line N (PUT <1: = file start)
PUT >N:    insert body rows after line N
CUT N.=M   delete lines N..M (no body)
Body rows: `+` then the exact new line text including indentation; a lone `+` is a blank line. NEVER include unchanged lines or `-` rows. Keep ranges tight; separate changes = separate ops.
Example:
[greet.py#A1B2]
PUT 2.=2:
+    print(f"Hi, {name}")
PUT >5:
+greet("team")""",
    "linerange": """Edit a file by line ranges. Line numbers are the `N:` numbers from the latest read (header [PATH#TAG]); all edits in one call use those same original numbers.
Each item of `edits` is either
  {"start": N, "end": M, "lines": [...]}  replace lines N..M inclusive with `lines` ([] deletes them)
  {"after": N, "lines": [...]}            insert `lines` after line N (0 = file start)
Each element of `lines` is one complete line with exact indentation, without the `N:` prefix.""",
}

PARAMS = {
    "replace": {"type": "object", "properties": {"path": {"type": "string"}, "old_string": {"type": "string"}, "new_string": {"type": "string"},
                                                 "replace_all": {"type": "boolean"}}, "required": ["path", "old_string", "new_string"]},
    "apply_patch": {"type": "object", "properties": {"input": {"type": "string"}}, "required": ["input"]},
    "hashline": {"type": "object", "properties": {"input": {"type": "string"}}, "required": ["input"]},
    "linerange": {"type": "object", "properties": {"path": {"type": "string"}, "tag": {"type": "string"},
                                                   "edits": {"type": "array", "items": {"type": "object", "properties": {
                                                       "start": {"type": "integer"}, "end": {"type": "integer"}, "after": {"type": "integer"},
                                                       "lines": {"type": "array", "items": {"type": "string"}}}, "required": ["lines"]}}},
                  "required": ["path", "tag", "edits"]},
}


def edit_tool(fmt):
    return {"type": "function", "function": {"name": "edit", "description": DESC[fmt], "parameters": PARAMS[fmt]}}


SYSTEM = ("You are a coding agent working in a repository. Make exactly the change the user asks for, using the tools. "
          "Do not change anything else. When the change is complete, reply with one short sentence.")


# ------------------------------------------------------------------ appliers
class EditErr(Exception):
    pass


def strip_fence(s):
    s = s.strip("\n")
    m = re.match(r"^```[^\n]*\n(.*)\n```\s*$", s, re.S)
    return m.group(1) if m else s


def apply_replace(state, args, path):
    old, new = args.get("old_string"), args.get("new_string")
    if not isinstance(old, str) or not isinstance(new, str):
        raise EditErr("old_string and new_string are required strings.")
    if old == "":
        raise EditErr("old_string is empty; quote existing text to anchor the change.")
    text = "\n".join(state["lines"])
    cnt = text.count(old)
    if cnt == 0:
        # tolerate trailing-whitespace drift
        norm = lambda s: "\n".join(l.rstrip() for l in s.split("\n"))
        if norm(text).count(norm(old)) == 1:
            text, old = norm(text), norm(old)
            cnt = 1
        else:
            raise EditErr(f"old_string not found in {path}. Copy it exactly from the latest read, without `N:` prefixes.")
    if cnt > 1 and not args.get("replace_all"):
        locs = [text[: m.start()].count("\n") + 1 for m in re.finditer(re.escape(old), text)]
        raise EditErr(f"old_string matches {cnt} locations (lines {', '.join(map(str, locs[:6]))}); include more surrounding lines to make it unique.")
    text = text.replace(old, new) if args.get("replace_all") else text.replace(old, new, 1)
    state["lines"] = split_lines(text + "\n")


def find_seq(ls, seq, start):
    for norm in (lambda s: s, lambda s: s.rstrip(), lambda s: s.strip()):
        tgt = [norm(x) for x in seq]
        for i in range(start, len(ls) - len(seq) + 1):
            if all(norm(ls[i + k]) == tgt[k] for k in range(len(seq))):
                return i
        for i in range(0, min(start, len(ls) - len(seq) + 1)):
            if all(norm(ls[i + k]) == tgt[k] for k in range(len(seq))):
                return i
    return -1


def apply_patch_v4a(state, args, path):
    raw = args.get("input")
    if not isinstance(raw, str):
        raise EditErr("input (the patch text) is required.")
    body = strip_fence(raw).split("\n")
    body = [l for l in body]
    if not body or body[0].strip() != "*** Begin Patch":
        raise EditErr("Patch must start with '*** Begin Patch'.")
    try:
        end = next(i for i, l in enumerate(body) if l.strip() == "*** End Patch")
    except StopIteration:
        raise EditErr("Patch must end with '*** End Patch'.")
    body = body[1:end]
    if not body or not body[0].startswith("*** Update File:"):
        raise EditErr("Expected '*** Update File: <path>' after '*** Begin Patch'.")
    hunks, cur = [], None
    for l in body[1:]:
        if l.startswith("@@"):
            cur = {"anchor": l[2:].strip(), "lines": []}
            hunks.append(cur)
        elif l.startswith("*** "):
            raise EditErr(f"Unsupported patch line: {l[:60]}")
        else:
            if cur is None:
                cur = {"anchor": "", "lines": []}
                hunks.append(cur)
            if l == "":
                l = " "
            if l[0] not in " +-":
                raise EditErr(f"Hunk line must start with ' ', '-' or '+': {l[:60]!r}")
            cur["lines"].append(l)
    if not hunks:
        raise EditErr("Patch has no hunks.")
    ls = list(state["lines"])
    pos = 0
    for hi, h in enumerate(hunks, 1):
        old = [l[1:] for l in h["lines"] if l[0] in " -"]
        new = [l[1:] for l in h["lines"] if l[0] in " +"]
        start = pos
        if h["anchor"]:
            a = find_seq(ls, [h["anchor"]], pos)
            if a >= 0:
                start = a
        if not old:
            raise EditErr(f"Hunk {hi} has no context or removed lines to locate it.")
        at = find_seq(ls, old, start)
        if at < 0:
            raise EditErr(f"Hunk {hi}: could not find its context/old lines in {path} (first: {old[0].strip()[:60]!r}). Copy lines exactly from the read, without `N:` prefixes.")
        ls[at : at + len(old)] = new
        pos = at + len(new)
    state["lines"] = ls


def remap(old_ls, cur_ls, nums):
    sm = difflib.SequenceMatcher(a=old_ls, b=cur_ls, autojunk=False)
    m = {}
    for tagop, i1, i2, j1, j2 in sm.get_opcodes():
        if tagop == "equal":
            for k in range(i2 - i1):
                m[i1 + k + 1] = j1 + k + 1
    out = []
    for n in nums:
        if n == 0:
            out.append(0)
        elif n in m:
            out.append(m[n])
        else:
            return None
    return out


def check_tag(state, path, given_path, tag):
    cur = tag_of(state["lines"])
    if given_path is not None and given_path.strip().lstrip("./") != path:
        raise EditErr(f"Unknown path {given_path!r}; this file is [{path}#{cur}].")
    if tag == cur:
        return None
    if tag in state["snapshots"]:
        return state["snapshots"][tag]
    raise EditErr(f"Unknown or wrong tag #{tag}; the current file is [{path}#{cur}]. Copy the tag from the latest read or edit result.")


def apply_ops(state, ops, base, path):
    """ops: list of (kind, a, b, body) in BASE numbering. kind in put/ins_before/ins_after/cut."""
    ls_cur = state["lines"]
    if base is not None:  # stale tag -> remap through snapshot
        mapped = []
        for kind, a, b, body in ops:
            r = remap(base, ls_cur, [a, b])
            if r is None:
                raise EditErr(f"Lines {a}-{b} changed since that read; current file is [{path}#{tag_of(ls_cur)}]. Re-read it.")
            mapped.append((kind, r[0], r[1], body))
        ops = mapped
    L = len(ls_cur)
    spans = []
    for kind, a, b, body in ops:
        if kind in ("put", "cut"):
            if not (1 <= a <= b <= L):
                raise EditErr(f"Range {a}-{b} is out of bounds (file has {L} lines) or reversed.")
            spans.append((a, b))
        else:
            if not (0 <= a <= L + 1):
                raise EditErr(f"Line {a} is out of bounds (file has {L} lines).")
    spans.sort()
    for (a1, b1), (a2, b2) in zip(spans, spans[1:]):
        if a2 <= b1:
            raise EditErr(f"Overlapping ranges {a1}-{b1} and {a2}-{b2}; merge them into one op.")
    out = list(ls_cur)
    # apply bottom-up; for same anchor keep authored order
    def key(o):
        kind, a, b, _ = o
        pos = {"put": a, "cut": a, "ins_before": a - 0.5, "ins_after": a + 0.5}[kind]
        return pos
    for kind, a, b, body in sorted(ops, key=key, reverse=True):
        if kind == "put":
            out[a - 1 : b] = body
        elif kind == "cut":
            out[a - 1 : b] = []
        elif kind == "ins_before":
            out[a - 1 : a - 1] = body
        else:
            out[a:a] = body
    state["snapshots"][tag_of(ls_cur)] = list(ls_cur)
    state["lines"] = out


HDR = re.compile(r"^\[(.+?)#([0-9A-Fa-f]{4})\]\s*$")
PUT = re.compile(r"^PUT\s+(\d+)\.=(\d+):\s*$")
GAP = re.compile(r"^PUT\s+([<>])(\d+|\$):\s*$")
CUT = re.compile(r"^CUT\s+(\d+)\.=(\d+)\s*$")


def apply_hashline(state, args, path):
    raw = args.get("input")
    if not isinstance(raw, str):
        raise EditErr("input (the patch text) is required.")
    rows = strip_fence(raw).split("\n")
    rows = [r for r in rows if r.strip() not in ("*** Begin Patch", "*** End Patch")]
    while rows and not rows[0].strip():
        rows.pop(0)
    if not rows:
        raise EditErr("Empty patch.")
    m = HDR.match(rows[0].strip())
    if not m:
        raise EditErr(f"First line must be the header [PATH#TAG], e.g. [{path}#{tag_of(state['lines'])}].")
    base = check_tag(state, path, m.group(1), m.group(2).upper())
    ops, cur = [], None
    for r in rows[1:]:
        if cur is not None and r.startswith("+"):
            cur[3].append(r[1:])
            continue
        if not r.strip():
            continue
        s = r.strip()
        if (mm := PUT.match(s)):
            cur = ["put", int(mm.group(1)), int(mm.group(2)), []]
            ops.append(cur)
        elif (mm := GAP.match(s)):
            L = len((base or state["lines"]))
            n = L if mm.group(2) == "$" else int(mm.group(2))
            cur = ["ins_before" if mm.group(1) == "<" else "ins_after", n, n, []]
            ops.append(cur)
        elif (mm := CUT.match(s)):
            ops.append(["cut", int(mm.group(1)), int(mm.group(2)), []])
            cur = None
        elif r.startswith("-") or r.startswith(" "):
            raise EditErr(f"Row {r[:50]!r}: body rows must start with '+' (final content only; no '-' or context rows).")
        else:
            raise EditErr(f"Invalid op {s[:50]!r}. Expected `PUT N.=M:`, `PUT <N:`, `PUT >N:` or `CUT N.=M`.")
    if not ops:
        raise EditErr("Patch has no ops.")
    for o in ops:
        if o[0] != "cut" and not o[3]:
            raise EditErr(f"`{o[0].upper()}` op at line {o[1]} has no `+` body rows; use CUT to delete.")
    apply_ops(state, [tuple(o) for o in ops], base, path)


def apply_linerange(state, args, path):
    base = check_tag(state, path, args.get("path"), str(args.get("tag", "")).upper().lstrip("#"))
    edits = args.get("edits")
    if isinstance(edits, str):  # common model slip: nested array sent as a JSON string
        try:
            edits = json.loads(edits)
            state["coerced"] = state.get("coerced", 0) + 1
        except Exception:
            pass
    if isinstance(edits, dict):
        edits = [edits]
        state["coerced"] = state.get("coerced", 0) + 1
    if not isinstance(edits, list) or not edits:
        raise EditErr("edits must be a non-empty array.")
    ops = []
    for e in edits:
        if not isinstance(e, dict) or not isinstance(e.get("lines"), list) or not all(isinstance(x, str) for x in e["lines"]):
            raise EditErr("Each edit needs `lines` (array of strings) plus `start`/`end` or `after`.")
        body = [x for x in e["lines"]]
        if "after" in e and e.get("after") is not None:
            ops.append(("ins_after", int(e["after"]), int(e["after"]), body))
        elif "start" in e:
            a = int(e["start"])
            b = int(e.get("end", a))
            ops.append(("put" if body else "cut", a, b, body))
        else:
            raise EditErr("Each edit needs `start`(+`end`) or `after`.")
    apply_ops(state, ops, base, path)


APPLY = {"replace": apply_replace, "apply_patch": apply_patch_v4a, "hashline": apply_hashline, "linerange": apply_linerange}


def preview(path, ls, before):
    """Compact result: new tag + changed region with 1 line of context (current numbering)."""
    sm = difflib.SequenceMatcher(a=before, b=ls, autojunk=False)
    rows = []
    for tagop, i1, i2, j1, j2 in sm.get_opcodes():
        if tagop != "equal":
            lo, hi = max(1, j1), min(len(ls), j2 + 1)
            rows.append("\n".join(f"{i}:{ls[i - 1]}" for i in range(lo, hi + 1)))
    return f"[{path}#{tag_of(ls)}]\n" + "\n…\n".join(rows[:6])


# ------------------------------------------------------------------ episode
def run_episode(model, fmt, task, max_calls=4):
    path, kind, mut, expected, instr = task
    state = {"lines": list(mut), "snapshots": {}}
    tools = [READ_TOOL, edit_tool(fmt)]
    messages = [
        {"role": "system", "content": SYSTEM},
        {"role": "user", "content": f"In `{path}`: {instr}"},
        {"role": "assistant", "content": None, "tool_calls": [{"id": "call_read0", "type": "function", "function": {"name": "read", "arguments": json.dumps({"path": path})}}]},
        {"role": "tool", "tool_call_id": "call_read0", "content": render_read(path, state["lines"])},
    ]
    rec = {"model": model, "fmt": fmt, "file": path, "kind": kind, "calls": 0, "prompt_tokens": 0, "completion_tokens": 0, "reasoning_tokens": 0,
           "edit_calls": 0, "edit_errors": 0, "edit_arg_tokens": 0, "first_edit_ok": None, "success": False, "error": None, "errors_seen": [], "latency": 0.0}
    for _ in range(max_calls):
        r = tnt.chat(model, messages, tools=tools, max_tokens=8192)
        if "_error" in r:
            rec["error"] = r["_error"]
            break
        rec["calls"] += 1
        rec["latency"] += r.get("_latency", 0)
        u = r.get("usage") or {}
        rec["prompt_tokens"] += u.get("prompt_tokens") or 0
        rec["completion_tokens"] += u.get("completion_tokens") or 0
        rec["reasoning_tokens"] += ((u.get("completion_tokens_details") or {}).get("reasoning_tokens") or 0)
        msg = r["choices"][0]["message"]
        tcs = msg.get("tool_calls") or []
        messages.append({"role": "assistant", "content": msg.get("content"), "tool_calls": tcs} if tcs else {"role": "assistant", "content": msg.get("content") or ""})
        if not tcs:
            break
        for tc in tcs:
            fn = tc.get("function", {})
            name, argstr = fn.get("name"), fn.get("arguments") or "{}"
            try:
                args = json.loads(argstr)
            except Exception:
                args = None
            if name == "read":
                out = render_read(path, state["lines"])
            elif name == "edit":
                rec["edit_calls"] += 1
                rec["edit_arg_tokens"] += otok(argstr)
                before = list(state["lines"])
                try:
                    if args is None:
                        raise EditErr("Arguments are not valid JSON.")
                    APPLY[fmt](state, args, path)
                    if state["lines"] == before:
                        raise EditErr("Edit produced no change.")
                    out = "Applied.\n" + preview(path, state["lines"], before)
                    if rec["first_edit_ok"] is None:
                        rec["first_edit_ok"] = True
                except EditErr as e:
                    state["lines"] = before
                    rec["edit_errors"] += 1
                    rec["errors_seen"].append(str(e)[:160])
                    if rec["first_edit_ok"] is None:
                        rec["first_edit_ok"] = False
                    out = "Error: " + str(e)
            else:
                out = f"Error: unknown tool {name}"
            messages.append({"role": "tool", "tool_call_id": tc.get("id") or "x", "content": out})
        if state["lines"] == expected:
            rec["success"] = True
            break
    rec["success"] = state["lines"] == expected
    rec["coerced"] = state.get("coerced", 0)
    rec["ws_success"] = [l.strip() for l in state["lines"] if l.strip()] == [l.strip() for l in expected if l.strip()]
    return rec


def main(out, models, fmts, paths):
    rng = random.Random(1234)
    tasks = []
    for p in paths:
        name = p.replace("\\", "/").split("/")[-1]
        text = open(p, encoding="utf-8").read()
        tasks += make_tasks(name, text, rng)
    print(f"{len(tasks)} tasks: " + ", ".join(f"{t[0]}:{t[1]}" for t in tasks), flush=True)
    jobs = [(m, f, t) for t in tasks for f in fmts for m in models]
    random.Random(7).shuffle(jobs)
    lock = threading.Lock()
    done = 0
    t0 = time.time()
    with open(out, "a", encoding="utf-8") as fh, cf.ThreadPoolExecutor(max_workers=16) as ex:
        futs = {ex.submit(run_episode, m, f, t): (m, f, t[1]) for (m, f, t) in jobs}
        for fu in cf.as_completed(futs):
            try:
                rec = fu.result()
            except Exception as e:  # noqa: BLE001
                m, f, k = futs[fu]
                rec = {"model": m, "fmt": f, "kind": k, "error": f"crash: {e}"}
            with lock:
                fh.write(json.dumps(rec) + "\n")
                fh.flush()
                done += 1
                if done % 25 == 0:
                    print(f"{done}/{len(jobs)} done in {time.time() - t0:.0f}s", flush=True)
    print("finished", flush=True)


if __name__ == "__main__":
    fmts = list(DESC) if sys.argv[3] == "all" else sys.argv[3].split(",")
    main(sys.argv[1], sys.argv[2].split(","), fmts, sys.argv[4:])
