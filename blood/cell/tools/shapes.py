"""shapes.py [--write] [--like=RUST.rs] X.blood…: gives each type of these files `shape.Serde`, from what
serde's attributes say of the same type in the Rust (crates/proto, crates/core, cell/src), beside the
`std.Json` it has. A type it cannot give one is named, with why: write that impl by hand (base/shape.blood
says how). Without --write it only tells."""
import os, re, sys
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.realpath(sys.argv[0])), "../../.."))
RUST = {"proto": "crates/proto/src", "core": "crates/core/src", "cell": "cell/src"}

def masked(s, blood):
    """The text with its comments and what its strings hold blanked, as long as before."""
    out, i, n = list(s), 0, len(s)
    def blank(a, b):
        for k in range(a, b):
            if out[k] != "\n": out[k] = " "
    while i < n:
        if s.startswith("//", i):
            j = s.find("\n", i); j = n if j < 0 else j; blank(i, j); i = j
        elif not blood and s.startswith("/*", i):
            j = s.find("*/", i) + 2; blank(i, j); i = j
        elif (m := re.compile(r'b?r(#*)"').match(s, i)) and not (i and (s[i-1].isalnum() or s[i-1] == "_")):
            j = s.find('"' + m.group(1), m.end()); blank(m.end(), j); i = j + 1 + len(m.group(1))
        elif s[i] == '"':
            j = string_end(s, i + 1, blood)
            blank(i + 1, j); i = j + 1
        elif s[i] == "'":
            m = re.compile(r"'(\\u\{[^}]*\}|\\x..|\\.|[^\\'])'").match(s, i)
            if m: blank(i + 1, m.end() - 1); i = m.end()
            else: i += 1
        else: i += 1
    return "".join(out)

def string_end(s, j, blood):
    """The quote that ends the string; in Blood `${` holds code, with strings of its own."""
    while s[j] != '"':
        if s[j] == "\\" or blood and s.startswith("$$", j): j += 2
        elif blood and s.startswith("${", j):
            d, j = 1, j + 2
            while d:
                if s[j] == '"': j = string_end(s, j + 1, blood)
                elif s[j] == "'" and (m := re.compile(r"'(\\.|[^\\'])'").match(s, j)): j = m.end() - 1
                d += (s[j] == "{") - (s[j] == "}"); j += 1
        else: j += 1
    return j

def close(m, i):
    o = m[i]; c = {"{": "}", "(": ")", "[": "]", "<": ">"}[o]; d = 0
    while True:
        if m[i] == o: d += 1
        elif m[i] == c and not (o == "<" and m[i-1] in "-="):
            d -= 1
            if d == 0: return i
        i += 1

def parts(m, a, b):
    """The members between a and b: split at commas (Blood: at line ends too) outside of brackets."""
    d, at, out = 0, a, []
    for i in range(a, b):
        c = m[i]
        if c in "([{" or c == "<": d += 1
        elif c in ")]}" or c == ">" and m[i-1] not in "-=": d -= 1
        elif c == "," and d == 0: out.append((at, i)); at = i + 1
    out.append((at, b))
    return [(x, y) for x, y in out if m[x:y].strip()]

def attrs_of(s, m, a, b, blood):
    """The attributes at the front of a member, and where the member itself starts."""
    said, i = [], a
    while True:
        while i < b and m[i].isspace(): i += 1
        if blood and m[i] == "@" :
            j = re.compile(r"@[\w.]+").match(m, i).end()
            if j < b and m[j] == "(": j = close(m, j) + 1
            said.append(s[i:j]); i = j
        elif not blood and m[i] == "#":
            j = close(m, m.index("[", i)) + 1; said.append(s[i:j]); i = j
        else: return said, i

