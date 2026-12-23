"""The Rust and the Blood fragment-box beside each other: cmp.py RUST BLOOD REPO OPENBAO [check|run|prefix|door|passkeys]...

Each program is the bin/fragment-box of the same release at the same path, one after the other, and each case compares its exit
code, stdout and stderr (times, ports and pids taken out), what its stand-ins were asked, and what it left on disk.
  check   `check` on about 700 configs: one good, and it with each key gone, of another kind, or strange; engine configs; lists
  prefix  version, usage, activate and rollback over releases good and bad, and the links and lists left
  run     whole runs: ready, then a stop, a kill of the node or OpenBao; starts that fail, each at its place; files and modes left
  door    requests to the identity door and the platform's port of a running box, byte for byte
  passkeys  the door's own program (RUST-door, BLOOD-door): about 400 configs, invites, a passkeys door's requests, and each
          reading the accounts and invites the other wrote
"""
import copy, hashlib, http.server, json, os, re, shutil, signal, socket, stat, subprocess, sys, threading, time

RUST, BLOOD, REPO, BAO = sys.argv[1:5]
WHICH = sys.argv[5:] or ["check", "prefix", "run", "door", "passkeys"]
T = "/tmp/boxcmp"
W = T + "/w"
ENGINE_JSON = "/etc/sandcastle/engine.json"
ASKED, HEALTH = [], {"value": {"vms": 0, "memory_mib_max": 2048}}
# the pinned OpenBao is in the release only where a case starts it: each `check` hashes every file
REAL_BAO = [False]


def sudo(*a, **k):
    return subprocess.run(["sudo", "-n", *a], check=True, **k)


# ---- stand-ins

def engine():
    path = T + "/engine.sock"
    if os.path.exists(path):
        os.unlink(path)
    s = socket.socket(socket.AF_UNIX)
    s.bind(path)
    s.listen(64)

    def serve():
        while True:
            c, _ = s.accept()
            data = b""
            while b"\r\n\r\n" not in data:
                more = c.recv(65536)
                if not more:
                    break
                data += more
            ASKED.append(data.split(b"\r\n")[0].decode())
            v = HEALTH["value"]
            status, body = (500, "down") if v is None else (200, v if isinstance(v, str) else json.dumps(v))
            try:
                c.sendall(f"HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {len(body)}\r\nconnection: close\r\n\r\n{body}".encode())
            except OSError:
                pass
            c.close()
    threading.Thread(target=serve, daemon=True).start()


