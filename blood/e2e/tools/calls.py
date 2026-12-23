#!/usr/bin/env python3
"""What a call of e2e's own functions asks of its caller, by their names:

    python3 e2e/tools/calls.py [--dry]      from blood/

- a function that cannot fail in the Rust and does here (a fake asked for, a
  panic said as a failure) is asked with `?`, and so are its callers' callers;
- a Rust Result kept (`let r = api.signed(…)`, no `?` there) is `try`;
- who asks for a service says `needs { e2e.All }`.
Its text is what the Rust says (crates/e2e), so run it on lanes as drafted."""
import glob, os, re, sys
sys.path.insert(0, 'e2e/tools')
from text import Text, back

HEAD = re.compile(r'^((?:pub |priv |@inline )*)fn ((?:[A-Z]\w*(?:<[^>]*>)?\.)?\w+)(<[^(]*>)?\(', re.M)
# services asked for outside e2e
ASKS = r'(?<![\w.])(clock\.now|std\.sys\.\w+\.\w+|files\.\w+|http\.Client\.new|net\.\w+|wsock\.connect|child\.\w+|task\.\w+|fragment\.nip98\.Keys\.generate|e2e\.(key|look|sleep|since|wall|print|on_macos|asked|beside)|os\.random\w*|proc\.\w+)\('
STD = set('get read send close open start wait find text next push free clone len map filter any all take put set at new on hold keep state names name run stop until done ran asked say said'.split())


def rust():
    """Every function of crates/e2e: (module, name) -> whether it answers a Result."""
    out = {}
    for p in glob.glob('../crates/e2e/src/**/*.rs', recursive=True):
        ns = os.path.relpath(p, '../crates/e2e/src')[:-3].replace('/mod', '').replace('/', '.')
        s = open(p).read()
        imp = [(m.start(), m.group(1)) for m in re.finditer(r'^impl(?:<[^>]*>)? (?:\w+ for )?(\w+)', s, re.M)]
        for m in re.finditer(r'^( *)(?:pub(?:\([a-z]+\))? )?(?:async )?fn (\w+)', s, re.M):
            i = s.index('(', m.end()) if '(' in s[m.end():m.end() + 200] else m.end()
            d, j = 0, i
            while j < len(s):
                d += s[j] in '([{'; d -= s[j] in ')]}'
                j += 1
                if d == 0: break
            k = re.search(r'\{|;', s[j:]); sig = s[j:j + k.start()]
            t = ''
            if m.group(1):
                w = [n for a, n in imp if a < m.start()]
                t = w[-1] + '.' if w else ''
            out[(ns, t + m.group(2))] = 'Result<' in sig or 'Result {' in sig
    return out


class Fn:
    def __init__(self, path, ns, t, m):
        s = t.s
        self.path, self.ns, self.name = path, ns, re.sub(r'<[^>]*>', '', m.group(2))
        self.a, o = m.start(), m.end() - 1
        self.close = t.pair[o]
        # the body's bracket: the last ` {` of the signature's line
        nl = s.find('\n', self.close); line = s[self.close:nl if nl > 0 else len(s)]
        self.fails = re.search(r' fails \{ ([^{}]*) \}', line); self.fails = self.fails and self.fails.group(1)
        self.needs = re.search(r' needs \{ ([^{}]*) \}', line); self.needs = self.needs and self.needs.group(1)
        k = self.close + 1
        while True:
            k = s.index('{', k)
            if re.search(r'(needs|fails|from) $', s[self.close:k]): k = t.pair[k] + 1; continue
            break
        self.body, self.end = k, t.pair[k]
        self.answers = re.search(r' -> (.*?)(?: from \{| needs \{| fails \{| requires | \{)', s[self.close:self.body + 1])
        self.answers = self.answers.group(1) if self.answers else ''
        self.params = dict(re.findall(r'(?:^|, |\()(?:mut |move )?(\w+): (?:view )?([\w.]+)', s[o:self.close]))
        self.inline = '@inline' in m.group(1)