def types(s, blood):
    m, out = masked(s, blood), []
    for t in re.finditer(r"(?m)^([ \t]*)((?:pub(?:\([^)]*\))? |priv )?)(struct|enum) (\w+(?:\.\w+)*)", m):
        i = t.end()
        while m[i].isspace(): i += 1
        params = ""
        if m[i] == "<": j = close(m, i); params = s[i:j+1]; i = j + 1
        while m[i].isspace(): i += 1
        # attributes: the lines above that are part of it
        a = t.start()
        while True:
            k = m.rfind("\n", 0, a - 1) + 1 if a else 0
            line = m[k:a].strip()
            if a == 0 or not line and s[k:a].strip() == "" : break
            if line and line[0] not in "#@" and not re.match(r"[\w\s,=\"()\[\]:.!-]*\)\]?$", line): break
            a = k
        said, _ = attrs_of(s, m, a, t.start() + len(t.group(1)), blood)
        members = []
        if m[i] in "{(":
            j = close(m, i)
            for x, y in parts(m, i + 1, j):
                fa, k = attrs_of(s, m, x, y, blood)
                members.append((fa, k, y))
        out.append(dict(name=t.group(4).split(".")[-1], kind=t.group(3), open=m[i], params=params, attrs=said, members=members, start=t.start(), s=s, m=m, indent=t.group(1)))
    return out

def field(t, k, y):
    """(name, type) of a struct's member; of an enum's: (name, what it holds, its members)."""
    m, s = t["m"], t["s"]
    x = re.compile(r"(pub(\([^)]*\))? |priv )?").match(m, k).end()
    if t["kind"] == "struct":
        if t["open"] == "(": return None, s[x:y].strip()
        n = re.compile(r"(?:r#)?(\w+)\s*:").match(m, x)
        ty = s[n.end():y] if n else ""
        return (n.group(1) if n else m[x:y].strip()), re.sub(r"\s*=[^=]*$", "", re.sub(r"//.*", "", ty)).strip()
    n = re.compile(r"\w+").match(m, x); i = n.end()
    while i < y and m[i].isspace(): i += 1
    if i >= y: return n.group(0), "", []
    j = close(m, i); blood = t.get("blood")
    inner = []
    for a, b in parts(m, i + 1, j):
        fa, q = attrs_of(s, m, a, b, blood)
        inner.append((fa, q, b))
    return n.group(0), m[i], inner

def serde(attrs):
    """What serde's attributes say, as one dictionary."""
    out = {}
    for a in attrs:
        w = re.match(r"#\[serde\((.*)\)\]$", a, re.S)
        if not w: continue
        for k in re.findall(r'(\w+)(?:\s*=\s*"([^"]*)"|\s*\([^)]*\))?\s*(?:,|$)', w.group(1).strip()): out[k[0]] = k[1] if k[1] else True
    return out

def cased(name, form):
    if form in (None, True): return name
    w = re.findall(r"[A-Z]?[a-z0-9]+|[A-Z]+(?![a-z])", name) if name[0].isupper() else name.split("_")
    pascal = name[0].isupper()
    if form == "lowercase": return name.lower()
    if form == "UPPERCASE": return name.upper()
    if form in ("snake_case", "kebab-case"):
        x = re.sub(r"(?<!^)([A-Z])", r"_\1", name).lower() if pascal else name
        return x if form == "snake_case" else x.replace("_", "-")
    if form in ("camelCase", "PascalCase"):
        x = name if pascal else "".join(p[:1].upper() + p[1:] for p in name.split("_"))
        return x[0].lower() + x[1:] if form == "camelCase" else x
    raise SystemExit("a form: " + form)

EMPTY = {"Option::is_none", "Vec::is_empty", "std::ops::Not::not", "is_default", "crate::is_default", "std::collections::BTreeMap::is_empty", "BTreeMap::is_empty", "String::is_empty", "is_zero", "is_zero_u64", "Map::is_empty", "is_true", "ClientAuth::is_post"}
GIVEN = {"present", "deserialize_some_value", "named"} # core/facet.rs has another `present`, which is `Option::deserialize`
YES = {"default_true", "crate::default_true"}

