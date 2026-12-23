"""Keeps two folders in step, one with the Rust's `fragment` and one with the
Blood one, through the same made-up story, and says where they part: the
status, stdout, stderr, every file, link and mode in the folder and beside it,
the journal, and main and live as the fake holds them.

    python3 run.py RUST BLOOD FAKE SEED COUNT [WORKERS]

FAKE is fake.rs beside this, built in a scratch cargo project with the path
dependency `fragment-fakes` (crates/fakes) and `serde_json`. A story comes from
its number alone (seed, index), so one is told again with ONE=INDEX; SHOW=1
prints each step. Each side has a HOME with a key made here, and talks to its
own fake and to nothing else.

A pull stops at the first file that fails, and which that is is chance in the
Rust. So names that clash (a file `notes` beside `notes/y.md`, two that a Mac
holds as one, one of 300 bytes) come only with CLASH=1. Then a story that
parts ends there, and what must be the same is what each left of the files
the person changed: `mine`, made here with text no other has.

The Rust walks the repo's files in a HashMap's order, which is chance: lines
are compared sorted, and a story that parts is told again up to AGAIN (8)
times. It counts as "by chance" when the two are the same in one of them.
What serde says of a journal that is no JSON is left out: the port says it in
other words and names no place."""
import hashlib, json, os, random, re, shutil, stat, subprocess, sys, tempfile, threading, time, unicodedata
from concurrent.futures import ThreadPoolExecutor

RUST, BLOOD, FAKE, SEED, COUNT = *map(os.path.abspath, sys.argv[1:4]), int(sys.argv[4]), int(sys.argv[5])
WORKERS = int(sys.argv[6]) if len(sys.argv) > 6 else 4
NAME = "r--k8ew"
SHOW, ONE = os.environ.get("SHOW"), os.environ.get("ONE")
NAMES = ["a.md", "b.md", "A.md", "notes", "notes/x.md", "notes/y.md", "notes/deep/z.txt", "todo", "todo.md", "log.txt", "img.png", "é.md",
         unicodedata.normalize("NFD", "é.md"), "with space.md", "日本/語.md", ".hidden", ".env", ".config/x", "node_modules/p/i.js", "build/out.o",
         "sub/.gitignore", "sub/keep.md", "sub/drop.log", "repo/.git/HEAD", "repo/in.md", "a.conflict-20260101T000000Z-x.md", "x~", ".DS_Store",
         "sub/.DS_Store", "run.sh", "Notes/x.md", "deep/er/and/er/f.md", "a", "a/b", "a/b/c", "quote'\"s.md", "back\\slash.md", "#h.md", "-dash", "100%.md"]
NASTY = [".git/hooks/pre-commit", ".fragment/state.json", ".fragment/x", "../up.md", "x/../y.md", "/abs.md", "p//q.md", "./dot.md", "link/x.md", "link", "n" * 250 + ".md",
         "n" * 300, "tab\tname.md", "nl\nname.md", "notes/", ".", "..", "sub/.git/config", ".GIT/config", ".fragment-partial-1-1", "a.md.fragment-partial-9-9", "nul\0x"]
CLASH = os.environ.get("CLASH")
if not CLASH:  # no two names a folder cannot hold both of, and none too long for it
    NAMES = [n for n in NAMES if n not in ("notes", "a", "a/b", "a/b/c", "Notes/x.md", "A.md", unicodedata.normalize("NFD", "é.md"))]
    NASTY = [n for n in NASTY if len(n) < 200 and n not in ("link", "link/x.md", "notes/", ".", "..", "p//q.md", "./dot.md")]
IGNORES = ["*.log\n", "build/\n", "/notes\n", "*\n!*.md\n", "node_modules\n", "a.md\n", "", "**/x.md\n", "# c\n\n*.txt\n!log.txt\n"]
SHORT, ISO = re.compile(r"\b[0-9a-f]{8}\b"), re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z")
HEX40, SECOND = re.compile(r"\b[0-9a-f]{40}\b"), re.compile(r"(?<=conflict-)\d[\dTZ-]*?(?=-|\.|$)")
PARTIAL, STAMP = re.compile(r"fragment-partial-\d+-\d+"), re.compile(r"\d{4}-\d\d-\d\dT\d{6}Z-[0-9a-f]{4}")


