"""model.py wire CRATE OUT_RUST OUT_BLOOD: the dispatchers over a crate's types; model.py cases CRATE SEED N [NAMES]: random texts of them."""
import os, re, sys, random
sys.path.insert(0, os.environ["W"] + "/blood/cell/tools"); argv = sys.argv; sys.argv = [os.environ["W"] + "/blood/cell/tools/shapes.py"]
import shapes; sys.argv = argv
from tree import *
ALL = shapes.rust_types()
def modpath(rel): p = rel[:-3].split("/"); return [x for x in p if x not in ("lib", "mod")]
def split(ty):
    out, d, at = [], 0, 0
    for i, c in enumerate(ty):
        if c in "<([": d += 1
        elif c in ">)]": d -= 1
        elif c == "," and d == 0: out.append(ty[at:i].strip()); at = i + 1
    if ty[at:].strip(): out.append(ty[at:].strip())
    return out
def find(crate, rel, name):
    for c in [crate, "proto", "core"]:
        f = ALL.get((c, name), [])
        for q, t in f:
            if q == rel: return c, q, t
        if f: return (c,) + f[0]
class Gen:
    def __init__(s, r, crate): s.r, s.crate = r, crate
    def ty(s, ty, crate, rel, d=0):
        r = s.r; ty = re.sub(r"&'?\w*\s*|\b(?:std|crate|super|self|serde_json|collections|fragment_proto|fragment_core)::", "", ty.strip()); ty = re.sub(r"^(?:\w+::)+", "", ty) if "<" not in ty.split("::")[0] else ty
        if ty.startswith("("): return ('a', [s.ty(x, crate, rel, d + 1) for x in split(ty[1:-1])])
        if ty.startswith("["): return ('a', [s.ty(ty[1:-1].split(";")[0], crate, rel, d + 1) for _ in range(r.randrange(3))])
        m = re.match(r"(?:\w+::)*(\w+)(?:<(.*)>)?$", ty, re.S)
        if not m: return st(r)
        n, a = m.group(1), split(m.group(2) or "")
        if n in ("String", "str", "char"): return ('t', json.dumps(r.choice(WORDS + ["a/b.txt", "agent", "fragment", "x--ab12", "1.2.3"]), ensure_ascii=r.random() < .5))
        if n == "bool": return ('t', r.choice(["true", "false"]))
        if n in ("f64", "f32"): return ('t', r.choice(["0", "1.5", "-2", "1e300", "0.1", "33.333333"]))
        if re.match(r"[iu]\d+$|usize$|isize$", n): return ('t', r.choice(["0", "1", "7", "200"] + (["-5"] if n[0] == "i" else []) + (["1766480000000", "9007199254740993"] if n[1:] in ("64", "size") else [])))
        if n in ("Box", "Rc", "Arc", "Cow") and a: return s.ty(a[-1], crate, rel, d)
        if n == "Option": return ('t', 'null') if r.random() < .25 or d > 7 else s.ty(a[0], crate, rel, d)
        if n in ("Vec", "BTreeSet", "HashSet", "VecDeque"): return ('a', [s.ty(a[0], crate, rel, d + 1) for _ in range(r.choice([0, 1, 1, 2]) if d < 5 else 0)])
        if n in ("BTreeMap", "HashMap", "Map") : return ('o', [(r.choice(WORDS + ["7", "a"]), s.ty(a[1] if len(a) > 1 else "Value", crate, rel, d + 1)) for _ in range(r.choice([0, 1, 2]) if d < 5 else 0)])
        if n in ("Value", "RawValue"): return any_value(r, d)
        f = find(crate, rel, n)
        return s.named(f, d) if f else st(r)
    def named(s, f, d):
        crate, rel, t = f; sd = shapes.serde(t["attrs"]); r = s.r
        if "try_from" in sd or "from" in sd: return s.ty(sd.get("try_from") or sd["from"], crate, rel, d)
        if t["kind"] == "struct":
            if t["open"] == "(":
                x = [s.ty(shapes.field(t, k, y)[1], crate, rel, d + 1) for _, k, y in t["members"]]
                return x[0] if len(x) == 1 else ('a', x)
            if "transparent" in sd: return s.ty(shapes.field(t, *t["members"][0][1:])[1], crate, rel, d)
            return ('o', s.fields(t, t["members"], sd.get("rename_all"), crate, rel, d))
        if not t["members"]: return st(r)
        if not any("Deserialize" in a or "Serialize" in a for a in t["attrs"]): return st(r)
        va, k, y = r.choice(t["members"]); name, o, inner = shapes.field(t, k, y); vs = shapes.serde(va)
        said = vs.get("rename") or shapes.cased(name, sd.get("rename_all"))
        form = vs.get("rename_all") or sd.get("rename_all_fields")
        if o == "{": value = ('o', s.fields(dict(t, kind="struct", open="{"), inner, form, crate, rel, d))
        elif o == "(":
            x = [s.ty(shapes.field(dict(t, kind="struct", open="("), k, y)[1], crate, rel, d + 1) for _, k, y in inner]; value = x[0] if len(x) == 1 else ('a', x)
        else: value = None
        if "untagged" in sd: return value or ('t', 'null')
        if "content" in sd: return ('o', [(sd["tag"], t_(said))] + ([(sd["content"], value)] if value else []))
        if "tag" in sd: return ('o', [(sd["tag"], t_(said))] + (value[1] if value and value[0] == 'o' else []))
        return ('o', [(said, value)]) if value else t_(said)
    def fields(s, t, members, form, crate, rel, d):
        out = []
        for a, k, y in members:
            sd = shapes.serde(a); n, ty = shapes.field(t, k, y)
            if "skip" in sd or "default" in sd and s.r.random() < (.4 if d < 4 else .95): continue
            v = s.ty(ty, crate, rel, d + 1)
            if "flatten" in sd: out += v[1] if v[0] == 'o' else []
            else: out.append((sd.get("rename") or shapes.cased(n, form), v))
        return out
