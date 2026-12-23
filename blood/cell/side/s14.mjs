// numbers from outside a u32, a usize (32 bits in the Wasm) or an i64 do not hold: limits, hops, a relayed record's `at`
import { fix, on, agent, socket } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), j = await agent(h, a, "juno");
  const f = on(h, "wide--ab2c"), made = await h.tell("create", "POST", "/api/fragments", { key: a, body: { name: f.n, visibility: "public" } });
  await f.ship("room", a, { "app.mjs": fix("heard.mjs"), "fragment.json": fix("heard.json") });
  await f.api("juno in", "PUT", `members/${j.id}`, { key: a, body: { role: "editor" } });
  const still = async () => { await f.quiet(); await h.until("no run open", async () => (await h.sql(f.n, "SELECT COUNT(*) AS n FROM runs WHERE status IN ('queued','running')"))[0].n === 0); };
  for (const i of [1, 2, 3]) { await f.api(`post ${i}`, "POST", "channels/chat", { key: a, body: { id: `m${i}`, body: { text: `${i}` } } }); await still(); }
  const wide = ["0", "1", "+2", "-0", "-1", "", "x", "1.5", " 1", "1e3", "4294967295", "4294967296", "5000000000", "9223372036854775807", "9223372036854775808", "18446744073709551615", "18446744073709551616"];
  for (const v of wide) {
    const q = encodeURIComponent(v);
    await f.api(`runs limit=${v}`, "GET", `runs?limit=${q}`, { key: a });
    for (const p of ["limit", "after", "before"]) await f.api(`chat ${p}=${v}`, "GET", `channels/chat?${p}=${q}`, { key: a });
    await f.site(`site's chat limit=${v}`, "GET", `__channels/chat?limit=${q}`);
    await f.api(`events limit=${v}`, "GET", `events?limit=${q}`, { key: a });
  }
  // the other numbers a caller names: a blob's size, a cursor of events, an id in a path, an id in a body
  const sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824", raw = (w, m, p, text) => f.api(w, m, p, { key: a, raw: true, body: Buffer.from(text), headers: { "content-type": "application/json" } });
  await f.api("comment", "POST", "comments", { key: a, body: { body: "one" } });
  for (const v of wide) {
    const q = encodeURIComponent(v);
    await f.api(`blob size=${v}`, "PUT", `blobs/${sha}?type=text/plain&size=${q}`, { key: a, body: Buffer.from("hello"), raw: true, unsigned: true });
    await f.api(`events after=${v}`, "GET", `events?after=${q}`, { key: a });
    for (const p of ["comments", "subscriptions"]) await f.api(`${p}/${v} removed`, "DELETE", `${p}/${q}`, { key: a });
    await f.api(`run ${v}`, "GET", `runs/${q}`, { key: a });
    if (/^-?[0-9.]+$/.test(v) && v !== "-0") { await raw(`reply to ${v}`, "POST", "comments", `{"body":"re","replyTo":${v}}`); await raw(`replay ${v}`, "POST", "replay", `{"run":${v}}`); }
  }
  for (const v of ["0", "-1", "3", "4294967296", "9223372036854775807", "9223372036854775808", "-9223372036854775808", "1.5", "1e2"]) {
    const s = await socket(h, `cursor ${v}`, f.n, { key: a }); if (s.refused) continue;
    for (const [k, c] of [["after", "chat"], ["last", "lobby"], ["last", "chat"]]) { s.send(`{"type":"subscribe","channel":"${c}","${k}":${v}}`); await new Promise((r) => setTimeout(r, 300)); }
    await s.end();
  }
  const token = made.json.inboxToken;
  for (const v of ["0", "3", "4", "-1", "x", "4294967295", "4294967296", "5000000000", "18446744073709551616"]) await f.api(`inbox hops=${v}`, "POST", "inbox", { headers: { "x-fragment-inbox-token": token, "x-fragment-hops": v }, body: { payload: { hops: v } } });
  await still(); await f.api("inbox read", "GET", "channels/inbox", { key: a });
  // the same hops where the inbox starts a run: past the most there may be it is blocked, and stays so replayed
  const g = on(h, "hops--ab2c"), its = await h.tell("create hops", "POST", "/api/fragments", { key: a, body: { name: g.n } });
  await g.ship("jobs", a, { "app.mjs": fix("jobs.mjs"), "fragment.json": JSON.stringify({ ...JSON.parse(fix("jobs.json")), triggers: [{ channel: "inbox", run: "ingest" }, { channel: "inbox", run: "parent" }] }) }); await g.quiet();
  for (const v of ["8", "9", "-1", "2147483648", "4294967294", "4294967295", "4294967296"]) {
    const r = await g.api(`inbox runs, hops=${v}`, "POST", "inbox", { headers: { "x-fragment-inbox-token": its.json.inboxToken, "x-fragment-hops": v }, body: { payload: { hops: v } } });
    await h.until("no run open", async () => (await h.sql(g.n, "SELECT COUNT(*) AS n FROM runs WHERE status IN ('queued','running')"))[0].n === 0);
    for (const id of r.json?.runs ?? []) { await g.api(`run of hops=${v}`, "GET", `runs/${id}`, { key: a }); await g.api(`replay of hops=${v}`, "POST", "replay", { key: a, body: { run: id } }); await h.until("no run open", async () => (await h.sql(g.n, "SELECT COUNT(*) AS n FROM runs WHERE status IN ('queued','running')"))[0].n === 0); await g.api(`replayed, hops=${v}`, "GET", `runs/${id}`, { key: a }); }
  }
  await g.quiet(); await h.note("depths", await h.sql(g.n, "SELECT id, op, status, depth FROM runs ORDER BY id"));
  // as the agent posts one its door never signed: refused by its time, or by the agent fragment there is not
  const now = 1000 * Math.floor(Date.now() / 1000), sig = "ab".repeat(64);
  for (const [w, at] of [["1", "1"], ["0", "0"], ["-1", "-1"], ["i64's least", "-9223372036854775808"], ["i64's most", "9223372036854775807"], ["past i64", "9223372036854775808"], ["a fraction", "1.5"], ["a day ago", `${now - 86400000}`], ["tomorrow", `${now + 86400000}`], ["now", `${now}`]])
    await f.api(`relayed at ${w}`, "POST", "channels/chat", { key: j, raw: true, body: Buffer.from(`{"id":"r1","body":{"text":"t","relayed":{"via":"telegram","for":"${a.id}","agent":"nobody--zz9z","at":${at},"sig":"${sig}"}}}`), headers: { "content-type": "application/json" } });
  await still(); await f.api("chat after", "GET", "channels/chat", { key: a }); await f.api("runs after", "GET", "runs", { key: a });
};
