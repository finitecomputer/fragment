#!/usr/bin/env python3
"""The third layer: iterators that are lists here, header values and paths that
are texts, `.context` whose `.as_str()` the draft dropped.

    python3 e2e/tools/pass6.py      from blood/
"""
import glob, re, sys
sys.path.insert(0, 'e2e/tools')
from text import Text, args, back, put, steps, swap

LISTS = r'(\.(split|lines|filter|rsplit|split_whitespace|map|splitn|values|keys|pairs|list|requests|calls|sent|to_vec|clone)\((.*)\)|^\(?seq\.\w+\(.*\)|^js\.items\(.*\)|\]|^requests\(.*\)|^cookies\(.*\)|\.(of_kind|cookies|all_of|frames)\(.*\))$'
RUST = '\n'.join(open(p).read() for p in glob.glob('../crates/e2e/src/**/*.rs', recursive=True))


def last(r):
    """The receiver's last step, its closures out of sight."""
    t = Text(r); out, i = [], 0
    e, st = t.chain(0)
    if e != len(r): return None
    return st[-1][1] if st else r.split('(')[0]


def is_list(r):
    n = last(r.strip())
    if n is None: return r.startswith('(') and r.endswith(')') and is_list(r[1:-1])
    return n in ('split', 'lines', 'filter', 'rsplit', 'splitn', 'map', 'values', 'keys', 'pairs', 'list', 'to_vec', 'all_of', 'cookies', 'of_kind', 'requests', 'calls') or n.startswith(('seq.', '(seq.', 'js.items', 'base.words')) and not n.endswith(('first', 'last', 'find', 'find_map')) or n in ('requests',)


def lists(s):
    s = steps(s, 'next', lambda r, a: f'seq.first({r})' if not a and is_list(r) and last(r) != 'rsplit' else None)
    s = steps(s, 'nth', lambda r, a: f'seq.first(seq.after({r}, {a[0]}))' if len(a) == 1 and is_list(r) else None)
    s = steps(s, 'next_back', lambda r, a: f'seq.last({r})' if not a and is_list(r) else None)
    def rsplit(r, a):
        m = re.match(r'(.*)\.rsplit\((.*)\)$', r, re.S)
        return f'.Some(base.last_part({m.group(1)}, {m.group(2)}))' if m and not a and last(r) == 'rsplit' else None
    s = steps(s, 'next', rsplit)
    s = steps(s, 'take', lambda r, a: (f'base.first_chars({r[:-8]}, {a[0]})' if r.endswith('.chars()') else f'seq.first_of({r}, {a[0]})' if is_list(r) else None) if len(a) == 1 else None)
    s = steps(s, 'skip', lambda r, a: f'seq.after({r}, {a[0]})' if len(a) == 1 and is_list(r) and not r.startswith(('s.', 'me.')) else None)
    s = steps(s, 'count', lambda r, a: f'{r}.len()' if not a and is_list(r) else None)
    return s


def words(s):
    s = swap(s, r'e2e\.must\(([\w.]+(?:\([^()]*(?:\([^()]*\))*\))?)\.to_str\(\), "utf-8 path"\)\?', r'\1')
    s = steps(s, 'and_then', lambda r, a: re.sub(r'\.(get|get_view|get_all)\(', '.get(', r) if len(a) == 1 and re.fullmatch(r'\{ (?:move )?(\w+) => \(try \1\.to_str\(\)\)\.ok\(\) \}', a[0]) else r if len(a) == 1 and re.fullmatch(r'\{ (?:move )?(\w+) => \1\.to_str\(\) \}', a[0]) else None)
    from text import calls
    s = calls(s, r'(?<![\w.])seq\.filter_map', lambda m, a: a[0].replace('.get_all(', '.all_of(') if len(a) == 2 and re.search(r'\.get_all\([^()]*\)$', a[0]) and re.fullmatch(r'\{ (\w+) => \(try \1\.to_str\(\)\)\.ok\(\) \}', a[1]) else None)
    s = steps(s, 'matches', lambda r, a: None)
    t, edits = Text(s), []
    for m in re.finditer(r'\.matches\(', s):
        o = m.end() - 1
        if t.quoted[m.start()] or o not in t.pair: continue
        e = t.pair[o]; k = re.match(r'\.(len|count)\(\)', s[e + 1:]); b = back(t, m.start())
        if k and len(args(t, o, e)) == 1: edits.append((b, e + 1 + len(k.group(0)), f'std.text.count({s[b:m.start()]}, {s[o + 1:e]})'))
    s = put(s, edits)
    s = steps(s, 'query_pairs', lambda r, a: f'forms.of_url({r})' if not a else None)
    s = steps(s, 'replacen', lambda r, a: f'e2e.replace_first({r}, {a[0]}, {a[1]})' if len(a) == 3 and a[2] == '1' else None)
    for ty in ('i64', 'u64', 'u32', 'u16'):
        t, edits = Text(s), []
        for m in re.finditer(r'\.parse<' + ty + r'>\(\)', s):
            if t.quoted[m.start()]: continue
            b = back(t, m.start()); x = f'nums.read_{ty}({s[b:m.start()]})'
            if s[:b].endswith('(try ') and s.startswith(').ok()', m.end()): edits.append((b - 5, m.end() + 6, x))
            else: edits.append((b, m.end(), x))
        s = put(s, edits)
    s = steps(s, 'or', lambda r, a: f'base.either({r}, {a[0]})' if len(a) == 1 else None)
    return s


