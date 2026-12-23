#!/usr/bin/env python3
"""JSON beside what is not JSON (run it again after a merge; it changes
nothing twice):

- `js.at(v, "k") == x` is `js.at(v, "k") == js.of(x)`: serde_json compares a
  Value with a text, a number or a bool, Blood compares like with like. A
  literal is `js.text("…")`, `js.yes(true)`, `js.of(3i64)`. The same for `!=`,
  for what a page's `eval` answers, and with the sides the other way round;
- `seq.filter_map(xs, { x => js.at(x, "k") })` had an `.as_str()`, which the
  drafter drops (it is nothing on a String): put back;
- `js.is_true(js.at(v, "k"))` is `js.is_true(v, "k")`.
"""
import re, glob, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, back

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
FILES = [p for p in glob.glob(os.path.join(ROOT, 'e2e/**/*.blood'), recursive=True) if '_embeds' not in p]
EVAL = r'(?:eval|eval_in_frame|eval_in_isolated_frame|eval_by_the_person)'


def is_json(x):
    """The last call made is one that answers JSON."""
    if x.startswith(('js.text(', 'js.yes(', 'js.of(', 'js.obj(', 'js.list(', 'std.json.Value', 'js.all(')): return True
    if not x.endswith((')', ')?')): return False
    t = Text(x); e = len(x) - (2 if x.endswith('?') else 1)
    o = next((k for k, v in t.pair.items() if v == e), None)
    if o is None: return False
    return bool(re.search(r'(^|[^\w.])js\.(at|nth)$', x[:o]) if x.endswith(')') else re.search(r'\.' + EVAL + '$', x[:o]))


def wrapped(x):
    if x in ('true', 'false'): return f'js.yes({x})'
    if x.startswith('!') or x.startswith('('): return None
    if x[0] == '"': return f'js.text({x})'
    if re.fullmatch(r'-?\d[\d_]*', x): return f'js.of({x}i64)'
    if x.startswith(('.', 'js.', 'std.json', '[', '{')) or re.match(r'(if|match|move|try)\b', x): return None
    return f'js.of({x})'


def end_of(t, i):
    """Where the operand that starts at `i` ends: a chain, a text, a number."""
    s = t.s
    if s[i] == '"' or s.startswith('b"', i): return t.starts.get(i, i) + 1
    m = re.compile(r'-?\d[\d_.]*\w*').match(s, i)
    if m: return m.end()
    e = t.chain(i)[0]
    # `== NAME {` opens the block of an `if`, no struct of that name
    k = re.match(r'[A-Z][A-Z0-9_]*(?= \{)|[\w.]*\.[A-Z][A-Z0-9_]*(?= \{)', s[i:e])
    return i + k.end() if k else e


def beside(s):
    t = Text(s); out = []
    for m in re.finditer(r' (==|!=) ', s):
        if t.quoted[m.start()]: continue
        a, b = back(t, m.start()), m.end()
        left = s[a:m.start()]
        if not left: continue
        e = end_of(t, b)
        right = s[b:e]
        if not right: continue
        if is_json(left) and not is_json(right):
            new = wrapped(right)
            if new: out.append((b, e, new))
        elif is_json(right) and not is_json(left) and not left.startswith(('"', '.')):
            new = wrapped(left)
            if new and not re.match(r'\d', left): out.append((a, m.start(), new))
    for a, b, new in sorted(out, reverse=True): s = s[:a] + new + s[b:]
    return s, len(out)


def texts(s):
    t = Text(s); out = []
    for m in re.finditer(r'\bseq\.filter_map\(', s):
        c = t.pair.get(m.end() - 1)
        if not c or t.quoted[m.start()] or s[c - 2:c] != ' }': continue
        o = next((k for k, v in t.pair.items() if v == c - 1), None)
        k = re.match(r'\{ (?:move )?\w+ => ', s[o:]) if o else None
        if not k: continue
        body = s[o + len(k[0]):c - 2]
        if is_json(body) and body.startswith('js.') and '\n' not in body: out.append((c - 2, '.as_str()'))
    for a, new in sorted(out, reverse=True): s = s[:a] + new + s[a:]
    return s, len(out)


if __name__ == '__main__':
    n = [0, 0]
    for p in FILES:
        s = was = open(p).read()
        s = re.sub(r'js\.is_true\(js\.at\((\w[\w.]*), ("[^"]*")\)\)', r'js.is_true(\1, \2)', s)
        s, a = beside(s); s, b = texts(s); n[0] += a; n[1] += b
        if s != was: open(p, 'w').write(s)
    print(n[0], 'compared;', n[1], 'texts')
