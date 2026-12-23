"""compare.py's cases of the boot itself: `pre-init`, and `main` against a
platform and a Hermes gateway of this file's own, through an agent added
and removed, a hold, and a stop."""
import base64, glob, http.server, json, os, re, signal, sqlite3, subprocess, threading, time, urllib.parse

PORT = 18421
ACCEPTS = [0]  # requests with reqwest's `accept: */*`, which hyper's client does not add
GATEWAY = r'''
import json, os, signal, socket, sys
home = os.environ["HERMES_HOME"]
at = os.path.join(home, "gateway.sock")
if os.path.exists(at):
    os.remove(at)
s = socket.socket(socket.AF_UNIX)
s.bind(at)
s.listen(8)
known = set()
def end(*_):
    os.remove(at)
    os._exit(0)
signal.signal(signal.SIGTERM, end)
while True:
    c, _ = s.accept()
    line = b""
    while not line.endswith(b"\n"):
        b = c.recv(4096)
        if not b:
            break
        line += b
    with open("/said/control", "ab") as f:
        f.write(line)
    here = sorted(os.listdir(os.path.join(home, "profiles")))
    c.sendall(json.dumps({"ok": True, "result": {"added": [p for p in here if p not in known], "pending": False, "served_profiles": here}}).encode() + b"\n")
    known.update(here)
    c.close()
'''


def agent(name, fragment, creds=()):
    return {"fragment": fragment, "identity": f"npub1{name.lower()}", "name": name, "owner": "npub1paul", "credentials": list(creds)}


GOOGLE = [
    {"provider": "google", "kind": "connection", "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"], "placeholder": "fcx_google_" + c * 32, "hosts": ["www.googleapis.com"], "accountId": f"data_{c}", "account": f"{c}@example.com", "nickname": n, "default": d, "access": "write", "granted": ["gmail"]}
    for c, n, d in (("a", "Work", True), ("b", "Home é", False))
]
OWN = {"provider": "openrouter", "kind": "own", "env": ["OPENROUTER_API_KEY"], "placeholder": "fck_openrouter_" + "c" * 32, "hosts": ["openrouter.ai"], "modelBase": "https://openrouter.ai/api/v1"}
MODELS = {"images": ["google/image"], "default": "normal", "choices": [
    {"name": "normal", "id": "z-ai/glm-5", "fallback": "moonshot/kimi", "reasoning": "high", "deep": {"id": "z-ai/glm-5-deep", "fallback": "moonshot/kimi", "reasoning": "high"}},
    {"name": "private", "id": "private/glm", "fallback": "private/kimi"},
]}


