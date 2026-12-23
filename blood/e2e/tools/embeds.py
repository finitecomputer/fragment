#!/usr/bin/env python3
"""Writes every `*_embeds.blood` of e2e again from what the Rust module
`include_str!`s and `include_bytes!`s, byte for byte: a text is a `str`,
bytes are a `[u8; N]` (a kept `[u8]` would be a view of nothing):

    python3 e2e/tools/embeds.py      from blood/
"""
import glob, os, re

R = '../crates/e2e/src'


def text(b):
    s = b.decode()
    assert '\r' not in s
    return '"' + ''.join({'\\': '\\\\', '"': '\\"', '\n': '\\n', '\t': '\\t', '$': '$$'}.get(c, c if c >= ' ' else f'\\u{{{ord(c):x}}}') for c in s) + '"'


def raw(b):
    return 'b"' + ''.join({92: '\\\\', 34: '\\"', 10: '\\n'}.get(c, chr(c) if 32 <= c < 127 else f'\\x{c:02x}') for c in b) + '"'


sizes = {}
for e in sorted(glob.glob('e2e/**/*_embeds.blood', recursive=True)):
    m = e[4:-13]
    p = next(x for x in (f'{R}/{m}.rs', f'{R}/{m}/mod.rs') if os.path.exists(x))
    ns = re.search(r'^namespace (.*)$', open(e).read(), re.M).group(1)
    kinds = {}
    for kind, path in re.findall(r'include_(str|bytes)!\(\s*"([^"]*)"', open(p).read()): kinds.setdefault(path, set()).add(kind)
    out, names = [f'/// The files `{os.path.relpath(p, "..")}` includes. Written by e2e/tools/embeds.py.\nnamespace {ns}\n'], {}
    for path, ks in kinds.items():
        f = os.path.normpath(os.path.join(os.path.dirname(p), path)); b = open(f, 'rb').read()
        n = 'EMBED_' + re.sub(r'\W', '_', os.path.basename(path)).upper()
        assert names.setdefault(n, path) == path, (e, n)
        assert len(ks) == 1, (e, path, ks)
        r = os.path.relpath(f, '..')
        if ks == {'str'}: out.append(f'// {r}\npriv const {n}: str = {text(b)}\n')
        else: out.append(f'// {r}\npriv const {n}: [u8; {len(b)}] = {raw(b)}\n'); sizes[(ns, n)] = len(b)
    open(e, 'w').write('\n'.join(out))
    s = was = open(f'e2e/{m}.blood').read()
    for (x, n), size in sizes.items():
        if x == ns: s = re.sub(r'(const \w+: )\[u8(?:; \d+)?\]( = ' + n + r'\b)', rf'\g<1>[u8; {size}]\2', s)
    if s != was: open(f'e2e/{m}.blood', 'w').write(s)
print(len(sizes), 'kept as bytes')
