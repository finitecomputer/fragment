#!/usr/bin/env python3
"""A `const NAME` declared inside a Rust fn had become `let name`, its uses
left as `NAME`. It becomes a constant of the file: `NAME`, or `FN_NAME` where
the file has another by that name. python3 e2e/tools/consts.py"""
import glob, os, re, sys
sys.path.insert(0, os.path.dirname(__file__))
from text import Text, definition
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))

def rust_fns(src):
    """(fn name, start, end) of each fn, by its closing brace at its own indent."""
    for m in re.finditer(r'^( *)(?:pub(?:\([a-z]+\))? )?(?:async )?fn (\w+)', src, re.M):
        e = src.find('\n' + m.group(1) + '}\n', m.end())
        yield m.group(2), m.start(), e if e > 0 else len(src)

for path in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
    r = os.path.join(ROOT, 'crates/e2e/src', os.path.relpath(path, 'e2e')[:-6] + '.rs')
    if not os.path.exists(r): continue
    src = open(r).read(); s = open(path).read(); was = s
    top = set(re.findall(r'^(?:pub(?:\([a-z]+\))? )?const ([A-Z_0-9]+):', src, re.M))
    inner = [(f, m.group(1)) for f, a, e in rust_fns(src) for m in re.finditer(r'^\s+const ([A-Z_0-9]+):', src[a:e], re.M)]
    inner = list(dict.fromkeys(inner))
    names = [n for _, n in inner]
    for f, n in inner:
        low = n.lower()
        m = None
        for x in re.finditer(r'^ *(?:pub |priv )*fn (?:\w+\.)?' + f + r'\b', s, re.M):
            d = definition(s, x.end())
            k = re.search(r'^( *)let ' + low + r': ([^\n=]+) = ', s[d[0]:d[1]], re.M)
            if k: m = (d, k); break
        if not m: print('no let', path, f, n); continue
        d, k = m
        t = Text(s)
        # to the end of its value: the line whose brackets are closed
        i = d[0] + k.end(); j = i
        while True:
            if j in t.starts: j = t.starts[j] + 1; continue
            if s[j] in '([{' and j in t.pair: j = t.pair[j] + 1; continue
            if s[j] == '\n': break
            j += 1
        value = s[i:j]
        new = n if n not in top and names.count(n) == 1 else f.upper() + '_' + n
        body = s[d[0]:d[1]]
        a, b = d[0] + k.start() - d[0], j - d[0]
        doc = re.search(r'(?:^ *//[^\n]*\n)*\Z', body[:a], re.M).group(0)
        a -= len(doc)
        ind = k.group(1)
        lines = (doc + body[a + len(doc):b]).split('\n')
        const = '\n'.join(l[len(ind):] if l.startswith(ind) else l for l in lines)
        const = re.sub(r'^let ' + low + ':', f'priv const {new}:', const, flags=re.M)
        const = re.sub(r'^// ?', '/// ', const, flags=re.M)
        rest = body[:a] + body[b + 1:]
        u = Text(rest); out = []; last = 0
        for w in re.finditer(r'\b' + n + r'\b', rest):
            p = w.start()
            if u.quoted[p] and rest[p - 1:p] != '$': continue
            if rest[p - 1:p] == '$' and new != n or rest[p - 1:p] == '$': out.append((p - 1, w.end(), '${' + new + '}')); continue
            out.append((p, w.end(), new))
        for x, y, z in reversed(out): rest = rest[:x] + z + rest[y:]
        lows = [w.start() for w in re.finditer(r'(?<![\w.])' + low + r'\b', rest) if not Text(rest).quoted[w.start()]]
        if not out: print('UNUSED?', path, f, n, 'lower uses', len(lows))
        # above the fn's own words
        at = d[0]
        while True:
            p = s.rfind('\n', 0, at - 1) + 1
            if s[p:at].startswith('///') or s[p:at].startswith('@'): at = p
            else: break
        if s[d[0]:d[0] + 1] == ' ': print('in an impl', path, f, n); continue
        s = s[:at] + const + '\n\n' + s[at:d[0]] + rest + s[d[1]:]
    if s != was: open(path, 'w').write(s)
