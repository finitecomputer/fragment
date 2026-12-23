"""Telegram, Slack, OpenRouter, mail, observability, the upstream and web push."""
from sides import *


def telegram():
    B = "/bot123:abc/"
    call = lambda m, b=None, q="": ask("telegram", "POST", B + m + q, [JSON], D(b) if b is not None else b"")
    ask("telegram", "GET", "/botno/getMe")
    ask("telegram", "GET", B + "getMe")
    call("getWebhookInfo")
    call("setWebhook", {"url": "https://x.test/h"})
    call("setWebhook", {"url": "https://x.test/h", "secret_token": "s", "allowed_updates": '["message","callback_query"]'})
    ask("telegram", "GET", B + "setWebhook?" + form(url="https://x.test/é", secret_token="s2", allowed_updates='["message"]'))
    call("getWebhookInfo")
    call("sendMessage", {"chat_id": 7, "text": "hé 🦀"})
    call("sendMessage", {"chat_id": 7, "text": "b", "reply_parameters": {"message_id": 3}, "reply_markup": {"inline_keyboard": [[{"text": "x", "callback_data": "d"}]]}})
    call("sendRichMessage", {"chat_id": 7, "rich_message": {"markdown": "**x**", "z": 1.0, "a": 2}, "reply_parameters": {"message_id": 3}})
    call("editMessageReplyMarkup", {"chat_id": 7, "message_id": 1})
    call("answerCallbackQuery", {"callback_query_id": "q", "text": "ok"})
    call("sendChatAction", {"chat_id": 7, "action": "typing"})
    call("setMyCommands", {"commands": [{"command": "a", "description": "b"}]})
    call("nothing")
    lever("file", "f1", "documents/f 1.txt", "body é")
    lever("too_big", "f2")
    for f in ("f1", "f2", "f3"):
        call("getFile", {"file_id": f})
    ask("telegram", "GET", "/file/bot123:abc/documents/f%201.txt")
    ask("telegram", "GET", "/file/bot123:abc/no")
    part = lambda name, val, extra="": f'--b0\r\ncontent-disposition: form-data; name="{name}"{extra}\r\n\r\n{val}\r\n'
    M = [("content-type", "multipart/form-data; boundary=b0")]
    ask("telegram", "POST", B + "sendDocument", M, part("chat_id", "7") + part("caption", "cap") + part("document", "bytes", '; filename="a.txt"\r\ncontent-type: text/plain') + "--b0--\r\n")
    ask("telegram", "POST", B + "sendPhoto", M, part("chat_id", "7") + "--b0--\r\n")
    ask("telegram", "POST", B + "sendVoice", [JSON], "{}")
    lever("t.file_asks", "f1")
    lever("t.downloads", "documents/f 1.txt")
    lever("t.as_before", ["message"])
    call("getWebhookInfo")
    lever("telegram")
    lever("updates")


def slack():
    H = [("authorization", "Bearer xoxb-1"), JSON]
    lever("person", "U1", "Ann É")
    lever("channel", "C1", "general", [{"ts": "3.1", "text": "c", "thread_ts": "1.1"}, {"ts": "1.1", "text": "a", "user": "U1"}])
    ask("slack", "GET", "/nothing")
    ask("slack", "GET", "/api/auth.test")
    for p in ("auth.test", "users.info?user=U1", "users.info?user=U2", "conversations.info?channel=C1", "conversations.info?channel=C2", "conversations.history?channel=C1", "conversations.history?channel=C2", "conversations.replies?channel=C1&ts=1.1", "conversations.replies?channel=C2&ts=1", "nothing"):
        ask("slack", "GET", "/api/" + p, H)
    ask("slack", "POST", "/api/chat.postMessage", H, D({"channel": "C1", "markdown_text": "hi", "thread_ts": "1.1"}))
    ask("slack", "POST", "/api/reactions.add", H, D({"channel": "C1", "timestamp": "1.1", "name": "eyes"}))
    ask("slack", "POST", "/api/reactions.remove", H, D({"channel": "C1", "timestamp": "1.1", "name": "eyes"}))
    lever("slack")
    lever("k.shapes", {"type": "x", "ts": "12.34", "z": 1, "a": 2})


