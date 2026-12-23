"""Closures bound with `let` become functions of their own.

    python3 blood/e2e/tools/closures.py TYPES.json [FILE…]     from blood/

Rust's lanes say a call once as `let get = |path| api.signed(…)` and use it by
name: Blood takes a closure only as a call's argument. Each becomes
`priv fn <its fn>_<its name>(what it captures, its parameters)` above its fn,
its calls name what it captured, and one handed on is `{ x => …(x) }`. Types
come from rust-analyzer (`rust.py`). Prints what it left alone, and why.
"""
import collections, glob, os, re, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, put
import rust

T = rust.Types()
DATA = rust.load(sys.argv[1])
ONLY = sys.argv[2:]
WORD = re.compile(r'[A-Za-z_]\w*')
KW = set('if else match while for loop return fail break continue let in is true false fn mut move try catch defer scope fork provide self'.split())
log = []


def heads(s):
    """Every fn and test of a file: (start, the `{` of its body, end, name)."""
    out = []
    for m in re.finditer(r'^(?:@\w+(?:\([^)]*\))? )?(?:pub |priv )?(?:(?:fn|test) )', s, re.M):
        l = s[m.end():s.find('\n', m.end())]
        n = re.match(r'"([^"]*)"|([\w.]+)', l)
        nl = s.find('\n', m.end())
        if s[nl - 1] != '{': continue
        e = s.find('\n}', nl - 1)
        if e < 0: continue
        out.append((m.start(), nl - 1, e + 1, n.group(1) or n.group(2)))
    return out


def params_of(sig):
    """A Blood signature's parameters: name -> (mode, type)."""
    o = sig.find('(')
    if o < 0: return {}
    d, i = 0, o
    while True:
        if sig[i] in '([{': d += 1
        elif sig[i] in ')]}':
            d -= 1
            if d == 0: break
        i += 1
    got = {}
    for p in rust.split_top(sig[o + 1:i]):
        m = re.match(r'(mut |move |view )?(\w+): (.*)$', p, re.S)
        if m: got[m.group(2)] = (m.group(1) or '', m.group(3))
    return got


def bindings(t, a, b):
    """Where names are bound in s[a:b]: name -> [(from, to)], roughly their scopes."""
    s, out = t.s, collections.defaultdict(list)
    def block_end(i):
        o = t.around(i)
        return min(t.pair.get(o, b), b) if o >= 0 else b
    for m in re.finditer(r'\blet (?:mut )?(\w+)(?=[ :])', s[a:b]):
        k = a + m.start()
        if t.quoted[k]: continue
        e = stmt_end(t, k, b)
        out[m.group(1)].append((e, block_end(k)))
    for m in re.finditer(r'\blet (?:\.\w+)?\(', s[a:b]):
        k = a + m.end() - 1
        if t.quoted[k] or k not in t.pair: continue
        e = stmt_end(t, k, b)
        for n in WORD.findall(re.sub(r'\.\w+', '', s[k:t.pair[k]])): out[n].append((e, block_end(a + m.start())))
    for m in re.finditer(r'\bfor (\(|\w+)', s[a:b]):
        k = a + m.start()
        if t.quoted[k]: continue
        p = a + m.start(1)
        end = t.pair[p] if s[p] == '(' else p + len(m.group(1))
        # the loop's block, or a comprehension's bracket
        o = s.find('{', end)
        nl = s.find('\n', end)
        blk = next((x for x in range(end, nl if nl > 0 else b) if s[x] == '{' and not t.quoted[x] and s[t.pair.get(x, x):t.pair.get(x, x) + 2] in ('}\n', '} ') and t.pair[x] > x and (s[x + 1] in '\n ')), None)
        span = (blk, t.pair[blk]) if blk is not None else (t.around(k), block_end(k))
        for n in WORD.findall(s[p:end]): out[n].append((min(span[0], k), span[1]))
    for m in re.finditer(r'\{ ((?:move |mut )?[\w]+(?:: [^={}\n]*?(?:\{[^{}]*\})?[^={}\n]*?)?(?:, (?:move |mut )?\w+(?:: [^={}\n]*?)?)*) =>', s[a:b]):
        k = a + m.start()
        if t.quoted[k] or k not in t.pair: continue
        for p in rust.split_top(m.group(1)): out[re.sub(r'^(move |mut )', '', p).split(':')[0].strip()].append((k, t.pair[k]))
    for m in re.finditer(r'\bis \.\w+\(', s[a:b]):
        k = a + m.end() - 1
        if t.quoted[k] or k not in t.pair: continue
        l = s.find('\n', k); e = block_end(k)
        # an `if`/`while` head: the block it opens
        head = s[s.rfind('\n', 0, k) + 1:k]
        if re.match(r'\s*(\} else )?(if|while) ', head) and t.around(k) == t.around(s.rfind('\n', 0, k) + 1 + len(head) - len(head.lstrip())):
            o = next((x for x in range(k, b) if s[x] == '{' and not t.quoted[x] and s[x + 1] == '\n'), None)
            if o: e = t.pair[o]
        for n in WORD.findall(re.sub(r'\.\w+', '', s[k:t.pair[k]])): out[n].append((k, e))
    for m in re.finditer(r'(?m)^\s*(?:\| ?)?((?:\.\w+|\()[^\n"]*?) (?:if [^\n]*?)?=> ', s[a:b]):
        k = a + m.start(1)
        if t.quoted[k] or t.around(k) != t.around(a + m.end() - 3): continue
        q = a + m.end()
        e = t.pair[q] if q in t.pair and s[q] == '{' else (s.find('\n', q) if s.find('\n', q) > 0 else b)
        # an arm that goes on over lines
        i = q
        while i < b:
            if t.quoted[i]: i += 1; continue
            if i in t.pair and t.pair[i] > i: i = t.pair[i] + 1; continue
            if s[i] in ',}': break
            i += 1
        for n in WORD.findall(re.sub(r'\.\w+|\w+(?=:)', '', m.group(1))): out[n].append((k, max(e, i)))
    for m in re.finditer(r'\bcatch \{ (?:move )?(\w+) =>', s[a:b]):
        k = a + m.start() + 6
        if k in t.pair: out[m.group(1)].append((k, t.pair[k]))
    return out


