#!/usr/bin/env python3
"""Refusals, tests and lines of each file of e2e, from a saved check:

    blood check e2e --all-errors > out.txt 2>&1; python3 e2e/tools/weigh.py out.txt [group]

`group` adds up a lane's files (its splits, embeds and tests) under its name."""
import re, sys, glob, collections, os
out = open(sys.argv[1]).read()
n = collections.Counter(m[1] for m in re.finditer(r'^\[(?!load)\w+\] (?:rejected|unsupported).*? at (e2e/[\w./-]+\.blood):\d+:\d+', out, re.M))
rows = []
for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
    s = open(p).read()
    tests = len(re.findall(r'(?m)^(?:@tag\([^)]*\) )*test "', s)); lines = s.count('\n')
    if '_embeds' in p: lines = 0
    rows.append((p, n[p], tests, lines))
if len(sys.argv) > 2:
    g = collections.OrderedDict()
    for p, a, b, c in rows:
        k = re.sub(r'(_tests|_embeds)?\.blood$', '', p)
        k = re.sub(r'^e2e/(lanes/)?', '', k)
        k = k.split('/')[0] if not k.startswith('hosted') else 'hosted'
        x = g.setdefault(k, [0, 0, 0]); x[0] += a; x[1] += b; x[2] += c
    rows = [(k, *v) for k, v in g.items()]
for p, a, b, c in sorted(rows, key=lambda r: -(r[1] + r[2] / 2 + r[3] / 60)): print(f'{a + b / 2 + c / 60:7.1f} {a:4} {b:4} {c:6} {p}')
print(sum(r[1] for r in rows), sum(r[2] for r in rows), sum(r[3] for r in rows))
