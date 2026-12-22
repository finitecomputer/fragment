// What a door's chat app hears of its agent's turns beyond their replies
// (templates/simplex/applib/turn-status.mjs, every connector's: blessed.rs
// `every_connector_tells_one_way`): a turn's end stops the door's sign
// that the agent works and says a failure in plain words (FIN-489), and the
// platform's own card asking its owner says to answer it in Finite
// (FIN-1294). One way for Telegram, Slack and SimpleX, each against an
// in-memory SQLite (as a Durable Object's) and a fake of its vendor behind
// `job.fetch`, as the platform hands a job its egress.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

const BASE = "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const at = (path) => new URL(`../../../templates/${path}`, import.meta.url).href;
const Telegram = (await import(at("telegram/app.mjs"))).App;
const Slack = (await import(at("slack/app.mjs"))).App;
const SimpleX = (await import(at("simplex/app.mjs"))).App;
const status = await import(at("simplex/applib/turn-status.mjs"));

const AGENT = "npub1juniper";
const OWNER = "npub1paul";
// the chat itself: a triggered run acts as its key, the platform's card is written as it
const SELF = "npub1chatitself";
const AGENT_FRAGMENT = "juniper--k3x9";
const FRAGMENT = "juniper-door--m4p7";
const door = (via) => ({ to: AGENT, relayed: { via, for: OWNER, agent: AGENT_FRAGMENT } });
const turnOf = (seq) => createHash("sha256").update(`${AGENT_FRAGMENT}|${FRAGMENT}/chat/${seq}`).digest("hex").slice(0, 24);
const continued = (turn) => createHash("sha256").update(`continue\0${turn}`).digest("hex").slice(0, 24);

const store = () => {
  const db = new DatabaseSync(":memory:");
  return { sql: { exec: (q, ...p) => { const st = db.prepare(q); const rows = /^\s*select\b|\breturning\b/i.test(q) ? st.all(...p) : (st.run(...p), []); return { toArray: () => rows }; } } };
};

// records on `work`, as a trigger's run is handed one
const work = (seq, body, principal = AGENT) => ({ record: { channel: "work", seq, principal, body } });
const end = (seq, turn, extra = {}) => work(seq, { kind: "turn.end", turn, outcome: "idle", ...extra });
const start = (seq, turn) => work(seq, { kind: "turn.start", turn, asker: OWNER });
const ask = (seq, extra = {}, principal = SELF) => work(seq, { kind: "ask", turn: "t9", agent: AGENT, asker: OWNER, asks: OWNER, what: "delete", fragment: "recipes--k3x9", title: "Recipes", options: ["yes", "no"], expiresAt: 1, ...extra }, principal);
const FAILED = "Your agent could not finish: the script was asked to fail.";
const WAITING = "Your agent is waiting for your OK in Finite: it wants to delete “Recipes”. Answer it on the card in its chat there.";

test("a failed turn is said as the chat's page says it; one that ended as asked, or was stopped, says nothing", () => {
  assert.equal(status.ended({ kind: "turn.end", turn: "t", outcome: "error", error: "the script was asked to fail" }), FAILED);
  assert.equal(status.ended({ kind: "turn.end", turn: "t", outcome: "error", error: "lost when the computer restarted." }), "Your agent could not finish: lost when the computer restarted.", "one full stop");
  assert.equal(status.ended({ kind: "turn.end", turn: "t", outcome: "error" }), "Your agent could not finish.");
  for (const body of [{ kind: "turn.end", outcome: "idle" }, { kind: "turn.end", outcome: "stopped" }, { kind: "turn.start" }, null, "turn.end"]) assert.equal(status.ended(body), null, JSON.stringify(body));
});

test("the platform's card says what it asks, as the chat's page does, and that Finite alone answers it", () => {
  const said = (b) => status.waiting({ kind: "ask", ...b });
  assert.equal(said({ what: "delete", title: "Recipes" }), WAITING);
  assert.equal(said({ what: "delete", fragment: "recipes--k3x9" }), "Your agent is waiting for your OK in Finite: it wants to delete “recipes--k3x9”. Answer it on the card in its chat there.");
  assert.equal(said({ what: "cap", title: "Recipes", micros: 5_000_000 }), "Your agent is waiting for your OK in Finite: it wants to set “Recipes”'s cap to $5. Answer it on the card in its chat there.");
  assert.equal(said({ what: "cap", title: "Recipes", micros: null }), "Your agent is waiting for your OK in Finite: it wants to set “Recipes”'s cap to the default. Answer it on the card in its chat there.");
  assert.equal(said({ what: "spend" }), "Your agent is waiting for your OK in Finite: it wants to spend your credit. Answer it on the card in its chat there.");
  assert.equal(said({ what: "accounts", elsewhere: true }), "Your agent is waiting for your OK in Finite: it wants to use your accounts in another chat. Answer it on the card in its chat there.");
  assert.equal(said({ what: "a kind to come" }), "Your agent is waiting for your OK in Finite. Answer it on the card in its chat there.");
});