def stmt_end(t, k, b):
    """The end of the statement at `k`: the first newline outside of its brackets that no step follows."""
    s, i = t.s, k
    while i < b:
        if i in t.starts and not (t.quoted[i - 1] if i else 0): i = t.starts[i] + 1; continue
        if i in t.pair and t.pair[i] > i and not t.quoted[i]: i = t.pair[i] + 1; continue
        if s[i] == '\n':
            rest = s[i:].lstrip()
            if not (re.match(r'\.[a-z]', rest) or rest.startswith(('&&', '||', '??', '+ ', '- ', '* ', '/ ', '== ', 'catch '))):
                before = s[k:i].rstrip()
                if not before.endswith(('=', '&&', '||', '??', '+', ',')): return i
        if s[i] == ';' and not t.quoted[i]: return i
        i += 1
    return b


SPACES = set('fragment files js seq base e2e os http net proc task paths nums ints sorted clock chan forms base64 child wsock'.split())


def binds(t, k, e):
    """Whether the name at [k, e) is being bound there, not said."""
    s = t.s
    if t.quoted[k]: return False
    line = s[s.rfind('\n', 0, k) + 1:k]
    if re.search(r'\blet (mut )?$', line): return True
    if re.search(r'\blet \((?:[^=]*[\s(,])?$', line) and '=' not in line[line.rfind('let ('):]: return True
    if re.search(r'\{ (?:(?:move |mut )?\w+(?:: [^={}]+?)?, )*(?:move |mut )?$', line) and re.match(r'(?:: [^={}\n]+?)?(?:, (?:move |mut )?\w+(?:: [^={}\n]+?)?)* =>', s[e:e + 300]): return True
    return False


