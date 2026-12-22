// The SimpleX connector (templates/simplex/app.mjs), against an in-memory
// SQLite (as a Durable Object's) and a fake of its door behind `job.fetch`,
// as the platform hands a job its door. Valid (its owner's message
// published to the bound agent as theirs, its file kept as one of the
// chat's blobs and attached; a reply asked until sent, by one key, its
// files given to the door first), invalid (unbound, a member's call,
// another's reply, nothing to carry, a file kept by none, a door that
// sends no files), replay (a message delivered again taken once), and the
// invitation kept for its owner alone, never in a run's output, with its
// QR code; then whom it linked, watched for and checked, and why a step
// failed, for its setup page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

const hex = (text) => createHash("sha256").update(text).digest("hex");
// a door's answer as a job's fetch has it, named by its SHA-256 as the door names each
const answered = (status, body) => ({ ok: status < 300, status, json: () => body, text: () => JSON.stringify(body), headers: new Headers({ "x-door-sha256": hex(JSON.stringify(body)) }) });

const BASE = "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const { App } = await import(new URL("../../../templates/simplex/app.mjs", import.meta.url).href);

// its operations' roles, as the platform checks a job's calls: a
// trigger's run acts as an editor (crates/core manifest.rs), so an owner's
// operation it calls is refused, as `step_call` refuses it
const OPS = JSON.parse(readFileSync(new URL("../../../templates/simplex/fragment.json", import.meta.url), "utf8")).operations;

const AGENT = "npub1juniper";
// its door, its life's, as its connect was told it
const DOOR = "juniper-sx--k3x9--0123456789ab";
const BOUND = { relayed: { via: "simplex", for: "npub1paul", agent: "juniper--k3x9" }, to: AGENT };

// an app on a fresh store, and its door as `answers` say: each ask's
// (status, body) in turn by its name, else 200 {}
function world(answers = {}, connected = true) {
  const db = new DatabaseSync(":memory:");
  const sql = { exec: (q, ...p) => { const st = db.prepare(q); const rows = /^\s*select\b|\breturning\b/i.test(q) ? st.all(...p) : (st.run(...p), []); return { toArray: () => rows }; } };
  const app = new App({ storage: { sql } }, {});
  if (connected) app.connected({ door: DOOR });
  const w = { app, asked: [], published: [], slept: [], calls: [] };
  w.job = (via, door = BOUND) => ({
    via,
    door,
    call: async (op, input) => {
      if (via === "channel" && OPS[op]?.role === "owner") throw new Error(`${op} needs the owner role: a trigger's run acts as an editor`);
      w.calls.push(op);
      return app[op](input, { agent: null });
    },
    publish: async (channel, body, kind) => void w.published.push({ channel, body, kind }),
    sleep: async (ms) => void w.slept.push(ms),
    fetch: async (url, init = {}) => {
      const ask = new URL(url).pathname.slice(1);
      w.asked.push({ url, ask, method: init.method ?? "GET", headers: init.headers, body: init.body ? JSON.parse(init.body) : null, ...(init.blob ? { blob: init.blob } : {}), ...(init.keep ? { keep: true } : {}) });
      const next = answers[ask]?.shift() ?? [200, {}];
      if (next instanceof Error) throw next;
      // its answer named by its SHA-256, as the door names each (`named`: another's, as one damaged on its way)
      const [status, body, blob, named = hex(JSON.stringify(body))] = next;
      return { ok: status < 300, status, json: () => body, text: () => JSON.stringify(body), headers: new Headers({ "x-door-sha256": named }), blob: blob ?? null };
    },
  });
  w.delivered = (payload) => ({ record: { body: { source: "simplex", payload } } });
  w.reply = (seq, body) => ({ record: { seq, principal: AGENT, body: { text: "It'll be sunny.", turn: "t1", ...body } } });
  return w;
}

const message = (id, text = `text of ${id}`, kind = "text", door = DOOR) => ({ id, kind, text, at: "2026-11-21T00:00:00Z", file: null, door });