def main():
    dry = '--dry' in sys.argv
    was_result = rust()
    texts, fns, spaces = {}, [], {}
    for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
        if p.endswith('_embeds.blood') or p.endswith('package.blood') or '/tools/' in p: continue
        s = open(p).read(); t = texts[p] = Text(s)
        spaces[p] = re.search(r'^namespace (\S+)', s, re.M).group(1)
        fns += [Fn(p, spaces[p], t, m) for m in HEAD.finditer(s) if not t.quoted[m.start()]]
    by = {}
    for f in fns: by[f.ns + '.' + f.name] = f
    methods = {}
    for f in fns:
        if '.' in f.name: methods.setdefault(f.name.split('.')[1], []).append(f)

    def result(f):
        """Whether the Rust's answered a Result: None for one it had not (a lifted closure)."""
        m = re.sub(r'^(fragment\.)?e2e\.?', '', f.ns)
        n = f.name
        for k in ((m, n), ('main', n), ('api', n), ('browser', n), ('store', n), ('lanes', n)):
            if k in was_result: return was_result[k]
        # a lifted closure is `<fn>_<closure>`
        return None

    def target(p, f, head):
        """The function a call's head names."""
        parts = head.split('.')
        if len(parts) == 1: return by.get(spaces[p] + '.' + head)
        if head in by: return by[head]
        if spaces[p] + '.' + head in by: return by[spaces[p] + '.' + head]
        name, recv = parts[-1], parts[-2]
        c = methods.get(name)
        if not c: return None
        ty = None
        if f and len(parts) == 2 and recv in f.params: ty = f.params[recv].split('.')[-1]
        elif recv == 'api': ty = 'Api'
        elif recv == 's': ty = 'Suite'
        elif recv in ('b', 'chrome', 'browser', 'phone_browser', 'second', 'desktop') and any(x.name == 'Browser.' + name for x in c): ty = 'Browser'
        if ty: return next((x for x in c if x.name == ty + '.' + name), None)
        return c[0] if len(c) == 1 and name not in STD else None

    # every call: (path, the function around it, its target, where it starts, its closing bracket)
    calls = []
    for p, t in texts.items():
        mine = sorted((f for f in fns if f.path == p), key=lambda f: f.a)
        for m in re.finditer(r'(?<![\w.$"])((?:\w+\.)*[a-z_]\w*)(<[^()=]*>)?\(', t.s):
            o = m.end() - 1
            if t.quoted[m.start()] or o not in t.pair or re.search(r'\bfn $', t.s[:m.start()][-4:]): continue
            f = next((f for f in mine if f.a <= m.start() <= f.end), None)
            if f and m.start() < f.body: continue
            g = target(p, f, m.group(1))
            if g and g is not f: calls.append((p, f, g, m.start(), t.pair[o]))
            elif g: calls.append((p, f, g, m.start(), t.pair[o]))
        for m in re.finditer(r'(?<=[)\]?])\.([a-z_]\w*)\(', t.s):  # a step of a chain
            o = m.end() - 1
            if t.quoted[m.start()] or o not in t.pair: continue
            c = methods.get(m.group(1))
            if not c or len(c) != 1 or m.group(1) in STD: continue
            f = next((f for f in mine if f.a <= m.start() <= f.end), None)
            if not f or m.start() < f.body: continue
            if re.match(r'(s|me)\.(ai|workos|stripe|push|mail|fake|upstream|openrouter|observability)\(\)', t.s[back(t, m.start()):]): continue  # a fake's own
            calls.append((p, f, c[0], back(t, m.start()), t.pair[o]))

    edits = {p: [] for p in texts}
    # what fails here and did not there
    newly = {id(f) for f in fns if f.fails and result(f) is False and 'Result<' not in f.answers}
    grown = set()
    def bare(t, e): return not re.match(r'\?(?!\?)', t.s[e + 1:e + 3])
    while True:
        more = []
        for f in fns:
            if f.fails or id(f) in newly or 'Result<' in f.answers or f.inline: continue
            t = texts[f.path]; b = t.s[f.body:f.end]
            says = any(not t.quoted[f.body + m.start()] for m in re.finditer(r'\be2e\.(must|sure|hold|broke)\(', b)) or any(not t.quoted[f.body + m.start()] for m in re.finditer(r'\bs\.\w+\(\)\?\.', b))
            asks = any(c[1] is f and id(c[2]) in newly and bare(t, c[4]) and not t.s[:c[3]].endswith('try ') for c in calls)
            if says or asks: more.append(f)
        if not more: break
        for f in more: newly.add(id(f)); grown.add(id(f))
    kept = 0
    for p, f, g, a, e in calls:
        t = texts[p]; s = t.s
        if not bare(t, e) or s[:a].endswith('try '): continue
        rest = s[e + 1:e + 40]
        if rest.startswith(' catch '): continue
        if id(g) in newly: edits[p].append((e + 1, 1, '?')); continue
        if not g.fails: continue
        if re.match(r'\s*\?\? ', rest): continue
        # the tail of a function that fails
        after = s[e + 1:]
        if f and (f.fails or id(f) in newly) and re.match(r'\s*\n\}', after) and s[max(0, a - 5):a] == '\n    ' and 'Result<' not in f.answers:
            edits[p].append((e + 1, 1, '?')); continue
        line = s[s.rfind('\n', 0, a) + 1:a]
        if re.match(r'\s*(return )?$', line) and re.match(r'\n', after) and 'Result<' not in (f.answers if f else ''):
            edits[p].append((e + 1, 1, '?')); continue
        kept += 1
        edits[p] += [(a, 1, '(try '), (e + 1, 0, ')')]
        # `(try f()).map(…) ?? x`: a Result is no Option
        end, steps = t.chain(a)
        names = [x[1] for x in steps if x[0] > e]
        if names and re.match(r'\s*\?\? ', s[end:]) and all(n in ('map', 'and_then', 'filter') for n in names): edits[p].append((end, 2, '.ok()'))
    # the rows
    holds = {id(f) for f in fns if f.needs}
    rows = set()
    while True:
        more = []
        for f in fns:
            if id(f) in holds or f.name == 'main': continue
            t = texts[f.path]
            if any(c[1] is f and id(c[2]) in holds for c in calls) or any(not t.quoted[f.body + m.start()] for m in re.finditer(ASKS, t.s[f.body:f.end])): more.append(f)
        if not more: break
        for f in more: holds.add(id(f)); rows.add(id(f))
    for f in fns:
        s = texts[f.path].s
        row = (' needs { e2e.All }' if id(f) in rows else '')
        fail = ' fails { base.Oops }' if id(f) in grown else ''
        if not row and not fail: continue
        k = re.search(r' fails \{', s[f.close:f.body])
        if row and k: edits[f.path].append((f.close + k.start(), 1, row))
        elif row or fail: edits[f.path].append((f.body - 1, 1, row + fail))
    print(len(calls), 'calls;', len(newly), 'fail here alone,', len(grown), 'of them said now;', kept, 'kept Results;', len(rows), 'rows')
    if dry:
        for f in fns:
            if id(f) in grown: print(f.ns.split('.')[-1], f.name, end='; ')
        return
    for p, es in edits.items():
        if not es: continue
        # insertions only: at one place, what closes comes before what opens
        out, at = [], 0
        for i, _, new in sorted(set(es)): out += [texts[p].s[at:i], new]; at = i
        open(p, 'w').write(''.join(out) + texts[p].s[at:])


main()