class Store(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        ASKED.append("store " + self.path)
        self.send_response(401)
        self.send_header("content-length", "0")
        self.end_headers()

    def log_message(self, *a):
        pass


CELLD = r'''#!/usr/bin/python3 -I
import http.server, json, os, signal, sys, threading, time
def bad(name, why):
    print("Error: %s %s" % (name, why), file=sys.stderr)
    sys.exit(1)
e = os.environ
if e.get("CELLD_KEEP_CONTAINERS", "") not in ("", "0", "1"): bad("CELLD_KEEP_CONTAINERS", "must be 0 or 1")
if not (e.get("CELLD_MEMORY_MB") or "0").isdigit(): bad("CELLD_MEMORY_MB", "has invalid value")
s = e.get("CELLD_EGRESS_SERVICES", "")
if s and ":" not in s: bad("CELLD_EGRESS_SERVICES", "is no host:port")
if "--version" in sys.argv:
    print("celld 0.6.3"); sys.exit(0)
W = "/tmp/boxcmp"
mode = open(W + "/mode").read()
args = sys.argv[1:]
port = args[args.index("--port") + 1]
seen = {"args": ["PORT" if a == port else a for a in args], "cwd": os.getcwd(), "path0": e["PATH"].split(":")[0],
        "env": {k: v for k, v in sorted(e.items()) if k.startswith("CELLD") or k.startswith("FRAGMENT") or k == "NO_COLOR"},
        "sigint": str(signal.getsignal(signal.SIGINT)), "group": os.getpgrp() == os.getpid()}
f = e.get("CELLD_SECRETS_FILE")
if f:
    m = os.stat(f)
    seen["secrets_mode"] = oct(m.st_mode)
    try: seen["secrets"] = sorted(json.load(open(f)))
    except Exception as x: seen["secrets"] = repr(x)
json.dump(seen, open(W + "/seen.json", "w"), indent=1)
def stop(sig, _):
    print("celld stand-in: signal %d" % sig, flush=True); os._exit(0)
signal.signal(signal.SIGINT, stop); signal.signal(signal.SIGTERM, stop)
if mode == "exit": print("celld stand-in: no", flush=True); sys.exit(3)
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def any(self):
        n = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(n)
        said = json.dumps({"line": self.requestline, "headers": sorted("%s: %s" % (k.lower(), v) for k, v in self.headers.items()), "body": body.decode("latin1")}).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(said))); self.end_headers()
        if self.command != "HEAD": self.wfile.write(said)
    do_GET = do_POST = do_PUT = do_HEAD = do_DELETE = any
    def log_message(self, *a): pass
srv = http.server.ThreadingHTTPServer(("127.0.0.1", int(port)), H)
threading.Thread(target=srv.serve_forever, daemon=True).start()
print("celld stand-in: starting", flush=True)
if mode != "hang":
    print("  ready  http://127.0.0.1:%s" % port, flush=True)
if mode == "die":
    time.sleep(1.5); print("celld stand-in: dies", flush=True); os._exit(7)
while True: time.sleep(60)
'''

# ---- the world both run in


def write(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if os.path.lexists(path):
        os.unlink(path)
    with open(path, "wb") as f:
        f.write(text if isinstance(text, bytes) else text.encode())
    os.chmod(path, mode)


def strip_comments(text):
    return re.sub(r'("(?:[^"\\]|\\.)*")|//[^\n]*|/\*.*?\*/', lambda m: m.group(1) or "", text, flags=re.S)


def loose(text):
    return json.loads(re.sub(r",(\s*[}\]])", r"\1", strip_comments(text)))


def release(program, version, schema="s", trusted=True, door=True, image="b"):
    d = f"{W}/opt/releases/{version}"
    write(d + "/bin/fragment-box", open(program, "rb").read(), 0o755)
    write(d + "/bin/celld", CELLD, 0o755)
    write(d + "/bin/esbuild", "#!/bin/sh\n", 0o755)
    write(d + "/bin/openbao", open(BAO, "rb").read() if REAL_BAO[0] else "#!/bin/sh\n", 0o755)
    cell = REPO + "/cell"
    config = loose(open(cell + "/wrangler.jsonc").read())
    config.pop("build", None)
    write(d + "/cell/wrangler.jsonc", json.dumps(config))
    for c in ["wrangler.admin.jsonc", "wrangler.cleaner.jsonc"]:
        write(f"{d}/cell/{c}", open(f"{cell}/{c}", "rb").read())
    for e in ["entry.mjs", "build/admin/index.js", "build/cleaner/index.js", "build/assets/a.txt"]:
        write(f"{d}/cell/{e}", "")
    for row in ["google", "slack-user", "monday-com"]:
        p = f"{REPO}/deploy/providers/{row}.jsonc"
        if os.path.exists(p):
            write(f"{d}/deploy/providers/{row}.jsonc", open(p, "rb").read())
    sums = {}
    for at, _, names in os.walk(d):
        for n in names:
            p = os.path.join(at, n)
            sums[os.path.relpath(p, d)] = hashlib.sha256(open(p, "rb").read()).hexdigest()
    m = {"version": version, "commit": "c" * 40, "arch": "x86_64", "schema": schema, "celld": "celld 0.6.3",
         "computer_image": "ghcr.io/finitecomputer/fragment-hermes@sha256:" + image * 64, "cli": "0.15.26", "files": sums}
    if door:
        m["door_image"] = "ghcr.io/finitecomputer/fragment-door@sha256:" + "d" * 64
    if trusted:
        m["trusted_images"] = ["sha256:" + hashlib.sha256((version + x).encode()).hexdigest() for x in "ab"]
    write(d + "/release.json", json.dumps(m))
    return d


MODEL = {"provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "m", "price": {"input": 0, "output": 0}}


def base_config():
    e = W + "/etc"
    return {
        "state_dir": W + "/state",
        "platform_url": "https://chat.example.net",
        "fragments": "apps.example.net",
        "door": {"public_url": "https://door.example.net",
                 "provider": {"issuer": "https://idp.example.ts.net", "client_id": "c", "client_secret_file": e + "/provider-secret"},
                 "vouched_domains": ["example.com"]},
        "operators": [],
        "engine": T + "/engine.sock",
        "models": {"cheap": MODEL, "medium": dict(MODEL, body={"routing": {"base_url": "/v1"}}), "fallback": MODEL, "vision": MODEL,
                   "transcription": dict(MODEL, model="whisper", price={"request": 0}),
                   "embeddings": dict(MODEL, model="bge-m3", dimensions=1024, version="1", max_input_tokens=8192)},
        "model_keys": {"box-model-key": e + "/model-key"},
        "codestore": {"url": "http://127.0.0.1:18792", "org": "fragment-box", "key_file": e + "/codestore-key.pem"},
        "connections": {"google": {"client_id": "123-abc.apps.googleusercontent.com", "client_secret_file": e + "/google-secret", "accounts_max": 2, "note": "ours"}},
        "ports": {"platform": 18790, "door": 18804, "openbao": 18802},
        "public_inbox": {"url": "https://inbox.example-tailnet.ts.net"},
        "messengers": ["simplex", "slack"],
    }


KEY = subprocess.run(["openssl", "genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256"], capture_output=True, check=True).stdout


def secrets():
    for name, v in [("provider-secret", "s3cret\n"), ("model-key", "s3cret\n"), ("google-secret", "GOCSPX-x\n"), ("codestore-key.pem", KEY)]:
        write(f"{W}/etc/{name}", v, 0o600)
    write(W + "/etc/open-secret", "s3cret\n", 0o644)
    write(W + "/etc/two-lines", "a\nb\n", 0o600)
    write(W + "/etc/empty", "", 0o600)
    write(W + "/etc/long", "x" * 70000, 0o600)
    write(W + "/etc/binary", b"\xff\xfe\x00", 0o600)
    os.symlink(W + "/etc/model-key", W + "/etc/linked")
    os.makedirs(W + "/etc/folder", exist_ok=True)


def world(program):
    subprocess.run(["chmod", "-R", "u+rwx", W], capture_output=True)
    shutil.rmtree(W, ignore_errors=True)
    os.makedirs(W)
    release(program, "r1")
    os.symlink("releases/r1", W + "/opt/current")
    secrets()


def config(c):
    write(W + "/etc/config.json", c if isinstance(c, (str, bytes)) else json.dumps(c))


def engine_json(text):
    write(T + "/engine.json", text if isinstance(text, str) else json.dumps(text))
    sudo("mkdir", "-p", "/etc/sandcastle")
    sudo("cp", T + "/engine.json", ENGINE_JSON)
    sudo("chmod", "0644", ENGINE_JSON)


GOOD_ENGINE = {"memory_mib_max": 2048, "front_door": {"hosts": ["chat.example.net"], "ports": {"443": "127.0.0.1:8443"}}, "trusted_images": W + "/etc/release-images.json"}


def plain(text):
    text = re.sub(r"(ready in |after |ready after )[0-9.]+(ns|µs|ms|s)\b", r"\1T", text)
    text = re.sub(r"(node-|boot-|\()\d{5,}(\.log|\))", r"\1N\2", text)
    return text


def ran(*args, prog=None, env=None):
    ASKED.clear()
    p = subprocess.run([prog or W + "/opt/current/bin/fragment-box", *args], capture_output=True, text=True, timeout=120, env={**os.environ, **(env or {})}, cwd=T)
    return {"code": p.returncode, "out": plain(p.stdout), "err": plain(p.stderr), "asked": list(ASKED)}


# ---- check


def paths_of(v, at=()):
    yield at
    if isinstance(v, dict):
        for k in v:
            yield from paths_of(v[k], at + (k,))
    elif isinstance(v, list):
        for i in range(len(v)):
            yield from paths_of(v[i], at + (i,))


def with_at(c, at, f):
    c = copy.deepcopy(c)
    if not at:
        return f(c, None) if f else c
    o = c
    for k in at[:-1]:
        o = o[k]
    f(o, at[-1])
    return c


def check_cases():
    good = base_config()
    yield "good", good
    bare = {k: v for k, v in good.items() if k not in ("operators", "connections", "ports", "public_inbox", "messengers")}
    yield "bare", bare
    odd = [None, 7, -1, 1.5, True, "x", "", " ", [], {}, ["x"], {"x": 1}]
    for at in paths_of(good):
        if not at or at[:2] in (("models", "medium"), ("models", "fallback")) and len(at) > 2:
            continue
        name = ".".join(map(str, at))
        yield name + " gone", with_at(good, at, lambda o, k: o.pop(k))
        for v in odd:
            yield f"{name} = {json.dumps(v)}", with_at(good, at, lambda o, k: o.__setitem__(k, v))
    for at in [(), ("door",), ("door", "provider"), ("codestore",), ("ports",), ("public_inbox",), ("connections", "google"), ("models",), ("models", "cheap"), ("models", "cheap", "price")]:
        c = copy.deepcopy(good)
        o = c
        for k in at:
            o = o[k]
        o["later"] = 1
        yield ".".join(at) + " + later", c
    e = W + "/etc/"
    files = ["open-secret", "two-lines", "empty", "long", "binary", "linked", "folder", "nowhere", "../etc/model-key"]
    for at in [("door", "provider", "client_secret_file"), ("model_keys", "box-model-key"), ("codestore", "key_file"), ("connections", "google", "client_secret_file")]:
        for f in files:
            yield ".".join(at) + " at " + f, with_at(good, at, lambda o, k: o.__setitem__(k, e + f))
        yield ".".join(at) + " relative", with_at(good, at, lambda o, k: o.__setitem__(k, "etc/model-key"))
    urls = ["http://chat.example.net", "https://chat.example.net/", "https://chat.example.net/x", "https://chat.example.net:8443", "https://chat.example.net:443", "https://CHAT.example.net", "https://user@chat.example.net",
            "https://chat.example.net?x", "https://chat.example.net#x", "ftp://chat.example.net", "chat.example.net", "https://", "https://127.0.0.1", "http://127.0.0.1:1", "https://[::1]", "https://bücher.example", "https://a b", "https://localhost", "http://localhost:9"]
    for at in [("platform_url",), ("door", "public_url"), ("door", "provider", "issuer"), ("codestore", "url"), ("public_inbox", "url"), ("models", "cheap", "base_url")]:
        for u in urls:
            yield ".".join(at) + " = " + u, with_at(good, at, lambda o, k: o.__setitem__(k, u))
    for f in ["example.net", "a..b", ".a.b", "a.b.", "A.b", "a_b.c", "-a.b", "a-.b", "localhost", "a" * 64 + ".b", ".".join(["a" * 50] * 5), "chat.example.net", "net", "xn--bcher-kva.example", "a.b:80", "*.a.b", "127.0.0.1"]:
        yield "fragments = " + f[:40], with_at(good, ("fragments",), lambda o, k: o.__setitem__(k, f))
        yield "vouched = " + f[:40], with_at(good, ("door", "vouched_domains"), lambda o, k: o.__setitem__(k, [f]))
        yield "org = " + f[:40], with_at(good, ("codestore", "org"), lambda o, k: o.__setitem__(k, f))
    npub = "npub10xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqpkge6d"
    for ops in [[npub], [npub, npub], [npub.upper()], ["npub1x"], ["7" * 64], [npub] * 17]:
        yield "operators " + str(ops)[:40], with_at(good, ("operators",), lambda o, k: o.__setitem__(k, ops))
    for ms in [["simplex"], ["slack"], ["telegram"], ["signal"], ["simplex", "simplex"], [], ["slack", "simplex"]]:
        yield "messengers " + str(ms), with_at(good, ("messengers",), lambda o, k: o.__setitem__(k, ms))
        c = with_at(good, ("messengers",), lambda o, k: o.__setitem__(k, ms))
        c.pop("public_inbox")
        yield "messengers without inbox " + str(ms), c
    for im in ["ghcr.io/a/b@sha256:" + "a" * 64, "ghcr.io/a/b:latest", "a@sha256:" + "a" * 64, "celld-image:" + "c" * 64, "ghcr.io/a/b@sha256:" + "A" * 64, "ghcr.io/a/b:x@sha256:" + "a" * 64, " ghcr.io/a/b@sha256:" + "a" * 64]:
        yield "computer_image " + im[:40], dict(good, computer_image=im)
    for p in [{"platform": 0}, {"platform": 65536}, {"door": 18790, "platform": 18790}, {"openbao": 18804, "door": 18804}, {"platform": 1}, {"platform": "80"}]:
        yield "ports " + str(p), dict(good, ports=p)
    for s in ["state", W + "/opt/releases/r1/state", W + "/opt", "/", W + "/etc/config.json", W + "/none/../state", W + "/open"]:
        yield "state " + s, dict(good, state_dir=s)
    for row in ["salesforce", "../google", "google.jsonc", "", "Google", "slack-user", "monday-com"]:
        yield "row " + row, dict(good, connections={row: good["connections"]["google"]})
    yield "two rows", dict(good, connections={"slack-user": good["connections"]["google"], "google": good["connections"]["google"]})
    yield "long client id", with_at(good, ("connections", "google", "client_id"), lambda o, k: o.__setitem__(k, "c" * 513))
    for n in [0, 1, 8, 255, 256]:
        yield f"accounts_max {n}", with_at(good, ("connections", "google", "accounts_max"), lambda o, k: o.__setitem__(k, n))
    wai = {"provider": "workers_ai", "model": "@cf/x/y"}
    for slot in good["models"]:
        yield "workers ai at " + slot, with_at(good, ("models", slot), lambda o, k: o.__setitem__(k, wai))
        yield "a name at " + slot, with_at(good, ("models", slot), lambda o, k: o.__setitem__(k, "@cf/x/y"))
    for i in range(3):
        c = copy.deepcopy(good)
        c["models"]["cheap"]["base_url" if i else "key"] = ["other-key", "https://two.example.net/v1", "http://127.0.0.1:9/v1"][i]
        yield f"model {i}", c
    many = copy.deepcopy(good)
    text = json.dumps(good)
    yield "a comment", "// a box\n" + text + " /* end */"
    yield "a trailing comma", text[:-1] + ",}"
    yield "a second key", text[:-1] + ', "fragments": "b.example.net"}'
    yield "a bom", b"\xef\xbb\xbf" + text.encode()
    yield "no utf-8", text.encode().replace(b"apps", b"ap\xff")
    yield "nothing", ""
    yield "a list", "[]"
    yield "cut", text[:200]
    yield "after", text + "x"
    yield "too big", text + " " * (1 << 20)
    yield "deep", text[:-1] + ', "x": ' + "[" * 200 + "]" * 200 + "}"


def engine_cases():
    front = GOOD_ENGINE["front_door"]
    listed = W + "/etc/release-images.json"
    m = json.load(open(W + "/opt/releases/r1/release.json"))
    ids = m["trusted_images"]
    yield "good", GOOD_ENGINE, json.dumps({"images": ids}), {"vms": 0}
    yield "one of two", GOOD_ENGINE, json.dumps({"images": ids[:1]}), {"placer": {}}
    yield "none", GOOD_ENGINE, None, {"placer": {"engines": []}}
    for i, l in enumerate(["{}", "[]", '{"images":[]}', '{"images":["x"]}', '{"images":7}', "", json.dumps({"images": ids, "all": True}), json.dumps({"images": ids}) + " " * 65536, json.dumps({"images": ["sha256:" + "f" * 64]}),
                           json.dumps({"images": ids + ["sha256:%064x" % n for n in range(255)]}), json.dumps({"images": ids + ["sha256:%064x" % n for n in range(254)]}), json.dumps({"images": [x.upper() for x in ids]})]):
        yield f"list {i}", GOOD_ENGINE, l, {"placer": {"gone_after_s": 600, "engines": [{"id": "a", "where": "local", "reach": "up", "memory_mib": 100 * i, "memory_mib_max": 9000 + 513 * i, "placed": i}]}}
    for i, h in enumerate([{"placer": {"engines": [{}]}}, {"placer": {"engines": [{"id": 7, "reach": "unreachable", "error": "x"}, 7, {"id": "b", "where": "node", "reach": "gone"}, {"id": "c", "reach": "unknown", "error": "y", "placed": 1}]}},
                           {"placer": {"gone_after_s": "x", "engines": [{"id": "b", "reach": "unreachable", "error": "z", "placed": 3}]}}, {"placer": {"engines": {}}}, {"placer": None}, [], 7, "not json", None, {"placer": {"gone_after_s": 9, "engines": [{"id": "b", "reach": "unreachable", "error": None, "placed": -1}]}},
                           {"placer": {"engines": [{"id": "e", "reach": "up", "memory_mib": 9, "memory_mib_max": 3}, {"id": "f", "reach": "up", "memory_mib": 0, "memory_mib_max": 1536}, {"id": "g", "reach": "up", "memory_mib": 0, "memory_mib_max": 2560}]}}]):
        yield f"health {i}", GOOD_ENGINE, json.dumps({"images": ids}), h
    for i, g in enumerate(["", "{", "[]", "7", "{}", '{"memory_mib_max":1}', {"front_door": front}, {"front_door": front, "trusted_images": 7, "memory_mib_max": 1}, {"front_door": front, "trusted_images": "relative.json", "memory_mib_max": 1}, {"front_door": front, "trusted_images": "/etc/sandcastle/release-images.json", "memory_mib_max": 1},
                           dict(GOOD_ENGINE, memory_mib_max="x"), dict(GOOD_ENGINE, memory_mib_max=-1), dict(GOOD_ENGINE, memory_mib_max=1.5), dict(GOOD_ENGINE, memory_mib_max=1 << 63), dict(GOOD_ENGINE, memory_mib_max=1 << 20), dict(GOOD_ENGINE, front_door={"hosts": [], "ports": {"1": "x"}}), dict(GOOD_ENGINE, front_door={"hosts": ["a"], "ports": {}}), dict(GOOD_ENGINE, front_door=[]), '{"memory_mib_max":1,}', '{"a":1e999}', '"\\ud800"']):
        yield f"engine {i}", g, json.dumps({"images": ids}), {"vms": 0}


def do_check():
    engine_json(GOOD_ENGINE)
    HEALTH["value"] = {"vms": 0}
    os.makedirs(W + "/open", exist_ok=True)
    os.chmod(W + "/open", 0o755)
    for name, c in check_cases():
        config(c)
        yield "check " + name, ran("check", "--config", W + "/etc/config.json")
    config(base_config())
    for name, g, l, h in engine_cases():
        engine_json(g)
        HEALTH["value"] = h
        p = W + "/etc/release-images.json"
        if os.path.exists(p):
            os.unlink(p)
        if l is not None:
            write(p, l)
            if name == "good":
                sudo("cp", p, "/etc/sandcastle/release-images.json")
        yield "check engine " + name, ran("check", "--config", W + "/etc/config.json")
    engine_json(GOOD_ENGINE)
    HEALTH["value"] = {"vms": 0}
    os.chmod(W + "/etc/config.json", 0)
    yield "check unreadable config", ran("check", "--config", W + "/etc/config.json")
    config(base_config())
    sudo("chmod", "0600", ENGINE_JSON)
    yield "check unreadable engine config", ran("check", "--config", W + "/etc/config.json")
    engine_json(GOOD_ENGINE)
    # the state's folder there, its owner's alone, and with what a run leaves
    os.makedirs(W + "/state", mode=0o700, exist_ok=True)
    yield "check with a state", ran("check", "--config", W + "/etc/config.json")
    os.rmdir(W + "/state")
    os.symlink(W + "/opt/releases/r1/cell", W + "/state")
    yield "check with a state in the release", ran("check", "--config", W + "/etc/config.json")
    os.unlink(W + "/state")
    # the release's files
    d = W + "/opt/releases/r1"
    for name, do, undo in [("an extra file", lambda: write(d + "/x", "x"), lambda: os.unlink(d + "/x")), ("a link", lambda: os.symlink("x", d + "/l"), lambda: os.unlink(d + "/l")),
                           ("a changed file", lambda: write(d + "/cell/entry.mjs", "x"), lambda: write(d + "/cell/entry.mjs", "")), ("a lost file", lambda: os.unlink(d + "/cell/entry.mjs"), lambda: write(d + "/cell/entry.mjs", "")),
                           ("a fifo", lambda: os.mkfifo(d + "/f"), lambda: os.unlink(d + "/f")), ("an unreadable file", lambda: os.chmod(d + "/cell/entry.mjs", 0), lambda: os.chmod(d + "/cell/entry.mjs", 0o644))]:
        do()
        yield "check with " + name, ran("check", "--config", W + "/etc/config.json")
        undo()
    saved = open(d + "/release.json").read()
    m = json.loads(saved)
    odd = {"version": ["", "a/b", ".x", "é", 7], "commit": ["", "x", None], "arch": ["", "aarch64"], "schema": ["", None], "celld": [""], "computer_image": ["x:latest", None, ""], "door_image": ["x:latest", None], "trusted_images": [["x"], None, [], ["sha256:" + "A" * 64], ["sha256:" + "a" * 64] * 2], "cli": ["", None, 7, "x y"], "files": [None, [], {}, {"x": "y"}], "later": [1]}
    for k, vs in odd.items():
        for v in vs:
            write(d + "/release.json", json.dumps(dict(m, **{k: v})))
            yield f"check release {k} = {str(v)[:30]}", ran("check", "--config", W + "/etc/config.json")
            yield f"version of {k} = {str(v)[:30]}", ran("version")
        if k in m:
            write(d + "/release.json", json.dumps({x: y for x, y in m.items() if x != k}))
            yield f"check release without {k}", ran("check", "--config", W + "/etc/config.json")
    for t in ["", "{", "[]", saved + "x"]:
        write(d + "/release.json", t)
        yield f"check release.json {t[:4]!r}", ran("version")
    write(d + "/release.json", saved)
    # a celld that knows less
    for name, script in [("old", "echo celld"), ("refuses", "echo no >&2; exit 1"), ("not a program", None)]:
        write(d + "/bin/celld", "#!/bin/sh\n" + script if script else "x", 0o755)
        m2 = copy.deepcopy(m)
        m2["files"]["bin/celld"] = hashlib.sha256(open(d + "/bin/celld", "rb").read()).hexdigest()
        write(d + "/release.json", json.dumps(m2))
        yield "check with celld " + name, ran("check", "--config", W + "/etc/config.json")
    write(d + "/bin/celld", CELLD, 0o755)
    write(d + "/release.json", saved)


# ---- prefix


def links(d):
    out = {}
    for n in sorted(os.listdir(d)):
        p = d + "/" + n
        out[n] = os.readlink(p) if os.path.islink(p) else oct(os.lstat(p).st_mode)
    return out


def do_prefix():
    program = W + "/opt/releases/r1/bin/fragment-box"
    listed = W + "/etc/release-images.json"
    release(program, "r2")
    release(program, "r3", schema="t")
    release(program, "r4", trusted=False, door=False)

    def after(name, r):
        r["links"] = links(W + "/opt")
        r["list"] = open(listed).read() + oct(os.stat(listed).st_mode) if os.path.exists(listed) else None
        r["etc"] = sorted(os.listdir(W + "/etc"))
        return name, r
    for a in [[], ["x"], ["version"], ["version", "x"], ["run"], ["run", "--config"], ["run", "-c", "x"], ["check", "--config", "nowhere"], ["check", "--config", W], ["activate", "--trusted-images"], ["activate", "--trusted-images", "rel"], ["activate", "x"], ["rollback", "--trusted-images", "rel"], ["--help"], ["-V"]]:
        yield after("args " + " ".join(a), ran(*a))
    os.unlink(W + "/opt/current")
    t = ["--trusted-images", listed]
    for v, a in [("r1", "rollback"), ("r1", "activate"), ("r1", "activate"), ("r1", "rollback"), ("r2", "activate"), ("r2", "rollback"), ("r2", "rollback"), ("r3", "activate"), ("r3", "rollback"), ("r4", "activate"), ("r4", "rollback"), ("r1", "activate"), ("r4", "activate"), ("r4", "rollback")]:
        yield after(f"{v} {a}", ran(a, *t, prog=f"{W}/opt/releases/{v}/bin/fragment-box"))
    r2 = f"{W}/opt/releases/r2/bin/fragment-box"
    write(W + "/opt/releases/r2/x", "x")
    yield after("activate with an extra file", ran("activate", *t, prog=r2))
    os.unlink(W + "/opt/releases/r2/x")
    yield after("a list in no folder", ran("activate", "--trusted-images", W + "/none/x.json", prog=r2))
    yield after("a list that is a folder", ran("activate", "--trusted-images", W + "/etc/folder", prog=r2))
    os.chmod(W + "/etc", 0o500)
    yield after("a list nobody may write", ran("activate", *t, prog=r2))
    os.chmod(W + "/etc", 0o755)
    os.chmod(W + "/opt", 0o500)
    yield after("links nobody may change", ran("activate", *t, prog=r2))
    os.chmod(W + "/opt", 0o755)
    os.unlink(W + "/opt/previous")
    os.makedirs(W + "/opt/previous/held")
    yield after("previous is a folder", ran("activate", *t, prog=r2))
    shutil.rmtree(W + "/opt/previous")
    os.symlink("releases/none", W + "/opt/previous")
    yield after("previous names nothing", ran("rollback", *t, prog=r2))
    yield after("activate over it", ran("activate", *t, prog=r2))
    os.unlink(W + "/opt/current")
    os.symlink("/etc", W + "/opt/current")
    yield after("current is elsewhere", ran("activate", *t, prog=r2))
    os.unlink(W + "/opt/current")
    os.symlink("releases/r1", W + "/opt/current")
    shutil.copy(r2, W + "/fragment-box")
    for a in ["version", "activate", "rollback"]:
        yield after("outside a release: " + a, ran(a, prog=W + "/fragment-box"))
    yield after("the engine's own list, as nobody", ran("activate", prog=r2))
    ran("activate", *t, prog=r2)
    lock = [n for n in os.listdir(W + "/opt") if "lock" in n]
    if lock:
        import fcntl
        with open(W + "/opt/" + lock[0], "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            yield after("while another switches", ran("rollback", *t, prog=r2))


# ---- run


SEED = {"host-secret": "a" * 64, "operator-key": "1" * 64, "door-secret": "b" * 64, "door-client-secret": "c" * 64}


def tree(d):
    out = {}
    for at, dirs, names in os.walk(d):
        dirs.sort()
        rel = os.path.relpath(at, d)
        for n in sorted(dirs + names):
            p = os.path.join(at, n)
            m = os.lstat(p)
            key = os.path.normpath(os.path.join(rel, n))
            if key.startswith("openbao/data") or key.startswith("openbao/storage"):
                continue
            what = oct(m.st_mode)
            if stat.S_ISLNK(m.st_mode):
                what += " -> " + os.readlink(p)
            elif stat.S_ISREG(m.st_mode) and key.startswith("node/") and m.st_size < 1 << 20:
                what += " " + plain(open(p, "rb").read().decode("utf8", "replace"))
            elif stat.S_ISREG(m.st_mode) and key.startswith("secrets/"):
                what += f" {m.st_size} bytes" + (" " + open(p).read() if n in SEED and open(p).read() == SEED[n] else "")
            out[re.sub(r"\d{5,}", "N", key)] = what
    return out


def children(pid):
    out = subprocess.run(["ps", "-eo", "pid=,ppid=,args="], capture_output=True, text=True).stdout
    return [(int(l.split()[0]), l.split(None, 2)[2]) for l in out.splitlines() if l.split()[1] == str(pid)]


def one_run(mode="ready", act="int", c=None, seed=True, before=None, within=60, asks=None):
    subprocess.run(["chmod", "-R", "u+rwx", W + "/state"], capture_output=True)
    shutil.rmtree(W + "/state", ignore_errors=True)
    if seed:
        for n, v in SEED.items():
            write(f"{W}/state/secrets/{n}", v, 0o600)
        os.chmod(W + "/state", 0o700)
        os.chmod(W + "/state/secrets", 0o700)
    config(c or base_config())
    write(T + "/mode", mode)
    if os.path.exists(T + "/seen.json"):
        os.unlink(T + "/seen.json")
    ASKED.clear()
    undo = before() if before else None
    out, err = open(T + "/out", "wb"), open(T + "/err", "wb")
    p = subprocess.Popen([W + "/opt/current/bin/fragment-box", "run", "--config", W + "/etc/config.json"], stdout=out, stderr=err, cwd=T, start_new_session=True)
    t0, r = time.time(), {}
    want = "node log:" if mode in ("ready", "die") else "starting its node"
    while time.time() - t0 < within and p.poll() is None and want not in open(T + "/out").read():
        time.sleep(0.05)
    if p.poll() is None:
        time.sleep(0.5)
        r["children"] = sorted(a.split()[0].replace("/usr/bin/python3", "celld") + (" -I" if "python" in a else "") for _, a in children(p.pid))
        if asks:
            r["asks"] = asks()
        if act == "int":
            os.killpg(p.pid, signal.SIGINT)
        elif act == "int-alone":
            os.kill(p.pid, signal.SIGINT)
        elif act == "term":
            os.kill(p.pid, signal.SIGTERM)
        elif act in ("node", "bao"):
            for pid, a in children(p.pid):
                if (act == "node") == ("bin/celld" in a):
                    os.kill(pid, signal.SIGKILL)
        elif act == "kill":
            kids = children(p.pid)
            os.kill(p.pid, signal.SIGKILL)
            time.sleep(1)
            r["left"] = [a for pid, a in kids if os.path.exists(f"/proc/{pid}") and open(f"/proc/{pid}/stat").read().split(") ")[1][0] != "Z"]
    try:
        r["code"] = p.wait(30)
    except subprocess.TimeoutExpired:
        r["code"] = "still running"
        os.killpg(p.pid, signal.SIGKILL)
        p.wait()
    time.sleep(0.2)
    left = subprocess.run(["pgrep", "-s", str(p.pid), "-a"], capture_output=True, text=True).stdout
    r["after"] = re.sub(r"^\d+", "N", left, flags=re.M)
    subprocess.run(["pkill", "-9", "-s", str(p.pid)])
    r["out"], r["err"] = plain(open(T + "/out").read()), plain(open(T + "/err").read())
    r["asked"] = sorted(set(ASKED))
    r["seen"] = json.load(open(T + "/seen.json")) if os.path.exists(T + "/seen.json") else None
    r["tree"] = tree(W + "/state") if os.path.exists(W + "/state") else None
    if undo:
        undo()
    return r


def held(port):
    def before():
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("127.0.0.1", port))
        s.listen(1)
        return s.close
    return before


def do_run():
    engine_json(GOOD_ENGINE)
    HEALTH["value"] = {"placer": {"gone_after_s": 600, "engines": [{"id": "a", "where": "local", "reach": "up", "memory_mib": 1024, "memory_mib_max": 4096, "placed": 1}]}}
    yield "run fresh, stopped", one_run(seed=False)
    yield "run, stopped", one_run()
    yield "run, stopped alone", one_run(act="int-alone")
    yield "run, terminated", one_run(act="term")
    yield "run, killed", one_run(act="kill")
    yield "run, its node killed", one_run(act="node")
    yield "run, its OpenBao killed", one_run(act="bao")
    yield "run, its node dies", one_run(mode="die", act=None)
    yield "run, its node never starts", one_run(mode="exit", act=None)
    yield "run, stopped as it starts", one_run(mode="hang")
    yield "run, terminated as it starts", one_run(mode="hang", act="term")
    yield "run, OpenBao killed as it starts", one_run(mode="hang", act="bao")
    for n, p in [("platform", 18790), ("door", 18804), ("openbao", 18802)]:
        yield f"run, {n}'s port taken", one_run(act=None, before=held(p))
    c = base_config()
    for k in ["public_inbox", "messengers", "connections", "ports", "operators"]:
        c.pop(k)
    c["ports"] = base_config()["ports"]
    c["models"]["cheap"] = {"provider": "workers_ai", "model": "@cf/x/y"}
    yield "run bare", one_run(c=c)

    def inbox_taken():
        s = socket.socket(socket.AF_UNIX)
        s.bind(W + "/state/public-inbox.sock")
        s.listen(1)
        return s.close
    yield "run, its inbox taken", one_run(before=inbox_taken)

    def opened():
        os.chmod(W + "/state", 0o755)
        return lambda: None
    yield "run, its state open", one_run(act=None, before=opened)

    def wrong_key():
        write(W + "/state/secrets/operator-key", "x", 0o600)
        return lambda: None
    yield "run, its operator's key broken", one_run(act=None, before=wrong_key)
    engine_json(dict(GOOD_ENGINE, memory_mib_max=1 << 20))
    yield "run, its memory overfilled", one_run()
    engine_json(GOOD_ENGINE)


# ---- door


def ask(port, raw):
    s = socket.create_connection(("127.0.0.1", port), 5)
    s.settimeout(5)
    s.sendall(raw)
    out = b""
    try:
        while True:
            more = s.recv(65536)
            if not more:
                break
            out += more
    except (socket.timeout, ConnectionError) as e:
        out += f"<{type(e).__name__}>".encode()
    s.close()
    out = re.sub(rb"(?i)date: [^\r]*", b"date: D", out)
    return re.sub(rb"[0-9a-f]{32,}|[A-Za-z0-9_-]{40,}", b"R", out).decode("latin1")


def req(method, path, headers=(), body=b"", close=True, host="door.example.net"):
    h = [f"{method} {path} HTTP/1.1"] + ([f"host: {host}"] if host else []) + list(headers) + ([f"content-length: {len(body)}"] if body or method == "POST" else []) + (["connection: close"] if close else [])
    return "\r\n".join(h).encode() + b"\r\n\r\n" + body


def door_requests(under=""):
    J, F = "content-type: application/json", "content-type: application/x-www-form-urlencoded"
    for p in ["/", "/nothing", "/user_management/authorize", "/user_management/authorize?client_id=x", "/user_management/authorize?client_id=client_fragment_box&redirect_uri=https://chat.example.net/auth/callback&response_type=code",
              "/user_management/authorize?client_id=client_fragment_box&redirect_uri=https://evil.example/cb&response_type=code&state=s", "/user_management/authorize?client_id=client_fragment_box&redirect_uri=https%3A%2F%2Fchat.example.net%2Fauth%2Fcallback&response_type=token",
              "/user_management/authorize?client_id=client_fragment_box&redirect_uri=https%3A%2F%2Fchat.example.net%2Fauth%2Fcallback&response_type=code&provider=authkit&state=s&state=t",
              "/callback", "/callback?code=x&state=y", "/callback?error=access_denied", "/callback?error=<script>&state=x", "/user_management/sessions/logout", "/user_management/sessions/logout?session_id=x", "/user_management/sessions/logout?session_id=session_x&return_to=https://evil.example",
              "/health", "/healthz", "/passkeys", "/passkeys/", "/passkeys.js", "/passkeys/recover", "/invite/x", "/invite/", "/favicon.ico", "/robots.txt", "/..%2f", "//", "/%", "/a b", "/?" + "x" * 9000, "/" + "y" * 70000, "/user_management/users", "/user_management/users/user_x", "/organizations", "/.well-known/openid-configuration"]:
        yield "GET " + p[:90], req("GET", under + p)
    for m in ["HEAD", "PUT", "DELETE", "OPTIONS", "PATCH", "TRACE", "get", "FOO"]:
        for p in ["/", "/user_management/authorize", "/user_management/authenticate", "/passkeys.js"]:
            yield f"{m} {p}", req(m, under + p)
    a = under + "/user_management/authenticate"
    good = {"client_id": "client_fragment_box", "client_secret": "c" * 64, "grant_type": "authorization_code", "code": "x"}
    bodies = [b"", b"{", b"[]", b"7", json.dumps(good).encode(), json.dumps(dict(good, client_secret="x")).encode(), json.dumps(dict(good, client_id="x")).encode(), json.dumps(dict(good, grant_type="x")).encode(), json.dumps(dict(good, grant_type="refresh_token")).encode(),
              json.dumps(dict(good, later=1)).encode(), json.dumps({k: v for k, v in good.items() if k != "code"}).encode(), json.dumps(dict(good, code=7)).encode(), json.dumps(dict(good, code="x" * 5000)).encode(), b'{"client_id":"a","client_id":"b"}', json.dumps(good).encode() + b"x", b"x" * 200000, b"\xff\xfe"]
    for i, b in enumerate(bodies):
        yield f"authenticate {i} json", req("POST", a, [J], b)
        yield f"authenticate {i} untyped", req("POST", a, [], b)
    yield "authenticate form", req("POST", a, [F], b"client_id=client_fragment_box&client_secret=" + b"c" * 64 + b"&grant_type=authorization_code&code=x")
    for p in ["signin/begin", "signin/finish", "enroll/begin", "enroll/finish", "recover/begin", "recover/check", "recover/finish", "backup/begin", "backup/finish", "add/begin", "add/prove", "add/finish", "invite/begin", "people/begin", "remove/begin", "owner/finish", "nothing"]:
        for i, b in enumerate([b"", b"{}", b'{"flow":"x"}', b'{"flow":"x","credential":{}}', b'{"later":1}', b"[]", b'{"token":"x","email":"a@example.com","code":"abc","invitee":"b@example.com","person":"p"}']):
            for o in ["https://home.example.com" if under else "https://door.example.net", "https://evil.example", None]:
                yield f"passkeys/{p} {i} from {o}", req("POST", under + "/passkeys/" + p, [J] + ([f"origin: {o}"] if o else []), b)
    raw = [b"", b"\r\n\r\n", b"GET / HTTP/1.1\r\n\r\n", b"GET / HTTP/1.0\r\n\r\n", b"GET / HTTP/2.0\r\n\r\n", b"GET  / HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n", b"GET / HTTP/1.1\r\nhost: a\r\nhost: b\r\nconnection: close\r\n\r\n", b"GET / HTTP/1.1\nhost: a\nconnection: close\n\n",
           b"GET / HTTP/1.1\r\nhost : a\r\n\r\n", b"GET / HTTP/1.1\r\n x: a\r\n\r\n", b"GET http://door.example.net/passkeys.js HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n", b"GET * HTTP/1.1\r\nhost: a\r\nconnection: close\r\n\r\n", b"\x16\x03\x01\x00\x01", b"GET / HTTP/1.1\r\nx: \x00\r\n\r\n",
           b"POST " + a.encode() + b" HTTP/1.1\r\nhost: a\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n2\r\n{}\r\n0\r\n\r\n", b"POST " + a.encode() + b" HTTP/1.1\r\nhost: a\r\ntransfer-encoding: chunked\r\ncontent-length: 2\r\nconnection: close\r\n\r\n2\r\n{}\r\n0\r\n\r\n",
           b"POST " + a.encode() + b" HTTP/1.1\r\nhost: a\r\ncontent-length: 2\r\ncontent-length: 3\r\n\r\n{}", b"POST " + a.encode() + b" HTTP/1.1\r\nhost: a\r\ncontent-length: x\r\n\r\n{}", b"POST " + a.encode() + b" HTTP/1.1\r\nhost: a\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\nzz\r\n",
           b"GET / HTTP/1.1\r\nhost: a\r\n" + b"".join(b"x%d: y\r\n" % i for i in range(150)) + b"connection: close\r\n\r\n", b"GET / HTTP/1.1\r\nhost: a\r\nexpect: 100-continue\r\nconnection: close\r\n\r\n", req("GET", "/", close=False) + req("GET", "/passkeys.js")]
    for i, r in enumerate(raw):
        yield f"raw {i} {r[:40]!r}", r


def do_door():
    engine_json(GOOD_ENGINE)
    HEALTH["value"] = {"vms": 0}
    got = {}

    def asks():
        for n, r in door_requests():
            got["door: " + n] = {"answer": ask(18804, r)}
        for n, r in [("GET", req("GET", "/x?y", ["x-forwarded-for: 1.2.3.4", "cf-connecting-ip: 6.6.6.6"], host="chat.example.net")), ("POST", req("POST", "/api/x", ["content-type: a/b"], b"body", host="apps.example.net"))]:
            got["platform: " + n] = {"answer": ask(18790, r)}
        return len(got)
    r = one_run(asks=asks)
    yield "door's run", {"code": r["code"], "asks": r.get("asks"), "err": r["err"]}
    yield from got.items()


# ---- the door's own program

DOOR = [None]


def served(c, asks=None, want="serving on"):
    """The door on config `c`, its requests asked once it serves, then stopped."""
    write(W + "/etc/door.json", c if isinstance(c, (str, bytes)) else json.dumps(c))
    err = open(T + "/door-err", "wb")
    p = subprocess.Popen([DOOR[0], "--config", W + "/etc/door.json"], stdout=subprocess.PIPE, stderr=err, cwd=T)
    t0 = time.time()
    while p.poll() is None and want not in open(T + "/door-err").read() and time.time() - t0 < 10:
        time.sleep(0.005)
    got = asks() if asks and p.poll() is None else None
    if p.poll() is None:
        time.sleep(0.05)  # both say "serving on" a moment before they take the signal
        p.send_signal(signal.SIGTERM)
    out = p.communicate(timeout=20)[0].decode()
    r = {"code": p.returncode, "out": out, "err": re.sub(r"account [0-9a-f-]{36}", "account A", plain(open(T + "/door-err").read()))}
    if got is not None:
        r["asked"] = got
    return r


def door_config():
    return {"listen": "127.0.0.1:18904", "public_url": "https://home.example.com/door", "secret_file": W + "/etc/door-secret",
            "passkeys": {"rp_id": "home.example.com", "origin": "https://home.example.com", "state_dir": W + "/doorstate", "rp_name": "Home", "inviter": "7" * 64, "embedded_by": "https://finite.example"},
            "clients": [{"client_id": "client_fragment_box", "client_secret_sha256": hashlib.sha256(b"c" * 64).hexdigest(), "redirect_uris": ["https://chat.example.net/auth/callback", "https://chat.example.net/b?x=y"]}]}


def fresh_state():
    shutil.rmtree(W + "/doorstate", ignore_errors=True)
    os.makedirs(W + "/doorstate", mode=0o700)


def do_passkeys():
    write(W + "/etc/door-secret", "d" * 64 + "\n", 0o600)
    write(W + "/etc/short-secret", "d\n", 0o600)
    good = door_config()
    fresh_state()
    r = served(good)
    r["left"] = tree(W + "/doorstate")
    yield "door good", r
    oidc = {k: v for k, v in good.items() if k != "passkeys"} | {"provider": {"issuer": "https://idp.example.ts.net", "client_id": "c", "client_secret_file": W + "/etc/provider-secret", "scopes": "openid email", "email_claim": "email", "auth": "client_secret_basic"}, "vouched_domains": ["example.com"]}
    odd = [None, 7, True, "x", "", [], {}, ["x"]]
    for kind, base in [("passkeys", good), ("oidc", oidc)]:
        for at in paths_of(base):
            if not at:
                continue
            name = kind + " door " + ".".join(map(str, at))
            yield name + " gone", served(with_at(base, at, lambda o, k: o.pop(k)))
            for v in odd:
                yield f"{name} = {json.dumps(v)}", served(with_at(base, at, lambda o, k: o.__setitem__(k, v)))
    yield "door both", served(good | {"provider": oidc["provider"]})
    yield "door neither", served({k: v for k, v in good.items() if k != "passkeys"})
    for f in ["open-secret", "short-secret", "two-lines", "empty", "long", "binary", "folder", "nowhere"]:
        yield "door secret at " + f, served(good | {"secret_file": W + "/etc/" + f})
    for u in ["https://home.example.com", "https://home.example.com/", "https://home.example.com/a/b", "http://home.example.com", "https://other.example.com", "https://home.example.com:444/door", "https://home.example.com/door?x", "https://home.example.com/door/", "http://localhost:1/door", "https://HOME.example.com/door"]:
        yield "door public_url " + u, served(good | {"public_url": u})
        for k in ["origin", "embedded_by"]:
            yield f"door {k} {u}", served(with_at(good, ("passkeys", k), lambda o, x: o.__setitem__(x, u)))
        yield "door redirect " + u, served(with_at(good, ("clients", 0, "redirect_uris", 0), lambda o, x: o.__setitem__(x, u)))
    for i in ["example.com", "com", "home.example.com.", "Home.example.com", "evil.com", "me.example.com", "localhost", "a.home.example.com", "xn--x", " home.example.com"]:
        yield "door rp_id " + i, served(with_at(good, ("passkeys", "rp_id"), lambda o, x: o.__setitem__(x, i)))
    for l in ["127.0.0.1", "0.0.0.0:18904", "[::1]:18904", "localhost:18904", "127.0.0.1:0", "127.0.0.1:70000", ":18904"]:
        r = served(good | {"listen": l})
        r["err"] = re.sub(r"127.0.0.1:\d+", "127.0.0.1:P", r["err"])
        yield "door listen " + l, r
    for n in [2, 16, 17]:
        yield f"door {n} clients", served(good | {"clients": [dict(good["clients"][0], client_id=f"c{i}") for i in range(n)]})
    yield "door two clients of one id", served(good | {"clients": good["clients"] * 2})
    for a in [[], ["x"], ["--config"], ["--config", "nowhere"], ["invite"], ["invite", "--config", W + "/etc/door.json"], ["invite", "--email", "a@example.com"]]:
        yield "door args " + " ".join(a)[:30], ran(*a, prog=DOOR[0])
    write(W + "/etc/door.json", json.dumps(good))
    fresh_state()
    link = lambda r: dict(r, out=re.sub(r"(invite/)[A-Za-z0-9_-]+", r"\1R", r["out"]))
    for a in [["ada@example.com"], ["ada@example.com"], ["Bob@Example.com"], ["bob"], [""], ["a@b"], ["bob@example.com", "--hours", "1"], ["bob@example.com", "--hours", "0"], ["bob@example.com", "--hours", "-1"], ["bob@example.com", "--hours", "x"], ["bob@example.com", "--hours", "99999"], ["x" * 300 + "@example.com"], ["é@example.com"]]:
        r = link(ran("invite", "--config", W + "/etc/door.json", "--email", *a, prog=DOOR[0]))
        r["left"] = {n: oct(os.lstat(W + "/doorstate/" + n).st_mode) for n in sorted(os.listdir(W + "/doorstate"))}
        yield "door invite " + " ".join(a)[:40], r
    fresh_state()
    invited = ran("invite", "--config", W + "/etc/door.json", "--email", "ada@example.com", prog=DOOR[0])["out"]
    got = {}

    def asks():
        at = "/door/invite/" + (re.search(r"invite/([A-Za-z0-9_-]+)", invited) or [None, "none"])[1]
        for n, r in [("the invite's page", req("GET", at)), ("a wrong invite's page", req("GET", at[:-1] + ("A" if at[-1] != "A" else "B")))]:
            got["passkeys door: " + n] = {"answer": ask(18904, r)}
        for n, r in door_requests("/door"):
            got["passkeys door: " + n] = {"answer": ask(18904, r)}
        return len(got)
    yield "passkeys door's run", served(good, asks)
    yield from got.items()
    # what the other wrote: states kept from the Rust's turn and from Blood's
    for who in ["rust", "blood"]:
        d = f"{T}/state-{who}"
        if not os.path.exists(d):
            continue
        shutil.rmtree(W + "/doorstate")
        shutil.copytree(d + "/s", W + "/doorstate")
        at = "/door/invite/" + open(d + "/link").read()
        seen = {}

        def opens():
            seen["page"] = ask(18904, req("GET", at))
            return seen
        yield f"{who}'s state read", served(good, opens)
        r = link(ran("invite", "--config", W + "/etc/door.json", "--email", "eve@example.com", prog=DOOR[0]))
        yield f"{who}'s state added to", r
        v = json.load(open(W + "/doorstate/accounts.json")) if os.path.exists(W + "/doorstate/accounts.json") else None
        yield f"{who}'s state after", {"shape": shape(v)}


def shape(v):
    if isinstance(v, dict):
        return {("R" if len(k) > 30 else k): shape(x) for k, x in sorted(v.items())}
    if isinstance(v, list):
        return [shape(x) for x in v]
    return f"{type(v).__name__} of {len(v)}" if isinstance(v, str) else type(v).__name__


def keep_states(doors):
    """An invite made by each program, kept for both to read."""
    for who, door in doors:
        world_of_door()
        DOOR[0] = door
        out = ran("invite", "--config", W + "/etc/door.json", "--email", "zoe@example.com", prog=door)["out"]
        shutil.rmtree(f"{T}/state-{who}", ignore_errors=True)
        shutil.copytree(W + "/doorstate", f"{T}/state-{who}/s")
        write(f"{T}/state-{who}/link", (re.search(r"invite/([A-Za-z0-9_-]+)", out) or [None, "none"])[1])


def world_of_door():
    shutil.rmtree(W, ignore_errors=True)
    os.makedirs(W)
    secrets()
    write(W + "/etc/door-secret", "d" * 64 + "\n", 0o600)
    write(W + "/etc/door.json", json.dumps(door_config()))
    fresh_state()


# ---- the two beside each other


def texts(x, f):
    """`x` with `f` over each text in it."""
    if isinstance(x, dict):
        return {k: texts(v, f) for k, v in x.items()}
    if isinstance(x, list):
        return [texts(v, f) for v in x]
    return f(x) if isinstance(x, str) else x


def clockless(x):
    """What two runs of one program differ in: the clock, a port the system picks, the order OpenBao starts its parts."""
    def f(t):
        t = re.sub(r"DEPLOYED_AT=\d+", "DEPLOYED_AT=T", t)
        t = re.sub(r"\d{4}-\d\d-\d\dT[\d:.]+Z", "T", t)
        if "stand-in" in t:
            t = re.sub(r"127\.0\.0\.1:\d{5}", "127.0.0.1:P", t)
        if "core: successfully mounted" in t or "openbao.log" in t:
            t = "\n".join(sorted(set(t.splitlines())))
        return t
    return texts(x, f)


def folded(x):
    """`clockless`, the names OpenBao and a fresh box make at random, and serde's words for a refusal down to its kind and
    field: Blood's name no line and column, no list of an enum's or a struct's names and no Rust type."""
    def f(t):
        t = re.sub(r"(auth/token/root/h|kv_)[0-9a-f]+", r"\1R", t)
        t = re.sub(r"(FRAGMENT_OPERATORS=npub1)\w+", r"\1R", t)
        t = re.sub(r" at line \d+ column \d+", "", t)
        t = re.sub(r"(unknown field `[^`]*`), (expected|there are)[^\n)]*", r"\1", t)
        t = re.sub(r"invalid (type|length|value):? [^\n]*?, expected [^\n)]*", "INVALID", t)
        return re.sub(r"(trailing (characters|comma)|EOF while parsing|expected value|not JSON: expected|the JSON ends early: expected)[^\n)]*", "NOT JSON", t)
    return texts(clockless(x), f)


def side(program):
    DOOR[0] = program + "-door"
    shutil.rmtree(T + "/x", ignore_errors=True)  # a config's `"x"`, made from the folder both run in
    out = {}
    for w in WHICH:
        if w in ("run", "door") and not BAO:
            print("no OpenBao: skipped", w)
            continue
        REAL_BAO[0] = w in ("run", "door")
        world(program)
        print(w, "of", program, flush=True)
        for name, r in {"check": do_check, "prefix": do_prefix, "run": do_run, "door": do_door, "passkeys": do_passkeys}[w]():
            if name in out:
                name += " (again)"
            out[name] = r
    return out


def main():
    os.makedirs(T, exist_ok=True)
    engine()
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 18792), Store).serve_forever, daemon=True).start()
    if "passkeys" in WHICH:
        keep_states([("rust", RUST + "-door"), ("blood", BLOOD + "-door")])
    t0 = time.time()
    a = side(RUST)
    print(f"rust: {len(a)} cases in {time.time() - t0:.0f} s", flush=True)
    t0 = time.time()
    b = side(BLOOD)
    print(f"blood: {len(b)} cases in {time.time() - t0:.0f} s", flush=True)
    json.dump({"rust": a, "blood": b}, open(T + "/both.json", "w"), indent=1)
    exact = sum(1 for n in a if a[n] == b.get(n))
    clocks = sum(1 for n in a if clockless(a[n]) == clockless(b.get(n)))
    left = [n for n in list(a) + [n for n in b if n not in a] if folded(a.get(n)) != folded(b.get(n))]
    for n in left:
        x, y = folded(a.get(n)) or {}, folded(b.get(n)) or {}
        print("DIFFERS", n)
        for k in sorted(set(x) | set(y)):
            u, v = x.get(k), y.get(k)
            if u == v:
                continue
            if isinstance(u, dict) and isinstance(v, dict):
                for i in sorted(set(u) | set(v)):
                    if u.get(i) != v.get(i):
                        print(f"   {k}.{i}\n     rust  {str(u.get(i))[:600]!r}\n     blood {str(v.get(i))[:600]!r}")
            else:
                print(f"   {k}\n     rust  {str(u)[:900]!r}\n     blood {str(v)[:900]!r}")
    codes = [n for n in a if a[n].get("code") != b.get(n, {}).get("code")]
    print(f"of {len(set(a) | set(b))} cases: {exact} the same byte for byte; {clocks} but for times, ports picked and OpenBao's own order; {len(left)} differ in more than serde's words")
    print("another exit code:", codes)
    ok = sum(1 for r in a.values() if r.get("code") == 0)
    print(f"of the Rust's, {ok} went well (exit 0)")


main()