def of_field(sd, form, blood_name, rust_name, rty, bty, why):
    """The shape attributes of a member, and what cannot be said."""
    out = []
    name = sd.get("rename") or cased(rust_name, form) if rust_name else None
    if name and name != cased(blood_name, form): out.append(f'rename: "{name}"')
    d = sd.get("default")
    if d is True: out.append("default: true")
    elif d in YES or bty == "bool" and d in ("woken", "StorageToken::writes"): out.append("yes: true")
    elif d == "SeatKind::sold": out.append('or: "SeatAlwaysOn"')
    elif d: why.append(f"{blood_name}: default = {d}")
    if "skip_serializing_if" in sd:
        if sd["skip_serializing_if"] in EMPTY: out.append("omit_empty: true")
        else: why.append(f"{blood_name}: {sd['skip_serializing_if']}")
    w = sd.get("deserialize_with")
    if w in GIVEN: out.append("given: true"); (None if d else out.append("needed: true"))
    elif w == "Option::deserialize": out.append("needed: true")
    elif w: why.append(f"{blood_name}: deserialize_with = {w}")
    if "flatten" in sd: out.append("flatten: true")
    if "skip" in sd: out.append("skip: true")
    if "skip_serializing" in sd: out.append("unsaid: true")
    if "alias" in sd or "serialize_with" in sd or "with" in sd: why.append(f"{blood_name}: {sorted(sd)}")
    if rty and "RawValue" in rty and "Raw" not in bty and bty != "":
        if bty == "str": out.append("raw: true")
        else: why.append(f"{blood_name}: {rty} is {bty}")
    return out

def shape_of(r, b, why):
    """Attributes of the whole and of each member: (container, [(offset, attrs)])."""
    sd = serde(r["attrs"]); whole, inner = [], []
    form = sd.get("rename_all")
    for k in ("untagged", "try_from", "from", "into"):
        if k in sd: why.append(f"{k}" + (f" = {sd[k]}" if sd[k] is not True else ""))
    for k in ("rename_all", "rename_all_fields", "tag", "content"):
        if k in sd: whole.append(f'{k}: "{sd[k]}"')
    if "tag" in sd and r["kind"] == "struct": why.append("a struct with a tag")
    if "deny_unknown_fields" in sd: whole.append("deny_unknown_fields: true")
    if r["kind"] != b["kind"]: why.append(f"a {r['kind']} there, a {b['kind']} here"); return whole, inner
    if len(r["members"]) != len(b["members"]): why.append(f"{len(r['members'])} members there, {len(b['members'])} here"); return whole, inner
    if r["kind"] == "struct":
        if r["open"] == "(":
            if len(r["members"]) == 1: whole.append("transparent: true")
            else: whole.append("list: true")
        elif "transparent" in sd: whole.append("transparent: true")
        for (ra, rk, ry), (ba, bk, by) in zip(r["members"], b["members"]):
            rn, rt = field(r, rk, ry); bn, bt = field(b, bk, by)
            if rn and rn != bn and rn.rstrip("_") != bn.rstrip("_"): why.append(f"{rn} there, {bn} here")
            a = of_field(({"default": True} if "default" in sd else {}) | serde(ra), form, bn, rn, rt, bt, why)
            if a: inner.append((bk, a))
        return whole, inner
    for (ra, rk, ry), (ba, bk, by) in zip(r["members"], b["members"]):
        rn, ro, rin = field(r, rk, ry); bn, bo, bin_ = field(b, bk, by)
        rs = serde(ra); a = []
        name = rs.get("rename") or cased(rn, form)
        if name != cased(bn, form): a.append(f'rename: "{name}"')
        if "rename_all" in rs: a.append(f'rename_all: "{rs["rename_all"]}"')
        if "other" in rs: a.append("other: true")
        if ro == "{" and not rin: a.append("braced: true")
        if "skip" in rs or "untagged" in rs: why.append(f"{bn}: {sorted(rs)}")
        if a: inner.append((bk, a))
        if len(rin) != len(bin_): why.append(f"{bn}: {len(rin)} there, {len(bin_)} here"); continue
        if ro == "(" and len(rin) > 1: why.append(f"{bn}: a tuple of {len(rin)}")
        if ro != bo: why.append(f"{bn}: {ro} there, {bo} here")
        vform = rs.get("rename_all") or sd.get("rename_all_fields")
        for (fa, fk, fy), (ga, gk, gy) in zip(rin, bin_):
            fake = lambda t, k, y: (lambda x: x)(field(dict(t, kind="struct", open="{" if ro == "{" else "("), k, y))
            fn, ft = fake(r, fk, fy); gn, gt = fake(b, gk, gy)
            if ro == "(":
                if serde(fa) and serde(fa) != {"deserialize_with": "record_through_value"}: why.append(f"{bn}: {sorted(serde(fa).items())}")
                if ft and "RawValue" in ft and "Raw" not in gt: why.append(f"{bn}: raw")
                continue
            if fn != gn and fn.rstrip("_") != gn.rstrip("_"): why.append(f"{bn}.{fn} there, {gn} here")
            x = of_field(serde(fa), vform, gn, fn, ft, gt, why)
            if x: inner.append((gk, x))
    return whole, inner

