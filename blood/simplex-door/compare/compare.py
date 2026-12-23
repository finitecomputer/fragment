#!/usr/bin/env python3
"""Runs the Rust and the Blood simplex-door on the same input and compares
all they do: what each asks of its door (a fake one, here) and of its core
(core.py), what it answers, says, saves and leaves on disk, and how it
ends. Usage: compare.py RUST BLOOD [CASE…]; SHOW=1 prints what was seen."""
import base64, difflib, gzip, hashlib, http.client, http.server, json, os, re, shutil, signal, sqlite3, struct, subprocess, sys, tempfile, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
API, OWN = 18411, 18412
ROOT = "/tmp/door-compare"  # the same for both: paths are in what they say
KEPT = {}  # saves one case leaves for another, by name


def sha(b):
    return hashlib.sha256(b).hexdigest()


def unpack(packed):
    raw = gzip.decompress(packed)
    assert raw[:4] == b"SXD1", raw[:4]
    out, at = [], 4
    while at < len(raw):
        n = struct.unpack(">H", raw[at:at + 2])[0]
        name = raw[at + 2:at + 2 + n].decode()
        at += 2 + n
        size = struct.unpack(">Q", raw[at:at + 8])[0]
        out.append((name, raw[at + 8:at + 8 + size]))
        at += 8 + size
    return out


def pack(files):
    raw = b"SXD1" + b"".join(struct.pack(">H", len(n)) + n.encode() + struct.pack(">Q", len(b)) + b for n, b in files)
    return gzip.compress(raw, 1)


def dump(b):
    with tempfile.NamedTemporaryFile(suffix=".db") as f:
        f.write(b)
        f.flush()
        c = sqlite3.connect(f.name)
        lines = [f"{p} {c.execute('PRAGMA ' + p).fetchone()[0]}" for p in ("journal_mode", "auto_vacuum", "page_size", "integrity_check")]
        lines += list(c.iterdump())
        c.close()
        return lines


