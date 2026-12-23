// the test levers, and every internal call of a fragment's object
import { fix, on, join, call, agent, site } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), x = await h.person("xan@e2e.test");
  const f = on(h, "lev--ab2c"), n = f.n, g = on(h, "tgt--ab2c");
  for (const [r, v] of [[f, "members"], [g, "public"]]) { await h.tell(`create ${r.n}`, "POST", "/api/fragments", { key: a, body: { name: r.n, visibility: v } }); await r.ship("chat", a, { "app.mjs": fix("chat.mjs"), "fragment.json": fix("chat.json"), "applib/format.mjs": fix("format.mjs") }); await r.quiet(); }
  await join(h, f, a, b, "editor");
  const j = await agent(h, a, "juno"); await f.api("juno in", "PUT", `members/${j.id}`, { key: a, body: { role: "editor" } });
  await f.api("bob posts", "POST", "channels/chat", { key: b, body: { id: "b1", body: { text: "hi", z: 1, a: { d: 1, c: 2 } } } });
  await f.quiet();
  const lever = (op, more = {}, w = "") => h.tell(`lever ${op} ${w}`, "POST", "/api/test/fragment", { body: { fragment: n, op, ...more }, headers: { "x-fragment-test-secret": h.run.levers } });
  await lever(undefined); await lever("nope"); await lever(7);
  for (const op of ["fail-deliveries", "fail-outbox", "fail-triggers", "drop-effects", "fail-meter-acks", "fail-after-paid"]) { await lever(op); await lever(op, { times: 1 }); await lever(op, { times: "x" }); await lever(op, { times: 0 }); }
  for (const op of ["hold-advances", "hold-woke", "refuse-turns", "hold-rows", "hold-live"]) { await lever(op, { on: true }); await lever(op, { on: false }); await lever(op); }
  for (const op of ["hold-card", "hold-launch", "hold-install"]) { await lever(op); await lever(op, { on: true }); await lever(op, { on: false }); }
  for (const op of ["advance-held", "woke-held", "live-held", "turns", "forget-live", "forget-steps", "connectors", "cards", "repo", "ended", "forget-standing", "search-index", "facet-calls"]) await lever(op);
  await lever("connectors", { policy: { github: false } }); await lever("connectors", { policy: null }); await lever("connectors", { policy: 7 });
  await lever("repo", { repo: "someone/else" });
  for (const ms of [undefined, 0, -1, 1.5, 250, "x", null]) { await lever("unclaimed", { ms }, `${ms}`); await lever("age-live", { ms }, `${ms}`); await lever("ledger", { ms }, `${ms}`); await lever("age", { ms }, `${ms}`); await lever("age-outside", { ms }, `${ms}`); await lever("age-invites", { ms }, `${ms}`); }
  await lever("unclaimed"); await lever("ledger");
  for (const code of [undefined, 4000, 70000, "x"]) await lever("drop-live", { code }, `${code}`);
  await lever("facet-calls", { calls: 3 }); await lever("facet-calls", { calls: null });
  for (const grants of [undefined, {}, { ai: true }, { ai: { micros: 5 } }, [], "x"]) await lever("set-grants", { grants }, JSON.stringify(grants));
  await h.rows("grants set", n, "FRAGMENT", ["meta", "events", "records", "tree", "index_outbox", "meter_rows"]); await lever("forget-grants");
  for (const k of ["posted-kept", "posted-bytes"]) for (const v of [undefined, 2, 0, -1, "x"]) await lever(k, { n: v }, `${v}`);
  await lever("posted-kept"); await lever("posted-bytes");
  await lever("receipt-before"); await lever("receipt-before", { run: 1 }); await lever("host-failed"); await lever("host-failed", { bytes: 100 });
  await lever("woke-reset"); await lever("blessed-stale"); await lever("future-rows");
  await lever("legacy-member-kind"); await lever("legacy-member-kind", { principal: j.id }); await lever("legacy-member-kind", { principal: "nobody" });
  await lever("legacy-reach"); await lever("legacy-reach", { name: "OLD", value: "v", hosts: ["api.example.com", 7] });
  await lever("legacy-visibility"); await lever("legacy-visibility", { visibility: "wat" }); await lever("legacy-visibility", { visibility: "public" }); await lever("legacy-visibility", { visibility: "members" });
  await lever("legacy-schedule"); await lever("legacy-schedule", { schedule: 1 });
  await lever("legacy-wake"); await lever("legacy-wake", { principal: j.id }); await lever("legacy-wake", { principal: j.id, computer: "https://x" }); await lever("legacy-wake", { principal: j.id, computer: "computer:c1" });
  await lever("records"); await lever("records", { channel: "chat" }); await lever("records", { channel: "chat", principal: b.id });
  await lever("records", { channel: "chat", principal: b.id, records: [{ id: "f1", body: { text: "filled", b: 1, a: 2 } }, { id: "f2", body: { text: "two" } }] });
  await lever("records", { channel: "chat", principal: b.id, records: [{ id: "f1", body: { text: "again" } }] }); await lever("records", { channel: "nope", principal: b.id, records: [{ id: "f9", body: {} }] });
  await lever("records", { channel: "chat", principal: "x", records: [{ id: "f9", body: {} }] }); await lever("records", { channel: "chat", principal: b.id, records: [{ body: {} }] }); await lever("records", { channel: "chat", principal: b.id, records: [{ id: "bad id", body: {} }] });
  await lever("member"); await lever("member", { who: "zed@e2e.test" }); await lever("member", { who: "zed@e2e.test", role: "wat" }); await lever("member", { who: "zed@e2e.test", role: "viewer" }); await lever("member", { who: x.id, role: "viewer" }); await lever("member", { who: x.pubkey, role: "editor" }); await lever("member", { who: "??", role: "editor" });
  await f.api("members", "GET", "members", { key: a });
  await lever("code-builds"); await lever("cron-now"); await lever("age-blobs"); await lever("poll-now"); await lever("alarm");
  await lever("members"); await lever("members", { fill: 3 });
  await lever("forget-repo");
  await f.quiet(); await lever("meter-now"); await lever("meter-now", { sample: false, resend: true });
  await f.api("newest", "GET", "channels/chat?tail=5", { key: a }); await f.api("events", "GET", "events?tail=40", { key: a });

  const c = (w, path, body, to = n) => call(h, w, to, path, body);
  for (const to of [n, "none--ab2c"]) {
    const t = (w, p, body) => c(`${w} @${to}`, `/call/${p}`, body, to);
    await t("face", "face", {}); await t("life", "life", {}); await t("reach", "reach", {}); await t("visibility", "visibility", {}); await t("picture", "picture", {});
    for (const principal of [a.id, b.id, x.id, j.id, "anon:x", "nobody"]) await t(`whose ${principal.slice(0, 2)}`, "whose", { principal });
    for (const [w, who] of Object.entries({ ann: a, bob: b, xan: x })) for (const op of ["say", "list", "nope"]) await t(`target ${w} ${op}`, "target-check", { principal: who.id, op, query_only: op === "list", identity: null, acting_for: null });
    await t("target extra", "target-check", { principal: a.id, op: "say", query_only: true, identity: { id: b.id, kind: "person" }, acting_for: null });
    await t("door check", "door/check", { identity: j.id, door: "d", digest: "00", sig: "00" }); await t("door actor", "door/actor", { owner: a.id, door: "d", actor: j.id });
    await t("agent made", "agent-made", { person: a.id, agent: j.id }); await t("agent made, a stranger's", "agent-made", { person: x.id, agent: j.id });
    await t("invite none", "invite", { email: "none@e2e.test", identity: x.id, agents: [], yes: true }); await t("invite no", "invite", { email: "none@e2e.test", identity: x.id, agents: [], yes: false });
    await t("report", "delivery/report", { incarnation: "x", kind: "push", url: "http://x", sub: null, outcome: "failed", status: 500, error: "no" }); await t("report bad", "delivery/report", { incarnation: "x", kind: "wat", url: "http://x", sub: null, outcome: "failed", status: 500, error: "no" });
    await t("deliverable", "delivery/deliverable", { incarnation: "x", sub: 1 });
    await t("acked", "meter/acked", { seq: 999, batch: "b", metered: null, refused: null }); await t("acked refused", "meter/acked", { seq: 1, batch: "b", metered: null, refused: "no" });
    await t("routine", "move/routine", { key: "k", text: "do", chat: null });
    await t("files list", "files/list", { prefix: "" }); await t("files read", "files/read", { path: "fragment.json" }); await t("files stat", "files/stat", { path: "fragment.json" }); await t("files stat none", "files/stat", { path: "none" });
    await t("job advance", "job/advance", { run: 1, incarnation: "x" }); await t("job effect", "job/effect", {}); await t("job finish", "job/finish", {});
    for (const p of ["search/upsert", "search/delete", "search/query", "search/status", "test/keys", "test/fragment"]) await t(p, p, {});
  }
  // calls of a computer's and a door's kind
  for (const p of ["identity", "assign", "unassign", "hosted", "subscribe", "door-key", "door-ticket", "simplex-move", "private-chat", "nope"]) { await c(`computer/${p}, empty`, `computer/${p}`, {}); await c(`computer/${p}`, `computer/${p}`, { host: "c1", owner: a.id, z: 1, a: 2, computer: "c1", act: "closed", channel: "chat", url: "x" }); }
  await h.rows("tgt", g.n); 
  await c("invite again", "/call/wipe/membership", { principal: x.id, kind: "person" }); await c("wipe bob", "/call/wipe/membership", { principal: b.id, kind: "person" }); await c("wipe bob again", "/call/wipe/membership", { principal: b.id, kind: "person" }); await c("wipe owner", "/call/wipe/membership", { principal: a.id, kind: "person" });
  await c("wipe owned, another's", "/call/wipe/owned", { owner: x.id, agents: [] });
  await f.api("members after", "GET", "members", { key: a });
  await f.quiet(); await h.rows("lev", n);
  await c("wipe owned", "/call/wipe/owned", { owner: a.id, agents: [j.id] }); await c("wipe owned again", "/call/wipe/owned", { owner: a.id, agents: [j.id] });
  await f.api("gone", "GET", "", { key: a }); await h.rows("lev wiped", n);
};
