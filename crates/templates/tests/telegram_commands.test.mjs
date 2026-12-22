// The Telegram connector's commands and buttons (templates/telegram/app.mjs,
// FIN-1294): its agent's menu, as it posts it here, is the bot's `/` menu,
// and its owner's `/name` on it reaches the agent as that command; a
// question's choices go as buttons, and a tap from the account paired
// answers it as a press in the chat does, once. Against an in-memory
// SQLite (as a Durable Object's, kept across a restart) and a fake of
// Telegram's Bot API behind `job.fetch`, as the platform hands a job its
// egress.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";

const BASE = "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const { App } = await import(new URL("../../../templates/telegram/app.mjs", import.meta.url).href);

const API = "https://api.telegram.org";
const OWNER = 4242;
const AGENT = "npub1juniper";
const RELAYED = { via: "telegram", for: "npub1paul", agent: "juniper--k3x9" };
const MENU = {
  kind: "commands",
  agent: AGENT,
  commands: [
    { name: "usage", description: "Show token usage for this session" },
    { name: "model", description: "Show or change the model", args: "Model name" },
    { name: "stop", description: "Stop the running agent" },
    { name: "set-home", description: "A name Telegram's menu can't carry" },
  ],
};

// a connector paired with OWNER and bound as its agent's door, on a store
// that outlives the app (`restart`), and what Telegram was asked
function world({ connected = true, onSend = () => {} } = {}) {
  const db = new DatabaseSync(":memory:");
  const sql = { exec: (q, ...p) => { const st = db.prepare(q); const rows = /^\s*select\b|\breturning\b/i.test(q) ? st.all(...p) : (st.run(...p), []); return { toArray: () => rows }; } };
  const w = { published: [], asked: [] };
  const make = () => new App({ storage: { sql } }, {});
  w.app = make();
  w.restart = () => {
    w.app = make();
  };
  let message = 100;
  const job = (via = "channel") => ({
    via,
    fragment: "telegram--k3x9",
    door: w.door === undefined ? { to: AGENT, relayed: RELAYED } : w.door,
    call: async (op, input) => (op === "typing" ? { run: 9 } : w.app[op](input, { agent: null })),
    publish: async (channel, body, kind) => {
      w.published.push({ channel, body, kind });
      return { seq: w.published.length };
    },
    sleep: async () => {},
    fetch: async (url, init = {}) => {
      assert.ok(url.startsWith(`${API}/bot{{TELEGRAM_BOT_TOKEN}}/`), url);
      const u = new URL(url);
      const method = u.pathname.split("/").pop();
      const body = init.body ? JSON.parse(init.body) : Object.fromEntries(u.searchParams);
      w.asked.push({ method, ...body });
      const ok = (result) => ({ ok: true, status: 200, json: () => ({ ok: true, result }) });
      if (method === "getMe") return ok({ id: 7, is_bot: true, username: "maple_bot" });
      if (method === "sendMessage") {
        message += 1;
        await onSend(w, body);
        return ok({ message_id: message });
      }
      return ok(true);
    },
  });
  w.job = job;
  w.connect = () => w.app.connect({ platform: "https://finite.example" }, job("call"));
  w.mirror = (record) => w.app.mirror({ record: { seq: 1, principal: AGENT, ...record } }, job());
  w.deliver = (update) => w.app.intake({ record: { body: { payload: update } } }, job());
  w.calls = (method) => w.asked.filter((a) => a.method === method);
  return w;
}

async function paired({ connected = true, ...opts } = {}) {
  const w = world(opts);
  if (connected) await w.connect();
  else {
    w.app.put("bot", { id: 7, username: "maple_bot" });
    w.app.put("api", API);
  }
  w.app.put("paired", { user: OWNER, chat: OWNER, name: "Paul", bot: 7 });
  w.asked.length = 0;
  return w;
}

let next = 1;
// a message from `from` (OWNER by default) in its chat with the bot
function says(text, { from = OWNER, update = next++, ...fields } = {}) {
  return { update_id: update, message: { message_id: update, date: 1_790_000_000, from: { id: from, is_bot: false, first_name: "Paul" }, chat: { id: from, type: "private" }, text, ...fields } };
}
// a tap on a button whose data is `data`, on message `message`
function taps(data, { from = OWNER, update = next++, message = 101 } = {}) {
  return { update_id: update, callback_query: { id: `cq${update}`, from: { id: from, is_bot: false, first_name: "Paul" }, message: { message_id: message, chat: { id: from, type: "private" } }, chat_instance: "x", data } };
}

