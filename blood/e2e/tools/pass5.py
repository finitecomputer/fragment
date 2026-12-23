#!/usr/bin/env python3
"""The second layer, in one go: what closures and callees take, JSON written
in place, `.context` on an Option, a `?` too many.

    python3 e2e/tools/pass5.py      from blood/
"""
import glob, os, re, sys
sys.path.insert(0, 'e2e/tools')
from text import Text, args, back, put, steps, swap

FAKES = 'ai workos stripe push mail fake upstream openrouter observability'.split()
GIVES = set('as_str as_u64 as_i64 as_f64 as_bool as_str_view ok err and_then find first last next pop map_err get_view get remove min max strip_prefix strip_suffix take'.split())
OPTION = r'^\(?(js\.(array|object|pointer)|seq\.(last|first|find|find_map|least|most|least_by|hold|part)|e2e\.first_json\w*|base\.(split_once|rsplit_once|flat)|std\.os\.env|os\.env)\('


def params(t, o, e):
    """The parameters between a signature's brackets (a comma in a type's `<…>` is no end)."""
    out = []
    for a in args(t, o, e):
        if out and not re.match(r'(mut |move )?\w+: ', a): out[-1] += ', ' + a
        else: out.append(a)
    return out


def sigs():
    """Every function of e2e: its parameters' marks and types, by full name; methods by name."""
    by, methods = {}, {}
    for p in glob.glob('e2e/**/*.blood', recursive=True):
        s = open(p).read()
        ns = re.search(r'^namespace (\S+)', s, re.M)
        if not ns or '_embeds' in p: continue
        t = Text(s)
        for m in re.finditer(r'^((?:pub |priv |@inline )*)fn ((?:[A-Z]\w*(?:<[^>]*>)?\.)?\w+)(<[^(]*>)?\(', s, re.M):
            o = m.end() - 1; ps = []
            for a in params(t, o, t.pair[o]):
                k = re.match(r'(mut |move )?(\w+): (.*)', a, re.S)
                ps.append((k.group(1) or '', k.group(2), k.group(3)))
            n = re.sub(r'<[^>]*>', '', m.group(2)); by[ns.group(1) + '.' + n] = ps
            if '.' in n: methods.setdefault(n.split('.')[1], []).append((n, ps))
    return by, methods


def closures(s):
    """`.map` and the like of an Option or a Result give what they hold away."""
    t, edits = Text(s), []
    for m in re.finditer(r'\.(map|and_then|map_err|map_or|filter|is_some_and)\(', s):
        o = m.end() - 1
        if t.quoted[m.start()] or o not in t.pair: continue
        a = args(t, o, t.pair[o])
        if not a: continue
        k = s.rfind(a[-1], o, t.pair[o])
        c = re.match(r'\{ (?!move |mut |=>)(\w+) =>', a[-1])
        if not c: continue
        b = back(t, m.start()); x = s[b:m.start()]; step = m.group(1)
        if step == 'filter' or step == 'is_some_and': continue
        gives = step in ('and_then', 'map_err', 'map_or')
        if step == 'map':
            _, st = t.chain(b); st = [y for y in st if y[0] < m.start()]
            if st: gives = st[-1][1] in GIVES
            else: gives = x.startswith('(try ') or bool(re.match(OPTION, x))
            if not gives and s.startswith(' ?? ', t.pair[o] + 1): gives = True
            if not gives and re.match(r'\)* ?\?\? ', s[t.pair[o] + 1:]) and x.startswith('(try '): gives = True
        if gives: edits.append((k + 1, k + 2, ' move '))
    return put(s, edits)


def written(s):
    def one(m):
        pad, x, op, v = m.group(1), m.group(2), m.group(3), m.group(4)
        keys = []
        while True:
            k = re.fullmatch(r'js\.at\((.*), ("(?:[^"\\]|\\.)*"|[a-z_]\w*)\)', x, re.S)
            if not k: break
            keys.insert(0, k.group(2)); x = k.group(1)
        if not re.fullmatch(r'[a-z_][\w.]*', x) or not keys: print('by hand:', m.group(0).strip()[:120]); return m.group(0)
        if op == '=': return f'{pad}js.put(mut {x}, {keys[0]}, {v}' if len(keys) == 1 else f'{pad}js.set(mut {x}, [{", ".join(keys)}], {v}'
        return m.group(0)
    t, edits = Text(s), []
    for m in re.finditer(r'(?m)^( *)(js\.(?:at|nth)\()', s):
        o = m.end() - 1
        if t.quoted[m.start(2)] or o not in t.pair: continue
        e = t.pair[o]; k = re.match(r' = ', s[e + 1:])
        if not k: continue
        a = e + 1 + len(k.group(0)); end = a
        while end < len(s) and s[end] != '\n':
            if end in t.starts: end = t.starts[end] + 1; continue
            if end in t.pair and t.pair[end] > end and not t.quoted[end]: end = t.pair[end] + 1; continue
            end += 1
        new = one(re.match(r'(?s)( *)(js\..*) (=) (.*)$', m.group(1) + s[m.start(2):e + 1] + ' = ' + 'V'))
        if new.endswith('V'): edits.append((m.start(), end, new[:-1] + s[a:end] + ')'))
    return put(s, edits)


def texts(s):
    s = steps(s, 'flatten', lambda r, a: 'js.items(' + r[9:-1] + ')' if r.startswith('js.array(') and whole(r, 8) else 'js.members(' + r[10:-1] + ')' if r.startswith('js.object(') and whole(r, 9) else None)
    s = swap(s, r'(?m)^( *)(\w+) &= (.*)$', r'\1\2 = \3 && \2')
    s = swap(s, r'(?m)^( *)(\w+) \|= (.*)$', r'\1\2 = \3 || \2')
    # `(try f(…) is .Ok(r) …`: the call alone is tried
    t, edits = Text(s), []
    for m in re.finditer(r'(?<!\()\(try ', s):
        if t.quoted[m.start()]: continue
        e, _ = t.chain(m.end())
        if re.match(r' is \.(Ok|Err)\(', s[e:]) and t.pair.get(m.start(), 0) > e: edits.append((m.start() + 1, e, '(' + s[m.start() + 1:e] + ')'))
    s = put(s, edits)
    return s


