#!/usr/bin/env python3
"""A SimpleX core for the comparison (compare.py): its bot API alone, a
WebSocket on loopback, answering each command as SimpleX 7 does, and
writing down how it was started and all it was asked. What it keeps in
sx_chat.db is what the runner reads there: contacts and items."""
import base64, hashlib, json, os, signal, socket, sqlite3, struct, sys, threading, time

DIR = os.environ["FAKE_DIR"]
CASE = os.environ["FAKE_CASE"]
said = open(os.path.join(DIR, "core.said"), "a", buffering=1)
at = sys.argv[sys.argv.index("-d") + 1]


def note(what):
    said.write(what + "\n")


note("argv " + json.dumps(sys.argv[1:]))
note("cwd " + os.getcwd())
if CASE == "core-dies":
    print("first words\nsimplex: cannot open the database", file=sys.stderr)
    sys.exit(7)

db = sqlite3.connect(at + "_chat.db", check_same_thread=False, isolation_level=None)
agent = sqlite3.connect(at + "_agent.db", check_same_thread=False, isolation_level=None)
note("journal " + db.execute("PRAGMA journal_mode").fetchone()[0] + " " + agent.execute("PRAGMA journal_mode").fetchone()[0])
db.executescript("CREATE TABLE IF NOT EXISTS contacts (contact_id INTEGER PRIMARY KEY, name TEXT); CREATE TABLE IF NOT EXISTS chat_items (id INTEGER PRIMARY KEY, received INTEGER, body TEXT);")
agent.executescript("CREATE TABLE IF NOT EXISTS connections (id INTEGER PRIMARY KEY); CREATE TABLE IF NOT EXISTS ratchets (id INTEGER PRIMARY KEY, n INTEGER);")
lock = threading.Lock()


def add(received, body):
    cur = db.execute("INSERT INTO chat_items (received, body) VALUES (?, ?)", (int(received), json.dumps(body)))
    agent.execute("INSERT INTO ratchets (n) VALUES (?)", (cur.lastrowid,))
    return cur.lastrowid


def item(i, received, body):
    way = "Rcv" if received else "Snd"
    out = {"chatDir": {"type": "direct" + way}, "content": {"type": way.lower() + "MsgContent", "msgContent": body["content"]}, "meta": {"itemId": i, "itemSharedMsgId": f"s{i}", "itemTs": "2026-11-20T00:00:00Z"}}
    if "file" in body:
        out["file"] = body["file"]
    return out


INFO = {"type": "direct", "contact": {"contactId": 3, "profile": {"displayName": "paul"}, "activeConn": {"connId": 7, "connStatus": {"type": "ready"}}}}


def page(cmd):
    words = dict(w.split("=") for w in cmd.split(" ") if "=" in w)
    count = int(words["count"])
    if "after" in words:
        rows = db.execute("SELECT id, received, body FROM chat_items WHERE id > ? ORDER BY id LIMIT ?", (int(words["after"]), count)).fetchall()
    else:
        rows = db.execute("SELECT id, received, body FROM chat_items WHERE id < ? ORDER BY id DESC LIMIT ?", (int(words.get("before", 1 << 40)), count)).fetchall()[::-1]
    return {"type": "apiChat", "chat": {"chatInfo": INFO, "chatItems": [item(i, r, json.loads(b)) for i, r, b in rows]}}


refused = {"n": 0}


