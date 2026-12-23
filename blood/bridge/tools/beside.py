#!/usr/bin/env python3
"""beside.py RUST BLOOD… [-f NAME]: each fn of RUST beside its port, with
all that is only spelling taken off both (clones, borrows, namespaces,
types, `.0.` of a map's entry): prints the words that still differ, so a
review reads the differences alone. Order: the Rust's."""
import re, sys, difflib
args = sys.argv[1:]; only = None
if "-f" in args: k = args.index("-f"); only = args[k+1]; del args[k:k+2]
DROP = set("clone to_string into as_str to_owned mut move me self iter iter_mut into_iter collect cloned copied as_ref as_deref as_mut to_vec String Vec str ref pub crate fragment frag bridge super priv std vec string json items_view entries_view pairs list values values_view let _ sorted seq base js of text obj must expect unwrap sure try need needs All view from fails ? & | ; { } ( ) [ ] , : - > . => < $ new format get_mut get get_view unwrap_or_default Default default Option Some None ev log event map pair filter_map find iter keep as usize to_u64 to_i64 u64 u32 i64 return bool to_u32 match if else".split()) | {"\"", "::"}
def funcs(s, blood):
    out = {}
    L = s.split("\n"); i = 0
    while i < len(L):
        m = re.match(r"(\s*)(?:pub(?:\([\w:]+\))? |priv )?(?:async |const )*fn (?:(\w+)\.)?(\w+)", L[i])
        if m and not L[i].rstrip().endswith("}"):
            j = i
            while j < len(L) and not (L[j].startswith(m[1] + "}") and L[j].strip() in ("}", "})", "},")): j += 1
            out.setdefault(m[3].rstrip("_"), []).append((i + 1, "\n".join(L[i:j+1]))); i = j + 1; continue
        i += 1
    return out
def words(b):
    b = re.sub(r"(?m)^\s*//.*$", "", b); b = re.sub(r"(?m) // .*$", "", b)
    b = b.split("{", 1)[1] if "{" in b else b
    b = re.sub(r"base\.(must|sure)\(|\.(expect|unwrap)\((\"[^\"]*\")?\)", " ", b)
    b = re.sub(r"\"[^\"\n]*\"\)", lambda m: m[0], b)
    t = re.findall(r"\"(?:[^\"\\]|\\.)*\"|\w+|[^\s\w]", b); o = []
    for w in t:
        if w in DROP: continue
        if w.startswith('"'):
            w = re.sub(r"\$\{([^}]*)\}|\$(\w+)|\{(\w*)[^}]*\}", "§", w)
            if w in ('""',): continue
        o.append(w)
    return o
R = funcs(open(args[0]).read(), False); B = {}
for p in args[1:]:
    for k, v in funcs(open(p).read(), True).items(): B.setdefault(k, []).extend((p.split("/")[-1], *x) for x in v)
for name, rs in R.items():
    if only and name != only: continue
    bs = B.get(name)
    if not bs: print(f"== {name} (rust {rs[0][0]}): NO PORT BY THAT NAME"); continue
    for n, (line, body) in enumerate(rs):
        a = words(body); best = None
        for (p, bl, bb) in bs:
            c = words(bb); sm = difflib.SequenceMatcher(None, a, c, autojunk=False); q = sm.ratio()
            if best is None or q > best[0]: best = (q, p, bl, c, sm)
        q, p, bl, c, sm = best
        hunks = [f"   -{' '.join(a[i1:i2])[:220]}  +{' '.join(c[j1:j2])[:220]}" for op, i1, i2, j1, j2 in sm.get_opcodes() if op != "equal"]
        if hunks: print(f"== {name} rust {line} / {p}:{bl}  {q:.2f}"); print("\n".join(hunks))