def whole(r, o):
    return Text(r).pair.get(o) == len(r) - 1


def fakes():
    """Their methods that fail."""
    out, ok = set(), set()
    for p in glob.glob('fakes/*.blood'):
        for m in re.finditer(r'^(?:pub |@inline )*fn \w+\.(\w+)[<(].*$', open(p).read(), re.M):
            (out if ' fails {' in m.group(0) else ok).add(m.group(1))
    return out, ok


def too_many(s, bad, ok):
    """`s.ai()?.calls()?`: a fake's own methods seldom fail."""
    t, edits = Text(s), []
    for m in re.finditer(r'\b(?:s|me)\.(' + '|'.join(FAKES) + r')\(\)\?\.(\w+)\(', s):
        o = m.end() - 1
        if t.quoted[m.start()] or o not in t.pair: continue
        e = t.pair[o]
        if m.group(2) in ok and m.group(2) not in bad and re.match(r'\?(?!\?)', s[e + 1:e + 3]): edits.append((e + 1, e + 2, ''))
    return put(s, edits)


def marks(s, ns, by, methods):
    """`mut` where the callee writes; what it keeps is given or cloned."""
    t, edits = Text(s), []
    for m in re.finditer(r'(?<![\w.$"])((?:\w+\.)*[a-z_]\w*)(<[^()=]*>)?\(', s):
        o = m.end() - 1
        if t.quoted[m.start()] or o not in t.pair or s[:m.start()].endswith('fn '): continue
        head = m.group(1); ps = by.get(ns + '.' + head) or by.get(head); off = 0
        if ps is None:
            parts = head.split('.')
            if len(parts) < 2: continue
            c = methods.get(parts[-1])
            ty = {'api': 'Api', 's': 'Suite', 'b': 'Browser', 'chrome': 'Browser', 'browser': 'Browser'}.get(parts[-2])
            c = c and [x for x in c if (ty and x[0].startswith(ty + '.'))]
            if not c: continue
            ps, off = c[0][1], 1
        at = o + 1
        for (mark, _, ty), a in zip(ps[off:], args(t, o, t.pair[o])):
            k = s.index(a, at); at = k + len(a)
            if mark == 'mut ' and re.fullmatch(r'[a-z_][\w.]*', a): edits.append((k, k, 'mut '))
            if mark == 'move ' and re.fullmatch(r'[a-z_][\w.]*', a) and re.match(r'(std\.json\.Value|str|Vec<|Option<)', ty): edits.append((k + len(a), k + len(a), '.clone()'))
    return put(s, edits)


def grow():
    """A parameter written by a callee is written by its function: `mut`, and its callers say so."""
    n = 0
    for _ in range(12):
        by, methods = sigs(); did = 0
        for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
            if '_embeds' in p or p.endswith('package.blood'): continue
            s = open(p).read(); ns = re.search(r'^namespace (\S+)', s, re.M).group(1)
            new = marks(s, ns, by, methods)
            t, edits = Text(new), []
            for m in re.finditer(r'^((?:pub |priv |@inline )*)fn ((?:[A-Z]\w*\.)?\w+)(<[^(]*>)?\(', new, re.M):
                o = m.end() - 1; e = t.pair[o]
                end = new.find('\n}', e); body = new[e:end if end > 0 else len(new)]
                for a in params(t, o, e):
                    k = re.match(r'(\w+): (.*)', a, re.S)
                    if not k or not re.search(r'(e2e\.Suite|browser\.Browser|api\.Socket|std\.json\.Value|Vec<|simplex_setup\.Phone)', k.group(2)) or k.group(2).startswith('Option') : continue
                    x = k.group(1); ty = k.group(2).split('.')[-1]
                    writes = re.search(r'(?<![\w.$])mut ' + x + r'(?![\w])', body)
                    if not writes and ty in ('Suite', 'Browser', 'Socket', 'Phone'):
                        writes = any(any(q[0] == ty + '.' + c.group(1) and q[1][:1] and q[1][0][0] == 'mut ' for q in methods.get(c.group(1), [])) for c in re.finditer(r'(?<![\w.$])' + x + r'\.(\w+)\(', body))
                    if writes:
                        i = o + 1 + new[o + 1:e].index(a); edits.append((i, i, 'mut '))
            new = put(new, edits)
            if new != s: open(p, 'w').write(new); did += 1
        n += 1
        if not did: break
    print('rounds of mut:', n)


def main():
    bad, ok = fakes()
    for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
        if '_embeds' in p or p.endswith('package.blood'): continue
        s = was = open(p).read()
        s = too_many(s, bad, ok)
        s = closures(written(texts(s)))
        # a parameter of the closure's own: `.context("…")?` on an Option
        s = swap(s, r'(\.as_(?:str|u64|i64|f64|bool)\(\)|js\.array\([^()]*(?:\([^()]*\))*\)|\.host_str\(\)|\.port\(\)|\.find\(\{ [^{}]* \}\)|\.parent\(\)|js\.object\([^()]*(?:\([^()]*\))*\)) catch \{ e => fail base\.within\(e, ("(?:[^"\\]|\\.)*")\) \}', r'\1 ?? fail base.oops(\2)')
        if s != was: open(p, 'w').write(s)
    grow()


if __name__ == '__main__': main()