test("a door takes its bound agent's own turns and the platform's own card, never another member's, nor a card an agent writes", () => {
  const d = door("telegram");
  const on = (r) => status.onWork(r.record, d, SELF);
  assert.deepEqual(on(end(1, "t1", { outcome: "error", error: "the script was asked to fail" })), { kind: "end", turn: "t1", text: FAILED });
  assert.deepEqual(on(end(2, "t1")), { kind: "end", turn: "t1", text: null });
  assert.deepEqual(on(start(3, "t1")), { kind: "start", turn: "t1" });
  assert.deepEqual(on(ask(4)), { kind: "ask", text: WAITING });
  assert.deepEqual(on(work(5, { kind: "turn.end", turn: "t1", outcome: "error" }, "npub1other")), { why: "not its bound agent's" });
  assert.deepEqual(on(ask(6, {}, AGENT)), { why: "not the platform's card" }, "an agent writing the card's shape is no card");
  assert.deepEqual(on(ask(7, { agent: "npub1other" })), { why: "not its bound agent's" });
  assert.deepEqual(on(ask(8, { asks: "npub1someone" })), { why: "it asks someone else" });
  assert.deepEqual(on(work(9, { kind: "turn.end", outcome: "idle" })), { why: "not a turn's" });
  assert.deepEqual(on(work(10, { kind: "turn.step", turn: "t1" })), { why: "nothing its door tells" });
  assert.deepEqual(status.onWork(ask(11).record, d, undefined), { why: "not the platform's card" }, "a run that names no key of its own takes no card");
  // a door that shows buttons and a menu (Telegram's): its agent's closures and menu, never another's
  assert.deepEqual(on(work(12, { kind: "turn.prompt.closed", turn: "t1", prompt: "p-1", outcome: "answered" })), { kind: "closed", turn: "t1" });
  assert.deepEqual(on(work(13, { kind: "turn.prompt.closed", turn: "t1", prompt: "p-1" }, "npub1other")), { why: "not its bound agent's" });
  assert.deepEqual(on(work(14, { kind: "commands", agent: AGENT, commands: [] })), { kind: "menu" });
  assert.deepEqual(on(work(15, { kind: "commands", agent: "npub1other", commands: [] }, "npub1other")), { why: "not its bound agent's" });
  assert.deepEqual(on(work(16, { kind: "commands", agent: AGENT, commands: [] }, SELF)), { why: "not its bound agent's" }, "the platform writes no menu");
});

test("every connector's mirror runs on its agent's questions, turns' ends and the platform's card, from whoever wrote them (the platform's card is no member's)", () => {
  for (const c of ["telegram", "slack", "simplex"]) {
    const m = JSON.parse(readFileSync(new URL(`../../../templates/${c}/fragment.json`, import.meta.url), "utf8"));
    const onWork = m.triggers.filter((t) => t.channel === "work");
    assert.equal(onWork.length, 1, c);
    assert.equal(onWork[0].run, "mirror", c);
    assert.equal(onWork[0].from, undefined, `${c}: the platform's card is written by no member`);
    for (const k of ["turn.prompt", "turn.end", "ask"]) assert.ok(onWork[0].kinds.includes(k), `${c} takes ${k}`);
  }
});

// ---- Telegram: its typing stops as the turn ends; a failure is said