test("its owner's message is published to its bound agent as theirs, once however often the door delivers it", async () => {
  const w = world();
  assert.deepEqual(await w.app.intake(w.delivered(message("m1", "  hello from simplex ")), w.job("channel")), { relayed: true, file: false });
  assert.deepEqual(w.published, [{ channel: "chat", body: { text: "hello from simplex", to: [AGENT], relayed: BOUND.relayed }, kind: "message" }]);
  assert.deepEqual(await w.app.intake(w.delivered(message("m1")), w.job("channel")), { ignored: "taken already" });
  assert.equal(w.published.length, 1);
  assert.deepEqual(w.asked, [], "nothing asked of the door");
});

test("nothing is relayed but its inbox's own message, while bound, of text", async () => {
  const w = world();
  assert.deepEqual(await w.app.intake(w.delivered(message("m1")), w.job("call")), { ignored: "only its inbox's trigger" });
  // a door an earlier life of its name made (the review of #1450), its secret the same
  assert.deepEqual(await w.app.intake(w.delivered(message("m0", "from before", "text", "juniper-sx--k3x9--fedcba987654")), w.job("channel")), { ignored: "not its door's" });
  assert.deepEqual(await w.app.intake(w.delivered({ text: "no id" }), w.job("channel")), { ignored: "not a message" });
  assert.deepEqual(await w.app.intake(w.delivered(message("m2")), w.job("channel", null)), { ignored: "not linked" });
  assert.deepEqual(await w.app.intake(w.delivered(message("m3", "", "voice")), w.job("channel")), { ignored: "nothing to carry" });
  assert.deepEqual(w.published, []);
  assert.deepEqual(w.asked.map((a) => [a.ask, a.body]), [["reply", { key: "unlinked:m2", text: "This chat isn't linked to your agent." }], ["reply", { key: "nothing:m3", text: "That message didn't reach your agent: only text and files do." }]], "its owner's app told why, once a message");
  // a door that fetches nothing (shut) fails no intake over a word unsent
  const shut = world();
  const job = shut.job("channel", null);
  job.fetch = async () => {
    throw new Error("this connector is bound as a simplex door that is shut");
  };
  assert.deepEqual(await shut.app.intake(shut.delivered(message("m4")), job), { ignored: "not linked" });
});

test("a message its door delivers before its connect recorded that door (a moved link's runs linked at once) is relayed, once, when the door its own fetch reaches is that one", async () => {
  // its connect under way: the door has begun, linked, and delivers
  const w = world({ state: [[200, { door: { door: DOOR } }]] }, false);
  assert.deepEqual(await w.app.intake(w.delivered(message("m1", "sent as it moved")), w.job("channel")), { relayed: true, file: false });
  assert.deepEqual(w.published.map((p) => p.body.text), ["sent as it moved"]);
  assert.deepEqual(w.app.state().connected, true, "its door recorded");
  assert.deepEqual(await w.app.intake(w.delivered(message("m1", "sent as it moved")), w.job("channel")), { ignored: "taken already" });
  // one its own fetch does not reach (another life's), still no one's
  const v = world({ state: [[200, { door: { door: DOOR } }]] }, false);
  assert.deepEqual(await v.app.intake(v.delivered(message("m2", "from before", "text", "juniper-sx--k3x9--fedcba987654")), v.job("channel")), { ignored: "not its door's" });
  assert.deepEqual([v.published, v.app.state().connected], [[], false]);
});

test("its bound agent's reply goes through the door by its record's key, asked again until sent", async () => {
  const w = world({ reply: [[202, { done: false }], [202, { done: false }], [200, { done: true }]] });
  assert.deepEqual(await w.app.mirror(w.reply(41), w.job("channel")), { sent: 1 });
  assert.deepEqual(w.asked.map((a) => a.body), Array(3).fill({ key: "chat:41", text: "It'll be sunny." }), "one key on every ask");
  assert.deepEqual(w.slept, [1000, 2000], "waiting longer each time");
  for (const [status, why] of [[409, "not linked"], [410, "its SimpleX link ended"]]) {
    const v = world({ reply: [[status, {}]] });
    assert.deepEqual(await v.app.mirror(v.reply(42), v.job("channel")), { sent: 0, why });
  }
  const held = world({ reply: Array(40).fill([202, { done: false }]) });
  assert.deepEqual(await held.app.mirror(held.reply(43), held.job("channel")), { sent: 0, why: "the door still holds it unsent" });
  assert.equal(held.asked.length, 30, "bounded");
  assert.ok(held.slept.every((ms) => ms <= 30_000));
});

