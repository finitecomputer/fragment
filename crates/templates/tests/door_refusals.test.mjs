// A door that stops working says so (FIN-1294, B2): a refusal its
// platform gives again however often it is asked (Telegram's 401, 403 and
// "chat not found"; Slack's token or a room refused) ends a connector's
// run, which returns saying so and keeps it as its door's trouble
// (`state().refused`, which Settings shows), never thrown: a thrown run is
// held, and five held in ten minutes pause its trigger for good
// (cell/src/jobs.rs, AUTO_PAUSE_HELD). Any other failure still fails its
// step, to be tried again. Its trouble goes when its platform delivers
// again, or it connects or pairs again. Against an in-memory SQLite (as a
// Durable Object's) and fakes of Telegram's and Slack's APIs behind
// `job.fetch`, as the platform hands a job its egress.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

const BASE = "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const at = (path) => new URL(`../../../templates/${path}`, import.meta.url);
const { App: Telegram } = await import(at("telegram/app.mjs").href);
const { App: Slack } = await import(at("slack/app.mjs").href);

const TOKEN = "Telegram refused your bot's token: set it up again.";
const BLOCKED = "Your Telegram account blocked the bot: unblock it in Telegram.";
const GONE = "Telegram can't reach your paired account: pair it again.";
const SLACK_TOKEN = "Slack refused your app's token: set it up again.";
const SLACK_ROOM = "Slack wouldn't take your agent's reply in a channel: add its app to that channel again.";

const store = () => {
  const db = new DatabaseSync(":memory:");
  return { sql: { exec: (q, ...p) => { const st = db.prepare(q); const rows = /^\s*select\b|\breturning\b/i.test(q) ? st.all(...p) : (st.run(...p), []); return { toArray: () => rows }; } } };
};

// ---- Telegram ----

const PAUL = { id: 424242, is_bot: false, first_name: "Paul" };
const PAUL_CHAT = { id: 424242, type: "private", first_name: "Paul" };
const SAM = { id: 77, is_bot: false, first_name: "Sam" };
const SAM_CHAT = { id: 77, type: "private", first_name: "Sam" };
const DOOR = { to: "npub1juniper", relayed: { via: "telegram", for: "npub1paul", agent: "juniper--k3x9" } };
const refusal = (status, description, code = status) => ({ ok: false, status, json: () => ({ ok: false, error_code: code, description }) });
const fine = (result = { message_id: 1 }) => ({ ok: true, status: 200, json: () => ({ ok: true, result }) });

// a Telegram connector, connected and paired, on `storage` (a fresh one,
// or another's: its object started again); Telegram as `answer` says for
// each method (fine when it says nothing)
function telegram({ storage = store(), answer = () => null } = {}) {
  const app = new Telegram({ storage }, {});
  const sent = [];
  const published = [];
  const owner = { agent: null };
  const job = (via = "channel") => ({
    via,
    fragment: "juniper-telegram--k3x9",
    door: DOOR,
    call: async (op, input) => app[op](input, owner),
    fetch: async (url, init) => {
      const method = new URL(url).pathname.split("/").pop();
      sent.push({ method, ...(init?.body ? JSON.parse(init.body) : {}) });
      return answer(method) ?? fine(method === "getMe" ? { id: 7, username: "maple_bot" } : { message_id: sent.length });
    },
    publish: async (channel, body, kind) => {
      published.push({ channel, body, kind });
      return { seq: published.length };
    },
    sleep: async () => {},
  });
  const reply = (text = "**Hello**") => app.mirror({ record: { channel: "chat", seq: 11, principal: DOOR.to, body: { turn: "t1", text } } }, job());
  let update = 5000;
  const deliver = (from, chat, text) => app.intake({ record: { body: { payload: { update_id: update++, message: { message_id: update, from, chat, date: 1790000000, text } } } } }, job());
  return { app, sent, published, reply, deliver, job, storage };
}

function connected(t) {
  t.app.put("bot", { id: 7, username: "maple_bot" });
  t.app.put("paired", { user: PAUL.id, chat: PAUL_CHAT.id, name: "Paul", bot: 7 });
  // its webhook takes what a connect now sets it to take (#1940): no
  // subscribing again on its first run
  t.app.put("updates", ["message", "edited_message", "callback_query"]);
  return t;
}

test("Telegram: a revoked token ends a reply's run, which returns saying so and keeps it as its door's trouble, never thrown", async () => {
  const t = connected(telegram({ answer: () => refusal(401, "Unauthorized") }));
  assert.deepEqual(await t.reply(), { sent: 0, why: "refused", refused: TOKEN });
  assert.deepEqual(t.sent.map((s) => s.method), ["sendRichMessage"], "no plain sendMessage after: it would be refused the same");
  assert.equal(t.app.state().refused, TOKEN);
  assert.equal(t.app.state().error, null, "its connect's word is its own");
});

