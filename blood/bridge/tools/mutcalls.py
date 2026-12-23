"""Writes `mut` at each call of a function of FILE whose first or later parameter is `mut`
and whose argument is a plain name. python3 bridge/tools/mutcalls.py FILE… (from blood/)"""
import re, sys

def args(s, i):
    """s[i] is after the '(': the arguments' spans, up to its ')'."""
    d, out, a = 0, [], i
    while True:
        c = s[i]
        if c == '"':
            i += 1
            while s[i] != '"': i += 2 if s[i] == '\\' else 1
        elif c in '([{': d += 1
        elif c in ')]}':
            if d == 0: out.append((a, i)); return out
            d -= 1
        elif c == ',' and d == 0: out.append((a, i)); a = i + 1
        i += 1

for f in sys.argv[1:]:
    s = open(f).read(); n = 0
    fns = {}
    for m in re.finditer(r'(?m)^(?:pub |priv )?fn (\w+)\(', s):
        ps = [s[a:b].strip() for a, b in args(s, m.end())]
        at = [i for i, p in enumerate(ps) if p.startswith('mut ')]
        if at: fns[m.group(1)] = at
    if fns:
        spots = []
        for m in re.finditer(r'(?<![\w.])(?<!fn )(' + '|'.join(fns) + r')\(', s):
            sp = args(s, m.end())
            for i in fns[m.group(1)]:
                if i < len(sp):
                    a, b = sp[i]; w = s[a:b]
                    if re.fullmatch(r'\s*[a-z_]\w*', w): spots.append(a + len(w) - len(w.lstrip()))
        for a in sorted(set(spots), reverse=True): s = s[:a] + 'mut ' + s[a:]; n += 1
    open(f, 'w').write(s); print(f, n)
