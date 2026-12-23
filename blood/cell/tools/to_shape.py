"""to_shape.py [--write] FILE...: a package's calls of std.Json (and of base's `js.of`, which is made of it) turned to shape.Serde's.

    std.json.encode  js.raw_of     -> shape.text       std.json.decode  js.decode  -> shape.decode
    js.bytes_of                    -> shape.bytes      js.decode_bytes             -> shape.decode_bytes
    js.of  js.read                 -> shape.of, .read  js.pretty_bytes  js.all     -> shape.pretty_bytes, .all
    <T: std.Json>                  -> <T: shape.Serde>

What stands in an `impl std.Json for …` stays: other packages still read and write these types with it."""
import re, sys
CALLS = {"std.json.encode": "text", "js.raw_of": "text", "std.json.decode": "decode", "js.decode": "decode", "js.bytes_of": "bytes",
         "js.decode_bytes": "decode_bytes", "std.json.decode_bytes": "decode_bytes", "js.of": "of", "js.read": "read", "js.pretty_bytes": "pretty_bytes", "js.all": "all"}
def kept(lines):
    """Whether each line stays: a comment, an attribute, or inside an `impl std.Json for`."""
    inside, out = None, []
    for l in lines:
        if inside is None and re.match(r"\s*impl(<.*>)? std\.Json for ", l): inside = len(l) - len(l.lstrip())
        out.append(inside is not None or bool(re.match(r"\s*(//|@)", l)))
        if inside is not None and l.rstrip() == " " * inside + "}": inside = None
    return out
def turned(s):
    lines = s.split("\n")
    for i, stays in enumerate(kept(lines)):
        if stays: continue
        l = re.sub(r"(?<![\w.])(std\.json|js)\.(\w+)(?=[<(])", lambda m: "shape." + CALLS[m.group()] if m.group() in CALLS else m.group(), lines[i])
        lines[i] = re.sub(r"(?<=[:+] )std\.Json\b(?!\.)", "shape.Serde", l)
    return "\n".join(lines)
if __name__ == "__main__":
    write = "--write" in sys.argv; n = 0
    for p in (a for a in sys.argv[1:] if not a.startswith("--")):
        s = open(p).read(); t = turned(s); n += s != t
        if write and s != t: open(p, "w").write(t)
    print(n, "files changed" if write else "files would change")