def own_shape(b):
    """The same, of a type the Rust has under another name (a row inside a function): from its `std.Json`."""
    def of(attrs):
        out = []
        for a in attrs:
            w = re.match(r"@std\.Json\((.*)\)$", a, re.S)
            if w: out += [x.strip() for x in w.group(1).split(",")]
        if "omit_empty: true" in out and "default: true" not in out: out.insert(0, "default: true")
        return out
    inner = []
    for ba, bk, by in b["members"]:
        if of(ba): inner.append((bk, of(ba)))
        if b["kind"] == "enum":
            for fa, fk, fy in field(b, bk, by)[2]:
                if of(fa): inner.append((fk, of(fa)))
    return of(b["attrs"]), inner

def rust_types():
    out = {}
    for crate, d in RUST.items():
        for base, _, files in os.walk(os.path.join(ROOT, d)):
            for f in files:
                if f.endswith(".rs"):
                    p = os.path.join(base, f); s = open(p).read()
                    for t in types(s, False):
                        if any("Serialize" in a or "Deserialize" in a for a in t["attrs"]): out.setdefault((crate, t["name"]), []).append((os.path.relpath(p, os.path.join(ROOT, d)), t))
    return out

def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]; write = "--write" in sys.argv
    known = rust_types(); given = by_hand = 0
    for p in args:
        s = open(p).read(); here = os.path.relpath(p, os.path.join(ROOT, "blood")); crate, rel = here.split("/", 1)
        crate = "cell" if crate.startswith("cell") else crate
        puts = []
        hand = set(re.findall(r"(?m)^\s*impl std\.Json for (?:\w+\.)*(\w+)", masked(s, True)))
        done = set(re.findall(r"(?m)^\s*impl shape\.Serde for (?:\w+\.)*(\w+)", masked(s, True)))
        for t in types(s, True):
            t["blood"] = True
            derive = next((a for a in t["attrs"] if a.startswith("@derive(")), None)
            derived = derive and "std.Json" in derive
            if derive and "shape.Serde" in derive or t["name"] in done or not derived and t["name"] not in hand: continue
            found = known.get((crate, t["name"]), [])
            best = [r for q, r in found if q.rsplit(".", 1)[0] == rel.rsplit(".", 1)[0]] or [r for q, r in found if q.rsplit(".", 1)[0].startswith(rel.rsplit(".", 1)[0].split("_")[0])] or [r for _, r in found]
            why = []
            if not best and derived:
                whole, inner = own_shape(t); print(f"{here}: {t['name']}: no such type there, taken from its std.Json")
            elif not best: why.append("no such type there")
            else:
                r = best[0]
                whole, inner = shape_of(r, t, why)
                for other in best[1:]:
                    if shape_of(other, t, [])[0:1] != (whole,): why.append("more than one there"); break
            if why: by_hand += 1; print(f"{here}: {t['name']}: " + "; ".join(why)); continue
            given += 1
            at = s.rfind("\n", 0, t["start"]) + 1
            ind = t["indent"]
            if derive:
                i = s.rindex(derive, 0, t["start"]); puts.append((i + len(derive) - 1, ", shape.Serde"))
            else: puts.append((at, f"{ind}@derive(shape.Serde)\n"))
            if whole: puts.append((at, f"{ind}@shape.Serde({', '.join(whole)})\n"))
            for k, a in inner:
                line = s.rfind("\n", 0, k) + 1
                front = s[line:k]
                if front.strip() == "": puts.append((k, f"@shape.Serde({', '.join(a)})\n{front}"))
                else: puts.append((k, f"@shape.Serde({', '.join(a)}) "))
        if write and puts:
            for i, x in sorted(enumerate(puts), key=lambda e: (-e[1][0], -e[0])): s = s[:x[0]] + x[1] + s[x[0]:]
            open(p, "w").write(s)
    print(given, "given,", by_hand, "to do by hand")
if __name__ == "__main__": main()