test("only its bound agent's replies go, never interim words, a member's call or another's", async () => {
  const w = world();
  assert.deepEqual(await w.app.mirror(w.reply(1), w.job("call")), { sent: 0, why: "only its triggers send" });
  assert.deepEqual(await w.app.mirror(w.reply(2), w.job("channel", null)), { sent: 0, why: "not linked" });
  assert.deepEqual(await w.app.mirror({ record: { seq: 3, principal: "npub1other", body: { text: "x", turn: "t" } } }, w.job("channel")), { sent: 0, why: "not its bound agent's" });
  assert.deepEqual(await w.app.mirror(w.reply(4, { interim: true }), w.job("channel")), { sent: 0, why: "not a reply" });
  assert.deepEqual(await w.app.mirror(w.reply(5, { text: " " }), w.job("channel")), { sent: 0, why: "nothing said" });
  assert.deepEqual(w.asked, []);
});

// a card its bound agent posts on `work`, asking its owner
const card = (seq, body) => ({
  record: {
    channel: "work",
    seq,
    principal: AGENT,
    body: { kind: "turn.prompt", turn: "t1", prompt: "c-1", text: "What should I plant?", asks: "npub1paul", expiresAt: 1, options: [{ id: "c0", label: "Basil" }, { id: "c1", label: "Mint" }, { id: "other", label: "Something else", words: true }], ...body },
  },
});

test("its bound agent's question to its owner goes through the door, worded as every door words one, by its record's key (FIN-747)", async () => {
  const w = world({ reply: [[202, { done: false }], [200, { done: true }]] });
  assert.deepEqual(await w.app.mirror(card(7), w.job("channel")), { sent: 1 });
  assert.deepEqual(w.asked.map((a) => a.body), Array(2).fill({ key: "work:7", text: "What should I plant?\n\n(Answer with one of: Basil, Mint, or in your own words.)" }), "one key on every ask");
  // a code answered on its computer (Claude's sign-in) is never asked for here
  const code = world();
  await code.app.mirror(card(8, { options: [{ id: "code", label: "Paste the code", words: true, computer: true }] }), code.job("channel"));
  assert.equal(code.asked[0].body.text, "I need something from you on a card in our chat. Type it there, not here: from there it goes to your computer alone.", "never its words, which say to paste it here");
});

test("only a question its bound agent asks its owner goes, and nothing else of its turns' work", async () => {
  const w = world();
  assert.deepEqual(await w.app.mirror(card(1, { asks: "npub1someone" }), w.job("channel")), { sent: 0, why: "it asks someone else" });
  assert.deepEqual(await w.app.mirror({ record: { ...card(2).record, principal: "npub1other" } }, w.job("channel")), { sent: 0, why: "not its bound agent's" });
  assert.deepEqual(await w.app.mirror({ record: { channel: "work", seq: 3, principal: AGENT, body: { kind: "turn.step", turn: "t1" } } }, w.job("channel")), { sent: 0, why: "nothing its door tells" });
  assert.deepEqual(await w.app.mirror(card(4), w.job("channel", null)), { sent: 0, why: "not linked" });
  assert.deepEqual(await w.app.mirror(card(5), w.job("call")), { sent: 0, why: "only its triggers send" });
  assert.deepEqual(w.asked, []);
});

test("connect gives the door the inbox's secret as a placeholder the platform fills, never its value", async () => {
  const w = world({ connect: [[200, { started: 1, door: "juniper-sx--k3x9--00112233aabb" }]] });
  assert.deepEqual(await w.app.connect({ name: "Juniper" }, w.job("call")), { connected: true, started: 1 });
  assert.equal(w.app.get("door"), "juniper-sx--k3x9--00112233aabb", "its own door kept, as the door named it");
  assert.equal(w.asked[0].url, "https://door.fragment.internal/connect");
  assert.equal(w.asked[0].headers["x-door-secret"], "{{SIMPLEX_DOOR_SECRET}}");
  assert.deepEqual(w.asked[0].body, { name: "Juniper" });
  const none = world({ connect: [[409, { error: "no_doors", message: "this deployment runs no doors (no container for them)" }]] });
  assert.deepEqual(await none.app.connect({ name: "Juniper" }, none.job("call")), { connected: false, error: "the door answered 409: this deployment runs no doors (no container for them)" });
  assert.deepEqual([none.app.state().why.text, none.app.state().why.code, none.app.state().why.step], ["the door answered 409: this deployment runs no doors (no container for them)", "no_doors", "connect"], "said to its setup page, with the door's code and its step");
});

