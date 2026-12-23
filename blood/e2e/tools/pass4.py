#!/usr/bin/env python3
"""The mistakes repeated all over the lanes, mended in one go once the package loads:

    python3 e2e/tools/pass4.py      from blood/, once

serde_json's words, the fakes as calls, Rust's panics as failures (`e2e.must`,
`e2e.sure`, `e2e.hold`), the `?` of what can fail only here, `try` for a Result
the Rust kept, and the `needs` rows (e2e/tools/calls.py)."""
import glob, re, sys
sys.path.insert(0, 'e2e/tools')
from text import Text, args, back, calls, put, steps, swap

FAKES = 'ai workos stripe push mail fake upstream openrouter observability'.split()
D = r'std\.Default\.default\(\)'


def closure(a):
    m = re.fullmatch(r'\{ (?:move |mut )?(\w+|\([\w, ]+\)) => (.*) \}', a, re.S)
    return m and (m.group(1), m.group(2))


def some_and(r, a):
    c = closure(a[0]) if len(a) == 1 else None
    if not c or '\n' in c[1]: return None
    return f'({r} is .Some({c[0]}) && {c[1]})' if ' || ' not in c[1] else f'({r} is .Some({c[0]}) && ({c[1]}))'


def json(s):
    s = steps(s, 'as_array', lambda r, a: f'js.array({r})' if not a else None)
    s = steps(s, 'as_object', lambda r, a: f'js.object({r})' if not a else None)
    s = steps(s, 'pointer', lambda r, a: f'js.pointer({r}, {a[0]})' if len(a) == 1 else None)
    s = steps(s, 'is_some_and', some_and)
    s = steps(s, 'is_u64', lambda r, a: f'{r}.as_u64().is_some()' if not a else None)
    s = steps(s, 'is_i64', lambda r, a: f'{r}.as_i64().is_some()' if not a else None)
    s = swap(s, r'\.is_string\(\)', '.is_str()')
    # `v.as_array().cloned().unwrap_or_default()` and its kind
    t, edits = Text(s), []
    for m in re.finditer(r' \?\? ' + D, s):
        if t.quoted[m.start()]: continue
        b = back(t, m.start()); x = s[b:m.start()]
        if x.startswith('js.array(') and t.pair.get(b + 8) == m.start() - 1:
            edits.append((b, m.end(), 'js.items(' + x[9:-1] + ')')); continue
        if x.endswith('.as_str()'): edits.append((m.start(), m.end(), ' ?? ""')); continue
        k = re.search(r'\.(?:map|and_then)\(\{ (?:move )?\w+ => (.*) \}\)$', x, re.S)
        if k and re.search(r'^(js\.(at|nth)\(.*\)|\w+\.body)\.clone\(\)$|^\w+\.body$', k.group(1), re.S) and '.map(' in x[x.rfind('.map('):x.rfind('.map(') + 5]:
            edits.append((m.start(), m.end(), ' ?? std.json.Value.Null'))
    s = put(s, edits)
    s = calls(s, r'(?<![\w.])js\.items', lambda m, a: None)
    return s


def compared(s):
    """`v["k"] == 3`: the other side is a value too."""
    t, edits = Text(s), []
    for m in re.finditer(r'(?<![\w.])js\.(at|nth)\(', s):
        if t.quoted[m.start()]: continue
        e = t.pair.get(m.end() - 1)
        if e is None: continue
        k = re.match(r' (==|!=) ("|(?:true|false)\b|-?\d[\d_]*(?:\.\d+)?(?![\w.]))', s[e + 1:e + 40])
        if not k: continue
        a = e + 1 + k.start(2); v = k.group(2)
        if v == '"': b = t.starts[a] + 1; new = f'js.text({s[a:b]})'
        elif v in ('true', 'false'): b = a + len(v); new = f'js.yes({v})'
        else: b = a + len(v); new = f'js.of({v}{"f64" if "." in v else "i64"})'
        edits.append((a, b, new))
    return put(s, edits)


def lane(s):
    """Rust's panics, which `run_one` caught, fail the lane."""
    s = swap(s, r'\?\? base\.broken\(', '?? fail e2e.broke(')
    s = swap(s, r'(?m)^(\s*)base\.broken\(', r'\1fail e2e.broke(')
    s = swap(s, r'=> base\.broken\(', '=> fail e2e.broke(')
    for w in ('must', 'sure'):
        s = calls(s, r'(?<![\w.])base\.' + w, lambda m, a, w=w: f'e2e.{w}({", ".join(a)})?')
    t, edits = Text(s), []
    for m in re.finditer(r'(?m)^( *)assert ([^\n]*)$', s):
        if t.quoted[m.start() + len(m.group(1))]: continue
        a = m.start() + len(m.group(1)); x, why, e = m.group(2), '', m.end()
        if any(o < c and a < o < e < c for o, c in t.pair.items()): print('assert by hand:', x[:80]); continue
        depth = [k for k in range(m.start(2), e) if s[k] == ',' and not t.quoted[k] and not any(o < c and o < k < c for o, c in t.pair.items() if m.start(2) <= o)]
        if depth: x, why = s[m.start(2):depth[-1]], s[depth[-1] + 1:e].strip()
        edits.append((a, e, f'e2e.hold({x}, {why or chr(34) + "assertion failed" + chr(34)})?'))
    return put(s, edits)


def main():
    tests = lambda p: p.endswith('_tests.blood')
    for p in sorted(glob.glob('e2e/**/*.blood', recursive=True)):
        if p.endswith('_embeds.blood') or p.endswith('package.blood'): continue
        s = was = open(p).read()
        s = compared(json(s))
        if not tests(p):
            for f in FAKES: s = swap(s, r'(?<![\w.])s\.' + f + r'\.(?=\w)', f's.{f}()?.')
        if p.startswith('e2e/lanes') and not tests(p): s = lane(s)
        if s != was: open(p, 'w').write(s)


main()
