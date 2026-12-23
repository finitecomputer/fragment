#!/usr/bin/env python3
"""The third pass: names of other modules the drafter left bare, `super`,
type aliases, `matches!(x, p if a || b)`, and what a test file may see."""
import glob, os, re, sys, collections
sys.path.insert(0, os.path.dirname(__file__))
from text import Text, swap, put
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
FILES = [p for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)) if not p.endswith(('package.blood', '_embeds.blood', 'waits.blood', 'here.blood'))]
texts = {p: open(p).read() for p in FILES}
space = {p: re.search(r'^namespace ([\w.]+)', s, re.M).group(1) for p, s in texts.items()}

# every public constant of the packages, by its last name
consts = collections.defaultdict(set)
for f in glob.glob('*/**/*.blood', recursive=True):
    if '_tests' in f: continue
    ns = None
    for l in open(f, errors='ignore'):
        m = re.match(r'namespace ([\w.]+)', l)
        if m: ns = m.group(1); continue
        m = re.match(r'(?:pub |priv )?const ([A-Z][A-Z_0-9]*):', l)
        if m and ns: consts[m.group(1)].add(ns)

def uses(path):
    """name -> the module its Rust file imports it from."""
    r = os.path.join(ROOT, 'crates/e2e/src', os.path.relpath(path, 'e2e')[:-6] + '.rs')
    out = {}
    if not os.path.exists(r): return out
    src = open(r).read()
    def walk(prefix, tree):
        tree = tree.strip()
        m = re.match(r'^((?:\w+::)*)\{(.*)\}$', tree, re.S)
        if m:
            d, a = 0, 0; inner = m.group(2)
            for i, c in enumerate(inner + ','):
                if c == '{': d += 1
                elif c == '}': d -= 1
                elif c == ',' and d == 0:
                    if inner[a:i].strip(): walk(prefix + m.group(1), inner[a:i])
                    a = i + 1
            return
        full = prefix + tree
        m = re.match(r'(.*?)(\w+)(?: as (\w+))?$', full, re.S)
        if m: out[m.group(3) or m.group(2)] = m.group(1) + m.group(2)
    for m in re.finditer(r'^\s*(?:pub(?:\([a-z]+\))? )?use ([^;]+);', src, re.M): walk('', m.group(1))
    return out

def blood_path(rust, path):
    p = rust.split('::'); ns = space[path].split('.')
    if p[0] == 'crate': p = ['fragment', 'e2e'] + p[1:]
    elif p[0] == 'super':
        while p[0] == 'super': ns = ns[:-1]; p = p[1:]
        p = ns + p
    elif p[0] == 'self': p = ns + p[1:]
    elif p[0].startswith('fragment_'): p = ['fragment', p[0][9:]] + p[1:]
    return '.'.join(p)

missing = collections.Counter()
for p in FILES:
    s = texts[p]
    # modules that sit under another
    for f, up in (('lanes/chat_polish.blood', 'fragment.e2e.lanes.chat'), ('lanes/brain_ingest.blood', 'fragment.e2e.lanes.brain'), ('lanes/brain_parent.blood', 'fragment.e2e.lanes.brain')):
        if p == 'e2e/' + f:
            s = re.sub(r'(?<![\w.])super\.super\.', 'fragment.e2e.lanes.', s)
            s = re.sub(r'(?<![\w.])super\.', up + '.', s)
    own = set(re.findall(r'^(?:pub |priv )?const ([A-Z][A-Z_0-9]*):', s, re.M))
    for q in FILES:
        if space[q] == space[p]: own |= set(re.findall(r'^(?:pub |priv )?const ([A-Z][A-Z_0-9]*):', texts[q], re.M))
    e = p.replace('.blood', '_embeds.blood')
    if os.path.exists(e): own |= set(re.findall(r'^(?:pub |priv )?const ([A-Z][A-Z_0-9]*):', open(e).read(), re.M))
    use = uses(p); t = Text(s); edits = []
    for m in re.finditer(r'(?<![\w.\\$])(\$)?([A-Z][A-Z_0-9]+)\b(?!\s*:|\w|\.[A-Z])', s):
        n, k = m.group(2), m.start(2)
        dollar = m.group(1)
        if n in own or t.quoted[k] and not dollar: continue
        if dollar and not t.quoted[m.start()]: continue
        if dollar and s[m.start() - 1:m.start()] == '\\': continue
        where = None
        if n in use: where = blood_path(use[n], p)
        elif len(consts[n]) == 1: where = next(iter(consts[n])) + '.' + n
        if where is None:
            if n in consts or dollar: missing[(n, p)] += 1
            continue
        edits.append((m.start(), m.end(), '${' + where + '}' if dollar else where))
    s = put(s, edits)
    # `(x is .Some(e) && a || b)`: the guard's `||` is inside the match
    t = Text(s); edits = []
    for o, e in t.pair.items():
        if o > e or s[o] != '(' or t.quoted[o]: continue
        d, i, isat, ands, ors = 0, o + 1, None, None, None
        while i < e:
            if i in t.starts: i = t.starts[i] + 1; continue
            if t.quoted[i]: i += 1; continue
            if i in t.pair and t.pair[i] > i: i = t.pair[i] + 1; continue
            if s.startswith(' is ', i) and isat is None: isat = i
            if s.startswith('&& ', i) and ands is None and isat: ands = i
            if s.startswith('|| ', i) and ors is None: ors = i
            i += 1
        if isat and ands and ors and ands < ors: edits.append((ands + 3, ands + 3, '(')); edits.append((e, e, ')'))
    for a, b, new in sorted(edits, reverse=True): s = s[:a] + new + s[b:]
    if edits: print('guard:', p, len(edits) // 2)
    # type aliases: the type, written out
    for m in list(re.finditer(r'^priv type (\w+) = (.*)\n', s, re.M)):
        n, ty = m.groups()
        if n == 'Deliver': continue
        s = s.replace(m.group(0), '')
        s = re.sub(r'(?<![\w."])' + n + r'\b(?=[>,)\]]| \{| fails| needs| =|$)', lambda _: ty, s, flags=re.M)
        for q in FILES:
            if q.endswith('_tests.blood') and space[q] == space[p]: texts[q] = re.sub(r'(?<![\w.])' + n + r'\b(?=[>,)\]]| =)', lambda _: ty, texts[q])
    texts[p] = s

# what another file names may not be `priv`
named = collections.Counter()
for p, s in texts.items():
    for m in re.finditer(r'(?<![\w.])fragment\.e2e((?:\.\w+)+)', s): named[('fragment.e2e' + m.group(1), p)] += 1
wanted = collections.defaultdict(set)
for (n, p), _ in named.items(): wanted[n].add(p)
for p in FILES:
    def show(m):
        full = space[p] + '.' + m.group(2)
        others = [q for w, qs in wanted.items() if w == full or w.startswith(full + '.') for q in qs if q != p]
        return m.group(1) + ' ' + m.group(2) if others else m.group(0)
    texts[p] = re.sub(r'^priv (fn|const|struct|enum) ([\w]+(?:\.\w+)?)', show, texts[p], flags=re.M)
for (n, p), c in missing.most_common(): print('no home:', n, p, c, sorted(consts[n])[:4])
for p, s in texts.items(): open(p, 'w').write(s)