const CARD = { kind: "turn.prompt", turn: "t1", prompt: "p-1", text: "Run `rm -rf ./scratch`?", asks: "npub1paul", expiresAt: Date.now() + 60_000, options: [{ id: "once", label: "Allow once" }, { id: "deny", label: "Deny" }] };
const card = (body = {}) => ({ channel: "work", body: { ...CARD, ...body } });
const closed = (outcome = "answered", body = {}) => ({ channel: "work", body: { kind: "turn.prompt.closed", turn: "t1", prompt: "p-1", outcome, option: "once", by: "npub1paul", ...body } });

// --- its menu ---

test("its agent's menu, as it posts it here, is the bot's / menu, each name Telegram can carry with its description", async () => {
  const w = await paired();
  assert.deepEqual(await w.mirror({ channel: "work", body: MENU }), { sent: 0, menu: 4, set: true });
  assert.deepEqual(w.calls("setMyCommands"), [{ method: "setMyCommands", commands: [
    { command: "usage", description: "Show token usage for this session" },
    { command: "model", description: "Show or change the model" },
    { command: "stop", description: "Stop the running agent" },
  ] }]);
  assert.deepEqual(w.app.route().menu.commands.map((c) => c.name), ["usage", "model", "stop", "set-home"], "kept whole: `/set-home` typed is its command too");
});

test("a menu that names another poster, or another agent's, is no menu of its agent's; with no bot connected it is kept, set once one connects", async () => {
  const w = await paired();
  assert.deepEqual(await w.mirror({ channel: "work", body: { ...MENU, agent: "npub1maple" } }), { sent: 0, why: "not its menu" });
  assert.deepEqual(await w.mirror({ channel: "work", principal: "npub1maple", body: { ...MENU, agent: "npub1maple" } }), { sent: 0, why: "not its bound agent's" });
  assert.deepEqual([w.calls("setMyCommands"), w.app.route().menu], [[], null]);
  const fresh = world();
  assert.deepEqual(await fresh.mirror({ channel: "work", body: MENU }), { sent: 0, menu: 4, why: "no bot connected" });
  await fresh.connect();
  assert.deepEqual(fresh.calls("setMyCommands").map((c) => c.commands.length), [3], "its menu, set as it connects");
});

// --- its owner's commands ---

test("its owner's /usage, on its agent's menu, reaches the agent as that command, relayed as theirs; its words go with it", async () => {
  const w = await paired();
  await w.mirror({ channel: "work", body: MENU });
  assert.deepEqual(await w.deliver(says("/usage")), { relayed: true, command: "usage" });
  assert.deepEqual(await w.deliver(says("/model  claude-haiku\n")), { relayed: true, command: "model" });
  assert.deepEqual(await w.deliver(says("/stop@maple_bot")), { relayed: true, command: "stop" });
  assert.deepEqual(await w.deliver(says("/Usage")), { relayed: true, command: "usage" }, "as Telegram's keyboard capitalizes it");
  assert.deepEqual(await w.deliver(says("/set-home")), { relayed: true, command: "set-home" });
  assert.deepEqual(w.published, [
    { channel: "chat", kind: "command", body: { kind: "command", command: "usage", to: [AGENT], relayed: RELAYED } },
    { channel: "chat", kind: "command", body: { kind: "command", command: "model", args: "claude-haiku", to: [AGENT], relayed: RELAYED } },
    { channel: "chat", kind: "command", body: { kind: "command", command: "stop", to: [AGENT], relayed: RELAYED } },
    { channel: "chat", kind: "command", body: { kind: "command", command: "usage", to: [AGENT], relayed: RELAYED } },
    { channel: "chat", kind: "command", body: { kind: "command", command: "set-home", to: [AGENT], relayed: RELAYED } },
  ]);
  assert.deepEqual(w.calls("sendChatAction"), [], "no typing: a /stop gets no answer to wait for");
});

test("a / line off the menu, for another bot, forwarded, in a caption, or before any menu came, is words as before", async () => {
  const w = await paired();
  assert.deepEqual(await w.deliver(says("/usage")), { relayed: true, file: false, typing: 9 }, "no menu yet: words");
  await w.mirror({ channel: "work", body: MENU });
  for (const [text, fields] of [["/deploy now", {}], ["/usage@wren_bot", {}], ["/usage", { forward_origin: { type: "user", sender_user: { id: 9, first_name: "Sam" } } }], ["/ usage", {}], ["/usagex", {}], ["see /usage", {}]]) {
    const out = await w.deliver(says(text, fields));
    assert.equal(out.relayed, true, text);
    assert.equal(out.command, undefined, `${text}: words`);
  }
  assert.ok(w.published.every((p) => p.kind === "message" && p.body.kind === undefined), JSON.stringify(w.published));
});