def answer(cmd):
    """What it answers, and the events it says after."""
    if cmd.startswith("/p "):
        return {"type": "userProfileUpdated", "toProfile": {"displayName": cmd[3:].strip("'")}}, []
    if cmd == "/connect":
        if CASE == "refused":
            return {"type": "chatCmdError", "chatError": {"type": "errorAgent", "agentError": {"type": "BROKER", "brokerErr": {"type": "NETWORK", "networkError": {"type": "TIMEOUT"}}}}}, []
        return {"type": "invitation", "connLinkInvitation": {"connFullLink": "simplex:/invitation#/?v=2-7&smp=smp%3A%2F%2Fabc%40smp.example", "connShortLink": "https://smp.example/i#short"}, "connection": {"pccConnId": 7}}, []
    if cmd.startswith("/_info @"):
        return {"type": "contactInfo", "contact": {"contactId": 3}, "connectionStats_": {"ratchetSyncState": "ok"}}, []
    if cmd.startswith("/_sync @"):
        return {"type": "contactRatchetSyncStarted", "contact": {"contactId": 3}}, [{"type": "contactRatchetSync", "contact": {"contactId": 3}, "ratchetSyncProgress": {"ratchetSyncStatus": "ok"}}]
    if cmd.startswith("/_get chats"):
        return {"type": "apiChats", "chats": [{"chatInfo": {"type": "contactConnection", "contactConnection": {"pccConnId": 7, "pccConnStatus": {"type": "new"}, "updatedAt": "2026-11-20T00:00:00Z"}}}]}, []
    if cmd.startswith("/_get chat @3 "):
        return page(cmd), []
    if cmd.startswith("/_delete @"):
        db.execute("DELETE FROM contacts")
        return {"type": "contactDeleted", "contact": {"contactId": 3}}, []
    if cmd.startswith("/_delete :"):
        return {"type": "contactConnectionDeleted", "connection": {"pccConnId": int(cmd[10:])}}, []
    if cmd.startswith("/_send @3 json "):
        body = json.loads(cmd[15:])[0]
        if "refuse me" in body["msgContent"].get("text", "") and refused["n"] == 0:
            refused["n"] = 1
            return {"type": "chatCmdError", "chatError": {"type": "errorAgent", "agentError": {"type": "CMD", "cmdErr": {"type": "PROHIBITED"}}}}, []
        out = {"content": body["msgContent"]}
        after = []
        if "filePath" in body:
            copy = open(body["filePath"], "rb").read()
            note(f"file {os.path.basename(body['filePath'])} {hashlib.sha256(copy).hexdigest()[:16]} {len(copy)}")
            out["file"] = {"fileId": 50 + len(copy), "fileName": os.path.basename(body["filePath"]), "fileSize": len(copy), "fileStatus": {"type": "sndStored"}}
            after = [{"type": "sndFileCompleteXFTP", "fileTransferMeta": {"fileId": 50 + len(copy)}}]
        i = add(False, out)
        return {"type": "newChatItems", "chatItems": [{"chatInfo": INFO, "chatItem": item(i, False, out)}]}, after
    if cmd.startswith("/freceive "):
        fid = int(cmd[10:])
        if fid == 9:  # one that never comes whole
            return {"type": "rcvFileAccepted"}, [{"type": "rcvFileError", "chatItem": {"chatItem": {"file": {"fileId": fid}}}}]
        os.makedirs(os.path.join(DIR, "door", "files"), exist_ok=True)
        with open(os.path.join(DIR, "door", "files", "cat.jpg"), "wb") as f:
            f.write(b"\xff\xd8\xff\xe0 a cat")
        return {"type": "rcvFileAccepted"}, [{"type": "rcvFileComplete", "chatItem": {"chatItem": {"file": {"fileId": fid, "fileSource": {"filePath": "cat.jpg"}}}}}]
    return {"type": "cmdOk"}, []


def frame(sock, text):
    b = text.encode()
    head = b"\x81" + (bytes([len(b)]) if len(b) < 126 else b"\x7e" + struct.pack(">H", len(b)) if len(b) < 65536 else b"\x7f" + struct.pack(">Q", len(b)))
    with lock:
        sock.sendall(head + b)


def exact(f, n):
    b = f.read(n)
    if len(b) < n:
        raise EOFError
    return b


def say(sock, resp):
    frame(sock, json.dumps({"resp": resp}))


def message(sock, text, file=None, kind="text"):
    body = {"content": {"type": kind, "text": text}}
    if file:
        body["file"] = file
    i = add(True, body)
    say(sock, {"type": "newChatItems", "chatItems": [{"chatInfo": INFO, "chatItem": item(i, True, body)}]})


