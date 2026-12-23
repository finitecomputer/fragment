// What its owner sends together reaches their agent as one message
// (templates/telegram/app.mjs `gather`, FIN-1294): an album (Telegram
// sends each photo as a message of its own, sharing a `media_group_id`,
// the caption on one), a text sent just before a photo, a long paste its
// app splits. The part that opens a batch leads: its run waits (a
// `job.sleep`, which this harness runs on a clock of its own, so a wait is
// time passing) and takes the batch once it has been quiet and every file
// has come. Against an in-memory SQLite (as a Durable Object's, kept across
// a restart) and a fake of Telegram's Bot API behind `job.fetch`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";
import { createHash } from "node:crypto";

const BASE = "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }";
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const { App } = await import(new URL("../../../templates/telegram/app.mjs", import.meta.url).href);
const { turnOf } = await import(new URL("../../../templates/telegram/applib/turn-status.mjs", import.meta.url).href);

// the app's clock (its mutations' `Date.now()`), which only a sleep moves
let clock = 1_800_000_000_000;
Date.now = () => clock;

const API = "https://tg.example";
const OWNER = 4242;
const AGENT = "npub1agent";
const RELAYED = { via: "telegram", for: "npub1owner", agent: "juniper--k3x9" };
const sha = (s) => createHash("sha256").update(s).digest("hex");
const flush = () => new Promise((r) => setImmediate(r));
// a turn of the loop, then a millisecond at a time (a digest's
// thread-pool work is slower on a loaded machine); a wait's bound is 5 s
// of real time (the clock the app reads is the test's own)
const REAL_MS_MAX = 5000;
const turn = (i) => (i < 100 ? flush() : new Promise((r) => setTimeout(r, 1)));

