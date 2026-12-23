#!/usr/bin/env python3
"""The first mechanical pass over the drafts: what the drafter writes wrong
everywhere, mended by script. From `blood/`: python3 e2e/tools/pass1.py
Safe to run again: each step looks for the wrong form only."""
import glob, os, re, sys
sys.path.insert(0, os.path.dirname(__file__))
from text import Text

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
# the separators that join texts; every other join is a path's
SEPARATORS = {'&', ', ', '\\n', ',', ' | ', '\\n  ', '|', '; ', ' && ', ' / ', '', '/', ' ', ')}\\n', '-', '.', ':', '\\n\\n', '\\r\\n', ' · ', '"'}


def rust_of(path):
    """The Rust file a draft was made of."""
    p = os.path.relpath(path, 'e2e')[:-len('.blood')]
    if p.endswith('_tests'): p = p[:-len('_tests')]
    for c in (p, p.replace('hosted/tests', 'hosted/tests')):
        f = os.path.join(ROOT, 'crates/e2e/src', c + '.rs')
        if os.path.exists(f): return f


def outside(t, m): return not t.quoted[m.start()]


def swap(s, pattern, new, flags=0):
    """`re.sub` that leaves strings and comments alone."""
    t = Text(s)
    return re.sub(pattern, lambda m: m.group(0) if t.quoted[m.start()] else (new(m) if callable(new) else m.expand(new)), s, flags=flags)


def skips(s, path):
    """`s.skip("label", "why")` had become `seq.after(s, "label")`, its reason lost."""
    r = rust_of(path)
    if not r or 'seq.after(s, ' not in s: return s
    src = open(r).read()
    word = r'"(?:[^"\\]|\\.)*"'
    pattern = r'\bs\s*\.skip\(\s*(' + word + r'|&?format!\((?:[^()"]|' + word + r'|\([^()]*\))*\)|&?[\w.:]+(?:\[\d+\])?),\s*(' + word + r'|&format!\(' + word + r'\)|[A-Z_]+),?\s*\)'
    whys = re.findall(pattern, src)
    if len(whys) != len(re.findall(r'\bs\s*\.skip\(', src)): print('skips not read:', path)
    n = iter(whys)
    def one(m):
        why = next(n)[1]
        if why.startswith('&format!('): why = re.sub(r'\{(\w+)\}', r'${\1}', why[len('&format!('):-1])
        return f's.skip({m.group(1)}, {why})'
    out = re.sub(r'(?<![\w.])seq\.after\(s, (' + word + r'|[\w.]+(?:\[\d+\])?)\)', one, s)
    left = sum(1 for _ in n)
    if left: print('skips not placed:', path, left)
    return out


def joins(s):
    t = Text(s); out = []
    for m in re.finditer(r'std\.text\.join\(', s):
        if t.quoted[m.start()]: continue
        o = m.end() - 1; e = t.pair[o]
        k = re.search(r', "((?:[^"\\]|\\.)*)"$', s[o:e])
        if k and k.group(1) in SEPARATORS: continue
        if not k and re.search(r', (sep|by|glue|joiner)$', s[o:e]): continue
        out.append(m.start())
    for a in reversed(out): s = s[:a] + 'paths.join(' + s[a + len('std.text.join('):]
    return s


def ranges(s):
    """`x.get_view(a..b)`: a part, or nothing when it is out of range."""
    while True:
        t = Text(s)
        for m in re.finditer(r'\.get_view\(', s):
            if t.quoted[m.start()]: continue
            o = m.end() - 1; e = t.pair[o]; x = s[o + 1:e]
            d = next((k for k in range(len(x) - 1) if x.startswith('..', k) and not t.quoted[o + 1 + k] and t.around(o + 1 + k) == o), None)
            if d is None: continue
            # the receiver: back over the postfix chain
            b = m.start()
            while b > 0:
                c = s[b - 1]
                if c in ')]' and not t.quoted[b - 1]: b = t.pair[b - 1]
                elif c == '"': b = t.ends[b - 1]
                elif re.match(r'[\w.?]', c): b -= 1
                else: break
            rcv, lo, hi = s[b:m.start()], x[:d].strip(), x[d + 2:].strip()
            if hi.startswith('='): hi = hi[1:] + ' + 1'
            new = f'seq.reach({rcv}, {lo or "0"}, ' + (f'.Some({hi})' if hi else '.None') + ')'
            s = s[:b] + new + s[e + 1:]
            break
        else: return s


def catches(s):
    """`x catch { … }.field` is read as the block's field: parentheses."""
    while True:
        t = Text(s)
        for m in re.finditer(r' catch \{', s):
            if t.quoted[m.start() + 1]: continue
            e = t.pair[m.end() - 1]
            if s[e + 1:e + 2] != '.': continue
            # back to where the expression starts: its bracket, `= ` or line
            o = t.around(m.start()); l = s.rfind('\n', 0, m.start()) + 1
            k = list(re.finditer(r'((?<![=!<>])= |return |\()', s[max(o, l):m.start()]))
            eq = [x for x in k if x.group(1) in ('= ', 'return ')]
            b = max(o + 1, l) if not eq or max(o, l) + eq[-1].start() < o else max(o, l) + eq[-1].end()
            while s[b] == ' ': b += 1
            s = s[:b] + '(' + s[b:e + 1] + ')' + s[e + 1:]
            break
        else: return s


def ensures(s, path):
    """`ensure!(cond)` with no words of its own says anyhow's."""
    if 'ensure!(' not in s: return s
    src = open(rust_of(path)).read()
    says = [m.group(1) for m in re.finditer(r'\bensure!\((.*)\);\n', src) if re.fullmatch(r'.*== 200', m.group(1))]
    n = iter(says)
    def one(m):
        said = next(n).replace('\\', '\\\\').replace('"', '\\"').replace('$', '\\$')
        return f'if !({m.group(1)}) {{ fail base.oops("Condition failed: `{said}`") }}\n'
    out = swap(s, r'(?:anyhow::)?ensure!\((.*)\)\n', one)
    if sum(1 for _ in n): print('ensures not placed:', path)
    return out


def main():
    for path in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
        if path.endswith(('package.blood', '_embeds.blood')): continue
        was = s = open(path).read()
        ns = re.search(r'^namespace ([\w.]+)', s, re.M).group(1)
        s = skips(s, path)
        if path.endswith('_tests.blood'):
            up = ns.rsplit('.', 1)[0] if ns.rsplit('.', 1)[1] in ('tests',) else ns
            s = re.sub(r'(?<![\w.])super\.super\.', up.rsplit('.', 1)[0] + '.', s)
            s = re.sub(r'(?<![\w.])super\.', up + '.', s)
        s = swap(s, r"(?<!\w)b('(?:\\[^u]|[^'\\])')", r'\1')
        s = swap(s, r'\[\.\.\]', '')
        s = swap(s, r'\n *#\[cfg\(unix\)\]', '')
        s = swap(s, r'cfg!\(target_os = "macos"\)', '(os.name() == "macos")')
        s = swap(s, r'!cfg!\(target_os = "linux"\)', 'os.name() != "linux"')
        s = ensures(s, path)
        s = swap(s, r'\(let ', '(let ')
        s = joins(s)
        s = ranges(s)
        s = catches(s)
        if s != was: open(path, 'w').write(s)


main()
