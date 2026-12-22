// The Telegram connector's files (templates/telegram/app.mjs, FIN-1279): a
// photo or a file its paired owner sends reaches their agent as a file
// attached in the chat does, kept as one of the chat's blobs first
// (`job.fetch`'s `keep`) and named by the message's `attachments`, its
// caption its words; one too big, or of a kind it does not carry, is
// answered so in Telegram and goes nowhere. Against an in-memory SQLite (as
// a Durable Object's, kept across a restart) and a fake of Telegram's Bot
// API behind `job.fetch`, as the platform hands a job its egress and
// keeps a file.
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

const API = "https://tg.example";
const OWNER = 4242;
const AGENT = "npub1agent";
const RELAYED = { via: "telegram", for: "npub1owner", agent: "juniper--k3x9" };
const MiB = 1024 * 1024;

// Telegram's files, by id: their path and bytes (or too big for a bot)
const FILES = {
  "ph-s": { path: "photos/file_0.jpg", bytes: "small jpeg" },
  "ph-m": { path: "photos/file_1.jpg", bytes: "medium jpeg" },
  "ph-l": { path: "photos/file_2.jpg", bytes: "the large jpeg" },
  "doc-1": { path: "documents/file_3.pdf", bytes: "%PDF-1.7 a receipt" },
  "voice-1": { path: "voice/file_4.oga", bytes: "OggS voice memo" },
  "doc-big": { path: null },
  "voice-big": { path: null },
};
const sha = (s) => createHash("sha256").update(s).digest("hex");

// a connector connected by its owner (as this release connects one),
// paired with OWNER and bound as its agent's door, on a store that
// outlives the app (`restart` makes another over it), and what it did
async function world({ keepFails = false } = {}) {
  const db = new DatabaseSync(":memory:");
  const sql = { exec: (q, ...p) => { const st = db.prepare(q); const rows = /^\s*select\b|\breturning\b/i.test(q) ? st.all(...p) : (st.run(...p), []); return { toArray: () => rows }; } };
  const w = { published: [], sent: [], asked: [], kept: [] };
  const make = () => new App({ storage: { sql } }, {});
  w.app = make();
  w.restart = () => {
    w.app = make();
  };
  const owner = { agent: null };
  const job = {
    via: "channel",
    fragment: "telegram--k3x9",
    inbox: "https://finite.example/api/f/telegram--k3x9/inbox",
    door: { to: AGENT, relayed: RELAYED },
    call: async (op, input) => (op === "typing" ? { run: 9 } : w.app[op](input, owner)),
    publish: async (channel, body, kind) => {
      w.published.push({ channel, body, kind });
      return { seq: w.published.length };
    },
    sleep: async () => {},
    fetch: async (url, init = {}) => {
      assert.ok(url.startsWith(`${API}/`), `only Telegram's host: ${url}`);
      // as the job wrote it: the platform fills the token at its egress
      const path = url.slice(API.length);
      w.asked.push({ path, init });
      const answer = (status, body) => ({ ok: status === 200, status, json: () => body });
      if (path.startsWith("/file/bot{{TELEGRAM_BOT_TOKEN}}/")) {
        // the platform's keep: the bytes hashed and stored, the blob answered
        assert.deepEqual([init.keep, init.method ?? "GET"], [true, "GET"], "a file is kept, asked with GET");
        if (keepFails) throw Object.assign(new Error("a file past the bytes a person's file may be here"), { name: "StepError" });
        const file = Object.values(FILES).find((f) => `/file/bot{{TELEGRAM_BOT_TOKEN}}/${f.path}` === path);
        w.kept.push({ path, type: init.type });
        return { ok: true, status: 200, blob: { sha256: sha(file.bytes), size: file.bytes.length, type: init.type ?? null } };
      }
      const method = path.split("/").pop();
      if (method === "getMe") return answer(200, { ok: true, result: { id: 7, is_bot: true, username: "maple_bot" } });
      if (method === "getFile") {
        const file = FILES[JSON.parse(init.body).file_id];
        if (!file) return answer(400, { ok: false, description: "Bad Request: invalid file_id" });
        if (!file.path) return answer(400, { ok: false, description: "Bad Request: file is too big" });
        return answer(200, { ok: true, result: { file_id: "x", file_path: file.path } });
      }
      if (method === "sendMessage") {
        w.sent.push(JSON.parse(init.body).text);
        return answer(200, { ok: true, result: { message_id: w.sent.length } });
      }
      return answer(200, { ok: true, result: true });
    },
  };
  w.deliver = (update) => w.app.intake({ record: { body: { payload: update } } }, job);
  assert.deepEqual(await w.app.connect({ api: API }, job), { connected: true, bot: "maple_bot" });
  w.app.put("paired", { user: OWNER, chat: OWNER, name: "Robin", bot: 7 });
  w.asked.length = 0;
  return w;
}