test("a menu another agent posted (its door bound to another since) commands nothing; a stranger's /usage reaches no one", async () => {
  const w = await paired();
  await w.mirror({ channel: "work", body: MENU });
  w.door = { to: "npub1maple", relayed: { ...RELAYED, agent: "maple--k3x9" } };
  const out = await w.deliver(says("/usage"));
  assert.deepEqual([out.command, w.published[0].kind, w.published[0].body.text], [undefined, "message", "/usage"], "words, to the agent bound now");
  w.door = undefined;
  assert.deepEqual(await w.deliver(says("/usage", { from: 9999 })), { ignored: "not its owner's" });
  assert.equal(w.published.length, 1);
});

test("the same update again is one command; its menu outlives a restart", async () => {
  const w = await paired();
  await w.mirror({ channel: "work", body: MENU });
  const update = says("/usage");
  await w.deliver(update);
  assert.deepEqual(await w.deliver(update), { ignored: "taken already" });
  w.restart();
  assert.deepEqual(await w.deliver(update), { ignored: "taken already" }, "after a restart too");
  assert.deepEqual(await w.deliver(says("/usage")), { relayed: true, command: "usage" }, "its menu read back");
  assert.equal(w.published.length, 2);
});

// --- its questions' buttons ---

test("connected by this release, its webhook takes taps, and a question's choices go as buttons, each naming its card", async () => {
  const w = world();
  await w.connect();
  assert.deepEqual(JSON.parse(w.calls("setWebhook")[0].allowed_updates), ["message", "callback_query"]);
  w.app.put("paired", { user: OWNER, chat: OWNER, name: "Paul", bot: 7 });
  assert.deepEqual(await w.mirror(card()), { sent: 1 });
  assert.deepEqual(w.calls("sendMessage"), [{ method: "sendMessage", chat_id: OWNER, text: "Run `rm -rf ./scratch`?", reply_markup: { inline_keyboard: [[{ text: "Allow once", callback_data: "q:1:0" }], [{ text: "Deny", callback_data: "q:1:1" }]] } }]);
  // choices and words: the choices as buttons, the words their next message
  await w.mirror(card({ prompt: "c-1", text: "What should I plant?", options: [{ id: "c0", label: "Basil" }, { id: "other", label: "Something else", words: true }] }));
  assert.deepEqual(w.calls("sendMessage")[1], { method: "sendMessage", chat_id: OWNER, text: "What should I plant?\n\n(Tap one, or answer in your own words.)", reply_markup: { inline_keyboard: [[{ text: "Basil", callback_data: "q:2:0" }]] } });
  // words alone, or a code for the computer: words, as every door words
  // them, in Telegram's Markdown as a reply's are (no buttons to carry)
  await w.mirror(card({ prompt: "w-1", text: "What should I call it?", options: [{ id: "other", label: "Other", words: true }] }));
  await w.mirror(card({ prompt: "k-1", text: "Paste the code here.", options: [{ id: "code", label: "Code", words: true, computer: true }] }));
  assert.equal(w.calls("sendMessage").length, 2, "no buttons, no sendMessage");
  assert.deepEqual(w.calls("sendRichMessage").map((m) => [m.rich_message.markdown, m.reply_markup]), [["What should I call it?", undefined], ["I need something from you on a card in our chat. Type it there, not here: from there it goes to your computer alone.", undefined]]);
});

test("a question with buttons answers the message its turn came from, as a reply does; one from a turn Telegram didn't start answers none (FIN-1294)", async () => {
  const w = await paired();
  w.app.took({ turn: "t1", chat: OWNER, message: 77, bot: w.app.get("bot").id });
  await w.mirror(card());
  assert.deepEqual(w.calls("sendMessage")[0].reply_parameters, { message_id: 77, allow_sending_without_reply: true });
  await w.mirror(card({ turn: "t2", prompt: "p-2" }));
  assert.equal(w.calls("sendMessage")[1].reply_parameters, undefined);
  assert.ok(w.calls("sendMessage").every((m) => m.reply_markup.inline_keyboard.length === 2), "its buttons still go");
});

test("connected before taps were taken (its webhook took messages alone), a question goes as words, as before", async () => {
  const w = await paired({ connected: false });
  assert.deepEqual(await w.mirror(card()), { sent: 1 });
  assert.deepEqual(w.calls("sendMessage"), []);
  assert.deepEqual(w.calls("sendRichMessage"), [{ method: "sendRichMessage", chat_id: OWNER, rich_message: { markdown: "Run `rm -rf ./scratch`?\n\n(This one needs a button: answer it in our chat.)" } }]);
});

