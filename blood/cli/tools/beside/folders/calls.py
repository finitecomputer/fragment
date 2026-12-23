"""Runs `fragment connection` and `fragment mcp` of the Rust and of Blood on
the same made-up arguments, variables, messages and answers, and says where
they differ: the status, stdout, stderr, the requests (headers and body) and
the files left (serde's own words, SERDE, apart). One host of this script's own stands for the platform and for
the provider; nothing else is asked.

    python3 calls.py RUST BLOOD SEED COUNT [WORKERS]      ONE=INDEX, MOST=6"""
import json, os, random, re, shutil, subprocess, sys, tempfile, threading
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

RUST, BLOOD, SEED, COUNT = *map(os.path.abspath, sys.argv[1:3]), int(sys.argv[3]), int(sys.argv[4])
WORKERS = int(sys.argv[5]) if len(sys.argv) > 5 else 4
FULL = "todo--k3x9"
WORDS = ["a", "é", "", "x y", "q=1&b", "日本", "\"q\"", "100%", "\n", "boom", "a+b", "ß", "İ", "\u00a0"]
MADE = [re.compile(r"mcp-[0-9a-f]{16}"), re.compile(r"(?<=\.fragment-)[0-9a-f]{16}"), re.compile(r"fragment-connection-call-[0-9a-f]{8}")]
SERDE = re.compile(r"""((?:answer is no [a-z' ]+|answer is not (?:a (?:\w+::)*\w+|what was asked for)|\(is it newer than this tool\?\)|arguments are its question \(.*?\)|arguments are \{items\}.*?calls\?\}|not JSON|invalid FRAGMENT_CONNECTIONS_FILE)):? .*?(?=(?<!\\)\\?"(?!,|[^"\\]*\\?", expected)| \(is this CLI)""")
KEEP = {"accept", "authorization", "content-type", "user-agent", "content-length", "x-a", "x-b", "accept-encoding", "transfer-encoding"}


def value(r, deep=0):
    k = r.random()
    if deep > 2 or k < .4: return r.choice(WORDS + [0, 1, -1, 1.5, 1e21, 1e-7, 2 ** 53, -0.0, True, False, None])
    if k < .7: return {r.choice(["z", "a", "id", "text", "message", "error", "é"]): value(r, deep + 1) for _ in range(r.randrange(4))}
    return [value(r, deep + 1) for _ in range(r.randrange(4))]


def status(r):
    ops = {}
    for n in r.sample(["list", "find", "count", "secret", "shout", "add", "remove", "digest", "b"], r.randrange(1, 9)):
        ops[n] = {"kind": r.choice(["query", "query", "mutation", "job"]), "role": r.choice(["public", "viewer", "editor", "owner"])}
        if r.random() < .75: ops[n]["description"] = r.choice(["Every todo.", "é \"x\"", "two\nlines", ""])
        if r.random() < .5: ops[n]["input"] = r.choice([{"required": ["q"], "properties": {"q": {"type": "string"}}}, {"type": "object", "properties": {}}, {"type": "string"}, {}, {"type": ["object", "null"]}])
    return {"name": FULL, "npub": "n", "owner": "id:p", "role": r.choice(["public", "viewer", "editor", "owner"]), "visibility": "members", "repo": "r",
            "pins": {"main": "a", "live": "a"}, "counts": {"files": 1, "events": 0, "members": 2}, "code": {"sha": "a", "id": "app:x", "error": None, "operations": ops},
            "viewToken": None, "inboxToken": None, "urls": {"canonical": "https://todo--k3x9.x/", "platform": "https://x"}}


