// The move through the router: the mover's calls, a stage's bytes, a
// person's answers, staff's acts and the levers, on both.
import { Town, shell, T, PLATFORM, answered } from "./people.mjs";
import { Key } from "./nostr.mjs";
import { createHash } from "node:crypto";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const sha = (b) => createHash("sha256").update(b).digest("hex");
const mover = new Key("07".repeat(32)), op = new Key("08".repeat(32));
const t = await Town.made(rust, blood, { FRAGMENT_MIGRATIONS_MOVER: mover.npub, FRAGMENT_OPERATORS: op.npub, ...JSON.parse(process.env.VARS ?? "{}") });
t.who.mover = { key: mover }; t.who.op = { key: op };
const wid = (email) => `user_${Buffer.from(email).toString("hex").slice(0, 20)}`;
const SECRET = "tok-SECRET-9f3a";
let pic = () => new Response("PNG", { headers: { "content-type": "image/png; charset=x" } });
t.vendors = (c) => (c.to === "https://pics.test" ? pic() : null);
t.objects = (c) => (c.to.startsWith("COMPUTER") ? answered({}) : null);
const m = (what, method, p, body, o = {}) => t.signed(what, o.who ?? "mover", method, `/api/migrations/mover${p}`, body, { quiet: 80, ...o });
const lever = (what, body) => t.go(`lever, ${what}`, "POST", "/api/test/migrations", { headers: { "x-fragment-test-secret": "side-test-secret-0123456789abcdef0123456789" }, body: typeof body === "string" ? body : JSON.stringify(body), quiet: 80 });
const agent = (old, o = {}) => ({ name: `Old ${old}`, old, picture_url: `https://pics.test/${old}.png`, sizes: { cache: 1, history: 2, work: 3, move: 4, total: 5 }, has: { telegram: true, openrouter: true, nostr: true }, brains: [], ...o });
try {
  for (const [n, k] of [["ann", "01"], ["bob", "02"]]) await t.person(n, k.repeat(32));
  const ada = await t.create("ann", "ada", { template: "agent", title: "Ada" });
  console.log("agent", ada);
  const adaId = (await t.agent("ada", "ann", "03".repeat(32))).id;
  await t.sql("REGISTRY", "registry", `INSERT INTO agent_fragments (identity, fragment) VALUES ('${adaId}', '${ada.name}')`);
  for (const [w, o] of [["by ann", { who: "ann" }], ["signed for another body", { hash: "0".repeat(64) }]]) await m(`mailbox, ${w}`, "GET", "/mailbox", undefined, o);
  await t.go("mailbox, unsigned", "GET", "/api/migrations/mover/mailbox", {});
  for (const [meth, p] of [["GET", "/nothing"], ["POST", "/mailbox"], ["GET", ""], ["PUT", "/agents/a1/report"], ["POST", "/agents/a b/report"], ["POST", "/agents/a%20b/report"], ["POST", "/stages/x"]]) await m(`${meth} ${p}`, meth, p, meth === "GET" ? undefined : "{}");
  await t.signed("no such", "mover", "GET", "/api/migrations", undefined); await t.signed("no such, more", "mover", "GET", "/api/migrations/x/y", undefined);
  await m("mailbox, none", "GET", "/mailbox");
  await m("roster, not JSON", "PUT", "/roster", "{"); await m("roster, not utf-8", "PUT", "/roster", Buffer.from([0x22, 0xff, 0x22]));
  await m("roster", "PUT", "/roster", { snapshot: "one", observed_ms: 5, people: [{ workos_id: wid("ann@x.test"), email: "ann@x.test", agents: [agent("a1"), agent("a2", { picture_url: null }), agent("a3")] }] });
  // the person's side
  const offers = (what, as, method, p = "", body, o) => t.api(`offers, ${what}`, as, method, `/api/migrations/offers${p}`, body, { quiet: 120, ...o });
  await t.go("offers, signed out", "GET", "/api/migrations/offers", {});
  await offers("ann's, unopened", "ann", "GET"); await offers("bob's", "bob", "GET"); await offers("bob opens", "bob", "POST", "", {});
  await t.api("notices, ann's", "ann", "GET", "/api/notices"); await t.api("notices, bob's", "bob", "GET", "/api/notices");
  await offers("ann opens", "ann", "POST"); await offers("ann opens again", "ann", "POST"); await offers("ann's", "ann", "GET");
  await t.go("/move", "GET", "/move", { as: "ann", page: true });
  await t.signed("offers, an agent's", "ada", "GET", "/api/migrations/offers");
  await offers("later", "ann", "POST", "/a2/later"); await offers("never", "ann", "POST", "/a2/never"); await offers("ask again", "ann", "POST", "/a2/ask-again"); await offers("bob's later", "bob", "POST", "/a1/later"); await offers("no verb", "ann", "POST", "/a1/maybe"); await offers("bad old", "ann", "POST", "/a%20b/later"); await offers("DELETE", "ann", "DELETE", "/a1/later"); await offers("no one", "ann", "POST", "/zz/later");
  await offers("picture", "ann", "GET", "/a1/picture"); await offers("picture, none", "ann", "GET", "/a2/picture"); await offers("picture, bob", "bob", "GET", "/a1/picture");
  for (const [w, f] of [["html", () => new Response("<b>", { headers: { "content-type": "text/html" } })], ["500", () => new Response("no", { status: 500, headers: { "content-type": "image/png" } })], ["no type", () => { const r = new Response(Buffer.from("x")); r.headers.delete("content-type"); return r; }], ["too large", () => new Response(Buffer.alloc(6_000_000), { headers: { "content-type": "IMAGE/PNG" } })], ["webp", () => new Response("w", { headers: { "content-type": " Image/WebP ;q" } })], ["svg", () => new Response("s", { headers: { "content-type": "image/svg+xml" } })]]) { pic = f; await offers(`picture, ${w}`, "ann", "GET", "/a1/picture"); }
  pic = () => new Response("PNG", { headers: { "content-type": "image/png" } });
  for (const [w, b] of [["no agent", {}], ["no one", { agent: "npub1nobody" }], ["bob", { agent: t.who.bob.id }], ["a bad chat", { agent: adaId, chat: "nope" }], ["bad json", "{"], ["ada", { agent: adaId, chat: "talk--k3f9" }]]) await offers(`yes, ${w}`, "ann", "POST", "/a1/yes", b);
  await offers("ann's, moving", "ann", "GET");
  const box = JSON.parse((await m("mailbox", "GET", "/mailbox")).body);
  console.log("commands", JSON.stringify(box).slice(0, 300));
  const c = box.commands[0], stage = c.stage ?? `${c.old}.${c.phase}.${c.attempt}`;
  // the secrets' hand-off
  const hand = (what, body, o) => m(`hand-off, ${what}`, "POST", "/agents/a1/secrets", body, o);
  await hand("not JSON", `{"command": "${SECRET}`); await hand("an unknown field", { command: c.id, items: [], extra: SECRET }); await hand("a kind unknown", { command: c.id, items: [{ kind: SECRET, value: SECRET }] }); await hand("a value of another type", { command: c.id, items: [{ kind: "telegram_bot_token", value: 7 }] });
  await hand("none", { command: c.id, items: [] }); await hand("stale", { command: "a1:9:stop_and_stage", items: [{ kind: "telegram_bot_token", value: SECRET }] });
  await hand("twice a kind", { command: c.id, items: [{ kind: "telegram_bot_token", value: SECRET }, { kind: "telegram_bot_token", value: SECRET }] });
  await hand("two", { command: c.id, items: [{ kind: "telegram_bot_token", value: `123456:${SECRET}` }, { kind: "openrouter_key", value: `sk-or-${SECRET}` }] });
  await hand("two again", { command: c.id, items: [{ kind: "telegram_bot_token", value: `123456:${SECRET}` }, { kind: "openrouter_key", value: `sk-or-${SECRET}` }] });
  await hand("a nostr key, not one", { command: c.id, items: [{ kind: "nostr_nsec", value: SECRET }] }); await hand("a nostr key", { command: c.id, items: [{ kind: "nostr_nsec", value: "09".repeat(32) }] });
  await hand("an empty value", { command: c.id, items: [{ kind: "openrouter_key", value: "" }] }); await hand("by ann", { command: c.id, items: [] }, { who: "ann" });
  await t.api("ann's vault", "ann", "GET", "/api/vault");
  // the stage's parts
  const report = (seq, kind, o = {}) => m(`report ${kind} ${seq}`, "POST", "/agents/a1/report", { command: c.id, seq, kind, ...o });
  await report(1, "stopped"); await report(2, "progress", { bytes: 5, files: 1 });
  const zip = Buffer.alloc(5 * 1024 * 1024 + 900, "zip-bytes "), one = zip.subarray(0, 5 * 1024 * 1024), two = zip.subarray(5 * 1024 * 1024);
  const part = (what, n, b, o = {}) => m(`part, ${what}`, "PUT", `/stages/${o.stage ?? stage}/parts/${n}?sha256=${o.sha ?? sha(b)}`, b, { hash: o.sha ?? sha(b), quiet: 120, ...o });
  await part("0", 0, two); await part("none", "x", two); await part("10001", 10001, two); await part("a bad sha", 1, two, { sha: "XYZ" }); await part("empty", 1, Buffer.alloc(0)); await part("by ann", 1, two, { who: "ann" }); await part("another stage", 1, two, { stage: "a1.p1.7" }); await part("no stage", 1, two, { stage: "nope" });
  await part("the wrong bytes", 1, Buffer.from("other"), { sha: sha(two) });
  await part("one", 1, one); await part("two", 2, two); await part("two again", 2, two);
  await m("parts", "GET", `/stages/${stage}/parts`); await m("parts, another", "GET", "/stages/x/parts");
  const manifest = JSON.stringify({ format: "finite-stage/1", old: "a1", phase: c.phase, attempt: c.attempt, zip_bytes: zip.length, left: [], z: 1.0, simplex: true });
  const complete = (what, body, o = {}) => m(`complete, ${what}`, "POST", `/stages/${o.stage ?? stage}/complete`, body, { quiet: 150 });
  await complete("not JSON", "{"); await complete("no manifest", {}); await complete("another size", `{"manifest": ${manifest.replace(String(zip.length), "7")}}`); await complete("too large", `{"manifest": {"x":"${"y".repeat(3_000_000)}"}}`); await complete("no stage", `{"manifest": ${manifest}}`, { stage: "a1.p1.9" });
  await complete("whole", ` {"manifest" : ${manifest} } `); await complete("again", `{"manifest": ${manifest}}`);
  await t.r2("staged", "STAGE");
  await report(3, "staged", { manifest_sha256: sha(Buffer.from(manifest)), bytes: zip.length, files: 2 });
  await m("mailbox, staged", "GET", "/mailbox");
  // the new agent reads it
  const st = (what, method, op, body, o = {}) => t.signed(`stage, ${what}`, o.who ?? "ada", method, `/api/migrations/stages/${stage}/${op}`, body, { quiet: 120, ...o });
  await st("zip, unopened", "GET", "zip"); await st("open, by ann", "POST", "open", "", { who: "ann" }); await st("open", "POST", "open", ""); await st("open again", "POST", "open", "");
  await st("zip", "GET", "zip", undefined, { bytes: true });
  for (const r of ["bytes=0-9", "bytes=5-", "bytes=-7", "bytes=99999999-", "bytes=9-2", "lines=1-2", "bytes=0-1,4-5"]) await st(`zip, ${r}`, "GET", "zip", undefined, { bytes: true, headers: { range: r } });
  await st("zip, by ann", "GET", "zip", undefined, { who: "ann" }); await st("zip, HEAD", "HEAD", "zip"); await st("no such", "GET", "nope"); await st("PUT", "PUT", "zip", "x");
  const copy = (what, q, o) => st(`copy, ${what}`, "POST", `copy?${q}`, undefined, { bytes: false, quiet: 200, ...o });
  await copy("its own", `into=${ada.name}&offset=10&bytes=1000`); await copy("the same", `into=${ada.name}&offset=10&bytes=1000`); await copy("for ann", `into=${ada.name}&offset=0&bytes=2000&for=${t.who.ann.id}`);
  for (const q of ["", `into=${ada.name}`, `into=${ada.name}&offset=x&bytes=1`, `into=${ada.name}&offset=0&bytes=0`, `into=${ada.name}&offset=${zip.length - 1}&bytes=2`, `into=${ada.name}&offset=18446744073709551615&bytes=2`, `into=${ada.name}&offset=0&bytes=99999999999`, "into=nope&offset=0&bytes=1", "into=nope--a1b2&offset=0&bytes=1", `into=${ada.name}&offset=0&bytes=1&bytes=5`]) await copy(q, q);
  await t.r2("copied", "BLOBS");
  await t.at(T + 120_000); await st("zip, heard", "GET", "zip", undefined, { bytes: true, headers: { range: "bytes=0-1" } });
  await st("done, not JSON", "POST", "done", "{"); await st("done", "POST", "done", { ok: true, report_sha256: "d".repeat(64) }); await st("done again", "POST", "done", { ok: true });
  await st("zip, done", "GET", "zip"); await st("open, done", "POST", "open", "");
  await offers("ann's, done", "ann", "GET");
  await m("mailbox, done", "GET", "/mailbox");
  // the levers
  for (const [w, b] of [["not JSON", "{"], ["none", {}], ["objects", { op: "objects", prefix: "p1/" }], ["objects, all", { op: "objects" }], ["visit", { op: "visit", who: "ann@x.test" }], ["visit bob", { op: "visit", who: t.who.bob.id }], ["visit no one", { op: "visit", who: "no@x.test" }], ["answer yes", { zeta: 1, op: "answer", old: "a3", answer: "yes", agent: adaId }], ["answer later", { op: "answer", old: "a2", answer: "later" }], ["clock", { op: "clock", offsetMs: 86400000 }]]) await lever(w, b);
  await t.go("lever, no secret", "POST", "/api/test/migrations", { body: "{}" });
  await t.held("move", "MIGRATIONS", "migrations"); await t.held("vault", "VAULT", t.who.ann.id); await t.r2("the end", "STAGE");
  for (const s of t.sides) if (JSON.stringify([s.everything ?? []]).includes("SECRET-9f3a")) console.log("LEAK in", s.which);
} finally { console.log("a secret seen in", t.leaks ?? "no answer or log"); await t.done(); }