def kind(w):
    """What the Rust reads before `.context(w)`."""
    i = RUST.find('context(' + w); i = i if i >= 0 else RUST.find('context(|| ' + w)
    if i < 0: i = RUST.find(w)
    m = re.search(r'\.as_(str|i64|u64|f64|bool|array|object)\(\)\s*(?:\.\w+\([^()]*\)\s*)*\.(?:with_)?$', RUST[max(0, i - 200):i])
    return m.group(1) if m else None


def contexts(s):
    t, edits = Text(s), []
    for m in re.finditer(r' catch \{ (\w+) => fail base\.within\(\1, ', s):
        if t.quoted[m.start()]: continue
        b = back(t, m.start()); x = s[b:m.start()]
        o = s.index('{', m.start()); c = t.pair[o]; w = s[m.end():c].rstrip()[:-1]
        e, st = t.chain(b); n = [y[1] for y in st if y[0] < m.start()]
        n = n[-1] if n else ''
        if re.match(r'js\.(at|nth)\(', x) and t.pair[b + x.index('(')] == m.start() - 1:
            k = kind(w)
            if k in ('array', 'object'): edits.append((b, c + 1, f'js.{k}({x}) ?? fail base.oops({w})')); continue
            if k is None: print('as what?', x[:60], w[:50]); k = 'str'
            edits.append((m.start(), c + 1, f'.as_{k}() ?? fail base.oops({w})')); continue
        if n in ('find', 'and_then', 'get_view', 'as_str', 'as_i64', 'as_u64', 'parent', 'port', 'host_str') or n == 'map' and '(try ' not in x[:8] or re.match(r'\(?(seq\.(first|last|find|find_map|least|most)|js\.(array|object)|base\.(split_once|rsplit_once)|paths\.\w+|nums\.\w+)\(', x) and not n:
            edits.append((m.start(), c + 1, f' ?? fail base.oops({w})'))
    s = put(s, edits)
    for name in ('context', 'with_context'):
        t, edits = Text(s), []
        for m in re.finditer(r'\s*\.' + name + r'\(', s):
            o = m.end() - 1
            if t.quoted[o] or o not in t.pair: continue
            e = t.pair[o]; b = back(t, m.start()); w = s[o + 1:e]
            k = re.fullmatch(r'\{ => (.*) \}', w, re.S); w = k.group(1) if k else w
            if s[e + 1:e + 2] == '?': edits.append((b, e + 2, f'({s[b:m.start()]} ?? fail base.oops({w}))'))
        s = put(s, edits)
    return s


def tried(s):
    """`(try ((try f())))` is one `try`."""
    for _ in range(4):
        t, edits = Text(s), []
        for m in re.finditer(r'\(try \((?:\(|try )', s):
            if t.quoted[m.start()]: continue
            i = m.start() + 5; e = t.pair.get(i)
            if e is None or t.pair.get(m.start()) != e + 1: continue
            inner = s[i + 1:e]
            if inner.startswith('try '): edits.append((m.start(), e + 2, '(' + inner + ')'))
            elif inner.startswith('(try ') and Text(inner).pair.get(0) == len(inner) - 1: edits.append((m.start(), e + 2, inner))
        if not edits: return s
        s = put(s, edits)
    return s


def sizes(s):
    """`for (width, height, …) in [(1280, 900, …)]`: a viewport's are u32."""
    def one(m):
        names = m.group(1).split(', ')
        def row(k):
            a = k.group(1).split(', ')
            return '(' + ', '.join(x + 'u32' if i < len(names) and names[i] in ('width', 'height') and re.fullmatch(r'[\d_]+', x) else x for i, x in enumerate(a)) + ')'
        return f'for ({m.group(1)}) in [' + re.sub(r'\(([^()]*)\)', row, m.group(2)) + ']'
    return re.sub(r'for \(([a-z_, ]*\bwidth\b[a-z_, ]*)\) in \[((?:\s*\([^()]*\),?)*\s*)\]', one, s)


def main():
    for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
        if '_embeds' in p or p.endswith('package.blood'): continue
        s = was = open(p).read()
        s = sizes(tried(contexts(words(lists(s)))))
        s = s.replace('js.of(20_000u64) << js.of(20i64)', 'js.of(20_000u64 << 20)').replace('js.of(5i64) * USD', 'js.of(5i64 * USD)').replace('js.of(depth) + js.of(1i64)', 'js.of(depth + 1)').replace('js.of(i) + js.of(1i64)', 'js.of(i + 1)').replace('js.of(tries) + js.of(1)', 'js.of(tries + 1)')
        s = re.sub(r'\((\w+(?:\.\w+)*\.on\(\)) catch \{ e => fail base\.oops\("\$e"\) \}\)', r'\1?', s)
        if s != was: open(p, 'w').write(s)
    # a type's private functions are its own file's: a test's are the package's
    for p in glob.glob('e2e/**/*_tests.blood', recursive=True):
        q = p.replace('_tests.blood', '.blood'); s = open(p).read()
        try: o = was = open(q).read()
        except OSError: continue
        for m in re.finditer(r'(?m)^priv fn ([A-Z]\w*\.(\w+)|\w+)(?=[<(])', o):
            if re.search(r'\b' + re.escape(m.group(2) or m.group(1)) + r'\(', s): o = o.replace(m.group(0), m.group(0)[5:])
        if o != was: open(q, 'w').write(o)


if __name__ == '__main__': main()