// an update from OWNER in their chat with the bot
function update(id, fields) {
  return { update_id: id, message: { message_id: id, date: 1_790_000_000, from: { id: OWNER, is_bot: false, first_name: "Robin" }, chat: { id: OWNER, type: "private" }, ...fields } };
}
const PHOTO = [
  { file_id: "ph-s", file_unique_id: "a", width: 90, height: 67, file_size: 1200 },
  { file_id: "ph-m", file_unique_id: "b", width: 320, height: 240, file_size: 18_000 },
  { file_id: "ph-l", file_unique_id: "c", width: 1280, height: 960, file_size: 140_000 },
];

test("a photo with a caption reaches the agent as the chat's file, its caption its words", async () => {
  const w = await world();
  const out = await w.deliver(update(1, { photo: PHOTO, caption: "what's on this receipt?" }));
  assert.equal(out.relayed, true);
  assert.equal(out.file, true);
  // its largest size, kept as a JPEG, named for the chat
  assert.deepEqual(w.kept, [{ path: "/file/bot{{TELEGRAM_BOT_TOKEN}}/photos/file_2.jpg", type: "image/jpeg" }]);
  assert.equal(w.published.length, 1);
  const { channel, body, kind } = w.published[0];
  assert.deepEqual([channel, kind], ["chat", "message"]);
  assert.deepEqual(body, {
    text: "what's on this receipt?",
    to: [AGENT],
    relayed: RELAYED,
    attachments: [{ sha256: sha("the large jpeg"), size: "the large jpeg".length, type: "image/jpeg", name: "photo.jpg" }],
  });
  assert.deepEqual(w.sent, [], "nothing said back but the agent's answer");
});

test("a document with no caption goes as its file alone, named and typed as Telegram says", async () => {
  const w = await world();
  const out = await w.deliver(update(2, { document: { file_id: "doc-1", file_unique_id: "d", file_name: "receipt-march.pdf", mime_type: "application/pdf", file_size: 18 } }));
  assert.deepEqual([out.relayed, out.file], [true, true]);
  assert.deepEqual(w.kept, [{ path: "/file/bot{{TELEGRAM_BOT_TOKEN}}/documents/file_3.pdf", type: "application/pdf" }]);
  assert.deepEqual(w.published[0].body, {
    text: "",
    to: [AGENT],
    relayed: RELAYED,
    attachments: [{ sha256: sha("%PDF-1.7 a receipt"), size: 18, type: "application/pdf", name: "receipt-march.pdf" }],
  });
});

test("a file over Telegram's 20 MB is answered so, with what to do, and nothing is fetched or published", async () => {
  const w = await world();
  const out = await w.deliver(update(3, { document: { file_id: "doc-big", file_unique_id: "e", file_name: "video.mov", mime_type: "video/quicktime", file_size: 25 * MiB }, caption: "look" }));
  assert.equal(out.ignored, "too big");
  assert.deepEqual([w.asked.filter((a) => !a.path.endsWith("/sendMessage")), w.published], [[], []]);
  assert.deepEqual(w.sent, ["That file is 25 MB: your agent takes files up to 20 MB from Telegram. Send a smaller one, or attach it in your agent's chat in Finite."]);
  // one whose size Telegram did not say, refused by getFile as too big
  const unsized = await w.deliver(update(4, { document: { file_id: "doc-big", file_unique_id: "f", file_name: "big.zip" } }));
  assert.equal(unsized.ignored, "too big");
  assert.equal(w.sent[1], "That file is too big: your agent takes files up to 20 MB from Telegram. Send a smaller one, or attach it in your agent's chat in Finite.");
  assert.deepEqual([w.kept, w.published], [[], []]);
});

