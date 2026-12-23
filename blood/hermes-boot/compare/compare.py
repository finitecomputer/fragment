#!/usr/bin/env python3
"""Runs the Rust hermes-boot and the Blood one on the same machine image and
compares everything each leaves: stdout, stderr's events, the exit code, and
every file written, with its bytes, mode, owner and link target.

    sudo python3 compare.py RUST_BIN BLOOD_BIN [CASE…]

Each run has the whole filesystem to itself: an overlay over / whose upper
layer is what the program wrote. The programs hermes-boot starts (s6's, the
bridge, Hermes) are small scripts that say how they were started. Linux only.
"""
import difflib, hashlib, json, os, re, shutil, signal, stat, subprocess, sys, tempfile, time

import boots

BOOT = "opt/fragment/bin/hermes-boot"


def sh(*args):
    subprocess.run(args, check=True)


class World:
    """One overlay over /."""

    def __init__(self):
        self.top = tempfile.mkdtemp(prefix="hb-", dir="/var/tmp")
        self.notes = {}  # what a case saw while it ran
        sh("mount", "-t", "tmpfs", "tmpfs", self.top)
        for d in ("upper", "work", "root"):
            os.mkdir(f"{self.top}/{d}")
        self.root = f"{self.top}/root"
        self.upper = f"{self.top}/upper"
        sh("mount", "-t", "overlay", "overlay", "-o", f"lowerdir=/,upperdir={self.upper},workdir={self.top}/work", self.root)
        sh("mount", "--bind", "/proc", f"{self.root}/proc")
        sh("mount", "--rbind", "/dev", f"{self.root}/dev")
        sh("mount", "-t", "tmpfs", "tmpfs", f"{self.root}/var/tmp")

    def close(self):
        subprocess.run(["umount", "-R", "-l", self.root], check=False)
        subprocess.run(["umount", "-l", self.top], check=False)
        shutil.rmtree(self.top, ignore_errors=True)

    def path(self, p):
        return f"{self.root}/{p.lstrip('/')}"

    def write(self, p, text, mode=0o644, uid=0, gid=0):
        at = self.path(p)
        os.makedirs(os.path.dirname(at), exist_ok=True)
        with open(at, "wb") as f:
            f.write(text if isinstance(text, bytes) else text.encode())
        os.chmod(at, mode)
        os.chown(at, uid, gid)

    def dir(self, p, mode=0o755, uid=0, gid=0):
        at = self.path(p)
        os.makedirs(at, exist_ok=True)
        os.chmod(at, mode)
        os.chown(at, uid, gid)

    def link(self, target, p):
        at = self.path(p)
        os.makedirs(os.path.dirname(at), exist_ok=True)
        os.symlink(target, at)

    def left(self):
        """What the upper layer holds, a line for each."""
        out = {}
        for base, dirs, files in os.walk(self.upper):
            for name in sorted(dirs + files):
                at = os.path.join(base, name)
                rel = "/" + os.path.relpath(at, self.upper)
                if rel == "/" + BOOT:
                    continue
                s = os.lstat(at)
                line = f"{stat.filemode(s.st_mode)} {s.st_uid}:{s.st_gid}"
                if stat.S_ISLNK(s.st_mode):
                    line += " -> " + os.readlink(at)
                elif stat.S_ISREG(s.st_mode):
                    body = open(at, "rb").read()
                    try:
                        text = body.decode()
                    except UnicodeDecodeError:
                        text = None
                    line += f" {len(body)} bytes\n" + (settled(text) if text is not None and len(body) < 200_000 else hashlib.sha256(body).hexdigest())
                out[re.sub(r"^(/data/hermes-retired/[^/]*)-\d{12,}", r"\1-N", rel)] = line
        return out


def settled(text):
    """Times, pids and what is random by design, as one word each."""
    text = re.sub(r'"(at|ms|waitedMs|sinceHoldMs|pid|idleMs)":\d+', r'"\1":N', text)
    text = re.sub(r"\b(hermes-retired/[^\s\"]*?)-\d{12,}", r"\1-N", text)
    text = re.sub(r"\b[0-9a-f]{64}\b", "HEX64", text)
    return re.sub(r"^\d+$", "NUMBER", text)


SAYS = """#!/bin/bash
# says how it was started (whole, beside others starting), then stands in for it
{ flock 9; printf '%s' "$(basename "$0")"; printf ' [%s]' "$@"; printf '\\n'; env | grep -vE '^(_|SHLVL|PWD|OLDPWD)=' | sort | sed 's/^/    /'; pwd | sed 's/^/    in /'; } 9>> /said/lock >> "/said/$(basename "$0").$SAID_AS"
"""


