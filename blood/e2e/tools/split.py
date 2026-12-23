"""A long lane's tail as a function of its own (Blood nests a scope at each
`let`, and refuses a body of some 250 of them).

    python3 e2e/tools/split.py TYPES.json FILE FN 'the // line it starts at' NEW 'its doc'      from blood/

The tail's captured names become its parameters, their types from
rust-analyzer; the site calls it. Run it on lifted code (closures.py)."""
import re, sys
sys.path.insert(0, 'e2e/tools')
import closures as C
import rust
from text import Text


def split(path, fn, at, new, doc):
    s = open(path).read()
    a, o, e, _ = next(h for h in C.heads(s) if h[3] == fn)
    k = s.index('    // ' + at, a)
    assert k < e, (fn, at)
    t = Text(s)
    outer, whole, tail = C.params_of(s[a:o]), C.bindings(t, o, e), C.bindings(t, k, e)
    R = rust.Rust(path.replace('.blood', '.rs').replace('e2e/lanes/', 'lanes/'), C.DATA[path.replace('.blood', '.rs').replace('e2e/lanes/', 'lanes/')])
    # the Rust at the tail: its first text of some length, said once
    for m in re.finditer(r'"([^"$\\\n]{24,})"', s[k:e]):
        if R.t.count(m.group(1)) == 1: here = R.t.index(m.group(1)); break
    names = [n for n in C.free(t, k, e, tail) if n in outer or any(x <= k <= y for x, y in whole.get(n, ()))]
    params, args, body = [], [], s[k:e]
    for n in names:
        mode, ty = outer.get(n, ('', None)) if n in outer and not any(x <= k <= y for x, y in whole.get(n, ())) else ('', None)
        if ty is None:
            r = R.local(n, here)
            ty = r and C.T.blood(r, re.search(r'^namespace ([\w.]+)', s, re.M).group(1), R.t)
        if ty is None: print(f'{path}: {fn}: the type of `{n}`: {r}'); ty = '?'
        if ty.endswith(('.Suite', '.Browser', '.Socket')) or re.search(r'(?m)(?<![\w.])' + n + r'(\.\w+)* (=|\+=|-=|&=|\|=) |(?<![\w.])' + n + r'\.(push|insert|append_cloned|remove|clear|extend_from_slice|retain)\(', body): mode = 'mut '
        params.append(f'{mode}{n}: {ty}'); args.append(('mut ' if mode == 'mut ' else '') + n)
    sig = s[a:o]
    f = f"\n/// {doc}\npriv fn {new}({', '.join(params)}) needs {{ e2e.All }} fails {{ base.Oops }} {{\n"
    s = s[:k] + f"    {new}({', '.join(args)})?\n}}\n" + f + s[k:]
    open(path, 'w').write(s)


if __name__ == '__main__':
    split(*sys.argv[2:])
