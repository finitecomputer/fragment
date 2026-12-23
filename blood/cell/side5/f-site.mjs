// Fragments' own origins, as a browser opens them: the owner, a member, a
// stranger and no one, pages, files, the release's data, calls and ranges.
import { Town, shell, T, PLATFORM, answered } from "./people.mjs";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const t = await Town.made(rust, blood, { ...JSON.parse(process.env.VARS ?? "{}") });
t.objects = () => null;
const at = (name) => `https://${name}.fragment.test`;
/// A page opened as a browser does: each redirect a step.
const walk = async (what, as, url, o = {}) => {
  let r;
  for (let i = 0; i < 8; i++) { r = await t.go(`${what}${i ? `, on to ${i}` : ""}`, "GET", url, { as, page: true, quiet: 60, ...o }); const to = r.head("location"); if (![301, 302, 303, 307].includes(r.status) || !to) break; if (/workos\.test/.test(to)) break; url = new URL(to, url).href; }
  return r;
};
try {
  for (const [n, k] of [["ann", "01"], ["bob", "02"], ["cat", "04"]]) await t.person(n, k.repeat(32));
  await t.agent("bot", "bob", "05".repeat(32));
  const page = await t.create("ann", "page", { template: "blank", title: "A <Page> & more" }), todo = await t.create("ann", "todo", { template: "todo" }), doc = await t.create("ann", "doc", { template: "doc" }), brain = await t.create("ann", "brain", { template: "brain" }), chat = await t.create("ann", "chat", { template: "chat" });
  await t.at(T + 60_000);
  const write = (what, files, more = {}) => t.api(`write, ${what}`, "ann", "POST", `/api/f/${page.name}/files`, { files, key: what, ...more }, { quiet: 500 });
  const big = Buffer.alloc(70_000, "big <b> ").toString();
  await write("a site", [
    { path: "fragment.json", text: JSON.stringify({ meta: { title: "Said \"here\"", description: "d & e", image: "assets/pic.png" }, immutable: ["assets/**"], channels: { log: { read: "public", post: "editor" }, inner: { read: "viewer", post: "editor" } } }) },
    { path: "site/index.html", text: "<!doctype html><html><head><title>x</title></head><body>Hi é</body></html>" }, { path: "site/about.html", text: "<h1>About</h1>" }, { path: "site/sub/index.html", text: "<p>sub</p>" },
    { path: "site/assets/app.js", text: "console.log(1)" }, { path: "site/assets/pic.png", base64: Buffer.from("PNGPNG").toString("base64") }, { path: "site/style.css", text: "b{}" }, { path: "site/big.txt", text: big }, { path: "site/data.json", text: "{}" }, { path: "notes/one.md", text: "# One" }, { path: "notes/two words.md", text: "# Two" },
    { path: "app.mjs", text: "export class App { constructor(ctx, env) { this.ctx = ctx; this.env = env; } async fetch(req) { const u = new URL(req.url); if (u.pathname === '/api/hi') return new Response(JSON.stringify({ m: req.method, url: req.url, who: req.headers.get('x-fragment-principal'), role: req.headers.get('x-fragment-role'), cookie: req.headers.get('cookie'), auth: req.headers.get('authorization'), body: await req.text() }), { headers: { 'content-type': 'application/json', 'set-cookie': 'a=b', 'x-mine': '1', 'content-security-policy': 'default-src *' } }); if (u.pathname === '/api/boom') throw new Error('boom'); if (u.pathname === '/api/away') return Response.redirect('https://evil.test/', 302); if (u.pathname === '/api/files') return new Response(JSON.stringify(await this.env.FILES.list(''))); return new Response('app none', { status: 404 }); } }" },
  ]);
  await t.api("deploy", "ann", "POST", `/api/f/${page.name}/deploy`, {}, { quiet: 900 });
  await t.api("status", "ann", "GET", `/api/f/${page.name}/status`);
  const stat = JSON.parse((await t.api("files", "ann", "GET", `/api/f/${page.name}/files`)).body);
  await t.api("invite bob", "ann", "POST", `/api/f/${page.name}/invites`, { email: "bob@x.test", role: "editor" }, { quiet: 250 }); await t.api("bob accepts", "bob", "POST", `/api/invites/${page.name}/accept`, {}, { quiet: 250 });
  for (const v of ["public", "link", "members"]) {
    await t.api(`page is ${v}`, "ann", "PUT", `/api/f/${page.name}/visibility`, { visibility: v }, { quiet: 250 });
    for (const as of ["ann", "bob", "cat", undefined]) {
      const w = `${v}, ${as ?? "no one"}`;
      await walk(`page ${w}`, as, `${at(page.name)}/`);
      for (const p of ["/about", "/about.html", "/sub", "/sub/", "/assets/app.js", "/assets/pic.png", "/style.css", "/big.txt", "/data.json", "/none", "/none.html", "/favicon.ico", "/robots.txt", "/__fragment.css", "/__fragment.js", "/__files", "/__files?json", "/__file?path=notes/one.md", "/__file?path=notes/two%20words.md", "/__file?path=app.mjs", "/__file?path=fragment.json", "/__file?path=../x", "/__file", "/__members", "/__people?id=" + t.who.ann.id, "/__channel/log", "/__channel/inner", "/__channel/none", "/__channel/log/newest", "/__channel/log?limit=x", "/__schedules", "/__door", "/__preview.svg", "/__icon", "/__sw.js", "/__watch", "/__push-key", "/__nope", "/__blob/" + "0".repeat(64), "/__blob/x", "/api/hi?x=1", "/api/boom", "/api/away", "/api/files", "//x", "/%2e%2e/x", "/a%2Fb", "/.git/config", "/%ff"]) await t.go(`${w} ${p}`, "GET", at(page.name) + p, { as, quiet: 15, bytes: /png|ff/.test(p) });
      for (const [m, p, h, b] of [["HEAD", "/", {}], ["HEAD", "/big.txt", {}], ["HEAD", "/__file?path=notes/one.md", {}], ["POST", "/api/hi", { "content-type": "text/plain", cookie: "z=1", authorization: "Bearer x", "x-fragment-role": "owner", "x-fragment-principal": "me" }, "said"], ["PUT", "/index.html", {}, "x"], ["DELETE", "/none", {}], ["OPTIONS", "/api/hi", {}], ["POST", "/__op/x", { "content-type": "application/json" }, "{}"], ["POST", "/__op/x", {}, "{}"], ["GET", "/__op/x", {}], ["POST", "/__search", { "content-type": "application/json" }, `{"q":"one"}`], ["POST", "/__search", {}, "{}"], ["POST", "/__push-sub", { "content-type": "application/json" }, `{"endpoint":"https://push.test/1","keys":{}}`], ["POST", "/__push-unsub", {}, "{}"], ["PUT", "/__secrets/KEY", { "content-type": "application/json" }, `{"value":"tok-SECRET-1","hosts":["a.test"]}`], ["PUT", "/__secrets/KEY", {}, "{}"], ["POST", "/__door", { "content-type": "application/json" }, "{}"], ["POST", "/__channel/log", {}, "{}"], ["POST", "/__blob/" + "0".repeat(64), {}, "x"], ["PUT", "/__blob/" + "0".repeat(64), {}, "x"], ["GET", "/worker.js", { "service-worker": "script" }], ["GET", "/__sw.js", { "service-worker": "script" }]])
        if (v === "members" || !p.includes("__secrets")) await t.go(`${w} ${m} ${p} ${Object.keys(h).join()}`, m, at(page.name) + p, { as, headers: { origin: at(page.name), "sec-fetch-site": "same-origin", ...h }, body: v === "members" ? b : b?.replace("https://push", "http://push"), quiet: 25 });
      await t.go(`${w} the platform's API there`, "GET", `${at(page.name)}/api/version`, { as }); await t.go(`${w} in a frame`, "GET", `${at(page.name)}/`, { as, headers: { accept: "text/html", "sec-fetch-mode": "navigate", "sec-fetch-dest": "iframe", "sec-fetch-site": "cross-site" } });
    }
    const link = `${at(page.name)}/about?view=${page.viewToken}&x=1`;
    await walk(`${v}, by its link`, `linked-${v}`, link); await t.go(`${v}, by its link, a fetch`, "GET", link, {}); await t.go(`${v}, by a wrong link`, "GET", `${at(page.name)}/about?view=nope`, {}); await t.go(`${v}, linked, on`, "GET", `${at(page.name)}/__files`, { as: `linked-${v}` }); await t.go(`${v}, linked, asks an op`, "POST", `${at(page.name)}/__op/x`, { as: `linked-${v}`, headers: { "content-type": "application/json", origin: at(page.name), "sec-fetch-site": "same-origin" }, body: "{}" });
  }
  // what a browser has already
  for (const p of ["/", "/about", "/assets/app.js", "/style.css", "/big.txt", "/__sw.js", "/__file?path=notes/one.md"]) { const r = await t.go(`again ${p}, first`, "GET", at(page.name) + p, { as: "ann" }); const tag = r.head("etag"); for (const h of [{ "if-none-match": tag ?? "x" }, { "if-none-match": `W/${tag}, "z"` }, { "if-none-match": "*" }, { range: "bytes=1-3" }, { range: "bytes=-2" }, { range: "bytes=99999999-" }, { "accept-encoding": "br" }]) await t.go(`again ${p} ${JSON.stringify(h).slice(0, 30)}`, "GET", at(page.name) + p, { as: "ann", headers: h, bytes: true }); }
  const list = JSON.parse((await t.go("its files", "GET", `${at(page.name)}/__files`, { as: "ann", headers: { accept: "application/json" } })).body), commit = stat.files.find((f) => f.path === "notes/one.md")?.lastCommitSha;
  console.log("commit", commit, JSON.stringify(list).slice(0, 400));
  for (const v of [commit, "0".repeat(40), "xyz", ""]) for (const m of ["GET", "HEAD"]) await t.go(`file at ${v}, ${m}`, m, `${at(page.name)}/__file?path=notes/one.md&v=${v}`, { as: "ann" });
  await t.go("file at its version, again", "GET", `${at(page.name)}/__file?path=notes/one.md&v=${commit}`, { as: "ann", headers: { "if-none-match": `"${commit}"` } });
  await write("a change", [{ path: "notes/one.md", text: "# One, again" }, { path: "site/index.html", text: "<!doctype html><html><head></head><body>Two</body></html>" }]); await walk("the page, changed", "ann", `${at(page.name)}/`); await t.go("file at its old version", "GET", `${at(page.name)}/__file?path=notes/one.md&v=${commit}`, { as: "ann" });
  await write("no page", [{ path: "site/index.html", delete: true }]); await walk("the page, gone", "ann", `${at(page.name)}/`); await walk("the page, gone, a stranger", "cat", `${at(page.name)}/`);
  await write("the files view", [{ path: "fragment.json", text: JSON.stringify({ meta: { title: "F" }, files: { page: true, home: "notes/one.md" } }) }]); await walk("the files view", "ann", `${at(page.name)}/`); await t.go("its list", "GET", `${at(page.name)}/__files`, { as: "ann" });
  // the release's templates
  for (const f of [todo, doc, brain, chat]) for (const as of ["ann", "cat", undefined]) {
    const r = await walk(`${f.name} ${as ?? "no one"}`, as, `${at(f.name)}/`);
    const seen = [...r.body.matchAll(/(?:src|href)="([^"#]+)"/g)].map((m) => m[1]).filter((u) => !/^(https?:|data:|mailto:)/.test(u));
    for (const u of [...new Set(seen)].slice(0, 30)) { const a = await t.go(`${f.name} ${as ?? "no one"} ${u}`, "GET", new URL(u, `${at(f.name)}/`).href, { as, quiet: 15 }); const e = a.head("etag"); if (e && as === "ann") await t.go(`${f.name} ${u}, had`, "GET", new URL(u, `${at(f.name)}/`).href, { as, headers: { "if-none-match": e } }); }
    for (const p of ["/__files", "/__members", "/README.md", "/app.mjs", "/fragment.json", "/__file?path=README.md", "/__file?path=app.mjs", "/__channel/chat", "/none", "/favicon.ico", "/__door"]) await t.go(`${f.name} ${as ?? "no one"} ${p}`, "GET", at(f.name) + p, { as, quiet: 15 });
    for (const m of ["HEAD", "POST"]) await t.go(`${f.name} ${as ?? "no one"} ${m} /`, m, `${at(f.name)}/`, { as, body: m === "POST" ? "x" : undefined, headers: { origin: at(f.name) } });
  }
  await t.api("delete page", "ann", "DELETE", `/api/f/${page.name}`, undefined, { quiet: 400 }); await walk("the page, deleted", "ann", `${at(page.name)}/`); await t.go("no fragment", "GET", "https://nope--k3f9.fragment.test/", { as: "ann", page: true }); await t.go("no name", "GET", "https://nope.fragment.test/", { as: "ann", page: true });
  for (const f of [todo, page]) await t.held(`the end: ${f.name}`, "FRAGMENT", f.name);
} finally { console.log("a secret seen in", t.leaks ?? "no answer or log"); await t.done(); }