const PAUL_TG = { id: 424242, is_bot: false, first_name: "Paul" };
const CHAT_TG = { id: 424242, type: "private", first_name: "Paul" };
function telegram({ storage = store(), answer = () => null } = {}) {
  const app = new Telegram({ storage }, {});
  app.put("bot", { id: 7, username: "maple_bot" });
  app.put("paired", { user: PAUL_TG.id, chat: CHAT_TG.id, name: "Paul", bot: 7 });
  const w = { app, storage, sent: [], published: [], ops: [] };
  w.job = (via = "channel") => ({
    via,
    door: door("telegram"),
    principal: SELF,
    fragment: FRAGMENT,
    call: async (op, input) => (w.ops.push([op, input]), w.app[op](input, { agent: null })),
    fetch: async (url, init) => {
      const method = new URL(url).pathname.split("/").pop();
      w.sent.push({ method, ...(init?.body ? JSON.parse(init.body) : {}) });
      return answer(method) ?? { ok: true, status: 200, json: () => ({ ok: true, result: {} }) };
    },
    publish: async (channel, body, kind) => {
      w.published.push({ channel, body, kind });
      return { seq: w.published.length };
    },
    sleep: async () => {},
  });
  let update = 1000;
  w.say = async (text) => {
    await w.app.intake({ record: { body: { payload: { update_id: update++, message: { message_id: update, from: PAUL_TG, chat: CHAT_TG, date: 1790000000, text } } } } }, w.job());
    return w.app.get("typing").id;
  };
  w.typing = (id) => w.app.owed({ id, chat: CHAT_TG.id }).typing;
  // typing runs started since `from` (by intake, or again by a turn's start)
  w.typed = (from = 0) => w.ops.slice(from).filter(([op]) => op === "typing").map(([, input]) => input);
  w.texts = () => w.sent.filter((s) => s.method === "sendMessage").map((s) => s.text);
  return w;
}

test("a message relayed from Telegram: its turn's end stops the bot typing, and a turn that said nothing sends nothing (FIN-489)", async () => {
  const w = telegram();
  const id = await w.say("end this turn with exactly [silent]");
  assert.equal(w.typing(id), true, "typing while its agent works");
  w.sent.length = 0;
  assert.deepEqual(await w.app.mirror(end(5, turnOf(1)), w.job()), { sent: 0, ended: true });
  assert.equal(w.typing(id), false, "typing stops as its turn ends, not minutes later");
  assert.deepEqual(w.sent, [], "nothing said of a turn that ended as asked");
});

test("a turn that fails says so in Telegram, in plain words, and stops the typing", async () => {
  const w = telegram();
  const id = await w.say("the message that fails");
  w.sent.length = 0;
  assert.deepEqual(await w.app.mirror(end(5, turnOf(1), { outcome: "error", error: "the script was asked to fail" }), w.job()), { sent: 1, ended: true });
  assert.deepEqual(w.sent, [{ method: "sendMessage", chat_id: CHAT_TG.id, text: FAILED }]);
  assert.equal(w.typing(id), false);
});

test("typing follows its agent's work here, whichever turn it is: a message sent while a turn runs is worked on until the work ends, shown again as the next turn starts; another agent's turn changes nothing", async () => {
  const w = telegram();
  await w.say("first");
  await w.app.mirror(start(2, turnOf(1)), w.job());
  const second = await w.say("second");
  w.sent.length = 0;
  assert.equal(w.typing(second), true, "its agent is at work");
  await w.app.mirror(work(3, { kind: "turn.end", turn: "cafe00000000000000000009", outcome: "idle" }, "npub1other"), w.job());
  assert.equal(w.typing(second), true, "another agent's end is nothing of its");
  // the first turn's answer, then its end: the second message waits its turn
  await w.app.mirror({ record: { channel: "chat", seq: 4, principal: AGENT, body: { turn: turnOf(1), text: "first, done" } } }, w.job());
  await w.app.mirror(end(5, turnOf(1)), w.job());
  assert.equal(w.typing(second), false, "between turns, no work shows");
  const from = w.ops.length;
  assert.deepEqual(await w.app.mirror(start(6, turnOf(2)), w.job()), { sent: 0, started: true, typing: true });
  const again = second + 1;
  assert.deepEqual(w.typed(from), [{ id: again, chat: CHAT_TG.id }], "its turn starting shows it typing again, in a run of its own");
  assert.equal(w.typing(again), true);
  await w.app.mirror(end(7, turnOf(2)), w.job());
  assert.equal(w.typing(again), false, "its turn's end stops it");
  assert.deepEqual(w.texts(), [], "nothing said of turns that ended as asked");
});

