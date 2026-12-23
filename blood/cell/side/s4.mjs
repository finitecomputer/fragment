// live pages: hello, records, changes, presence, queries, closes
import { fix, on, chat, socket, join } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), x = await h.person("xan@e2e.test");
  const f = await chat(h, "live--ab2c", a), n = f.n;
  const lever = (body) => h.tell(`lever ${body.op}`, "POST", "/api/test/fragment", { body: { fragment: n, ...body }, headers: { "x-fragment-test-secret": h.run.levers } });
  await f.op("before", a, "say", "l1", { text: "before" });
  const s = await socket(h, "visitor", n); await s.until("hello");
  s.send({ type: "subscribe", channel: "room", after: 0 }); await s.until("subscribed");
  await f.op("live", a, "say", "l2", { text: "live one" }); await s.until("changed");
  s.send({ type: "subscribe", channel: "staff", after: 0 }); await s.until("error");
  s.send({ type: "subscribe", channel: "none", after: 0 }); await s.until("error");
  s.send({ type: "ping" }); await s.until("pong");
  for (const x of [{ type: "subscribe", after: 0 }, { type: "subscribe", channel: "room" }, { type: "subscribe", channel: "room", after: 0, last: 5 }, { type: "unsubscribe" }, { type: "shout" }, {}, "[]", "nope", { type: "ping", more: 1 }, { type: "query", id: "x" }, { type: "subscribe", channel: "room", after: -1 }, { type: "subscribe", channel: "room", last: 0 }, { type: "subscribe", channel: "room", last: 1e9 }, { type: "subscribe", channel: "room", after: 1.5 }]) { s.send(x); s.send({ type: "ping" }); await s.until("pong"); }
  s.send(JSON.stringify({ type: "query", id: "big", op: "count", input: "x".repeat(70000) })); await new Promise((r) => setTimeout(r, 300));
  s.send({ type: "ping" }); await s.until("pong");
  await s.end();
  await f.op("away", a, "say", "l3", { text: "while away" });
  let v = await socket(h, "resumed", n); v.send({ type: "subscribe", channel: "room", after: 2 }); await v.until("subscribed");
  await lever({ op: "forget-live" });
  await f.op("after waking", a, "say", "l3b", { text: "after waking" }); await v.until("record");
  const raised = JSON.parse(fix("chat.json")); raised.channels.room.read = "viewer"; raised.channels.staff.post = "editor";
  await f.ship("raised", a, { "fragment.json": JSON.stringify(raised) });
  await f.op("viewers", a, "say", "l3c", { text: "for viewers now" });
  v.send({ type: "ping" }); await v.closed(); await v.end();
  v = await socket(h, "raised", n); await v.until("hello"); v.send({ type: "subscribe", channel: "room", after: 4 }); await v.until("error");
  await f.ship("lowered", a, { "fragment.json": fix("chat.json").replace(`"staff": { "read": "editor" }`, `"staff": { "read": "editor", "post": "editor" }`) });
  v.send({ type: "ping" }); await v.closed(); await v.end();
  v = await socket(h, "lowered", n); await v.until("hello"); v.send({ type: "subscribe", channel: "room", after: 4 }); await v.until("subscribed");
  // members: a draft, a record, a role that changes, a member let go
  await join(h, f, a, b, "editor");
  const m = await socket(h, "editor", n, { key: b }); await m.until("hello"); m.send({ type: "subscribe", channel: "staff", after: 0 }); await m.until("subscribed");
  await f.api("draft", "PUT", "channels/staff/draft", { key: a, body: { turn: "t1", text: "writing" } });
  await f.op("note", a, "note", "k1", { text: "for editors" }); await m.until("record");
  m.send({ type: "query", id: "q", op: "backstage", input: {} }); await m.until("result");
  await lever({ op: "age-live", ms: 3600000 }); m.send({ type: "ping" }); await m.until("pong");
  await f.api("bob a viewer", "PUT", `members/${b.id}`, { key: a, body: { role: "viewer" } }); await m.closed(); await m.end();
  const m2 = await socket(h, "viewer", n, { key: b }); await m2.until("hello"); m2.send({ type: "query", id: "q", op: "backstage", input: {} }); await m2.until("result");
  await f.api("bob gone", "DELETE", `members/${b.id}`, { key: a }); await m2.closed(); await m2.end();
  // presence
  const c = await socket(h, "owner", n, { key: a }); await c.until("hello");
  c.send({ type: "presence", data: { name: "owner", z: 1, a: 2 } }); await v.until("presence"); await c.until("presence");
  const d = await socket(h, "later", n); await d.until("hello");
  c.send({ type: "presence", data: "x".repeat(2046) }); await d.until("presence");
  c.send({ type: "presence", data: "x".repeat(2047) }); await c.until("error");
  c.send({ type: "presence" }); await new Promise((r) => setTimeout(r, 200)); c.send({ type: "ping" }); await c.until("pong");
  await c.end(); await new Promise((r) => setTimeout(r, 300)); await d.end();
  v.send({ type: "unsubscribe", channel: "room" }); v.send({ type: "ping" }); await v.until("pong");
  await f.op("after unsubscribe", a, "say", "l4", { text: "after unsubscribe" }); await v.until("changed");
  // queries
  const ask = async (s, id, op, input) => { s.send({ type: "query", id, op, input }); return s.until("result"); };
  await ask(v, "who", "whoami", {}); await ask(v, "staff", "backstage", {}); await ask(v, "act", "say", { text: "no" }); await ask(v, "not an id!", "count", {}); await ask(v, "unknown", "no_such", {}); await ask(v, "m", "measure", { nope: 1 });
  await f.op("refill", a, "say", "r1", { text: "change" });
  for (let i = 0; i <= 16; i++) await ask(v, `n${i}`, "count", {});
  await f.op("refill 2", a, "say", "r2", { text: "change" }); await ask(v, "after", "count", {});
  await f.api("link only", "PUT", "visibility", { key: a, body: { visibility: "link" } }); await v.closed(); await v.end();
  await socket(h, "nobody", n); await socket(h, "stranger", n, { key: x });
  const st = JSON.parse((await h.ask("GET", `/api/f/${n}/status`, { key: a })).text);
  const l = await socket(h, "by link", n, { path: `__live?view=${st.viewToken}` }); await l.until("hello"); await l.end();
  await socket(h, "wrong link", n, { path: `__live?view=${"0".repeat(24)}` });
  await f.api("public", "PUT", "visibility", { key: a, body: { visibility: "public" } });
  const tabs = `fragment_anon=${"cd".repeat(32)}`, held = [];
  for (let i = 0; i < 60; i++) { const t = await socket(h, `tab ${i}`, n, { cookie: tabs }); if (t.refused) break; await t.until("hello"); held.push(t); }
  h.note("tabs", held.length); for (const t of held) t.drop();
  await f.api("socket as http", "GET", "/f/" + n + "/__live");
  const w = await socket(h, "watch", n, { path: "__watch" }); if (!w.refused) { await f.ship("watched", a, { "site/index.html": "<p>new</p>" }); await new Promise((r) => setTimeout(r, 500)); await w.end(); }
  // a page of backlog
  const p = await chat(h, "pages--ab2c", a);
  for (let i = 0; i < 6; i++) await h.ask("POST", `/api/f/${p.n}/ops/bulk`, { key: a, body: { id: `small-${i}`, input: { n: 64, size: 16 } } });
  for (let i = 0; i < 20; i++) await h.ask("POST", `/api/f/${p.n}/ops/bulk`, { key: a, body: { id: `big-${i}`, input: { n: 1, size: 61440 } } });
  const g = await socket(h, "pages", p.n), seen = [], ends = []; await g.until("hello"); let after = 0;
  for (let i = 0; i < 60; i++) { g.send({ type: "subscribe", channel: "room", after }); const e = await g.until("subscribed"); ends.push(e); if (!e?.more) break; after = e.next; }
  await p.op("after pages", a, "say", "z", { text: "live" }); await g.until("record"); g.send({ type: "subscribe", channel: "room", last: 5 }); await g.until("subscribed");
  h.note("pages", ends); await g.end((got) => got.map((x) => { const j = JSON.parse(x); return j.type === "record" ? [j.seq, x.length] : x; }));
  for (const q of ["after=0", "after=0&limit=1000", "after=300&limit=256", "after=380&limit=256", "before=100&limit=5", "before=1000000&limit=256", "before=1&limit=5", "after=5&before=9", "limit=0", "limit=x", "after=x", "after=-1", "", "limit=3", "after=99999"]) { const r = await h.ask("GET", `/api/f/${p.n}/channels/room?${q}`, { key: a }); h.note(`page ${q}`, r.json?.records ? { status: r.status, len: r.text.length, seqs: r.json.records.map((x) => x.seq).join(), rest: { ...r.json, records: 0 }, keys: r.text.slice(0, 200) } : [r.status, r.text]); }
  await f.quiet(); await h.rows("live", n);
};
