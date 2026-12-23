"""The two programs compare.py runs, one request or lever at a time sent to
both, and what of an answer may differ written out."""
import base64, hashlib, hmac, http.server, json, re, socket, struct, subprocess, sys, threading, time, urllib.parse as up

SHOW = "--show" in sys.argv
RUST, BLOOD, PEM = [a for a in sys.argv[1:] if not a.startswith("--")][:3]


def b64u(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def unb64u(s):
    return base64.urlsafe_b64decode(s + "=" * (-len(s) % 4))


class Side:
    def __init__(self, name, program):
        self.name, self.v = name, {}
        self.p = subprocess.Popen([program, PEM], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.url = {}
        while (line := self.p.stdout.readline().strip()) != "ready":
            assert line, f"{name} ended before it was ready"
            n, u = line.split(" ", 1)
            self.url[n] = u

    def lever(self, *words):
        self.p.stdin.write(json.dumps(list(words)) + "\n")
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        assert line, f"{self.name} died at {words}"
        return line.rstrip("\n")

    def ask(self, fake, method, path, headers=(), body=b""):
        u = up.urlsplit(self.url[fake])
        s = socket.create_connection((u.hostname, u.port), timeout=10)
        if isinstance(body, str):
            body = body.encode()
        lines = [f"{method} {path} HTTP/1.1", f"host: {u.netloc}", "connection: close"]
        lines += [f"{k}: {v}" for k, v in headers]
        if body or method in ("POST", "PUT"):
            lines.append(f"content-length: {len(body)}")
        s.sendall("\r\n".join(lines).encode() + b"\r\n\r\n" + body)
        out = b""
        try:
            while chunk := s.recv(65536):
                out += chunk
        except OSError as e:
            out += f"<{type(e).__name__}>".encode()
        s.close()
        return out


class Hook:
    """What takes a side's webhooks: each delivery kept as it came, its
    signature checked here (it holds a time)."""

    def __init__(self, secret):
        self.got, self.status = [], 200
        hook = self

        class H(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                body = self.rfile.read(int(self.headers.get("content-length", 0)))
                heads = []
                for k, v in self.headers.items():
                    if k.lower() == "stripe-signature":
                        t, v1 = [x.split("=", 1)[1] for x in v.split(",")[:2]]
                        good = hmac.new(secret.encode(), f"{t}.".encode() + body, hashlib.sha256).hexdigest() == v1
                        v = f"signed now {good and abs(int(t) - time.time()) < 60}"
                    if k.lower() != "host":
                        heads.append(f"{k.lower()}: {v}")
                hook.got.append([self.path, sorted(heads), body.decode()])
                self.send_response(hook.status)
                self.end_headers()

            def log_message(self, *a):
                pass

        s = http.server.HTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=s.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{s.server_port}/hook"

    def take(self):
        was, self.got = self.got, []
        return D(was, ensure_ascii=False)


JWT = re.compile(r"(?<![A-Za-z0-9_-])[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.(?:[A-Za-z0-9_-]+)?")


def jwt(m):
    try:
        h, c, sig = m.group(0).split(".")
        return f"<jwt {unb64u(h).decode()} {unb64u(c).decode()} {len(sig) if sig != 'fake' else sig}>"
    except Exception:
        return m.group(0)


def plain(side, raw):
    t = raw if isinstance(raw, str) else raw.decode("utf-8", "backslashreplace")
    came = t
    t = JWT.sub(jwt, t)
    for n, u in side.url.items():
        for a, b in ((u, f"<{n}>"), (up.quote(u, safe=""), f"<{n}%>"), (u.split("//")[1], f"<{n} host>")):
            t = t.replace(a, b)
    t = re.sub(r"\b\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z", lambda m: m.group(0) if m.group(0) < "2026-12" else ("<iso.ms>" if m.group(1) else "<iso>"), t)
    t = re.sub(r"\b1[78]\d{11}\b", "<ms>", t)
    t = re.sub(r"\b1[78]\d{8}\b", lambda m: "<s>" if abs(int(m.group(0)) - time.time()) < 4e6 else m.group(0), t)
    # serde's own words for a body out of shape: near, never the same
    t = re.sub(r'(the body is no upsert: ).*?"}', r'\1<serde>"}', t)
    # keys made at start, and what names them
    t = re.sub(r'"(n|x|y)":"([A-Za-z0-9_-]{43,})"', lambda m: f'"{m.group(1)}":"<{len(m.group(2))}>"', t)
    t = re.sub(r'"kid":"([^"]+)"', lambda m: f'"kid":"<{len(m.group(1))}>"', t)
    # what was written out had its own length
    return re.sub(r"content-length: \d+", "content-length: <n>", t) if t != came else t


pair = [Side("rust", RUST), Side("blood", BLOOD)]
steps, differed = 0, []


def both(what, f):
    """`f` on each side, compared; answers both, as they came."""
    global steps
    steps += 1
    raws = [f(s) for s in pair]
    a, b = [plain(s, r) for s, r in zip(pair, raws)]
    if SHOW:
        print(f"--- {what}\n{b[:1500]}")
    if a != b:
        differed.append(what)
        i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        print(f"DIFFERS {what} at {i} of {len(a)}/{len(b)}\n  rust:  {a[max(0, i - 120):i + 200]!r}\n  blood: {b[max(0, i - 120):i + 200]!r}")
    return raws


def ask(fake, method, path, headers=(), body=b"", keep=None, label=""):
    """One request; `path`, `headers` and `body` may be functions of a side."""
    of = lambda x, s: x(s) if callable(x) else x
    raws = both(f"{fake} {method} {path if isinstance(path, str) else label}{' ' + label if label else ''}", lambda s: s.ask(fake, method, of(path, s), of(headers, s), of(body, s)))
    if keep:
        for s, r in zip(pair, raws):
            keep(s, r)
    return raws


def lever(*words, keep=None):
    raws = both(f"lever {' '.join(str(w) for w in words)[:80]}", lambda s: s.lever(*[w(s) if callable(w) else w for w in words]))
    if keep:
        for s, r in zip(pair, raws):
            s.v[keep] = json.loads(r)


def body_of(raw):
    return raw.split(b"\r\n\r\n", 1)[1]


def js(raw):
    return json.loads(body_of(raw))


def into(name, *path):
    def f(s, raw):
        v = js(raw)
        for p in path:
            v = v[p]
        s.v[name] = v
    return f


def header(raw, name):
    return next((l.split(": ", 1)[1] for l in raw.split(b"\r\n\r\n")[0].decode().split("\r\n") if l.lower().startswith(name + ": ")), "")


def query_of(name, key):
    def f(s, raw):
        s.v[name] = up.parse_qs(up.urlsplit(header(raw, "location")).query).get(key, [""])[0]
    return f


def form(**kw):
    return up.urlencode(list(kw.items()))


FORM = ("content-type", "application/x-www-form-urlencoded")
JSON = ("content-type", "application/json")
D = json.dumps
# the ids each face answers for (crates/core's models, icon, media, decide)
MODELS = {
    "chat": ["@cf/deepseek-ai/deepseek-v4.1-flash-1017", "@cf/thinkingmachines/inkling-2-small", "@cf/google/gemma-4-26b-a4b-it", "@cf/zai-org/glm-5.3"],
    "retired": ["@cf/zai-org/glm-5.3-flash", "@cf/deepseek-ai/deepseek-v4-flash-0731"],
    "embed": "@cf/baai/bge-m3", "transcribe": "@cf/openai/whisper-large-v3-turbo", "image": "@cf/black-forest-labs/flux-1-schnell",
    "video": "alibaba/hh1-t2v", "icon": "@cf/black-forest-labs/flux-2-klein-4b",
    "decide": ["@cf/cloudflare/clef-flash", "@cf/cloudflare/clef", "@cf/cloudflare/clef-omni"],
    "open": ["glm-5-3-flash", "z-ai/glm-5.3-flash", "deepseek/deepseek-v4.1-flash", "deepseek-v4-1-flash"],
    "open_embed": "BAAI/bge-m3", "open_transcribe": "local-whisper-large-v3",
}
VERIFIER = "v" * 43
CHALLENGE = b64u(hashlib.sha256(VERIFIER.encode()).digest())
