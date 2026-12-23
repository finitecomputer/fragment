// what lasts through a restart, and a name made again
import { fix, on, join, socket, listener } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test");
  const make = async (key) => { const f = on(h, "last--ab2c"); await h.tell("create", "POST", "/api/fragments", { key, body: { name: f.n } }); await f.ship("room", key, { "app.mjs": fix("chat.mjs"), "applib/format.mjs": fix("format.mjs"), "fragment.json": JSON.stringify({ ...JSON.parse(fix("chat.json")), channels: { ...JSON.parse(fix("chat.json")).channels, ...JSON.parse(fix("room.json")).channels } }) }); return f; };
  const f = await make(a), n = f.n; await join(h, f, a, b, "editor");
  const sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
  await f.api("blob", "PUT", `blobs/${sha}?type=text/plain&size=5`, { key: a, body: Buffer.from("hello"), raw: true, unsigned: true });
  await f.api("post", "POST", "channels/chat", { key: a, body: { id: "p1", body: { text: "one" } } }); await f.op("say", a, "say", "s1", { text: "said" });
  const l = await listener(); await f.api("subscribe", "POST", "subscriptions", { key: a, body: { channel: "chat", url: l.url + "/hook" } });
  await f.api("secret", "PUT", "secrets/K1", { key: a, body: { value: "v1", hosts: ["api.example.com"] } });
  const s1 = await socket(h, "before", n, { key: a }); s1.send({ type: "subscribe", channel: "chat", after: 0 }); await s1.until("record", 4000); await s1.end();
  await f.quiet(); const life = (await h.sql(n, "SELECT value FROM meta WHERE key = 'npub'"))[0].value;
  await h.ask("POST", `/__object?binding=FRAGMENT&name=${n}&path=/__abort`, { body: {} }); await new Promise((r) => setTimeout(r, 500));
  await f.api("read after", "GET", "channels/chat", { key: a }); await f.api("replay", "POST", "channels/chat", { key: a, body: { id: "p1", body: { text: "one" } } }); await f.op("say replayed", a, "say", "s1", { text: "said" }); await f.op("say new", a, "say", "s2", { text: "after" }); await f.op("list", a, "list", "l1", {});
  await f.api("status", "GET", "status", { key: a }); await f.api("members", "GET", "members", { key: a }); await f.api("secrets", "GET", "secrets", { key: a }); await f.api("files", "GET", "files", { key: a }); await f.site("page", "GET", "", {}); await f.site("blob", "GET", `__blob/${sha}`);
  await f.quiet(); await h.until("hooked", async () => l.got.length >= 3, 15000); h.note("hook", l.got.map((g) => [g[0], g[1], g[2], g[6]]));
  const s2 = await socket(h, "after", n, { key: a }); s2.send({ type: "subscribe", channel: "chat", after: 0 }); await s2.until("record", 4000);
  // deleted with a socket open and a delivery due, and made again
  await f.api("delete by bob", "DELETE", "", { key: b }); await f.api("delete", "DELETE", "", { key: a }); await s2.closed(5000); await s2.end();
  await f.api("gone", "GET", "status", { key: a }); await f.api("gone post", "POST", "channels/chat", { key: a, body: { id: "p1", body: {} } }); await f.site("gone page", "GET", ""); await f.api("delete again", "DELETE", "", { key: a });
  await new Promise((r) => setTimeout(r, 1500)); await h.rows("ended", n);
  await make(b); const now = (await h.sql(n, "SELECT value FROM meta WHERE key = 'npub'"))[0].value; h.note("another life", now !== life);
  await f.api("ann reads", "GET", "channels/chat", { key: a }); await f.api("bob reads", "GET", "channels/chat", { key: b }); await f.api("members", "GET", "members", { key: b }); await f.api("secrets", "GET", "secrets", { key: b }); await f.api("subs", "GET", "subscriptions", { key: b }); await f.site("blob gone", "GET", `__blob/${sha}`);
  await f.op("say in the new", b, "say", "s1", { text: "said" }); await f.quiet(); await f.api("events", "GET", "events", { key: b }); await h.rows("again", n); l.close();
};