test("an answer in words to its agent's question is worked on by the turn that asked: its end stops the typing, and says no message went unpicked (Codex)", async () => {
  const w = telegram();
  await w.say("name my app");
  await w.app.mirror(start(2, turnOf(1)), w.job());
  await w.app.mirror(work(3, { kind: "turn.prompt", turn: turnOf(1), prompt: "p-1", text: "What should I call it?", options: [{ id: "other", label: "Something else", words: true }], asks: OWNER }), w.job());
  const answer = await w.say("Mint");
  assert.equal(w.typing(answer), true, "the turn that asked works on it");
  w.sent.length = 0;
  await w.app.mirror(end(5, turnOf(1), { outcome: "error", error: "the script was asked to fail" }), w.job());
  assert.equal(w.typing(answer), false, "the turn it answered ended");
  const out = await w.app.typing({ chat: CHAT_TG.id, id: answer }, w.job("job"));
  assert.equal(out.why, "answered");
  assert.deepEqual(w.texts(), [FAILED], "a failure said once, and never that its agent hasn't picked it up");
});

test("a turn a restart cut, then continued: its end says so as the chat's page does, and its continuation shows the bot typing again (Codex)", async () => {
  const w = telegram();
  const id = await w.say("a long one");
  await w.app.mirror(start(2, turnOf(1)), w.job());
  w.sent.length = 0;
  await w.app.mirror(end(3, turnOf(1), { outcome: "error", error: "lost when the computer restarted" }), w.job());
  assert.equal(w.typing(id), false);
  const from = w.ops.length;
  await w.app.mirror(start(4, continued(turnOf(1))), w.job());
  assert.deepEqual(w.typed(from), [{ id: id + 1, chat: CHAT_TG.id }]);
  assert.equal(w.typing(id + 1), true, "its continuation works on it");
  assert.equal(w.typing(id), false, "under a new run: the one its cut turn's end stopped shows nothing more");
  await w.app.mirror({ record: { channel: "chat", seq: 5, principal: AGENT, body: { turn: continued(turnOf(1)), text: "done after all" } } }, w.job());
  assert.equal(w.typing(id + 1), false);
  assert.deepEqual(w.texts(), ["Your agent could not finish: lost when the computer restarted."]);
});

test("a turn's end heard before its start (their runs raced) still ends it: the start, late, shows nothing again", async () => {
  const w = telegram();
  const id = await w.say("hello");
  await w.app.mirror(end(3, turnOf(1)), w.job());
  const from = w.ops.length;
  assert.deepEqual(await w.app.mirror(start(2, turnOf(1)), w.job()), { sent: 0, started: true, typing: false });
  assert.deepEqual(w.typed(from), []);
  assert.equal(w.typing(id), false);
});

test("turns' records heard out of order (their runs raced) change nothing of the newest: a late start or end of the turn before, or a late reply of its, leaves the running turn's typing on (Codex)", async () => {
  const w = telegram();
  const id = await w.say("hello");
  await w.app.mirror(start(5, "b0000000000000000000000b"), w.job());
  await w.app.mirror(start(3, "a0000000000000000000000a"), w.job());
  await w.app.mirror(end(4, "a0000000000000000000000a"), w.job());
  assert.equal(w.typing(id), true, "turn b still runs");
  await w.app.mirror({ record: { channel: "chat", seq: 2, principal: AGENT, body: { turn: "a0000000000000000000000a", text: "a's late answer" } } }, w.job());
  assert.equal(w.typing(id), true, "an answer of the turn before stops nothing of b's");
  await w.app.mirror({ record: { channel: "chat", seq: 3, principal: AGENT, body: { turn: "b0000000000000000000000b", text: "b's answer" } } }, w.job());
  assert.equal(w.typing(id), false, "b's own does");
});

test("typing shown again is one run: the run its turn's end stopped stays stopped, and a row an older release kept, or a message from an account paired no longer, shows nothing again (Codex)", async () => {
  const w = telegram();
  const id = await w.say("hello");
  await w.app.mirror(start(2, turnOf(1)), w.job());
  await w.app.mirror(end(3, turnOf(1)), w.job());
  await w.app.mirror(start(4, continued(turnOf(1))), w.job());
  w.sent.length = 0;
  assert.deepEqual(await w.app.typing({ chat: CHAT_TG.id, id }, w.job("job")), { rounds: 0, why: "answered" }, "the first run, waking from its sleep, stops: the new one shows it");
  assert.deepEqual(w.sent, []);

  // an older release's row: no time, no chat
  const old = telegram();
  old.app.put("typing", { id: 9, answered: true });
  const from = old.ops.length;
  assert.deepEqual(await old.app.mirror(start(2, turnOf(1)), old.job()), { sent: 0, started: true, typing: false });
  assert.deepEqual(old.typed(from), [], "a message from before this release is no message worked on now");

  // its account unpaired, another paired, then a continuation
  const re = telegram();
  const mine = await re.say("hello");
  await re.app.mirror(end(2, turnOf(1)), re.job());
  re.app.unpair({}, { agent: null });
  re.app.put("paired", { user: 77, chat: 77, name: "Sam", bot: 7 });
  const at = re.ops.length;
  assert.deepEqual(await re.app.mirror(start(3, continued(turnOf(1))), re.job()), { sent: 0, started: true, typing: false });
  assert.deepEqual(re.typed(at), [], "the account paired now never sees typing for another's message");
  assert.equal(re.app.owed({ id: mine, chat: CHAT_TG.id }).typing, false);
});