// a connector paired with OWNER and bound as its agent's door, on a store
// that outlives the app (`restart`), and Telegram's files, by id `f<n>`:
// their bytes, "too big" past a bot's 20 MB, and a file `gate`d, which
// comes only once its gate opens
function world() {
  const db = new DatabaseSync(":memory:");
  const sql = { exec: (q, ...p) => { const st = db.prepare(q); const rows = /^\s*select\b|\breturning\b/i.test(q) ? st.all(...p) : (st.run(...p), []); return { toArray: () => rows }; } };
  // `active`: runs going, neither asleep, waiting on a gate, nor ended
  const w = { published: [], sent: [], kept: [], sleeps: [], gates: {}, gathers: {}, active: 0 };
  const parked = async (p) => {
    w.active -= 1;
    try {
      return await p;
    } finally {
      w.active += 1;
    }
  };
  const make = () => new App({ storage: { sql } }, {});
  w.app = make();
  w.app.put("bot", { id: 7, username: "maple_bot" });
  w.app.put("api", API);
  w.app.put("paired", { user: OWNER, chat: OWNER, name: "Robin", bot: 7 });
  // its webhook takes this release's list, as its connect left it
  w.app.put("updates", ["message", "edited_message", "callback_query"]);
  w.restart = () => {
    w.app = make();
  };
  const answer = (status, body) => ({ ok: status === 200, status, json: () => body });
  const job = {
    via: "channel",
    fragment: "telegram--k3x9",
    door: { to: AGENT, relayed: RELAYED },
    call: async (op, input) => {
      // `w.holdGather(update)`: that update's part waits to gather until released
      if (op === "gather" && w.gathers[input.update]) await parked(w.gathers[input.update]);
      return op === "typing" ? { run: 9 } : w.app[op](input, { agent: null });
    },
    publish: async (channel, body, kind) => {
      // `w.stall()`: the next publish waits until released, as a step the
      // platform is slow to answer does
      if (w.stalled) {
        const until = w.stalled;
        w.stalled = null;
        await parked(until);
      }
      w.published.push({ channel, body, kind, at: clock });
      return { seq: 100 + w.published.length };
    },
    sleep: (ms) => parked(new Promise((resolve) => w.sleeps.push({ at: clock + ms, ms, resolve }))),
    fetch: async (url, init = {}) => {
      const path = url.slice(API.length);
      if (path.startsWith("/file/bot{{TELEGRAM_BOT_TOKEN}}/")) {
        const id = path.split("/").pop();
        if (w.gates[id]) await parked(w.gates[id].promise);
        w.kept.push(id);
        return { ok: true, status: 200, blob: { sha256: sha(id), size: id.length, type: init.type ?? null } };
      }
      const method = path.split("/").pop();
      if (method === "getFile") {
        const id = JSON.parse(init.body).file_id;
        if (id.startsWith("big")) return answer(400, { ok: false, description: "Bad Request: file is too big" });
        return answer(200, { ok: true, result: { file_id: id, file_path: `photos/${id}` } });
      }
      if (method === "sendMessage") w.sent.push(JSON.parse(init.body).text);
      return answer(200, { ok: true, result: { message_id: 900 + w.sent.length } });
    },
  };
  w.job = job;
  w.holdGather = (update) => {
    let release;
    w.gathers[update] = new Promise((r) => (release = r));
    return () => release();
  };
  w.stall = () => {
    let release;
    w.stalled = new Promise((r) => (release = r));
    return () => release();
  };
  w.deliver = (u) => {
    w.active += 1;
    return w.app.intake({ record: { body: { payload: u } } }, job).finally(() => (w.active -= 1));
  };
  // until every run going is asleep, at a gate, or ended (its steps'
  // awaits, a digest's among them, take more than a turn of the loop)
  w.settle = async () => {
    const until = performance.now() + REAL_MS_MAX;
    for (let i = 0; w.active > 0 && performance.now() < until; i++) await turn(i);
    assert.equal(w.active, 0, "every run settled");
  };
  // a file that comes only once `open()` is called
  w.gate = (id) => {
    let open;
    const promise = new Promise((r) => (open = r));
    w.gates[id] = { promise, open };
    return open;
  };
  // until `n` runs wait on a sleep
  w.asleep = async (n = 1) => {
    const until = performance.now() + REAL_MS_MAX;
    for (let i = 0; w.sleeps.length < n && performance.now() < until; i++) await turn(i);
    assert.ok(w.sleeps.length >= n, `${n} asleep`);
  };
  // the soonest sleep ends: that much time passes
  w.pass = async () => {
    await w.settle();
    w.sleeps.sort((a, b) => a.at - b.at);
    const s = w.sleeps.shift();
    assert.ok(s, "a run is asleep");
    clock = Math.max(clock, s.at);
    s.resolve();
    await w.settle();
  };
  // runs on, time passing as each sleep asks, until `promise` settles
  w.until = async (promise) => {
    let done = false;
    let out;
    let err;
    promise.then((v) => ((done = true), (out = v)), (e) => ((done = true), (err = e)));
    for (let i = 0; i < 2000 && !done; i++) {
      await w.settle();
      if (!done && w.sleeps.length) await w.pass();
    }
    if (err) throw err;
    assert.ok(done, "it ended");
    return out;
  };
  return w;
}

const FROM = { id: OWNER, is_bot: false, first_name: "Robin" };
const CHAT = { id: OWNER, type: "private" };
const message = (id, fields) => ({ update_id: id, message: { message_id: id, date: 1_790_000_000, from: FROM, chat: CHAT, ...fields } });
const photo = (id) => [{ file_id: `s${id}`, file_unique_id: `s${id}`, width: 90, height: 90, file_size: 100 }, { file_id: id, file_unique_id: id, width: 1280, height: 960, file_size: 1000 }];
const attached = (id) => ({ sha256: sha(id), size: id.length, type: "image/jpeg", name: "photo.jpg" });
// part `n` of album `group`, its file `f<n>`
const item = (n, group, fields = {}) => message(n, { media_group_id: group, photo: photo(`f${n}`), ...fields });

