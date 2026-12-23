"""code.storage with the host's own routes, and Workers AI with the OpenAI-compatible face."""
from sides import *


def codestorage():
    lever("seed", "app", keep="main")
    lever("describe", "app", "public", "app")
    lever("token", "app", ["git:read", "git:write", "repo:write"], keep="t")
    lever("token", "org", ["org:read"], keep="org")
    lever("token", "made", ["repo:write"], keep="mk")
    H = lambda n: lambda s: [("authorization", f"Bearer {s.v[n]}"), JSON]
    ask("codestorage", "GET", "/api/repos")
    ask("codestorage", "GET", "/api/repos", [("authorization", "Bearer no")])
    ask("codestorage", "GET", "/api/repos", H("t"))
    ask("codestorage", "GET", "/api/repos?limit=5", H("org"), keep=lambda s, r: s.v.update(repo=js(r)["repos"][0]["url"], rid=js(r)["repos"][0]["repo_id"]))
    ask("codestorage", "GET", "/api/repos?cursor=no", H("org"))
    ask("codestorage", "GET", lambda s: f"/api/repo-urls/{s.v['rid']}", H("org"), label="by id")
    ask("codestorage", "GET", "/api/repo-urls/no", H("org"))
    ask("codestorage", "POST", "/api/repos", H("mk"), D({"repo_name": "other"}))
    ask("codestorage", "POST", "/api/repos", H("mk"), D({"repo_name": "made"}))
    ask("codestorage", "POST", "/api/repos", H("mk"), "{}")
    ask("codestorage", "GET", "/api/repos?limit=1", H("org"))
    ask("codestorage", "GET", "/api/repos?limit=1&cursor=page-1", H("org"))
    r = lambda op: lambda s: f"/api/repos/{s.v['repo']}/{op}"
    get = lambda op, m="GET": ask("codestorage", m, r(op), H("t"), label=op)
    for op in ("branch", "branch?name=no", "files/metadata", "files/metadata?ref=no", "files/metadata?limit=2", "files/metadata?cursor=dir/c.bin", "file?path=a.txt", "file?path=dir/c.bin", "file?path=z/%C3%A9.txt", "file?path=no", "file?path=a.txt&ref=no", "commits", "commits?limit=1", "commits?ref=no", "nothing", "merge/preview?source_branch=main&target_branch=main", "merge/preview?source_branch=no&target_branch=main"):
        get(op)
    get("file?path=a.txt", "HEAD")
    ask("codestorage", "GET", r("file?path=dir/b.txt"), lambda s: [*H("t")(s), ("range", "bytes=1-2")], label="range")
    ask("codestorage", "GET", "/api/repos/no/branch", H("t"))
    ask("codestorage", "GET", r("branch"), label="no token")

    def pack(s, files, **meta):
        out, chunks = [], []
        for i, (p, data) in enumerate(files):
            out.append({"path": p, "operation": "delete" if data is None else "upsert", "content_id": f"c{i}", "mode": "100644"})
            if data is not None:
                chunks.append(D({"blob_chunk": {"content_id": f"c{i}", "data": base64.b64encode(data).decode(), "eof": True}}))
        m = {"target_branch": "main", "commit_message": "msg é", "author": {"name": "ann", "email": "a@x.test"}, "committer": {"name": "ann", "email": "a@x.test"}, "files": out, **meta}
        return "\n".join([D({"metadata": m}), *chunks]) + "\n"

    N = lambda s: [("authorization", f"Bearer {s.v['t']}"), ("content-type", "application/x-ndjson")]
    P = lambda b, l, **k: ask("codestorage", "POST", r("commit-pack"), N, b, label="pack " + l, **k)
    P("", "empty")
    P("{}", "no metadata")
    P(lambda s: pack(s, [("a.txt", b"new\n")], expected_target_sha="0" * 40), "stale")
    P(lambda s: pack(s, [("a.txt", b"new\n"), ("dir/b.txt", None), ("n/m.md", b"# x\n")], expected_target_sha=s.v["main"]), "ok", keep=into("tip", "commit", "commit_sha"))
    P(lambda s: pack(s, [("a.txt", b"new\n")]), "nothing")
    P(lambda s: pack(s, [(".git/x", b"new\n")]), "git path")
    P(lambda s: pack(s, [("../é\"x", b"new\n")]), "odd path")
    P(lambda s: pack(s, [("b", b"1")]).split("\n")[0], "no chunk")
    P(lambda s: pack(s, []) + D({"blob_chunk": {"content_id": 'q"é', "data": "", "eof": True}}), "stray chunk")
    P(lambda s: D({"metadata": {"target_branch": "main", "files": [{"path": "a", "operation": "upsert"}]}}), "no content_id")
    P(lambda s: pack(s, []) + "nope", "bad line")
    B = lambda op, b, l: ask("codestorage", "POST", r(op), H("t"), b, label=f"{op} {l}")
    B("branches/create", "{}", "none")
    B("branches/create", D({"base_ref": "no", "target_branch": "x"}), "no base")
    B("branches/create", lambda s: D({"base_ref": s.v["main"], "target_branch": "side"}), "side")
    B("branches/create", lambda s: D({"base_ref": s.v["main"], "target_branch": "side"}), "again")
    B("branches/create", D({"base_ref": "main", "target_branch": "eph", "target_is_ephemeral": True}), "ephemeral")
    P(lambda s: pack(s, [("side.txt", b"s\n")], target_branch="side"), "side")
    get("merge/preview?source_branch=side&target_branch=main")
    B("merge", "{}", "none")
    B("merge", D({"source_ref": "side", "target_branch": "main", "expected_target_sha": "1" * 40}), "stale")
    B("merge", D({"source_ref": "side", "target_branch": "main", "commit_message": "merge", "author": {"name": "bo", "email": "b@x.test"}}), "ok")
    B("merge", D({"source_ref": "side", "target_branch": "main"}), "again")
    P(lambda s: pack(s, [("a.txt", b"side\n")], target_branch="side"), "conflict side")
    P(lambda s: pack(s, [("a.txt", b"main\n")]), "conflict main")
    get("merge/preview?source_branch=side&target_branch=main")
    B("merge", D({"source_ref": "side", "target_branch": "main"}), "conflict")
    B("restore-commit", "{}", "none")
    B("restore-commit", lambda s: D({"metadata": {"target_branch": "main", "base_ref": s.v["main"], "expected_target_sha": "2" * 40}}), "stale")
    B("restore-commit", lambda s: D({"metadata": {"target_branch": "main", "base_ref": s.v["main"], "commit_message": "back", "author": {"name": "bo", "email": "b"}}}), "ok")
    B("restore-commit", lambda s: D({"metadata": {"target_branch": "main", "base_ref": "main"}}), "own tip")
    B("restore-commit", lambda s: D({"metadata": {"target_branch": "main", "base_ref": s.v["main"]}}), "same files")
    B("restore-commit", lambda s: D({"metadata": {"target_branch": "main", "base_ref": "side"}}), "no ancestor")
    B("restore-commit", lambda s: D({"target_branch": "main", "target_commit_sha": s.v["main"], "commit_message": "back", "author": {"name": "bo", "email": "b"}}), "flat")
    get("commits")
    get("files/metadata?limit=1000")
    lever("commit", "app", "main", "other hand")
    get("commits?limit=3")
    # the host's own routes
    for m, p, b in (("GET", "/api/fragments", ""), ("GET", "/api/f/app/status", ""), ("GET", "/api/f/no/status", ""), ("POST", "/api/f/app/refresh", ""), ("POST", "/api/f/app/deploy", ""), ("POST", "/api/f/app/deploy", ""), ("POST", "/api/f/no/deploy", ""), ("GET", "/api/f/app/files", ""), ("GET", "/api/f/app/search/status", ""), ("GET", "/api/nothing", "")):
        ask("codestorage", m, p, [JSON], b)
    lever("keep_blobs")
    big = b"blob " * 9
    sha = hashlib.sha256(big).hexdigest()
    pointer = f"version https://git-lfs.github.com/spec/v1\noid sha256:{sha}\nsize {len(big)}\n".encode()
    P(lambda s: pack(s, [("big.bin", pointer), ("small.txt", b"s")]), "a pointer")
    for m, p, b in (("GET", "status", b""), ("GET", "files", b""), ("PUT", "blobs/" + sha, big), ("PUT", "blobs/" + sha, b"other"), ("HEAD", "blobs/" + sha, b""), ("GET", "blobs/" + sha, b""), ("GET", "blobs/" + "0" * 64, b""), ("HEAD", "blobs/" + "0" * 64, b""), ("DELETE", "blobs/" + sha, b"")):
        ask("codestorage", m, "/api/f/app/" + p, [], b)
    ask("codestorage", "GET", "/api/f/no/status")
    ask("codestorage", "GET", "/api/f/no/files")
    lever("enable_search", "app")
    S = "/api/f/app/search/"
    up1 = {"source": "a.md", "revision": "r1", "title": "T é", "at": "2026-10-02T00:00:00Z", "fields": {"z": "1", "a": "2"}, "sections": [{"id": "1", "text": "one é"}, {"id": "2", "text": "two", "heading": "H", "context": ["c"], "location": {"from": 1, "to": 2}}]}
    bare = {"source": "b.md", "revision": "r1", "sections": [{"id": "1", "text": "x"}]}
    for b in ("{}", D(up1), D(up1), D({**up1, "revision": "r2", "replaces": "r0"}), D({**up1, "revision": "r2", "replaces": "r1"}), D(bare), D({**bare, "source": "c.md", "sections": []}), D({**bare, "source": ""}), D({**bare, "nope": 1}),
              D({**bare, "at": "soon"}), D({**bare, "sections": [{"id": "1", "text": ""}]}), D({**bare, "sections": [{"id": "1", "text": "a"}, {"id": "1", "text": "b"}]}), D({**bare, "fields": {"A b": "1"}}), "no"):
        ask("codestorage", "POST", S + "upsert", [JSON], b, label=b[:100])
    ask("codestorage", "GET", S + "status")
    ask("codestorage", "GET", S + "sources")
    ask("codestorage", "GET", S + "sources?limit=1")
    ask("codestorage", "GET", S + "sources?limit=0")
    ask("codestorage", "GET", S + "sources?after=a.md")
    ask("codestorage", "POST", S + "delete", [JSON], D({"source": "a.md"}))
    ask("codestorage", "POST", S + "delete", [JSON], "{}")
    ask("codestorage", "GET", S + "nothing")
    lever("c.search_index", "app")
    lever("c.search_levers", "app", 1, 1500)
    for b in (D({**bare, "source": "d.md"}), D({**bare, "source": "d.md"})):
        ask("codestorage", "POST", S + "upsert", [JSON], b, label="limited, then full")
    # the levers over it all
    get("commits?limit=1")
    lever("c.paths", "app", "main")
    lever("c.file_at", "app", "main", "z/é.txt")
    lever("c.file_at", "app", "main", "no")
    lever("c.file_at", "app", "no", "a.txt")
    lever("c.set_branch", "app", "old", lambda s: s.v["main"])
    get("branch?name=old")
    lever("c.delete_branch", "app", "old")
    get("branch?name=old")
    for name in ("c.fail_all", "c.fail_file_reads", "c.fail_commit_packs"):
        lever(name, 1)
        get("file?path=a.txt")
        P(lambda s: pack(s, [("w.txt", name.encode())]), name)
        lever(name, 0)
    lever("c.fail_file_read", "a.txt")
    get("file?path=a.txt")
    get("file?path=big.bin")
    lever("c.fail_file_read", None)
    lever("c.sabotage_commit_packs", 1)
    P(lambda s: pack(s, [("w.txt", b"1")]), "sabotaged")
    P(lambda s: pack(s, [("w.txt", b"2")]), "then not")
    lever("c.sabotage_commit_packs_after", 1, 1)
    for n in (b"3", b"4", b"5"):
        P(lambda s: pack(s, [("w.txt", n)]), "after one")
    lever("c.sabotage_commit_packs_with", 1, [["theirs.txt", "t"], ["w.txt", None]])
    P(lambda s: pack(s, [("w.txt", b"6")]), "with theirs")
    lever("c.land_before_next_commit", [["first.txt", "f"]])
    P(lambda s: pack(s, [("w.txt", b"7")]), "after another's")
    lever("c.drop_commit_answers", "app", 1)
    lever("c.fail_read_after_lost_answer", "a.txt")
    P(lambda s: pack(s, [("w.txt", b"8")]), "unanswered")
    get("file?path=a.txt")
    lever("c.fail_file_read", None)
    get("commits?limit=9")
    lever("c.commit_pack_count")
    lever("c.repo_requests", lambda s: s.v["repo"])
    lever("c.requests", lambda s: s.v["repo"], "GET file")
    lever("c.refresh_count")
    lever("c.advertise_upload_max", 50)
    ask("codestorage", "GET", "/api/fragments", label="advertised")
    ask("codestorage", "GET", "/api/fragments", [("x-fragment-agent", "a")], label="to an agent")
    lever("c.omit_store_part_bytes", 1)
    ask("codestorage", "GET", "/api/fragments", label="no part")
    ask("codestorage", "PUT", "/api/f/app/blobs/" + sha, [], b"x" * 60, label="too large")
    lever("c.fail_blob_puts", 1)
    ask("codestorage", "PUT", "/api/f/app/blobs/" + sha, [], big, label="failing")
    lever("c.blob", "app", sha)
    lever("c.corrupt_blob", sha, 1)
    ask("codestorage", "GET", "/api/f/app/blobs/" + sha, label="corrupt")
    ask("codestorage", "GET", "/api/f/app/blobs/" + sha, [("range", "bytes=3-9")], label="range")
    lever("c.view_only", "app", 1)
    lever("c.listing_lags", "app", 1)
    ask("codestorage", "GET", "/api/f/app/status", label="viewer")
    ask("codestorage", "GET", "/api/f/app/files", label="lags")
    lever("stage", "old.p1", "staged zip")
    lever("c.fail_stage_copies", 1, 1)
    Z = "/api/migrations/stages/old.p1/"
    for m, p, h in (("POST", "open", []), ("GET", "zip", []), ("GET", "zip", [("range", "bytes=0-3")]), ("GET", "zip", [("range", "bytes=4-99")]), ("POST", "copy", []), ("POST", "copy?into=app&offset=0&bytes=99", []), ("POST", "copy?into=app&offset=2&bytes=5", []),
                    ("POST", "copy?into=app&offset=0&bytes=3", []), ("POST", "copy?into=app&offset=0&bytes=3", []), ("GET", "nothing", [])):
        ask("codestorage", m, Z + p, h, label=str(h))
    ask("codestorage", "POST", "/api/migrations/stages/no/open")
    lever("c.stage_reads")
    lever("c.stage_copies")
    lever("c.refuse_repo_deletes", 1)
    ask("codestorage", "DELETE", lambda s: f"/api/repos/{s.v['repo']}", H("t"), label="refused")
    lever("c.refuse_repo_deletes", 0)
    lever("c.fail_repo_deletes", 1)
    ask("codestorage", "DELETE", lambda s: f"/api/repos/{s.v['repo']}", H("t"), label="failing")
    lever("c.repo_named_deleted", "app")
    ask("codestorage", "DELETE", lambda s: f"/api/repos/{s.v['repo']}", H("t"), label="repo")
    lever("c.repo_named_deleted", "app")
    ask("codestorage", "DELETE", lambda s: f"/api/repos/{s.v['repo']}", H("t"), label="repo again")