test("a door holding its owner's chat with their old agent waits for their word: connect says so, and carries it", async () => {
  const w = world({ connect: [[409, { error: "staged", message: "its owner's SimpleX chat with their old agent waits" }], [200, { started: 1, door: "juniper-sx--k3x9--00112233aabb" }]] });
  assert.equal((await w.app.connect({ name: "Juniper" }, w.job("call"))).connected, false);
  assert.deepEqual([w.app.state().why.code, w.app.state().why.step], ["staged", "connect"], "its setup page asks them");
  assert.deepEqual(await w.app.connect({ name: "Juniper", keep: true }, w.job("call")), { connected: true, started: 1 });
  assert.deepEqual(w.asked.map((a) => a.body), [{ name: "Juniper" }, { name: "Juniper", keep: true }], "their word given to the door");
  assert.equal(w.app.state().why, null);
});

test("the invitation for its owner's app is kept for its owner's query alone, never in a run's output", async () => {
  const link = "https://simplex.chat/invitation#/?v=2-7&smp=a-secret-invitation";
  const w = world({ link: [[202, {}]], unlink: [[202, {}]], state: [[200, { runner: { phase: "wanting" } }], [200, { runner: { link, short: "https://smp.example/i#short" } }]] });
  const out = await w.app.link({}, w.job("call"));
  assert.deepEqual(out, { invited: true, linked: false });
  assert.deepEqual(w.asked[0].body, { n: 1 }, "its link numbered to the door");
  assert.ok(!JSON.stringify(out).includes("secret-invitation"), "a run's output, which its agent reads, holds none");
  assert.equal(w.app.state().invitation.link, link);
  assert.deepEqual(await w.app.unlink({}, w.job("call")), { unlinked: true });
  assert.equal(w.app.state().invitation, null, "unlinked, none kept");
});

// the door's runner's state, as its door answers `state`
const runner = (r) => [200, { runner: r }];
const QR = { size: 21, dark: "10".repeat(220) + "1" };

test("a link watches for its owner's app to answer, keeps whom it linked, and lets its invitation go", async () => {
  const link = "simplex:/invitation#/?v=2-7&smp=a-secret-invitation";
  const inviting = runner({ phase: "inviting", link, short: "https://smp.example/i#short", qr: QR });
  const w = world({ link: [[202, {}]], state: [runner({ phase: "asking" }), inviting, inviting, inviting, runner({ phase: "linked", name: "Robin" })] });
  const out = await w.app.link({}, w.job("call"));
  assert.deepEqual(out, { linked: true });
  assert.ok(!JSON.stringify(out).includes("secret-invitation") && !JSON.stringify(out).includes("Robin"), "a run's output holds neither");
  const s = w.app.state();
  assert.deepEqual([s.connected, s.invitation, s.linked.name, s.why], [true, null, "Robin", null], "linked: its invitation used");
  assert.deepEqual(w.slept, [1000, 1000, 2000, 2000, 2000], "a second apart for its invitation, then the watch's waits");

  // its invitation, as kept before it was answered: its QR code whole
  const v = world({ link: [[202, {}]], state: [inviting, runner({ phase: "off" })] });
  assert.deepEqual(await v.app.link({}, v.job("call")), { invited: true, linked: false }, "unlinked meanwhile: the watch ends");
  assert.deepEqual(v.app.state().invitation.qr, QR);
  assert.equal(v.app.state().invitation.short, "https://smp.example/i#short");
  // another link asked meanwhile shows another invitation: this watch ends
  const other = world({ link: [[202, {}]], state: [inviting, runner({ phase: "inviting", link: "simplex:/invitation#/?v=2-7&smp=another" })] });
  assert.deepEqual(await other.app.link({}, other.job("call")), { invited: true, linked: false });
});