test("an album is one message to its agent: every photo, in order, with its caption's question, 1.5 s after its last (Hermes' album wait); each photo then quotes that message, and its agent's reply answers the last (as Hermes' merged message does)", async () => {
  const w = world();
  const started = clock;
  const lead = w.deliver(item(1, "g1", { caption: "which of these is cheapest?" }));
  await w.asleep();
  // the album's other photos, as Telegram sends them a moment later
  assert.deepEqual(await w.deliver(item(2, "g1")), { gathered: 1 });
  assert.deepEqual(await w.deliver(item(3, "g1")), { gathered: 1 });
  assert.deepEqual(w.published, [], "nothing goes while it gathers");
  const out = await w.until(lead);
  assert.deepEqual(out, { relayed: true, file: true, typing: 9, parts: 3 });
  assert.equal(w.published.length, 1);
  assert.equal(w.published[0].at - started, 1500);
  assert.deepEqual(w.published[0].body, { text: "which of these is cheapest?", to: [AGENT], relayed: RELAYED, attachments: ["f1", "f2", "f3"].map(attached) });
  assert.deepEqual(w.sent, [], "nothing said back but the agent's answer");
  // a reply to any photo of it quotes the one message
  assert.deepEqual([1, 2, 3].map((m) => w.app.quoted({ chat: OWNER, message: m }).seq), [101, 101, 101]);
  assert.deepEqual(w.app.answers({ turn: await turnOf(RELAYED.agent, "telegram--k3x9", 101) }), { chat: OWNER, message: 3 });
});

test("a text sent just before a photo, and a long paste Telegram splits, are each one message with what came with them", async () => {
  const w = world();
  const lead = w.deliver(message(10, { text: "is this receipt right?" }));
  await w.asleep();
  await w.deliver(message(11, { photo: photo("f11") }));
  await w.until(lead);
  assert.deepEqual(w.published.map((p) => p.body), [{ text: "is this receipt right?", to: [AGENT], relayed: RELAYED, attachments: [attached("f11")] }]);
  // Telegram's app splits a paste past 4096 characters
  const chunks = ["a".repeat(4096), "b".repeat(4096), "c".repeat(1200)];
  const paste = w.deliver(message(12, { text: chunks[0] }));
  await w.asleep();
  for (const [i, text] of chunks.slice(1).entries()) await w.deliver(message(13 + i, { text }));
  await w.until(paste);
  assert.equal(w.published.length, 2);
  assert.equal(w.published[1].body.text, chunks.join("\n\n"));
});

test("a short message alone waits 0.18 s (Hermes' quiet period for a few words), then goes alone; one after its batch went is the next batch", async () => {
  const w = world();
  const started = clock;
  const one = w.deliver(message(20, { text: "hello" }));
  await w.asleep();
  assert.deepEqual(w.published, []);
  assert.deepEqual(await w.until(one), { relayed: true, file: false, typing: 9 });
  assert.equal(w.published[0].at - started, 180);
  assert.deepEqual(w.published[0].body, { text: "hello", to: [AGENT], relayed: RELAYED });
  await w.until(w.deliver(message(21, { text: "again" })));
  assert.deepEqual(w.published.map((p) => p.body.text), ["hello", "again"]);
});

test("each part puts off its batch's going by Hermes' quiet period for what it holds: 0.18 s to 320 characters, 0.24 s to 1,024, 1.5 s past, 2 s after a part of 4,000", async () => {
  const w = world();
  // words, a part `gap` ms after the one before; how long after the last
  // the batch went
  const after = async (parts, gap = 100) => {
    const lead = w.deliver(message(parts[0][0], { text: parts[0][1] }));
    await w.asleep();
    for (const [n, text] of parts.slice(1)) {
      clock += gap;
      assert.ok((await w.deliver(message(n, { text }))).gathered > 0, "it joins");
    }
    const last = clock;
    await w.until(lead);
    return w.published.at(-1).at - last;
  };
  assert.equal(await after([[30, "one"], [31, "two"]]), 180);
  assert.equal(await after([[32, "a".repeat(300)], [33, "b".repeat(300)]]), 240);
  assert.equal(await after([[34, "a".repeat(700)], [35, "b".repeat(700)]]), 1500);
  // a part where Telegram's app splits a paste: its next part is coming
  assert.equal(await after([[36, "a".repeat(4000)], [37, "b".repeat(1900)]], 1900), 1500);
  assert.equal(await after([[38, "a".repeat(4000)], [39, "b".repeat(4096)]], 1900), 2000);
  assert.deepEqual(w.published.map((p) => p.body.text.split("\n\n").length), [2, 2, 2, 2, 2]);
  // a part once its batch went quiet and went: the next batch
  const lead = w.deliver(message(40, { text: "first" }));
  await w.asleep();
  await w.pass();
  await w.until(Promise.all([lead, w.deliver(message(41, { text: "second" }))]));
  assert.deepEqual(w.published.slice(5).map((p) => p.body.text), ["first", "second"]);
});

