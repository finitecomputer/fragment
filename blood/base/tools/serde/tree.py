"""JSON as a tree that keeps its text: ('o',[(key,value)]), ('a',[value]), ('t',token). Writing, and breaking."""
import json, random
WORDS = ["", "a", "é", "\u2028", "x\ny", "\"q\\", "0", "sent", "a/b", "😀", "null", "2026-01-01"]
KEYS = ["", "zz", "a", "id", "kind", "type", "op", "name", "é"]
TOKENS = ["null", "true", "false", "0", "-0", "1", "-1", "7", "255", "256", "65535", "65536", "4294967295", "4294967296", "2147483648", "-2147483649",
  "9007199254740993", "9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809", "18446744073709551615", "18446744073709551616",
  "1.0", "1.5", "-0.0", "1e3", "1E+2", "1e-7", "0.1", "1e400", "-1e400", "123456789012345678901234567890", "5e-324", "1e16", "1e15", "3.0e20", "1.7976931348623157e308",
  '""', '"x"', '"red"', '"\\u00e9"', '"\\ud83d\\ude00"', '"\\ud800"', '"\\u12"', '"\\x"', '"\t"', '"a\\/b"', "01", "1.", "-", "1e", ".5", "tru", "nul", "nan", "[]", "{}", "[1]", '{"a":1}', '["x",null]']
def t(x): return ('t', json.dumps(x, ensure_ascii=random.random() < .5))
OWN = "$serde_json::private::RawValue"
def own(r, d):
    """An object that begins with serde_json's own key: a text of JSON, mostly."""
    text = write(r, any_value(r, d + 1), r.random() < .1)
    held = [(OWN, ('t', json.dumps(text)) if r.random() < .8 else any_value(r, d + 1))]
    return ('o', held + [(r.choice(KEYS), any_value(r, d + 1)) for _ in range(r.choice([0, 0, 0, 1, 2]))])
def any_value(r, d=0):
    k = r.random()
    if k > .97: return own(r, d)
    if d > 3 or k < .6: return ('t', r.choice(TOKENS[:57])) if r.random() < .15 else r.choice([('t', x) for x in TOKENS[:32]] + [t(r.choice(WORDS))])
    if k < .8: return ('a', [any_value(r, d + 1) for _ in range(r.randrange(4))])
    return ('o', [(r.choice(KEYS + WORDS), any_value(r, d + 1)) for _ in range(r.randrange(4))])
def write(r, v, loose):
    s = (lambda: r.choice(["", "", "", " ", "\n", "\t", "\r\n ", "  "])) if loose else (lambda: "")
    def key(k):
        said = json.dumps(k, ensure_ascii=r.random() < .3)
        return said.replace("$", "\\u0024") if k == OWN and r.random() < .1 else said
    def go(v):
        if v[0] == 't': return v[1]
        if v[0] == 'a': return "[" + s() + ("," ).join(s() + go(x) + s() for x in v[1]) + "]"
        return "{" + s() + ",".join(s() + key(k) + s() + ":" + s() + go(x) + s() for k, x in v[1]) + "}"
    return s() + go(v) + s()
def spots(v, path=()):
    yield path
    if v[0] == 'a':
        for i, x in enumerate(v[1]): yield from spots(x, path + (i,))
    if v[0] == 'o':
        for i, (_, x) in enumerate(v[1]): yield from spots(x, path + (i,))
def at(v, path):
    for i in path: v = v[1][i] if v[0] == 'a' else v[1][i][1]
    return v
def put(v, path, f):
    if not path: return f(v)
    i, rest = path[0], path[1:]
    if v[0] == 'a': return ('a', v[1][:i] + [put(v[1][i], rest, f)] + v[1][i+1:])
    return ('o', v[1][:i] + [(v[1][i][0], put(v[1][i][1], rest, f))] + v[1][i+1:])
def bend(r, v, keys):
    """One change of the tree."""
    path = r.choice(list(spots(v)))
    def f(x):
        k = r.random()
        if x[0] == 'o' and k < .75:
            m = list(x[1]); j = r.randrange(7)
            if m and j == 0: del m[r.randrange(len(m))]
            elif m and j == 1: m.insert(r.randrange(len(m) + 1), r.choice(m))
            elif m and j == 2: i = r.randrange(len(m)); m[i] = (r.choice(keys), m[i][1])
            elif j == 3: m.insert(r.randrange(len(m) + 1), (r.choice(keys + KEYS), any_value(r)))
            elif j == 4: r.shuffle(m)
            elif j == 5: return ('a', [y for _, y in m])
            elif m: i = r.randrange(len(m)); m[i] = (m[i][0], ('t', 'null'))
            return ('o', m)
        if x[0] == 'a' and k < .5:
            m = list(x[1]); j = r.randrange(3)
            if m and j == 0: del m[r.randrange(len(m))]
            elif m and j == 1: m.insert(r.randrange(len(m) + 1), r.choice(m))
            else: m.insert(r.randrange(len(m) + 1), any_value(r))
            return ('a', m)
        if k > .97: return ('t', "[" * 126 + "]" * 126) if r.random() < .5 else ('t', '{"a":' * r.randrange(120, 130) + '1' + '}' * 128)
        return any_value(r)
    return put(v, path, f)
def crack(r, b):
    """One change of the bytes."""
    if not b: return b
    i = r.randrange(len(b)); j = r.randrange(5)
    c = r.choice([b"{", b"}", b"[", b"]", b",", b":", b'"', b"\\", b" ", b"\n", b"0", b"1", b"e", b"-", b".", b"t", b"n", b"\x00", b"\x1f", b"\xff", b"\xc3", b"\xe2\x82", "é".encode(), b"\\u", b"\\ud83d", b"null", b'","'])
    if j == 0: return b[:i]
    if j == 1: return b[:i] + b[i+1:]
    if j == 2: return b[:i] + c + b[i+1:]
    if j == 3: return b[:i] + c + b[i:]
    return b + c
def lines(r, name, make, keys, count):
    for _ in range(count):
        v = make(r)
        for _ in range(r.choice([0, 1, 1, 1, 2, 3])): v = bend(r, v, keys)
        b = write(r, v, r.random() < .4).encode()
        for _ in range(r.choice([0, 0, 0, 1, 1, 2])): b = crack(r, b)
        yield f"{name} {r.choice('sbbv')} {b.hex()}"