test("a tap from the account paired answers its question as a press in the chat does, relayed as its owner's, and is answered", async () => {
  const w = await paired();
  await w.mirror(card());
  assert.deepEqual(await w.deliver(taps("q:1:0")), { answered: "once" });
  assert.deepEqual(w.published, [{ channel: "chat", kind: "prompt_response", body: { kind: "prompt_response", prompt: "p-1", option: "once", agent: AGENT, turn: "t1", relayed: RELAYED } }]);
  assert.deepEqual(w.calls("answerCallbackQuery").at(-1), { method: "answerCallbackQuery", callback_query_id: `cq${next - 1}`, text: "Sent: Allow once" });
  // its card closes as its agent takes the answer: its buttons go
  assert.deepEqual(await w.mirror(closed()), { sent: 0, unbuttoned: true });
  assert.deepEqual(w.calls("editMessageReplyMarkup"), [{ method: "editMessageReplyMarkup", chat_id: OWNER, message_id: 101, reply_markup: { inline_keyboard: [] } }]);
});

test("a second tap, the same tap again, or one after its card closed answers nothing more, and says why", async () => {
  const w = await paired();
  await w.mirror(card());
  const first = taps("q:1:0");
  await w.deliver(first);
  assert.deepEqual(await w.deliver(first), { ignored: "taken already" }, "the same update again");
  assert.deepEqual(await w.deliver(taps("q:1:1")), { ignored: "a question answered" }, "a double tap, another button");
  assert.equal(w.calls("answerCallbackQuery").at(-1).text, "This question was already answered.");
  // answered in the chat instead: its buttons go, and a tap says so
  await w.mirror(card({ prompt: "p-2" }));
  await w.mirror(closed("answered", { prompt: "p-2" }));
  assert.deepEqual(await w.deliver(taps("q:2:1", { message: 102 })), { ignored: "a question answered" });
  // stopped, or its card past its time
  await w.mirror(card({ prompt: "p-3" }));
  await w.mirror(closed("stopped", { prompt: "p-3" }));
  assert.deepEqual(await w.deliver(taps("q:3:0", { message: 103 })), { ignored: "a question stopped" });
  assert.equal(w.calls("answerCallbackQuery").at(-1).text, "This question is closed.");
  await w.mirror(card({ prompt: "p-4", expiresAt: Date.now() - 1 }));
  assert.deepEqual(await w.deliver(taps("q:4:0", { message: 104 })), { ignored: "a question expired" });
  assert.equal(w.calls("answerCallbackQuery").at(-1).text, "This question has expired.");
  assert.equal(w.published.length, 1, "one answer in all");
  assert.equal(w.calls("answerCallbackQuery").length, 5, "every tap answered, the same update once");
});

test("a tap from another account, on another chat's message, or with data that names no card here answers nothing", async () => {
  const w = await paired();
  await w.mirror(card());
  assert.deepEqual(await w.deliver(taps("q:1:0", { from: 9999 })), { ignored: "not its owner's" });
  assert.equal(w.calls("answerCallbackQuery").at(-1).text, "Only the Telegram account paired with your agent answers its questions.");
  for (const data of ["q:9:0", "q:1:7", "x", "q:1:0:0", undefined]) assert.match((await w.deliver(taps(data))).ignored, /^a question (gone|closed)$/, String(data));
  w.door = { to: "npub1maple", relayed: { ...RELAYED, agent: "maple--k3x9" } };
  assert.deepEqual(await w.deliver(taps("q:1:0")), { ignored: "a question gone" }, "a card of the agent bound before");
  w.door = null;
  assert.deepEqual(await w.deliver(taps("q:1:0")), { ignored: "not linked" });
  assert.deepEqual(w.published, []);
});

test("a card that closes before its message is kept loses its buttons at once; a card's buttons outlive a restart", async () => {
  const w = await paired({ onSend: async (w, body) => body.reply_markup && (await w.mirror(closed("expired"))) });
  assert.deepEqual(await w.mirror(card()), { sent: 1 });
  assert.deepEqual(w.calls("editMessageReplyMarkup").map((m) => m.message_id), [101], "closed meanwhile: its buttons taken off as it was sent");
  const r = await paired();
  await r.mirror(card());
  r.restart();
  assert.deepEqual(await r.deliver(taps("q:1:1")), { answered: "deny" }, "read back after a restart");
});