test("photos sent one by one are one message 0.8 s after the last (Hermes' burst); a text after them is the next message, after it", async () => {
  const w = world();
  const lead = w.deliver(message(42, { photo: photo("f42") }));
  await w.asleep();
  clock += 500;
  assert.deepEqual(await w.deliver(message(43, { photo: photo("f43"), caption: "both of these" })), { gathered: 1 });
  const last = clock;
  await w.until(lead);
  assert.deepEqual(w.published.map((p) => [p.body.text, p.body.attachments.length]), [["both of these", 2]]);
  assert.equal(w.published[0].at - last, 800);
  // a text while photos gather: the next message, once they went
  const photos = w.deliver(message(44, { photo: photo("f44") }));
  await w.asleep();
  const text = w.deliver(message(45, { text: "which is older?" }));
  await w.asleep(2);
  await w.until(Promise.all([photos, text]));
  assert.deepEqual(w.published.slice(1).map((p) => [p.body.text, p.body.attachments?.length ?? 0]), [["", 1], ["which is older?", 0]]);
});

test("a voice message or a document claims the words sent just before it and goes with them, without a wait of its own; alone, it goes at once", async () => {
  const w = world();
  const started = clock;
  const lead = w.deliver(message(46, { text: "listen to this" }));
  await w.asleep();
  clock += 50;
  assert.deepEqual(await w.deliver(message(50, { voice: { file_id: "f50", file_unique_id: "v", duration: 3, mime_type: "audio/ogg", file_size: 10 } })), { gathered: 1 });
  await w.until(lead);
  assert.deepEqual(w.published.map((p) => [p.body.text, p.body.attachments.map((a) => a.name)]), [["listen to this", ["voice.ogg"]]]);
  assert.equal(w.published[0].at - started, 180, "when the words' own wait ends, nothing after it");
  // a document alone: no sleep at all
  const asleep = w.sleeps.length;
  const pdf = (n, name) => message(n, { document: { file_id: `f${n}`, file_unique_id: `d${n}`, file_name: name, mime_type: "application/pdf", file_size: 10 } });
  assert.deepEqual(await w.deliver(pdf(47, "notes.pdf")), { relayed: true, file: true, typing: 9 });
  assert.equal(w.sleeps.length, asleep);
  // two one after the other, the first still coming: two messages, in order
  const open = w.gate("f48");
  const first = w.deliver(pdf(48, "48.pdf"));
  await w.settle();
  const second = w.deliver(pdf(49, "49.pdf"));
  await w.asleep();
  open();
  await w.until(Promise.all([first, second]));
  assert.deepEqual(w.published.slice(1).map((p) => p.body.attachments.map((a) => a.name)), [["notes.pdf"], ["48.pdf"], ["49.pdf"]]);
});

test("a command goes at once, even while words gather; a paste Telegram split after a command is words, gathered with the rest of it", async () => {
  const w = world();
  w.app.menu({ agent: AGENT, commands: [{ name: "usage", description: "Usage" }], relays: ["command"], seq: 1 });
  const words = w.deliver(message(134, { text: "how much have I used?" }));
  await w.asleep();
  assert.deepEqual(await w.deliver(message(135, { text: "/usage" })), { relayed: true, command: "usage" });
  await w.until(words);
  assert.deepEqual(w.published.map((p) => p.kind), ["command", "message"]);
  const long = `/usage ${"a".repeat(4000)}`;
  const paste = w.deliver(message(136, { text: long }));
  await w.asleep();
  clock += 1900;
  assert.ok((await w.deliver(message(137, { text: "b".repeat(500) }))).gathered > 0);
  await w.until(paste);
  assert.equal(w.published.length, 3);
  assert.deepEqual([w.published[2].kind, w.published[2].body.text], ["message", `${long}\n\n${"b".repeat(500)}`]);
});