def platform(r, method, path):
    if r.random() < .06: return r.choice([(500, {}, b"oops"), (403, {}, b'{"error":"forbidden","message":"viewers and up"}'), None, (200, {}, b"not json"), (200, {}, b"{}"), (404, {}, b'{"error":"not_found","message":"no such"}')])
    j = lambda s, v: (s, {"content-type": "application/json"}, json.dumps(v, ensure_ascii=r.random() < .5).encode())
    if path == "/api/fragments": return j(200, {"fragments": [{"name": FULL, "role": "owner", "visibility": "members"}, {"name": "notes--a2b3", "role": "viewer"}]})
    if path.endswith("/status"): return j(200, status(r))
    if "/ops/" in path: return r.choice([j(200, {"result": value(r), "replayed": False})] * 5 + [j(422, {"error": "app_failed", "message": "the app threw: boom"}), j(400, {"error": "invalid_request", "message": "input /text: is required"}), None])
    if path == "/api/search":
        hit = lambda i: {"fragment": FULL, "rank": i, "source": "a.md", "section": "s", "revision": "r1", "title": r.choice(WORDS), "snippet": r.choice(WORDS), "score": r.choice([1.5, 0.0, 3, 1e-9]), "signals": ["lexical"], **r.choice([{}, {"heading": "H", "context": ["a", "b"], "at": "2026-01-01T00:00:00Z"}, {"location": value(r)}])}
        return j(200, {"semantic": r.choice(["on", "off"]), "fragments": [{"name": FULL, "state": r.choice(["searched", "no_index", "denied"])}, {"name": "x", "state": "failed", "message": "gone"}], "results": [hit(i) for i in range(r.randrange(3))]})
    if path == "/api/ledger/quote": return j(200, r.choice([{"items": [], "totalUsd": 0.5}, value(r)]))
    return j(404, {"error": "not_found", "message": "no route"})


def provider(r, method, path):
    k, h = r.random(), {}
    if r.random() < .7: h["content-type"] = r.choice(["application/json", "text/plain; charset=utf-8", "image/png"])
    body = r.choice([json.dumps(value(r)).encode(), b"", b"plain words", b"\xff\xfe\x00", b"x" * r.choice([99, 70000, 300000]), b'{"data":{"a":1}}', b'{"errors":[{"message":"no field"}],"data":null}', b'{"errors":[]}'])
    if k < .5: return 200, h, body
    if k < .58:
        h["location"] = r.choice(["/next", "http://127.0.0.1:%d/other" % 1, "?p=1", "https://127.0.0.1:1/x", ""])
        return r.choice([301, 302, 303, 307, 308]), h, b""
    if k < .64: return 200, {**h, "cut": "1"}, body
    if k < .67: return None
    if r.random() < .4: h["www-authenticate"] = r.choice(['Bearer error="insufficient_scope", error_description="needs more"', 'Bearer error="invalid_token"', "Basic x"])
    if r.random() < .3: h["retry-after"] = "30"
    body = r.choice([b'{"error":"not_connected","message":"connect it"}', b'{"error":"forbidden"}', b'{"error":"invalid_grant","error_description":"old"}', b'{"error":{"code":5}}', b"<html>no</html>", b"", b"  \n", b"\xff", ("é" * 9000).encode(), json.dumps(value(r)).encode()])
    return r.choice([400, 401, 403, 404, 429, 500, 503, 204, 304]), h, body


class Quiet(ThreadingHTTPServer):
    def handle_error(self, *a): pass  # a program that has read enough hangs up