test("a link's watch is bounded, within a job's steps, and a QR code is kept only whole", async () => {
  const link = "simplex:/invitation#/?v=2-7&smp=s";
  const w = world({ link: [[202, {}]], state: Array(200).fill(runner({ phase: "inviting", link, qr: { size: 21, dark: "1".repeat(440) } })) });
  assert.deepEqual(await w.app.link({}, w.job("call")), { invited: true, linked: false });
  const steps = w.asked.length + w.slept.length + w.calls.length;
  assert.ok(steps <= 256, `a job's steps: ${steps}`);
  assert.ok(w.slept.reduce((a, b) => a + b, 0) >= 8 * 60_000, "about 8 minutes, as long as a person takes to scan");
  assert.equal(w.app.state().invitation.qr, null, "a QR code short of its square: none");
  for (const qr of [{ size: 21, dark: "2".repeat(441) }, { size: 20, dark: "1".repeat(400) }, { size: 178, dark: "1".repeat(178 * 178) }, { size: "21", dark: "1".repeat(441) }, null]) {
    const v = world({ link: [[202, {}]], state: [runner({ phase: "inviting", link, qr }), runner({ phase: "off" })] });
    await v.app.link({}, v.job("call"));
    assert.equal(v.app.state().invitation.qr, null, JSON.stringify(qr)?.slice(0, 40));
  }
});

test("a door linked already keeps whom it linked; check looks once, for its own link alone", async () => {
  const w = world({ link: [[202, {}]], state: [runner({ phase: "linked", name: "Robin" })] });
  assert.deepEqual(await w.app.link({}, w.job("call")), { linked: true });
  assert.equal(w.app.state().linked.name, "Robin");
  const c = world({ state: [runner({ phase: "inviting", link: "x" }), runner({ phase: "linked", name: "Robin" })] });
  assert.deepEqual(await c.app.check({}, c.job("call")), { linked: false });
  assert.deepEqual(await c.app.check({}, c.job("call")), { linked: true });
  assert.equal(c.app.state().linked.name, "Robin");
  // an unlink asked while check looked: what it saw is no one's
  const late = world({ unlink: [[202, {}]] });
  const job = late.job("call");
  job.fetch = async (url) => {
    assert.ok(url.endsWith("/state"));
    await late.app.asking();
    return answered(200, { runner: { phase: "linked", name: "Robin" } });
  };
  assert.deepEqual(await late.app.check({}, job), { linked: false, why: "unlinked since" });
  assert.equal(late.app.state().linked, null);
});

test("a check that reads an unlink's number keeps no link, the door not yet unlinked", async () => {
  const c = world({ state: [runner({ phase: "linked", name: "Robin" })] });
  c.app.asking({ unlink: true });
  assert.deepEqual(await c.app.check({}, c.job("call")), { linked: false, why: "unlinked since" });
  assert.equal(c.app.state().linked, null);
  // a link asked after it is kept again
  const { n } = c.app.asking({});
  assert.deepEqual(c.app.linked({ n, name: "Robin" }), { kept: true });
});

test("a step that fails says why to its setup page, until another is asked", async () => {
  const w = world({ link: [[409, { message: "not running" }], [202, {}]], state: Array(30).fill(runner({ phase: "asking" })) });
  assert.deepEqual(await w.app.link({}, w.job("call")), { invited: false, why: "the door answered 409: not running" });
  assert.equal(w.app.state().why.text, "the door answered 409: not running");
  assert.deepEqual(await w.app.link({}, w.job("call")), { invited: false, why: "no invitation yet" });
  assert.equal(w.app.state().why.text, "no invitation yet", "the newer step's");
  const u = world({ unlink: [[503, { error: "starting", message: "starting" }]] });
  assert.deepEqual(await u.app.unlink({}, u.job("call")), { unlinked: false });
  assert.deepEqual([u.app.state().why.text, u.app.state().why.code, u.app.state().why.step], ["the door answered 503: starting", "starting", "unlink"], "and which step failed, for its page to try again");
  assert.equal(w.app.state().why.step, "link");
  u.app.asking();
  assert.equal(u.app.state().why, null, "let go as another step is asked");
  // a failure of a link asked before the newest is no one's
  assert.deepEqual(u.app.failed({ n: 1, why: "late" }), { kept: false });
});

