"""rows.py CASES RUST: the shortest case of each kind of answer, as rows of base/shape_serde_tests.blood."""
import subprocess, sys, re, collections
cases = open(sys.argv[1]).read().splitlines()
out = subprocess.run([sys.argv[2]], input=("\n".join(cases) + "\n").encode(), capture_output=True).stdout.decode().split("\n")
best = {}
for c, x in zip(cases, out):
    n, how, h = c.split(" "); b = bytes.fromhex(h)
    if x.startswith("no value") or x == "no text" or "Paired::" in x or n == "Paired" and "variant" in x: continue
    if n == "Mixed" and "expected value" in x or "control character" in x or "invalid number" in x: continue
    k = (n, how == "v", re.sub(r"\d+", "N", re.sub(r"`[^`]*`|\"[^\"]*\"", "_", x.split(" at line")[0])) if x[:2] == "no" else re.sub(r"[^{}\[\]:,\"]", "", x)[:12])
    if k not in best or len(b) < len(best[k][1]): best[k] = (how, b, x)
rows = collections.defaultdict(list)
for (n, v, k), (how, b, x) in sorted(best.items(), key=lambda e: str(e)):
    try: b.decode()
    except UnicodeDecodeError: continue
    if len(b) < 90: rows[n].append((how, b.decode(), x.replace("⏎", "\n")))
def q(s): return '"' + "".join({'"': '\\"', "\\": "\\\\", "\n": "\\n", "\t": "\\t", "\r": "\\r", "$": "$$"}.get(c, c if c >= " " and c not in "\u2028\x7f" else "\\u{%x}" % ord(c)) for c in s) + '"'
for n, r in rows.items():
    r = r[:: max(1, len(r) // 14)][:16]
    t = "std.json.Value" if n == "Value" else n
    print(f'test "{n}, as serde reads it" {{\n    for (how, text, says) in [')
    for how, b, x in r: print(f"        ({q(how)}, {q(b)}, {q(x)}),")
    print(f"    ] {{\n        assert both<{t}>(how, text) == says\n    }}\n}}\n")
