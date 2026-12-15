// The hosted reader's real normalizer and the archive against in-memory SQLite.
import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { DatabaseSync } from "node:sqlite";

const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
}`;
// The supervisor normally supplies these two modules to the app facet.
// This fixture exercises its real mutation wrapper, with only the limits
// used by that path implemented.
const LIMITS = `export const RECORD_BODY_MAX_BYTES=0, EFFECTS_MAX=0, RESULT_MAX_BYTES=1048576,
  APP_DB_MAX_BYTES=1048576, FILE_WRITE_MAX_BYTES=0, FILE_WRITES_MAX=0, PATH_MAX_BYTES=0,
  POINTER_MAX_BYTES=0, PUSH_WHO_MAX_CHARS=0, PUSH_PAYLOAD_MAX_BYTES=0, PEOPLE_MAX=0,
  AI_TEXT_MAX_BYTES=0, RESERVED_OP_NAMES=new Set(), utf8Bytes=s=>Buffer.byteLength(s),
  validKind=null, validRepoPath=null, isBlobPointer=null;`;
const archive = new URL("../../../templates/signal-chute/app.mjs", import.meta.url).href;
const platform = new URL("../../../cell/platform.mjs", import.meta.url).href;
registerHooks({ resolve(spec, context, next) {
  const data = source => ({ url: "data:text/javascript," + encodeURIComponent(source), shortCircuit: true });
  if (spec === "cloudflare:workers") return data(BASE);
  if (context.parentURL === platform && spec === "./app.js") return { url: archive, shortCircuit: true };
  if (context.parentURL === platform && spec === "./limits.js") return data(LIMITS);
  return next(spec, context);
} });

const { App: Facet } = await import(platform);
const { App, makeBrainExternalId } = await import(archive);
const { normalizeEnvelope, chunkBufferB64, sha256Hex } = await import(new URL("../../../images/signal-reader/server.mjs", import.meta.url).href);

function makeApp(Type = App) {
  const db = new DatabaseSync(":memory:");
  const sql = {
    exec(q, ...args) {
      assert.ok(args.length <= 100, "SQLite bind limit exceeded: " + args.length);
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0], [Symbol.iterator]: () => rows.values() };
    },
  };
  class Storage {
    sql = sql;
    transactionSync(run) { return run(); }
  }
  class Context { storage = new Storage(); }
  return { app: new Type(new Context(), {}), db };
}

const trigger = { role: "editor", principal: "archive", selfJob: true, agent: null };
const ingest = (app, input) => app.bridge_ingest_events(input, trigger);
function share(app, { chatId, optedIn, sendToBrain = false }) {
  return app.share_chat({ chat: { chatId, kind: chatId.split(":")[0], name: chatId }, key: optedIn ? "key" : null, sendToBrain, confirm: true });
}

test("delegated editors cannot inject messages or acknowledge a Brain delivery", () => {
  const { app } = makeApp(Facet);
  const delegated = { role: "editor", principal: "owner", agent: "other" };
  for (const op of ["bridge_ingest_events", "record_brain_sync"]) {
    const call = meta => JSON.parse(app.__mutate("id", op, "sha", '{"selfJob":true}', { ...meta, ephemeral: true }));
    assert.throws(() => call(delegated), /own job/);
    assert.throws(() => call({ ...delegated, agent: null }), /own job/);
    assert.ok(call(trigger).result);
  }
});

function makeJob(app, invokeImpl) {
  return {
    via: "cron",
    call: async (op, input) => app[op](input, trigger),
    invoke: invokeImpl,
  };
}

test("opt-in isolation: unchecked chats stay hidden and reject ingest", () => {
  const { app } = makeApp();

  // Viewers see nothing until opted in.
  assert.equal(app.list_chats().chats.length, 0);
  assert.equal(app.owner_state().chats.length, 0);
  assert.throws(() => app.read_chat({ chatId: "dm:bob" }), /not opted in/);

  // Direct ingest for unchecked chat is rejected.
  const rej = ingest(app, {
    events: [
      { kind: "message", chatId: "dm:bob", epoch: 1, msgId: "bob:100", tsMs: 1700000000000, senderId: "bob", senderName: "Bob", fromMe: false, body: "SECRET_BOB" },
    ],
  });
  assert.equal(rej.accepted, 0);
  assert.equal(rej.skippedNotOptedIn, 1);
  assert.equal(app.search({ q: "SECRET_BOB" }).count, 0);
});

test("messages, edits, deletes, reactions, and chunked attachments roundtrip + instant purge with epoch fencing", () => {
  const { app, db } = makeApp();

  const opt = share(app, { chatId: "dm:alice", optedIn: true });
  assert.equal(opt.optedIn, true);
  const epoch = opt.epoch;

  const sampleBytes = Buffer.from("PNG_BINARY_PAYLOAD_".repeat(50));
  const chunks = chunkBufferB64(sampleBytes, 128);
  assert.ok(chunks.length > 2, "splits across multiple chunks");
  const digest = sha256Hex(sampleBytes);

  const ts1 = Date.parse("2026-12-14T18:00:00.000Z");
  const ts2 = Date.parse("2026-12-14T18:05:00.000Z");

  // Ingest normal message + disappearing canary + attachment + chunks + reactions + edit.
  const ing = ingest(app, {
    events: [
      {
        kind: "message",
        chatId: "dm:alice",
        epoch,
        msgId: `alice:${ts1}`,
        tsMs: ts1,
        senderId: "alice",
        senderName: "Alice",
        fromMe: false,
        body: "Book cabin for Jan 16",
        attachments: [
          {
            id: "att-1",
            filename: "cabin.png",
            contentType: "image/png",
            sizeBytes: sampleBytes.length,
            width: 800,
            height: 600,
            voiceNote: false,
            caption: "Floorplan view",
            sha256: digest,
            totalChunks: chunks.length,
          },
        ],
      },
      ...chunks.map((dataB64, idx) => ({
        kind: "attachment_chunk",
        chatId: "dm:alice",
        epoch,
        attachmentId: "att-1",
        chunkIndex: idx,
        totalChunks: chunks.length,
        dataB64,
      })),
      {
        kind: "message",
        chatId: "dm:alice",
        epoch,
        msgId: `alice:${ts2}`,
        tsMs: ts2,
        senderId: "alice",
        senderName: "Alice",
        fromMe: false,
        expiresInSeconds: 60,
        body: "DISAPPEARING_CANARY",
      },
      {
        kind: "reaction",
        chatId: "dm:alice",
        epoch,
        targetMsgId: `alice:${ts1}`,
        reactorId: "me",
        reactorName: "You",
        emoji: "👍",
        remove: false,
        tsMs: ts1 + 10_000,
      },
      {
        kind: "reaction",
        chatId: "dm:alice",
        epoch,
        targetMsgId: `alice:${ts1}`,
        reactorId: "alice",
        reactorName: "Alice",
        emoji: "👍",
        remove: false,
        tsMs: ts1 + 12_000,
      },
      {
        kind: "edit",
        chatId: "dm:alice",
        epoch,
        targetMsgId: `alice:${ts1}`,
        body: "Book Big Bear cabin for Jan 16-18",
        tsMs: ts1 + 20_000,
      },
    ],
  });
  assert.equal(ing.skippedEphemeral, 1, "disappearing message rejected server-side");
  assert.equal(app.search({ q: "DISAPPEARING_CANARY" }).count, 0);

  // Verify hydrated read_chat (edit + grouped reactions + ready attachment).
  const read = app.read_chat({ chatId: "dm:alice" });
  assert.equal(read.messages.length, 1);
  const m = read.messages[0];
  assert.equal(m.body, "Book Big Bear cabin for Jan 16-18");
  assert.ok(m.editedAt > 0);
  assert.deepEqual(m.reactions, [{ emoji: "👍", count: 2, reactors: ["You", "Alice"] }]);
  assert.equal(m.attachments.length, 1);
  assert.equal(m.attachments[0].ready, true);
  assert.equal(m.attachments[0].caption, "Floorplan view");

  // Search by reaction emoji and attachment caption works.
  assert.equal(app.search({ q: "👍", hasReactions: true }).count, 1);
  assert.equal(app.search({ q: "Floorplan", hasAttachments: true }).count, 1);

  // Attachment bytes reconstruct identically.
  const att = app.read_attachment({ attachmentId: "att-1" });
  assert.equal(att.ready, true);
  assert.deepEqual(Buffer.from(att.dataB64, "base64"), sampleBytes);

  // Removing a reaction updates grouped reactions.
  ingest(app, {
    events: [{ kind: "reaction", chatId: "dm:alice", epoch, targetMsgId: `alice:${ts1}`, reactorId: "alice", emoji: "👍", remove: true, tsMs: ts1 + 30_000 }],
  });
  assert.deepEqual(app.read_chat({ chatId: "dm:alice" }).messages[0].reactions, [{ emoji: "👍", count: 1, reactors: ["You"] }]);

  // Unchecking the chat immediately purges messages, reactions, and attachment chunks + bumps epoch.
  const unopt = share(app, { chatId: "dm:alice", optedIn: false });
  assert.equal(unopt.purgedMessages, 1);
  assert.equal(unopt.purgedAttachments, 1);
  assert.equal(unopt.purgedReactions, 1);
  assert.ok(unopt.epoch > epoch);

  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM messages").get().n, 0);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM reactions").get().n, 0);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM attachments").get().n, 0);
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM attachment_chunks").get().n, 0);
  assert.throws(() => app.read_attachment({ attachmentId: "att-1" }), /not opted in/);

  // Re-opting in uses a higher epoch; stale in-flight event with old epoch is rejected!
  const reopt = share(app, { chatId: "dm:alice", optedIn: true });
  const stale = ingest(app, {
    events: [{ kind: "message", chatId: "dm:alice", epoch, msgId: "stale:1", tsMs: ts1, senderId: "alice", senderName: "Alice", fromMe: false, body: "STALE" }],
  });
  assert.equal(stale.accepted, 0);
  assert.equal(stale.skippedStaleEpoch, 1);
  assert.ok(reopt.epoch > epoch);
});

test("Brain Chute sync_brain delivers daily mutable snapshots with reactions and attachment metadata", async () => {
  const { app } = makeApp();
  app.configure({ brain: "my-brain--ab12", wiki: "work" });
  const gOpt = share(app, { chatId: "group:eng", optedIn: true, sendToBrain: true });
  const pOpt = share(app, { chatId: "dm:private", optedIn: true, sendToBrain: false });

  const ts = Date.parse("2026-12-14T15:00:00.000Z");
  ingest(app, {
    events: [
      {
        kind: "message",
        chatId: "group:eng",
        epoch: gOpt.epoch,
        msgId: `alice:${ts}`,
        tsMs: ts,
        senderId: "alice",
        senderName: "Alice",
        fromMe: false,
        body: "Decision: ship Signal Chute v0",
        attachments: [{ id: "att-voice", filename: "note.m4a", contentType: "audio/mp4", sizeBytes: 42000, voiceNote: true, caption: "Quick context", totalChunks: 0 }],
      },
      {
        kind: "message",
        chatId: "dm:private",
        epoch: pOpt.epoch,
        msgId: `p:${ts}`,
        tsMs: ts,
        senderId: "p",
        senderName: "Pat",
        fromMe: false,
        body: "PRIVATE_NOT_FOR_BRAIN",
      },
    ],
  });

  const invoked = [];
  const job = makeJob(app, async (target, op, input) => {
    invoked.push({ target, op, input });
    return {
      commit: "abc123456789",
      created: input.items.length,
      skipped_duplicate: 0,
      rejected: 0,
      items: input.items.map((it, idx) => ({
        index: idx,
        source: it.source,
        externalId: it.externalId,
        wiki: it.wiki,
        status: "created",
        path: `${it.wiki}/raw/${it.source}/2026-12-14-snap.md`,
        commit: "abc123456789",
      })),
    };
  });

  const first = await app.sync_brain({}, job);
  assert.equal(first.sent, 1);
  assert.equal(first.created, 1);
  assert.equal(invoked.length, 1);
  assert.equal(invoked[0].target, "my-brain--ab12");
  assert.equal(invoked[0].op, "ingest");
  const item = invoked[0].input.items[0];
  assert.equal(item.source, "signal");
  assert.equal(item.wiki, "work");
  assert.equal(item.externalId, makeBrainExternalId("group:eng", "2026-12-14"));
  assert.match(item.markdown, /untrusted_source:\*\* true/);
  assert.match(item.markdown, /BEGIN UNTRUSTED EXTERNAL CONTENT/);
  assert.match(item.markdown, /Decision: ship Signal Chute v0/);
  assert.match(item.markdown, /Voice note: note\.m4a/);
  assert.doesNotMatch(item.markdown, /PRIVATE_NOT_FOR_BRAIN/);

  // Second run with no changes sends nothing.
  const idle = await app.sync_brain({}, job);
  assert.equal(idle.sent, 0);

  // Adding a reaction later that day marks the day dirty and supersedes the same externalId!
  ingest(app, {
    events: [
      { kind: "reaction", chatId: "group:eng", epoch: gOpt.epoch, targetMsgId: `alice:${ts}`, reactorId: "me", reactorName: "You", emoji: "🚀", remove: false, tsMs: ts + 60_000 },
    ],
  });
  const second = await app.sync_brain({}, job);
  assert.equal(second.sent, 1);
  const updated = invoked[1].input.items[0];
  assert.equal(updated.externalId, item.externalId);
  assert.match(updated.markdown, /🚀 ×1 \(You\)/);
});

test("hosted Signal reader normalizeEnvelope filters unchecked, Note to Self, and disappearing messages while normalizing syncMessage, reactions, edits, deletes, and attachments", t => {
  const selfIds = new Set(["uuid-me", "+15550000001"]);
  const allowlist = new Map([["dm:uuid-alice", { chatId: "dm:uuid-alice", epoch: 3 }]]);
  const nameMap = new Map([["uuid-alice", "Alice"]]);

  // Note to self is dropped.
  const nts = normalizeEnvelope(
    { sourceUuid: "uuid-me", syncMessage: { sentMessage: { destinationUuid: "uuid-me", timestamp: 1000, message: "private note" } } },
    { selfIds, allowlist, nameMap },
  );
  assert.equal(nts.dropped, "excluded");

  // Unchecked DM is dropped.
  const unchecked = normalizeEnvelope(
    { sourceUuid: "uuid-bob", dataMessage: { timestamp: 1000, message: "secret" } },
    { selfIds, allowlist, nameMap },
  );
  assert.equal(unchecked.dropped, "not_opted_in");

  // Disappearing message in opted-in DM is dropped.
  const dis = normalizeEnvelope(
    { sourceUuid: "uuid-alice", dataMessage: { timestamp: 1000, expiresInSeconds: 30, message: "ephemeral" } },
    { selfIds, allowlist, nameMap },
  );
  assert.equal(dis.dropped, "ephemeral");

  const normalize = dataMessage => normalizeEnvelope({ sourceUuid: "uuid-alice", dataMessage }, { selfIds, allowlist, nameMap });
  assert.equal(normalize({ viewOnce: true, message: "private" }).dropped, "ephemeral");
  assert.equal(normalize({ reaction: { targetAuthorUuid: "uuid-me", targetSentTimestamp: 123, emoji: "👍" } }).events[0].kind, "reaction");
  assert.equal(normalize({ remoteDelete: { timestamp: 123 } }).events[0].targetMsgId, "uuid-alice:123");
  const edit = normalizeEnvelope({ sourceUuid: "uuid-alice", editMessage: { targetSentTimestamp: 123, dataMessage: { message: "edited" } } }, { selfIds, allowlist, nameMap });
  assert.equal(edit.events[0].kind, "edit");
  assert.equal(edit.events[0].body, "edited");
  const attachmentDir = mkdtempSync(join(tmpdir(), "signal-attachment-"));
  t.after(() => rmSync(attachmentDir, { recursive: true, force: true }));
  writeFileSync(join(attachmentDir, "a1"), "hello");

  // Outgoing syncMessage to Alice + attachment bytes -> message + chunk event.
  const out = normalizeEnvelope(
    {
      sourceUuid: "uuid-me",
      syncMessage: {
        sentMessage: {
          destinationUuid: "uuid-alice",
          timestamp: 2000,
          message: "See attached",
          attachments: [{ id: "a1", filename: "doc.txt", contentType: "text/plain" }],
        },
      },
    },
    { selfIds, allowlist, nameMap, attachmentDir },
  );
  assert.equal(out.dropped, null);
  assert.equal(out.events.length, 2);
  assert.equal(out.events[0].kind, "message");
  assert.equal(out.events[0].fromMe, true);
  assert.equal(out.events[0].epoch, 3);
  assert.equal(out.events[1].kind, "attachment_chunk");
  assert.equal(Buffer.from(out.events[1].dataB64, "base64").toString("utf8"), "hello");
});

test("the archive pages large attachments within the platform result size", () => {
  const { app } = makeApp();
  const chatId = "dm:alice";
  const { epoch } = share(app, { chatId, optedIn: true });
  const bytes = Buffer.alloc(1200000, 17);
  const chunks = chunkBufferB64(bytes, 33000);
  ingest(app, { events: [
    { kind: "message", chatId, epoch, msgId: "photo", tsMs: 1700000000000,
      attachments: [{ id: "img", sizeBytes: bytes.length, contentType: "image/jpeg", totalChunks: chunks.length }] },
    ...chunks.map((dataB64, chunkIndex) => ({ kind: "attachment_chunk", chatId, epoch, attachmentId: "img", dataB64, chunkIndex, totalChunks: chunks.length })),
  ] });
  const first = app.read_attachment({ attachmentId: "img" });
  assert.ok(first.nextChunk > 0);
  assert.ok(JSON.stringify(first).length < 1024 * 1024);
  const second = app.read_attachment({ attachmentId: "img", startChunk: first.nextChunk });
  assert.equal(second.nextChunk, null);
  assert.deepEqual(Buffer.concat([first, second].map(p => Buffer.from(p.dataB64, "base64"))), bytes);
});

test("late Brain receipts cannot clear newer messages or a changed destination", () => {
  const { app, db } = makeApp();
  const chatId = "dm:alice";
  app.configure({ brain: "brain--1234", wiki: "home" });
  const { epoch } = share(app, { chatId, optedIn: true, sendToBrain: true });
  const add = n => ingest(app, { events: [{ kind: "message", chatId, epoch, msgId: String(n), tsMs: 1700000000000 + n, body: String(n) }] });
  const receipt = () => {
    const { brain, wiki, snapshots: [snapshot] } = app.brain_sync_plan();
    return { brain, wiki, synced: [{ ...snapshot, commit: "abcd", path: "page.md" }] };
  };
  add(1);
  const late = receipt();
  add(2);
  assert.equal(app.record_brain_sync(late, trigger).updated, 0);
  for (const change of [{ brain: "other--4321" }, { wiki: "work" }]) {
    const sent = receipt();
    assert.equal(app.record_brain_sync(sent, trigger).updated, 1);
    assert.equal(app.brain_sync_plan().snapshots.length, 0);
    app.configure(change);
    assert.equal(app.record_brain_sync(sent, trigger).updated, 0);
    assert.equal(app.brain_sync_plan().snapshots.length, 1);
    const row = db.prepare("SELECT * FROM brain_day_state").get();
    for (const key of ["last_hash", "last_commit", "last_path", "last_synced_at"]) assert.equal(row[key], null);
  }
});

function conversation(app, chatId = "dm:a") {
  app.configure({ brain: "brain--abcd", wiki: "home" });
  const { epoch } = share(app, { chatId, optedIn: true, sendToBrain: true });
  return { chatId, epoch, kind: "message", tsMs: 1700000000000, msgId: "1", body: "original" };
}

const created = items => ({ rejected: 0, commit: "abc", items: items.map(() => ({ status: "created" })) });

test("each Brain batch rechecks consent and destination after planning", async () => {
  for (const change of [
    app => share(app, { chatId: "dm:a", optedIn: false }),
    app => share(app, { chatId: "dm:a", optedIn: true, sendToBrain: false }),
    app => app.configure({ paused: true }),
    app => app.configure({ brain: "other--abcd" }),
    app => app.configure({ wiki: "work" }),
    app => app.disconnect_wipe(),
  ]) {
    const { app } = makeApp();
    const message = conversation(app);
    ingest(app, { events: [message] });
    const sent = [];
    const job = makeJob(app, async (_, op, { items }) => { sent.push(...items); return created(items); });
    const call = job.call;
    job.call = async (op, input) => {
      const result = await call(op, input);
      if (op === "brain_sync_plan") change(app);
      return result;
    };
    await app.sync_brain({}, job);
    assert.equal(sent.length, 0, String(change));
  }
});

test("a later Brain batch can lose consent or fail without losing earlier receipts", async () => {
  for (const withdraw of [false, true]) {
    const { app } = makeApp();
    const message = conversation(app);
    ingest(app, { events: [0, 1].map(i => ({ ...message, msgId: String(i), tsMs: message.tsMs + i * 86400000, body: "a".repeat(110000) })) });
    let calls = 0;
    const job = makeJob(app, async (_, op, { items }) => {
      if (++calls === 2) throw Error("offline");
      if (withdraw) app.configure({ paused: true });
      return created(items);
    });
    if (withdraw) {
      assert.equal((await app.sync_brain({}, job)).sent, 1);
      assert.equal(calls, 1);
    } else {
      await assert.rejects(app.sync_brain({}, job), /offline/);
      assert.equal(app.brain_sync_plan().snapshots.length, 1);
      assert.match(app.owner_state().config.lastBrainError, /offline/);
    }
  }
});

test("120 messages hydrate with reactions and attachments inside SQLite's bind limit", () => {
  const { app } = makeApp();
  const message = conversation(app);
  ingest(app, { events: Array.from({ length: 120 }, (_, i) => [
    { ...message, msgId: String(i), tsMs: message.tsMs + i, attachments: [{ id: "a" + i }] },
    { ...message, kind: "reaction", targetMsgId: String(i), reactorId: "me", emoji: "👍" },
  ]).flat() });
  const { messages } = app.read_chat({ chatId: message.chatId, limit: 120 });
  assert.equal(messages.length, 120);
  assert.ok(messages.every(m => m.attachments[0].id === "a" + m.msgId && m.reactions[0].emoji === "👍"));
  assert.match(app.brain_sync_plan().snapshots[0].item.markdown, /Attachments:\*\* 120 .*Reactions:\*\* 120/);
});

for (const kind of ["attachment_chunk", "edit", "delete"]) {
  test(kind + " reconciles when the inbox schedules it before the original", () => {
    const { app, db } = makeApp();
    const message = { ...conversation(app), attachments: [{ id: "file", totalChunks: 1 }] };
    const send = ev => ingest(app, { events: [{ ...message, ...ev }] });
    const chunk = { kind: "attachment_chunk", attachmentId: "file", chunkIndex: 0, totalChunks: 1, dataB64: "YWJj" };
    if (kind !== "edit") send(chunk);
    if (kind !== "attachment_chunk") send({ kind, targetMsgId: "1", tsMs: message.tsMs + 2, body: "latest" });
    if (kind === "edit") send({ kind, targetMsgId: "1", tsMs: message.tsMs + 1, body: "older" });
    send(message);
    send(message);
    const [m] = app.read_chat({ chatId: message.chatId }).messages;
    if (kind === "attachment_chunk") {
      assert.equal(m.attachments[0].ready, true);
      assert.equal(app.read_attachment({ attachmentId: "file" }).dataB64, "YWJj");
    } else if (kind === "edit") {
      assert.equal(m.body, "latest");
      assert.equal(m.editedAt, message.tsMs + 2);
    } else {
      assert.ok(m.deleted);
      assert.equal(m.body, "");
      assert.deepEqual(m.attachments, []);
      assert.equal(db.prepare("SELECT COUNT(*) n FROM attachment_chunks").get().n, 0);
      // Late chunks for a deleted attachment must not survive as orphans.
      send(chunk);
      assert.equal(db.prepare("SELECT COUNT(*) n FROM attachment_chunks").get().n, 0);
    }
    const pending = () => db.prepare("SELECT COUNT(*) n FROM pending_mutations").get().n;
    assert.equal(pending(), kind === "delete" ? 1 : 0);
    send({ kind: "edit", targetMsgId: "missing" });
    assert.equal(pending(), kind === "delete" ? 2 : 1);
    share(app, { chatId: message.chatId, optedIn: false });
    assert.equal(pending(), 0);
  });
}

test("the inline budget evicts oldest bytes, leaving metadata, messages and newest data", async () => {
  const { app, db } = makeApp();
  const message = conversation(app);
  for (const id of ["first", "second", "third"]) {
    const bytes = Buffer.alloc(3 * 1024 * 1024, id.charCodeAt(0));
    const chunks = chunkBufferB64(bytes, 33000);
    ingest(app, { events: [
      { ...message, msgId: id, attachments: [{ id, sizeBytes: bytes.length, totalChunks: chunks.length }] },
      ...chunks.map((dataB64, chunkIndex) => ({ ...message, kind: "attachment_chunk", attachmentId: id, chunkIndex, totalChunks: chunks.length, dataB64 })),
    ] });
  }
  const used = db.prepare("SELECT SUM(LENGTH(data_b64)) n FROM attachment_chunks").get().n;
  assert.equal(used, 8 * 1024 * 1024);
  assert.equal(used, (await import(archive)).ATTACHMENT_STORAGE_BUDGET_B64);
  const messages = app.read_chat({ chatId: message.chatId }).messages;
  assert.equal(messages.length, 3);
  assert.ok(messages.every(m => m.attachments.length === 1));
  const first = app.read_attachment({ attachmentId: "first" });
  assert.equal(first.ready, false);
  assert.equal(first.dataB64, "");
  for (const attachmentId of ["second", "third"]) {
    const page = app.read_attachment({ attachmentId });
    assert.ok(page.ready && page.nextChunk > 0);
    assert.equal(Buffer.from(page.dataB64, "base64")[0], attachmentId.charCodeAt(0));
  }
});

for (const chatId of ["dm:alice", "group:team"]) {
  test("outgoing phone edit targets the original in " + chatId, () => {
    const dataMessage = { message: "corrected", ...(chatId.startsWith("group:") && { groupInfo: { groupId: "team" } }) };
    const sentMessage = { destinationUuid: "alice", timestamp: 4321, editMessage: { targetSentTimestamp: 1234, dataMessage } };
    const { events } = normalizeEnvelope({ syncMessage: { sentMessage } }, {
      selfIds: new Set(["me"]), allowlist: new Map([[chatId, { epoch: 7 }]]), nameMap: new Map(),
    });
    assert.deepEqual(events, [{ chatId, epoch: 7, kind: "edit", targetMsgId: "me:1234", body: "corrected", tsMs: 4321 }]);
  });
}

test("signal-cli isVoiceNote is preserved", () => {
  const { events } = normalizeEnvelope({ sourceUuid: "alice", dataMessage: { attachments: [{ id: "note", isVoiceNote: true }] } },
    { selfIds: new Set(), allowlist: new Map([["dm:alice", { epoch: 1 }]]), nameMap: new Map() });
  assert.equal(events[0].attachments[0].voiceNote, true);
});

test("sync_brain disables workflow retry on invoke and clips long error messages to schema limit", async () => {
  const { app } = makeApp();
  const message = conversation(app);
  ingest(app, { events: [message] });
  let seenOpts = null;
  const longReason = "x".repeat(600);
  const job = makeJob(app, async (_brain, _op, _input, opts) => {
    seenOpts = opts;
    throw new Error(longReason);
  });
  await assert.rejects(app.sync_brain({}, job));
  assert.equal(seenOpts?.wait, true);
  assert.equal(seenOpts?.noRetry, true);
  const err = app.owner_state().config.lastBrainError;
  assert.ok(err && err.length <= 400);
});