test("Telegram: a bot blocked, an account gone, or its chat not found are said in their own words", async () => {
  for (const [answer, said] of [
    [refusal(403, "Forbidden: bot was blocked by the user"), BLOCKED],
    [refusal(403, "Forbidden: user is deactivated"), GONE],
    [refusal(400, "Bad Request: chat not found"), GONE],
  ]) {
    const t = connected(telegram({ answer: () => answer }));
    assert.deepEqual(await t.reply(), { sent: 0, why: "refused", refused: said });
    assert.equal(t.app.state().refused, said);
  }
});

test("Telegram: a question or a turn's failure its owner is told meets the same refusal the same way", async () => {
  const t = connected(telegram({ answer: () => refusal(401, "Unauthorized") }));
  const prompt = { kind: "turn.prompt", turn: "t1", agent: "juniper--k3x9", asks: DOOR.relayed.for, prompt: "p1", question: "Ship it?", options: [{ label: "Yes" }] };
  const out = await t.app.mirror({ record: { channel: "work", seq: 4, principal: DOOR.to, body: prompt } }, t.job());
  assert.deepEqual(out, { sent: 0, why: "refused", refused: TOKEN });
  assert.equal(t.app.state().refused, TOKEN);
  // its choices as buttons, where its webhook takes their taps: the same
  const b = connected(telegram({ answer: (method) => (method === "sendMessage" ? refusal(403, "Forbidden: bot was blocked by the user") : null) }));
  // its agent's menu takes a tap's answer (#1940)
  b.app.menu({ agent: DOOR.to, commands: [], relays: ["stop", "command", "prompt_response"], seq: 1 });
  const card = { ...prompt, options: [{ id: "yes", label: "Yes" }, { id: "no", label: "No" }] };
  assert.deepEqual(await b.app.mirror({ record: { channel: "work", seq: 5, principal: DOOR.to, body: card } }, b.job()), { sent: 0, why: "refused", refused: BLOCKED });
  assert.ok(b.sent.some((x) => x.method === "sendMessage" && x.reply_markup?.inline_keyboard?.length === 2), "it went as buttons");
  assert.equal(b.app.state().refused, BLOCKED);
});

test("Telegram: anything else still fails its step, to be tried again, and is no trouble of its door's", async () => {
  for (const answer of [refusal(500, "Internal Server Error"), refusal(429, "Too Many Requests: retry after 5"), refusal(500, "Bad Request: chat not found", 400)]) {
    const t = connected(telegram({ answer: () => answer }));
    await assert.rejects(() => t.reply(), /sendRichMessage:/);
    assert.equal(t.app.state().refused, null);
  }
});

test("Telegram: the same refusal again is the same trouble, ended by what mends it: a token by a connect; the rest by Telegram delivering again, or a pairing", async () => {
  let refused = refusal(401, "Unauthorized");
  const t = connected(telegram({ answer: (method) => (refused && method.startsWith("send") && method !== "sendChatAction" ? refused : null) }));
  await t.reply();
  await t.reply();
  assert.equal(t.app.state().refused, TOKEN);
  // Telegram still delivers to its bot: no word that its token is good
  assert.equal((await t.deliver(PAUL, PAUL_CHAT, "still there?")).relayed, true);
  assert.equal(t.app.state().refused, TOKEN);
  refused = null;
  assert.deepEqual(await t.app.connect({ platform: "https://finite.example" }, t.job("call")), { connected: true, bot: "maple_bot" });
  assert.equal(t.app.state().refused, null);
  // blocked, then unblocked: its owner's next message reached it
  refused = refusal(403, "Forbidden: bot was blocked by the user");
  await t.reply();
  assert.equal(t.app.state().refused, BLOCKED);
  refused = null;
  // anyone else's message says nothing of its owner's chat
  assert.deepEqual(await t.deliver(SAM, SAM_CHAT, "hi"), { ignored: "not its owner's" });
  assert.equal(t.app.state().refused, BLOCKED, "a stranger's message mends no trouble of its owner's chat");
  assert.equal((await t.deliver(PAUL, PAUL_CHAT, "unblocked")).relayed, true);
  assert.equal(t.app.state().refused, null);
  // a pairing mends no token
  refused = refusal(401, "Unauthorized");
  await t.reply();
  const pairs = () => {
    t.app.put("pairing", { nonce: "n", code: "123456", expires: Date.now() + 60_000, link: "l", candidate: { user: PAUL.id, chat: PAUL_CHAT.id, name: "Paul" }, misses: 0 });
    t.app.confirm({ user: PAUL.id }, { agent: null });
  };
  pairs();
  assert.equal(t.app.state().refused, TOKEN);
  refused = null;
  await t.app.connect({ platform: "https://finite.example" }, t.job("call"));
  // its account gone, then another paired
  refused = refusal(400, "Bad Request: chat not found");
  await t.reply();
  assert.equal(t.app.state().refused, GONE);
  pairs();
  assert.equal(t.app.state().refused, null);
});