test("typing for an account unpaired meanwhile stops, and tells it nothing (Codex)", async () => {
  const w = telegram();
  const id = await w.say("hello");
  w.app.unpair({}, { agent: null });
  w.sent.length = 0;
  const out = await w.app.typing({ chat: CHAT_TG.id, id }, w.job("job"));
  assert.deepEqual(out, { rounds: 0, why: "unpaired" });
  assert.deepEqual(w.sent, [], "no typing, and no word that its agent hasn't picked it up");
});
test("a turn a restart cut is said as the chat's page says it, and its continuation's end stops the typing too", async () => {
  const w = telegram();
  const id = await w.say("a long one");
  w.sent.length = 0;
  await w.app.mirror(end(5, turnOf(1), { outcome: "error", error: "lost when the computer restarted" }), w.job());
  assert.deepEqual(w.texts(), ["Your agent could not finish: lost when the computer restarted."]);
  assert.equal(w.typing(id), false);
  const again = await w.say("another");
  await w.app.mirror(end(6, continued(turnOf(2))), w.job());
  assert.equal(w.typing(again), false, "a continuation is its message's turn");
});

test("what typing waits on outlives the connector's own restart: its turn's end, heard by a fresh object on the same storage, still stops it", async () => {
  const w = telegram();
  const id = await w.say("hello");
  w.app = new Telegram({ storage: w.storage }, {});
  await w.app.mirror(end(5, turnOf(1)), w.job());
  assert.equal(w.typing(id), false);
});

test("a turn's end heard again, or after its reply already stopped the typing, changes nothing and says nothing more", async () => {
  const w = telegram();
  const id = await w.say("hello");
  await w.app.mirror({ record: { channel: "chat", seq: 2, principal: AGENT, body: { turn: turnOf(1), text: "hi" } } }, w.job());
  w.sent.length = 0;
  await w.app.mirror(end(5, turnOf(1)), w.job());
  await w.app.mirror(end(5, turnOf(1)), w.job());
  assert.equal(w.typing(id), false);
  assert.deepEqual(w.sent, []);
});

test("typing that runs out before its agent starts on the message says so, pointing to Finite; one whose turn started stops quietly", async () => {
  const unstarted = telegram();
  const id = await unstarted.say("hello");
  unstarted.sent.length = 0;
  const out = await unstarted.app.typing({ chat: CHAT_TG.id, id }, unstarted.job("job"));
  assert.equal(out.why, "cap");
  assert.deepEqual(unstarted.texts(), [status.NOT_PICKED_UP], "the chat page's own line, once, after its typing");
  assert.equal(unstarted.sent.filter((s) => s.method === "sendChatAction").length, out.rounds);

  const started = telegram();
  const sid = await started.say("hello");
  await started.app.mirror(start(4, turnOf(1)), started.job());
  started.sent.length = 0;
  assert.equal((await started.app.typing({ chat: CHAT_TG.id, id: sid }, started.job("job"))).why, "cap");
  assert.deepEqual(started.texts(), [], "a long turn is no turn not picked up");
});

test("the platform's card for its owner says to answer it in Finite, the typing kept on; one an agent writes, or for someone else, sends nothing", async () => {
  const w = telegram();
  const id = await w.say("delete my recipes app");
  w.sent.length = 0;
  assert.deepEqual(await w.app.mirror(ask(5), w.job()), { sent: 1 });
  assert.deepEqual(w.sent, [{ method: "sendMessage", chat_id: CHAT_TG.id, text: WAITING }]);
  assert.equal(w.typing(id), true, "its turn goes on, asking");
  w.sent.length = 0;
  for (const [r, why] of [[ask(6, {}, AGENT), "not the platform's card"], [ask(7, { asks: "npub1someone" }), "it asks someone else"]]) assert.equal((await w.app.mirror(r, w.job())).why, why);
  assert.deepEqual(w.sent, []);
});