def words(t, a, b):
    """The names said in s[a:b] as names: not a field, a label or a string's words."""
    s = t.s
    for m in WORD.finditer(s, a, b):
        k = m.start()
        if m.group(0) in KW: continue
        if t.quoted[k] and not re.match(r'\$\w+$', s[max(0, k - 1):m.end()]): continue
        if t.quoted[k] and s[k - 1] == '$' and s[k - 2:k - 1] == '$': continue
        if s[k - 1:k] == '.' and s[k - 2:k] != '..': continue
        if m.group(0) in SPACES and re.match(r'\.(e2e|\w+\()' if m.group(0) == 'fragment' else r'\.(?!(?:len|all|any|get|get_view|map|filter|iter|find|keys|values|contains|contains_key|is_empty)\()\w', s[m.end():m.end() + 24]) and not t.quoted[k]: continue
        if binds(t, k, m.end()): continue
        after = s[m.end():m.end() + 2]
        if after[:1] == ':' and not t.quoted[k] and s[k - 1:k] != '$':
            # a label, or a closure's parameter
            continue
        yield k, m.group(0)


def free(t, a, b, bound):
    """The names s[a:b] says that it does not bind: name -> where first."""
    out = {}
    for k, n in words(t, a, b):
        if any(x <= k <= y for x, y in bound.get(n, ())): continue
        out.setdefault(n, k)
    return out


FALLIBLE = re.compile(r'^Result<')


def trailing(body, tail_ok):
    """The last expression of a body whose Rust answered a Result, as a fallible fn's."""
    t = Text(body)
    # the start of the last statement
    i, last = 0, 0
    n = len(body.rstrip())
    while i < n:
        while i < n and body[i] in ' \n': i += 1
        if body.startswith('//', i): i = body.find('\n', i); i = n if i < 0 else i; continue
        last = i
        i = stmt_end(t, i, n) + 1
    x = body[last:n]
    if not x or last >= n: return body
    y = fall(x)
    return body[:last] + y + body[n:]


def fall(x):
    """`x`, whose value is a Result, as a value or a failure."""
    x = x.strip()
    m = re.match(r'(?:std\.Result)?\.Ok\(', x)
    t = Text(x)
    if m and t.pair.get(m.end() - 1) == len(x) - 1:
        v = x[m.end():-1].strip()
        return v if v != '()' else ''
    m = re.match(r'\.Err\(', x)
    if m and t.pair.get(m.end() - 1) == len(x) - 1: return 'fail ' + x[m.end():-1].strip()
    if re.match(r'(match|if|loop|for|while|scope|\{)\b', x): return x
    end, _ = chain(t, 0)
    if end == len(x) and x[-1] not in '?' and not x.startswith('try ') and re.search(r'\)$', x):
        # `f(x).map({ r => … })` keeps its Result: named, then answered
        m = re.search(r'\n?\s*\.map\((?=\{)', x)
        if m and t.pair.get(m.end() - 1) == len(x) - 1:
            q = re.match(r'\{ (\w+)(?:: [^=]+)? => (.*) \}$', x[m.end():-1], re.S)
            if q and '\n' not in q.group(2): return f'let {q.group(1)} = {x[:m.start()].strip()}?\n    {q.group(2)}'
        return x + '?'
    return x


def chain(t, i):
    """The postfix expression at `i`: its end."""
    s = t.s
    m = re.match(r'(try |move |mut |!)', s[i:])
    if m: i += len(m.group(0))
    if s[i] == '"': i = t.starts.get(i, i) + 1
    elif s[i] in '([{': i = t.pair.get(i, i) + 1
    elif re.match(r'\.?\w+', s[i:]): i += len(re.match(r'\.?\w+', s[i:]).group(0))
    else: return i, []
    while i < len(s):
        m = re.match(r'<[\w\s.,<>()\[\]]*?>(?=\()', s[i:])
        if m and not s[i - 1].isspace(): i += len(m.group(0)); continue
        if s[i] in '([': i = t.pair.get(i, i) + 1; continue
        if s[i] == '?' and s[i:i + 2] != '??': i += 1; continue
        m = re.match(r'(\s*)\.(\w+)', s[i:])
        if m and (not m.group(1) or '\n' in m.group(1)) and s[i:].lstrip()[:2] != '..': i += len(m.group(0)); continue
        break
    return i, []


def dedent(body, by):
    t, out, k = Text(body), [], 0
    for l in body.split('\n'):
        out.append(l[by:] if l[:by].strip() == '' and not (k < len(body) and t.quoted[k] and l.strip() and not l.lstrip().startswith('//')) else l); k += len(l) + 1
    return '\n'.join(out)


