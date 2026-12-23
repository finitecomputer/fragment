#!/usr/bin/env python3
"""Once, after pass7.py (kept for its rules):

- `(a, b) is (.Some(x), .Some(y)) && …` is `a is .Some(x) && b is .Some(y) && …`;
- `x.as_object_mut().expect(w).extend(more)` is `e2e.extend(mut x, more, w)?`;
- a wait that ran out names no file and line: `(its place is not known here)`;
- a `[]` in a tuple or a `let` whose first `push` says what it holds stays for
  the slices.
"""
import re, glob, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, args, back

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
FILES = [p for p in glob.glob(os.path.join(ROOT, 'e2e/**/*.blood'), recursive=True) if '_embeds' not in p]


def apart(s):
    t = Text(s); out = []
    for m in re.finditer(r'\) is \(', s):
        if t.quoted[m.start()]: continue
        c = m.start(); o = next((k for k, v in t.pair.items() if v == c and k < c), None)
        p = m.end() - 1; q = t.pair.get(p)
        if o is None or q is None: continue
        a, b = args(t, o, c), args(t, p, q)
        if len(a) != len(b) or len(a) < 2: print('??', s[o:q + 1][:120]); continue
        out.append((o, q + 1, ' && '.join(x if y == 'true' else f'{x} is {y}' for x, y in zip(a, b) if y != '_')))
    for a, b, new in sorted(out, reverse=True): s = s[:a] + new + s[b:]
    return s


def extended(s):
    s = re.sub(r'e2e\.must\((\w+)\.as_object_mut\(\), ("[^"]*")\)\?\.append_cloned\(\((js\.object\((\w+)\)) \?\? std\.Default\.default\(\)\)\)', r'e2e.extend(mut \1, \4, \2)?', s)
    return s


def places(s):
    s = s.replace('at ${(try at.file())}:${at.line()})")', '$at)")').replace('its ${base.quoted(bound)} $at', 'its ${e2e.took(bound)} $at')
    return s


if __name__ == '__main__':
    for p in FILES:
        s = was = open(p).read()
        for f in (apart, extended, places): s = f(s)
        if s != was: open(p, 'w').write(s); print(os.path.relpath(p, ROOT))
