// A person's export, built, fetched, failed, retried and wiped, on both.
import { Both, answered } from "./side.mjs";
import { T, P, A, B, C, sha, world, answer, entries, computerOf, filled } from "./world.mjs";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const vars = {
  FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791", FRAGMENT_HOST_SUFFIX: "fragment.localhost", FRAGMENT_EGRESS_LOCAL: "allow", CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://127.0.0.1:9", FRAGMENT_DEPLOY_ID: "one",
  WORKOS_API_URL: "http://workos.test", FRAGMENT_TEST_SECRET: "side-test-secret-0123456789abcdef0123456789", FRAGMENT_MAIL_URL: "http://mail.test", FRAGMENT_MAIL_FROM: "Finite <hi@finite.test>",
};
const secrets = { HOST_SECRET: "a".repeat(20) + "0123456789abcdefghijklmnopqrstuv", WORKOS_CLIENT_ID: "client_side", WORKOS_API_KEY: "sk_side" };
const both = new Both(rust, blood, vars, secrets);
both.norm = (s) => s.replace(/(\\?"upload\\?": ?\\?")[^"\\]+/g, "$1UPLOAD").replace(/(\\?"etag\\?": ?\\?")[^"\\]+/g, "$1ETAG");
const only = process.env.ONLY;
let w = world;
const use = (o) => { w = { ...world, ...o }; both.script(answer(w), (c) => w.vendor?.(c) ?? (c.to === "http://mail.test" ? answered({ messageId: "m1" }) : null)); };
use({});
const l = (what, p, body, o = {}) => both.ask(what, "PRINCIPAL", o.person ?? P, p, { body: JSON.stringify(body ?? {}), ...o });
const change = (fragment, version, o = {}) => ({ fragment, role: "owner", left: false, chat_grant: null, departure: null, incarnation: 1000, version, sharing: null, face: null, searched: null, listed: [], ...o });
let now = T;
const clock = (t) => { now = t; return both.clock(t); };
const seed = async (person) => {
  await l("index notes", "/index", change("notes--k3f9", 1, { face: { kind: "app", title: "Notes & things" } }), { person });
  await l("index talk", "/index", change("talk--k3f9", 1, { face: { kind: "chat", title: "Talk" } }), { person });
  await l("index gone", "/index", change("gone--k3f9", 1, { face: { kind: "app", title: null } }), { person });
  await l("index shared", "/index", change("shared--k3f9", 1, { role: "viewer", face: { kind: "app", title: "Theirs" } }), { person });
};
const status = async (what, person = P) => JSON.parse(JSON.parse(JSON.stringify((await l(what, "/export/status", {}, { person })).body))).export;
const alarms = async (what, { most = 60, each, person = P, every = 1 } = {}) => {
  for (let i = 0; i < most; i++) {
    await each?.(i);
    await both.rang(`${what} ${i}`, "PRINCIPAL", person);
    if (i % every === 0) await both.held(`${what} ${i}`, "PRINCIPAL", person);
    const s = await status(`${what} ${i} status`, person);
    if (s?.state !== "building") { await both.held(`${what} ${i}`, "PRINCIPAL", person); return s; }
    const row = await Promise.all(both.sides.map((x) => x.json(`/__sql?binding=PRINCIPAL&name=${person}&q=${encodeURIComponent("SELECT job FROM exports WHERE state = 'building'")}`)));
    const wait = JSON.parse(row[0][0].job).wait_until;
    if (wait > now) await clock(wait); else await clock(now + 100);
  }
  console.log(`NOT DONE ${what}`);
};
const archive = async (what, id, person = P) => {
  const got = await both.each(async (s) => Buffer.from(await (await s.get(`/__r2get?bucket=BLOBS&key=${encodeURIComponent(`exports/${person}/${id}/archive.tar`)}`)).arrayBuffer()));
  const [x, y] = got.map(entries);
  both.same(`${what}: archive's entries`, x.map(({ body, ...e }) => e), y.map(({ body, ...e }) => e));
  for (const [i, e] of x.entries()) if (y[i] && e.sha !== y[i].sha && e.size < 200_000) both.same(`${what}: ${e.path}`, e.body.toString("utf8"), y[i].body.toString("utf8"));
  both.same(`${what}: archive's bytes`, `${got[0].length} ${sha(got[0])}`, `${got[1].length} ${sha(got[1])}`);
  return x;
};
const fresh = async (what, o = {}) => { // its person's list as new, its builds forgotten
  use(o);
  for (const t of ["exports", "export_levers", "export_tail", "export_parts", "export_blobs"]) await both.each((s) => s.get(`/__sql?binding=PRINCIPAL&name=${P}&q=${encodeURIComponent(`DELETE FROM ${t}`)}`));
  await both.each((s) => s.get("/__r2empty?bucket=BLOBS"));
  await clock(now + 100_000_000);
  return JSON.parse((await l(`${what}: start`, "/export/start", { person: P })).body);
};
const part = async (name, f) => { if (!only || only.split(",").includes(name)) { const t = Date.now(); await f(); console.log(`-- ${name}: ${both.steps} compared, ${both.off} differ, ${Date.now() - t} ms`); } };
try {
  await both.start();
  await clock(T);
  await status("none yet");
  await seed(P);
  await l("index ada", "/index", change("ada--k3f9", 1, { face: { kind: "agent", title: "Ada" } }), { person: A });
  await l("index shared, ada", "/index", change("shared--k3f9", 1, { role: "editor", face: { kind: "app", title: "Theirs" } }), { person: A });
  await part("whole", async () => {
    const v = JSON.parse((await l("start", "/export/start", { person: P })).body);
    await l("start again", "/export/start", { person: P });
    await l("download, building", "/export/download", { id: v.id, head: false, range: null });
    await both.held("started", "PRINCIPAL", P);
    await alarms("whole");
    const all = await archive("whole", v.id);
    if (process.env.SHOW) for (const e of all) console.log(e.path, e.size, e.size < 3000 ? e.body.toString("utf8") : "");
    for (const [head, range] of [[false, null], [true, null], [false, "bytes=0-99"], [false, "bytes=100-"], [false, "bytes=-50"], [false, "bytes=99999999999-"], [false, "bytes=5-2"], [false, "junk"], [true, "bytes=0-9"]]) await l(`download ${head} ${range}`, "/export/download", { id: v.id, head, range });
    await l("download, none", "/export/download", { id: "0".repeat(16), head: false, range: null });
    await both.r2("ready", "BLOBS");
    await both.held("downloaded", "PRINCIPAL", P);
    await clock(now + 7 * 24 * 3600_000);
    await l("download, past its days", "/export/download", { id: v.id, head: false, range: null });
    await both.rang("expires", "PRINCIPAL", P);
    await status("expired");
    await both.held("expired", "PRINCIPAL", P);
    await both.r2("expired", "BLOBS");
  });
  await part("day", async () => {
    for (let i = 0; i < 4; i++) { await l(`day ${i}`, "/export/start", { person: P }); await alarms(`day ${i}`, { every: 9 }); await clock(now + 60_000); }
    await both.held("day", "PRINCIPAL", P);
    await both.r2("day", "BLOBS");
    await both.rang("day", "PRINCIPAL", P);
    await both.r2("day, cleaned", "BLOBS");
  });
  await part("paced", async () => { // a step at a time, in small pieces, started again half way
    const v = await fresh("paced");
    await l("piece", "/test/export", { op: "piece", steps: 1024 });
    await alarms("paced", { most: 400, every: 7, each: async (i) => { await l(`pace ${i}`, "/test/export", { op: "pace", steps: i % 5 === 4 ? 0 : 1 + (i % 3) }); if (i % 60 === 31) { await both.restart(); await clock(now); } } });
    await archive("paced", v.id);
    await both.r2("paced", "BLOBS");
  });
  await part("levers", async () => {
    for (const [op, steps] of [["pace", 3], ["pace", null], ["piece", 5], ["piece", 9_000_000], ["piece", null], ["cap", 5000], ["cap", null], ["scale", 0], ["scale", null], ["loud", 1]]) await l(`lever ${op} ${steps}`, "/test/export", { op, steps });
    await fresh("cap"); await l("cap", "/test/export", { op: "cap", steps: 5000 });
    await alarms("cap");
    await fresh("cap 0"); await l("cap", "/test/export", { op: "cap", steps: 100 });
    await alarms("cap 0");
    await fresh("scale"); await l("scale", "/test/export", { op: "scale", steps: 4096 });
    await alarms("scale");
    await both.r2("levers", "BLOBS");
  });
  // what fails: once, for ever, or for good
  const over = (test, reply) => { let left = Infinity; const per = new Map(); return { over: (c) => (test(c) ? reply(c) : null) }; };
  const times = (n, test, reply) => { const k = {}; return { over: (c, side) => { if (!test(c)) return null; k[side] = (k[side] ?? 0) + 1; return k[side] <= n ? reply(c) : null; } }; };
  const no = (s, error) => () => answered({ error, message: `scripted ${s}` }, s);
  const at = (to, p) => (c) => c.to.startsWith(to) && c.path.startsWith(p);
  for (const [name, o] of Object.entries({
    "person gone": over(at("REGISTRY", "/view"), no(404, "not_found")),
    "registry down": over(at("REGISTRY", "/view"), no(503, "unavailable")),
    "status down once": times(1, at("FRAGMENT/notes", "/api/status"), no(500, "internal")),
    "a page limited twice": times(2, at("FRAGMENT/notes", "/api/channels/notes"), no(429, "rate_limited")),
    "a status that names no npub": over(at("FRAGMENT/notes", "/api/status"), () => answered({ owner: P })),
    "a file not JSON": times(1, at("FRAGMENT/notes", "/api/files"), () => new Response("not json")),
    "a listing of no files": times(1, at("FRAGMENT/notes", "/api/files"), () => answered({ files: 7 })),
    "a blob gone": over((c) => c.method === "GET" && at("FRAGMENT/notes", "/api/blobs")(c), no(404, "not_found")),
    "a blob refused": over((c) => c.method === "GET" && at("FRAGMENT/notes", "/api/blobs")(c), no(403, "forbidden")),
    "a blob down once": times(1, (c) => c.method === "GET" && at("FRAGMENT/notes", "/api/blobs")(c), no(502, "upstream_failed")),
    "a blob short once": times(1, (c) => c.method === "GET" && at("FRAGMENT/notes", "/api/blobs")(c), (c) => new Response("short", { status: 206, headers: { "content-range": `bytes 0-4/${9 * 1024 * 1024 + 77}` } })),
    "a blob's head down once": times(1, (c) => c.method === "HEAD", () => new Response(null, { status: 503 })),
    "a file down once": times(1, at("FRAGMENT/notes", "/api/file"), no(500, "internal")),
    "a file grown a blob once": times(1, (c) => c.path.startsWith("/api/file") && !c.path.startsWith("/api/files"), () => new Response(Buffer.alloc(1024 * 1024))),
    "rows not JSON once": times(1, (c) => at("FRAGMENT/notes", "/api/database")(c) && c.headers["x-fragment-url"].includes("table="), () => new Response("{\"rows\": [1,")),
    "records not JSON once": times(1, at("FRAGMENT/notes", "/api/channels/notes"), () => new Response("[]")),
    "too many tables": over((c) => at("FRAGMENT/notes", "/api/database")(c), () => answered({ tables: Array.from({ length: 257 }, (_, i) => `t${i}`), schema: [] })),
    "too many files": over(at("FRAGMENT/notes", "/api/files"), () => answered({ ref: "x", files: Array.from({ length: 20_001 }, (_, i) => ({ path: `f${i}`, size: 1 })) })),
    "an agent's list": {},
    "a computer down once": times(1, at("COMPUTER", "/computer/view"), no(500, "internal")),
    "computers down": over(at("COMPUTER", "/computer/agents"), no(503, "unavailable")),
    "another's computer": { computers: { [computerOf(P)]: { ...world.computers[computerOf(P)], owner: C } } },
    "no computer": { computers: {} },
    "a save gone": over(at("COMPUTER", "/computer/export-read"), no(404, "not_found")),
    "a save down once": times(1, at("COMPUTER", "/computer/export-read"), no(500, "internal")),
    "a save short once": times(1, at("COMPUTER", "/computer/export-read"), () => new Response("x")),
    "a save pending": { computers: { ...world.computers, [computerOf(P)]: { ...world.computers[computerOf(P)], export: () => ({ pending: true, unsaved: "it is asleep" }) } } },
    "a save unsaved": { computers: { ...world.computers, [computerOf(P)]: { ...world.computers[computerOf(P)], export: () => ({ save: null, setAside: null, unsaved: "no room" }) } } },
    "mail refused": { vendor: () => answered({ code: "E_RECIPIENT_SUPPRESSED", message: "no" }, 400) },
    "mail down": { vendor: () => new Response("oops", { status: 500 }) },
    "no email": { me: () => ({ ...world.me(), email: undefined }) },
    "a guest's ledger": { ledger: () => answered({ error: "forbidden", message: "a guest", refused: { kind: "guest_payer" } }, 403) },
    "a ledger that refuses a row": { ledger: () => answered({ charged: 0, rows_new: 0, rows_before: 0, refused: [{ index: 0, why: { kind: "agents_stopped" } }] }) },
    "ledger down": { ledger: () => answered({ error: "internal", message: "down" }, 500) },
  })) await part(name, async () => {
    const v = await fresh(name, o);
    const s = await alarms(name, { every: 5, most: 80 });
    if (process.env.STATES) console.log(`   ${name}: ${s?.state} ${JSON.stringify(s?.error ?? null)}`);
    if (s?.state === "ready") await archive(name, v.id);
    await both.rang(`${name}: after`, "PRINCIPAL", P);
    await both.held(`${name}: after`, "PRINCIPAL", P);
    await clock(now + 8 * 24 * 3600_000);
    for (let i = 0; i < 2; i++) await both.rang(`${name}: ended ${i}`, "PRINCIPAL", P);
    await both.held(`${name}: ended`, "PRINCIPAL", P);
    await both.r2(name, "BLOBS");
  });
  await part("times out", async () => {
    await fresh("times out"); await l("pace", "/test/export", { op: "pace", steps: 5 });
    await both.rang("times out", "PRINCIPAL", P);
    await clock(now + 25 * 3600_000); await l("pace", "/test/export", { op: "pace", steps: null });
    await alarms("times out");
  });
  await part("the clock runs in a slice", async () => { // a call that takes the slice's time
    let k = 0;
    const v = await fresh("slow", {});
    const base = answer(world);
    for (const s of both.sides) { let n = 0; let t = now; s.answer = async (c) => { n += 1; if (n % 3 === 0) { t += 9_000; await s.get(`/__clock?t=${t}`); s.t = t; } return base(c); }; }
    for (let i = 0; i < 60; i++) {
      await both.rang(`slow ${i}`, "PRINCIPAL", P);
      both.same(`slow ${i}: the clock`, both.sides[0].t ?? 0, both.sides[1].t ?? 0);
      await both.held(`slow ${i}`, "PRINCIPAL", P);
      if ((await status(`slow ${i}`)).state !== "building") break;
    }
    now = Math.max(now, both.sides[0].t);
    await archive("slow", v.id);
  });
  await part("a finish cut short", async () => {
    const v = await fresh("cut");
    await l("pace", "/test/export", { op: "pace", steps: 3 });
    await both.rang("cut", "PRINCIPAL", P);
    const [row] = await both.sides[0].json(`/__sql?binding=PRINCIPAL&name=${P}&q=${encodeURIComponent("SELECT upload FROM exports")}`);
    await both.each((s) => s.get(`/__sql?binding=PRINCIPAL&name=${P}&q=${encodeURIComponent("UPDATE exports SET upload = COALESCE(upload, 'u')")}`));
    await both.each((s) => s.get(`/__r2put?bucket=BLOBS&key=${encodeURIComponent(`exports/${P}/${v.id}/archive.tar`)}`, { method: "POST", body: "whole" }));
    await l("pace", "/test/export", { op: "pace", steps: null });
    await alarms("cut");
  });
  await part("wiped", async () => {
    const v = await fresh("wiped"); await l("piece", "/test/export", { op: "piece", steps: 1024 }); await l("pace", "/test/export", { op: "pace", steps: 40 });
    await both.rang("wiped", "PRINCIPAL", P);
    await both.r2("half built", "BLOBS");
    await l("wipe exports", "/wipe/exports", { person: P });
    await both.held("exports wiped", "PRINCIPAL", P);
    await both.r2("exports wiped", "BLOBS");
    await l("wipe end", "/wipe/end", {});
    await both.rang("wiped", "PRINCIPAL", P);
    await both.held("wiped", "PRINCIPAL", P);
  });
} catch (e) { console.log("STOPPED", e); } finally { console.log(`${both.steps} compared, ${both.off} differ`); await both.stop(); process.exit(0); }