class Closure: pass


def lift_file(path, rs, data, ns):
    s = open(path).read()
    R = rust.Rust(rs, data)
    # one made and called at once, `let x = ({ => … })()`: a closure, then its call
    now = re.compile(r'let (\w+) = (\(\{ =>)')
    while True:
        t = Text(s)
        m = next((m for m in now.finditer(s) if not t.quoted[m.start()]), None)
        if not m: break
        e = t.pair[m.start(2)]
        pad = ' ' * (m.start() - s.rfind('\n', 0, m.start()) - 1)
        n = m.group(1)
        q = re.search(r'let (?:mut )?' + n + r'(?:: [^=\n]+)? = \((?:move )?\|\|', R.t)
        fails = not q or 'Result' in (R.local(n, R.t.index(';', rust.close(R.t, R.t.index('(', q.start())))) or 'Result')
        s = s[:m.start()] + f'let {n}_now = ' + s[m.start(2) + 1:e] + f'\n{pad}let {n} = ' + ('try ' if False else '') + f'{n}_now()' + s[e + 3:]
        if q: R.closures.append({'name': n + '_now', 'at': q.start(), 'params': '', 'body': R.t.index('||', q.start()) + 2, 'end': 0, 'names': {}, 'type': '|| -> ' + (R.local(n, R.t.index(';', rust.close(R.t, R.t.index('(', q.start())))) or '?')})
    byname = collections.defaultdict(list)
    for q in R.closures: byname[q['name']].append(q)
    seen = collections.Counter()
    spots = {}
    LET = re.compile(r'\blet (\w+)(?:: [^=\n]+)? = (\{)(?= ?[^\n]*=>)')
    t = Text(s)
    order = [m for m in LET.finditer(s) if not t.quoted[m.start()]]
    counts = collections.Counter(m.group(1) for m in order)
    match = {}
    for m in order:
        n = m.group(1); k = seen[n]; seen[n] += 1
        # by the fn they are in, where the counts of the whole file differ
        if len(byname[n]) == counts[n]: match[m.start()] = byname[n][k]
        else:
            f = next((h for h in heads(s) if h[0] <= m.start() <= h[2]), None)
            c = [q for q in byname[n] if f and R.fn_at(q['at']) and R.fn_at(q['at'])[2] == f[3].split('.')[-1]]
            mine = [x for x in order if x.group(1) == n and f[0] <= x.start() <= f[2]] if f else []
            if len(c) == len(mine) and mine: match[m.start()] = c[mine.index(m)]
            else: log.append(f'{path}: {n}: no Rust closure to read its types from')
    taken = set(h[3] for h in heads(s))
    out, last = [], 0
    for a, o, e, fname in heads(s):
        here = [m for m in order if o < m.start() < e]
        if not here: continue
        new = lift_fn(s, a, o, e, fname, here, match, R, ns, taken, path)
        out.append((a, e + 1, new))
    for a, e, new in reversed(out): s = s[:a] + new + s[e:]
    open(path, 'w').write(s)


def doc_start(s, a):
    while a > 0:
        p = s.rfind('\n', 0, a - 1) + 1
        if s[p:a].startswith(('///', '@', '//')): a = p
        else: break
    return a


