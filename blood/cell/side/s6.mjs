// files, commits, deploys, the site, blobs, storage tokens
import { createHash } from "node:crypto";
import { fix, on, join } from "./lib.mjs";
const sha = (b) => createHash("sha256").update(b).digest("hex");
const bytes = (n, k) => Buffer.from(Array.from({ length: n }, (_, i) => (i * 31 + (i >> 8) * k + k) & 255));
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), x = await h.person("xan@e2e.test"), v = await h.person("vic@e2e.test");
  const f = on(h, "files--ab2c"), n = f.n, made = await h.tell("create", "POST", "/api/fragments", { key: a, body: { name: n } });
  const repo = made.json.repo, view = made.json.viewToken;
  await join(h, f, a, b, "editor"); await join(h, f, a, v, "viewer");
  const write = (w, key, files, more = {}) => f.api(`write ${w}`, "POST", "files", { key, body: { files, ...more } });
  await write("two", a, [{ path: "site/index.html", text: "<h1>é</h1>" }, { path: "notes/a.md", base64: Buffer.from("# a\n").toString("base64") }], { message: "two files" });
  await write("again", a, [{ path: "notes/a.md", text: "# a\n" }], { message: "the same" });
  await write("keyed", a, [{ path: "notes/k.md", text: "k" }], { key: "once" });
  await write("keyed again", a, [{ path: "notes/k.md", text: "k2" }], { key: "once" });
  await write("no message", b, [{ path: "notes/b.md", text: "bob" }]);
  await write("delete", b, [{ path: "notes/b.md", delete: true }, { path: "none.md", delete: true }]);
  for (const [w, fs] of Object.entries({ none: [], escape: [{ path: "../x", text: "" }], slash: [{ path: "/x", text: "" }], git: [{ path: ".git/config", text: "" }], "no path": [{ text: "" }], "no text": [{ path: "x" }], "bad base64": [{ path: "x", base64: "**" }], both: [{ path: "x", base64: "aGk=", text: "hi" }], many: Array.from({ length: 101 }, (_, i) => ({ path: `m/${i}`, text: "" })), "pointer": [{ path: "p.bin", text: `version https://git-lfs.github.com/spec/v1\noid sha256:${"a".repeat(64)}\nsize 5\n` }], large: [{ path: "l", text: "l".repeat(6 << 20) }], dir: [{ path: "notes", text: "a file where a folder is" }], "case": [{ path: "NOTES/a.md", text: "x" }], "nul": [{ path: "a\u0000b", text: "x" }], long: [{ path: "p".repeat(600), text: "x" }], "same twice": [{ path: "d", text: "1" }, { path: "d", text: "2" }] })) await write(w, a, fs);
  await f.api("no files", "POST", "files", { key: a, body: {} });
  await write("viewer", v, [{ path: "x", text: "" }]); await write("stranger", x, [{ path: "x", text: "" }]); await write("nobody", undefined, [{ path: "x", text: "" }]);
  for (const key of [a, v, x, undefined]) { await f.api("files", "GET", "files", { key }); await f.api("file", "GET", "file?path=notes/a.md", { key }); }
  for (const p of ["file?path=none", "file", "file?path=../x", "file?path=site/index.html", "file?path=notes"]) await f.api(p, "GET", p, { key: a });
  await f.site("before a deploy", "GET", `?view=${view}`);
  await f.api("deploy", "POST", "deploy", { key: b, body: { note: "first" } }); await f.api("deploy again", "POST", "deploy", { key: a });
  await f.api("deploy bad", "POST", "deploy", { key: a, body: "{" }); await f.api("deploy viewer", "POST", "deploy", { key: v });
  for (const [m, p, o] of [["GET", ""], ["HEAD", ""], ["GET", "index.html"], ["GET", "none"], ["GET", "notes/a.md"], ["GET", "%2e%2e/x"], ["GET", "__sw.js"], ["GET", "__people"], ["GET", "__nothing"], ["GET", "favicon.ico"], ["POST", ""], ["GET", "", { "if-none-match": "x" }]]) await f.site(`${m} /${p}`, m, `${p}${p.includes("?") ? "&" : "?"}view=${view}`, { headers: o });
  await f.site("no link", "GET", ""); await f.site("wrong link", "GET", "?view=nope"); await f.site("signed", "GET", "", { key: v }); await f.site("a stranger", "GET", "", { key: x });
  const etag = (await h.ask("GET", `http://${h.host(n)}/?view=${view}`)).headers.etag; await f.site("304", "GET", `?view=${view}`, { headers: { "if-none-match": etag ?? "none" } });
  // the store moved by another
  const moved = await h.ctl({ do: "commit", repo, branch: "main", files: { "elsewhere.md": "from git", "site/index.html": "<h1>two</h1>", "site/app.js": "let a = 1;", "site/sub/index.html": "<p>sub</p>", "site/data.json": "{}", "site/a b.txt": "spaced" }, message: "from git" }); h.note("moved", moved);
  await f.api("before a refresh", "GET", "files", { key: a });
  await f.api("refresh main", "POST", "refresh", { key: a, body: { ref: "main" } }); await f.api("refresh", "POST", "refresh", { key: a }); await f.api("refresh nope", "POST", "refresh", { key: a, body: { ref: "nope" } }); await f.api("refresh viewer", "POST", "refresh", { key: v });
  await f.api("after", "GET", "files", { key: a }); await f.api("status", "GET", "status", { key: a });
  await f.api("deploy two", "POST", "deploy", { key: a });
  for (const p of ["", "app.js", "sub", "sub/", "data.json", "a%20b.txt", "sub/none"]) await f.site(`/${p}`, "GET", `${p}?view=${view}`);
  await f.site("range", "GET", `app.js?view=${view}`, { headers: { range: "bytes=2-4" } }); await f.site("bad range", "GET", `app.js?view=${view}`, { headers: { range: "bytes=99-" } });
  // the store's refusals
  await h.ctl({ do: "cs_land_before_next_commit", files: { "raced.md": "another's" } }); await write("raced", a, [{ path: "notes/r.md", text: "mine" }]);
  await h.ctl({ do: "cs_drop_commit_answers", repo, n: 1 }); await write("answer lost", a, [{ path: "notes/lost.md", text: "kept" }]);
  await h.ctl({ do: "cs_fail_all", on: true }); await write("store down", a, [{ path: "notes/d.md", text: "x" }]); await f.api("deploy down", "POST", "deploy", { key: a }); await f.api("refresh down", "POST", "refresh", { key: a }); await f.api("file down", "GET", "file?path=elsewhere.md", { key: a }); await h.ctl({ do: "cs_fail_all", on: false });
  await f.api("files after", "GET", "files", { key: a });
  // storage tokens
  for (const [w, key, q] of [["owner", a, ""], ["editor", b, ""], ["viewer", v, ""], ["viewer reads", v, "?access=read"], ["read", a, "?access=read"], ["bad", a, "?access=x"], ["stranger", x, ""]]) { const r = await h.ask("GET", `/api/f/${n}/storage-token${q}`, { key }); h.note(`token ${w}`, [r.status, r.json?.token ? { ...r.json, token: "<token>" } : r.text]); }
  // blobs
  const big = bytes(3 * 1024 * 1024 + 17, 1), small = bytes(2000, 5), put = (w, key, id, body, headers = {}) => f.api(`put blob ${w}`, "PUT", `blobs/${id}`, { key, body, raw: true, headers });
  await put("big", a, sha(big), big); await put("again", b, sha(big), big); await put("wrong", a, sha("other"), small); await put("typed", a, sha(small), small, { "content-type": "image/png" }); await put("html", a, sha("<b>"), Buffer.from("<b>"), { "content-type": "text/html" });
  await put("viewer", v, sha("v"), Buffer.from("v")); await put("nobody", undefined, sha("v"), Buffer.from("v")); await put("not a hash", a, "nope", Buffer.from("v")); await put("empty", a, sha(""), Buffer.alloc(0)); await put("past", a, sha(bytes(9 << 20, 3)), bytes(9 << 20, 3));
  for (const [w, m, id, key, headers] of [["big", "HEAD", sha(big), a], ["small", "GET", sha(small), v], ["none", "GET", "0".repeat(64), a], ["stranger", "GET", sha(small), x], ["range", "GET", sha(big), a, { range: "bytes=10-19" }], ["tail", "GET", sha(big), a, { range: "bytes=-5" }], ["same", "GET", sha(small), a, { "if-none-match": `"${sha(small)}"` }]]) { await f.api(`blob ${w}`, m, `blobs/${id}`, { key, headers }); await f.site(`site blob ${w}`, m, `__blob/${id}`, { key, headers }); }
  await f.site("site html blob", "GET", `__blob/${sha("<b>")}`, { key: a }); await f.site("site blob by link", "GET", `__blob/${sha(small)}?view=${view}`); await f.site("blob by post", "POST", `__blob/${sha(small)}`, { key: a, body: {} });
  const pointer = `version https://git-lfs.github.com/spec/v1\noid sha256:${sha(big)}\nsize ${big.length}\n`;
  h.note("pointer", await h.ctl({ do: "commit", repo, branch: "main", files: { "site/clip.bin": pointer }, message: "a pointer" })); await f.api("refresh pointer", "POST", "refresh", { key: a }); await f.api("deploy pointer", "POST", "deploy", { key: a }); await f.api("files with a blob", "GET", "files", { key: a });
  for (const range of ["bytes=10-19", "bytes=-5", "bytes=3145740-", "bytes=9999999-"]) await f.site(`clip ${range}`, "GET", `clip.bin?view=${view}`, { headers: { range } });
  const whole = await h.ask("GET", `http://${h.host(n)}/clip.bin?view=${view}`); h.note("whole clip", [whole.status, sha(whole.bytes), whole.headers["content-type"], whole.headers.etag]);
  await write("the pointer goes", a, [{ path: "site/clip.bin", delete: true }]); await f.api("deploy without", "POST", "deploy", { key: a });
  const lever = (body) => h.tell(`lever ${body.op}`, "POST", "/api/test/fragment", { body: { fragment: n, ...body }, headers: { "x-fragment-test-secret": h.run.levers } });
  await lever({ op: "age-blobs" }); await h.until("collected", async () => (await h.sql(n, "SELECT COUNT(*) AS n FROM records WHERE channel = 'events' AND body LIKE '%collected%'"))[0].n > 0, 20000); await f.api("collected", "HEAD", `blobs/${sha(big)}`, { key: a }); await f.api("kept", "HEAD", `blobs/${sha(small)}`, { key: a });
  await f.api("events", "GET", "events?tail=200", { key: a });
  await f.quiet(); await h.rows("files", n);
  // an app's files
  const e = on(h, "appfiles--ab2c"); await h.tell("create appfiles", "POST", "/api/fragments", { key: a, body: { name: e.n } }); await e.ship("app", a, { "app.mjs": fix("files.mjs"), "fragment.json": fix("files.json"), "whoami.txt": "main's" });
  await e.op("add", a, "add_note", "n1", { slug: "one", text: "one" }); await e.op("read", a, "read", "q", { path: "notes/one.md" }); await e.op("pair", a, "pair", "p1", { a: "A" }); await e.op("list", a, "list", "q", { prefix: "" }); await e.op("list pair", a, "list", "q", { prefix: "pair/" }); await e.op("stat", a, "stat", "q", { path: "pair/b.bin" }); await e.op("stat none", a, "stat", "q", { path: "none" }); await e.op("bytes", a, "bytes", "q", { path: "pair/b.bin" }); await e.op("bad path", a, "bad_path", "b", {}); await e.op("drop", a, "drop_note", "d1", { slug: "one" }); await e.op("read gone", a, "read", "q", { path: "notes/one.md" }); await e.op("who", a, "whoami", "q", {});
  for (const [op, id, input] of [["append", "j1", { line: "one" }], ["append", "j2", { line: "two" }], ["stale", "j3", { expect: "0".repeat(40) }], ["sneaky", "j4", {}]]) { const r = await e.op(op, a, op, id, input); const run = r.json?.result?.run ?? r.json?.run; h.note("run named", run ? "yes" : r.text); await h.until(`${op} ends`, async () => (await h.sql(e.n, "SELECT COUNT(*) AS n FROM runs WHERE status NOT IN ('succeeded','held','failed')"))[0].n === 0, 30000); }
  h.note("loop", await h.ctl({ do: "commit", repo: (await h.ask("GET", `/api/f/${e.n}/status`, { key: a })).json.repo, branch: "main", files: { "loop/0.txt": "0" }, message: "loop" })); await e.api("refresh loop", "POST", "refresh", { key: a });
  await h.until("loops", async () => (await h.sql(e.n, "SELECT COUNT(*) AS n FROM runs WHERE op = 'again' AND status = 'succeeded'"))[0].n >= 2, 30000);
  await e.api("runs", "GET", "runs", { key: a }); await e.quiet(); await h.rows("appfiles", e.n);
};