class Fake:
    """One process of the fake, with a server for each side of a story."""
    def __init__(self):
        self.p, self.n, self.lock = subprocess.Popen([FAKE], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True), 0, threading.Lock()

    def ask(self, id, op, **more):
        self.p.stdin.write(json.dumps({"id": id, "op": op, **more}) + "\n")
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        if not line: raise RuntimeError("the fake ended at " + op + " " + str(more)[:300])
        return json.loads(line)


class Side:
    def __init__(self, fake, program, base, page):
        self.fake, self.program, self.base, self.ids, self.stamped = fake, program, base, {}, set()
        fake.n += 1
        self.id = fake.n
        self.url = self.ask("new", page=page)
        self.home, self.dir, self.out = base + "/home", base + "/w/brain", base + "/outside"
        for d in (self.home, self.dir, self.out, base + "/w/other"): os.makedirs(d)
        for d in ("/Library/Application Support", "/.config"):
            os.makedirs(self.home + d + "/fragment")
            with open(self.home + d + "/fragment/config.json", "w") as f: json.dump({"secret_key": "11" * 32}, f)
            os.chmod(self.home + d + "/fragment/config.json", 0o600)
        self.write(self.out, "kept.md", b"outside")

    def ask(self, op, **more): return self.fake.ask(self.id, op, **more)

    def plain(self, s):
        s = s.replace(os.path.realpath(self.base), "<base>").replace(self.base, "<base>").replace(self.url, "<url>").replace(self.url.split(":")[-1], "<port>")
        s = HEX40.sub(lambda m: "<c%d>" % self.ids.setdefault(m[0], len(self.ids)), s)
        s = SHORT.sub(lambda m: next(("<c%d>" % n for sha, n in self.ids.items() if sha.startswith(m[0])), m[0]), ISO.sub("<iso>", s))
        s = STAMP.sub("<stamp>", PARTIAL.sub("fragment-partial-<n>", SECOND.sub("<ts>", s)))
        s = re.sub(r" at line \d+ column \d+", "", s)
        s = re.sub(r'(skipped "<base>/w/brain"|"\\"<base>/w/brain\\"): .*?(?="\]|"\n|\n|$)', r"\1: <serde>", s)
        return re.sub(r"\b1[789]\d{8}(\d{3}|\d{6}|\d{9})?\b", "<time>", s)

    def write(self, root, name, data, mode=None):
        p = os.path.join(root, name)
        try:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "wb") as f: f.write(data)
            if mode is not None: os.chmod(p, mode)
        except (OSError, ValueError): pass

    def tree(self):
        """Everything under the folder, the one beside it and the one outside."""
        got = []
        for d, ds, fs in os.walk(self.base + "/w"):  # an offload's note holds its stamp: its hash is another in each
            for n in fs:
                try: body = open(os.path.join(d, n), "rb").read(4000)
                except OSError: continue
                if STAMP.search(body.decode("utf-8", "replace")): self.stamped.add(hashlib.sha256(body).hexdigest())
        for top in (self.base + "/w", self.out):
            for d, ds, fs in os.walk(top):
                for n in ds + fs:
                    p = os.path.join(d, n)
                    rel, st = self.plain(os.path.relpath(p, self.base)), os.lstat(p)
                    if stat.S_ISLNK(st.st_mode): what = "-> " + self.plain(os.readlink(p))
                    elif stat.S_ISDIR(st.st_mode): what = "dir %o" % (st.st_mode & 0o7777)
                    elif rel.endswith(".fragment/state.json"): what = self.journal(p)
                    else:
                        try: body = open(p, "rb").read()
                        except OSError as e: body = repr(e.errno).encode()
                        what = "file %o %d %s" % (st.st_mode & 0o7777, len(body), self.plain(body.decode("utf-8", "replace"))[:300] if len(body) < 3000 else hashlib.sha256(body).hexdigest())
                    got.append(rel + "  " + what)
        return sorted(got)

    def mine(self):
        """The files whose text only the person has written, by path."""
        got = {}
        for d, ds, fs in os.walk(self.dir):
            for n in fs:
                p = os.path.join(d, n)
                try: body = open(p, "rb").read(40)
                except OSError: continue
                if body.startswith(b"mine ") and not os.path.islink(p): got[self.plain(os.path.relpath(p, self.dir))] = body
        return got

    def journal(self, p):
        text = open(p, "rb").read().decode("utf-8", "replace")
        try: v = json.loads(text)
        except ValueError: return self.plain(text)
        for f in (v.get("files") or {}).values() if isinstance(v, dict) else []:
            if isinstance(f, dict) and f.get("sha256") in self.stamped: f["sha256"] = "of a stamp"
        order = list(v) + list(v.get("files", {})) if isinstance(v, dict) and isinstance(v.get("files", {}), dict) else []
        return self.plain(json.dumps(v, sort_keys=False, ensure_ascii=False)) + self.plain(" order " + repr(order)) + ("" if text.endswith("}") else " end " + repr(text[-3:]))

    def remote(self):
        got = {}
        for b in ("main", "live"):
            d = self.ask("dump", name=NAME, branch=b)
            got[b] = [self.plain(d["tip"] or "none"), sorted([self.plain(p), None if x is None else self.plain(bytes.fromhex(x).decode("utf-8", "replace"))[:300] + " %d" % (len(x) // 2)] for p, x in d["files"])]
        return got

    def run(self, argv, stdin=b"", cwd=None):
        argv = [re.sub(r"^<c(\d+)>$", lambda m: next((sha for sha, n in self.ids.items() if n == int(m[1])), "0" * 40), a.replace("<base>", self.base)) for a in argv]
        env = {"HOME": self.home, "PATH": "/usr/bin:/bin", "FRAGMENT_HOST": self.url, "TZ": "UTC"}
        try: p = subprocess.run([self.program] + argv, cwd=cwd or self.base + "/w", env=env, input=stdin, capture_output=True, timeout=90)
        except subprocess.TimeoutExpired as e: return ["timeout", self.plain((e.stdout or b"").decode("utf-8", "replace")), self.plain((e.stderr or b"").decode("utf-8", "replace"))]
        return [p.returncode, self.plain(p.stdout.decode("utf-8", "replace")), self.plain(p.stderr.decode("utf-8", "replace"))]


def s_named(f):
    """Not a name with a time or a process number in it, other in each folder."""
    return f in NAMES or f in NASTY or not (PARTIAL.search(f) or SECOND.search(f) or STAMP.search(f))


def settled(s):
    """What a program said, with no order: JSON's lists and the lines sorted."""
    def sort(v):
        if isinstance(v, dict): return {k: sort(x) for k, x in v.items()}
        if isinstance(v, list): return sorted((sort(x) for x in v), key=lambda x: json.dumps(x, sort_keys=True))
        return v
    lines = []
    for l in s.split("\n"):
        try: lines.append(json.dumps(sort(json.loads(l)), ensure_ascii=False) if l[:1] in "{[" else l)
        except ValueError: lines.append(l)
    return sorted(lines)


def text(r):
    k = r.random()
    if k < .08: return b""
    if k < .2: return bytes(r.randrange(256) for _ in range(r.choice([1, 5, 40])))
    if k < .23: return (b"%d big\n" % r.randrange(9)) * 200000
    if k < .3: return b"---\nid: %d\n---\n# T\n[[a]] line\r\nmore" % r.randrange(5)
    return b"text %d\n" % r.randrange(6)


def local(r, sides, here):
    """One change to both folders; what it was, in words."""
    if r.random() < .3:
        name, data = r.choice(NAMES + here * 2), b"mine %d\n" % r.randrange(1 << 40)
        for s in sides: s.write(s.dir, name, data)
        return "write %r %r" % (name, data)
    k, name = r.random(), r.choice(NAMES + here * 2)
    paths = lambda n: [os.path.join(s.dir, n) for s in sides]
    if k < .42:
        data, mode = text(r), r.choice([None] * 6 + [0o755, 0o600, 0o444])
        for s in sides: s.write(s.dir, name, data, mode)
        return "write %r %d bytes" % (name, len(data))
    if k < .6 and here:
        name = r.choice(here)
        for p in paths(name):
            if os.path.lexists(p): os.unlink(p)
        return "remove %r" % name
    if k < .66 and here:
        name = r.choice(here).split("/")[0]
        for p in paths(name):
            if os.path.islink(p) or os.path.isfile(p): os.unlink(p)
            elif os.path.isdir(p) and name != ".fragment": shutil.rmtree(p, ignore_errors=True)
        return "remove all of %r" % name
    if k < .74 and here:
        old, new = r.choice(here), r.choice(NAMES)
        for s in sides:
            a, b = os.path.join(s.dir, old), os.path.join(s.dir, new)
            try: os.makedirs(os.path.dirname(b), exist_ok=True); os.rename(a, b)
            except OSError: pass
        return "rename %r %r" % (old, new)
    if k < .8:
        rules = r.choice(IGNORES)
        for s in sides: s.write(s.dir, r2(name), rules.encode())
        return "ignore file %r %r" % (r2(name), rules)
    if k < .88:
        to, name = r.choice(["../../outside", "../../outside/kept.md", "a.md", "nowhere", "notes", "."]), r.choice(["link", "link", "sub/l"] + (["notes", "a.md"] if CLASH else []))
        for p in paths(name):
            try: os.makedirs(os.path.dirname(p), exist_ok=True); os.symlink(to, p)
            except OSError: pass
        return "link %r -> %r" % (name, to)
    if k < .92 and here:
        name, mode = r.choice(here), r.choice([0o755, 0o644, 0o000, 0o600])
        for p in paths(name):
            if os.path.isfile(p) and not os.path.islink(p): os.chmod(p, mode)
        return "mode %r %o" % (name, mode)
    if k < .95:
        bad = r.choice([b"", b"{", b'{"schema_version":2}', b"null", b'{"schema_version":3,"name":"other","files":{}}'])
        for p in paths(".fragment/state.json"):
            if os.path.exists(p): open(p, "wb").write(bad)
        return "journal %r" % bad
    if k < .97:
        for p in paths(".fragment/state.json"):
            if os.path.exists(p): os.unlink(p)
        return "journal gone"
    for p in paths("empty/dir"): os.makedirs(p, exist_ok=True)
    return "empty folder"


def r2(name): return ("sub/" if len(name) % 2 else "") + ".gitignore"


def theirs(r, there):
    """A commit of somebody else's: [path, hex or None]."""
    pool, out = NAMES + there * 2 + (NASTY if r.random() < .12 else []), {}
    for _ in range(r.choice([1, 1, 2, 3, 6])):
        if there and r.random() < .35: out[r.choice(there)] = None
        else: out[r.choice(pool)] = text(r).hex()
    return [[p, b] for p, b in out.items()]


def fault(r, there):
    k = r.random()
    if k < .2: return "sabotage", {"n": r.choice([1, 2, 9])}
    if k < .4: return "land", {"files": theirs(r, there)}
    if k < .55: return "drop", {"name": NAME, "n": 1}
    if k < .63: return "fail_packs", {"on": True}
    if k < .7: return "fail_reads", {"on": True}
    if k < .8 and there: return "fail_read", {"path": r.choice(there)}
    if k < .85: return "fail_all", {"on": True}
    if k < .95: return "view_only", {"name": NAME, "on": True}
    return "sabotage_with", {"n": 1, "files": theirs(r, there)}


def heal(sides):
    for s in sides:
        for op, more in (("sabotage", {"n": 0}), ("fail_packs", {"on": False}), ("fail_reads", {"on": False}), ("fail_read", {}), ("fail_all", {"on": False}), ("view_only", {"name": NAME, "on": False})): s.ask(op, **more)


def command(r, here):
    k, j = r.random(), ["--json"] if r.random() < .25 else []
    d = ["--dir", "<base>/w/brain"]
    if r.random() < .16:  # what reads and moves the same repo
        page = r.choice(NAMES + here)
        return r.choice([["deploy", NAME] + r.choice([[], d]) + r.choice([[], ["--note", "why"]]), ["drafts", NAME], ["rollback", NAME] + r.choice([[], ["--to", "<c%d>" % r.randrange(6)]]), ["read", NAME, page],
                         ["write", NAME, page, "--text", "said %d" % r.randrange(4)], ["write", NAME, page, "--from", "<base>/w/brain/" + r.choice(here or ["none"])]]) + j
    if k < .74:
        a = ["sync", r.choice(["r", NAME])] + d
        if r.random() < .12: return a + ["--live"] + j
        m = r.random()
        if m < .45: a += ["--mode", r.choice(["push", "pull", "pull", "mirror"])]
        if r.random() < .3: a += ["--prune"]
        if r.random() < .3: a += ["--apply-mass-delete"]
        return a + j
    if k < .84: return ["verify", NAME] + d + j
    if k < .87: return ["verify", NAME, "--page", r.choice(here or ["a.md"])] + d + j
    if k < .93: return ["checkouts", "--dir", "<base>/w"] + j
    notes = [h for h in here if ".offload" in h or ".conflict" not in h and h.endswith(".md")]
    if k < .97 or not notes: return ["offload", "<base>/w/brain/" + r.choice(here or ["a.md"]), "--into", "r"] + j
    return ["offload", "--back", "<base>/w/brain/" + r.choice(notes)] + j


def apart(x, y):
    """Two values from a little before where they first differ."""
    if isinstance(x, list) and len(x) == len(y) == 1: x, y = x[0], y[0]
    x, y = str(x), str(y)
    n = next((i for i, (a, b) in enumerate(zip(x, y)) if a != b), min(len(x), len(y)))
    return x[max(0, n - 200):n + 1200], y[max(0, n - 200):n + 1200]


def story(fake, seed, index):
    """None, or how the two parted."""
    r, done = random.Random("%d/%d" % (seed, index)), []
    top = tempfile.mkdtemp(prefix="beside-")
    try:
        page = r.choice([1, 2, 3, 1000])
        sides = [Side(fake, p, os.path.join(top, n), page) for p, n in ((RUST, "one"), (BLOOD, "two"))]
        if r.random() < .3:
            for s in sides: s.ask("keep_blobs")
        if r.random() < .8:
            files = [c for c in theirs(r, []) + theirs(r, []) + theirs(r, []) if c[1] is not None]
            files = list({p: [p, b] for p, b in files}.values())
            for s in sides: s.plain(s.ask("seed", name=NAME, files=files))
            done.append("seed %r" % [f[0] for f in files])
            if r.random() < .4:
                for s in sides: s.ask("set_branch", name=NAME, branch="live", sha=s.ask("dump", name=NAME)["tip"])
                done.append("live is main")
        for step in range(r.choice([3, 5, 8, 12])):
            here = sorted(os.path.relpath(os.path.join(d, f), sides[0].dir) for d, ds, fs in os.walk(sides[0].dir) for f in fs if "/.fragment" not in d and s_named(os.path.relpath(os.path.join(d, f), sides[0].dir)))
            for _ in range(r.choice([0, 1, 1, 2, 4])): done.append(local(r, sides, here))
            now = [s.ask("dump", name=NAME) for s in sides]
            there = sorted(p for p, _ in now[0]["files"] if s_named(p))
            if now[0]["tip"] and r.random() < .5:
                c = theirs(r, there)
                for s in sides: s.plain(s.ask("commit", name=NAME, files=c))
                done.append("they commit %r" % [(p, b if b is None else len(b) // 2) for p, b in c])
            if now[0]["tip"] and r.random() < .22:
                op, more = fault(r, there)
                for s in sides: s.ask(op, **more)
                done.append("fault %s %s" % (op, str(more)[:200]))
            argv = command(r, here)
            done.append("$ fragment " + " ".join(argv))
            before = [s.ask("counts", name=NAME) for s in sides]
            took, got, held_by = [time.time()], [], [s.mine() for s in sides]
            for s in sides: got.append(s.run(argv)); took.append(time.time())
            asked = [{k: v - b[k] for k, v in s.ask("counts", name=NAME).items()} for s, b in zip(sides, before)]
            heal(sides)
            if SHOW: print("\n".join(done[-6:]), "\n  => %.1f s, %.1f s" % (took[1] - took[0], took[2] - took[1]), got[0], flush=True)
            STATS[(argv[0], got[0][0])] = STATS.get((argv[0], got[0][0]), 0) + 1
            lost = [sorted(p for p, b in had.items() if now_.get(p) != b) for now_, had in zip([s.mine() for s in sides], held_by)]
            if argv[0] != "offload" and any(lost): STATS["mine gone after " + " ".join(a for a in argv if a in ("sync", "pull", "push", "mirror", "--live", "--prune"))] = STATS.get("mine gone after " + " ".join(a for a in argv if a in ("sync", "pull", "push", "mirror", "--live", "--prune")), 0) + 1
            for what, x, y in (("what is lost of theirs", *lost), ("status", got[0][0], got[1][0]), ("stdout", settled(got[0][1]), settled(got[1][1])), ("stderr", settled(got[0][2]), settled(got[1][2])),
                               ("the folder", sides[0].tree(), sides[1].tree()), ("the repo", sides[0].remote(), sides[1].remote()), ("asked", asked[0], asked[1])):
                if x == y or what == "asked" and not os.environ.get("ASKED"): continue
                if CLASH and what != "what is lost of theirs": return None
                if isinstance(x, list): x, y = [l for l in x if l not in y], [l for l in y if l not in x]
                return "%s parted at step %d of story %d\n   " % (what, step, index) + "\n   ".join(done[-14:]) + "\n  RUST  %s\n  BLOOD %s" % apart(x, y)
        return None
    finally:
        for s in range(fake.n - 1, fake.n + 1): fake.ask(s, "close")
        for d, ds, fs in os.walk(top):
            for n in ds: os.path.islink(os.path.join(d, n)) or os.chmod(os.path.join(d, n), 0o755)
        shutil.rmtree(top, ignore_errors=True)


STATS, held = {}, threading.local()


def one(i):
    first = None
    for n in range(1 + int(os.environ.get("AGAIN", "8"))):
        if not hasattr(held, "fake"): held.fake = Fake()
        try: why = story(held.fake, SEED, i)
        except Exception as e: held.fake, why = Fake(), "the harness, at story %d: %r" % (i, e)
        first = first or why
        if why is None: return i, None, first
    return i, first, None


same = parted = chance = 0
with ThreadPoolExecutor(WORKERS) as pool:
    for i, why, by in pool.map(one, [int(ONE)] if ONE else range(COUNT)):
        if why is None:
            same, chance = same + 1, chance + (by is not None)
            if by and os.environ.get("CHANCE"): print("BY CHANCE: " + by + "\n", flush=True)
            continue
        parted += 1
        if parted <= int(os.environ.get("MOST", "6")): print(why + "\n", flush=True)
print("%d stories the same (%d of them by chance of the order), %d parted; commands by status: %s" % (same, chance, parted, dict(sorted(STATS.items(), key=str))), flush=True)
os._exit(1 if parted else 0)
