#!/usr/bin/env python3
"""Runs lanes of the Blood e2e on Boat, and compares them with the Rust e2e's.

`send` IS NOT TO BE RUN ON ALEX'S MAC, whole or for a few lanes. Alex,
2026-12-23: "Don't build the full e2e program on my Mac. That's a bad idea. My
Mac is already full." Build on Boat with `build`, a few lanes a program. And
"For now, just skip the end-to-end lane. It's too heavy.": no lane runs, on
Boat either, until Alex says so.

It runs ON the sandbox, in ~/blood, by `blood-boat` (one sandbox holds it all:
Docker, Chrome and the Rust checkout), but for `send`, which is for another Mac.
From your checkout's blood/:

    blood-boat 'python3 e2e/tools/lane.py release'
        once (and after HEAD moved): the Rust release, as the xtask's e2e
        with --build-only makes it, in ~/Projects/fragment brought to HEAD:
        the cell, the CLI and the Rust suite. 15 to 20 minutes.
    python3 e2e/tools/lane.py send app blobs keys.keys
        NOT ON ALEX'S MAC: the Blood suite with these lanes alone (a namespace of
        fragment.e2e.lanes, or one function of it), built for Linux from a
        copy of blood/ whose lanes/mod.blood is cut to them, so lanes that
        are still refused stay out, and sent to this checkout's sandbox.
        `send all` builds the real one: 19 GB of memory, which no sandbox
        has. 1 to 2 minutes.
    blood-boat 'python3 e2e/tools/lane.py build app blobs keys.keys'
        the same on the sandbox: a few short lanes fit it (7 GB).
    blood-boat 'python3 e2e/tools/lane.py run blood --only ops,effects'
    blood-boat 'python3 e2e/tools/lane.py run rust --only ops,effects'
        runs the suite last built, on the Rust cell. What it prints is kept in
        ~/lanes/{blood,rust}-<sections>.txt; the state of a run that failed in
        ~/Projects/fragment/target/e2e/<run>/ (node-*.log: the cell's side).
    blood-boat 'python3 e2e/tools/lane.py compare ops,effects'
        the two outputs side by side: each section's lines in order (its
        label, ok, FAIL or skip), then the totals. Exits 1 on a difference.
    blood-boat 'python3 e2e/tools/lane.py both ops,effects'
        run blood, run rust, compare.
    blood-boat 'python3 e2e/tools/lane.py build trial'      (not tried yet: its one build was sent), then
    blood-boat 'python3 e2e/tools/lane.py trial'
        the harness made to fail (tools/trial/): lanes whose check is false,
        that raise, that trap (Rust: panic), whose call hangs, in the Blood
        suite and in a Rust suite built for it, compared; then one that never
        ends, ended by SIGTERM: what each exits with and leaves behind.

One run at a time in a sandbox: the two suites take the same ports and Docker.
"""
import glob, os, re, shutil, signal, subprocess, sys, tempfile, time

HOME = os.path.expanduser("~")
FRAGMENT = os.path.join(HOME, "Projects/fragment")
BLOOD = os.path.join(HOME, "blood")
OUT = os.path.join(HOME, "lanes")
SUITE = os.path.join(FRAGMENT, "target/release/fragment-e2e-blood")
SUITE_THERE = "/home/user/Projects/fragment/target/release/fragment-e2e-blood"
LINE = re.compile(r"^(ok|FAIL|skip) {2,4}(.*)$")


def sh(cmd, cwd=None, **kw):
    print("$", cmd, flush=True)
    t = time.time()
    r = subprocess.run(["bash", "-lc", cmd], cwd=cwd, **kw).returncode
    print(f"  ({time.time() - t:.0f} s, exit {r})", flush=True)
    return r


def release():
    # the checkout as HEAD has it (blood-boat keeps those files in ~/repo);
    # committed there, for xtask reads git's list of files
    keep = " ".join(f"--exclude=/{x}" for x in [".git", "target", "node_modules", "cell/build", "cell/node_modules"])
    r = sh(f"rsync -rlpc --delete {keep} ~/repo/ ./ && git add -A && (git diff --cached --quiet || git -c user.name=boat -c user.email=boat@localhost commit -qm 'HEAD of the port')", FRAGMENT)
    return r or sh("cargo xtask e2e --build-only", FRAGMENT)