test("a batch carries at most what one message does: ten parts, eight files; past them the next batch, which goes after it", async () => {
  const w = world();
  const first = w.deliver(item(50, "g5", { caption: "all of these" }));
  await w.asleep();
  for (let n = 51; n <= 57; n++) assert.deepEqual(await w.deliver(item(n, "g5")), { gathered: 1 });
  // the album's ninth photo: past eight files, so the next batch, which it leads
  const ninth = w.deliver(item(58, "g5"));
  // gathered (its run asleep) before the next comes: two runs side by side
  // gather in either order
  await w.settle();
  assert.deepEqual(await w.deliver(item(59, "g5")), { gathered: 2 });
  await w.asleep(2);
  const [a, b] = await w.until(Promise.all([first, ninth]));
  assert.deepEqual([a.parts, b.parts], [8, 2]);
  assert.deepEqual(w.published.map((p) => p.body.attachments.length), [8, 2], "the first batch goes first");
  assert.equal(w.published[0].body.text, "all of these");
  // ten texts fill one batch; the eleventh opens the next
  const texts = w.deliver(message(60, { text: "t0" }));
  await w.asleep();
  for (let n = 61; n <= 69; n++) assert.deepEqual(await w.deliver(message(n, { text: `t${n - 60}` })), { gathered: 3 });
  const eleventh = w.deliver(message(70, { text: "t10" }));
  await w.until(Promise.all([texts, eleventh]));
  assert.deepEqual(w.published.slice(2).map((p) => p.body.text.split("\n\n").length), [10, 1]);
});

test("a batch goes only after the one before it went: its photo slow to come, or its publishing slow, the next waits", async () => {
  const w = world();
  // a nine-photo album whose second photo takes 50 s to come
  const slow = w.gate("f141");
  const first = w.deliver(item(140, "g14", { caption: "which?" }));
  await w.asleep();
  const second = w.deliver(item(141, "g14"));
  await w.settle();
  for (let n = 142; n <= 147; n++) assert.deepEqual(await w.deliver(item(n, "g14")), { gathered: 1 });
  const ninth = w.deliver(item(148, "g14"));
  await w.settle();
  const started = clock;
  while (clock - started < 50_000) await w.pass();
  assert.deepEqual(w.published, [], "the second batch waits for the first");
  slow();
  assert.deepEqual(await second, { gathered: 1 });
  const [a, b] = await w.until(Promise.all([first, ninth]));
  assert.deepEqual([a.parts, b.parts], [8, undefined]);
  assert.deepEqual(w.published.map((p) => p.body.attachments.length), [8, 1], "in the order Telegram sent them");
  // the first batch taken, its publishing slow: the next still waits for it
  const release = w.stall();
  const third = w.deliver(item(150, "g15", { caption: "and?" }));
  await w.asleep();
  for (let n = 151; n <= 157; n++) await w.deliver(item(n, "g15"));
  const fourth = w.deliver(item(158, "g15"));
  await w.settle();
  for (let i = 0; i < 12; i++) if (w.sleeps.length) await w.pass();
  assert.equal(w.published.length, 2, "nothing of the second album has gone");
  release();
  await w.until(Promise.all([third, fourth]));
  assert.deepEqual(w.published.slice(2).map((p) => p.body.attachments.length), [8, 1]);
});

test("one message quotes one record: replies to two messages, sent together, go as two", async () => {
  const w = world();
  for (const [n, text] of [[160, "first?"], [161, "second?"]]) await w.until(w.deliver(message(n, { text })));
  const yes = w.deliver(message(162, { text: "yes", reply_to_message: { message_id: 160, from: FROM, chat: CHAT, date: 1, text: "first?" } }));
  await w.asleep();
  const no = w.deliver(message(163, { text: "no", reply_to_message: { message_id: 161, from: FROM, chat: CHAT, date: 1, text: "second?" } }));
  // a part with no quote joins whichever is open
  await w.settle();
  await w.until(Promise.all([yes, no]));
  assert.deepEqual(w.published.slice(2).map((p) => [p.body.text, p.body.reply_to]), [["yes", 101], ["no", 102]]);
});

