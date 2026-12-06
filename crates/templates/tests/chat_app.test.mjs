// templates/chat/app.mjs unit tests: message extraction, Q+A turn grouping,
// cursor-driven backfill from `this.channels.read("chat")`, bucket splitting
// (by turn count and record span), concurrent cursor CAS, long-message splitting,
// non-ASCII preservation, push notification parity, and error resilience.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const appSource = readFileSync(join(here, "../../../templates/chat/app.mjs"), "utf8");
const shimmed = appSource.replace(
  'import { DurableObject } from "cloudflare:workers";',
  "class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }",
);
const mod = await import(`data:text/javascript;base64,${Buffer.from(shimmed).toString("base64")}`);
const { App, TURNS_PER_BUCKET, extractMessage, roleOfRecord, groupTurns, buildBucketUpsert } = mod;

function makeSqlStorage() {
  const db = new DatabaseSync(":memory:");
  return {
    db,
    sql: {
      exec(query, ...params) {
        const stmt = db.prepare(query);
        const rows = /^\s*(SELECT|WITH)\b|\bRETURNING\b/i.test(query) ? stmt.all(...params) : (stmt.run(...params), []);
        return {
          toArray: () => rows,
          one: () => rows[0],
        };
      },
    },
    transactionSync(fn) {
      db.exec("BEGIN");
      try {
        const r = fn();
        db.exec("COMMIT");
        return r;
      } catch (e) {
        db.exec("ROLLBACK");
        throw e;
      }
    },
  };
}

function makeHarness({ channelRecords = [], upsertImpl } = {}) {
  const storage = makeSqlStorage();
  const upserts = [];
  const app = new App({ storage }, {});
  app.channels = {
    async read(name, { after = 0, limit = 200 } = {}) {
      assert.equal(name, "chat");
      const matching = channelRecords.filter((r) => r.seq > after).sort((a, b) => a.seq - b.seq);
      const slice = matching.slice(0, limit);
      return {
        channel: "chat",
        records: slice,
        next: slice.length ? slice[slice.length - 1].seq : after,
        more: matching.length > slice.length,
      };
    },
  };
  const deleted = [];
  app.searchIndex = {
    async upsert(payload) {
      upserts.push(payload);
      if (upsertImpl) return upsertImpl(payload, upserts.length);
      return { written: true, cleared: false };
    },
    async delete(payload) {
      deleted.push(payload);
      return { deleted: true };
    },
  };
  const makeJob = (via = "channel") => ({
    via,
    fragment: "launch--a1b2",
    sleeps: [],
    pushes: [],
    async call(op, input) {
      return app[op](input, { via: "job", role: "editor", principal: "npub1chat" });
    },
    async members() {
      return [
        { principal: "npub1maya", kind: "person" },
        { principal: "npub1bob", kind: "person" },
        { principal: "npub1juniper", kind: "agent" },
      ];
    },
    async presence() {
      return [];
    },
    async push(to, payload) {
      this.pushes.push({ to, payload });
      return { queued: 1 };
    },
    async people(ids) {
      const map = {
        npub1maya: { name: "Maya" },
        npub1bob: { name: "Bob" },
        npub1juniper: { title: "Juniper" },
      };
      const out = {};
      for (const id of ids) if (map[id]) out[id] = map[id];
      return out;
    },
    async sleep(ms) {
      this.sleeps.push(ms);
      storage.sql.exec("DELETE FROM chat_state WHERE k = 'waiting'");
    },
  });
  return { app, storage, upserts, deleted, channelRecords, makeJob };
}

test("extractMessage skips interim replies, control records, and empty bodies while keeping attachments", () => {
  assert.equal(extractMessage({ seq: 1, at: 100, principal: "npub1a", author: "agent", body: { text: "Checking...", interim: true } }), null);
  assert.equal(extractMessage({ seq: 2, at: 100, principal: "npub1a", author: "person", body: { kind: "stop", turn: "t1" } }), null);
  assert.equal(extractMessage({ seq: 3, at: 100, principal: "npub1a", author: "person", body: { kind: "steer", text: "wait" } }), null);
  assert.equal(extractMessage({ seq: 4, at: 100, principal: "npub1a", author: "person", body: { text: "   " } }), null);

  const m = extractMessage({
    seq: 5,
    at: 1_700_000_000_000,
    principal: "npub1maya",
    author: "person",
    body: { text: "Can we ship Thursday?", attachments: [{ name: "plan.pdf" }] },
  });
  assert.equal(m.seq, 5);
  assert.equal(m.author, "person");
  assert.equal(roleOfRecord(m), "person");
  // Platform-stamped person takes precedence over body.turn (A31).
  assert.equal(roleOfRecord({ author: "person", turn: "t1" }), "person");
  assert.equal(roleOfRecord({ author: "agent", turn: null }), "agent");
  assert.equal(roleOfRecord({ author: "code", turn: null }), "app");
  assert.equal(roleOfRecord({ author: null, turn: "t1" }), "agent");
});

