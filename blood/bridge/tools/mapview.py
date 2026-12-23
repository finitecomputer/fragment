#!/usr/bin/env python3
"""A sorted.Map's `m.values_view()` (none in base: a map's entries are pairs)
becomes `m.entries_view()`, and each closure of the chain after it takes the
pair: `{ t => …}` -> `{ pair => let (_, t) = pair; …}`, up to its `.map`.
`for t in m.values_view()` alike; and `m.keys_view()` becomes `m.keys()`.
From blood/: python3 bridge/tools/mapview.py bridge/x.blood …"""
import os, re, sys
H = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(H, 'auto.py')).read().rsplit('\nmain()', 1)[0]
A = {'__file__': os.path.join(H, 'auto.py'), '__name__': 'auto'}
exec(compile(src, 'auto.py', 'exec'), A)

KEEPS = ('filter', 'find')            # these give pairs again
ENDS = ('map', 'any', 'all', 'position', 'find_index')

def pair_at(s, brace):
    """The closure at `brace`, taking a pair."""
    m = re.compile(r'\{ (mut |move )?(\w+) =>').match(s, brace)
    if not m or m.group(2) == 'pair': return None
    return s[:brace] + '{ %spair => let (_, %s) = pair;' % (m.group(1) or '', m.group(2)) + s[m.end():]

def once(s):
    t = A['Text'](s)
    for m in re.finditer(r'\.values_view\(\)', s):
        i = m.start()
        if t.quoted[i]: continue
        line = s.rfind('\n', 0, i) + 1
        loop = re.match(r'\s*for (\w+) in ', s[line:])
        rest = s[m.end():]
        if loop and re.match(r' \{', rest):
            a = line + loop.start(1)
            return s[:a] + '(_, %s)' % loop.group(1) + s[a + len(loop.group(1)):i] + '.entries_view()' + rest
        spots, at, open_end = [], m.end(), True
        while True:
            q = re.compile(r'\s*\.(\w+)\(').match(s, at)
            if not q: break
            o = q.end() - 1; e = t.pair.get(o)
            if e is None: break
            name = q.group(1)
            if name in KEEPS + ENDS:
                if s[o + 1] == '{': spots.append(o + 1)
                else: print('  by hand:', s[line:s.find('\n', i)].strip()[:150])
            at = e + 1
            if name in ENDS: open_end = False; break
        if open_end:
            # `seq.flat_map(m.values_view(), { t => … })`
            q = re.compile(r'\)?, (?=\{ \w+ =>)').match(s, at)
            if q: spots.append(q.end())
        for b in sorted(spots, reverse=True):
            s = pair_at(s, b) or s
        return s[:i] + '.entries_view()' + s[m.end():]
    return None

for p in sys.argv[1:]:
    s = open(p).read(); n = 0
    while True:
        x = once(s)
        if x is None: break
        s = x; n += 1
    k = len(re.findall(r'\.keys_view\(\)', s)); s = s.replace('.keys_view()', '.keys()')
    if n or k: open(p, 'w').write(s); print(p, n, k)