test("Telegram: its trouble outlives its object starting again", async () => {
  const t = connected(telegram({ answer: () => refusal(401, "Unauthorized") }));
  await t.reply();
  assert.equal(telegram({ storage: t.storage }).app.state().refused, TOKEN);
});

test("Telegram: intake's own words to Telegram, refused, end its run quietly, its message relayed all the same, and keep no trouble", async () => {
  // a stranger who blocked the bot is told nothing, and no door's trouble
  const t = connected(telegram({ answer: (method) => (method === "sendMessage" ? refusal(403, "Forbidden: bot was blocked by the user") : null) }));
  assert.deepEqual(await t.deliver(SAM, SAM_CHAT, "/start"), { ignored: "not its owner's", told: "how to pair" });
  // its owner's note that a poll isn't carried, refused
  const poll = await t.app.intake({ record: { body: { payload: { update_id: 9001, message: { message_id: 1, from: PAUL, chat: PAUL_CHAT, date: 1790000000, poll: { id: "p", question: "Lunch?" } } } } } }, t.job());
  assert.deepEqual(poll, { ignored: "not text or a file" });
  assert.equal(t.app.state().refused, null);
  // and an outage past the platform's tries: a note that can't go is no
  // reason to hold its run (five held would pause every message after it)
  const down = connected(telegram({ answer: () => refusal(502, "Bad Gateway") }));
  const late = await down.app.intake({ record: { body: { payload: { update_id: 9002, message: { message_id: 2, from: PAUL, chat: PAUL_CHAT, date: 1790000000, poll: { id: "p", question: "Lunch?" } } } } } }, down.job());
  assert.deepEqual(late, { ignored: "not text or a file" });
  assert.equal((await down.deliver(PAUL, PAUL_CHAT, "hello")).relayed, true);
  assert.equal(down.published.length, 1);
});

// ---- Slack ----

const TEAM = "T0TEAM";
const BOT = "U0BOT";
const SPAUL = "U0PAUL";

// a Slack connector, connected and paired, on `storage`; Slack as `answer`
// says for each method (fine when it says nothing)
function slack({ storage = store(), answer = () => null } = {}) {
  const app = new Slack({ storage }, {});
  const calls = [];
  const published = [];
  const owner = { agent: null };
  const job = (via = "channel") => ({
    via,
    fragment: "juniper-slack--m4p7",
    door: { to: "npub1juniper", relayed: { via: "slack", for: "npub1paul", agent: "juniper--k3x9" } },
    call: async (op, input) => app[op](input, owner),
    fetch: async (url, init) => {
      const method = new URL(url).pathname.replace("/api/", "");
      calls.push(method);
      const said = answer(method);
      if (said instanceof Error) throw said;
      const body = said ?? (method === "auth.test" ? { ok: true, team_id: TEAM, team: "Acme", user_id: BOT, user: "juniper" } : method === "users.info" ? { ok: true, user: { name: "paul", profile: { display_name: "Paul" } } } : { ok: true, ts: "1790000099.000100" });
      return { ok: true, status: 200, json: () => body };
    },
    publish: async (channel, body, kind) => {
      published.push({ channel, body, kind });
      return { seq: published.length };
    },
    sleep: async () => {},
  });
  const reply = () => app.mirror({ record: { channel: "chat", seq: 3, principal: "npub1juniper", body: { turn: "t1", text: "Done." } } }, job());
  const dm = (text, ts) => app.intake({ record: { body: { source: "external", payload: { type: "event_callback", team_id: TEAM, event_id: `Ev${ts}`, event: { type: "message", user: SPAUL, text, ts, channel: `D${SPAUL}`, channel_type: "im" } } } } }, job());
  return { app, calls, published, reply, dm, job, storage };
}

async function slackPaired(s) {
  await s.app.connect({ api: "https://slack.example" }, s.job("call"));
  s.app.put("paired", { user: SPAUL, dm: `D${SPAUL}`, name: "Paul" });
  return s;
}

test("Slack: a token refused ends a reply's run, which returns saying so and keeps it as its door's trouble, never thrown", async () => {
  for (const error of ["invalid_auth", "token_revoked", "account_inactive", "not_authed"]) {
    const s = await slackPaired(slack({ answer: (m) => (m === "chat.postMessage" ? { ok: false, error } : null) }));
    assert.deepEqual(await s.reply(), { sent: 0, why: "refused", refused: SLACK_TOKEN });
    assert.equal(s.app.state().refused, SLACK_TOKEN);
  }
});