test("groupTurns preserves filler turn boundaries and non-ASCII (CJK) questions", () => {
  const filler = [
    { seq: 1, at: 1000, principal: "npub1maya", role: "person", speaker: "Maya", text: "How is support doing?" },
    { seq: 2, at: 2000, principal: "npub1maya", role: "person", speaker: "Maya", text: "ok" },
    { seq: 3, at: 3000, principal: "npub1maya", role: "person", speaker: "Maya", text: "What is the ship date?" },
  ];
  assert.equal(groupTurns(filler).length, 2);

  const chinese = [
    { seq: 1, at: 1000, principal: "npub1maya", role: "person", speaker: "Maya", text: "When do we leave?" },
    { seq: 2, at: 2000, principal: "npub1juniper", role: "agent", speaker: "Juniper", text: "Soon" },
    { seq: 3, at: 3000, principal: "npub1maya", role: "person", speaker: "Maya", text: "几点出发？" },
  ];
  const turns = groupTurns(chinese);
  assert.equal(turns.length, 2);
  assert.match(turns[1].text, /几点出发/);
});

test("installed/woke backfills pre-existing channel history without storing message bodies in app SQLite", async () => {
  const channelRecords = [
    { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "Pre-existing question about ferry?" } },
    { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper", author: "agent", body: { text: "Checking...", turn: "t1", interim: true } },
    { seq: 3, at: 1_700_000_002_000, principal: "npub1juniper", author: "agent", body: { text: "Ferry leaves at 6pm Friday.", turn: "t1" } },
  ];
  const { app, storage, upserts, makeJob } = makeHarness({ channelRecords });
  const job = makeJob("installed");
  const res = await app.index_chat({}, job);
  assert.equal(res.indexed, 1);
  assert.equal(job.sleeps.length, 0);
  assert.equal(upserts.length, 1);
  assert.equal(upserts[0].source, "chat/0000");
  assert.match(upserts[0].sections[0].text, /Pre-existing question about ferry/);
  assert.match(upserts[0].sections[0].text, /Juniper: Ferry leaves at 6pm Friday/);

  const tables = storage.sql.exec("SELECT name FROM sqlite_master WHERE type = 'table'").toArray().map((r) => r.name);
  assert.ok(!tables.includes("chat_messages"));
});

test("long messages split strictly under 8,000 chars and interim-heavy spans close buckets cleanly", async () => {
  // Long message > 8,000 chars must not violate TEXT_MAX_CHARS = 8_000
  const longHarness = makeHarness({
    channelRecords: [
      { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "x".repeat(8100) } },
      { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper", author: "agent", body: { text: "A short reply", turn: "t1" } },
    ],
    upsertImpl(u) {
      for (const sec of u.sections) {
        assert.ok([...sec.text].length <= 8000, `section length ${[...sec.text].length} past 8000`);
      }
      return { written: true, cleared: false };
    },
  });
  const lr = await longHarness.app.index_chat({}, longHarness.makeJob("installed"));
  assert.equal(lr.indexed, 1);
  assert.ok(longHarness.upserts[0].sections.some((s) => s.text.includes("A short reply")));

  // 3,200 interim/control records between question and answer must still index the answer
  const wideRecords = [
    { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "First question" } },
    ...Array.from({ length: 3200 }, (_, i) => ({ seq: i + 2, at: 1_700_000_000_000 + i + 1, principal: "npub1juniper", author: "agent", body: { text: "working", interim: true } })),
    { seq: 3202, at: 1_700_000_010_000, principal: "npub1juniper", author: "agent", body: { text: "Ferry is at six", turn: "t1" } },
  ];
  const wideHarness = makeHarness({ channelRecords: wideRecords });
  await wideHarness.app.index_chat({}, wideHarness.makeJob("installed"));
  const allIndexedText = wideHarness.upserts.flatMap((u) => u.sections.map((s) => s.text)).join("\n");
  assert.match(allIndexedText, /First question/);
  assert.match(allIndexedText, /Ferry is at six/);
});

