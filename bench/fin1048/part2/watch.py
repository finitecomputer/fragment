# FIN-1048 Part 2 (scratch): ends each sleep's stuck guest on the runtime disk.
# The bridge's end_others ends the root disk's daemon at the final flush, and
# the guest's shutdown then never exits, so the Computer would wait out its
# whole flush allowance. Armed after each look (the e2e sleeps next), this
# polls the diag lever and pulls the kill lever once the root's daemon has
# logged its SIGTERM (the stop began) and /data's daemon is gone (its final
# flush done): what the destroy at the end of the flush wait would do, sooner.
# usage: python3 -I watch.py <run log>
import json, os, re, subprocess, sys, time

LOG = sys.argv[1]
LEVER = os.path.join(os.path.dirname(os.path.abspath(__file__)), "lever.sh")
LOOK = re.compile(r"^      \((first start|wake \d [a-z]+): exec ")
WOKE = re.compile(r"^      \(wake (\d): mode ")


def lever(cid, body):
    r = subprocess.run([LEVER, cid, json.dumps(body)], capture_output=True, text=True, timeout=90)
    try:
        return json.loads(r.stdout)
    except ValueError:
        return {}


def say(*a):
    print(time.strftime("%H:%M:%S"), *a, flush=True)


cid, seen, armed, since, killed = None, 0, False, 0.0, set()
while True:
    lines = open(LOG, errors="replace").read().splitlines()
    if cid is None:
        m = re.search(r"computer:[0-9a-f]{24}", "\n".join(l for l in lines if "fpac-status" in l))
        if m:
            cid = m.group(0)
            say("computer", cid)
    looks = [l for l in lines if LOOK.match(l) or l.startswith("      (paid calls:")]
    if len(looks) > seen:
        seen = len(looks)
        armed, since = True, time.time()
        say("armed after:", looks[-1][:60])
    if armed and any(WOKE.match(l) for l in lines[-3:]):
        armed = False
        say("disarmed: it slept on its own")
    if armed and cid:
        d = lever(cid, {"op": "fin1048"})
        out, gen = d.get("output") or "", d.get("generation")
        if d.get("exitCode") == 0 and "== daemons" in out and '"fpac":"signal"' in out and "mount --dir /data" not in out and gen not in killed:
            k = lever(cid, {"op": "kill"})
            killed.add(gen)
            armed = False
            say(f"generation {gen}: the root's daemon signalled, /data's gone, {time.time() - since:.1f}s after the look; kill: {json.dumps(k)}")
    if any(l.startswith("      (fin1048 in") for l in lines) and not armed:
        say("section done")
        break
    time.sleep(4 if armed else 2)
