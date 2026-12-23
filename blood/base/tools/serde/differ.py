"""python3 differ.py CASES RUST BLOOD [SHOWN]: runs both and shows where they differ, by type and by the shape of the words."""
import subprocess, sys, re, collections
cases = open(sys.argv[1]).read().splitlines(); shown = int(sys.argv[4]) if len(sys.argv) > 4 else 20
data = ("\n".join(cases) + "\n").encode()
def run(p):
    d = subprocess.run([p], input=data, capture_output=True)
    if d.returncode: print(p, "ended", d.returncode, d.stderr[-400:])
    return d.stdout.decode(errors="replace").split("\n")
a, b = run(sys.argv[2]), run(sys.argv[3])
bad = collections.defaultdict(list); ok = 0
for c, x, y in zip(cases, a, b):
    y = y.replace("expected u64", "expected usize") if "expected usize" in x else y # Blood has no other u64
    if x == y: ok += x[:2] == "ok"; continue
    n, how, h = c.split(" ")
    k = (n, re.sub(r"\d+", "N", re.sub(r"`[^`]*`|\"[^\"]*\"", "_", x if x[:2] == "no" else "ok"))[:70], re.sub(r"\d+", "N", re.sub(r"`[^`]*`|\"[^\"]*\"", "_", y if y[:2] == "no" else "ok"))[:70])
    if x[:2] != y[:2] or x[:2] == "ok": k = (n + " !!",) + k[1:]
    bad[k].append((len(h), how, bytes.fromhex(h), x, y))
total = sum(map(len, bad.values())); worse = sum(len(v) for k, v in bad.items() if "!!" in k[0])
print(len(cases), "cases,", len(a) - 1, len(b) - 1, "answers;", ok, "read well the same;", total, "differ,", worse, "of them in more than words")
for k, v in sorted(bad.items(), key=lambda x: ("!!" not in x[0][0], -len(x[1])))[:shown]:
    v.sort(key=lambda x: x[0]); _, how, h, x, y = v[0]
    print(f"--- {len(v)} {k[0]} {how} {h[:300]}\n  rust  {x[:300]}\n  blood {y[:300]}")
sys.exit(1 if worse else 0)
