#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
# Copyright (c) 2026 KekkoTech Softwares
#
# compare.py — how right Arianna is, taking xref (that is, rust-analyzer) for the truth.
#
#     ktdt list > a; xref list > b; tools/compare.py a b PROJECT
import re
import sys
from collections import Counter

ours, theirs, root = sys.argv[1:4]


def last(name):
    return name.split("::")[-1].rstrip("!")


def read(path):
    out = {}
    for row in open(path):
        cells = row.rstrip("\n").split("\t")
        out[(cells[1], int(cells[2]), last(cells[3]), cells[4])] = cells[5:] == ["?"]
    return out


a, b = read(ours), read(theirs)
# Arianna does not look for fields and variants: only for the names it defines somewhere.
known = {(k[2], k[3]) for k in a}
kinds = set()
for file in {k[3] for k in b}:
    text = open(f"{root}/{file}", errors="replace").read()
    for name in re.findall(r"\b(?:fn|struct|enum|trait|type|const|static|static mut|macro_rules!)\s+(\w+)", text):
        kinds.add((name, file))
truth = {k for k in b if (k[2], k[3]) in kinds and k[0].endswith(".rs")}
sure = {k for k, guess in a.items() if not guess and k[0].endswith(".rs")}
guess = {k for k, g in a.items() if g}
print(f"truth {len(truth)}  sure {len(sure)}  guesses {len(guess)}")
print(f"sure and right     {len(sure & set(b)) / len(sure):.1%}")
print(f"found, sure        {len(truth & sure) / len(truth):.1%}")
print(f"found, with guesses {len(truth & (sure | guess)) / len(truth):.1%}")
print(f"guesses right      {len(guess & set(b)) / max(1, len(guess)):.1%}")
if "-v" in sys.argv:
    for title, rows in (("WRONG", sure - set(b)), ("MISSED", truth - sure - guess)):
        print(title, Counter(k[2:] for k in rows).most_common(25))
        for k in sorted(rows)[:: max(1, len(rows) // 25)]:
            print("  ", *k)