// ---- Slack: 👀 off as the turn ends; a failure said in its thread

const PAUL_SL = "U0PAUL";
const MAPLE_SL = "U0MAPLE";
function slack() {
  const app = new Slack({ storage: store() }, {});
  const owner = { agent: null };
  const w = { app, calls: [], published: [] };
  w.job = (via = "channel") => ({
    via,
    door: door("slack"),
    principal: SELF,
    fragment: FRAGMENT,
    call: async (op, input) => app[op](input, owner),
    fetch: async (url, init) => {
      const u = new URL(url);
      const method = u.pathname.replace("/api/", "");
      const body = init?.body ? JSON.parse(init.body) : Object.fromEntries(u.searchParams);
      w.calls.push({ method, body });
      const answer = method === "auth.test" ? { ok: true, team_id: "T0TEAM", team: "Acme", user_id: "U0BOT", user: "juniper" } : method === "users.info" ? { ok: true, user: { name: body.user, profile: { display_name: body.user === PAUL_SL ? "Paul" : "Maple" } } } : { ok: true, ts: "1790000099.000100", messages: [] };
      return { ok: true, status: 200, json: () => answer };
    },
    publish: async (channel, body, kind) => {
      w.published.push({ channel, body, kind });
      return { seq: w.published.length };
    },
    sleep: async () => {},
  });
  const event = (e) => ({ body: { source: "external", payload: { type: "event_callback", team_id: "T0TEAM", event_id: `Ev${e.ts}`, event: e } } });
  w.ready = async () => {
    await app.connect({ api: "https://slack.example" }, w.job("call"));
    const { code } = app.pair({}, owner);
    await app.intake({ record: event({ type: "message", user: PAUL_SL, text: `pair ${code}`, ts: "1790000001.000100", channel: `D${PAUL_SL}`, channel_type: "im" }) }, w.job());
    app.confirm({ user: PAUL_SL }, owner);
    w.published.length = 0;
    w.calls.length = 0;
    return w;
  };
  w.mention = (text, ts) => app.intake({ record: event({ type: "app_mention", user: MAPLE_SL, text: `<@U0BOT> ${text}`, ts, channel: "C0DEPLOY", channel_type: "channel" }) }, w.job());
  w.posts = () => w.calls.filter((c) => c.method === "chat.postMessage").map((c) => [c.body.channel, c.body.thread_ts, c.body.markdown_text]);
  w.eyesOff = () => w.calls.filter((c) => c.method === "reactions.remove").map((c) => [c.body.channel, c.body.timestamp]);
  return w;
}

test("in Slack a turn's end takes its 👀 off, a turn that said nothing saying nothing, one that failed saying so in its thread, by its bot's name", async () => {
  const w = await slack().ready();
  await w.mention("stay quiet", "1790000300.000100");
  await w.mention("fail please", "1790000301.000100");
  w.calls.length = 0;
  assert.deepEqual(await w.app.mirror(end(5, turnOf(1)), w.job()), { sent: 0, ended: true });
  assert.deepEqual([w.posts(), w.eyesOff()], [[], [["C0DEPLOY", "1790000300.000100"]]], "👀 off; nothing said");
  w.calls.length = 0;
  assert.deepEqual(await w.app.mirror(end(6, turnOf(2), { outcome: "error", error: "the script was asked to fail" }), w.job()), { sent: 1, ended: true });
  // a room's people know the agent by its bot's name: never "your agent" to them
  const failed = "juniper could not finish: the script was asked to fail.";
  assert.deepEqual([w.posts(), w.eyesOff()], [[["C0DEPLOY", "1790000301.000100", failed]], [["C0DEPLOY", "1790000301.000100"]]]);
  w.calls.length = 0;
  // a failed turn of no message here (its owner's, from the chat itself): their DM
  await w.app.mirror(end(7, "cafe00000000000000000001", { outcome: "error", error: "the script was asked to fail" }), w.job());
  assert.deepEqual([w.posts(), w.eyesOff()], [[[`D${PAUL_SL}`, undefined, failed]], []]);
});