test("Slack: a room that refuses it (the app out of it, or the room gone) is said so", async () => {
  for (const error of ["not_in_channel", "channel_not_found", "is_archived"]) {
    const s = await slackPaired(slack({ answer: (m) => (m === "chat.postMessage" ? { ok: false, error } : null) }));
    assert.deepEqual(await s.reply(), { sent: 0, why: "refused", refused: SLACK_ROOM });
    assert.equal(s.app.state().refused, SLACK_ROOM);
  }
});

test("Slack: anything else still fails its step, to be tried again, and is no trouble of its door's", async () => {
  for (const answer of [{ ok: false, error: "ratelimited" }, new Error("fetch failed: its tries ran out")]) {
    const s = await slackPaired(slack({ answer: (m) => (m === "chat.postMessage" ? answer : null) }));
    await assert.rejects(() => s.reply());
    assert.equal(s.app.state().refused, null);
  }
});

test("Slack: the same refusal again is the same trouble, ended by what mends it (a token by a connect; a room by Slack delivering again), and it outlives its object starting again", async () => {
  let error = "invalid_auth";
  const s = await slackPaired(slack({ answer: (m) => (error && m === "chat.postMessage" ? { ok: false, error } : null) }));
  await s.reply();
  await s.reply();
  assert.equal(slack({ storage: s.storage }).app.state().refused, SLACK_TOKEN);
  error = null;
  assert.equal((await s.dm("still there?", "1790000005.000100")).relayed, true);
  assert.equal(s.app.state().refused, SLACK_TOKEN, "a delivery says nothing of its token");
  await s.app.connect({ api: "https://slack.example" }, s.job("call"));
  assert.equal(s.app.state().refused, null);
  error = "not_in_channel";
  await s.reply();
  assert.equal(s.app.state().refused, SLACK_ROOM);
  error = null;
  assert.equal((await s.dm("back in?", "1790000006.000100")).relayed, true);
  assert.equal(s.app.state().refused, null);
});

test("Slack: a room's refusal is that room's: a message from anywhere else mends nothing, one from it does", async () => {
  let error = "not_in_channel";
  const s = await slackPaired(slack({ answer: (m) => (error && m === "chat.postMessage" ? { ok: false, error } : null) }));
  const mention = (channel, ts) => s.app.intake({ record: { body: { source: "external", payload: { type: "event_callback", team_id: TEAM, event_id: `Ev${ts}`, event: { type: "app_mention", user: SPAUL, text: `<@${BOT}> status?`, ts, channel, channel_type: "channel" } } } } }, s.job());
  // its reply in #deploy, refused there
  const there = await s.app.mirror({ record: { channel: "chat", seq: 9, principal: "npub1juniper", body: { turn: "t9", text: "Done.", room: "C0DEPLOY" } } }, s.job());
  assert.deepEqual(there, { sent: 0, why: "refused", refused: SLACK_ROOM });
  error = null;
  assert.equal((await s.dm("hello", "1790000011.000100")).relayed, true);
  assert.equal(s.app.state().refused, SLACK_ROOM, "a DM mends nothing of #deploy");
  assert.equal((await mention("C0OTHER", "1790000012.000100")).relayed, true);
  assert.equal(s.app.state().refused, SLACK_ROOM, "nor another room");
  assert.equal((await mention("C0DEPLOY", "1790000013.000100")).relayed, true);
  assert.equal(s.app.state().refused, null, "#deploy reaching it again does");
});

test("Slack: intake's own words to Slack, refused, end its run quietly and keep no trouble", async () => {
  const s = slack({ answer: (m) => (m === "chat.postMessage" ? { ok: false, error: "invalid_auth" } : null) });
  await s.app.connect({ api: "https://slack.example" }, s.job("call"));
  const { code } = s.app.pair({}, { agent: null });
  assert.deepEqual(await s.dm(`pair ${code}`, "1790000001.000100"), { proposed: true, conflict: false });
  assert.equal(s.app.state().refused, null);
});

// ---- both ----

test("each connector that meets such refusals declares its door's trouble alike, and shares one way to meet them", () => {
  for (const c of ["telegram", "slack"]) {
    const m = JSON.parse(readFileSync(at(`${c}/fragment.json`), "utf8"));
    const { kind, input } = m.operations.refused;
    assert.deepEqual({ kind, input }, { kind: "mutation", input: { type: "object", required: ["error"], properties: { error: { type: "string", maxLength: 300 }, at: { type: "string", maxLength: 64 } }, additionalProperties: false } }, c);
    assert.match(m.operations.state.description, /refused/, `${c}'s state says it`);
    assert.equal(readFileSync(at(`${c}/applib/refusals.mjs`), "utf8"), readFileSync(at("telegram/applib/refusals.mjs"), "utf8"), c);
  }
});
