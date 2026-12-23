#!/usr/bin/env python3
"""A local that has an imported function's name was written as the function:
`records.filter(…)` as `fragment.e2e.lanes.jobs.records.filter(…)`. The local
again, where one of that name is bound in the fn above the place."""
import glob, os, re, sys
sys.path.insert(0, os.path.dirname(__file__))
from text import Text, put
total = 0
SPACES = set()
for f in glob.glob('*/**/*.blood', recursive=True):
    for m in re.finditer(r'^namespace ([\w.]+)', open(f, errors='ignore').read(), re.M): SPACES.add(m.group(1))
for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
    if p.endswith(('_embeds.blood', 'waits.blood', 'here.blood', 'package.blood')): continue
    s = open(p).read(); t = Text(s); edits = []
    heads = [m.start() for m in re.finditer(r'^(?:@inline )?(?:pub |priv )?(?:fn|test) ', s, re.M)] + [len(s)]
    for a, b in zip(heads, heads[1:]):
        body = s[a:b]; bound = {}
        head = body[:body.find('\n')]
        for m in re.finditer(r'[(,] ?(?:mut |move )?([a-z_]\w*): ', head): bound.setdefault(m.group(1), []).append((0, False))
        for m in re.finditer(r'\blet ([a-z_]\w*)(?:: [^=\n]+)? = (\{ (?:[^{}\n]*)=>)?', body): bound.setdefault(m.group(1), []).append((m.end(), bool(m.group(2))))
        for m in re.finditer(r'\b(?:let|for) \(([^()=\n]*)\)', body):
            for n in re.findall(r'[a-z_]\w*', m.group(1)): bound.setdefault(n, []).append((m.end(), False))
        for m in re.finditer(r'\bfor ([a-z_]\w*) in ', body): bound.setdefault(m.group(1), []).append((m.end(), False))
        for m in re.finditer(r'(?<![\w.])fragment(?:\.[a-z_]\w*)+\.([a-z_]\w*)\b', body):
            n = m.group(1)
            if t.quoted[a + m.start()] or n not in bound: continue
            if m.group(0) in SPACES or re.match(r'\.[A-Z]', body[m.end():]) or any(x.startswith(m.group(0) + '.') for x in SPACES): continue
            before = [x for x in bound[n] if x[0] <= m.start()]
            if not before: continue
            call = body[m.end():m.end() + 1] in '(<'
            nl = body.rfind('\n', 0, m.start()) + 1
            if call and not before[-1][1]: continue
            # `let records = …jobs.records(…)`: the binding's own value
            edits.append((a + m.start(), a + m.end(), n))
            l = body[nl:body.find('\n', m.end())].strip()
            print(p, '|', n, '|', l[:150])
    if edits: open(p, 'w').write(put(s, edits)); total += len(edits)
print(total)
