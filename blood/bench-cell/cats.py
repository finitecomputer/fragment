"""Cycles a request by cause, side beside side, from prof.mjs's folder.
   python3 cats.py DIR [job …] [--top=N]: also each side's N largest symbols
   python3 cats.py --hot=blood[,least %] DIR …: that side's functions over 0.05 %
   of the Wasm's cycles in any job of these folders, the hottest first"""
import collections, glob, os, re, subprocess, sys
PERF = os.environ.get("PERF", "/usr/lib/linux-tools-6.8.0-117/perf")
args = [a for a in sys.argv[1:] if not a.startswith("--")]; top = int(next((a[6:] for a in sys.argv if a.startswith("--top=")), 0))
d, only = args[0], args[1:]
def kind(dso, sym):
    if sym.startswith("JS:"):
        if re.search(r"-(liftoff)$", sym): return "wasm (liftoff)"
        if re.search(r"-(turbofan)$", sym): return "wasm"
        if re.match(r"JS:[*~^+]*\S* ?", sym) and re.search(r":\d+:\d+$|\.m?js", sym): return "javascript"
        return "javascript"
    if "wasm" in sym.lower() and "Builtins" in sym: return "wasm<->js"
    if sym.startswith("Builtins_"): return "v8 builtins"
    if "tcmalloc" in sym or sym.startswith("operator "): return "malloc"
    if sym.startswith("sqlite3") or "sqlite" in sym.lower(): return "sqlite"
    if "v8::" in sym: return "v8 runtime"
    if sym.startswith("0x") or "[kernel" in dso: return "kernel/unknown"
    return "workerd, kj, other"
def load(f):
    n = int(re.match(r"# (\d+)", open(f[:-5] + ".txt").readline()).group(1))
    out = subprocess.run([PERF, "report", "--stdio", "-g", "none", "--no-children", "-F", "period,dso,symbol", "-t", "\t", "-i", f], capture_output=True, text=True).stdout
    rows = []
    for l in out.splitlines():
        p = l.split("\t")
        if len(p) == 3 and p[0].strip().isdigit(): rows.append((int(p[0]), p[1].strip(), re.sub(r"^\[.\] ", "", p[2].strip())))
    # perf may lose samples: a side it did not see whole is no measure beside the other
    whole = re.match(r"# .*, (\d+) cycles", open(f[:-5] + ".txt").readline()); seen = sum(r[0] for r in rows) / int(whole.group(1)) if whole else 1
    if not 0.85 < seen < 1.15: print(f"!! {os.path.basename(f)}: perf saw {seen:.0%} of its cycles; its shares hold, its sums do not")
    return n, rows
hot = next((a[6:] for a in sys.argv if a.startswith("--hot=")), "")
if hot:
    side, _, least = hot.partition(","); least = float(least or 0.05); where = collections.defaultdict(dict); total = {}
    for f in sorted(f for d in args for f in glob.glob(f"{d}/*.{side}.data")):
        job = os.path.basename(f).split(".")[0]; n, rows = load(f); c = collections.Counter()
        for p, dso, sym in rows:
            if kind(dso, sym) in ("wasm", "wasm (liftoff)"):
                # (no index, no tier, and none of the compiler's hashes: they move with the build)
                name = re.sub(r"-\d+-(turbofan|liftoff)$", "", sym)[3:]
                c[re.sub(r"\[[0-9a-f]{8,}\]|\.llvm\.\d+|::h[0-9a-f]{16}$|\.[0-9a-f]{16}$", "", name).lstrip("*~^+")] += p
        total[job] = sum(c.values()) / n / 1000
        for name, p in c.items(): where[name][job] = p / n / 1000
    share = lambda name, job: 100 * where[name][job] / total[job]
    rows = sorted(((max(share(n, j) for j in w), n) for n, w in where.items()), reverse=True); rows = [r for r in rows if r[0] >= least]
    print(f"# {len(rows)} functions over {least} % of the Wasm's cycles in one of {len(total)} jobs")
    print("# most %   mean %  jobs  hottest in (thousand cycles a call)  function")
    for most, name in rows:
        top3 = sorted(where[name], key=lambda j: -share(name, j)); mean = sum(share(name, j) for j in where[name]) / len(total)
        print("%7.2f  %7.3f  %4d  %-60s  %s" % (most, mean, sum(share(name, j) >= least for j in top3), " ".join(f"{j}:{where[name][j]:.1f}" for j in top3[:2])[:60], name))
    sys.exit()
jobs = sorted({os.path.basename(f).split(".")[0] for f in glob.glob(d + "/*.data")})
for job in only or jobs:
    sides = sorted({os.path.basename(f).split(".")[1] for f in glob.glob(f"{d}/{job}.*.data")}, reverse=True)
    all = {}
    for s in sides:
        n, rows = load(f"{d}/{job}.{s}.data"); c = collections.Counter()
        for p, dso, sym in rows: c[kind(dso, sym)] += p / n / 1000
        all[s] = (c, n, rows)
    print(f"== {job}: thousand cycles a request")
    keys = sorted({k for c, _, _ in all.values() for k in c}, key=lambda k: -max(c[k] for c, _, _ in all.values()))
    print("%-22s" % "", *("%9s" % s for s in sides))
    for k in keys: print("%-22s" % k, *("%9.0f" % all[s][0][k] for s in sides))
    print("%-22s" % "all", *("%9.0f" % sum(all[s][0].values()) for s in sides))
    for s in sides:
        c = collections.Counter()
        for p, dso, sym in all[s][2]:
            if sym.startswith("JS:"): c[re.sub(r"-\d+-(turbofan|liftoff)$", r" \1", sym)[:110]] += p / all[s][1] / 1000
        if top:
            print(f"-- {s}")
            for sym, v in c.most_common(top): print("   %7.1f  %s" % (v, sym))