def ready():
    """What fragment-boat sets at each start of its sandboxes and blood-boat does not (containers reach the node, a
    Chrome starts in its own sandbox), and the shell's source maps where the Blood suite reads them (apps_ranges)."""
    sh("sudo ufw allow in on docker0 >/dev/null; sudo sysctl -q -w kernel.apparmor_restrict_unprivileged_userns=0 net.ipv6.conf.default.disable_ipv6=1")
    to = os.path.join(FRAGMENT, "out/templates/shell")
    os.makedirs(to, exist_ok=True)
    maps = sorted(glob.glob(os.path.join(FRAGMENT, "target/release/build/fragment-templates-*/out/web/shell/*.map")), key=os.path.getmtime)
    for m in maps: shutil.copy(m, to)


WRONG = [("before", "before"), ("false_check", "false"), ("raises", "raises"), ("traps", "traps"), ("past_the_end", "past-the-end"), ("hangs", "hangs"), ("after", "after"), ("forever", "forever")]


def trial(lanes, blood=None):
    """lanes/mod.blood with these lanes alone: whole `run_one(…)` calls."""
    p = os.path.join(blood or BLOOD, "e2e/lanes/mod.blood")
    t = open(p).read()
    if lanes == ["trial"]:
        a = t.index("\n", t.index("pub fn run(mut s")) + 1
        calls = "".join(f"    run_one(mut s, {{ mut s, move api => try fragment.e2e.lanes.trial.{fn}(mut s, api) }})\n" for fn, _ in WRONG)
        open(p, "w").write(t[:a] + calls + t[t.index("\n}\n", a) + 1:])
        shutil.copy(os.path.join(blood or BLOOD, "e2e/tools/trial/trial.blood.txt"), os.path.join(blood or BLOOD, "e2e/lanes/trial.blood"))
        return
    a = t.index("pub fn run(mut s")
    a = t.index("\n", a) + 1
    b = t.index("\n}\n", a) + 1
    # each to the next one, or to a comment before it
    calls = re.findall(r"(?m)^    run_one\(.*(?:\n(?!    run_one\(|    // ).*)*\n", t[a:b])
    want = lambda call: any(re.search(r"fragment\.e2e\.lanes\." + re.escape(l) + (r"\b\(" if "." in l else r"\."), call) for l in lanes)
    kept = [c for c in calls if want(c)]
    gone = [l for l in lanes if not any(re.search(r"lanes\." + re.escape(l) + r"\b", c) for c in kept)]
    if gone: sys.exit("no lane is named " + ", ".join(gone))
    open(p, "w").write(t[:a] + "".join(kept) + t[b:])
    print(f"{len(kept)} of {len(calls)} lanes in this trial", flush=True)


def build(lanes):
    if lanes != ["all"]: trial(lanes)
    r = sh(f"blood build fragment.e2e.main -o {SUITE} --dev 2>&1 | tail -c 6000; exit ${{PIPESTATUS[0]}}", BLOOD)
    return r or sh(f"ls -la {SUITE}")


def send(lanes):
    """NOT TO BE RUN ON ALEX'S MAC (Alex, 2026-12-23: "My Mac is already full."): use `build` on Boat.

    On another Mac with 20 GB free: built for Linux from a copy, then sent."""
    here = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    boats = os.path.join(HOME, ".local/share/fragment-blood/boats")
    root = os.path.dirname(here)
    name = f"blood-{os.path.basename(os.path.dirname(root))}-{os.path.basename(root)}"
    try: box = open(os.path.join(boats, name)).read().strip()
    except OSError: sys.exit("this checkout has no sandbox yet: run `release` with blood-boat first")
    copy = os.path.join(tempfile.gettempdir(), "lane-" + name)
    os.makedirs(copy, exist_ok=True)
    if sh(f"rsync -a --delete --exclude=/.blood --exclude=/out --exclude=/.trial '{here}/' '{copy}/'"): return 1
    if lanes != ["all"]: trial(lanes, copy)
    out = os.path.join(copy, "out")
    os.makedirs(out, exist_ok=True)
    cc = os.path.join(copy, "e2e/tools/cc_linux.sh")
    r = sh(f"BLOOD_CC='{cc}' blood build fragment.e2e.main --dev --target x86_64-unknown-linux-gnu -o out/suite 2>&1 | tail -c 4000; exit ${{PIPESTATUS[0]}}", copy)
    if r: return r
    return sh(f"boat scp out/suite {box}:/home/user/suite.new && boat exec {box} -- bash -c 'chmod +x ~/suite.new && mv ~/suite.new {SUITE_THERE} && ls -la {SUITE_THERE}' | tail -c 300", copy)