test("an invitation found after an unlink was asked is kept by no one", async () => {
  const link = "https://simplex.chat/invitation#/?v=2-7&smp=late";
  const w = world({ link: [[202, {}]], unlink: [[202, {}]] });
  // an unlink asked while the link looks for its invitation
  const answers = [async () => (await w.app.unlink({}, w.job("call")), [200, { runner: { phase: "wanting" } }]), [200, { runner: { link } }]];
  const job = w.job("call");
  const fetch = job.fetch;
  job.fetch = async (url, init) => {
    if (!url.endsWith("/state")) return fetch(url, init);
    const [status, body] = await (typeof answers[0] === "function" ? answers.shift()() : answers.shift());
    return answered(status, body);
  };
  assert.deepEqual(await w.app.link({}, job), { invited: false, why: "unlinked since" });
  assert.equal(w.app.state().invitation, null);
});

const SHA = "ab".repeat(32);
const voice = (id, text = "") => ({ ...message(id, text, "voice"), file: { sha256: SHA, name: "memo.m4a", type: "audio/mp4", size: 300000 } });

test("its owner's voice message: its file kept as one of this chat's blobs, then published as its attachment", async () => {
  const w = world({ [`file/${SHA}`]: [[200, {}, { sha256: SHA, size: 300000, type: "audio/mp4" }]] });
  assert.deepEqual(await w.app.intake(w.delivered(voice("v1")), w.job("channel")), { relayed: true, file: true });
  assert.deepEqual(w.asked.map((a) => [a.ask, a.method, a.keep ?? null, a.body]), [[`file/${SHA}`, "GET", true, null], ["kept", "POST", null, { id: "v1" }]], "kept from its own door, then said kept, by its message");
  assert.deepEqual(w.published, [{ channel: "chat", body: { text: "", to: [AGENT], relayed: BOUND.relayed, attachments: [{ sha256: SHA, size: 300000, type: "audio/mp4", name: "memo.m4a" }] }, kind: "message" }]);
  // a photo with its caption: its words and its file
  const p = world({ [`file/${SHA}`]: [[200, {}, { sha256: SHA, size: 9, type: "image/jpeg" }]] });
  await p.app.intake(p.delivered({ ...voice("v2", "my cat"), kind: "image", file: { sha256: SHA, name: "cat.jpg", type: "image/jpeg", size: 9 } }), p.job("channel"));
  assert.deepEqual([p.published[0].body.text, p.published[0].body.attachments[0].name], ["my cat", "cat.jpg"]);
});

test("a file kept by none (gone from its door, not what it names, a step that fails for good) goes as a note in its words", async () => {
  for (const answer of [[404, { error: "no_file" }], [200, {}, { sha256: "cd".repeat(32), size: 1, type: null }], new Error("StepError: hashes to something else")]) {
    const w = world({ [`file/${SHA}`]: [answer] });
    assert.deepEqual(await w.app.intake(w.delivered(voice("v1", "listen")), w.job("channel")), { relayed: true, file: false });
    assert.deepEqual(w.published[0].body, { text: "listen\n\n(I sent a file over SimpleX that did not arrive.)", to: [AGENT], relayed: BOUND.relayed }, String(answer));
    assert.ok(!w.asked.some((a) => a.ask === "kept"), "a file it does not have is never said kept");
  }
  const bad = world();
  await bad.app.intake(bad.delivered({ ...voice("v2"), file: { sha256: "nope" } }), bad.job("channel"));
  assert.deepEqual([bad.asked.length, bad.published[0].body.text], [0, "(I sent a file over SimpleX that did not arrive.)"], "a file named by no SHA-256 is asked of no one");
});