def t_(x): return ('t', json.dumps(x))
def st(r): return t_(r.choice(WORDS))
def keys_of(t):
    sd = shapes.serde(t["attrs"]); out = [sd["tag"]] if "tag" in sd else []
    for a, k, y in t["members"]:
        f = shapes.field(t, k, y); s = shapes.serde(a)
        if f[0]: out.append(s.get("rename") or shapes.cased(f[0], sd.get("rename_all")))
        if t["kind"] == "enum":
            for b, k2, y2 in f[2]:
                g = shapes.field(dict(t, kind="struct", open=f[1]), k2, y2)
                if g[0]: out.append(shapes.serde(b).get("rename") or shapes.cased(g[0], s.get("rename_all") or sd.get("rename_all_fields")))
    return out or ["a"]
def usable(crate):
    """(name, module path, rust file, type, whether it is written too) of the public types that are read."""
    for (c, n), fs in sorted(ALL.items()):
        if c != crate: continue
        for rel, t in fs:
            d = " ".join(a for a in t["attrs"] if "derive" in a or "cfg_attr" in a); s, i = t["s"], t["start"]
            if t["indent"] or t["params"] or not re.match(r"pub (struct|enum)", s[i:].lstrip()): continue
            if "Deserialize" not in d: continue
            if "'a" in t["params"]: continue
            yield n, modpath(rel), rel, t, bool(re.search(r"\bSerialize", d))
def rust_path(crate, mods, name):
    """What Rust calls it from outside: a private module's types are its parent's (`pub use`)."""
    out = []
    for i, m in enumerate(mods):
        up = os.environ["W"] + "/crates/" + crate + "/src/" + "/".join(mods[:i])
        f = next(x for x in (up + "/lib.rs", up + "/mod.rs", up + ".rs") if os.path.exists(x))
        if re.search(rf"(?m)^pub mod {m}\b", open(f).read()): out.append(m)
    return "::".join(["fragment_" + crate] + out + [name])
def blood_name(crate, n, mods):
    p = os.environ["W"] + "/blood/" + crate + "/"
    for root, _, fs in os.walk(p):
        for f in fs:
            if not f.endswith(".blood") or "_tests" in f: continue
            s = open(os.path.join(root, f)).read(); ns = None; at = 0
            for m in re.finditer(r"(?m)^(?:namespace ([\w.]+)|pub (?:struct|enum) (?:[\w.]+\.)?(\w+)\b)", s):
                if m.group(1): ns = m.group(1)
                elif m.group(2) == n and (ns.split(".")[2:] == mods): return f"{ns}.{n}"
if __name__ == "__main__":
    crate = argv[2]
    if argv[1] == "wire":
        a, b, k = [], [], 0
        for crate in crate.split(","):
            for n, mods, rel, t, written in usable(crate):
                x = blood_name(crate, n, mods)
                if not x: print("no Blood type for", "::".join([crate] + mods + [n])); continue
                k += 1; id = "::".join([crate] + mods + [n]); f = "both" if written else "reads"
                a.append(f'        "{id}" => crate::{f}::<{rust_path(crate, mods, n)}>(how, b),'); b.append(f'        "{id}" => {f}<{x}>(how, b),')
        open(argv[3], "w").write("pub fn one(name: &str, how: u8, b: &[u8]) -> String {\n    match name {\n" + "\n".join(a) + '\n        _ => format!("?? {name}"),\n    }\n}\n')
        open(argv[4], "w").write("namespace both\n\nfn wired(name: str, how: str, b: [u8]) -> str {\n    match name {\n" + "\n".join(b) + '\n        _ => "?? $name",\n    }\n}\n')
        print(k, "types")
    else:
        r = random.Random(int(argv[3])); random.seed(int(argv[3])); only = argv[5].split(",") if len(argv) > 5 else None
        for n, mods, rel, t, _ in usable(crate):
            id = "::".join([crate] + mods + [n])
            if only and id not in only or not blood_name(crate, n, mods): continue
            g = Gen(r, crate)
            for l in lines(r, id, lambda _: g.named((crate, rel, t), 0), keys_of(t), int(argv[4])): print(l)
