"""Separator micro-benchmark, result-shape costs, and a session cost model."""
import json
import sys

import tiktoken

E = tiktoken.get_encoding("o200k_base")
C = tiktoken.get_encoding("cl100k_base")


def t(s, enc=E):
    return len(enc.encode(s, disallowed_special=()))


def lines(p):
    s = open(p, encoding="utf-8").read()
    ls = s.split("\n")
    if s.endswith("\n"):
        ls.pop()
    return ls


paths = sys.argv[1:]
print("SEPARATOR COST: extra tokens per line over raw (o200k | cl100k)")
seps = {
    "N:": lambda i, l: f"{i}:{l}",
    "N|": lambda i, l: f"{i}|{l}",
    "N<TAB>": lambda i, l: f"{i}\t{l}",
    "N<SPACE>": lambda i, l: f"{i} {l}",
    "N→": lambda i, l: f"{i}→{l}",
    "N: (space after)": lambda i, l: f"{i}: {l}",
    "%6d<TAB> (cat -n)": lambda i, l: f"{i:>6}\t{l}",
    "N:hh| (hash v1)": lambda i, l: f"{i}:ab|{l}",
    "every-5th N: only": lambda i, l: (f"{i}:{l}" if i % 5 == 0 else l),
}
for p in paths:
    ls = lines(p)
    raw_o, raw_c = t("\n".join(ls)), t("\n".join(ls), C)
    name = p.replace("\\", "/").split("/")[-1]
    row = [name]
    for k, f in seps.items():
        txt = "\n".join(f(i, l) for i, l in enumerate(ls, 1))
        row.append(f"{k}={(t(txt) - raw_o) / len(ls):.2f}|{(t(txt, C) - raw_c) / len(ls):.2f}")
    print("  " + "  ".join(row))

print("\nLINE-NUMBER TOKENIZATION (o200k): how many tokens is the number itself?")
for n in (7, 42, 160, 999, 1000, 4521, 12345):
    print(f"  {n}: '{n}:' -> {t(str(n) + ':')} tok;  '\\n{n}:' -> {t(chr(10) + str(n) + ':')} tok")

print("\nTAG / HEADER COSTS (o200k)")
for s in ("[src/editor/buffer.rs#1A2B]", "[src/editor/buffer.rs]", "#1A2B", "#QXRM", "@@ fn apply_edit(&mut self) {", "*** Update File: src/editor/buffer.rs",
          "PUT 120.=134:", "PUT >88:", "CUT 40.=52", "R 120-134", "120-134=", "{\"start\":120,\"end\":134,\"text\":\"\"}"):
    print(f"  {s!r:45s} {t(s):3d}")

# Post-edit result shapes for a 6-line replacement in the middle of a file
ls = lines(paths[0])
mid = len(ls) // 2
new = ls[mid : mid + 6]
ctx = 4
shapes = {
    "ack only": "Edited src/x.rs.",
    "ack + new tag": "[src/x.rs#9F3E] ok",
    "omp-style compact preview (+-1 ctx)": "[src/x.rs#9F3E]\n" + "\n".join(f"{i}:{l}" for i, l in enumerate(ls[mid - 1 : mid + 7], mid)),
    "cat -n snippet +-4 (Claude-Code-like)": "The file src/x.rs has been updated. Here's the result of running `cat -n` on a snippet of the edited file:\n" + "\n".join(f"{i:>6}\t{l}" for i, l in enumerate(ls[mid - ctx : mid + 6 + ctx], mid - ctx + 1)),
    "unified diff echo": "\n".join(["@@ -%d,6 +%d,6 @@" % (mid + 1, mid + 1)] + ["-" + l for l in ls[mid : mid + 6]] + ["+" + l for l in new]),
    "whole file echo": "\n".join(f"{i}:{l}" for i, l in enumerate(ls, 1)),
}
print("\nPOST-EDIT RESULT SHAPES (6-line edit, o200k tokens)")
for k, v in shapes.items():
    print(f"  {k:42s} {t(v):6d}")

# Session cost model -----------------------------------------------------------
# Opus 5.5 list prices per MTok: input 4, output 20, cache write 1.25x input (5m), cache read 0.05x input.
PIN, POUT, PW, PR = 4.0, 20.0, 5.0, 0.20


def lifetime_cost(tokens, is_output, remaining_turns):
    """$ for a token block that enters context and stays for remaining_turns more requests."""
    first = POUT if is_output else 0.0  # output tokens billed as output once
    write = PW  # written to cache once (next request for output, this request for input)
    reads = PR * remaining_turns
    return tokens * (first + write + reads) / 1e6


print("\nLIFETIME $ PER 1K TOKENS (Opus 5.5 list prices) vs turns the block stays in context")
for rem in (0, 10, 30, 60, 100):
    i = lifetime_cost(1000, False, rem)
    o = lifetime_cost(1000, True, rem)
    print(f"  stays {rem:3d} turns: input-side ${i:.4f}  output-side ${o:.4f}  ratio out/in {o / i:4.2f}")