test("its asks of its door each name their body's SHA-256, and an answer damaged on its way is asked again, never used (Codex's round on 8cacd32d1)", async () => {
  const w = world({ reply: [[200, { done: true }, null, hex("another answer")], [200, { done: true }]] });
  assert.deepEqual(await w.app.mirror(w.reply(46), w.job("channel")), { sent: 1 });
  const replies = w.asked.filter((a) => a.ask === "reply");
  assert.equal(replies.length, 2, "asked again, the same ask");
  assert.ok(replies.every((a) => a.headers["x-door-sha256"] === hex(JSON.stringify(a.body))), "its body named");
  const worse = world({ reply: [1, 2, 3].map(() => [200, { done: true }, null, hex("another answer")]) });
  await assert.rejects(worse.app.mirror(worse.reply(47), worse.job("channel")), /damaged on its way 3 times/, "still damaged: its step fails, to be tried again");
});

test("its agent's reply's files are given to the door first, then sent with its text; one the door does not take stays in the chat, said so", async () => {
  const one = { sha256: "01".repeat(32), name: "plan.pdf", type: "application/pdf", size: 8 };
  const two = { sha256: "02".repeat(32), name: "photo.png", type: "image/png", size: 9 };
  const w = world({ [`file/${two.sha256}`]: [[503, { error: "files_full" }]], reply: [[200, { done: true }]] });
  assert.deepEqual(await w.app.mirror(w.reply(41, { attachments: [one, two] }), w.job("channel")), { sent: 1 });
  assert.deepEqual(w.asked.slice(0, 2).map((a) => [a.ask, a.method, a.blob, a.headers["content-type"], a.headers["x-door-for"]]), [[`file/${one.sha256}`, "PUT", one.sha256, "application/pdf", "chat:41"], [`file/${two.sha256}`, "PUT", two.sha256, "image/png", "chat:41"]], "each given as one of the chat's blobs, for its reply");
  assert.deepEqual(w.asked[2].body, { key: "chat:41", text: "It'll be sunny.\n\n(I sent a file in our chat.)", files: [one] });
  // files alone, no words
  const f = world({ reply: [[200, { done: true }]] });
  await f.app.mirror(f.reply(42, { text: "", attachments: [one] }), f.job("channel"));
  assert.deepEqual(f.asked[1].body, { key: "chat:42", text: "", files: [one] });
  // a door that sends no files (its runner older), or lost one: its text alone, said so
  for (const error of ["no_files", "no_file"]) {
    const o = world({ reply: [[409, { error }], [200, { done: true }]] });
    assert.deepEqual(await o.app.mirror(o.reply(43, { attachments: [one] }), o.job("channel")), { sent: 1 });
    assert.deepEqual(o.asked.slice(1).map((a) => a.body), [{ key: "chat:43", text: "It'll be sunny.", files: [one] }, { key: "chat:43", text: "It'll be sunny.\n\n(I sent a file in our chat.)" }], error);
  }
  // a copy the door found damaged on its way (422) is given again, its
  // reply going with it (Codex's round on 45fc87eee); damaged every time,
  // after a few, it stays in the chat, said so
  const hurt = world({ [`file/${one.sha256}`]: [[422, { error: "damaged" }], [200, { kept: one.sha256 }]], reply: [[200, { done: true }]] });
  assert.deepEqual(await hurt.app.mirror(hurt.reply(44, { attachments: [one] }), hurt.job("channel")), { sent: 1 });
  assert.deepEqual(hurt.asked.map((a) => a.ask), [`file/${one.sha256}`, `file/${one.sha256}`, "reply"]);
  assert.deepEqual(hurt.asked[2].body, { key: "chat:44", text: "It'll be sunny.", files: [one] }, "its file goes with it");
  const worse = world({ [`file/${one.sha256}`]: [[422, {}], [422, {}], [422, {}], [200, {}]], reply: [[200, { done: true }]] });
  await worse.app.mirror(worse.reply(45, { attachments: [one] }), worse.job("channel"));
  assert.deepEqual([worse.asked.filter((a) => a.ask === `file/${one.sha256}`).length, worse.asked.at(-1).body.text], [3, "It'll be sunny.\n\n(I sent a file in our chat.)"]);
  // at most a message's files
  const many = world({ reply: [[200, { done: true }]] });
  await many.app.mirror(many.reply(44, { attachments: Array.from({ length: 12 }, (_, n) => ({ ...one, sha256: String(n).padStart(2, "0").repeat(32) })) }), many.job("channel"));
  assert.equal(many.asked.filter((a) => a.method === "PUT").length, 8);
});