def settled(text):
    text = re.sub(r'"(at|ms|t|ts|time|waitedMs)":(\d+|"[^"]*")', r'"\1":N', text)
    text = re.sub(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+Z", "NOW", text)
    text = re.sub(r"127\.0\.0\.1:(\d+)", lambda m: m[0] if m[1] in (str(API), str(OWN)) else "127.0.0.1:PORT", text)
    return text


def panicked(lines):
    """A panic's reason alone: Rust says the thread and the line of its
    source before it, and a hint after it."""
    out = []
    for l in lines:
        if l.startswith("note: run with `RUST_BACKTRACE") or not l:
            continue
        if re.match(r"thread '.*' (\(\d+\) )?panicked at ", l):
            continue
        out.append(l.removeprefix("panicked: "))
    return out


class Door:
    """The fake door: what it answers by `on`, else as a door does."""

    def __init__(self, on, restore):
        self.accepts = 0
        self.asked, self.saves, self.files, self.mark, self.on, self.restore = [], [], {}, 100, on, restore
        door = self

        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_):
                pass

            def go(self):
                n = int(self.headers.get("content-length") or 0)
                body = self.rfile.read(n)
                heads = [f"{k.lower()}: {v}" for k, v in self.headers.items()]
                door.accepts += "accept: */*" in heads
                heads = [h for h in heads if h != "accept: */*"]
                named = self.headers.get("x-door-sha256")
                if self.command == "GET" and self.path.startswith("/relay"):
                    door.asked.append(f"GET {self.path} " + " | ".join(sorted(h for h in heads if not h.startswith("sec-websocket-key"))))
                    return self.relay()
                save = self.path.startswith("/save") and self.command == "PUT"
                heads = sorted(re.sub(r"(x-door-sha256): .*", r"\1: " + ("right" if named == sha(body) else "WRONG"), h) if save else h for h in heads)
                if save:
                    door.saves.append((re.sub(r"\d+$", "N", self.path), [h for h in heads if not h.startswith("content-length")], int(self.headers["x-door-mark"]), body))
                else:
                    door.asked.append(f"{self.command} {self.path} {' | '.join(heads)}\n    {body.decode(errors='replace')}")
                got = door.on(door, self.command, self.path, body) or door.usual(self.command, self.path, body)
                status, extra, out = got
                self.send_response_only(status)
                if not any(k == "x-door-sha256" for k, _ in extra):
                    self.send_header("x-door-sha256", sha(out))
                for k, v in extra:
                    self.send_header(k, v)
                if status != 204:
                    self.send_header("content-length", str(len(out)))
                self.end_headers()
                self.wfile.write(out)

            do_GET = do_PUT = do_POST = go

            def relay(self):
                """What comes is sent back as it came, until it ends."""
                key = self.headers["sec-websocket-key"]
                accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
                self.wfile.write(f"HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept}\r\n\r\n".encode())
                total = 0
                self.close_connection = True
                while True:
                    h = self.rfile.read(2)
                    if len(h) < 2:
                        break
                    a, n = h[0], h[1] & 127
                    n = struct.unpack(">H", self.rfile.read(2))[0] if n == 126 else struct.unpack(">Q", self.rfile.read(8))[0] if n == 127 else n
                    mask = self.rfile.read(4)
                    body = bytes(c ^ mask[i % 4] for i, c in enumerate(self.rfile.read(n)))
                    if a & 15 == 8:
                        door.asked.append(f"relay closed after {total} bytes")
                        break
                    if a & 15 not in (0, 2):
                        continue
                    total += len(body)
                    self.wfile.write(b"\x82" + (bytes([n]) if n < 126 else b"\x7e" + struct.pack(">H", n) if n < 65536 else b"\x7f" + struct.pack(">Q", n)) + body)

        class S(http.server.ThreadingHTTPServer):
            allow_reuse_address = True
            daemon_threads = True

        self.server = S(("127.0.0.1", API), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def usual(self, method, path, body):
        if (method, path) == ("GET", "/save"):
            if self.restore is None:
                return 204, [("x-door-life", "5")], b""
            packed, mark, behind = self.restore
            return 200, [("x-door-life", "6"), ("x-door-save", "5-2"), ("x-door-mark", str(mark))] + ([("x-door-behind", "1")] if behind else []), packed
        if method == "PUT" and path.startswith("/file/"):
            self.files[path[6:]] = body
            return 200, [], b"{}"
        if method == "GET" and path.startswith("/file/"):
            f = self.files.get(path[6:])
            return (200, [], f) if f is not None else (404, [], b"no such file")
        if path == "/deliver":
            self.mark += 1
            return 200, [("x-door-mark", str(self.mark))], b"{}"
        return 200, [], b"{}"

    def close(self):
        self.server.shutdown()
        self.server.server_close()


class Run:
    def __init__(self, binary, name, env, on=lambda *_: None, restore=None):
        shutil.rmtree(ROOT, ignore_errors=True)
        os.makedirs(ROOT)
        self.name = name
        self.dir = os.path.join(ROOT, "door")
        self.door = Door(on, restore)
        self.answers = []
        e = {"PATH": os.environ["PATH"], "FAKE_DIR": ROOT, "FAKE_CASE": name, "DOOR_GENERATION": "4", "DOOR_NAME": "Waffle Bot", "DOOR_API": f"http://127.0.0.1:{API}", "DOOR_DIR": self.dir, "DOOR_CORE_BIN": os.path.join(HERE, "core.py"), "DOOR_HTTP": f"127.0.0.1:{OWN}", **env}
        self.out, self.err = open(ROOT + "/out", "wb"), open(ROOT + "/err", "wb")
        self.p = subprocess.Popen([binary], env={k: v for k, v in e.items() if v is not None}, stdout=self.out, stderr=self.err, cwd="/", start_new_session=True)

    def ask(self, method, path, body=None, heads=None, keep=True):
        heads = dict(heads or {})
        if body is not None:
            heads.setdefault("x-door-sha256", sha(body))
        c = http.client.HTTPConnection("127.0.0.1", OWN, timeout=20)
        try:
            c.request(method, path, body=body, headers=heads)
            r = c.getresponse()
            got = r.read()
        except OSError:
            return None, {}
        finally:
            c.close()
        said = sorted(f"{k}: {v}" for k, v in r.getheaders() if k.lower() != "date")
        right = r.getheader("x-door-sha256") == sha(got)
        if keep:
            text = re.sub(r'"saves":\d+', '"saves":N', got.decode(errors="replace"))
            said = [re.sub(r"(?i)(x-door-sha256): .*", r"\1: " + ("right" if right else "WRONG"), h) for h in said]
            said = [h for h in said if "saves" not in got.decode(errors="replace") or not h.lower().startswith("content-length")]
            self.answers.append(f"{method} {path} -> {r.status} {' | '.join(said)}\n    {text}")
        try:
            return r.status, json.loads(got)
        except ValueError:
            return r.status, {}

    def state(self, keep=False):
        return self.ask("GET", "/state", keep=keep)[1]

    def until(self, ok, what, secs=30):
        end = time.time() + secs
        while time.time() < end:
            if self.p.poll() is not None:
                break
            if ok():
                return True
            time.sleep(0.03)
        self.answers.append(f"NEVER {what}")
        return False

    def up(self):
        return self.until(lambda: self.state().get("ready"), "ready")

    def do(self, **what):
        with open(ROOT + "/core.do", "a") as f:
            f.write(json.dumps(what) + "\n")

    def said(self):
        p = ROOT + "/core.said"
        return open(p).read() if os.path.exists(p) else ""

    def linked(self):
        self.up()
        self.ask("POST", "/link", b"", {"x-door-mark": "1"})
        self.until(lambda: self.state().get("phase") == "inviting", "inviting")
        self.state(keep=True)
        self.do(do="connect")
        self.until(lambda: self.state().get("phase") == "linked", "linked")

    def reply(self, key, text, mark, files=(), done=True):
        body = json.dumps({"key": key, "text": text, **({"files": list(files)} if files else {})}).encode()
        got = self.ask("POST", "/reply", body, {"x-door-mark": str(mark)})
        if done:
            # (one refused is asked again at the link's own recheck, 30 s on)
            self.until(lambda: self.state().get("replies") == 0, f"{key} done", 90)
        return got

    def settle(self, mark=None):
        """Quiet: its mark the newest, and nothing left to save."""
        if mark is not None:
            self.until(lambda: self.state().get("mark") == mark, f"mark {mark}")
        self.state(keep=True)

    def stop(self):
        self.p.send_signal(signal.SIGTERM)

    def end(self, secs=60):
        try:
            code = self.p.wait(secs)
        except subprocess.TimeoutExpired:
            os.killpg(self.p.pid, signal.SIGKILL)
            code = "NEVER ENDED"
        time.sleep(0.2)
        self.door.close()
        left = []
        for base, dirs, files in os.walk(self.dir):
            left += [os.path.relpath(os.path.join(base, n), self.dir) + ("/" if n in dirs else "") for n in dirs + files]
        events = [settled(l) for l in open(ROOT + "/out", errors="replace").read().splitlines()]
        # a core that dies ends its socket and its process: which is seen
        # first is the kernel's, in either binary
        errs = panicked([settled(l) for l in open(ROOT + "/err", errors="replace").read().splitlines()])
        for i in range(1, len(errs)):
            if "door.core_lost" in errs[i] and "door.core_exited" in errs[i - 1]:
                errs[i - 1], errs[i] = errs[i], errs[i - 1]
        saved = [l for l in events if '"door.saved"' in l or "door.saved" in l]
        said = [re.sub(r'"127\.0\.0\.1:\d+"', '"127.0.0.1:SOCKS"', l) for l in self.said().splitlines()]
        if code == 1 and said and said[-1] == "hung up":
            said.pop()  # the runner ended at once and its core with it: whether the core still said so is chance
        if self.name == "adopted":
            # its first save falls due with its third delivery's tick: 102 or
            # 103 by tokio's random select (the Rust says each), then 103
            errs = [re.sub(r'"mark":10[23],"seq":1\}', '"mark":N,"seq":1}', l) for l in errs]
        if self.name == "relay":
            # the core's bytes through the proxy and the runner's start run
            # beside each other
            errs, said = sorted(errs), sorted(said)
        out = {
            "exit": [str(code)],
            "out": [l for l in events if l not in saved],
            "err": errs,
            "saved events": sorted({re.sub(r'"(seq|mark)":\d+', r'"\1":N', l) for l in saved}),
            "asked of the door": "\n".join(self.door.asked).splitlines(),
            "asked of the core": said,
            "answers": "\n".join(self.answers).splitlines(),
            "says accept: */* on each call": [str(self.door.accepts > 0)] if self.door.asked else ["no call"],
            "left on disk": sorted(left),
            "saves": sorted({json.dumps([p, h if not h else [x for x in h if not x.startswith("x-door-mark")]]) for p, h, _, _ in self.door.saves}),
        }
        if self.door.saves:
            files = unpack(self.door.saves[-1][3])
            out["last save"] = [f"mark {self.door.saves[-1][2]}"]
            for n, b in files:
                out["last save"] += [f"== {n}"] + ([b.decode()] if n == "door.json" else dump(b))
        return out


CASES = {}


def case(f):
    CASES[f.__name__.replace("_", "-")] = f
    return f


@case
def new_door(b):
    r = Run(b, "new-door", {})
    r.up()
    r.state(keep=True)
    r.until(lambda: r.door.saves, "a first save")
    r.stop()
    return r.end()


def talked(b, keep=None):
    r = Run(b, "chat", {"DOOR_SMP": "smp://abc@smp.example", "DOOR_XFTP": "xftp://def@xftp.example"})
    r.linked()
    r.do(do="message", text="hi agent, é 🚀")
    r.until(lambda: r.state().get("delivered") == 1, "delivered 1")
    r.reply("chat:1", "hello **paul** é 🚀\n\n- one\n- \"two\"", 200)
    r.reply("chat:1", "hello again", 201)  # asked again: done
    r.reply("chat:2", "a late mark", 150, done=False)  # stale
    r.reply("chat:3", "long " * 4000, 202)
    for n in range(3):
        r.do(do="message", text=f"m{n}")
    r.until(lambda: sum(a.startswith("POST /deliver") for a in r.door.asked) == 4 and r.state().get("waiting") == 0, "delivered all")
    r.settle(202)
    r.stop()
    out = r.end()
    if keep:
        KEPT[keep] = r.door.saves[-1][3]
    return out


@case
def chat(b):
    return talked(b, "blood" if b == BLOOD else "rust")


@case
def unlink(b):
    r = Run(b, "unlink", {})
    r.linked()
    r.ask("POST", "/unlink", b"", {"x-door-mark": "2"})
    r.until(lambda: r.state().get("phase") == "off", "off")
    r.settle(2)
    r.reply("x", "to no one", 3, done=False)
    r.stop()
    return r.end()


@case
def refusals(b):
    r = Run(b, "refusals", {})
    r.linked()
    ok = json.dumps({"key": "k", "text": "hi"}).encode()
    for m, p, body, heads in [
        ("GET", "/", None, {}), ("GET", "/link", None, {}), ("POST", "/state", b"", {}), ("GET", "/state?x=1", None, {}),
        ("POST", "/link", b"", {}), ("POST", "/link", b"", {"x-door-mark": "nine"}), ("POST", "/link", b"", {"x-door-mark": "-1"}), ("POST", "/link", b"", {"x-door-mark": "+0"}),
        ("POST", "/reply", ok, {}), ("POST", "/reply", ok, {"x-door-mark": "9", "x-door-sha256": "0" * 64}), ("POST", "/reply", ok, {"x-door-mark": "9", "x-door-sha256": sha(ok).upper()}),
        ("POST", "/reply", b"{", {"x-door-mark": "9"}), ("POST", "/reply", b'{"key":"k","text":"hi","more":1}', {"x-door-mark": "9"}), ("POST", "/reply", b'{"key":"k k","text":"hi"}', {"x-door-mark": "9"}),
        ("POST", "/reply", b'{"key":"k","text":"  \\n"}', {"x-door-mark": "9"}), ("POST", "/reply", b'{"key":"k","text":"hi","files":[{"sha256":"abc","name":"a","type":"b","size":1}]}', {"x-door-mark": "9"}),
        ("POST", "/reply", b'{"key":"k","text":' + json.dumps("x" * 70_000).encode() + b"}", {"x-door-mark": "9"}), ("POST", "/reply", b"x" * 2_000_000, {"x-door-mark": "9"}),
        ("PUT", "/reply", ok, {"x-door-mark": "9"}), ("POST", "/link", b"", {"x-door-mark": "0"}),
    ]:
        r.ask(m, p, body, heads)
    r.settle()
    r.stop()
    return r.end()


@case
def refused(b):
    r = Run(b, "refused", {})
    r.up()
    r.ask("POST", "/link", b"", {"x-door-mark": "1"})
    r.until(lambda: r.state().get("notices"), "told")
    r.settle(1)
    r.stop()
    return r.end()


@case
def refused_send(b):
    r = Run(b, "refused-send", {})
    r.linked()
    r.reply("again", "refuse me once", 5)
    r.settle(5)
    r.stop()
    return r.end()


@case
def files_in(b):
    tries = {"n": 0}

    def on(door, method, path, body):
        if method == "PUT" and path.startswith("/file/"):
            tries["n"] += 1
            if tries["n"] == 1:
                return 503, [], b"as many as it may"

    r = Run(b, "files-in", {}, on)
    r.linked()
    r.do(do="message", text="my cat", kind="image", file={"fileId": 8, "fileName": "cat.jpg", "fileSize": 10, "fileStatus": {"type": "rcvInvitation"}})
    r.until(lambda: r.state().get("delivered") == 1, "the cat")
    r.do(do="message", text="", kind="file", file={"fileId": 9, "fileName": "gone.pdf", "fileSize": 10, "fileStatus": {"type": "rcvInvitation"}})
    r.until(lambda: r.state().get("delivered") == 2, "the one that did not come")
    r.do(do="message", text="big", kind="file", file={"fileId": 10, "fileName": "big.iso", "fileSize": 900_000_000, "fileStatus": {"type": "rcvInvitation"}})
    r.until(lambda: r.state().get("delivered") == 3, "the large one")
    r.settle(103)
    r.stop()
    return r.end()


PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")


@case
def files_out(b):
    r = Run(b, "files-out", {})
    r.linked()

    def f(name, kind, body, held=True):
        if held:
            r.door.files[sha(body)] = body
        return {"sha256": sha(body), "name": name, "type": kind, "size": len(body)}

    r.reply("two", "here they are", 7, [f("a dot.png", "image/png", PNG), f("../notes?.txt", "text/plain", b"some notes")])
    r.reply("none", "", 8, [f("gone.txt", "text/plain", b"not held", held=False)])
    r.reply("empty", "", 9, [f("empty.txt", "text/plain", b"")])
    r.until(lambda: r.state().get("sending") == 0, "all sent")
    r.settle(9)
    r.stop()
    return r.end()


@case
def door_refuses(b):
    n = {"n": 0}

    def on(door, method, path, body):
        if path == "/deliver":
            n["n"] += 1
            return {1: (500, [], b"oops"), 2: (422, [], b"damaged"), 3: (200, [("x-door-sha256", "0" * 64), ("x-door-mark", "9")], b"{}"), 4: (200, [], b"{}")}.get(n["n"])

    r = Run(b, "door-refuses", {}, on)
    r.linked()
    r.do(do="message", text="again")
    r.until(lambda: r.state().get("delivered") == 1, "delivered at last", 60)
    r.settle(101)
    r.stop()
    return r.end()


@case
def restored_none_left(b):
    r = Run(b, "none-left", {}, lambda d, m, p, x: (410, [], b"") if p == "/save" else None)
    return r.end()


@case
def restored_superseded(b):
    r = Run(b, "superseded", {}, lambda d, m, p, x: (409, [], b"") if p == "/save" else None)
    return r.end()


@case
def save_superseded(b):
    r = Run(b, "save-superseded", {}, lambda d, m, p, x: (409, [], b"") if m == "PUT" else None)
    return r.end()


@case
def restore_damaged_then_whole(b):
    n = {"n": 0}

    def on(door, method, path, body):
        if (method, path) == ("GET", "/save"):
            n["n"] += 1
            return {1: (503, [], b"not yet"), 2: (204, [], b""), 3: (204, [("x-door-life", "x")], b""), 4: (200, [("x-door-life", "6"), ("x-door-sha256", "1" * 64)], b"abc")}.get(n["n"])

    r = Run(b, "damaged", {}, on)
    r.up()
    r.stop()
    return r.end()


def restored(b, whose, behind):
    r = Run(b, "restored", {}, restore=(KEPT[whose], 210 if behind else 202, behind))
    r.door.mark = 220
    r.up()
    r.until(lambda: not r.state().get("syncing"), "in step")
    time.sleep(1)  # what it reads on from its cursor, read
    r.reply("chat:1", "done before", 230)
    time.sleep(0.5)
    r.reply("chat:9", "after a restart", 231)
    time.sleep(0.5)
    r.do(do="message", text="still here?")
    r.until(lambda: any("still here" in a for a in r.door.asked), "delivered")
    time.sleep(0.5)
    r.settle()
    r.stop()
    return r.end()


@case
def restore_rusts(b):
    return restored(b, "rust", False)


@case
def restore_bloods(b):
    return restored(b, "blood", False)


@case
def restore_behind(b):
    return restored(b, "rust", True)


def changed(state):
    files = unpack(KEPT["rust"])
    return pack([(n, json.dumps(state(json.loads(x))).encode() if n == "door.json" else x) for n, x in files])


def no_restore(b, packed):
    r = Run(b, "unreadable", {}, restore=(packed, 202, False))
    return r.end()


@case
def unreadable_no_gzip(b):
    return no_restore(b, b"no save at all")


@case
def unreadable_other_magic(b):
    return no_restore(b, gzip.compress(b"SXD2 and more"))


@case
def unreadable_cut(b):
    return no_restore(b, gzip.compress(gzip.decompress(KEPT["rust"])[:-100]))


@case
def unreadable_no_contact(b):
    def other(k):
        k["link"]["contact"] = 44
        return k
    return no_restore(b, changed(other))


@case
def unreadable_state(b):
    return no_restore(b, changed(lambda k: {"nothing": "here"}))


@case
def adopted(b):
    def adopt(k):
        return {"link": {"phase": "off"}, "mark": 0, "adopt": {"owner": 3, "name": "paul", "newest": 2, "leftovers": []}}
    r = Run(b, "adopted", {}, restore=(changed(adopt), 0, False))
    r.up()
    r.until(lambda: (lambda v: v.get("replies") == 0 and v.get("delivered") == 7)(r.state()), "told it moved, and all delivered")
    time.sleep(0.7)
    r.state(keep=True)
    r.stop()
    return r.end()


@case
def core_ends(b):
    r = Run(b, "core-ends", {})
    r.linked()
    r.until(lambda: r.door.saves, "a save")
    r.do(do="die")
    return r.end()


@case
def no_core(b):
    r = Run(b, "no-core", {"DOOR_CORE_BIN": "/no/such/core"})
    return r.end()


@case
def taken_elsewhere(b):
    r = Run(b, "taken", {})
    r.linked()
    r.do(do="say", frame="not json")
    r.do(do="say", frame='{"resp":{"type":"invitation"}}')
    r.do(do="say", frame='{"resp":{"type":"contactAnotherClient","contact":{"contactId":3}}}')
    r.do(do="say", frame='{"resp":{"type":"subscriptionEnd","connectionEntity":{"contact":{"contactId":3}}}}')
    return r.end()


@case
def relay(b):
    r = Run(b, "relay", {})
    r.up()
    r.until(lambda: "relays done" in r.said(), "relayed")
    r.stop()
    return r.end()


@case
def no_generation(b):
    return Run(b, "no-generation", {"DOOR_GENERATION": None}).end()


@case
def generation_nought(b):
    return Run(b, "generation-nought", {"DOOR_GENERATION": "0"}).end()


@case
def bad_api(b):
    return Run(b, "bad-api", {"DOOR_API": "ftp://door"}).end()


def main():
    global BLOOD
    rust, BLOOD, *names = sys.argv[1:]
    names = names or list(CASES)
    if any(n.startswith(("restore-", "unreadable-", "adopted")) for n in names) and "chat" not in names:
        names = ["chat", *names]
    differ, accepts = 0, 0
    for name in names:
        a, b = CASES[name](rust), CASES[name](BLOOD)
        diffs = []
        known = "says accept: */* on each call"
        accepts += a.pop(known) != b.pop(known)
        for part in {**a, **b}:
            x, y = a.get(part, ["(none)"]), b.get(part, ["(none)"])
            if x != y:
                diffs += list(difflib.unified_diff(x, y, f"rust {part}", f"blood {part}", lineterm="", n=1))
        diffs += [l for l in a["answers"] if l.startswith("NEVER")]
        differ += bool(diffs)
        print(f"{'DIFFERS' if diffs else 'same   '} {name}: exit {a['exit'][0]}, {len(a['asked of the door'])} lines of the door, {len(a['asked of the core'])} of the core, {len(a['answers'])} of answers, {len(a.get('last save', []))} of its save", flush=True)
        for l in diffs[:80]:
            print("    " + l[:400])
        if os.environ.get("SHOW"):
            for part, lines in a.items():
                print(f"  -- {part}")
                for l in lines[:60]:
                    print("     " + l[:260])
    print(f"{differ} of {len(names)} differ; in {accepts} the Blood's calls say accept: */* and the Rust's do not")


if __name__ == "__main__":
    main()