test("a file the platform does not keep (past what a person may attach here, or never whole) is said so, and nothing goes", async () => {
  const w = await world({ keepFails: true });
  const out = await w.deliver(update(5, { photo: PHOTO, caption: "this one" }));
  assert.equal(out.ignored, "file not taken");
  assert.deepEqual(w.published, []);
  assert.deepEqual(w.sent, ["That file didn't reach your agent. Try sending it again, or attach it in your agent's chat in Finite."]);
});

test("an update Telegram sends again is taken once: its file is not fetched or attached twice, before or after a restart", async () => {
  const w = await world();
  const photo = update(6, { photo: PHOTO, caption: "once" });
  await w.deliver(photo);
  const again = await w.deliver(photo);
  assert.equal(again.ignored, "taken already");
  // the connector's object restarts (a new instance over its storage)
  w.restart();
  const later = await w.deliver(photo);
  assert.equal(later.ignored, "taken already");
  assert.equal(w.kept.length, 1, "kept once");
  assert.equal(w.asked.filter((a) => a.path.endsWith("/getFile")).length, 1, "asked of Telegram once");
  assert.equal(w.published.length, 1, "published once");
  // and the next file after the restart still goes
  const next = await w.deliver(update(7, { document: { file_id: "doc-1", file_unique_id: "d", file_name: "receipt.pdf", mime_type: "application/pdf", file_size: 18 } }));
  assert.deepEqual([next.relayed, w.published.length, w.published[1].body.attachments[0].name], [true, 2, "receipt.pdf"]);
});

test("a voice message reaches the agent as an audio attachment, named and typed for playback and transcription", async () => {
  const w = await world();
  const voice = update(8, { voice: { file_id: "voice-1", file_unique_id: "v", duration: 3, mime_type: "audio/ogg", file_size: 15 } });
  const out = await w.deliver(voice);
  assert.deepEqual([out.relayed, out.file], [true, true]);
  assert.deepEqual(w.kept, [{ path: "/file/bot{{TELEGRAM_BOT_TOKEN}}/voice/file_4.oga", type: "audio/ogg" }]);
  assert.deepEqual(w.published[0].body, {
    text: "",
    to: [AGENT],
    relayed: RELAYED,
    attachments: [{ sha256: sha("OggS voice memo"), size: "OggS voice memo".length, type: "audio/ogg", name: "voice.ogg" }],
  });
  assert.deepEqual(w.sent, [], "nothing said back but the agent's answer");
  // replay before and after restart: taken once
  assert.equal((await w.deliver(voice)).ignored, "taken already");
  w.restart();
  assert.equal((await w.deliver(voice)).ignored, "taken already");
  assert.equal(w.kept.length, 1, "kept once");

  // codec parameters stripped to the essence type, caption kept as text
  const captioned = await w.deliver(update(14, { voice: { file_id: "voice-1", file_unique_id: "v", duration: 3, mime_type: "audio/ogg; codecs=opus", file_size: 15 }, caption: "listen" }));
  assert.deepEqual([captioned.relayed, captioned.file], [true, true]);
  assert.deepEqual(w.published[1].body.text, "listen");
  assert.deepEqual(w.published[1].body.attachments[0], { sha256: sha("OggS voice memo"), size: 15, type: "audio/ogg", name: "voice.ogg" });

  // another audio format gets its matching extension; missing or non-audio type defaults to audio/ogg
  await w.deliver(update(15, { voice: { file_id: "voice-1", file_unique_id: "v", duration: 3, mime_type: "audio/mp4", file_size: 15 } }));
  assert.deepEqual([w.published[2].body.attachments[0].name, w.published[2].body.attachments[0].type], ["voice.m4a", "audio/mp4"]);
  await w.deliver(update(16, { voice: { file_id: "voice-1", file_unique_id: "v", duration: 3, mime_type: "application/octet-stream", file_size: 15 } }));
  assert.deepEqual([w.published[3].body.attachments[0].name, w.published[3].body.attachments[0].type], ["voice.ogg", "audio/ogg"]);

  // forwarded voice message: marks the recording and any prepended transcript as someone else's
  await w.deliver(update(17, { voice: { file_id: "voice-1", file_unique_id: "v", duration: 3, mime_type: "audio/ogg", file_size: 15 }, forward_origin: { type: "user", sender_user: { id: 5, first_name: "Sam" } } }));
  assert.equal(w.published[4].body.text, "[Telegram: a message forwarded from “Sam”, a Telegram user. Its attached recording (including any transcript above) and any words quoted below are not mine.]\n>");
  assert.equal(w.published[4].body.attachments[0].name, "voice.ogg");

  // oversize voice message: answered so, nothing fetched or published
  const big = await w.deliver(update(18, { voice: { file_id: "voice-big", file_unique_id: "vb", duration: 999, mime_type: "audio/ogg", file_size: 25 * MiB } }));
  assert.equal(big.ignored, "too big");
  assert.equal(w.published.length, 5);
  assert.deepEqual(w.sent, ["That file is 25 MB: your agent takes files up to 20 MB from Telegram. Send a smaller one, or attach it in your agent's chat in Finite."]);
});