def lift_fn(s, a, o, e, fname, here, match, R, ns, taken, path):
    """The fn at [a, e] without its closures, after the fns they became."""
    t = Text(s)
    outer = params_of(s[a:o])
    bound = bindings(t, o, e)
    base = re.sub(r'\W+', '_', fname.split('.')[-1]) if not s[a:].startswith('test') else '_'.join(re.sub(r'\W+', ' ', fname).split()[:3])
    cl, by = [], collections.defaultdict(list)
    for m in here:
        c = Closure(); c.m = m; c.name = m.group(1); c.o = m.start(2); c.e = t.pair.get(c.o)
        c.q = match.get(m.start()); c.skip = None
        if c.e is None: log.append(f'{path}: {fname}.{c.name}: its bracket'); continue
        i, d = c.o + 1, 0
        while not (d == 0 and s.startswith('=>', i)):
            if s[i] in '([{': d += 1
            elif s[i] in ')]}': d -= 1
            i += 1
        c.params, c.b = s[c.o + 1:i].strip(), i + 2
        c.stmt = m.start()
        # where it can be named: to the end of its block, or its next binding
        c.scope = next((y for x, y in bound[c.name] if x >= c.e and x <= c.e + 2), e)
        cl.append(c); by[c.name].append(c)
    for c in cl:
        later = [d.stmt for d in by[c.name] if d is not c and c.e < d.stmt <= c.scope]
        if later: c.scope = min(later)
        others = [x for x, y in bound[c.name] if c.e + 2 < x < c.scope and y <= c.scope and not any(d.e <= x <= d.e + 2 for d in by[c.name])]
        c.shadows = [(x, y) for x, y in bound[c.name] if c.e + 2 < x < c.scope and not any(d.e <= x <= d.e + 2 for d in by[c.name])]
    def closure_at(n, k):
        for d in reversed(by.get(n, [])):
            if d.e < k <= d.scope and not any(x <= k <= y for x, y in d.shadows): return d
        return None
    # what each captures
    for c in cl:
        fr = free(t, c.b, c.e, {n: [(x, y) for x, y in v if x >= c.o] for n, v in bound.items()})
        c.caps, c.uses = collections.OrderedDict(), []
        for n, k in fr.items():
            d = closure_at(n, c.stmt)
            if d and not d.skip: c.uses.append(d); continue
            if n != '_' and (n in outer or any(x <= c.stmt <= y for x, y in bound.get(n, ()))): c.caps[n] = None
        own = set(re.sub(r'^(mut|move) ', '', p).split(':')[0].strip() for p in rust.split_top(c.params))
        for n in own: c.caps.pop(n, None)
    changed = True
    while changed:
        changed = False
        for c in cl:
            for d in c.uses:
                for n in d.caps:
                    if n not in c.caps: c.caps[n] = None; changed = True
    # their types
    for c in cl:
        if not c.q: c.skip = 'no Rust closure'; continue
        ps = c.q['body'] - 1 - len(c.q['params']) - 1
        muts = set()
        for l in R.hints.get(ps, []):
            if l.startswith('move('):
                for x in rust.split_top(l[5:-1]):
                    k = re.match(r'&mut \*?(\w+)', x)
                    if k: muts.add(k.group(1))
        c.muts = muts
        for n in c.caps:
            if n in outer: mode, ty = outer[n]; c.caps[n] = ty; continue
            v = c.q['names'].get(n)
            r = v and v['hover'] or R.local(n, c.q['at'])
            ty = r and T.blood(r, ns, R.t)
            if ty is None: c.skip = f'the type of `{n}`: {r}'
            c.caps[n] = ty
        h = c.q.get('type') or R.type_hint(R.t.index(c.name, c.q['at']) + len(c.name))
        if not h: c.skip = c.skip or 'no type said'; continue
        k = h.index('|'); d, i = 0, k + 1
        while h[i] != '|' or d:
            if h.startswith('->', i): i += 2; continue
            if h[i] in '([<{': d += 1
            elif h[i] in ')]>}': d -= 1
            i += 1
        rp, rr = rust.split_top(h[k + 1:i]), h[i + 1:].strip()
        rr = re.sub(r'^-> ', '', rr) or '()'
        c.fails = bool(FALLIBLE.match(rr))
        ret = T.blood(rr, ns, R.t)
        if ret is None: c.skip = c.skip or f'its answer: {rr}'; continue
        if c.fails:
            parts = rust.split_top(ret[7:-1]); ret = parts[0]
        c.ret = ret
        # its parameters, with types
        bp = rust.split_top(c.params); done = []
        if len(bp) != len(rp): c.skip = c.skip or f'its parameters: {c.params} / {h}'; continue
        for p, r in zip(bp, rp):
            mode = 'mut ' if re.match(r"&('\w+ )?mut ", r) or p.startswith('mut ') else ''
            p = re.sub(r'^(mut|move) ', '', p)
            nm = p.split(':')[0].strip()
            ty = p.split(':', 1)[1].strip() if ':' in p else T.blood(r, ns, R.t)
            if ty is None: c.skip = c.skip or f'its parameter {nm}: {r}'; continue
            if nm == '_': nm = '_x'
            done.append((mode, nm, ty))
        c.ps = done
    changed = True
    while changed:
        changed = False
        for c in cl:
            bad = next((d for d in c.uses if d.skip), None)
            if bad and not c.skip: c.skip = f'it uses `{bad.name}`'; changed = True
            for d in c.uses:
                if not d.skip and hasattr(d, 'muts') and hasattr(c, 'muts') and not d.muts <= c.muts: c.muts |= d.muts; changed = True
    for c in cl:
        if c.skip: log.append(f'{path}: {fname}.{c.name}: {c.skip}')
    good = [c for c in cl if not c.skip]
    if not good: return s[a:e + 1]
    for c in good:
        n = f'{base}_{c.name}' if base != c.name else f'{base}_it'
        k, x = 2, n
        while x in taken: x = f'{n}_{k}'; k += 1
        c.fn = x; taken.add(x)
    # a name it captures, bound anew before a call: kept under a name of its own
    renames = collections.defaultdict(dict)
    calls = {c: [] for c in good}
    for c in good:
        for k, n in words(t, c.e, min(c.scope, e)):
            if n == c.name and closure_at(n, k) is c: calls[c].append(k)
    def dirty(c, k, n):
        """whether `n` at the call `k` is another binding than the one `c` captured"""
        def now(p):
            v = [(x, y) for x, y in bound.get(n, ()) if x <= p <= y]
            return max(v)[0] if v else -1
        return now(k) != now(c.stmt)
    keep = collections.defaultdict(set)
    for c in good:
        for k in calls[c]:
            within = next((d for d in good if d.o < k < d.e), None)
            for n in c.caps:
                if dirty(c, k, n):
                    if within is None or dirty(c, within.stmt, n): keep[c].add(n)
                    else: log.append(f'{path}: {fname}.{c.name}: `{n}` is bound anew inside `{within.name}`, which calls it')
    edits = []
    def cap_args(c, k):
        out = []
        for n in c.caps:
            m = 'mut ' if n in c.muts else ''
            out.append(m + (f'{c.name}_{n}' if n in keep[c] and not any(d.o < k < d.e for d in good) else n))
        return out
    for c in good:
        for k in calls[c]:
            end = k + len(c.name)
            ca = cap_args(c, k)
            if t.quoted[k]:
                # `$name` alone in a string
                log.append(f'{path}: {fname}.{c.name}: said in a string'); continue
            if s[end:end + 1] == '(':
                q = t.pair[end]
                inner = s[end + 1:q].strip()
                edits.append((k, end + 1, c.fn + '(' + ', '.join(ca) + (', ' if ca and inner else '')))
                if c.fails:
                    after = s[q + 1:q + 12]
                    pre = s[max(0, k - 5):k]
                    if not after.startswith('?') and not after.startswith(' catch') and not pre.endswith('try '):
                        if re.match(r'\s*\.\w', s[q + 1:q + 60]) and not s[q + 1:q + 60].lstrip().startswith('..'): edits.append((k, k, '(try ')); edits.append((q + 1, q + 1, ')'))
                        else:
                            # a closure's own last word answers a Result: see `trailing`
                            w = next((d for d in good if d.o < k < d.e), None)
                            tail = s[q + 1:].lstrip(' \n')
                            if not (w and w.fails and s[q + 1:w.e].strip() == ''): edits.append((k, k, 'try '))
            else:
                lone = s[max(0, k - 5):k]
                sh = t.shorthand(k)
                xs = [p[1] if p[1] != '_x' else 'x' for p in c.ps]
                if len(set(xs)) < len(xs) or set(xs) & set(c.caps): xs = ['x', 'y', 'z', 'w', 'v'][:len(c.ps)]
                g = '{ ' + (', '.join(p[0] + x for p, x in zip(c.ps, xs)) + ' ' if xs else '') + '=> ' + c.fn + '(' + ', '.join(ca + [p[0] + x for p, x in zip(c.ps, xs)]) + ')' + (' }')
                edits.append((k, end, (c.name + ': ' if sh else '') + g))
    # apply inside the closures and the fn alike, then cut the closures out
    marks = []
    for c in good:
        ls = s.rfind('\n', 0, c.stmt) + 1
        cs = ls
        while s[s.rfind('\n', 0, cs - 1) + 1:cs].lstrip().startswith('//'): cs = s.rfind('\n', 0, cs - 1) + 1
        c.cut = (cs, stmt_end(t, c.stmt, e) + 1)
        c.pad = c.stmt - ls
    def edited(x, y, drop):
        """s[x:y] with the edits in it, and without the spans `drop`."""
        es = [(p, q, n) for p, q, n in edits if x <= p and q <= y and not any(u <= p and q <= v for u, v, _ in drop)] + [(u, v, n) for u, v, n in drop if x <= u and v <= y]
        out, at = [], x
        for i, (p, q, n) in enumerate(sorted(es, key=lambda z: (z[0], z[1]))):
            if p < at: log.append(f'{path}: {fname}: two edits in one place'); continue
            out.append(s[at:p] + n); at = q
        return ''.join(out) + s[at:y]
    def drops(x, y, me=None):
        got = []
        for d in good:
            if d is me or not (x <= d.cut[0] and d.cut[1] <= y + 1): continue
            if any(z is not d and z is not me and z.o < d.o < z.e and x <= z.cut[0] for z in good): continue
            pad = ' ' * d.pad
            kept = ''.join(f'{pad}let {d.name}_{n} = {n}{".clone()" if not re.fullmatch("u8|u16|u32|u64|i64|i32|f64|bool", d.caps[n]) else ""}\n' for n in sorted(keep[d]))
            got.append((d.cut[0], min(d.cut[1], y), kept))
        return got
    fns = []
    for c in good:
        body = edited(c.b, c.e, drops(c.b, c.e, c))
        if body.startswith('\n'): body = dedent(body.strip('\n').rstrip(), c.pad)
        else: body = '    ' + dedent(body.strip(), c.pad)
        if c.fails:
            body = trailing(body, True)
            body = re.sub(r'\breturn \.Ok\((.*)\)$', lambda m: 'return' if m.group(1) == '()' else 'return ' + m.group(1), body, flags=re.M)
            body = re.sub(r'\breturn \.Err\((.*)\)$', r'fail \1', body, flags=re.M)
        sig = ', '.join([('mut ' if n in c.muts else '') + f'{n}: {ty}' for n, ty in c.caps.items()] + [f'{m}{n}: {ty}' for m, n, ty in c.ps])
        wants = bool(re.search(r'\b(api|s|chrome|b|files|os|clock|e2e|e2e\.\w+)\b\.', body)) or c.fails or any(d.wants for d in c.uses if hasattr(d, 'wants')) or 'fragment.e2e.lanes.' in body
        c.wants = wants
        note = dedent(s[c.cut[0]:s.rfind('\n', 0, c.stmt) + 1], c.pad)
        fns.append(note + f'priv fn {c.fn}({sig})' + (f' -> {c.ret}' if c.ret != '()' else '') + (' needs { e2e.All }' if wants else '') + (' fails { base.Oops }' if c.fails else '') + ' {\n' + body.rstrip() + '\n}\n\n')
    new = edited(a, e + 1, drops(a, e + 1))
    top = doc_start(s, a)
    STASH[(path, fname)] = ''.join(fns)
    return '\0' + ''.join(fns) + '\1' + new


STASH = {}


def settle(path):
    """The lifted fns above their fn's own doc comment."""
    s = open(path).read()
    while '\0' in s:
        a = s.index('\0'); b = s.index('\1', a)
        fns, head = s[a + 1:b], s[:a]
        top = doc_start(head + 'x', len(head))
        s = head[:top] + fns + head[top:] + s[b + 1:]
    open(path, 'w').write(s)


if __name__ == '__main__':
    n = 0
    for rs, data in sorted(DATA.items()):
        if not rs.startswith('lanes/'): continue
        p = 'e2e/' + rs[:-3] + '.blood'
        if not os.path.exists(p) or (ONLY and p not in ONLY): continue
        m = re.search(r'^namespace ([\w.]+)', open(p).read(), re.M)
        try:
            lift_file(p, rs, data, m.group(1)); settle(p)
        except Exception as x:
            print('FAILED', p, repr(x)); raise
    print('\n'.join(log)); print(len(log), 'left')