def openrouter():
    go = lambda **k: "/auth?" + form(**{"callback_url": "https://x.test/cb?a=1", "code_challenge": CHALLENGE, "code_challenge_method": "S256", "state": "s", **k})
    ask("openrouter", "GET", "/auth")
    ask("openrouter", "GET", go(code_challenge_method="plain"))
    ask("openrouter", "GET", go(), keep=query_of("orc", "code"))
    ex = lambda s, **k: D({"code": s.v["orc"], "code_verifier": VERIFIER, "code_challenge_method": "S256", **k})
    X = "/api/v1/auth/keys"
    ask("openrouter", "POST", X, [JSON], lambda s: ex(s, code_challenge_method="x"), label="method")
    ask("openrouter", "POST", X, [JSON], lambda s: ex(s), keep=into("ork", "key"), label="ok")
    ask("openrouter", "POST", X, [JSON], lambda s: ex(s), label="used")
    lever("keys")
    B = lambda s: [("authorization", f"Bearer {s.v['ork']}"), JSON]
    ask("openrouter", "GET", "/api/v1/key", B)
    ask("openrouter", "GET", "/api/v1/key")
    ask("openrouter", "POST", "/api/v1/chat/completions", B, D({"model": "z-ai/glm-5.3", "messages": [{"role": "user", "content": "hé"}]}))
    ask("openrouter", "POST", "/api/v1/chat/completions", B, "not json", label="not json")
    lever("o.decline_next")
    ask("openrouter", "GET", go(state="d"), label="declined")
    lever("o.authorizations")
    lever("o.exchanges")
    ask("openrouter", "PUT", "/nope")


def mail():
    ask("mail", "GET", "/send")
    ask("mail", "POST", "/send", [JSON], D({"to": "a@x.test"}))
    ask("mail", "POST", "/send", [JSON], D({"to": "a@x.test", "from": {"email": "f@x.test", "name": "F"}, "subject": "s", "text": "t"}))
    ask("mail", "POST", "/send", [JSON], D({"to": "a@x.test", "from": "f@x.test", "subject": "s", "text": "t"}))
    lever("mail_fail", "E_RATE_LIMIT_EXCEEDED")
    ask("mail", "POST", "/send", [JSON], "{}")


def observability():
    P = "/accounts/acc1/workers/observability/telemetry/query"
    H = [("authorization", "Bearer key1"), JSON]
    ask("observability", "GET", P, H)
    ask("observability", "POST", P, [], "{}")
    for i, (who, ms) in enumerate((("a", 5), ("b", 50.5), ("a", 500))):
        lever("log", 1000 + i, {"who": who, "phase": {"phase": "x", "ms": ms}, "$workers.scriptName": "w", "z": None})
    q = lambda **k: D({"timeframe": {"from": 0, "to": 9999}, "parameters": k.pop("p", {}), **k})
    f = [{"key": "phase.ms", "operation": "gt", "value": 10}]
    count, uniq = [{"operator": "count", "alias": "n"}], [{"operator": "uniq", "key": "who", "alias": "u"}]
    for b in ("{}", q(), q(p={"calculations": count}), q(p={"calculations": uniq, "filters": f}), q(p={"calculations": count, "groupBys": [{"value": "who"}]}, limit=1),
              q(p={"calculations": uniq, "groupBys": [{"value": "$workers.scriptName"}]}), q(p={"calculations": [{"operator": "p99"}]}), q(p={"calculations": [{"operator": "uniq"}]}),
              q(view="events", p={"filters": [{"key": "phase.phase", "operation": "eq", "value": "x"}]}, limit=2), q(p={"calculations": count, "filters": [{"key": "who", "operation": "like", "value": "a"}]})):
        ask("observability", "POST", P, H, b, label=b[:90])
    lever("logs_fail", 503, "down")
    ask("observability", "POST", P, H, "{}", label="fails")
    lever("b.fail_next_events", 429, "slow down")
    ask("observability", "POST", P, H, q(p={"calculations": count}), label="counts still")
    ask("observability", "POST", P, H, q(view="events"), label="events fail")
    ask("observability", "POST", P, H, q(view="events"), label="events again")
    lever("asked")