test("an edit back to what was relayed, while the edit before it has not gone yet, is a correction too", async () => {
  const w = world();
  await w.until(w.deliver(message(170, { text: "Use 5pm" })));
  const correction = (update, text) => ({ update_id: update, edited_message: { message_id: 170, date: 1_790_000_000, edit_date: 1_790_000_000 + update, from: FROM, chat: CHAT, text } });
  const lead = w.deliver(correction(171, "Use 3pm"));
  await w.asleep();
  assert.deepEqual(await w.deliver(correction(172, "Use 5pm")), { gathered: 2 });
  await w.until(lead);
  assert.equal(w.published[1].body.text, "[Telegram: I edited an earlier message. It now says:]\nUse 3pm\n\n[Telegram: I edited an earlier message. It now says:]\nUse 5pm");
  // once gone, the same words again are nothing new
  assert.deepEqual(await w.deliver(correction(173, "Use 5pm")), { ignored: "an edit that changed none of its words" });
  // its edit taken, its publishing slow: an edit back is weighed against it
  const release = w.stall();
  const slow = w.deliver(correction(174, "Use 4pm"));
  await w.asleep();
  await w.pass();
  assert.equal(w.published.length, 2, "taken, not yet gone");
  const back = w.deliver(correction(175, "Use 5pm"));
  await w.settle();
  release();
  await w.until(Promise.all([slow, back]));
  assert.deepEqual(w.published.slice(2).map((p) => p.body.text), ["[Telegram: I edited an earlier message. It now says:]\nUse 4pm", "[Telegram: I edited an earlier message. It now says:]\nUse 5pm"]);
  // two edits whose runs go side by side, each looked its message up
  // before either gathers: each is weighed as it gathers, in turn
  const [first, second] = [w.holdGather(176), w.holdGather(177)];
  const both = [w.deliver(correction(176, "Use 6pm")), w.deliver(correction(177, "Use 5pm"))];
  await w.settle();
  first();
  await w.settle();
  second();
  await w.until(Promise.all(both));
  assert.equal(w.published.at(-1).body.text, "[Telegram: I edited an earlier message. It now says:]\nUse 6pm\n\n[Telegram: I edited an earlier message. It now says:]\nUse 5pm");
});

test("words past what a message carries open the next batch, so none is cut", async () => {
  const w = world();
  // 4096 characters of three bytes each: 12 KiB a part, so two to a batch
  const big = "收".repeat(4096);
  const lead = w.deliver(message(80, { text: big }));
  await w.asleep();
  assert.deepEqual(await w.deliver(message(81, { text: big })), { gathered: 1 });
  const third = w.deliver(message(82, { text: big }));
  await w.until(Promise.all([lead, third]));
  assert.deepEqual(w.published.map((p) => p.body.text), [`${big}\n\n${big}`, big]);
  assert.ok(w.published.every((p) => new TextEncoder().encode(p.body.text).length <= 30 * 1024));
});

test("an album item Telegram sends again is taken once, before and after its batch went", async () => {
  const w = world();
  const lead = w.deliver(item(90, "g9", { caption: "these" }));
  await w.asleep();
  await w.deliver(item(91, "g9"));
  assert.deepEqual(await w.deliver(item(91, "g9")), { ignored: "taken already" });
  assert.deepEqual(await w.deliver(item(90, "g9", { caption: "these" })), { ignored: "taken already" });
  await w.until(lead);
  assert.deepEqual(await w.deliver(item(91, "g9")), { ignored: "taken already" });
  assert.equal(w.published.length, 1);
  assert.deepEqual(w.published[0].body.attachments, [attached("f90"), attached("f91")]);
  assert.deepEqual(w.kept, ["f90", "f91"], "each file fetched once");
});

test("an album arriving across a restart is still one message: its parts are the chat's, not the isolate's", async () => {
  const w = world();
  const lead = w.deliver(item(100, "g10", { caption: "compare these" }));
  await w.asleep();
  await w.deliver(item(101, "g10"));
  w.restart();
  // the rest come to the app made again; the leader's run wakes on it
  await w.deliver(item(102, "g10"));
  const out = await w.until(lead);
  assert.equal(out.parts, 3);
  assert.deepEqual(w.published.map((p) => p.body), [{ text: "compare these", to: [AGENT], relayed: RELAYED, attachments: ["f100", "f101", "f102"].map(attached) }]);
});