test("in Slack a turn that answers takes its 👀 off once, as it ends, never as its reply goes", async () => {
  const w = await slack().ready();
  await w.mention("is it green?", "1790000300.000100");
  w.calls.length = 0;
  const reply = { record: { channel: "chat", seq: 4, principal: AGENT, body: { kind: "message", text: "Green.", turn: turnOf(1), room: "C0DEPLOY" } } };
  assert.deepEqual(await w.app.mirror(reply, w.job()), { sent: 1 });
  assert.deepEqual([w.posts(), w.eyesOff()], [[["C0DEPLOY", "1790000300.000100", "Green."]], []], "its reply leaves 👀 for its end");
  w.calls.length = 0;
  assert.deepEqual(await w.app.mirror(end(5, turnOf(1)), w.job()), { sent: 0, ended: true });
  assert.deepEqual([w.posts(), w.eyesOff()], [[], [["C0DEPLOY", "1790000300.000100"]]], "its end takes it off");
});

test("in Slack a turn's end that comes before its message's intake kept where it was asked waits a moment for it, so 👀 comes off there and a failure is said in its thread (Codex)", async () => {
  const w = await slack().ready();
  await w.mention("fail fast", "1790000302.000100");
  // its intake publishes, then keeps where it was asked: a fast end meets neither yet
  const kept = w.app.ctx.storage.sql.exec("SELECT turn, channel, thread, ts FROM turns").toArray();
  w.app.ctx.storage.sql.exec("DELETE FROM turns");
  w.calls.length = 0;
  const job = { ...w.job(), sleep: async () => { for (const k of kept) w.app.took(k); } };
  assert.deepEqual(await w.app.mirror(end(5, turnOf(1), { outcome: "error", error: "the script was asked to fail" }), job), { sent: 1, ended: true });
  assert.deepEqual([w.posts(), w.eyesOff()], [[["C0DEPLOY", "1790000302.000100", "juniper could not finish: the script was asked to fail."]], [["C0DEPLOY", "1790000302.000100"]]]);
});

test("in Slack the platform's card for its owner goes to their DM; one an agent writes goes nowhere", async () => {
  const w = await slack().ready();
  assert.deepEqual(await w.app.mirror(ask(5), w.job()), { sent: 1 });
  assert.deepEqual(w.posts(), [[`D${PAUL_SL}`, undefined, WAITING]]);
  w.calls.length = 0;
  assert.equal((await w.app.mirror(ask(6, {}, AGENT), w.job())).why, "not the platform's card");
  assert.deepEqual(w.calls, []);
});

// ---- SimpleX: a failure, and the platform's card, through its door

function simplex() {
  const app = new SimpleX({ storage: store() }, {});
  app.connected({ door: "juniper-sx--k3x9--0123456789ab" });
  const w = { app, asked: [] };
  w.job = (via = "channel") => ({
    via,
    door: door("simplex"),
    principal: SELF,
    fragment: FRAGMENT,
    call: async (op, input) => app[op](input, { agent: null }),
    fetch: async (url, init = {}) => {
      w.asked.push({ ask: new URL(url).pathname.slice(1), body: init.body ? JSON.parse(init.body) : null });
      const body = { done: true };
      return { ok: true, status: 200, json: () => body, text: () => JSON.stringify(body), headers: new Headers({ "x-door-sha256": createHash("sha256").update(JSON.stringify(body)).digest("hex") }) };
    },
    sleep: async () => {},
  });
  return w;
}

test("through SimpleX a failed turn is said by its record's key, a turn that ended as asked says nothing, and the platform's card says to answer it in Finite", async () => {
  const w = simplex();
  assert.deepEqual(await w.app.mirror(end(5, "t1"), w.job()), { sent: 0, ended: true });
  assert.deepEqual(w.asked, []);
  assert.deepEqual(await w.app.mirror(end(6, "t1", { outcome: "error", error: "the script was asked to fail" }), w.job()), { sent: 1, ended: true });
  assert.deepEqual(await w.app.mirror(ask(7), w.job()), { sent: 1 });
  assert.deepEqual(w.asked.map((a) => [a.ask, a.body]), [["reply", { key: "work:6", text: FAILED }], ["reply", { key: "work:7", text: WAITING }]]);
  w.asked.length = 0;
  assert.equal((await w.app.mirror(ask(8, {}, AGENT), w.job())).why, "not the platform's card");
  assert.deepEqual(w.asked, []);
});
