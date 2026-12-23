// The move's object: every route of it, its alarm and its outboxes, on both.
import { Both, answered } from "./side.mjs";
import { T, P, A, B, C, D, sha } from "./world.mjs";
import { Key } from "./nostr.mjs";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const HOUR = 3600_000, DAY = 24 * HOUR, MIN = 60_000;
const mover = new Key("07".repeat(32));
const vars = {
  FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791", FRAGMENT_HOST_SUFFIX: "fragment.localhost", FRAGMENT_EGRESS_LOCAL: "allow", CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://127.0.0.1:9", FRAGMENT_DEPLOY_ID: "one",
  WORKOS_API_URL: "http://workos.test", FRAGMENT_TEST_SECRET: "side-test-secret-0123456789abcdef0123456789", FRAGMENT_MIGRATIONS_MOVER: mover.npub, ...(process.env.CUTOFF ? { FRAGMENT_MIGRATIONS_CUTOFF_MS: String(T + 40 * DAY) } : {}),
};
const secrets = { HOST_SECRET: "a".repeat(20) + "0123456789abcdefghijklmnopqrstuv", WORKOS_CLIENT_ID: "client_side", WORKOS_API_KEY: "sk_side" };
const both = new Both(rust, blood, vars, secrets);
let now = T;
const clock = (t) => { now = t; return both.clock(t); };
let over = null;
both.script((c) => {
  const o = over?.(c); if (o) return o;
  const body = c.body ? JSON.parse(c.body) : null;
  if (c.to.startsWith("REGISTRY") && c.path === "/profiles") return answered({ profiles: Object.fromEntries(body.ids.map((id) => [id, { kind: "agent", picture: null, name: "x", fragment: { [A]: "ada--k3f9", [B]: "bob--k3f9", [C]: "cat--k3f9", [D]: "dee--k3f9" }[id] ?? null }])) });
  if (c.path === "/call/life") return answered(JSON.stringify("npub1life"));
  if (c.path === "/call/whose") return answered({ member: true, owner: P });
  if (c.to.startsWith("FRAGMENT")) return answered("null");
  return null;
});
const m = (what, op, body = "") => both.ask(what, "MIGRATIONS", "migrations", `/migrations/${op}`, { body: typeof body === "string" ? body : JSON.stringify(body) });
const kept = (what) => both.held(what, "MIGRATIONS", "migrations");
const rang = async (what) => { await both.rang(what, "MIGRATIONS", "migrations"); await kept(`${what}, after its alarm`); };
const list = async (what) => JSON.parse((await m(`${what}: list`, "list/")).body).moves ?? [];
const agent = (old, o = {}) => ({ name: `Old ${old}`, old, picture_url: `https://pics.test/${old}.png`, sizes: { cache: 1, history: 2, work: 3, move: 4, total: 5 }, has: { telegram: true, openrouter: true, nostr: old.endsWith("2") }, brains: [{ id: "b", title: "Brän", bytes: 9 }], zeta: 1.50, ...o });
const roster = (snapshot, people) => ({ snapshot, observed_ms: 5, people });
const person = (workos_id, agents, o = {}) => ({ workos_id, email: `${workos_id}@x.test`, agents, ...o });
const report = (what, old, command, seq, kind, o = {}) => m(`${what}: report ${kind}`, `report/${old}`, { command, seq, kind, ...o });
const manifest = (old, phase, attempt, o = {}) => ({ format: "finite-stage/1", old, phase, attempt, zip_bytes: 10, left: [], z: 1.0, ...o });
const act = (what, old, a, why = "") => m(`${what}: act ${a}`, `act/${old}/${a}`, `staff\n${why}`);
const staged = async (what, old, attempt, phase = "p1", o = {}) => {
  const stage = `${old}.${phase}.${attempt}`, command = `${old}:${attempt}:stop_and_stage`;
  await report(what, old, command, 1, "stopped");
  await report(what, old, command, 2, "progress", { bytes: 5, files: 1 });
  await m(`${what}: upload`, `upload/${stage}`); await m(`${what}: upload made`, `upload/${stage}`, "up-1"); await m(`${what}: upload made twice`, `upload/${stage}`, "up-2");
  await m(`${what}: parts, none`, `parts/${stage}`);
  await m(`${what}: complete, no part`, `complete/${stage}`, manifest(old, phase, attempt));
  await m(`${what}: part 2`, `part/${stage}/2/4/${"b".repeat(64)}`, "etag-2"); await m(`${what}: part 1`, `part/${stage}/1/6/${"a".repeat(64)}`, "\"etag 1\""); await m(`${what}: part 1 again`, `part/${stage}/1/6/${"c".repeat(64)}`, "etag-1b");
  await m(`${what}: parts`, `parts/${stage}`);
  await m(`${what}: complete, another size`, `complete/${stage}`, manifest(old, phase, attempt, { zip_bytes: 11 }));
  const text = JSON.stringify(manifest(old, phase, attempt, o));
  await m(`${what}: complete`, `complete/${stage}`, text);
  await report(`${what}, too soon`, old, command, 3, "staged", { manifest_sha256: sha(Buffer.from(text)), bytes: 10, files: 2 });
  await m(`${what}: completed`, `completed/${stage}/${sha(Buffer.from(text))}/10`, text);
  await m(`${what}: complete again`, `complete/${stage}`, text);
  await report(`${what}, another manifest`, old, command, 3, "staged", { manifest_sha256: "0".repeat(64), bytes: 10, files: 2 });
  await report(what, old, command, 3, "staged", { manifest_sha256: sha(Buffer.from(text)), bytes: 10, files: 2 });
  await kept(`${what}: staged`);
  return stage;
};
const U1 = "user_1", U2 = "user_2", U3 = "user_3";
try {
  await both.start();
  await clock(T);
  for (const [w, o, b] of [["no route", "nothing"], ["mailbox, none", "mailbox"], ["list, none", "list/"], ["notices, unknown", "notices", P], ["offers, unknown", "offers", P], ["act, unknown", "act/x/retry", "s\n"], ["report, unknown", "report/x", { command: "x:1:retire", seq: 1, kind: "retired" }], ["handoff, unknown", "handoff/x", "c\ntelegram_bot_token"], ["upload, unknown", "upload/x.p1.1"], ["upload, no stage", "upload/junk"], ["open, no stage", "open/junk/" + A], ["readable, unknown", `readable/x.p1.1/${A}`], ["done, unknown", `done/x.p1.1/${A}`, { ok: true }], ["done, no body", `done/x.p1.1/${A}`, "{"], ["picture, unknown", "picture/x", P]]) await m(w, o, b);
  for (const old of ["a1", "a2", "b1", "c-1"]) for (const ph of ["p1", "p2"]) for (const n of [1, 2, 3]) await both.each((s) => s.get(`/__r2put?bucket=STAGE&key=${encodeURIComponent(`${ph}/${old}/${n}/stage.zip`)}`, { method: "POST", body: "zip" }));
  // rosters
  for (const [w, r] of [
    ["not JSON", "{"], ["short", { snapshot: "s" }], ["no snapshot", roster("", [])], ["an empty id", roster("s", [person("", [])])], ["a bad old", roster("s", [person(U1, [agent("a b")])])], ["an old twice", roster("s", [person(U1, [agent("a1")]), person(U2, [agent("a1")])])], ["a person twice", roster("s", [person(U1, []), person(U1, [])])],
    ["too many agents", roster("s", [person(U1, Array.from({ length: 17 }, (_, i) => agent(`a${i}`)))])], ["too long a name", roster("s".repeat(513), [])], ["too big an offer", roster("s", [person(U1, [agent("a1", { name: "x".repeat(70_000) })])])], ["no old", roster("s", [person(U1, [{ name: "x" }])])], ["agents no list", roster("s", [person(U1, 7)])],
  ]) await m(`roster refused, ${w}`, "roster", r);
  const all = [person(U1, [agent("a1"), agent("a2", { picture_url: undefined })]), person(U2, [agent("b1", { picture_url: null }), agent("b2"), agent("b3")]), person(U3, [agent("c-1"), agent("c_2")])];
  await m("roster", "roster", roster("one", all)); await kept("roster");
  await m("roster again", "roster", roster("one", []));
  await m("bind", `bind/${U1}`, P); await m("bind again", `bind/${U1}`, P); await m("bind, another's", `bind/${U1}`, C);
  await m("bind before its roster", "bind/user_9", D);
  await m("comped", `comped/${U1}`); await m("bind, comped", `bind/${U1}`, P);
  await m("notices", "notices", P); await m("offers", "offers", P);
  await m("notices, by a user", "notices", `${C}\n${U2}`); await m("offers, by another's user", "offers", `${D}\n${U1}`); await m("offers, C", "offers", C);
  await kept("bound");
  await m("picture", "picture/a1", P); await m("picture, none", "picture/a2", P); await m("picture, another's", "picture/a1", C);
  await list("bound"); await m("list after", "list/b1");
  // answers
  await m("later", "answer/a1/later", P); await m("never", "answer/a2/never", P); await m("later, another's", "answer/a1/later", C); await m("no answer", "answer/a1/maybe", P);
  await m("ask again", "answer/a2/ask-again", P); await m("ask again, open", "answer/a2/ask-again", P);
  await m("yes, no agent", "answer/a1/yes", P); await m("yes, another's agent", "answer/a1/yes", `${P}\n${A}\n${C}\n`);
  await m("yes", "answer/a1/yes", `${P}\n${A}\n${P}\nchat--k3f9`); await kept("yes");
  await m("yes again", "answer/a1/yes", `${P}\n${A}\n${P}\nroom--k3f9`); await m("yes into another", "answer/a1/yes", `${P}\n${B}\n${P}\n`);
  await m("yes, bound elsewhere", "answer/a2/yes", `${P}\n${A}\n${P}\n`);
  await m("mailbox", "mailbox");
  await m("offers, asked", "offers", P);
  // its secrets
  for (const [w, b] of [["fits", "a1:1:stop_and_stage\ntelegram_bot_token,openrouter_key"], ["stale", "a1:9:stop_and_stage\ntelegram_bot_token"], ["no such kind", "a1:1:stop_and_stage\npassword"], ["none", "a1:1:stop_and_stage"], ["nostr", "a1:1:stop_and_stage\nnostr_nsec"]]) await m(`handoff, ${w}`, "handoff/a1", b);
  // reports that do not fit
  await report("stale", "a1", "a1:2:stop_and_stage", 1, "stopped"); await report("unfit", "a1", "a1:1:stop_and_stage", 1, "retired", { receipt: "r" }); await report("lacking", "a1", "a1:1:stop_and_stage", 1, "progress"); await report("unknown", "a1", "a1:1:stop_and_stage", 1, "danced");
  await clock(T + MIN);
  let stage = await staged("a1", "a1", 1);
  await rang("a1's routine");
  await m("open, another's", `open/${stage}/${B}`); await m("readable, another's", `readable/${stage}/${B}`); await m("readable before open", `readable/${stage}/${A}`);
  await m("open", `open/${stage}/${A}`); await m("open again", `open/${stage}/${A}`); await kept("opened");
  await clock(now + 30_000); await m("readable soon", `readable/${stage}/${A}`); await clock(now + 2 * MIN); await m("readable heard", `readable/${stage}/${A}`); await kept("heard");
  await clock(now + 61 * MIN); await rang("quiet"); await rang("quiet, again");
  await both.restart(); await clock(now); await list("started again"); await rang("started again");
  await m("done, not ok", `done/${stage}/${A}`, { ok: false, why: "it broke" }); await kept("done, not ok"); await list("held");
  await m("done, long why", `done/${stage}/${A}`, { ok: false, why: "x".repeat(600) });
  for (const a of ["retry", "retire", "restart-old", "include", "withdraw", "dance"]) await act("held", "a1", a, "because");
  await kept("acted"); await list("acted"); await rang("acted"); await m("mailbox, acted", "mailbox");
  // a second, to its end
  await clock(now + MIN);
  await m("yes, a2", "answer/a2/yes", `${P}\n${B}\n${P}\n`);
  stage = await staged("a2", "a2", 1, "p1", { simplex: true });
  over = (c) => (c.path === "/call/routine" || c.path.startsWith("/call/") ? answered({ error: "internal", message: "down" }, 500) : null);
  for (let i = 0; i < 6; i++) { await rang(`a routine that fails ${i}`); await clock(now + 20 * MIN); }
  over = null;
  await m("a2 opens late", `open/${stage}/${B}`);
  await m("a2 done", `done/${stage}/${B}`, { ok: true, report_sha256: "d".repeat(64) }); await m("a2 done again", `done/${stage}/${B}`, { ok: true });
  await kept("a2 done"); await m("mailbox, a2", "mailbox"); await m("offers, a2 done", "offers", P);
  await act("a2 done", "a2", "retire"); await m("mailbox, a2 retire", "mailbox");
  await act("a2 awaits", "a2", "retry"); await kept("a2 repaired");
  await list("a2");
  await m("mailbox, a2 retry", "mailbox");
  const box = JSON.parse((await m("mailbox", "mailbox")).body).commands;
  for (const c of box) { await report("whatever it asks", c.old, c.id, 50, c.kind === "retire" ? "retired" : c.kind === "restart" ? "restarted" : "failed", { receipt: "r", step: "s", why: "w", bytes: 1, files: 1 }); }
  await kept("reported"); await rang("reported"); await list("reported");
  // stalls: nobody moves for weeks
  await m("yes, b1", "answer/b1/yes", `${C}\n${C}\n${C}\n`); await m("later, b2", "answer/b2/later", C);
  for (let i = 0; i < 14; i++) { await clock(now + [HOUR, 2 * HOUR, 13 * HOUR, DAY, DAY, 2 * DAY, 9 * DAY][i % 7]); await rang(`weeks ${i}`); await m(`weeks ${i}: mailbox`, "mailbox"); }
  await list("weeks"); await m("offers, C, weeks", "offers", C); await m("notices, C, weeks", "notices", C);
  // a roster without some, one with others
  await act("withdraw", "b3", "withdraw", ""); await act("withdraw", "b3", "withdraw", "they asked"); await act("withdraw, unlisted", "zz9", "withdraw", "not here"); await act("withdraw, too long", "c-1", "withdraw", "x".repeat(201));
  await m("list, withdrawn", "list/");
  await m("roster two", "roster", roster("two", [person(U1, [agent("a1", { name: "Renamed" })]), person(U3, [agent("c-1")]), person("user_9", [agent("d1"), agent("d2")]), person("user_z", [agent("zz9")])])); await kept("roster two");
  await act("include", "b3", "include"); await act("include", "zz9", "include");
  await m("roster three", "roster", roster("three", all)); await kept("roster three"); await list("roster three");
  // its phase 2
  for (let i = 0; i < 30; i++) { await clock(now + 5 * DAY + 7); await rang(`phase 2 ${i}`); await both.r2(`phase 2 ${i}`, "STAGE"); const cs = JSON.parse((await m(`phase 2 ${i}: mailbox`, "mailbox")).body).commands; const one = cs.find((c) => c.kind === "stop_and_stage"); if (one && process.env.CUTOFF && i % 3 === 2) { await staged(`phase 2 ${i}`, one.old, one.attempt, one.phase); await m(`phase 2 ${i}: retire`, "mailbox"); continue; } for (const c of cs.slice(0, 3)) await report(`phase 2 ${i}`, c.old, c.id, 1 + i, c.kind === "stop_and_stage" ? (i % 4 ? "stopped" : "failed") : c.kind === "retire" ? "retired" : "restarted", { receipt: "r", step: "s", why: "w" }); }
  const one = JSON.parse((await m("phase 2: mailbox", "mailbox")).body).commands?.find((c) => c.kind === "stop_and_stage");
  if (one) { await staged("phase 2", one.old, one.attempt, one.phase); await m("phase 2: retire", "mailbox"); }
  await list("phase 2"); await kept("phase 2");
  // the levers
  for (const [w, b] of [["clock", { op: "clock", offsetMs: 5 * DAY }], ["clock, none", { op: "clock" }], ["answer", { op: "answer", old: "c-1", answer: "later" }], ["answer, ask again", { op: "answer", old: "c-1", answer: "ask_again" }], ["answer yes", { op: "answer", old: "c-1", answer: "yes", agent: D, owner: D, chat: "Bad" }], ["no lever", { op: "dance", z: 1, a: 2 }], ["nothing", {}]]) await m(`lever ${w}`, "test", b);
  await kept("levers"); await rang("levers");
  await both.r2("migrations", "STAGE");
  // a sweep of what a stage held
  for (let i = 0; i < 6; i++) { await clock(now + 91 * DAY); await rang(`swept ${i}`); await both.r2(`swept ${i}`, "STAGE"); }
  await list("the end");
} catch (e) { console.log("STOPPED", e); } finally { console.log(`${both.steps} compared, ${both.off} differ`); await both.stop(); process.exit(0); }
