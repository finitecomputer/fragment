// grants, reads, watching, link visitors' sockets and pages, held upgrades, life after a restart, a name made again
import { fix, on, join, chat, socket, site, agent } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), x = await h.person("xan@e2e.test"), v = await h.person("vic@e2e.test");
  const list = await socket(h, "ann's list", "", { abs: "/api/fragments/watch", key: a });
  const f = on(h, "main--ab2c"), n = f.n, t = await chat(h, "tgt--ab2c", b);
  const made = await h.tell("create", "POST", "/api/fragments", { key: a, body: { name: n, title: undefined } }), view = made.json.viewToken;
  await f.ship("chat", a, { "app.mjs": fix("chat.mjs"), "fragment.json": fix("chat.json"), "applib/format.mjs": fix("format.mjs"), "site/index.html": "<!doctype html><title>t</title><h1>x</h1>", "site/a/index.html": "<p>a</p>", "notes/one.md": "# one\n\nwords\n" });
  await join(h, f, a, b, "editor"); await join(h, f, a, v, "viewer"); await f.quiet();
  // grants
  const grant = (w, key, target, op) => f.api(`grant ${w}`, "PUT", "grants", { key, body: { target, op } });
  await grant("ann", a, t.n, "say"); await grant("ann list", a, t.n, "list"); await grant("again", a, t.n, "say"); await grant("bob", b, t.n, "say"); await grant("none", a, "none--ab2c", "say"); await grant("no op", a, t.n, "nope"); await grant("itself", a, n, "say"); await grant("bad", a, "x", "say"); await grant("bad op", a, t.n, "A B");
  await f.api("grant extra", "PUT", "grants", { key: a, body: { target: t.n, op: "say", more: 1 } });
  for (const key of [a, b, v, x, undefined]) await f.api("grants", "GET", "grants", { key });
  await f.api("ungrant bob", "DELETE", `grants/${t.n}/say`, { key: b }); await f.api("ungrant", "DELETE", `grants/${t.n}/say`, { key: a }); await f.api("ungrant again", "DELETE", `grants/${t.n}/say`, { key: a }); await f.api("ungrant bad", "DELETE", `grants/x/say`, { key: a });
  // reads
  for (const key of [a, b, v, x, undefined]) for (const op of ["list", "say", "nope"]) await f.api(`read ${op}`, "POST", `reads/${op}`, { key, body: { input: {} } });
  await f.api("read no body", "POST", "reads/list", { key: a }); await f.api("read bad", "POST", "reads/list", { key: a, body: { id: "x", input: {} } }); await f.api("read text", "POST", "reads/list", { key: a, body: "x" });
  // watching main
  const w1 = await socket(h, "watch ann", n, { path: "__watch", key: a }), w2 = await socket(h, "watch xan", n, { path: "__watch", key: x }), w3 = await socket(h, "watch by link", n, { path: `__watch?view=${view}`, host: true });
  await f.site("watch no socket", "GET", `__watch?view=${view}`);
  await f.api("write", "POST", "files", { key: a, body: { message: "m", files: [{ path: "notes/two.md", text: "two" }] } });
  await w1.until?.("ref", 3000);
  await f.api("vic out", "DELETE", `members/${v.id}`, { key: a });
  // the link's visitor
  const s = (w, p, o) => f.site(`link ${w}`, "GET", p, o), V = `view=${view}`, bob = await site(h, b, n);
  await f.api("post", "POST", "channels/chat", { key: a, body: { id: "p1", body: { text: "one" } } });
  for (const [who, headers] of [["nobody", {}], ["bob", { cookie: bob }]]) for (const p of [`?${V}`, "", `a/?${V}`, `a?${V}`, `__members?${V}`, "__members", `__people?${V}`, `__channel/chat?${V}`, "__channel/chat", `__channel/chat?${V}&after=0&limit=1`, `__channel/nope?${V}`, `__channel/chat/newest?${V}`, `__search?${V}&q=words`, `__files?${V}`, `__file?${V}&path=notes/one.md`, `__file?${V}&path=none`, `__secrets?${V}`, `__schedules?${V}`, `__comments?${V}&path=notes/one.md`, `__preview?${V}`, `__preview.png?${V}`, `__icon?${V}`, `__signin?${V}`, `__add?${V}`, `__door?${V}`, `__embed?${V}`]) await s(`${who} ${p.replace(view, "V")}`, p, { headers });
  const l1 = await socket(h, "live by link", n, { path: `__live?view=${view}`, host: true }), l2 = await socket(h, "live bob", n, { path: "__live", cookie: bob, host: true }), l3 = await socket(h, "live bob, another's page", n, { path: "__live", cookie: bob, host: true, origin: "http://evil.example" }), l4 = await socket(h, "live, a bad link", n, { path: "__live?view=0000", host: true });
  for (const l of [l1, l2]) if (!l.refused) { l.send({ type: "subscribe", channel: "chat", after: 0 }); await l.until("record", 4000); }
  await f.api("post 2", "POST", "channels/chat", { key: b, body: { id: "p2", body: { text: "two", b: { z: 1, a: 2 } } } });
  for (const l of [l1, l2]) if (!l.refused) await l.until("record", 4000);
  await f.api("rotate", "POST", "rotate", { key: a, body: {} }); await new Promise((r) => setTimeout(r, 800));
  await f.api("bob out", "DELETE", `members/${b.id}`, { key: a }); await new Promise((r) => setTimeout(r, 800));
  for (const l of [l1, l2, w1, w3]) if (!l.refused) await l.end();
  await s("old link", `?${V}`); await s("old link live", `__members?${V}`);
  await f.api("events", "GET", "events", { key: a }); await f.quiet(); await h.rows("before", n);
  if (!list.refused) { await new Promise((r) => setTimeout(r, 1500)); await list.end((g) => [...new Set(g.map((x) => x.replace(/"(at|version|seen|seq|updatedAt|lastAt|cursor)":\d+/g, '"$1":0')))].sort()); }
  // a held upgrade: who it is was asked before a member was put out
  const lever = (op, more = {}) => h.tell(`lever ${op}`, "POST", "/api/test/fragment", { body: { fragment: n, op, ...more }, headers: { "x-fragment-test-secret": h.run.levers } });
  await join(h, f, a, v, "viewer"); await lever("hold-live", { on: true }); const late = socket(h, "vic, held", n, { key: v });
  await h.until("held", async () => (await h.ask("POST", "/api/test/fragment", { body: { fragment: n, op: "live-held" }, headers: { "x-fragment-test-secret": h.run.levers } })).json?.held, 10000);
  await f.api("vic out", "DELETE", `members/${v.id}`, { key: a }); await lever("hold-live", { on: false }); const ws = await late; if (!ws.refused) { await ws.closed(3000); await ws.end(); }
};
