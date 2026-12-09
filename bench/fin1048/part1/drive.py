# FIN-1048 PR 0 part 1 driver: one /run per (variant, hint, round); appends JSONL. Token read from file, never printed.
import json, sys, time, urllib.request, os
base = "https://fin1048-warmth.finite-dev.workers.dev/run"
tok = open(os.path.expanduser("~/.cache/claude-fin1048/part1/token")).read().strip()
out = os.path.expanduser("~/.cache/claude-fin1048/part1/results.jsonl")
def run(variant, hint, rnd):
    url = f"{base}?variant={variant}&hint={hint}&round={rnd}&token={tok}"
    t0 = time.time()
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "fragment-e2e/1"})
        with urllib.request.urlopen(req, timeout=240) as r:
            res = json.loads(r.read())
    except Exception as e:
        res = {"variant": variant, "label": f"{variant}-{hint}-{rnd}", "error": str(e)[:300]}
    res.update({"hint": hint, "round": rnd, "at": t0, "callS": round(time.time() - t0, 2)})
    with open(out, "a") as f: f.write(json.dumps(res) + "\n")
    g = res.get("guest") or {}
    print(f"{res.get('label')}: up {res.get('upMs')} ms, do {res.get('doColo')} guest {res.get('colo')}, fetch {g.get('fetchMs')} ms, bytes {g.get('bytes')}, err {res.get('error') or g.get('error') or res.get('monitorErr')}", flush=True)
    return res
if __name__ == "__main__":
    rnd = sys.argv[1]; hints = sys.argv[2].split(","); variants = sys.argv[3].split(",")
    for h in hints:
        for v in variants:
            run(v, h, rnd)