def sections(args):
    for flag in ("--only", "--except", "--shard"):
        if flag in args: return args[args.index(flag) + 1]
    return "all"


def kept(which, name): return os.path.join(OUT, f"{which}-{re.sub(r'[^A-Za-z0-9,_-]', '_', name)[:120]}.txt")


def run(which, args):
    os.makedirs(OUT, exist_ok=True)
    ready()
    suite = SUITE if which == "blood" else os.path.join(FRAGMENT, "target/release/fragment-e2e")
    out = kept(which, sections(args))
    r = sh(f"{suite} {' '.join(args)} 2>&1 | tee {out}; exit ${{PIPESTATUS[0]}}", FRAGMENT)
    print("kept in", out)
    return r


def read(path):
    """A run's sections: [(name, [(ok|FAIL|skip, label, the line)])], and its last totals.

    A FAIL's label is told from its reason (ids and times, which no two runs share) by the list the run ends with."""
    text = open(path, errors="replace").read().split("\n")
    failed = sorted((l[7:] for l in text if l.startswith("  FAIL ")), key=len, reverse=True)
    out, total = [], ""
    for l in text:
        if l.startswith("# "): out.append((l[2:].strip(), []))
        elif (m := LINE.match(l)) and out:
            label = m[2] if m[1] != "FAIL" else next((f for f in failed if m[2].startswith(f)), m[2])
            out[-1][1].append((m[1], label, l))
        elif re.match(r"^\d+ passed, ", l): total = l
    return out, total


def compare(name):
    (rust, rt), (blood, bt) = read(kept("rust", name)), read(kept("blood", name))
    bad = 0
    if [n for n, _ in rust] != [n for n, _ in blood]:
        bad += 1
        print("sections: rust", [n for n, _ in rust], "blood", [n for n, _ in blood])
    theirs = dict(blood)
    for n, rows in rust:
        mine = theirs.get(n)
        if mine is None: continue
        diffs = 0
        for i in range(max(len(rows), len(mine))):
            r = rows[i] if i < len(rows) else None
            b = mine[i] if i < len(mine) else None
            same = r and b and r[0] == b[0] and (r[1] == b[1] or (r[0] == "skip" and r[1].split(": ")[0] == b[1].split(": ")[0]))
            if same: continue
            diffs += 1
            if diffs <= 6:
                print(f"  {n} line {i + 1}\n    rust  {(r[2] if r else '(none)')[:300]}\n    blood {(b[2] if b else '(none)')[:300]}")
        tally = lambda rows: " ".join(f"{sum(1 for x in rows if x[0] == k)} {k}" for k in ("ok", "FAIL", "skip"))
        print(f"{'same' if not diffs else 'DIFFERENT'}  {n}: rust {tally(rows)}; blood {tally(mine)}")
        bad += bool(diffs)
    print("rust: ", rt or "(no totals: it did not end)")
    print("blood:", bt or "(no totals: it did not end)")
    return 1 if bad or not rt or not bt else 0