test("editor direct sync_index cannot spoof speaker cache, and stale cached speakers stay usable past TTL", async () => {
  const { app, storage } = makeHarness({
    channelRecords: [{ seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "Hello" } }],
  });
  await app.sync_index({ speakers: { npub1maya: "Spoofed" } }, { via: "call", role: "editor", principal: "npub1evil" });
  assert.equal(storage.sql.exec("SELECT COUNT(*) AS n FROM chat_speakers").one().n, 0);
  assert.equal(storage.sql.exec("SELECT v FROM chat_state WHERE k = 'cursor_seq'").toArray().length, 0);

  await app.sync_index({ speakers: { npub1juniper: "Juniper" } }, { via: "job", role: "editor", principal: "npub1chat" });
  // Age the cached row past 24h TTL: existing cached name must still be used (no flap to "Agent").
  storage.sql.exec("UPDATE chat_speakers SET at = 1 WHERE principal = 'npub1juniper'");
  const { app: app2, storage: s2, upserts, makeJob } = makeHarness({
    channelRecords: [
      { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "Q1" } },
      { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper", author: "agent", body: { text: "A1", turn: "t1" } },
    ],
  });
  await app2.index_chat({}, makeJob("installed"));
  s2.sql.exec("UPDATE chat_speakers SET at = 1 WHERE principal = 'npub1juniper'");
  app2.channels.read = async (_n, { after = 0 }) => {
    const all = [
      { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "Q1" } },
      { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper", author: "agent", body: { text: "A1", turn: "t1" } },
      { seq: 3, at: 1_700_000_090_000, principal: "npub1maya", author: "person", body: { text: "Q2" } },
    ].filter((r) => r.seq > after);
    return { channel: "chat", records: all, next: all.at(-1)?.seq ?? after, more: false };
  };
  await app2.index_chat({}, makeJob("installed"));
  assert.match(upserts.at(-1).sections[0].text, /Juniper: A1/);
});

test("notify_reply preserves voice memo formatting and skips non-turn agent posts", async () => {
  const { app, makeJob } = makeHarness();
  const job1 = makeJob("channel");
  await app.notify_reply({ record: { principal: "npub1juniper", body: { turn: "t1", attachments: [{ name: "note.webm", type: "audio/webm" }] } } }, job1);
  assert.equal(job1.pushes[0].payload.body, "Sent a voice memo");

  const job2 = makeJob("channel");
  const r2 = await app.notify_reply({ record: { principal: "npub1juniper", body: { text: "Dispatch note without turn" } } }, job2);
  assert.equal(r2.pushed, 0);
  assert.equal(job2.pushes.length, 0);
});

