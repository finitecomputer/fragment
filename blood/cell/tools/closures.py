#!/usr/bin/env python3
"""A closure can't be kept in a `let`: each one is written where it is used.
A call `name(a, b)` becomes the closure's body with its parameters put in, the
name alone (a function's argument) becomes the closure itself. One used in many
places, or too long, is left for a person: it becomes a `priv fn`.
From the checkout's root: python3 blood/cell/tools/closures.py [FILE …]"""
import os, re, sys
H = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(H, 'auto.py')).read().rsplit('\nmain()', 1)[0]
A = {'__file__': os.path.join(H, 'auto.py'), '__name__': 'auto'}
exec(compile(src, 'auto.py', 'exec'), A)
Text = A['Text']
USES, LONG = 8, 170


def commas(t, a, b):
    """The pieces of s[a:b] between its own commas."""
    s, out, at, i = t.s, [], a, a
    while i < b:
        if s[i] in '([{' and not t.quoted[i] and i in t.pair: i = t.pair[i]
        elif s[i] == ',' and not t.quoted[i]: out.append(s[at:i].strip()); at = i + 1
        i += 1
    last = s[at:b].strip()
    return out + ([last] if last else [])


def names(text):
    """The names a text reads: no field after a dot, no string's words."""
    t = Text(text)
    out = {m.group(0) for m in re.finditer(r'\b[a-z_]\w*\b', text)
           if not t.quoted[m.start()] and text[m.start() - 1:m.start()] != '.'}
    return out | {m.group(1) for m in re.finditer(r'\$([a-z_]\w*)', text)}


def put(body, given):
    """The body with each parameter's argument in its place."""
    t, out, at = Text(body), [], 0
    for m in re.finditer(r'\$([a-z_]\w*)|\b[a-z_]\w*\b', body):
        i = m.start()
        if m.group(1):
            if not t.quoted[i] or m.group(1) not in given: continue
            a = given[m.group(1)]
            new = a[1:-1] if re.fullmatch(r'"[^"$\\]*"', a) else ('$' + a if re.fullmatch(r'[a-z_]\w*', a) else '${' + a + '}')
        else:
            if t.quoted[i] or m.group(0) not in given or body[i - 1:i] == '.': continue
            if re.match(r':(?!:)', body[m.end():]): continue
            a = given[m.group(0)]
            whole = re.search(r'(^|[(,\[{]|=>|=)\s*$', body[:i]) and re.match(r'\s*($|[),\]}])', body[m.end():])
            end, _ = Text(a).chain(0) if a else (0, [])
            new = a if whole or end == len(a) and not re.match(r'(!|-|try |move )', a) else '(' + a + ')'
            if t.shorthand(i): new = m.group(0) + ': ' + a
        out.append(body[at:i]); out.append(new); at = m.end()
    return ''.join(out) + body[at:]