def rust_trial():
    """The Rust suite with the trial's lanes, beside the real one; the sandbox's checkout is put back."""
    out = os.path.join(FRAGMENT, "target/release/fragment-e2e-trial")
    if os.path.exists(out): return out
    mod, lane, suite = (os.path.join(FRAGMENT, x) for x in ("crates/e2e/src/lanes/mod.rs", "crates/e2e/src/lanes/trial.rs", "target/release/fragment-e2e"))
    was = open(mod).read()
    shutil.copy2(suite, suite + "-kept")
    try:
        shutil.copy(os.path.join(BLOOD, "e2e/tools/trial/trial.rs.txt"), lane)
        now = was.replace("mod admin;", "mod trial;\nmod admin;", 1).replace("const LANES: &[Lane] = &[\n", "const LANES: &[Lane] = &[\n" + "".join(f"    trial::{fn},\n" for fn, _ in WRONG), 1)
        open(mod, "w").write(now)
        if sh("cargo build --release -p fragment-e2e 2>&1 | tail -30; exit ${PIPESTATUS[0]}", FRAGMENT): sys.exit("the Rust trial does not build")
        shutil.copy2(suite, out)
    finally:
        open(mod, "w").write(was)
        if os.path.exists(lane): os.remove(lane)
        shutil.move(suite + "-kept", suite)
    return out


def leftovers():
    """This machine's processes a run leaves, by name, and its containers."""
    ps = subprocess.run("ps -A -o pid=,ppid=,comm= | grep -E 'workerd|node|chrome|fragment|esbuild' ; docker ps -q | sed 's/^/container /'", shell=True, capture_output=True, text=True).stdout
    return [l.strip() for l in ps.splitlines()]


def never_ends(which, suite, sig):
    """The lane that never ends, alone, ended by a signal to the program."""
    out = kept(which, f"trial-forever-{sig}")
    before = set(leftovers())
    with open(out, "w") as f:
        p = subprocess.Popen([suite, "--only", "trial-forever"], cwd=FRAGMENT, stdout=f, stderr=subprocess.STDOUT, start_new_session=True)
    until = time.time() + 240
    while "a check before the lane hangs" not in open(out).read():
        if p.poll() is not None or time.time() > until: return print(open(out).read()[-2000:], f"\n{which}: the lane did not begin")
        time.sleep(0.3)
    time.sleep(2)
    os.kill(p.pid, getattr(signal, sig))
    t = time.time()
    code = p.wait(120)
    took = time.time() - t
    time.sleep(3)
    left = [l for l in leftovers() if l not in before]
    print(f"{which}, {sig} in a lane that never ends: exit {code} after {took:.1f} s; left: {left or 'nothing'}; its last lines:")
    print("    " + "\n    ".join(open(out).read().strip().split("\n")[-6:]), flush=True)


def wrong():
    ready()
    rust = rust_trial()
    names = ",".join("trial-" + n for _, n in WRONG if n != "forever")
    os.makedirs(OUT, exist_ok=True)
    codes = {}
    for which, suite in (("blood", SUITE), ("rust", rust)):
        before = set(leftovers())
        codes[which] = sh(f"{suite} --only {names} > {kept(which, names)} 2>&1", FRAGMENT)
        print(open(kept(which, names)).read()[-6000:])
        time.sleep(3)
        print(f"{which}: left running: {[l for l in leftovers() if l not in before] or 'nothing'}", flush=True)
    bad = compare(names)
    print("exit codes:", codes)
    for sig in ("SIGTERM", "SIGINT", "SIGKILL"):
        for which, suite in (("blood", SUITE), ("rust", rust)): never_ends(which, suite, sig)
    return bad or codes["blood"] != codes["rust"]


def main(a):
    if not a: return print(__doc__)
    if a[0] == "release": return release()
    if a == ["trial"]: return int(wrong() or 0)
    if a[0] == "send" and len(a) > 1: return send(a[1:])
    if a[0] == "build" and len(a) > 1: return build(a[1:])
    if a[0] == "run" and len(a) > 1 and a[1] in ("blood", "rust"): return run(a[1], a[2:])
    if a[0] == "compare" and len(a) == 2: return compare(a[1])
    if a[0] == "both" and len(a) == 2:
        run("blood", ["--only", a[1]])
        run("rust", ["--only", a[1]])
        return compare(a[1])
    sys.exit(__doc__)


if __name__ == "__main__": sys.exit(main(sys.argv[1:]))