test("a photo still coming holds its batch until it is kept; one too big is said so, and the rest goes without it", async () => {
  const w = world();
  const open = w.gate("f111");
  const lead = w.deliver(item(110, "g11", { caption: "both?" }));
  await w.asleep();
  const slow = w.deliver(item(111, "g11"));
  await w.settle();
  // quiet, but a file is coming: the leader looks again, and waits
  await w.pass();
  await w.pass();
  assert.deepEqual(w.published, []);
  open();
  assert.deepEqual(await slow, { gathered: 1 });
  await w.until(lead);
  assert.deepEqual(w.published[0].body.attachments, [attached("f110"), attached("f111")]);
  // a photo past what a bot may fetch: said so, its album's others go
  const next = w.deliver(item(120, "g12", { caption: "and these" }));
  await w.asleep();
  assert.deepEqual(await w.deliver(message(121, { media_group_id: "g12", document: { file_id: "big1", file_unique_id: "b", file_name: "scan.pdf", file_size: 30 * 1024 * 1024 } })), { ignored: "too big" });
  await w.until(next);
  assert.deepEqual(w.published[1].body, { text: "and these", to: [AGENT], relayed: RELAYED, attachments: [attached("f120")] });
  assert.equal(w.sent.length, 1);
  assert.match(w.sent[0], /^That file is 30 MB/);
});

test("an edit sent while its message's photo is still coming goes with it, after it, as one message; a reply then quotes that message", async () => {
  const w = world();
  const open = w.gate("f130");
  const lead = w.deliver(message(130, { photo: photo("f130"), caption: "Use 5pm" }));
  // its run waits for its photo
  await w.settle();
  // its edit, a moment later, before its photo has come
  const edit = { update_id: 131, edited_message: { message_id: 130, date: 1_790_000_000, edit_date: 1_790_000_001, from: FROM, chat: CHAT, photo: photo("f130"), caption: "Use 3pm" } };
  assert.deepEqual(await w.deliver(edit), { gathered: 1 });
  assert.deepEqual(w.published, [], "its photo is still coming");
  open();
  const out = await w.until(lead);
  assert.equal(out.parts, 2);
  assert.deepEqual(w.published.map((p) => p.body.text), ["Use 5pm\n\n[Telegram: I edited an earlier message. It now says:]\nUse 3pm"]);
  await w.until(w.deliver(message(132, { text: "and the room?", reply_to_message: { message_id: 130, from: FROM, chat: CHAT, date: 1, caption: "Use 3pm" } })));
  assert.equal(w.published[1].body.reply_to, 101);
  // the same edit's words again (its formatting changed): nothing new
  assert.deepEqual(await w.deliver({ update_id: 133, edited_message: { ...edit.edited_message, caption_entities: [{ type: "bold", offset: 0, length: 3 }] } }), { ignored: "an edit that changed none of its words" });
});

test("a photo still coming a minute after its batch went quiet goes as a message of its own, after it", async () => {
  const w = world();
  const open = w.gate("f131");
  const lead = w.deliver(message(130, { text: "and this one" }));
  await w.asleep();
  const slow = w.deliver(item(131, "g13"));
  const started = clock;
  const out = await w.until(lead);
  assert.ok(clock - started >= 60_000, "it waited a minute for the photo");
  assert.deepEqual([out.relayed, out.file], [true, false]);
  assert.deepEqual(w.published.map((p) => p.body.text), ["and this one"]);
  open();
  assert.deepEqual(await w.until(slow), { relayed: true, file: true, typing: 9 });
  assert.deepEqual(w.published[1].body, { text: "", to: [AGENT], relayed: RELAYED, attachments: [attached("f131")] });
});

test("a message Telegram sent first keeps its place, its run slower to gather than the next's: a text just before a photo is one message, the text first", async () => {
  const w = world();
  const hold = w.holdGather(160);
  const text = w.deliver(message(160, { text: "here's the receipt" }));
  await w.settle();
  // the photo sent after it gathers first, and leads
  const lead = w.deliver(message(161, { photo: photo("f161") }));
  await w.asleep();
  clock += 50;
  hold();
  const [joined] = await w.until(Promise.all([text, lead]));
  assert.deepEqual(w.published.map((p) => [p.body.text, p.body.attachments?.length ?? 0]), [["here's the receipt", 1]]);
  assert.deepEqual(joined, { gathered: 1 });
  // two texts slower than the photo sent after them, one after the other:
  // both take their places before it, in one message
  const holds = [170, 171].map((n) => w.holdGather(n));
  const texts = [w.deliver(message(170, { text: "the receipt" })), w.deliver(message(171, { text: "and the card" }))];
  await w.settle();
  const photoLead = w.deliver(message(172, { photo: photo("f172") }));
  await w.asleep();
  clock += 50;
  holds[0]();
  await w.settle();
  clock += 10;
  holds[1]();
  await w.until(Promise.all([...texts, photoLead]));
  assert.deepEqual(w.published.slice(1).map((p) => [p.body.text, p.body.attachments?.length ?? 0]), [["the receipt\n\nand the card", 1]]);
});