def one(s, skip):
    t = Text(s)
    for m in re.finditer(r'^([ ]*)let (\w+)(?:: [^=\n]*)? = (?:move )?\{', s, re.M):
        if t.quoted[m.start(2)] or m.start() in skip: continue
        o, name = m.end() - 1, m.group(2)
        c = t.pair.get(o)
        if c is None: continue
        inner = s[o + 1:c]
        p = re.match(r'\s*((?:(?:mut |move )?\w+(?:: [^=]*?)?(?:, )?)*)\s*=>', inner)
        if not p: continue
        why = None
        params = []
        for q in commas(Text(p.group(1)), 0, len(p.group(1))):
            params.append(re.match(r'(?:mut |move )?(\w+)', q).group(1))
        body = inner[p.end():]
        lines = body.strip('\n').rstrip()
        flat = body.strip()
        many = '\n' in flat
        stop = t.pair[t.around(m.start())] if t.around(m.start()) >= 0 else len(s)
        uses = [u for u in re.finditer(r'\b' + name + r'\b', s[c:stop])]
        uses = [c + u.start() for u in uses if not t.quoted[c + u.start()] and s[c + u.start() - 1] != '.'
                and not re.match(r'\s*:(?!:)', s[c + u.end():]) ]
        again = re.search(r'\blet (?:mut )?' + name + r'\b', s[c:stop])
        if name == 'fragment': uses = [u for u in uses if s[u + len(name)] == '(']  # the package's own name too
        if again: uses = [u for u in uses if u < c + again.start()] if not re.search(r'\b' + name + r'\b', s[c + again.end():].split('\n')[0]) else None
        if uses is None: skip.add(m.start()); print('  again', name); continue
        edits, alone = [], inner
        if len(uses) > USES or len(flat) > LONG and len(uses) > 1: why = f'{len(uses)} uses of {len(flat)} bytes'
        if re.search(r'\breturn\b', body): why = 'returns'
        if s[t.around(m.start())] == '{' and re.search(r'\$' + name + r'\b', s[c:stop]): why = 'in a string'
        t2 = Text(flat)
        free = names(flat) - set(params) - {'try', 'fail', 'catch', 'if', 'else', 'match', 'let', 'is', 'mut', 'move', 'for', 'in', 'loop', 'while', 'true', 'false'}
        end, _ = t2.chain(0) if flat else (0, [])
        chain = end == len(flat)
        asks = any(not t2.quoted[x.start()] and flat[x.start():x.start() + 2] != '??' and flat[x.start() - 1:x.start()] != '?'
                   for x in re.finditer(r'\?', flat))
        for u in uses:
            if why: break
            e = u + len(name)
            between = s[c:u]
            for x in re.finditer(r'\blet (?:mut )?(?:\(([^)]*)\)|(\w+))', between):
                bound = set(re.findall(r'\w+', x.group(1) or x.group(2)))
                if bound & free: why = f'{sorted(bound & free)} bound again before its use'
            if why: break
            if s[e] != '(':
                lit = '{' + inner + '}'
                if many:
                    if len(uses) > 1: why = 'long, and passed twice'; break
                edits.append((u, e, lit)); continue
            f = t.pair[e]
            args = commas(t, e + 1, f)
            if len(args) != len(params): why = 'other arguments'; break
            asked = s[f + 1:f + 2] == '?' and s[f + 1:f + 3] != '??'
            if asks and not asked: why = 'a ? inside, none at its use'; break
            given = {}
            for q, a in zip(params, args):
                n = len(re.findall(r'\b' + q + r'\b', flat))
                a = re.sub(r'^(mut|move) ', '', a)
                if n > 1 and not re.fullmatch(r'"[^"$]*"|[\w.]+|[\w.]+\(\)|-?\d+', a): why = f'{q} is read {n} times'; break
                if names(a) & (set(re.findall(r'\blet \(?(\w+)', flat)) | set(re.findall(r'[{,(] ?(\w+)(?:: [\w.]+)? =>', flat)) | set(re.findall(r'let \((\w+), (\w+)\)', flat) and sum(map(list, re.findall(r'let \((\w+), (\w+)\)', flat)), []))):
                    why = 'a name is bound inside too'; break
                given[q] = a
            if why: break
            new = put(flat, given)
            z = f + 1
            if many:
                if len(uses) > 1: why = 'long'; break
                if asked: z += 1
                if not re.search(r'(= |return |=> |\n\s*)$', s[:u]) or not re.match(r'\s*\n', s[z:]): why = 'long, inside an expression'; break
                if asked:  # its last value is a Result
                    why = 'long, with a ?'; break
                edits.append((u, z, '{' + put(body, given) + '}')); continue
            if asked:
                r = re.fullmatch(r'(?:std\.Result\.|Result\.|\.)Ok\((.*)\)', new, re.S)
                nt = Text(new)
                if new.startswith('try ') and nt.chain(4)[0] == len(new): new = new[4:] + '?'
                elif r and nt.pair.get(new.index('(')) == len(new) - 1: new = r.group(1) or '()'
                elif re.fullmatch(r'\.Err\((.*)\)', new, re.S): new = 'fail ' + new[5:-1]
                elif nt.chain(0)[0] == len(new) and not new.startswith('try '): new = new + '?'
                else: new = '(' + new + ')?'
                z += 1
                nt = Text(new); chained = new.startswith('fail ') or nt.chain(0)[0] == len(new)
            else: chained = Text(new).chain(0)[0] == len(new) and not re.match(r'(try |!|-|move )', new)
            whole = re.search(r'([(,\[]|=>|[^=!<>]=|\breturn|\bfail|\{)\s*$', s[:u]) and re.match(r'\s*?($|[),\]};]|\n(?!\s*[.?]))', s[z:])
            if not whole and not chained: new = '(' + new + ')'
            edits.append((u, z, new))
        if why or not uses:
            skip.add(m.start()); print(f'  left {name}: {why or "no use"}'); LEFT.append((why or 'no use').split(' ')[0]); continue
        for a, b, new in sorted(edits, reverse=True): s = s[:a] + new + s[b:]
        k = c + 1
        while s[k] in ' ;': k += 1
        if s[k] == '\n': k += 1
        # the comment above goes with the first use only if nothing else follows it
        return s[:m.start()] + s[k:], len(edits)
    return None


LEFT, done, put_in = [], 0, 0
files = [f for f in sys.argv[1:] if f.endswith('.blood')]
if not files:
    for d, _, fs in os.walk(os.path.join(A['ROOT'], 'cell')):
        files += [os.path.join(d, f) for f in fs if f.endswith('.blood')]
else: files = [os.path.join(A['ROOT'], f) for f in files]
for f in sorted(files):
    s, was = open(f).read(), None
    was, skip = s, set()
    print(os.path.relpath(f, A['ROOT']))
    while True:
        r = one(s, skip)
        if not r: break
        # what was skipped stands after the change: found again by its text
        s, n = r; done += 1; put_in += n; skip = set()
        LEFT_AT = len(LEFT)
    if s != was: open(f, 'w').write(s)
print(done, 'closures put at', put_in, 'uses')