def control(sock):
    """What the case has it say, a line of core.do at a time."""
    seen = 0
    path = os.path.join(DIR, "core.do")
    while True:
        lines = open(path).read().splitlines() if os.path.exists(path) else []
        for line in lines[seen:]:
            do = json.loads(line)
            if do["do"] == "connect":
                db.execute("INSERT INTO contacts VALUES (3, 'paul')")
                say(sock, {"type": "contactConnected", "contact": {"contactId": 3, "profile": {"displayName": "paul"}, "activeConn": {"connId": 7}}})
            elif do["do"] == "message":
                message(sock, do["text"], do.get("file"), do.get("kind", "text"))
            elif do["do"] == "say":
                frame(sock, do["frame"])
            elif do["do"] == "die":
                os._exit(9)
        seen = len(lines)
        time.sleep(0.02)


def on_term(*_):
    note("SIGTERM")
    os._exit(0)


signal.signal(signal.SIGTERM, on_term)
listener = socket.socket()
listener.bind(("127.0.0.1", 0))
listener.listen(4)


def serve():
    while True:
        sock, _ = listener.accept()
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        f = sock.makefile("rb")
        head = b""
        while not head.endswith(b"\r\n\r\n"):
            head += exact(f, 1)
        lines = head.decode().split("\r\n")
        key = next(l.split(":", 1)[1].strip() for l in lines if l.lower().startswith("sec-websocket-key:"))
        note("dialed " + lines[0])
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        sock.sendall(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n".encode())
        threading.Thread(target=control, args=(sock,), daemon=True).start()
        try:
            while True:
                a, b = exact(f, 2)
                n = b & 127
                n = struct.unpack(">H", exact(f, 2))[0] if n == 126 else struct.unpack(">Q", exact(f, 8))[0] if n == 127 else n
                mask = exact(f, 4) if b & 128 else None
                body = exact(f, n)
                if mask is None:
                    note("AN UNMASKED FRAME")
                    continue
                body = bytes(c ^ mask[i % 4] for i, c in enumerate(body))
                if a & 15 == 8:
                    note("closed")
                    break
                if a & 15 != 1:
                    continue
                text = body.decode()
                note("asked " + text)
                v = json.loads(text)
                resp, after = answer(v["cmd"])
                frame(sock, json.dumps({"corrId": v["corrId"], "resp": resp}))
                for e in after:
                    say(sock, e)
        except EOFError:
            note("hung up")


def relays():
    """Through the runner's proxy, as SimpleX's file traffic goes: to a
    file server by name (its bytes come back as they went), and what it
    refuses."""
    port = int(sys.argv[sys.argv.index("--socks-proxy") + 1].split(":")[1])

    def to(kind, host, port_there, send=b""):
        s = socket.create_connection(("127.0.0.1", port), timeout=20)
        s.sendall(b"\x05\x01\x00")
        hello = s.recv(2)
        s.sendall(b"\x05\x01\x00" + kind + host + struct.pack(">H", port_there))
        said = s.recv(10)
        got = hashlib.sha256()
        n = 0
        if said[1:2] == b"\x00" and send:
            threading.Thread(target=s.sendall, args=(send,), daemon=True).start()
            while n < len(send):
                b = s.recv(65536)
                if not b:
                    break
                got.update(b)
                n += len(b)
        s.close()
        return f"{hello.hex()} {said.hex()} {n} back, {'the same' if got.digest() == hashlib.sha256(send).digest() else 'OTHERS'}"

    name = lambda h: bytes([len(h)]) + h
    note("relay name 443: " + to(b"\x03", name(b"xftp1.simplex.im"), 443, bytes(range(256)) * 2000))
    note("relay name 80: " + to(b"\x03", name(b"xftp1.simplex.im"), 80))
    note("relay address: " + to(b"\x01", socket.inet_aton("10.0.0.1"), 443))
    note("relay odd name: " + to(b"\x03", name(b"x/y"), 443))
    note("relays done")


if CASE == "relay":
    threading.Thread(target=relays, daemon=True).start()
threading.Thread(target=serve, daemon=True).start()
while True:
    signal.pause()