def machine(w):
    w.write("/etc/passwd", open("/etc/passwd").read() + "hermes:x:10000:10000::/data/hermes:/bin/bash\n")
    w.dir("/said", 0o777)
    w.write("/command/s6-setuidgid", SAYS + 'shift\nexec "$@"\n', 0o755)
    w.write("/opt/fragment/bin/fragment-bridge", SAYS + 'case "$1" in run) exec sleep 600;; esac\n', 0o755)
    w.write("/init", SAYS, 0o755)
    w.write("/opt/hermes/.venv/bin/hermes", SAYS + 'case "$*" in "gateway run") exec sleep 600;; esac\n', 0o755)
    w.write("/opt/hermes/.venv/bin/python", SAYS + 'case "$1" in */preload.py) exit 0;; esac\nexec python3 "$@"\n', 0o755)
    w.dir("/run/computer")
    w.dir("/data", 0o755)


def run(w, args, env, act=None):
    e = {"PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "SAID_AS": "x", **env}
    w.out, w.err = f"{w.top}/out", f"{w.top}/err"
    with open(w.out, "wb") as out, open(w.err, "wb") as err:
        p = subprocess.Popen(["chroot", w.root, "/" + BOOT, *args], env=e, stdout=out, stderr=err, cwd="/", start_new_session=True)
    if act:
        act(w, p)
    late = ""
    try:
        p.wait(timeout=60)
    except subprocess.TimeoutExpired:
        late = "\nTIMED OUT\n"
    if act or late:
        # whatever it left running
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        p.wait()
    else:
        time.sleep(0.3)  # what it started beside itself says so
    return p.returncode, settled(open(w.out, errors="replace").read()), settled(open(w.err, errors="replace").read()) + late


CASES = {}


def case(f):
    CASES[f.__name__.replace("_", "-")] = f
    return f


@case
def nothing_named(w):
    return run(w, [], {})


@case
def readahead(w):
    w.write("/opt/fragment/readahead.list", "/etc/passwd\n/not/there\n/etc\n")
    return run(w, ["readahead"], {})


@case
def readahead_unlisted(w):
    return run(w, ["readahead"], {})


@case
def warm_a_cli(w):
    w.write("/data/hermes/.local/share/claude/versions/2.1.316", b"\x07" * (3 << 20), 0o755)
    w.link("../share/claude/versions/2.1.316", "/data/hermes/.local/bin/claude")
    return run(w, ["warm", "claude"], {})


@case
def warm_nothing(w):
    return run(w, ["warm", "codex"], {})


@case
def warm_no_file(w):
    w.link("/etc", "/data/hermes/.local/bin/claude")
    return run(w, ["warm", "claude"], {})


@case
def warm_no_cli(w):
    return run(w, ["warm", "vim"], {})


@case
def screen_start(w):
    w.write("/var/lib/fragment-run/agents.json", '{"agents":["juniper--k3x9"],"runtimes":{"juniper--k3x9":"hermes"}}')
    return run(w, ["screen-start", "juniper--k3x9"], {"HERMES_HOME": "/data/hermes"})


@case
def screen_start_of_none(w):
    w.write("/var/lib/fragment-run/agents.json", '{"agents":["juniper--k3x9"],"runtimes":{}}')
    return run(w, ["screen-start", "oak--1111"], {})


@case
def screen_start_unread(w):
    return run(w, ["screen-start", "oak--1111"], {})


@case
def check_restore_empty(w):
    return run(w, ["check-restore"], {})


@case
def check_restore_bad_manifest(w):
    w.write("/data/held-copies/manifest.json", "{ not json")
    return run(w, ["check-restore"], {})


@case
def check_restore_copies(w):
    """Copies put back in place of the live files, by the last hold's manifest."""
    w.write("/data/held-copies/0.sqlite", b"SQLite format 3\0 whole", 0o600, 10000, 10000)
    w.write("/data/work/a/state.db", b"SQLite format 3\0 torn", 0o600, 10000, 10000)
    w.write("/data/work/a/state.db-wal", b"torn", 0o600, 10000, 10000)
    w.write("/data/held-copies/manifest.json", MANIFEST)
    return run(w, ["check-restore"], {})


MANIFEST = json.dumps({"copies": [{"file": "0.sqlite", "path": "/data/work/a/state.db", "bytes": 22, "uid": 10000, "gid": 10000, "mode": 384}]})


@case
def move_check(w):
    return run(w, ["move", "nothing"], {})


@case
def build_info(w):
    built(w)
    return run(w, ["build-info"], {})


@case
def build_info_no_chromium(w):
    built(w)
    os.remove(w.path("/usr/bin/chromium"))
    return run(w, ["build-info"], {})


@case
def build_info_other_launcher(w):
    built(w)
    w.write("/usr/bin/chromium", "#!/bin/sh\nexec /usr/lib/chromium/chromium \"$@\"\n", 0o755)
    return run(w, ["build-info"], {})


@case
def build_info_missing_reference(w):
    built(w)
    w.write("/opt/fragment/bundled-skills/x/y/SKILL.md", "---\nname: y\n---\n\nRead `references/not-there.md`.\n")
    return run(w, ["build-info"], {})


@case
def build_info_no_skill(w):
    built(w)
    w.write("/usr/local/bin/fragment", "#!/bin/sh\necho no >&2\nexit 4\n", 0o755)
    return run(w, ["build-info"], {})


# Debian's /usr/bin/chromium, as far as the boot reads it
DEBIAN = """#!/bin/sh
# Source additional settings
for file in /etc/chromium.d/*; do
  test $file = /etc/chromium.d/README || expr $file : .*\\.dpkg > /dev/null || . $file
done
exec /usr/lib/chromium/chromium "$@"
"""


def built(w):
    repo = os.environ.get("REPO", os.path.expanduser("~/rs"))
    w.write("/usr/bin/chromium", DEBIAN, 0o755)
    w.dir("/etc/chromium.d")
    w.write("/opt/hermes/tools/browser_use_cli.py", FRONT)
    for name, kind in (("memory/honcho", "memory"), ("platforms/discord", "platform"), ("browser/x", "backend"), ("disk-cleanup", "standalone")):
        w.write(f"/opt/hermes/plugins/{name}/plugin.yaml", f"name: {name.split('/')[-1]}\nkind: {kind}\nversion: 1\n")
        w.write(f"/opt/hermes/plugins/{name}/__init__.py", "")
    w.write("/usr/local/bin/fragment", "#!/bin/sh\ncat /skill.md\n", 0o755)
    w.write("/skill.md", open(f"{repo}/cli/SKILL.md").read())
    w.dir("/opt/fragment/skills")
    shutil.copytree(f"{repo}/templates/skills/skills", w.path("/opt/fragment/bundled-skills"))


FRONT = """import os
def go(env):
    local_engine = env.pop(_BOT_DESKTOP_BROWSER_SENTINEL, None)
    from tools.browser_use_shot import ACTIVATE_NEVER, harness_command
    cmd = harness_command(cmd, activate=env.pop(_CLOUD_BROWSER_SENTINEL, None) or ACTIVATE_NEVER)
    return cmd
"""


def in_blocks(text):
    """What the scripts said, each start once, in one order."""
    head, _, body = text.partition("\n")
    return head.split(" ")[0] + "\n" + "\n".join(sorted(set(re.split(r"\n(?=\S)", body))))


boots.cases(case, run)


def main():
    rust, blood, *only = sys.argv[1:]
    bad = 0
    for name, f in CASES.items():
        if only and name not in only:
            continue
        seen = []
        for binary in (rust, blood):
            w = World()
            try:
                machine(w)
                w.dir("/opt/fragment/bin")
                shutil.copy(binary, w.path(BOOT))
                os.chmod(w.path(BOOT), 0o755)
                before = w.left()
                code, out, err = f(w)
                after = w.left()
                if name.startswith("main"):
                    # its steps run beside each other, and by the clock
                    err = "\n".join(sorted(set(err.splitlines())))
                    after = {p: in_blocks(t) if p.startswith("/said/") else t for p, t in after.items()}
                seen.append({"exit": str(code), "stdout": out, "stderr": err, **{f"note: {k}": settled(t) for k, t in w.notes.items()}, **{p: t for p, t in after.items() if before.get(p) != t}, **{p: "GONE" for p in before if p not in after}})
            finally:
                w.close()
        a, b = seen
        # what a case waited for and never saw proves nothing, seen by neither
        same = a == b and not any(k.startswith("note: NEVER") for k in a)
        bad += not same
        print(f"{'same ' if same else 'DIFFERS'} {name}: exit {a['exit']}, {len(a) - 3} files" + ("" if same else f" (the Blood's exit {b['exit']})"))
        for k in a:
            if k.startswith("note: NEVER"):
                print(f"  {k}")
        if os.environ.get("SHOW") or not same:
            for k in sorted(set(a) | set(b)):
                if a.get(k) != b.get(k):
                    print("\n".join(difflib.unified_diff(a.get(k, "(none)").split("\n"), b.get(k, "(none)").split("\n"), f"rust {k}", f"blood {k}", lineterm="", n=1))[:3000])
                elif os.environ.get("SHOW") and k in ("stdout", "stderr"):
                    print(f"  {k}: {a[k][:1500]}")
    print(f"{bad} differ; calls that say accept: */*: {boots.ACCEPTS[0]}")
    sys.exit(bad > 0)


main()
