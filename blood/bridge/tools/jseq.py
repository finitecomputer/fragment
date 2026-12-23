#!/usr/bin/env python3
"""`js.at(v, "k") == x` where `x` is no JSON value: `x` is made one (Rust's
`v["k"] == "x"`), everywhere in the files named. From the checkout's root:
    python3 blood/bridge/tools/jseq.py bridge/x.blood …"""
import importlib.util, os, re, sys
H = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(H, 'auto.py')).read().rsplit('\nmain()', 1)[0]
A = {'__file__': os.path.join(H, 'auto.py'), '__name__': 'auto'}
exec(compile(src, 'auto.py', 'exec'), A)
for p in sys.argv[1:]:
    if not p.endswith('.blood'): continue
    f = os.path.join(A['ROOT'], p); s = open(f).read(); n = 0
    while True:
        t = A['Text'](s); did = False
        for m in reversed(list(re.finditer(r'\bjs\.(at|nth)\(', s))):
            i = m.start()
            if t.quoted[i]: continue
            end, steps = t.chain(i)
            if len(steps) != 1: continue
            q = re.match(r' (==|!=) ', s[end:])
            if not q: continue
            a = end + 4; e, _ = t.chain(a)
            x = s[a:e]
            if re.search(r'\n\s*\.(Some|None|Ok|Err)\b', x):  # the next line's value, no step of this chain
                x = x[:re.search(r'\n\s*\.(Some|None|Ok|Err)\b', x).start()]; e = a + len(x)
            const = re.match(r'[A-Z_][A-Z0-9_]*(?= \{)', x)  # an `if`'s own block, no closure
            if const: x, e = const.group(0), a + const.end()
            if x.startswith(('js.', '.None', '.Some', '.Null', '.Err', '.Ok', 'std.json.')) or not x: continue
            s = s[:a] + ('js.text(' if x[0] == '"' else 'js.of(') + x + ')' + s[e:]; n += 1; did = True
        break
    if n: open(f, 'w').write(s); print(p, n)