def upstream():
    for p in ("/", "/a%20b?x=1&y=%C3%A9&x=2", "/echo-stream", "/echo-binary", "/redirect", "/x?e2e_status=503", "/x?e2e_usage=none"):
        ask("upstream", "GET", p, [("x-one", "1")])
        ask("upstream", "POST", p, [JSON, ("authorization", "Bearer k")], D({"model": "m", "messages": [], "z": 1.0, "a": 1e21}))
    for host, path in (("fal.run", "/fal-ai/flux-2/klein/9b"), ("api.firecrawl.dev", "/v2/scrape"), ("api.firecrawl.dev", "/v2/search"), ("api.firecrawl.dev", "/v2/crawl/1"), ("api.x.com", "/2/tweets/search/recent"), ("openrouter.ai", "/api/v1/key"), ("api.openai.com", "/v1/responses"), ("api.openai.com", "/v1/chat/completions"), ("api.anthropic.com", "/v1/messages"), ("other.test", "/z")):
        for stream in (False, True):
            ask("upstream", "POST", path, [("x-fragment-upstream-host", host), JSON], D({"model": "m", "stream": stream}), label=f"{host} {stream}")
        ask("upstream", "GET", path, [("x-fragment-upstream-host", host)], label=host)
    lever("seen")


def push_body(p256dh, auth, plain, contact, origin, seed):
    from cryptography.hazmat.primitives import hashes, serialization
    from cryptography.hazmat.primitives.asymmetric import ec, utils
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM
    from cryptography.hazmat.primitives.kdf.hkdf import HKDF
    point = lambda k: k.public_key().public_bytes(serialization.Encoding.X962, serialization.PublicFormat.UncompressedPoint)
    mine = ec.derive_private_key(seed, ec.SECP256R1())
    theirs = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), unb64u(p256dh))
    shared, salt = mine.exchange(ec.ECDH(), theirs), bytes(range(16))
    kdf = lambda n, s, info, ikm: HKDF(hashes.SHA256(), n, s, info).derive(ikm)
    ikm = kdf(32, unb64u(auth), b"WebPush: info\0" + unb64u(p256dh) + point(mine), shared)
    cek, nonce = kdf(16, salt, b"Content-Encoding: aes128gcm\0", ikm), kdf(12, salt, b"Content-Encoding: nonce\0", ikm)
    body = salt + struct.pack(">IB", 4096, 65) + point(mine) + AESGCM(cek).encrypt(nonce, plain + b"\x02" + b"\0" * 9, None)
    key = ec.derive_private_key(77, ec.SECP256R1())
    head = b64u(D({"typ": "JWT", "alg": "ES256"}).encode()) + "." + b64u(D({"aud": origin, "exp": int(time.time()) + 600, "sub": contact}).encode())
    r, s = utils.decode_dss_signature(key.sign(head.encode(), ec.ECDSA(hashes.SHA256())))
    return f"vapid t={head}.{b64u(r.to_bytes(32, 'big') + s.to_bytes(32, 'big'))}, k={b64u(point(key))}", body


def push():
    lever("subscribe", "one", 7, keep="sub1")
    ask("push", "GET", "/nothing")
    ask("push", "POST", "/notify", [JSON], D({"b": 1, "a": [1.5]}))
    ask("push", "POST", "/notify", [JSON], "no")

    def send(label, contact="mailto:ops@x.test", origin=None, plain=b'{"title":"h\xc3\xa9","n":1}', path="/push/one", spoil=False, enc="aes128gcm"):
        made = lambda s: push_body(*s.v["sub1"], plain, contact, origin or s.url["push"], 1234567)
        ask("push", "POST", path, lambda s: [("authorization", made(s)[0]), ("content-encoding", enc)], lambda s: made(s)[1][:-1] + b"x" if spoil else made(s)[1], label=label)

    send("ok")
    send("not json", plain=b"plain")
    send("contact", contact="mailto:ops@x.invalid")
    send("origin", origin="https://no.test")
    send("spoiled", spoil=True)
    send("encoding", enc="gzip")
    send("unknown", path="/push/two")
    ask("push", "POST", "/push/one", [("authorization", "vapid t=a.b.c, k=d")], b"x")
    ask("push", "POST", "/push/one")
    lever("push_fail", "one", 1)
    send("fails once")
    send("then takes it")
    lever("forget", "one")
    send("gone")
    lever("pushed", "one")