def workers_ai():
    run = lambda model, b, label="", h=(): ask("workersai", "POST", "/run/" + up.quote(model, safe="@/"), [JSON, *h], D(b) if not isinstance(b, str) else b, label=label or D(b)[:90])
    chat = lambda text, **k: {"messages": [{"role": "system", "content": "be brief"}, {"role": "user", "content": text}], **k}
    ask("workersai", "GET", "/nothing")
    ask("workersai", "GET", "/run/x")
    models = MODELS
    for m in models["chat"]:
        run(m, chat("hé 🦀"))
        run(m, chat("hi", stream=True), "stream")
        run(m, chat("hello there you", stream=True, max_tokens=1), "stream cut")
        run(m, chat("hi", tools=[{"type": "function", "function": {"name": "f", "parameters": {}}}]), "tools")
        run(m, {"messages": [{"role": "user", "content": [{"type": "text", "text": "see"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64," + base64.b64encode(b"\x89PNG\r\n\x1a\n123").decode()}}]}]}, "image")
        run(m, {"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "https://x.test/a.png"}}]}]}, "image url")
        run(m, "not json", "not json")
    c = models["chat"][0]
    for said in ("plain words", "", 'q"uote\n'):
        lever("say", said)
        run(c, chat("x"), "said")
        lever("say", said)
        run(c, chat("x", stream=True), "said, streamed")
    lever("break")
    run(c, chat("break", stream=True), "broken")
    lever("ai_fail", 429)
    run(c, chat("x"), "429")
    lever("ai_fail", 500)
    run(c, chat("x"), "500")
    lever("transcripts", 1)
    run(c, chat("say this and that", stream=True), "transcript")
    run(c, {"messages": [{"role": "user", "content": "do"}, {"role": "tool", "tool_call_id": "c", "content": "done é"}], "stream": True}, "after a tool")
    lever("transcripts", 0)
    for u in ("data:image/png;base64,%%", "data:image/png;base64,QUJD", 'data:te"xt/é;base64,QUJD', "data:image/png,x", 5):
        run(c, {"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": u}}]}]})
    for r in models["retired"]:
        run(r, chat("x"))
    for t in ("a", ["one two", "héllo wörld", ""], ["The quick brown fox " * 30], 5, []):
        run(models["embed"], {"text": t})
    for b in ({}, {"audio": "%%"}, {"audio": base64.b64encode(b"hello speech").decode()}, {"audio": base64.b64encode(bytes(range(256)) * 40).decode(), "language": "fr"}, {"audio": ""}, {"audio": base64.b64encode(b"x" * 1000003).decode()}):
        run(models["transcribe"], b, D(b)[:60])
    for b in ({}, {"prompt": "a cat"}, {"prompt": "a small cat"}, {"prompt": "a png"}):
        run(models["image"], b)
    for b in ({}, {"prompt": "small sea", "duration": 2}, {"prompt": "small sea", "duration": 5, "ratio": "2:1"}, {"prompt": "it fails", "duration": 5}, {"prompt": "small sea", "duration": 5}, {"prompt": "gone small", "duration": 5}, {"prompt": "a png", "duration": 5, "resolution": "720P"}, {"prompt": "long", "duration": 15}):
        run(models["video"], b)
    for i in range(6):
        ask("workersai", "GET", f"/video/{i}.mp4")

    def icon(b):
        """A PNG's bytes follow its compressor: its pixels are compared."""
        import io, PIL.Image
        def f(s):
            raw = s.ask("workersai", "POST", "/run/" + up.quote(models["icon"], safe="@/"), [JSON], D(b))
            head, body = raw.split(b"\r\n\r\n", 1)
            v = json.loads(body)
            if "image" in v:
                im = PIL.Image.open(io.BytesIO(base64.b64decode(v["image"])))
                v["image"] = [im.mode, im.size, hashlib.sha256(im.tobytes()).hexdigest()]
            return re.sub(rb"content-length: \d+", b"content-length: <n>", head) + b"\r\n\r\n" + D(v).encode()
        both(f"icon {D(b)}", f)
    for b in ({}, {"prompt": "The object: a cat"}, {"prompt": "x", "seed": 3, "width": 512, "height": 768}, {"prompt": "The object: a square tile. more", "seed": 9, "width": 256, "height": 256}, {"prompt": "x", "width": 100}):
        icon(b)
    qs = {"b": {"type": "noul", "question": "q"}, "a": {"type": "choice", "criteria": {"y": "yes", "x": "no"}}, "c": {"type": "score", "criteria": ["l", "m", "h"]}, "d": {"type": "odd"}}
    for m in models["decide"]:
        name = m.rsplit("/", 1)[1]
        url = lambda t, b: f"data:{t};base64," + base64.b64encode(b).decode()
        for b in ({"questions": qs}, {"state": {"z": 1, "a": "b é"}, "questions": qs}, {"state": "s", "questions": {}}, {"state": "s", "questions": {"b": qs["b"]}, "images": [url("image/png", b"\x89PNG\r\n\x1a\n1")]},
                  {"images": 5}, {"images": [5]}, {"images": ["https://x.test/a.png"]}, {"images": [url("text/plain", b"x")]}, {"images": ["data:image/png;base64,%%"]}, {"images": ["data:image/png;base64,QUJ"]}, {"images": [url("image/gif", b"GIF89a")]},
                  {"state": "s", "questions": {"b": qs["b"]}, "audio": [url("audio/wav", b"x" * 3000)]}, {"videos": [url("video/mp4", b"x" * 3000)]}, {"state": "word " * 200000, "questions": {}}):
            run(m, {"model": name, **b}, f"{name} {D(b)[:90]}")
        for b in ({}, {"model": "m", "state": {"z": 1, "a": "b é"}, "questions": qs}, {"state": "s", "questions": {}}, {"state": "s", "questions": {"b": qs["b"]}}, {"state": "s", "input": "s", "questions": {"a": qs["a"]}}):
            run(m, b)
        lever("decide", {"answers": {"z": 0.25, "a": 1e-7}})
        run(m, {"model": name, "state": "s", "questions": {"b": qs["b"]}}, "decided")
    # the OpenAI-compatible face
    O = "/v1/chat/completions"
    ask("workersai", "GET", O)
    ask("workersai", "POST", O, [JSON], D(chat("hi")))
    K = [("authorization", "Bearer k1"), JSON]
    lever("accept", "k1")
    ask("workersai", "POST", O, [("authorization", "Bearer k2")], D({**chat("hi"), "model": models["open"][0]}), label="wrong key")
    ask("workersai", "POST", O, K, D({**chat("hi"), "model": "no"}), label="no model")
    for m in models["open"]:
        for extra in ({}, {"stream": True}, {"stream": True, "stream_options": {"include_usage": True}}, {"stream": True, "max_tokens": 1}):
            ask("workersai", "POST", O, K, D({**chat("hi é"), "model": m, **extra}), label=f"{m} {extra}")
    ask("workersai", "POST", O, K, " " * (17 << 20), label="too large")
    lever("ai_fail", 503)
    ask("workersai", "POST", O, K, D({**chat("hi"), "model": models["open"][0]}), label="503")
    E = "/v1/embeddings"
    for b in ({"model": "no", "input": "x"}, {"model": models["open_embed"], "input": "x"}, {"model": models["open_embed"], "input": ["one two", "three"]}, {"model": models["open_embed"], "input": 5}):
        ask("workersai", "POST", E, K, D(b), label=D(b))
    part = lambda name, val, extra="": f'--b0\r\ncontent-disposition: form-data; name="{name}"{extra}\r\n\r\n{val}\r\n'
    M = [("authorization", "Bearer k1"), ("content-type", "multipart/form-data; boundary=b0")]
    A = "/v1/audio/transcriptions"
    audio = part("file", "sound of a voice", '; filename="a.webm"\r\ncontent-type: audio/webm')
    for fmt in (None, "json", "verbose_json", "text", "srt"):
        ask("workersai", "POST", A, M, part("model", models["open_transcribe"]) + (part("response_format", fmt) if fmt else "") + audio + "--b0--\r\n", label=str(fmt))
    ask("workersai", "POST", A, M, part("model", models["open_transcribe"]) + "--b0--\r\n", label="no file")
    ask("workersai", "POST", A, M, part("model", "no") + audio + "--b0--\r\n", label="no model")
    ask("workersai", "POST", A, K, "{}", label="no form")
    ask("workersai", "POST", A, M, "junk", label="junk")
    ask("workersai", "POST", "/v1/redirected", M, "junk")
    # the rest of its levers
    C = {**chat("hi"), "model": models["open"][0]}
    for face, heads, extra in (("/run/" + c, [JSON], {}), (O, K, {"model": models["open"][0]})):
        for stream in (False, True):
            lever("a.set_usage", 11, 5, 3)
            lever("a.tools", "f", {"z": 1, "a": "é"})
            ask("workersai", "POST", face, heads, D({**chat("hi", stream=stream), **extra}), label=f"tools {stream}")
            lever("a.narrated", "f", {"z": 1.0}, "Let me see.")
            ask("workersai", "POST", face, heads, D({**chat("hi", stream=stream), **extra}), label=f"narrated {stream}")
    lever("a.delay_next", 50)
    run(c, chat("slow"))
    lever("a.pass_next", 1)
    lever("ai_fail", 500)
    run(c, chat("passes"))
    run(c, chat("fails"))
    lever("say", "never said")
    lever("a.clear_script")
    run(c, chat("cleared"))
    lever("a.accept_key_for", models["open"][1], "k9")
    ask("workersai", "POST", O, K, D({**chat("hi"), "model": models["open"][1]}), label="another's key")
    ask("workersai", "POST", O, [("authorization", "Bearer k9")], D({**chat("hi"), "model": models["open"][1]}), label="its own key")
    lever("a.redirect_next", "https://x.test/v1/redirected")
    ask("workersai", "POST", A, M, part("model", models["open_transcribe"]) + audio + "--b0--\r\n", label="redirected")
    for p in ("a cat", "a small cat 12", ""):
        lever("a.image_size", p)
    for t in ("one two", "é"):
        lever("a.embedding", t, 7)
    lever("a.icon_subject", chat("x"))
    lever("chats")
