// pushes, subscriptions, deliveries and their retries, comments
import { createHash } from "node:crypto";
import { fix, on, join, listener, site } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), x = await h.person("xan@e2e.test"), v = await h.person("vic@e2e.test");
  const f = on(h, "push--ab2c"), n = f.n, made = await h.tell("create", "POST", "/api/fragments", { key: a, body: { name: n } }), view = made.json.viewToken;
  await f.ship("media", a, { "app.mjs": fix("media.mjs"), "fragment.json": fix("media.json"), "site/index.html": "<h1>hi</h1>" }); await join(h, f, a, b, "editor"); await join(h, f, a, v, "viewer");
  const lever = (body) => h.tell(`lever ${body.op}`, "POST", "/api/test/fragment", { body: { fragment: n, ...body }, headers: { "x-fragment-test-secret": h.run.levers } });
  const sub = async (w, id, who, seed, o = {}) => { const s = await h.ctl({ do: "subscribe", id, seed }); return f.site(`sub ${w}`, "POST", `__push-sub?view=${view}`, { body: { who, endpoint: s.endpoint, p256dh: s.keys.p256dh, auth: s.keys.auth }, ...o }); };
  const k1 = await h.ask("GET", `http://${h.host(n)}/__push-key?view=${view}`), k2 = await h.ask("GET", `http://${h.host(n)}/__push-key?view=${view}`); h.note("vapid", [k1.status, k1.json.key.length, k1.text === k2.text]);
  await f.site("key, no link", "GET", "__push-key"); await f.site("key by post", "POST", `__push-key?view=${view}`, { body: {} });
  await sub("a", "a", "team", 3); await sub("a again", "a", "team2", 3); await sub("a back", "a", "team", 3); await sub("b", "b", "solo", 5);
  for (const body of [{}, { who: "x", endpoint: `${h.run.push}/push/z`, p256dh: "nope", auth: "nope" }, { who: "", endpoint: "x", p256dh: "x", auth: "x" }, { who: "x", endpoint: "http://10.0.0.1/x", p256dh: "x", auth: "x" }, { who: "x".repeat(300), endpoint: `${h.run.push}/push/z`, p256dh: "x", auth: "x" }]) await f.site("sub bad", "POST", `__push-sub?view=${view}`, { body });
  await sub("for bob", "forbob", b.id, 9); await sub("for bob by bob", "forbob", b.id, 9, { headers: { cookie: await site(h, b, n) } }); await sub("*", "star", "*", 10);
  await f.site("sub as text", "POST", `__push-sub?view=${view}`, { raw: true, body: "{}", headers: { "content-type": "text/plain" } });
  const settled = async (w) => { await h.until(`${w} delivered`, async () => (await h.sql(n, "SELECT (SELECT COUNT(*) FROM delivery_outbox) + (SELECT COUNT(*) FROM runs WHERE status NOT IN ('succeeded','held','failed')) AS n"))[0].n === 0, 30000); };
  const got = async (id, k) => { await h.until(`${id} has ${k}`, async () => (await h.ctl({ do: "received", id })).length >= k, 20000); h.note(`received ${id}`, await h.ctl({ do: "received", id })); };
  await f.op("notify", a, "notify_all", "n1", { title: "hello é" }); await got("a", 1); await got("b", 1); await f.op("replay", a, "notify_all", "n1", { title: "hello é" });
  await f.op("job", a, "announce", "j1", { who: "team", title: "team only" }); await got("a", 2); await settled("j1"); await got("b", 1);
  h.note("refused", await h.ctl({ do: "push_refused" }));
  await h.ctl({ do: "push_forget", id: "b" }); await f.op("second", a, "notify_all", "n2", { title: "second" }); await h.until("gone", async () => (await h.sql(n, "SELECT COUNT(*) AS n FROM records WHERE channel = 'events' AND body LIKE '%no longer%' OR kind = 'push.gone'"))[0].n > 0); await got("a", 3);
  await h.ctl({ do: "push_fail", id: "a", times: 2 }); await f.op("flaky", a, "notify_all", "n3", { title: "flaky" }); await got("a", 4);
  // subscriptions
  const l = await listener(), subs = (w, key, body) => f.api(`subscribe ${w}`, "POST", "subscriptions", { key, body });
  await subs("news", b, { channel: "news", url: `${l.url}/one` }); await subs("again", b, { channel: "news", url: `${l.url}/one` }); await subs("viewer", v, { channel: "uploads", url: `${l.url}/v` }); await subs("events", b, { channel: "events", url: `${l.url}/e` }); await subs("viewer's events", v, { channel: "events", url: `${l.url}/e` });
  for (const [w, key, body] of [["stranger", x, { channel: "news", url: `${l.url}/x` }], ["nobody", undefined, { channel: "news", url: `${l.url}/x` }], ["nowhere", a, { channel: "nope", url: `${l.url}/x` }], ["bad name", a, { channel: "A b", url: `${l.url}/x` }], ["no url", a, { channel: "news" }], ["scheme", a, { channel: "news", url: "ftp://example.com/x" }], ["long", a, { channel: "news", url: `${l.url}/${"x".repeat(1100)}` }], ["empty", a, {}]]) await subs(w, key, body);
  for (const key of [a, b, v, x, undefined]) await f.api("subscriptions", "GET", "subscriptions", { key });
  await f.op("headline", a, "headline", "h1", { text: "one" }); await f.api("post", "POST", "channels/uploads", { key: b, body: { id: "u1", body: { text: "up" } } });
  await h.until("two came", async () => l.got.filter((g) => /one|\/v/.test(g[1])).length >= 2);
  await lever({ op: "fail-deliveries", times: 1 }); await f.op("deferred", a, "headline", "h2", { text: "past a failed queue" }); await h.until("three came", async () => l.got.filter((g) => /one|\/v/.test(g[1])).length >= 3, 30000);
  l.answers.push(500, 503); await f.op("retried", a, "headline", "h3", { text: "retried" }); await h.until("came at last", async () => l.got.filter((g) => g[1] === "/one" && g[2] === 200 && g[6].includes("retried")).length >= 1, 40000);
  await settled("subs"); h.note("the receiver", l.got.filter((g) => g[1] !== "/e").sort((p, q) => (p[1] + p[6] + p[2] < q[1] + q[6] + q[2] ? -1 : 1)));
  const id = (await h.ask("GET", `/api/f/${n}/subscriptions`, { key: v })).json.subscriptions[0].id;
  await f.api("bob ends vic's", "DELETE", `subscriptions/${id}`, { key: b }); await f.api("vic ends", "DELETE", `subscriptions/${id}`, { key: v }); await f.api("vic ends again", "DELETE", `subscriptions/${id}`, { key: v }); await f.api("bad id", "DELETE", "subscriptions/x", { key: v });
  for (let i = 0; i < 33; i++) { const r = await h.ask("POST", `/api/f/${n}/subscriptions`, { key: a, body: { channel: "news", url: `${l.url}/m${i}` } }); if (r.status !== 200) { h.note("the most", [i, r.status, r.text]); break; } }
  await f.site("unsub", "POST", `__push-unsub?view=${view}`, { body: { endpoint: `${h.run.push}/push/a` } }); await f.site("unsub again", "POST", `__push-unsub?view=${view}`, { body: { endpoint: `${h.run.push}/push/a` } }); await f.site("unsub bad", "POST", `__push-unsub?view=${view}`, { body: {} });
  // standing: a member who goes takes theirs with them, and then everyone who is no member
  await sub("vic's", "vic", "member", 15, { headers: { cookie: await site(h, v, n) } }); h.note("pushes", await h.sql(n, "SELECT who, principal IS NULL AS open FROM push_subs ORDER BY 1, 2").catch((e) => String(e).slice(0, 80)));
  await f.api("vic goes", "DELETE", `members/${v.id}`, { key: a }); await f.op("to a member", a, "announce", "m2", { who: "member", title: "no one" }); await settled("m2");
  await f.api("bob goes", "DELETE", `members/${b.id}`, { key: a }); await f.api("subscriptions left", "GET", "subscriptions", { key: a });
  await f.api("members only", "PUT", "visibility", { key: a, body: { visibility: "members" } }); await f.op("to the link's", a, "announce", "m3", { who: "solo", title: "no one" }); await settled("m3");
  await f.api("runs", "GET", "runs", { key: a }); await f.quiet(); l.close();
  await h.rows("push", n, "FRAGMENT", ["seen_pushes"]);
  // comments
  const c = on(h, "notes--ab2c"); await h.tell("create notes", "POST", "/api/fragments", { key: a, body: { name: c.n } }); await c.ship("page", a, { "site/index.html": "<button id=go>Go</button>" }); await join(h, c, a, b, "editor"); await join(h, c, a, v, "viewer");
  const target = { path: "/", selector: "#go", tag: "button", text: "Go", html: "<button id=go>", width: 80, height: 30, viewport: 1280, atX: 500, atY: 500 }, say = (w, key, body) => c.api(`comment ${w}`, "POST", "comments", { key, body });
  await say("one", b, { text: "bigger", target }); await say("reply", a, { text: "why?", replyTo: 1 }); await say("viewer", v, { text: "I see", target: { path: "/x", selector: "p" } }); await say("reply to a reply", b, { text: "so", replyTo: 2 });
  for (const [w, key, body] of [["none", a, {}], ["no target", a, { text: "x" }], ["both", a, { text: "x", target, replyTo: 1 }], ["blank", a, { text: "  ", target }], ["long", a, { text: "l".repeat(20000), target }], ["bad reply", a, { text: "x", replyTo: 99 }], ["bad path", a, { text: "x", target: { path: "x", selector: "p" } }], ["extra", a, { text: "x", target: { ...target, z: 1 } }], ["at", a, { text: "x", target: { ...target, atX: 2000 } }], ["html", a, { text: "x", target: { ...target, html: "h".repeat(9000) } }], ["stranger", x, { text: "x", target }], ["nobody", undefined, { text: "x", target }], ["unicode", a, { text: "é\u0000😀\n", target }]]) await say(w, key, body);
  for (const key of [a, v, x, undefined]) await c.api("comments", "GET", "comments", { key });
  await c.api("resolve", "PUT", "comments/1", { key: v, body: { resolved: true } }); await c.api("resolve by editor", "PUT", "comments/1", { key: b, body: { resolved: true } }); await c.api("again", "PUT", "comments/1", { key: a, body: { resolved: true } }); await c.api("reopen", "PUT", "comments/1", { key: a, body: { resolved: false } }); await c.api("a reply resolved", "PUT", "comments/2", { key: a, body: { resolved: true } }); await c.api("none", "PUT", "comments/77", { key: a, body: { resolved: true } }); await c.api("bad", "PUT", "comments/x", { key: a, body: { resolved: true } });
  await c.api("delete another's", "DELETE", "comments/2", { key: v }); await c.api("delete own", "DELETE", "comments/3", { key: v }); await c.api("delete by the owner", "DELETE", "comments/1", { key: a }); await c.api("delete again", "DELETE", "comments/1", { key: a }); await c.api("left", "GET", "comments", { key: a });
  await c.api("wrong bytes", "PUT", `blobs/${createHash("sha256").update("other").digest("hex")}`, { key: a, body: Buffer.from("these"), raw: true, unsigned: true });
  await c.quiet(); await h.rows("notes", c.n);
};