// --- the review of FIN-1294's first round ---

test("a button another connector of the same bot sent, its card's number this one's, answers nothing here: a tap names its message too", async () => {
  const w = await paired();
  await w.mirror(card());
  // the bot's old message, from the connector it had before, q:1:0 there
  assert.deepEqual(await w.deliver(taps("q:1:0", { message: 55 })), { ignored: "a question gone" });
  assert.equal(w.calls("answerCallbackQuery").at(-1).text, "This question is closed.");
  assert.deepEqual(w.published, []);
  assert.deepEqual(await w.deliver(taps("q:1:0", { message: 101 })), { answered: "once" }, "its own message's tap still answers it");
});

test("a closure whose run comes before its question's: the question is not asked, so no button answers nothing", async () => {
  const w = await paired();
  assert.deepEqual(await w.mirror(closed("stopped")), { sent: 0, why: "no buttons shown" });
  assert.deepEqual(await w.mirror(card()), { sent: 0 });
  assert.deepEqual(w.calls("sendMessage"), []);
  assert.deepEqual(await w.deliver(taps("q:1:0")), { ignored: "a question gone" });
  assert.deepEqual(w.published, []);
  // a later card of the same turn is asked as ever
  assert.deepEqual(await w.mirror(card({ prompt: "p-2" })), { sent: 1 });
});

test("a menu older than the one kept (its run came late) is not kept: the runtime's old commands stay words", async () => {
  const w = await paired();
  const now = { kind: "commands", agent: AGENT, commands: [{ name: "new", description: "Start over" }, { name: "stop", description: "Stop" }] };
  assert.deepEqual(await w.mirror({ seq: 10, channel: "work", body: now }), { sent: 0, menu: 2, set: true });
  assert.deepEqual(await w.mirror({ seq: 5, channel: "work", body: MENU }), { sent: 0, why: "an older menu" });
  assert.deepEqual(w.calls("setMyCommands").map((c) => c.commands.map((x) => x.command)), [["new", "stop"]]);
  assert.deepEqual(await w.deliver(says("/model opus")), { relayed: true, file: false, typing: 9 }, "words, as the agent's menu has no /model");
  assert.deepEqual(w.published.at(-1).body.text, "/model opus");
  assert.deepEqual(await w.mirror({ seq: 12, channel: "work", body: MENU }), { sent: 0, menu: 4, set: true }, "a newer one is");
});

test("choices too long for a button are numbered, each in full in the question, so no two buttons read the same", async () => {
  const w = await paired();
  const long = "Deploy the release that was built this morning from the main branch to the ";
  const options = [{ id: "prod", label: `${long}production cluster` }, { id: "stage", label: `${long}staging cluster` }];
  assert.deepEqual(await w.mirror(card({ text: "Where to?", options })), { sent: 1 });
  const m = w.calls("sendMessage")[0];
  assert.equal(m.text, `Where to?\n\n1. ${long}production cluster\n2. ${long}staging cluster`);
  const labels = m.reply_markup.inline_keyboard.map((row) => row[0].text);
  assert.ok(labels[0].startsWith("1. Deploy") && labels[1].startsWith("2. Deploy") && labels.every((l) => [...l].length <= 64 && l.endsWith("…")), JSON.stringify(labels));
  assert.deepEqual(m.reply_markup.inline_keyboard.map((row) => row[0].callback_data), ["q:1:0", "q:1:1"]);
  assert.deepEqual(await w.deliver(taps("q:1:1")), { answered: "stage" });
});

// --- the review's second round ---

test("a tap that comes while its message is still being kept is told to tap again, and its next tap answers it", async () => {
  let early = null;
  const w = await paired({ onSend: async (w, body) => { if (body.reply_markup && !early) early = await w.deliver(taps("q:1:0", { message: 101 })); } });
  assert.deepEqual(await w.mirror(card()), { sent: 1 });
  assert.deepEqual(early, { ignored: "a question not sent yet" });
  assert.equal(w.calls("answerCallbackQuery").at(-1).text, "One moment: tap it again.");
  assert.deepEqual(w.published, []);
  assert.deepEqual(await w.deliver(taps("q:1:0", { message: 101 })), { answered: "once" });
});

test("closures of questions never shown with buttons crowd out no open card", async () => {
  const w = await paired();
  await w.mirror(card());
  for (let i = 0; i < 70; i++) await w.mirror(closed("answered", { prompt: `w-${i}` }));
  assert.deepEqual(await w.deliver(taps("q:1:0")), { answered: "once" });
});