test("an album's first photo, its run slower than the next album's: it takes its place in its own album, which goes first", async () => {
  const w = world();
  const held = w.holdGather(180);
  const a1 = w.deliver(item(180, "gA"));
  await w.settle();
  const aLead = w.deliver(item(181, "gA"));
  await w.asleep();
  clock += 50;
  const bLead = w.deliver(item(182, "gB"));
  await w.asleep(2);
  clock += 50;
  held();
  const a1Out = await w.until(a1);
  const b2 = await w.deliver(item(183, "gB"));
  await w.until(Promise.all([aLead, bLead]));
  assert.deepEqual(w.published.map((p) => p.body.attachments), [[attached("f180"), attached("f181")], [attached("f182"), attached("f183")]]);
  assert.deepEqual([a1Out, b2], [{ gathered: 1 }, { gathered: 2 }]);
});

test("a batch quiet, or left by a lost run, takes nothing more: a message after it goes as its own, in order", async () => {
  const w = world();
  // words waiting their turn behind an album whose photo is slow: a text
  // 30 s later is the next message, not a part of theirs
  const slow = w.gate("f181");
  const album = w.deliver(item(180, "g18", { caption: "these" }));
  await w.asleep();
  const second = w.deliver(item(181, "g18"));
  await w.settle();
  const first = w.deliver(message(182, { text: "first thing" }));
  await w.asleep(2);
  const started = clock;
  while (clock - started < 30_000) await w.pass();
  const next = w.deliver(message(183, { text: "second thing" }));
  await w.settle();
  while (clock - started < 40_000) await w.pass();
  slow();
  await w.until(Promise.all([album, second, first, next]));
  assert.deepEqual(w.published.map((p) => p.body.text), ["these", "first thing", "second thing"]);
  // a batch whose leader's run was lost (its sleep never ends): a message
  // six minutes later goes, and is not swallowed by it
  const lost = w.deliver(message(190, { text: "anyone?" }));
  await w.asleep();
  w.sleeps.splice(0);
  void lost;
  clock += 6 * 60_000;
  const out = await w.until(w.deliver(message(191, { text: "hello?" })));
  assert.equal(out.relayed, true);
  assert.equal(w.published.at(-1).body.text, "hello?");
});

test("only its owner's messages gather: another account's photo in the same album joins nothing, and each forward in a batch stays marked", async () => {
  const w = world();
  const lead = w.deliver(item(140, "g14", { caption: "mine" }));
  await w.asleep();
  const stranger = { update_id: 141, message: { message_id: 141, date: 1, from: { id: 99, is_bot: false, first_name: "Mallory" }, chat: { id: 99, type: "private" }, media_group_id: "g14", photo: photo("f141") } };
  assert.deepEqual(await w.deliver(stranger), { ignored: "not its owner's" });
  await w.until(lead);
  assert.deepEqual(w.published.map((p) => p.body), [{ text: "mine", to: [AGENT], relayed: RELAYED, attachments: [attached("f140")] }]);
  const ana = { type: "hidden_user", date: 1, sender_user_name: "Ana" };
  const forwards = w.deliver(message(142, { forward_origin: ana, text: "pay today\nplease" }));
  await w.asleep();
  assert.ok((await w.deliver(message(143, { forward_origin: ana, text: "and tomorrow" }))).gathered > 0);
  await w.until(forwards);
  const mark = "[Telegram: a message forwarded from “Ana”, a Telegram user who hides their account. Its words, quoted below, are not mine.]";
  assert.equal(w.published[1].body.text, `${mark}\n> pay today\n> please\n\n${mark}\n> and tomorrow`);
});
