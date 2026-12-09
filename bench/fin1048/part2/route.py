# FIN-1048 Part 2: FPAC's remote contract (fpac docs/contract.md) over a local
# folder, to build a runtime disk on this machine. Scratch; one writer at a time.
import hashlib, http.server, os, re, sys, threading
VOL = sys.argv[1]; PORT = int(sys.argv[2])
NAME = re.compile(r"^e([1-9][0-9]{0,19})/[a-z][a-z0-9.-]*$")
RANGE = re.compile(r"^bytes=(\d+)-(\d+)$")
MAX = 96 << 20
lock = threading.Lock()
def rd(n, d=None):
    try: return open(os.path.join(VOL, n)).read().strip()
    except FileNotFoundError: return d
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def answer(self, status, body=b"", headers=()):
        self.send_response(status)
        for k, v in headers: self.send_header(k, v)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        if body: self.wfile.write(body)
    def body(self, limit):
        n = int(self.headers.get("content-length") or 0)
        if n > limit: return None
        return self.rfile.read(n)
    def do_GET(self):
        p = self.path
        if p.startswith("/boot/") and re.match(r"^[a-z0-9][a-z0-9.-]{0,63}$", p[6:]):
            f = os.path.join(VOL, "..", "boot", p[6:])
            if not os.path.exists(f): return self.answer(404, b"absent\n")
            return self.answer(200, open(f, "rb").read())
        if p == "/open":
            return self.answer(200, b"", [("x-fpac-disk", "runtime"), ("x-fpac-epoch", rd("epoch")), ("x-fpac-volume-bytes", rd("volume")), ("x-fpac-head", rd("head", "none"))])
        if not p.startswith("/o/") or not NAME.match(p[3:]): return self.answer(400, b"name\n")
        f = os.path.join(VOL, "o", p[3:])
        if not os.path.exists(f): return self.answer(404, b"absent\n")
        r = self.headers.get("range")
        with open(f, "rb") as fh:
            if r is None:
                b = fh.read()
                return self.answer(200, b, [("x-fpac-sha256", open(f + ".sha256").read().strip())])
            m = RANGE.match(r)
            if not m or int(m[2]) < int(m[1]): return self.answer(400, b"range\n")
            a, z = int(m[1]), int(m[2]); size = os.path.getsize(f)
            if a >= size and size > 0: return self.answer(416, b"past the end\n")
            fh.seek(a); b = fh.read(min(z, size - 1) - a + 1)
            return self.answer(206, b, [("content-range", f"bytes {a}-{a + len(b) - 1}/{size}")])
    def do_PUT(self):
        p = self.path
        m = NAME.match(p[3:]) if p.startswith("/o/") else None
        if not m: self.body(MAX); return self.answer(400, b"name\n")
        b = self.body(MAX)
        if b is None: return self.answer(413, b"too big\n")
        if m[1] != rd("epoch"): return self.answer(403, b"another life's epoch\n")
        claimed = self.headers.get("x-fpac-sha256", "")
        s = hashlib.sha256(b).hexdigest()
        if s != claimed: return self.answer(400, b"checksum\n")
        f = os.path.join(VOL, "o", p[3:])
        with lock:
            if os.path.exists(f):
                there = open(f + ".sha256").read().strip()
                return self.answer(200 if there == s else 409, b"", [("x-fpac-sha256", there)])
            os.makedirs(os.path.dirname(f), exist_ok=True)
            with open(f + ".tmp", "wb") as fh: fh.write(b)
            with open(f + ".sha256", "w") as fh: fh.write(s)
            os.rename(f + ".tmp", f)
        return self.answer(201, b"", [("x-fpac-sha256", s)])
    def do_POST(self):
        b = self.body(64 << 10) or b""
        if self.path == "/head":
            line = b.decode().strip()
            with lock:
                same = rd("head") == line
                if line.split(" ")[0] != rd("epoch"): return self.answer(409, b"another life's head\n")
                with open(os.path.join(VOL, "head.tmp"), "w") as fh: fh.write(line)
                os.rename(os.path.join(VOL, "head.tmp"), os.path.join(VOL, "head"))
                with open(os.path.join(VOL, "heads.log"), "a") as fh: fh.write(line + "\n")
            return self.answer(200, b"", [("x-fpac-head-answer", "same" if same else "taken")])
        if self.path == "/unusable":
            open(os.path.join(VOL, "unusable.log"), "ab").write(b + b"\n")
            return self.answer(200, b"{}", [("content-type", "application/json")])
        return self.answer(404, b"no such route\n")
http.server.ThreadingHTTPServer((sys.argv[3] if len(sys.argv) > 3 else "127.0.0.1", PORT), H).serve_forever()