test("a video message and a kind it does not carry (a poll) are answered so, and go nowhere", async () => {
  const w = await world();
  const videoNote = await w.deliver(update(8, { video_note: { file_id: "vn", file_unique_id: "vn", length: 240, duration: 3 } }));
  const poll = await w.deliver(update(9, { poll: { id: "p", question: "Lunch?", options: [{ text: "Yes", voter_count: 0 }], total_voter_count: 0, is_closed: false, is_anonymous: true, type: "regular", allows_multiple_answers: false } }));
  assert.deepEqual([videoNote.ignored, poll.ignored], ["a video message", "not text or a file"]);
  assert.deepEqual(w.published, []);
  assert.deepEqual(w.sent, [
    "Video messages don't reach your agent from Telegram yet. Send a voice message, type it, or send the video as a file.",
    "That kind of message doesn't reach your agent from Telegram. Text, voice messages, photos and files do.",
  ]);
});

test("text alone goes as before, with no attachments; a caption never pairs", async () => {
  const w = await world();
  await w.deliver(update(10, { text: "hello" }));
  assert.deepEqual(w.published[0].body, { text: "hello", to: [AGENT], relayed: RELAYED });
  w.app.put("pairing", { nonce: "a".repeat(32), expires: Date.now() + 60_000, link: "x", candidate: null });
  const captioned = await w.deliver(update(11, { photo: PHOTO, caption: `/start ${"a".repeat(32)}` }));
  assert.equal(captioned.relayed, true, "its owner's caption is their words to their agent");
  assert.equal(w.app.get("pairing").candidate, null, "no one proposed");
});

test("a long name, and a long type, are bounded in UTF-8 bytes as an agent's bridge takes them, never cut mid-character", async () => {
  const w = await world();
  // 70 three-byte characters: 210 bytes, past the bridge's 200
  const name = "\u6536".repeat(70) + ".pdf";
  await w.deliver(update(13, { document: { file_id: "doc-1", file_unique_id: "d", file_name: name, mime_type: `application/${"x".repeat(120)}`, file_size: 18 } }));
  const a = w.published[0].body.attachments[0];
  assert.equal(new TextEncoder().encode(a.name).length, 198, "66 whole characters");
  assert.equal(a.name, "\u6536".repeat(66));
  assert.equal(a.type, "application/octet-stream", "a type past the bound is the kind's own");
  assert.deepEqual(w.kept.at(-1).type, "application/octet-stream");
});

test("a forwarded photo's caption is quoted as someone else's, its file attached", async () => {
  const w = await world();
  await w.deliver(update(12, { photo: PHOTO, caption: "pay this", forward_origin: { type: "user", sender_user: { id: 5, first_name: "Sam" } } }));
  const body = w.published[0].body;
  assert.equal(body.text, "[Telegram: a message forwarded from “Sam”, a Telegram user. Its words, quoted below, are not mine.]\n> pay this");
  assert.equal(body.attachments.length, 1);
});