class Host(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def serve(self):
        s, size = self.server, int(self.headers.get("content-length") or 0)
        body, path = self.rfile.read(size), self.path.split("?")[0]
        n = s.nth[(self.command, path)] = s.nth.get((self.command, path), 0) + 1
        r = random.Random("%s %s %s %d" % (s.case, self.command, path, n))
        auth = self.headers.get("authorization", "")
        seen = {k.lower(): v for k, v in self.headers.items() if k.lower() in KEEP}
        if auth.startswith("Nostr"): seen["authorization"] = "Nostr"
        s.asked.append([self.command, self.path, sorted(seen.items()), body.decode("utf-8", "backslashreplace")])
        got = (platform if path.startswith("/api/") else provider)(r, self.command, path)
        if got is None:
            self.close_connection = True
            return
        code, head, out = got
        cut = head.pop("cut", None)
        self.send_response_only(code)
        for k, v in head.items(): self.send_header(k, v)
        if code not in (204, 304): self.send_header("content-length", str(len(out) + (7 if cut else 0)))
        self.end_headers()
        if self.command != "HEAD" and code not in (204, 304): self.wfile.write(out)
        if cut: self.close_connection = True
    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = do_HEAD = serve


def held(r):
    """Variables of an agent's computer: placeholders, catalogs and noise."""
    env, tag = {}, "0123456789abcdef"
    for _ in range(r.randrange(4)):
        env[r.choice(["LINEAR", "GOOGLE_TOKEN", "A_KEY", "Z", "TOK"])] = r.choice(["fcx_linear_" + tag, "fsx_linear_" + tag, "fcx_google_" + tag, " fcx_linear_ab ", "fcx_linear_", "fcx_linear_xyz", "real-token", "", "fcx_linear_AB12"])
    return env


def catalog(r):
    account = lambda i: {k: v for k, v in {"id": r.choice(["acc_1", "acc_2", "me@x.co", "É"]), "account": r.choice(["me@x.co", "ME@X.CO ", "İ@x.co", "ß@x.co", None]), "nickname": r.choice(["work", "Work", "acc_1", "é", None]),
        "default": i == 0, "access": r.choice(["read", None]), "granted": r.choice([[], ["a", "b"], None]), "placeholder": r.choice(["fcx_linear_ab%d" % i, "fcx_linear_ab%d" % i, "bad", " fcx_linear_cd "])}.items() if v is not None or r.random() < .3}
    return r.choice([json.dumps({"providers": {"linear": [account(i) for i in range(r.randrange(4))], "google": []}}), "{", "[]", "", json.dumps({"providers": {"linear": {}}}), json.dumps({"providers": {"linear": [5, account(0)]}})] + [json.dumps({"providers": {"linear": [account(i) for i in range(3)]}})] * 4)


def connection(r, base, work):
    env = held(r)
    if r.random() < .5:
        env["FRAGMENT_CONNECTIONS_FILE"] = work + "/" + r.choice(["cat.json"] * 6 + ["none.json", "."])
        open(work + "/cat.json", "w").write(catalog(r))
    if r.random() < .2:
        env["FRAGMENT_READY_FILE"] = work + "/ready.json"
        if r.random() < .8: open(work + "/ready.json", "w").write(r.choice(['{"runtimes":{"todo--k3x9":"g1"}}', '{"runtimes":{}}', "{", '{"runtimes":{"todo--k3x9":""}}']))
        if r.random() < .8: env["FRAGMENT_AS_AGENT"] = FULL
    if r.random() < .15: env["FRAGMENT_CONNECTION_ACCOUNT"] = r.choice(["work", "me@x.co", "", "nobody"])
    p = r.choice(["linear"] * 6 + ["google", "é", ""])
    if r.random() < .2: return ["connection", "accounts", p], env, b""
    a = ["connection", "call", p, r.choice(["GET", "GET", "POST", "POST", "put", "PATCH", "DELETE", "HEAD", "OPTIONS", "G T", ""])]
    a.append(r.choice([base + "/v1/a", base + "/v1/a?x=1", base + "/v1/é x", base + "/b#f", base, base + "/a/../c"] * 3 + ["http://u:p@127.0.0.1/x", "no url", "ftp://x/y", "http://", "https://127.0.0.1:1/x", "http://127.0.0.1:1/x", ""]))
    for _ in range(r.choice([0, 0, 1, 2])): a += ["--param", r.choice(["a=1", "q=x y&z", "é=ü", "a=", "=1", "noeq", "k=a=b", "s=~*'()+", "e=\U0001f600"])]
    if r.random() < .4: a += ["--body", r.choice(['{"a":1}', "{", "-", "@in.json", "@none", "words", ""])]
    if r.random() < .15: a += ["--content-type", r.choice(["text/plain", "application/json; charset=utf-8", "a\nb", ""])]
    if r.random() < .25: a += ["--query", r.choice(["query { me }", "mutation { \"x\" }"])]
    if r.random() < .15: a += ["--variables", r.choice(['{"z":1,"a":[2.50]}', "[]", "{"])]
    if r.random() < .25: a += ["--header", r.choice(["X-A: 1", "x-b:  two ", "Accept: */*", "authorization: me", "nocolon", ": v", "X A: 1", "X-A: \u00e9"])]
    if r.random() < .25: a += ["--out", r.choice(["got.bin", "sub/got.bin", "in.json", "/", "..", "."])]
    if r.random() < .15: a += ["--env", r.choice(["LINEAR", "Z", "NONE", "TOK"])]
    if r.random() < .25: a += ["--account", r.choice(["work", "WORK", "me@x.co", "acc_1", " acc_2 ", "", "nobody", "É", "i̇@x.co", "SS@x.co"])]
    if r.random() < .08: a += ["--timeout", r.choice(["0", "5", "99999", "x"])]
    return a, env, r.choice([b"", b'{"in":1}', b"\xff"])


def message(r, i):
    if r.random() < .12: return r.choice([b"", b"   ", b"{", b"[]", b"5", b'{"jsonrpc":"1.0","id":1,"method":"ping"}', b'{"id":2,"method":"ping"}', b'{"jsonrpc":"2.0","id":{},"method":"ping"}', b'{"jsonrpc":"2.0","method":"notifications/initialized"}', b"\xff\xfe", b'[{"jsonrpc":"2.0","id":1,"method":"ping"}]',
                                          b'{"jsonrpc":"2.0","id":null,"method":"ping"}', b'{"jsonrpc":"2.0","id":3}', b'{"jsonrpc":"2.0","id":4,"result":{}}', b'{"jsonrpc":"2.0","id":1.5,"method":"ping","params":[]}', b'"' + b"x" * (1 << 20) + b'"', b'{"jsonrpc":"2.0","id":9,"method":7}'])
    m = {"jsonrpc": "2.0", "id": r.choice([i, i, "s%d" % i]), "method": r.choice(["initialize", "ping", "tools/list", "tools/list"] + ["tools/call"] * 6 + ["resources/list", "", "é"])}
    if m["method"] == "initialize": m["params"] = r.choice([{"protocolVersion": v, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}} for v in ("2025-06-18", "2024-11-05", "1999-01-01")] + [{}, None])
    if m["method"] == "tools/call":
        name = r.choice(["list", "find", "count", "secret", "shout", "add", "remove", "digest", "b", "nope", "fragment-search", "fragment-quote", "list_fragments", "describe_fragment", "query_fragment", "read_file", "fragment-list", "fragment-describe", "fragment-query", "fragment-read", "fragment-call", "fragment-create"])
        args = r.choice([{"q": "x", "limit": 3}, {"q": r.choice(WORDS), "in": ["todo"]}, {"q": "x", "nope": 1}, {"q": "x", "in": "todo"}, {"q": "x", "mode": "words", "after": "2026-01-01"}, {"items": [{"key": "job.ai", "units": 2}]}, {"items": [{"model": "m", "input": 5}]}, {"fragment": r.choice(["todo", FULL, "none", "notes"]), "operation": "find", "op": "find", "input": {"q": "x"}, "path": "a.md"}, value(r), {}])
        m["params"] = {"name": name, "arguments": args} if r.random() < .93 else r.choice([{}, {"name": 5}, {"name": name}, [], {"name": name, "arguments": None}])
    return json.dumps(m, ensure_ascii=r.random() < .5).encode()