class Platform:
    def __init__(self, agents, faces, files):
        self.computer = {"computer": "computer--k3x9", "owner": "npub1paul", "image": "hermes:1", "agents": agents, "credentialEnv": ["GOOGLE_OAUTH_ACCESS_TOKEN", "OPENROUTER_API_KEY", "NOTION_TOKEN"], "models": MODELS, "generation": 3}
        self.faces, self.asked, self.commits, self.down = faces, [], 0, 0
        self.files = {f: {p: ("c0", b if isinstance(b, bytes) else b.encode()) for p, b in of.items()} for f, of in files.items()}
        self.lock = threading.Lock()
        self.stall = threading.Event()
        self.stall.set()
        me = self

        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_):
                pass

            def go(self):
                body = self.rfile.read(int(self.headers.get("content-length") or 0))
                heads = sorted(f"{k.lower()}: {v}" for k, v in self.headers.items())
                ACCEPTS[0] += "accept: */*" in heads
                heads = " | ".join(h for h in heads if h != "accept: */*")
                with me.lock:
                    me.asked.append(f"{self.command} {self.path} {heads} {body.decode(errors='replace')}".rstrip())
                if not self.path.startswith("/api/computer"):
                    me.stall.wait(60)
                with me.lock:
                    status, out = me.answer(self.command, self.path, body, self.headers.get("x-fragment-agent"))
                out = out if isinstance(out, bytes) else json.dumps(out).encode()
                self.send_response_only(status)
                self.send_header("content-length", str(len(out)))
                self.end_headers()
                try:
                    self.wfile.write(out)
                except OSError:
                    pass

            do_GET = do_POST = do_PUT = do_DELETE = go

        class S(http.server.ThreadingHTTPServer):
            allow_reuse_address = True
            daemon_threads = True

            def handle_error(self, *_):
                pass

        self.server = S(("127.0.0.1", PORT), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.stall.set()
        self.server.shutdown()
        self.server.server_close()

    def answer(self, method, path, body, who):
        no = (404, {"error": "not_found", "message": "no such thing"})
        u = urllib.parse.urlparse(path)
        q = dict(urllib.parse.parse_qsl(u.query))
        if u.path == "/api/computer":
            if self.down > 0:
                self.down -= 1
                return 503, {"error": "unavailable", "message": "starting"}
            return 200, self.computer
        if u.path == "/api/fragments":
            mine = [{"name": f, "role": "owner", "kind": "agent" if f in self.faces else "skills", "owned": True, "title": ""} for f in self.files]
            return 200, {"fragments": mine + [{"name": f"{who.split('--')[0]}-chat--k3x9", "role": "editor", "kind": "chat", "owned": False, "title": "Chat"}]}
        m = re.fullmatch(r"/api/f/([^/]+)/(\w+)", u.path)
        if not m or (m[1] not in self.files and m[1] not in self.faces):
            return no
        of = self.files.setdefault(m[1], {})
        if m[2] == "status":
            return 200, self.faces.get(m[1], {})
        if m[2] == "files" and method == "GET":
            return 200, {"files": [{"path": p, "size": len(b), "lastCommitSha": c} for p, (c, b) in sorted(of.items())]}
        if m[2] == "files" and method == "POST":
            self.commits += 1
            c = f"c{self.commits}"
            for f in json.loads(body)["files"]:
                if f.get("delete"):
                    of.pop(f["path"], None)
                else:
                    of[f["path"]] = (c, f["text"].encode() if "text" in f else base64.b64decode(f["base64"]))
            return 200, {"commit": c}
        if m[2] == "file":
            return (200, of[q["path"]][1]) if q["path"] in of else no
        return no


def home_of(w, run, env):
    """What a computer's second start finds, and what its image has."""
    w.write("/opt/fragment/lean-plugins.txt", "platforms/discord\ndashboard_auth/x\n")
    w.write("/opt/fragment/readahead.list", "/etc/passwd\n/no/such\n")
    w.write("/opt/fragment/skills/platform/fragment/SKILL.md", "---\nname: fragment\ndescription: The platform.\n---\n\nHello.\n")
    w.write("/opt/fragment/bundled-skills/web/search/SKILL.md", "---\nname: search\ndescription: Search.\n---\n\nLook.\n")
    w.write("/opt/hermes/optional-skills/creative/pixel/SKILL.md", "---\nname: pixel\ndescription: Pixels.\n---\n\nDraw.\n")
    w.write("/gateway.py", GATEWAY)
    # the machine's own Python: the image's, below, only says its version
    w.write("/opt/hermes/.venv/bin/hermes", open(w.path("/opt/hermes/.venv/bin/hermes")).read().replace('exec sleep 600', 'exec /usr/bin/python3 /gateway.py'), 0o755)
    w.write("/opt/hermes/.venv/bin/python", open(w.path("/opt/hermes/.venv/bin/python")).read().replace('exec python3', 'exec /usr/bin/python3'), 0o755)
    w.write("/usr/local/bin/uv", open(w.path("/init")).read() + 'case "$1" in venv) mkdir -p /data/work/python/bin /data/work/python/lib/python3.11/site-packages; printf "home = /usr/local/bin\\nversion_info = 3.11.0\\n" > /data/work/python/pyvenv.cfg; ln -sf /usr/local/bin/python3 /data/work/python/bin/python;; esac\n', 0o755)
    w.write("/usr/local/bin/python3", '#!/bin/sh\necho 3.11\necho /wheels\n', 0o755)
    w.write("/etc/cloudflare/certs/cloudflare-containers-ca.crt", CA)
    w.write("/var/lib/fragment-run/relay.secret", "s" * 64, 0o600)
    w.dir("/data/hermes", 0o755, 10000, 10000)
    w.dir("/data/hermes/profiles/gone-aaaa")
    w.write("/data/hermes/profiles/gone-aaaa/.fragment-agent", "gone--aaaa")
    w.write("/data/hermes/config.yaml", "# a template's\n")
    c = sqlite3.connect(w.path("/data/hermes/state.db"))
    c.executescript("CREATE TABLE session_turn_leases (id TEXT); INSERT INTO session_turn_leases VALUES ('a'); CREATE TABLE compression_locks (id TEXT); INSERT INTO compression_locks VALUES ('b'); CREATE TABLE sessions (id TEXT PRIMARY KEY, system_prompt TEXT); INSERT INTO sessions VALUES ('s1', 'you are');")
    c.close()
    w.dir("/data/hermes/.config/chromium")
    w.link("an-old-host-999999", "/data/hermes/.config/chromium/SingletonLock")


CA = "-----BEGIN CERTIFICATE-----\nMIIBdummy\n-----END CERTIFICATE-----\n"
JUNIPER, WAFFLE, PIP = "juniper--k3x9", "waffle--b2c4", "pip--d5e6"
FACES = {JUNIPER: {"title": "Juniper é", "agentRole": "gardens"}, WAFFLE: {"title": "Waffle"}, PIP: {}}


def files():
    return {
        JUNIPER: {"agent.json": json.dumps({"tier": "normal", "reasoning": "low", "home": "chat"}), "SOUL.md": "You are Juniper, a gardener.\n", "memories/MEMORY.md": "Paul likes tomatoes.", "skills/pesto/SKILL.md": "# Pesto", "site/index.html": "not its own"},
        WAFFLE: {"agent.json": json.dumps({"runtime": "claude"}), "SOUL.md": "Waffles.", "memories/notes.md": "crisp"},
        PIP: {"agent.json": json.dumps({"tier": "nowhere", "model": {"provider": "openrouter", "id": "a/b"}}), "SOUL.md": "Pip."},
        "skills--z8w6": {"fragment.json": "{}", "skills/pdf/SKILL.md": "---\nname: pdf\ndescription: PDFs.\n---\n\nRead.\n", "skills/pdf/run.sh": "echo", "optional/hermes/creative/pixel.on": "", "skills/../up.md": "no", "other.md": "x"},
    }


ENV = {"FRAGMENT_API": f"http://127.0.0.1:{PORT}", "FRAGMENT_MODEL": "http://model.fragment.internal", "HERMES_BOOT_SYNC_MS": "1000", "HERMES_BOOT_MODEL_MS": "1000", "HOME": "/data/hermes", "HERMES_HOME": "/data/hermes"}


def cases(case, run):
    def until(w, p, ok, what, secs=40):
        end = time.time() + secs
        while time.time() < end:
            if ok():
                return True
            if p.poll() is not None:
                break
            time.sleep(0.05)
        w.notes[f"NEVER {what}"] = "it did not come"
        return False

    def events(w, name):
        return sum(f'{name}"' in l or f" {name} " in l for l in open(w.err, errors="replace").read().splitlines())

    @case
    def pre_init(w):
        w.write("/opt/fragment/readahead.list", "/etc/passwd\n")
        return run(w, ["pre-init"], {"HERMES_HOME": "/data/hermes"})

    @case
    def pre_init_gated(w):
        w.write("/var/lib/fragment-run/old", "a last life's")

        def act(w, p):
            time.sleep(0.6)
            w.notes["before its gate"] = "init said" if os.path.exists(w.path("/said/init.x")) else "init waits"
            w.write("/run/computer/restored", "")
        return run(w, ["pre-init"], {"HERMES_HOME": "/data/hermes", "RESTORE_PENDING": "1"}, act)

    @case
    def pre_init_pinned(w):
        w.write("/etc/hosts", "127.0.0.1 localhost\n")
        return run(w, ["pre-init"], {"HERMES_HOME": "/data/hermes", "FRAGMENT_INTERNAL_PIN": "11.0.0.1"})

    @case
    def pre_init_bad_pin(w):
        w.write("/etc/hosts", "127.0.0.1 localhost\n")
        return run(w, ["pre-init"], {"HERMES_HOME": "/data/hermes", "FRAGMENT_INTERNAL_PIN": "eleven"})

    def boots(w, agents, act, env=None, before=None):
        home_of(w, run, ENV)
        api = Platform(agents, dict(FACES), files())
        if before:
            before(api)
        try:
            out = run(w, ["main"], {**ENV, **(env or {})}, lambda w, p: act(w, p, api))
        finally:
            api.close()
        # asked over and over, by the clock: each once
        w.notes["asked of the platform"] = "\n".join(sorted(set(api.asked)))
        w.notes["the platform's files"] = "\n".join(f"{f} {p} {c} {b!r}" for f, of in sorted(api.files.items()) for p, (c, b) in sorted(of.items()))
        return out

    def stop(w, p):
        time.sleep(1.3)
        p.send_signal(signal.SIGTERM)

    @case
    def main_hermes(w):
        def act(w, p, api):
            until(w, p, lambda: events(w, "boot.ready"), "ready")
            until(w, p, lambda: events(w, "skills.installed"), "the skills")
            until(w, p, lambda: events(w, "python.env"), "the environment")
            stop(w, p)
        return boots(w, [agent("Juniper", JUNIPER, [*GOOGLE, OWN])], act)

    @case
    def main_life(w):
        """An agent of another runtime beside it, one added, renamed and
        removed, a hold answered and let go, then a stop."""
        def act(w, p, api):
            until(w, p, lambda: events(w, "boot.ready"), "ready")
            until(w, p, lambda: events(w, "skills.installed") and events(w, "python.env"), "settled")
            with api.lock:
                api.computer = {**api.computer, "agents": [*api.computer["agents"], agent("Pip", PIP, [OWN])]}
                api.faces[JUNIPER] = {"title": "Juniper the Second", "agentRole": "grows"}
                api.files[JUNIPER]["memories/more.md"] = ("c9", b"and basil")
            until(w, p, lambda: events(w, "agents.ready"), "Pip ready")
            until(w, p, lambda: os.path.exists(w.path("/data/hermes/profiles/juniper-k3x9/memories/more.md")) or glob.glob(w.path("/data/hermes/profiles/*/memories/more.md")), "pulled")
            time.sleep(2.5)
            w.notes["agents.json with Pip"] = open(w.path("/var/lib/fragment-run/agents.json")).read()
            w.notes["screens.json with Pip"] = open(w.path("/var/lib/fragment-run/screens.json")).read()
            # held
            w.write("/run/computer/hold", "")
            until(w, p, lambda: os.path.exists(w.path("/run/computer/unheld")), "why not held yet")
            w.notes["unheld"] = open(w.path("/run/computer/unheld")).read()
            w.write("/var/lib/fragment-run/bridge-held", "")
            until(w, p, lambda: os.path.exists(w.path("/run/computer/held")), "held")
            w.notes["held"] = open(w.path("/run/computer/held")).read()
            staged = sorted(os.listdir(w.path("/data/held-copies")))
            w.notes["staged"] = " ".join(staged)
            w.notes["its manifest"] = open(w.path("/data/held-copies/manifest.json")).read()
            c = sqlite3.connect(w.path("/data/held-copies/0.sqlite"))
            w.notes["its copy"] = "\n".join(c.iterdump())
            c.close()
            for f in ("/run/computer/hold", "/run/computer/held", "/var/lib/fragment-run/bridge-held"):
                os.remove(w.path(f))
            until(w, p, lambda: not os.path.exists(w.path("/data/held-copies")), "the staging gone")
            with api.lock:
                api.computer = {**api.computer, "agents": [a for a in api.computer["agents"] if a["fragment"] != PIP]}
            until(w, p, lambda: events(w, "agents.ready") >= 2, "Pip gone")
            stop(w, p)
        return boots(w, [agent("Juniper", JUNIPER, GOOGLE), agent("Waffle", WAFFLE)], act)

    @case
    def main_late_platform(w):
        def act(w, p, api):
            until(w, p, lambda: events(w, "boot.ready"), "ready")
            stop(w, p)
        return boots(w, [], act, before=lambda api: setattr(api, "down", 2))

    @case
    def main_stopped_booting(w):
        """Stopped in the boot's steps, while a platform keeps them waiting."""
        def act(w, p, api):
            until(w, p, lambda: any("/api/f/" in a for a in api.asked), "its agents read")
            stop(w, p)
        return boots(w, [agent("Juniper", JUNIPER)], act, before=lambda api: api.stall.clear())

    @case
    def main_stopped_looping(w):
        """Stopped in a pass of the loop, while a platform keeps it waiting."""
        def act(w, p, api):
            until(w, p, lambda: events(w, "boot.ready"), "ready")
            until(w, p, lambda: events(w, "skills.installed") and events(w, "python.env"), "settled")
            with api.lock:
                asked = len(api.asked)
            api.stall.clear()
            until(w, p, lambda: any("/api/f/" in a for a in api.asked[asked:]), "a pass waiting")
            stop(w, p)
        return boots(w, [agent("Juniper", JUNIPER)], act)

    @case
    def main_gateway_ends(w):
        def act(w, p, api):
            until(w, p, lambda: events(w, "boot.ready") and events(w, "skills.installed"), "ready")
            for d in os.listdir("/proc"):
                try:
                    if d.isdigit() and b"/gateway.py" in open(f"/proc/{d}/cmdline", "rb").read():
                        os.kill(int(d), signal.SIGKILL)
                except OSError:
                    pass
        return boots(w, [agent("Juniper", JUNIPER)], act)