test("permanent 413 on bucket 0 skips it without head-of-line blocking bucket 1, and 5xx backs off without throwing", async () => {
  const channelRecords = [];
  let seq = 1;
  for (let i = 0; i < TURNS_PER_BUCKET + 1; i++) {
    channelRecords.push({ seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", author: "person", body: { text: `Question ${i}` } });
    channelRecords.push({ seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `Answer ${i}`, turn: `t${i}` } });
  }
  let failBucket1Once = true;
  const written = [];
  const { app, makeJob } = makeHarness({
    channelRecords,
    upsertImpl(payload) {
      if (payload.source === "chat/0000") {
        throw Object.assign(new Error("payload too large"), { status: 413, code: "too_large" });
      }
      if (payload.source === "chat/0001" && failBucket1Once) {
        failBucket1Once = false;
        throw Object.assign(new Error("embeddings upstream 503"), { status: 503, code: "upstream_failed" });
      }
      written.push(payload.source);
      return { written: true, cleared: false };
    },
  });
  const job = makeJob("woke");
  const res = await app.index_chat({}, job);
  assert.equal(res.indexed, 1);
  assert.deepEqual(written, ["chat/0001"]);
  assert.ok(job.sleeps.length >= 1);
});

test("buildBucketUpsert produces deterministic revisions", async () => {
  const turns = groupTurns([
    { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", role: "person", speaker: "Maya", text: "Hello world" },
  ]);
  const a = await buildBucketUpsert(0, turns, "Chat", 0);
  const b = await buildBucketUpsert(0, turns, "Chat", 0);
  assert.equal(a.source, "chat/0000");
  assert.equal(a.revision, b.revision);
});

test("multi-person rooms label each human speaker and 64+ turns split across buckets", async () => {
  const channelRecords = [];
  let seq = 1;
  for (let i = 0; i < TURNS_PER_BUCKET + 2; i++) {
    const speaker = i % 2 === 0 ? "npub1maya" : "npub1bob";
    channelRecords.push({ seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: speaker, author: "person", body: { text: `Question ${i}` } });
    channelRecords.push({ seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `Answer ${i}`, turn: `t${i}` } });
  }
  const { app, upserts, makeJob } = makeHarness({ channelRecords });
  const res = await app.index_chat({}, makeJob("installed"));
  assert.equal(res.indexed, 2);
  assert.deepEqual(upserts.map((u) => u.source), ["chat/0000", "chat/0001"]);
  assert.equal(upserts[0].sections.length, TURNS_PER_BUCKET);
  assert.equal(upserts[1].sections.length, 2);
  assert.match(upserts[0].sections[0].text, /^Maya: Question 0/);
  assert.match(upserts[0].sections[1].text, /^Bob: Question 1/);
});

test("long interim gap closes tail at last message without spinning, and 60x60 keeps Q+A intact", async () => {
  // 1 Q, 3,500 interim records, then 1 A: must close tail cleanly without spinning 180 steps.
  const gapRecords = [
    { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "First question" } },
    ...Array.from({ length: 3500 }, (_, i) => ({ seq: i + 2, at: 1_700_000_000_001 + i, principal: "npub1juniper", author: "agent", body: { text: "working", interim: true } })),
    { seq: 3502, at: 1_700_000_010_000, principal: "npub1juniper", author: "agent", body: { text: "Delayed answer", turn: "t1" } },
  ];
  const gapHarness = makeHarness({ channelRecords: gapRecords });
  const r1 = await gapHarness.app.index_chat({}, gapHarness.makeJob("installed"));
  assert.ok(r1.steps < 30, `expected bounded steps, got ${r1.steps}`);
  assert.equal(gapHarness.storage.sql.exec("SELECT COUNT(*) AS n FROM chat_buckets WHERE dirty_gen IS NOT NULL").one().n, 0);
  const gapText = gapHarness.upserts.flatMap((u) => u.sections.map((s) => s.text)).join("\n");
  assert.match(gapText, /First question/);
  assert.match(gapText, /Delayed answer/);

  // 60 turns with 60 interims each: every Q and its A must stay in the same section (0 split exchanges).
  const sixtyRecords = [];
  let s = 1;
  for (let i = 0; i < 60; i++) {
    sixtyRecords.push({ seq: s++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", author: "person", body: { text: `Q${i} unique` } });
    for (let j = 0; j < 60; j++) {
      sixtyRecords.push({ seq: s++, at: 1_700_000_000_100 + i * 1000 + j, principal: "npub1juniper", author: "agent", body: { text: "thinking", interim: true } });
    }
    sixtyRecords.push({ seq: s++, at: 1_700_000_000_900 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `A${i} unique`, turn: `t${i}` } });
  }
  const sixtyHarness = makeHarness({ channelRecords: sixtyRecords });
  await sixtyHarness.app.index_chat({}, sixtyHarness.makeJob("installed"));
  const latestBySource = new Map();
  for (const u of sixtyHarness.upserts) latestBySource.set(u.source, u);
  const allSections = [...latestBySource.values()].flatMap((u) => u.sections);
  for (let i = 0; i < 60; i++) {
    assert.ok(
      allSections.some((sec) => sec.text.includes(`Q${i} unique`) && sec.text.includes(`A${i} unique`)),
      `exchange ${i} was split across buckets`,
    );
  }
});

test("64 long turns (16k chars each) index every turn without silent 128-section truncation", async () => {
  const channelRecords = [];
  let seq = 1;
  for (let i = 0; i < TURNS_PER_BUCKET; i++) {
    channelRecords.push({ seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", author: "person", body: { text: `LongQ-${i}` } });
    channelRecords.push({ seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `${"a".repeat(16000)} LongA-${i}`, turn: `t${i}` } });
  }
  const { app, upserts, makeJob } = makeHarness({ channelRecords });
  await app.index_chat({}, makeJob("installed"));
  const text = upserts.flatMap((u) => u.sections.map((s) => s.text)).join("\n");
  for (let i = 0; i < TURNS_PER_BUCKET; i++) {
    assert.ok(text.includes(`LongQ-${i}`), `missing LongQ-${i}`);
    assert.ok(text.includes(`LongA-${i}`), `missing LongA-${i}`);
  }
});

test("overlapping concurrent index_chat runs serialize cleanly via cursor CAS", async () => {
  const channelRecords = [];
  let seq = 1;
  for (let i = 0; i < 150; i++) {
    channelRecords.push({ seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", author: "person", body: { text: `RaceQ-${i}` } });
    channelRecords.push({ seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `RaceA-${i}`, turn: `t${i}` } });
  }
  const { app, storage, upserts, makeJob } = makeHarness({ channelRecords });
  const origRead = app.channels.read;
  app.channels.read = async (...args) => {
    await Promise.resolve();
    return origRead(...args);
  };
  await Promise.all([
    app.index_chat({}, makeJob("installed")),
    app.index_chat({}, makeJob("woke")),
  ]);
  const buckets = storage.sql.exec("SELECT bucket, start_seq, last_seq, end_seq FROM chat_buckets ORDER BY bucket").toArray();
  assert.ok(buckets.length >= 2);
  for (let i = 0; i < buckets.length; i++) {
    assert.ok(buckets[i].start_seq <= buckets[i].last_seq, `inverted bucket ${i}`);
    if (buckets[i].end_seq !== null) assert.ok(buckets[i].start_seq <= buckets[i].end_seq);
    if (i > 0) assert.ok(buckets[i].start_seq > buckets[i - 1].end_seq, `overlapping bucket ${i}`);
  }
  const latestBySource = new Map();
  for (const u of upserts) latestBySource.set(u.source, u);
  const allText = [...latestBySource.values()].flatMap((u) => u.sections.map((s) => s.text)).join("\n");
  for (let i = 0; i < 150; i++) {
    assert.ok(allText.includes(`RaceQ-${i}`), `missing RaceQ-${i}`);
    assert.ok(allText.includes(`RaceA-${i}`), `missing RaceA-${i}`);
  }
});

test("an answered filler across a scan boundary keeps every exchange (bucket turn_count matches its flushed turns)", async () => {
  // 399 exchanges (798 records), then "continue" at seq 799, interim at 800 (the 4-page scan ends here), its answer at 801.
  const channelRecords = [];
  let seq = 1;
  const exchange = (i) => {
    channelRecords.push({ seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", author: "person", body: { text: `FillQ-${i}.` } });
    channelRecords.push({ seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `FillA-${i}.`, turn: `t${i}` } });
  };
  for (let i = 0; i < 399; i++) exchange(i);
  channelRecords.push({ seq: seq++, at: 1_700_000_399_000, principal: "npub1maya", author: "person", body: { text: "continue" } });
  channelRecords.push({ seq: seq++, at: 1_700_000_399_100, principal: "npub1juniper", author: "agent", body: { text: "working", interim: true, turn: "tf" } });
  channelRecords.push({ seq: seq++, at: 1_700_000_399_500, principal: "npub1juniper", author: "agent", body: { text: "Continued answer.", turn: "tf" } });
  for (let i = 399; i < 520; i++) exchange(i);
  const { app, storage, upserts, makeJob } = makeHarness({ channelRecords });
  await app.index_chat({}, makeJob("installed"));
  const latestBySource = new Map();
  for (const u of upserts) latestBySource.set(u.source, u);
  const text = [...latestBySource.values()].flatMap((u) => u.sections.map((s) => s.text)).join("\n");
  for (let i = 0; i < 520; i++) {
    assert.ok(text.includes(`FillQ-${i}.`) && text.includes(`FillA-${i}.`), `exchange ${i} missing from the index`);
  }
  for (const b of storage.sql.exec("SELECT bucket, turn_count FROM chat_buckets ORDER BY bucket").toArray()) {
    const turnsFlushed = latestBySource.get(`chat/${String(b.bucket).padStart(4, "0")}`).sections.filter((s) => /^t\d+$/.test(s.id)).length;
    assert.equal(b.turn_count, turnsFlushed, `bucket ${b.bucket} turn_count`);
  }
});

test("buildBucketUpsert caps single-turn payload bytes under 4 MiB and full rebuild prunes stale tail sources", async () => {
  const hugeTurn = [{ index: 0, from: 1, to: 201, at: 1_700_000_000_000, text: "a".repeat(12_000_000), heading: "Huge" }];
  const capped = await buildBucketUpsert(0, hugeTurn, "Chat", 0);
  assert.ok(Buffer.byteLength(JSON.stringify(capped)) < 4 * 1024 * 1024);

  // Full rebuild that repacks from 2 buckets into 1 must issue fenced delete for stale chat/0001.
  const channelRecords = [
    { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "Only one turn left" } },
  ];
  const { app, storage, deleted, makeJob } = makeHarness({ channelRecords });
  // Seed a prior 2-bucket state as if an older format/history had chat/0000 and chat/0001.
  storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (0, 1, 1, 1, 0, 1, NULL)");
  storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (1, 2, 2, 2, 1, 1, NULL)");
  await app.index_chat({ full: true }, makeJob("call"));
  assert.ok(deleted.some((d) => d.source === "chat/0001" && Number.isInteger(d.fence)));
  assert.equal(storage.sql.exec("SELECT v FROM chat_state WHERE k = 'stale_max'").toArray().length, 0);
});

test("JSON-escape-heavy exchanges stay under 4 MiB serialized JSON, and stale prune retries on 503 and never deletes concurrent live buckets", async () => {
  // 1. Escape-heavy exchanges (quotes/backslashes double in JSON): every upsert must stay < 4 MiB serialized.
  const escapeRecords = [];
  let seq = 1;
  for (let i = 0; i < 40; i++) {
    escapeRecords.push({ seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", author: "person", body: { text: `EscapeQ-${i} ` + '\\"'.repeat(15000) } });
    escapeRecords.push({ seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", author: "agent", body: { text: `EscapeA-${i} ` + '\\"'.repeat(15000), turn: `t${i}` } });
  }
  const escHarness = makeHarness({ channelRecords: escapeRecords });
  await escHarness.app.index_chat({}, escHarness.makeJob("installed"));
  assert.ok(escHarness.upserts.length >= 2);
  for (const u of escHarness.upserts) {
    assert.ok(Buffer.byteLength(JSON.stringify(u)) < 4 * 1024 * 1024, `${u.source} exceeded 4 MiB serialized`);
  }
  const escText = escHarness.upserts.flatMap((u) => u.sections.map((s) => s.text)).join("\n");
  for (let i = 0; i < 40; i++) {
    assert.ok(escText.includes(`EscapeQ-${i}`) && escText.includes(`EscapeA-${i}`), `missing escape exchange ${i}`);
  }

  // 2. Transient 503 during stale prune backs off and retries until stale_max clears.
  let failDeletes = 2;
  const retryHarness = makeHarness({
    channelRecords: [{ seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "Keep" } }],
  });
  retryHarness.storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (0, 1, 1, 1, 0, 1, NULL)");
  retryHarness.storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (1, 2, 2, 2, 1, 1, NULL)");
  retryHarness.app.searchIndex.delete = async (payload) => {
    if (failDeletes > 0) {
      failDeletes--;
      throw Object.assign(new Error("transient 503"), { status: 503 });
    }
    retryHarness.deleted.push(payload);
    return { deleted: true };
  };
  const retryJob = retryHarness.makeJob("call");
  await retryHarness.app.index_chat({ full: true }, retryJob);
  assert.ok(retryJob.sleeps.length >= 2);
  assert.ok(retryHarness.deleted.some((d) => d.source === "chat/0001"));
  assert.equal(retryHarness.storage.sql.exec("SELECT v FROM chat_state WHERE k = 'stale_max'").toArray().length, 0);

  // 3. Concurrent bucket creation during prune must never delete or outrank the newly created bucket.
  const raceHarness = makeHarness({
    channelRecords: [{ seq: 1, at: 1_700_000_000_000, principal: "npub1maya", author: "person", body: { text: "First" } }],
  });
  raceHarness.storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (0, 1, 1, 1, 0, 1, NULL)");
  raceHarness.storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (1, 2, 2, 2, 1, 1, NULL)");
  raceHarness.storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (2, 3, 3, 3, 2, 1, NULL)");
  let injectedLive = false;
  raceHarness.app.searchIndex.delete = async (payload) => {
    raceHarness.deleted.push(payload);
    if (!injectedLive && payload.source === "chat/0002") {
      injectedLive = true;
      // Simulate another overlapping run creating live bucket 1 while chat/0002 delete awaits.
      raceHarness.storage.sql.exec("INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen) VALUES (1, 2, 2, NULL, 1, 1, NULL)");
    }
    return { deleted: true };
  };
  await raceHarness.app.index_chat({ full: true }, raceHarness.makeJob("call"));
  assert.ok(raceHarness.deleted.some((d) => d.source === "chat/0002"));
  assert.ok(!raceHarness.deleted.some((d) => d.source === "chat/0001"), "prune deleted concurrently created live chat/0001");
});