def mcp(r):
    a = ["mcp"] + r.choice([[], ["todo"], [FULL], [FULL], [FULL], ["nope--a2b3"], ["none"]]) + (["--write"] if r.random() < .5 else [])
    return a, {}, b"\n".join(message(r, i) for i in range(1, r.randrange(2, 9))) + r.choice([b"\n", b"", b"\r\n"])


def side(program, server, index):
    top = tempfile.mkdtemp(prefix="beside-")
    real = os.path.realpath(top)
    try:
        r, work, home = random.Random("%d/%d" % (SEED, index)), top + "/work", top + "/home"
        for d in (work, home + "/Library/Application Support/fragment", home + "/.config/fragment", top + "/tmp"): os.makedirs(d)
        for d in ("/Library/Application Support", "/.config"):
            with open(home + d + "/fragment/config.json", "w") as f: json.dump({"secret_key": "11" * 32}, f)
            os.chmod(home + d + "/fragment/config.json", 0o600)
        open(work + "/in.json", "w").write('{"z":1}')
        server.case, server.asked, server.nth = "%d/%d" % (SEED, index), [], {}
        base = "http://127.0.0.1:%d" % server.server_port
        argv, env, stdin = connection(r, base, work) if r.random() < .6 else mcp(r)
        if r.random() < .1: argv = ["--json"] + argv
        env = {"HOME": home, "PATH": "/usr/bin:/bin", "TMPDIR": top + "/tmp", "FRAGMENT_HOST": base, "TZ": "UTC", **env}
        try: p = subprocess.run([program] + argv, cwd=work, env=env, input=stdin, capture_output=True, timeout=40); got = [p.returncode, p.stdout, p.stderr]
        except subprocess.TimeoutExpired as e: got = ["timeout", e.stdout or b"", e.stderr or b""]
        def clean(b):
            s = b.decode("utf-8", "backslashreplace").replace(real, "<top>").replace(top, "<top>")
            for m in MADE: s = m.sub("<made>", s)
            return re.sub(r"answer is not (a (?:\w+::)*\w+|what was asked for)", "answer is not it", SERDE.sub(r"\1: <serde>", s))
        files = {}
        for d, ds, fs in os.walk(top):
            for f in fs:
                p = os.path.join(d, f)
                files[clean(os.path.relpath(p, top).encode())] = (oct(os.lstat(p).st_mode), open(p, "rb").read())
        asked = [[m, p, h, clean(b.encode())] for m, p, h, b in server.asked]
        return argv, env, stdin, {"status": got[0], "stdout": clean(got[1]), "stderr": clean(got[2]), "asked": asked, "files": files}
    finally: shutil.rmtree(top, ignore_errors=True)


