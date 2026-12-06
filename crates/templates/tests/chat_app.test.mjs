// The chat template's live-chat hybrid search indexing (templates/chat/app.mjs)
// against an in-memory SQLite (as a Durable Object's) and a fake Search capability:
// Q+A exchange grouping, filler filtering, 64-turn bucketing, speaker caching,
// 429 rate-limit backoff, embedding space-change rebuild (`cleared`), storage_full,
// and idempotent replay.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";

const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
  get searchIndex() {
    const cap = this.env.SEARCH;
    const answered = async (pending) => { const { answer, error } = await pending; if (error) throw Object.assign(new Error(error.message), error); return answer; };
    return { upsert: (s) => answered(cap.upsert(s)), delete: (d) => answered(cap.delete(d)), query: (q) => answered(cap.query(q)), status: () => answered(cap.status()) };
  }
}`;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));

const { App, TURNS_PER_BUCKET, extractMessage, groupTurns, isFiller } = await import(new URL("../../../templates/chat/app.mjs", import.meta.url).href);

const it = (name, fn) => test(name, { timeout: 10_000 }, fn);

function storage() {
  const db = new DatabaseSync(":memory:");
  const sql = {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
  const transactionSync = (fn) => {
    db.exec("BEGIN");
    try {
      const out = fn();
      db.exec("COMMIT");
      return out;
    } catch (e) {
      db.exec("ROLLBACK");
      throw e;
    }
  };
  return { sql, transactionSync };
}

function fakeSearch() {
  const sources = new Map();
  const fences = new Map();
  const calls = [];
  let rateLimitOnce = 0;
  let clearNext = false;
  let storageFull = false;
  return {
    sources,
    calls,
    rateLimit(ms) { rateLimitOnce = ms; },
    clearNextWrite() { clearNext = true; },
    fillStorage() { storageFull = true; },
    async upsert(src) {
      calls.push({ source: src.source, revision: src.revision, sections: src.sections.length, fence: src.fence });
      if (rateLimitOnce > 0) {
        const ms = rateLimitOnce;
        rateLimitOnce = 0;
        return { error: { code: "rate_limited", status: 429, message: "rate limited", retry_after_ms: ms } };
      }
      if (storageFull) {
        return { error: { code: "storage_full", status: 507, message: "storage full" } };
      }
      const prevFence = fences.get(src.source) ?? 0;
      if (src.fence != null && src.fence < prevFence) {
        return { error: { code: "conflict", status: 409, message: "stale fence", fence: prevFence } };
      }
      let cleared = false;
      if (clearNext) {
        clearNext = false;
        cleared = true;
        sources.clear();
      }
      if (src.fence != null) fences.set(src.source, src.fence);
      const prev = sources.get(src.source);
      if (prev && prev.revision === src.revision) {
        return { answer: { written: false, cleared } };
      }
      sources.set(src.source, src);
      return { answer: { written: true, cleared } };
    },
    async delete() { return { answer: { deleted: true } }; },
    async query() { return { answer: { results: [] } }; },
    async status() { return { answer: { chunks: 0 } }; },
  };
}

function makeHarness(search, { members = [], profiles = {} } = {}) {
  const app = new App({ storage: storage() }, { SEARCH: search });
  const sleeps = [];
  let peopleCalls = 0;
  const job = {
    via: "channel",
    fragment: "launch--a1b2",
    async members() { return members; },
    async people(ids) {
      peopleCalls++;
      const out = {};
      for (const id of ids) if (profiles[id]) out[id] = profiles[id];
      return out;
    },
    async sleep(ms) { sleeps.push(ms); },
    async call(op, input) { return app[op](input); },
  };
  return { app, job, sleeps, getPeopleCalls: () => peopleCalls };
}

it("extractMessage skips interim replies, control kinds, and empty bodies, and keeps attachments", () => {
  assert.equal(extractMessage({ seq: 1, at: 1000, principal: "a", body: { text: "checking...", turn: "t1", interim: true } }), null);
  assert.equal(extractMessage({ seq: 2, at: 1000, principal: "p", body: { kind: "stop", turn: "t1" } }), null);
  assert.equal(extractMessage({ seq: 3, at: 1000, principal: "p", body: { text: "   " } }), null);
  assert.deepEqual(extractMessage({ seq: 4, at: 2000, principal: "p", body: "plain string" }), {
    seq: 4, at: 2000, principal: "p", author: null, text: "plain string", turn: null,
  });
  const withFile = extractMessage({
    seq: 5, at: 3000, principal: "p",
    body: { text: "See attached", attachments: [{ name: "launch-plan.pdf" }] },
  });
  assert.equal(withFile.text, "See attached [launch-plan.pdf]");
});

it("groupTurns pairs person + agent into one exchange and drops standalone filler", () => {
  assert.equal(isFiller("ok"), true);
  assert.equal(isFiller("Thanks!"), true);
  assert.equal(isFiller("👍"), true);
  assert.equal(isFiller("Can we ship Thursday?"), false);

  const turns = groupTurns([
    { seq: 1, at: 1000, principal: "maya", role: "person", speaker: "Maya", text: "Can we ship Thursday?" },
    { seq: 2, at: 2000, principal: "juniper", role: "agent", speaker: "Juniper", text: "Friday — translation arrives Thursday night." },
    { seq: 3, at: 3000, principal: "maya", role: "person", speaker: "Maya", text: "ok" },
    { seq: 4, at: 4000, principal: "maya", role: "person", speaker: "Maya", text: "Thanks!" },
    { seq: 5, at: 5000, principal: "maya", role: "person", speaker: "Maya", text: "What about iOS?" },
    { seq: 6, at: 6000, principal: "maya", role: "person", speaker: "Maya", text: "Did TestFlight pass?" },
    { seq: 7, at: 7000, principal: "juniper", role: "agent", speaker: "Juniper", text: "Yes, build 42 is live." },
  ]);
  assert.equal(turns.length, 2);
  assert.deepEqual(turns[0].messages.map((m) => m.seq), [1, 2]);
  assert.deepEqual(turns[1].messages.map((m) => m.seq), [5, 6, 7]);
});

it("index_chat groups Q+A exchanges, caches speakers, skips filler, and stays idempotent on replay", async () => {
  const search = fakeSearch();
  const { app, job, getPeopleCalls } = makeHarness(search, {
    members: [
      { principal: "npub1maya", kind: "person" },
      { principal: "npub1juniper", kind: "agent" },
    ],
    profiles: {
      npub1maya: { name: "Maya" },
      npub1juniper: { title: "Juniper" },
    },
  });

  await app.index_chat({ record: { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", body: { text: "Can we ship Thursday?" } } }, job);
  assert.equal(search.sources.get("chat/0000").sections.length, 1);
  assert.equal(search.sources.get("chat/0000").sections[0].text, "Maya: Can we ship Thursday?");

  // Interim chatter is ignored without touching SearchIndex.
  const callsBeforeInterim = search.calls.length;
  await app.index_chat({ record: { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper", body: { text: "Let me check...", turn: "t1", interim: true } } }, job);
  assert.equal(search.calls.length, callsBeforeInterim);

  // Final reply attaches to turn t0 so question + answer are indexed together.
  await app.index_chat({ record: { seq: 3, at: 1_700_000_002_000, principal: "npub1juniper", body: { text: "Friday — translation arrives Thursday night.", turn: "t1" } } }, job);
  const bucket = search.sources.get("chat/0000");
  assert.equal(bucket.sections.length, 1);
  assert.equal(bucket.sections[0].id, "t0");
  assert.equal(bucket.sections[0].text, "Maya: Can we ship Thursday?\nJuniper: Friday — translation arrives Thursday night.");
  assert.deepEqual(bucket.sections[0].location, { from: 1, to: 3 });

  // Standalone filler ("ok") does not write to SearchIndex.
  const callsBeforeFiller = search.calls.length;
  await app.index_chat({ record: { seq: 4, at: 1_700_000_003_000, principal: "npub1maya", body: { text: "ok" } } }, job);
  assert.equal(search.calls.length, callsBeforeFiller);

  // Replay of seq 3 is idempotent and does not call job.people again (cached).
  await app.index_chat({ record: { seq: 3, at: 1_700_000_002_000, principal: "npub1juniper", body: { text: "Friday — translation arrives Thursday night.", turn: "t1" } } }, job);
  assert.equal(getPeopleCalls(), 2); // once for Maya, once for Juniper
});

it("rolls over cleanly to chat/0001 past TURNS_PER_BUCKET without rewriting chat/0000", async () => {
  const search = fakeSearch();
  const { app, job } = makeHarness(search, {
    members: [{ principal: "npub1maya", kind: "person" }, { principal: "npub1juniper", kind: "agent" }],
    profiles: { npub1maya: { name: "Maya" }, npub1juniper: { title: "Juniper" } },
  });

  let seq = 1;
  for (let i = 0; i < TURNS_PER_BUCKET + 2; i++) {
    await app.index_chat({ record: { seq: seq++, at: 1_700_000_000_000 + i * 1000, principal: "npub1maya", body: { text: `Question number ${i}` } } }, job);
    await app.index_chat({ record: { seq: seq++, at: 1_700_000_000_500 + i * 1000, principal: "npub1juniper", body: { text: `Answer number ${i}`, turn: `t${i}` } } }, job);
  }
  assert.equal(search.sources.get("chat/0000").sections.length, TURNS_PER_BUCKET);
  assert.equal(search.sources.get("chat/0001").sections.length, 2);
  assert.equal(search.sources.get("chat/0001").sections[0].id, `t${TURNS_PER_BUCKET}`);
});

it("handles 429 backoff, embedding space-change rebuild (`cleared`), and storage_full", async () => {
  const search = fakeSearch();
  const realNow = Date.now;
  let clockOffset = 0;
  Date.now = () => realNow() + clockOffset;
  try {
    const { app, job, sleeps } = makeHarness(search, {
      members: [{ principal: "npub1maya", kind: "person" }, { principal: "npub1juniper", kind: "agent" }],
      profiles: { npub1maya: { name: "Maya" }, npub1juniper: { title: "Juniper" } },
    });
    const origSleep = job.sleep;
    job.sleep = async (ms) => {
      await origSleep(ms);
      clockOffset += ms + 1;
    };

    // 1. 429 backoff -> sleeps and retries cleanly.
    search.rateLimit(2500);
    const res = await app.index_chat({ record: { seq: 1, at: 1_700_000_000_000, principal: "npub1maya", body: { text: "First real question" } } }, job);
    assert.equal(res.rated, 1);
    assert.deepEqual(sleeps, [2500]);
    assert.equal(search.sources.get("chat/0000").sections.length, 1);

    // 2. Space-change clear -> rebuilds every bucket.
    search.clearNextWrite();
    await app.index_chat({ record: { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper", body: { text: "First real answer", turn: "t1" } } }, job);
    assert.equal(search.sources.get("chat/0000").sections.length, 1);
    assert.match(search.sources.get("chat/0000").sections[0].text, /First real question\nJuniper: First real answer/);

    // 3. Storage full -> stops cleanly without throwing.
    search.fillStorage();
    const fullRes = await app.index_chat({ record: { seq: 3, at: 1_700_000_002_000, principal: "npub1maya", body: { text: "Second real question" } } }, job);
    assert.equal(fullRes.indexed, 0);
  } finally {
    Date.now = realNow;
  }
});