STATS, here = {}, threading.local()


def one(index):
    if not hasattr(here, "s"):
        here.s = Quiet(("127.0.0.1", 0), Host)
        here.s.daemon_threads = True
        threading.Thread(target=here.s.serve_forever, daemon=True).start()
    argv, env, stdin, a = side(RUST, here.s, index)
    _, _, _, b = side(BLOOD, here.s, index)
    k = (argv[0] if argv[0] != "--json" else argv[1], a["status"])
    STATS[k] = STATS.get(k, 0) + 1
    if a == b: return None
    said = "case %d: fragment %r\n  env %s\n  stdin %s" % (index, argv, {k: v for k, v in env.items() if k not in ("HOME", "PATH", "TMPDIR", "TZ")}, repr(stdin)[:700])
    for k in a:
        if a[k] != b[k]:
            x, y = str(a[k]), str(b[k])
            n = next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y)))
            said += "\n  %s\n    RUST  …%s\n    BLOOD …%s" % (k, x[max(0, n - 120):n + 400], y[max(0, n - 120):n + 400])
    return said


same = parted = 0
with ThreadPoolExecutor(WORKERS) as pool:
    for why in pool.map(one, [int(os.environ["ONE"])] if "ONE" in os.environ else range(COUNT)):
        if why is None: same += 1; continue
        parted += 1
        if parted <= int(os.environ.get("MOST", "6")): print(why + "\n", flush=True)
print("%d the same, %d parted; by status: %s" % (same, parted, dict(sorted(STATS.items(), key=str))), flush=True)
os._exit(1 if parted else 0)
