// Slack Channels Chute template (templates/slack-chute/app.mjs) unit & workflow tests.
// Covers message/thread normalization, batching, pagination/checkpointing across ticks,
// expired cursor recovery, strict cursor advancement gating, rate-limit backoff,
// revoked lend/grant error surfacing, and configuration/watch-list guards.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";

const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
}`;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));

const {
  App,
  AUTH_HEADER,
  CHANNELS_MAX,
  compareSlackTs,
  maxSlackTs,
  minSlackTs,
  slackTsToIso,
  makePermalink,
  makeExternalId,
  formatSlackText,
  normalizeThreadToItem,
  normalizeChannelMessagesToItems,
  batchIngestItems,
  verifyIngestBatch,
  parseRetryAfterMs,
  classifySlackError,
  classifyStepError,
} = await import(new URL("../../../templates/slack-chute/app.mjs", import.meta.url).href);

function makeHarness({ fetchHandler, invokeHandler, now = () => Date.UTC(2026, 11, 7, 15, 0, 0), via = "call", fragment = "slack-chute--a1b2" } = {}) {
  const db = new DatabaseSync(":memory:");
  const sql = {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
  const app = new App({ storage: { sql } }, {});
  const requests = [];
  const invokes = [];

  const origNow = Date.now;
  const runWithClock = async (fn) => {
    Date.now = now;
    try {
      return await fn();
    } finally {
      Date.now = origNow;
    }
  };

  const job = {
    fragment,
    via,
    role: "editor",
    async call(op, input = {}) {
      return runWithClock(() => app[op](input));
    },
    async fetch(url, init = {}) {
      requests.push({ url, init });
      assert.equal(init.headers?.authorization, AUTH_HEADER, "every Slack fetch uses Bearer {{SLACK_USER_TOKEN}}");
      const res = await fetchHandler(url, init);
      const status = res.status ?? 200;
      const headers = new Headers(res.headers || {});
      const bodyText = typeof res.body === "string" ? res.body : JSON.stringify(res.body ?? {});
      return {
        status,
        ok: status >= 200 && status < 300,
        headers,
        body: bodyText,
        text: () => bodyText,
        json: () => JSON.parse(bodyText),
      };
    },
    async invoke(target, op, input = {}, opts = {}) {
      invokes.push({ target, op, input, opts });
      assert.equal(op, "ingest");
      assert.equal(opts.wait, true);
      return await invokeHandler(target, op, input, opts);
    },
  };

  return { app, job, requests, invokes, runWithClock };
}

test("Slack timestamp ordering, ISO conversion, permalinks, and text formatting", () => {
  assert.equal(compareSlackTs("999999999.000100", "1000000000.000100"), -1);
  assert.equal(compareSlackTs("1733580000.1", "1733580000.09"), 1);
  assert.equal(compareSlackTs("1733580000.000100", "1733580000.000100"), 0);
  assert.equal(maxSlackTs("1733580000.000100", "1733580000.000200"), "1733580000.000200");
  assert.equal(minSlackTs("1733580000.000100", "1733580000.000200"), "1733580000.000100");
  assert.equal(slackTsToIso("1796655600.123456"), "2026-12-07T15:00:00.123Z");
  assert.equal(
    makePermalink("https://finite.slack.com/", "C0123ABCD", "1796655600.000100"),
    "https://finite.slack.com/archives/C0123ABCD/p1796655600000100",
  );
  assert.equal(
    makeExternalId("thread", "C0123ABCD", "1796655600.000100"),
    "thread:C0123ABCD:1796655600.000100",
  );
  assert.equal(
    formatSlackText("Hi <@U01ALICE>, see <#C01ENG|eng>, <https://example.com|docs>, <!here> &amp; &lt;ok&gt;", { U01ALICE: "Alice" }),
    "Hi @Alice, see #eng, [docs](https://example.com), @here & <ok>",
  );
});

test("normalizes threads and daily channel slices with clean metadata, attachments, and files", () => {
  const userMap = { U01ALICE: "Alice", U02BOB: "Bob" };
  const channel = { channelId: "C01ACME01", name: "acme-finite" };

  const threadItem = normalizeThreadToItem({
    channel,
    workspaceUrl: "https://finite.slack.com/",
    wiki: "customers",
    origin: "slack-chute--a1b2",
    userMap,
    threadMessages: [
      { ts: "1796655900.000200", thread_ts: "1796655600.000100", user: "U02BOB", text: "Fixed in PR #42 <@U01ALICE>." },
      {
        ts: "1796655600.000100",
        thread_ts: "1796655600.000100",
        user: "U01ALICE",
        text: "SSO callback returned 500 on login.",
        files: [{ name: "trace.har", mimetype: "application/json", size: 4096 }],
        reactions: [{ name: "eyes", count: 2 }],
      },
    ],
  });

  assert.equal(threadItem.wiki, "customers");
  assert.equal(threadItem.source, "slack");
  assert.equal(threadItem.externalId, "thread:C01ACME01:1796655600.000100");
  assert.equal(threadItem.url, "https://finite.slack.com/archives/C01ACME01/p1796655600000100");
  assert.match(threadItem.title, /#acme-finite thread: SSO callback returned 500/);
  assert.match(threadItem.markdown, /Participants:\*\* Alice, Bob/);
  assert.match(threadItem.markdown, /\[File: trace\.har \(application\/json, 4096 bytes\)\]/);
  assert.match(threadItem.markdown, /:eyes: \(2\)/);
  assert.match(threadItem.markdown, /Fixed in PR #42 @Alice\./);

  const slices = normalizeChannelMessagesToItems({
    channel,
    workspaceUrl: "https://finite.slack.com/",
    wiki: "customers",
    origin: "slack-chute--a1b2",
    userMap,
    messages: [
      { ts: "1796655600.000100", subtype: "channel_join", user: "U01ALICE", text: "joined" },
      { ts: "1796655700.000100", user: "U01ALICE", text: "Morning check-in", attachments: [{ title: "Status", text: "All green" }] },
      { ts: "1796742100.000100", user: "U02BOB", text: "Next day update" },
    ],
  });

  assert.equal(slices.length, 2, "messages grouped by UTC day, join event skipped");
  assert.equal(slices[0].externalId, "msgs:C01ACME01:2026-12-07:1796655700.000100");
  assert.equal(slices[1].externalId, "msgs:C01ACME01:2026-12-08:1796742100.000100");
  assert.match(slices[0].markdown, /\*\*Status\*\*/);
});

test("batchIngestItems and verifyIngestBatch enforce size bounds and strict commit discipline", () => {
  const items = Array.from({ length: 20 }, (_, i) => ({
    wiki: "eng",
    source: "slack",
    externalId: `msgs:C1:2026-12-07:1796655${String(i).padStart(3, "0")}.000100`,
    title: `Item ${i}`,
    markdown: `Body ${i}`,
  }));
  const batches = batchIngestItems(items);
  assert.equal(batches.length, 2);
  assert.equal(batches[0].length, 16);
  assert.equal(batches[1].length, 4);

  // Valid created batch
  assert.deepEqual(
    verifyIngestBatch({
      commit: "abc12345",
      created: 1,
      skipped_duplicate: 0,
      rejected: 0,
      items: [{ index: 0, status: "created", commit: "abc12345" }],
    }, 1),
    { ok: true, commit: "abc12345", created: 1, skippedDuplicate: 0 },
  );

  // Valid all-duplicate replay (top-level commit is null, per-item commits confirmed)
  assert.deepEqual(
    verifyIngestBatch({
      commit: null,
      created: 0,
      skipped_duplicate: 1,
      rejected: 0,
      items: [{ index: 0, status: "skipped_duplicate", commit: "prev9999" }],
    }, 1),
    { ok: true, commit: "prev9999", created: 0, skippedDuplicate: 1 },
  );

  // Refusals: rejected > 0, missing commit on created item, count mismatch
  assert.equal(verifyIngestBatch({ commit: "abc", created: 0, skipped_duplicate: 0, rejected: 1, items: [{ status: "rejected", reason: "bad wiki" }] }, 1).ok, false);
  assert.equal(verifyIngestBatch({ commit: null, created: 1, skipped_duplicate: 0, rejected: 0, items: [{ status: "created", commit: null }] }, 1).ok, false);
  assert.equal(verifyIngestBatch({ commit: "abc", created: 1, skipped_duplicate: 0, rejected: 0, items: [{ status: "created", commit: "abc" }] }, 2).ok, false);
});

test("Slack error classification and Retry-After parsing", () => {
  assert.equal(parseRetryAfterMs(new Headers({ "Retry-After": "45" })), 45_000);
  const rl = classifySlackError(429, { ok: false, error: "ratelimited" }, new Headers({ "Retry-After": "30" }));
  assert.equal(rl.kind, "rate_limited");
  assert.equal(rl.retryAfterMs, 30_000);

  const auth = classifySlackError(200, { ok: false, error: "token_revoked" }, new Headers());
  assert.equal(auth.kind, "auth");

  const cur = classifySlackError(200, { ok: false, error: "invalid_cursor" }, new Headers());
  assert.equal(cur.kind, "cursor");

  const ch = classifySlackError(200, { ok: false, error: "not_in_channel" }, new Headers());
  assert.equal(ch.kind, "channel");

  for (const raw of [
    "This app needs SLACK_USER_TOKEN",
    "Slack access for SLACK_USER_TOKEN was revoked or changed. Open Settings → Secrets to grant access again.",
    "Slack needs reconnecting before SLACK_USER_TOKEN can be used. Open Settings → Connections to reconnect.",
    "Slack permissions for SLACK_USER_TOKEN changed. Open Settings → Secrets to review and approve access.",
    "a lent secret is used only on a members only app",
  ]) {
    const stepErr = classifyStepError(new Error(raw), "slack_fetch");
    assert.equal(stepErr.kind, "lend_revoked", raw);
    assert.match(stepErr.message, /Settings -> Secrets -> Lend connected account/);
  }
});

test("configuration validation, default 30-day lookback, and watch-list bounds/reverse states", () => {
  const { app } = makeHarness();
  assert.equal(app.status().config.lookbackDays, 30, "fresh chute defaults to 30-day lookback, not 0");
  assert.throws(() => app.configure({ brain: "not-a-fragment" }), /fragment name/);
  assert.throws(() => app.configure({ wiki: "site" }), /safe lowercase/);
  assert.throws(() => app.configure({ apiBase: "http://slack.com" }), /https/);
  assert.throws(() => app.watch_channel({ channelId: "bad" }), /Slack channel ID/);

  app.configure({ brain: "support-brain--k3x9", wiki: "customers", lookbackDays: 14 });
  app.watch_channel({ channelId: "C01ACME01", name: "#acme-finite", isPrivate: true });
  assert.equal(app.status().channels.length, 1);
  assert.equal(app.status().channels[0].name, "acme-finite");

  app.set_channel_enabled({ channelId: "C01ACME01", enabled: false });
  assert.equal(app.status().channels[0].enabled, false);
  app.set_channel_enabled({ channelId: "C01ACME01", enabled: true });
  assert.equal(app.status().channels[0].enabled, true);

  app.reset_cursor({ channelId: "C01ACME01", cursorTs: "1796655600.000100" });
  assert.equal(app.status().channels[0].cursorTs, "1796655600.000100");
  app.reset_cursor({ channelId: "C01ACME01" });
  assert.equal(app.status().channels[0].cursorTs, null);

  assert.equal(app.unwatch_channel({ channelId: "C01ACME01" }).removed, 1);
  assert.equal(app.unwatch_channel({ channelId: "C01ACME01" }).removed, 0);

  for (let i = 0; i < CHANNELS_MAX; i++) {
    app.watch_channel({ channelId: `C01TEST${String(i).padStart(4, "0")}`, name: `ch-${i}` });
  }
  assert.throws(() => app.watch_channel({ channelId: "C01OVER9999", name: "over" }), /at most/);
});

test("end-to-end sync: multi-page backfill checkpointing, user cache, and cursor advancement only after sweep completes", async () => {
  let clock = Date.UTC(2026, 11, 7, 15, 0, 0);
  let userInfoCalls = 0;
  let commitNum = 0;

  const { app, job, invokes } = makeHarness({
    now: () => clock,
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/", user_id: "U01OWNER", user: "paul" } };
      }
      if (method === "users.info") {
        userInfoCalls++;
        const uid = u.searchParams.get("user");
        return { body: { ok: true, user: { id: uid, profile: { real_name: uid === "U01ALICE" ? "Alice" : "Bob" } } } };
      }
      if (method === "conversations.history") {
        const cursor = u.searchParams.get("cursor");
        if (!cursor) {
          // Page 1 (newest messages), has_more = true
          return {
            body: {
              ok: true,
              has_more: true,
              response_metadata: { next_cursor: "page2_tok" },
              messages: [
                { ts: "1796655000.000100", thread_ts: "1796655000.000100", reply_count: 1, user: "U01ALICE", text: "Page 1 thread root" },
                { ts: "1796654000.000100", user: "U02BOB", text: "Page 1 standalone" },
              ],
            },
          };
        }
        assert.equal(cursor, "page2_tok");
        // Page 2 (older messages), final page
        return {
          body: {
            ok: true,
            has_more: false,
            messages: [
              { ts: "1796560000.000100", user: "U01ALICE", text: "Page 2 older note" },
            ],
          },
        };
      }
      if (method === "conversations.replies") {
        return {
          body: {
            ok: true,
            has_more: false,
            messages: [
              { ts: "1796655000.000100", thread_ts: "1796655000.000100", user: "U01ALICE", text: "Page 1 thread root" },
              { ts: "1796655100.000100", thread_ts: "1796655000.000100", user: "U02BOB", text: "Page 1 reply" },
            ],
          },
        };
      }
      throw new Error(`unexpected method ${method}`);
    },
    invokeHandler(_target, _op, { items }) {
      commitNum++;
      const sha = `deadbeef${String(commitNum).padStart(4, "0")}`;
      return {
        commit: sha,
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: sha })),
      };
    },
  });

  app.configure({ brain: "support-brain--k3x9", wiki: "customers" });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  // Tick 1: maxPagesPerChannel = 1 -> delivers Page 1, checkpoints sweep_cursor WITHOUT advancing cursor_ts!
  const tick1 = await app.sync({ maxPagesPerChannel: 1 }, job);
  assert.equal(tick1.ok, true);
  assert.equal(tick1.created, 2);
  assert.equal(tick1.backfilling, true);
  assert.equal(userInfoCalls, 2);

  const midState = app.status().channels[0];
  assert.equal(midState.cursorTs, null, "cursor_ts MUST NOT advance before paginated sweep finishes");
  assert.equal(midState.backfilling, true);
  assert.equal(midState.sweepCursorPresent, true);
  assert.equal(midState.capturedCount, 2);

  // Tick 2: resumes from page2_tok, reuses cached user display names (0 extra users.info!), completes sweep & advances cursor_ts!
  clock += 15 * 60 * 1000;
  const tick2 = await app.sync({ maxPagesPerChannel: 1 }, job);
  assert.equal(tick2.ok, true);
  assert.equal(tick2.created, 1);
  assert.equal(tick2.backfilling, false);
  assert.equal(userInfoCalls, 2, "cached user display names avoid repeat users.info calls");

  const doneState = app.status().channels[0];
  assert.equal(doneState.cursorTs, "1796655000.000100", "cursor_ts advances to sweep high-water mark once sweep completes");
  assert.equal(doneState.backfilling, false);
  assert.equal(doneState.capturedCount, 3);
  assert.equal(invokes.length, 2);
});

test("recovers cleanly from expired Slack pagination cursor using sweep_low_ts", async () => {
  let historyCalls = 0;
  const seenParams = [];

  const { app, job } = makeHarness({
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/" } };
      }
      if (method === "conversations.history") {
        historyCalls++;
        seenParams.push(Object.fromEntries(u.searchParams.entries()));
        if (historyCalls === 1) {
          return {
            body: {
              ok: true,
              has_more: true,
              response_metadata: { next_cursor: "expiring_cursor" },
              messages: [{ ts: "1796655000.000100", text: "Newest msg" }],
            },
          };
        }
        if (historyCalls === 2) {
          return { body: { ok: false, error: "invalid_cursor" } };
        }
        // Recovery call: no cursor, latest === sweep_low_ts!
        return {
          body: {
            ok: true,
            has_more: false,
            messages: [{ ts: "1796654000.000100", text: "Recovered older msg" }],
          },
        };
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler(_t, _o, { items }) {
      return {
        commit: "cafebabe",
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: "cafebabe" })),
      };
    },
  });

  app.configure({ brain: "support-brain--k3x9", wiki: "customers" });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  // Page 1 checkpoints expiring_cursor
  await app.sync({ maxPagesPerChannel: 1 }, job);
  assert.equal(app.status().channels[0].cursorTs, null);

  // Next tick hits invalid_cursor, immediately recovers with latest=1796655000.000100 (no cursor) and completes!
  const res = await app.sync({ maxPagesPerChannel: 2 }, job);
  assert.equal(res.ok, true);
  assert.equal(res.created, 1);
  assert.equal(seenParams[1].cursor, "expiring_cursor");
  assert.equal(seenParams[2].cursor, undefined);
  assert.equal(seenParams[2].latest, "1796655000.000100");
  assert.equal(app.status().channels[0].cursorTs, "1796655000.000100");
  assert.equal(app.status().channels[0].backfilling, false);
});

test("cursor never advances on rejected items, missing commit, revoked grant, revoked lend, or 429 rate limits", async () => {
  let clock = Date.UTC(2026, 11, 7, 15, 0, 0);
  let mode = "rejected";

  const { app, job } = makeHarness({
    now: () => clock,
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (mode === "lend_revoked") {
        throw new Error("This app needs SLACK_USER_TOKEN");
      }
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/" } };
      }
      if (method === "conversations.history") {
        if (mode === "rate_limited") {
          return { status: 429, headers: { "Retry-After": "60" }, body: { ok: false, error: "ratelimited" } };
        }
        return { body: { ok: true, has_more: false, messages: [{ ts: "1796655000.000100", text: "Customer report" }] } };
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler(_t, _o, { items }) {
      if (mode === "rejected") {
        return {
          commit: null,
          created: 0,
          skipped_duplicate: 0,
          rejected: 1,
          items: [{ index: 0, status: "rejected", reason: "wiki missing" }],
        };
      }
      if (mode === "null_commit") {
        return {
          commit: null,
          created: 1,
          skipped_duplicate: 0,
          rejected: 0,
          items: [{ index: 0, status: "created", commit: null }],
        };
      }
      if (mode === "grant_revoked") {
        throw new Error("not granted: chute cannot invoke ingest on support-brain--k3x9");
      }
      return {
        commit: "good1234",
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: "good1234" })),
      };
    },
  });

  app.configure({ brain: "support-brain--k3x9", wiki: "customers" });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  // 1. Brain rejected item
  await assert.rejects(() => app.sync({}, job), /rejected 1 item/);
  assert.equal(app.status().channels[0].cursorTs, null);
  assert.match(app.status().channels[0].lastError, /rejected 1 item/);

  // 2. Brain created item without commit SHA
  mode = "null_commit";
  await assert.rejects(() => app.sync({}, job), /confirmed commit SHA/);
  assert.equal(app.status().channels[0].cursorTs, null);

  // 3. Brain grant revoked
  mode = "grant_revoked";
  await assert.rejects(() => app.sync({}, job), /Brain ingest permission refused/);
  assert.equal(app.status().channels[0].cursorTs, null);
  assert.match(app.status().sync.lastSyncError, /fragment grant add/);

  // 4. Slack 429 rate limit: returns cleanly, sets retryAfterAt, does NOT advance cursor
  mode = "rate_limited";
  const rl = await app.sync({}, job);
  assert.equal(rl.rateLimited, true);
  assert.equal(app.status().channels[0].cursorTs, null);
  assert.equal(app.status().channels[0].retryAfterAt, clock + 60_000);

  // Within backoff window, channel is skipped without hitting Slack
  mode = "ok";
  const skipped = await app.sync({}, job);
  assert.equal(skipped.rateLimited, true);
  assert.equal(app.status().channels[0].cursorTs, null);

  // After backoff expires, lend revoked fails cleanly without advancing cursor
  clock += 61_000;
  mode = "lend_revoked";
  await assert.rejects(() => app.sync({}, job), /Slack connection unavailable.*Settings -> Secrets -> Lend connected account/);
  assert.equal(app.status().channels[0].cursorTs, null);

  // Restore everything -> succeeds and advances cursor!
  mode = "ok";
  const ok = await app.sync({}, job);
  assert.equal(ok.ok, true);
  assert.equal(ok.created, 1);
  assert.equal(app.status().channels[0].cursorTs, "1796655000.000100");
  assert.equal(app.status().channels[0].lastError, null);
});

test("paused cron skips cleanly while manual sync runs, and list_channels populates directory", async () => {
  const { app, job: cronJob } = makeHarness({
    via: "cron",
    fetchHandler(url) {
      const method = new URL(url).pathname.replace(/^\/api\//, "");
      if (method === "users.conversations") {
        return {
          body: {
            ok: true,
            channels: [
              { id: "C01ACME01", name: "acme-finite", is_private: true, is_archived: false, num_members: 4, purpose: { value: "Acme support" } },
              { id: "C02RAND02", name: "random", is_private: false, is_archived: false, num_members: 50, purpose: { value: "Watercooler" } },
            ],
          },
        };
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler() {
      throw new Error("should not invoke");
    },
  });

  app.configure({ brain: "support-brain--k3x9", wiki: "customers", paused: true });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  const skipped = await app.sync({}, cronJob);
  assert.equal(skipped.skipped, "paused");

  const listed = await app.list_channels({ query: "-finite", attempt: "att-1" }, cronJob);
  assert.equal(listed.channels.length, 1);
  assert.equal(listed.channels[0].id, "C01ACME01");
  assert.equal(app.status().directory.channels.length, 2);
  assert.equal(app.status().directory.attempt, "att-1");
});

test("handles platform StepError HTTP 429, transient replies failure, and timestamp-based has_more pagination without cursor loss", async () => {
  let clock = Date.UTC(2026, 11, 7, 15, 0, 0);
  let mode = "platform_429";
  let tsPage = 0;

  // Verify classifier directly on the exact error string cell/src/jobs.rs emits for HTTP 429.
  assert.equal(classifyStepError(new Error("slack.com answered 429"), "slack_fetch").kind, "rate_limited");

  const { app, job } = makeHarness({
    now: () => clock,
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/" } };
      }
      if (mode === "platform_429") {
        throw new Error("slack.com answered 429");
      }
      if (method === "conversations.history") {
        if (mode === "thread_fail") {
          return {
            body: {
              ok: true,
              has_more: false,
              messages: [{ ts: "1796655000.000100", thread_ts: "1796655000.000100", reply_count: 2, text: "Thread root" }],
            },
          };
        }
        // Timestamp-based pagination: has_more=true with NO next_cursor on page 1!
        tsPage++;
        if (tsPage === 1) {
          return {
            body: {
              ok: true,
              has_more: true,
              messages: [{ ts: "1796655000.000100", text: "TS Page 1" }],
            },
          };
        }
        assert.equal(u.searchParams.get("latest"), "1796655000.000100");
        assert.equal(u.searchParams.get("cursor"), null);
        return {
          body: {
            ok: true,
            has_more: false,
            messages: [{ ts: "1796654000.000100", text: "TS Page 2" }],
          },
        };
      }
      if (method === "conversations.replies") {
        if (mode === "thread_fail") {
          return { body: { ok: false, error: "internal_error" } };
        }
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler(_t, _o, { items }) {
      return {
        commit: "ts123456",
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: "ts123456" })),
      };
    },
  });

  app.configure({ brain: "support-brain--k3x9", wiki: "customers" });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  // 1. Platform StepError "slack.com answered 429" -> rate-limited cleanly with 60s backoff, cursor untouched
  const rl = await app.sync({}, job);
  assert.equal(rl.rateLimited, true);
  assert.equal(app.status().channels[0].cursorTs, null);
  assert.equal(app.status().channels[0].retryAfterAt, clock + 60_000);

  // 2. Transient conversations.replies failure -> aborts page BEFORE advancing cursor!
  clock += 61_000;
  mode = "thread_fail";
  const tFail = await app.sync({}, job);
  assert.equal(tFail.ok, false);
  assert.equal(app.status().channels[0].cursorTs, null, "incomplete thread fetch must NOT advance cursor");
  assert.match(app.status().channels[0].lastError, /Thread 1796655000\.000100 fetch failed/);

  // 3. Timestamp-based pagination (`has_more: true` without `next_cursor`) does NOT finish prematurely!
  mode = "ts_paging";
  const p1 = await app.sync({ maxPagesPerChannel: 1 }, job);
  assert.equal(p1.backfilling, true);
  assert.equal(app.status().channels[0].cursorTs, null, "cursor must stay null while has_more=true without next_cursor");

  const p2 = await app.sync({ maxPagesPerChannel: 1 }, job);
  assert.equal(p2.backfilling, false);
  assert.equal(app.status().channels[0].cursorTs, "1796655000.000100");
});

test("captures late replies added to previously captured threads and fences stale concurrent commits", async () => {
  let clock = Date.UTC(2026, 11, 7, 15, 0, 0);
  let phase = 1;
  let resetDuringInvoke = false;

  const { app, job, invokes } = makeHarness({
    now: () => clock,
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/" } };
      }
      if (method === "conversations.history") {
        if (phase === 1) {
          return {
            body: {
              ok: true,
              has_more: false,
              messages: [
                { ts: "1796655000.000100", thread_ts: "1796655000.000100", reply_count: 1, latest_reply: "1796655100.000100", text: "Customer ticket" },
              ],
            },
          };
        }
        // Phase 2: NO new top-level messages, only a new late reply on the pre-cursor thread!
        return {
          body: {
            ok: true,
            has_more: false,
            messages: [
              { ts: "1796655000.000100", thread_ts: "1796655000.000100", reply_count: 2, latest_reply: "1796658000.000100", text: "Customer ticket" },
            ],
          },
        };
      }
      if (method === "conversations.replies") {
        const msgs = [
          { ts: "1796655000.000100", thread_ts: "1796655000.000100", text: "Customer ticket" },
          { ts: "1796655100.000100", thread_ts: "1796655000.000100", text: "First reply" },
        ];
        if (phase >= 2) {
          msgs.push({ ts: "1796658000.000100", thread_ts: "1796655000.000100", text: "Late resolution reply" });
        }
        return { body: { ok: true, has_more: false, messages: msgs } };
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler(_t, _o, { items }) {
      if (resetDuringInvoke) {
        // Simulate owner resetting cursor mid-sync!
        app.reset_cursor({ channelId: "C01ACME01" });
      }
      return {
        commit: "thr12345",
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: "thr12345" })),
      };
    },
  });

  app.configure({ brain: "support-brain--k3x9", wiki: "customers" });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  // Phase 1 captures thread with 1 reply and advances cursor
  const r1 = await app.sync({}, job);
  assert.equal(r1.created, 1);
  assert.equal(app.status().channels[0].cursorTs, "1796655000.000100");

  // Phase 2 adds a late reply on the pre-cursor thread (no new top-level messages!)
  phase = 2;
  clock += 15 * 60 * 1000;
  const r2 = await app.sync({}, job);
  assert.equal(r2.created, 1, "late reply on pre-cursor thread is captured as updated snapshot");
  assert.match(invokes[1].input.items[0].markdown, /Late resolution reply/);
  assert.equal(invokes[1].input.items[0].externalId, "thread:C01ACME01:1796655000.000100");

  // Phase 3: if owner calls reset_cursor while a sync is in flight, stale commit is fenced and cursor stays null!
  resetDuringInvoke = true;
  app.reset_cursor({ channelId: "C01ACME01" });
  const r3 = await app.sync({}, job);
  assert.equal(r3.channels[0].status, "stale");
  assert.equal(app.status().channels[0].cursorTs, null, "stale sync MUST NOT overwrite concurrent reset_cursor");
});

test("stops before delivering to a stale Brain when destination or watched channel changes mid-sync", async () => {
  const clock = Date.UTC(2026, 11, 7, 16, 0, 0);
  let mutationDuringFetch = null;

  const { app, job, invokes } = makeHarness({
    now: () => clock,
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/" } };
      }
      if (method === "conversations.history") {
        if (mutationDuringFetch) {
          const fn = mutationDuringFetch;
          mutationDuringFetch = null;
          fn();
        }
        return {
          body: {
            ok: true,
            has_more: false,
            messages: [
              { ts: "1796659000.000100", text: "Message fetched just before destination/channel change" },
            ],
          },
        };
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler(target, _o, { items }) {
      return {
        commit: `sha-${target}`,
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: `sha-${target}` })),
      };
    },
  });

  app.configure({ brain: "old-brain--a1b2", wiki: "customers" });
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });

  // 1. Owner changes target Brain while conversations.history is in flight -> zero invokes!
  mutationDuringFetch = () => app.configure({ brain: "new-brain--c3d4" });
  const r1 = await app.sync({}, job);
  assert.equal(r1.channels[0].status, "stale");
  assert.equal(invokes.length, 0, "must not deliver to previous Brain after mid-fetch redirect");
  assert.equal(app.status().channels[0].cursorTs, null);

  // 2. Owner disables watched channel mid-fetch -> zero invokes!
  mutationDuringFetch = () => app.set_channel_enabled({ channelId: "C01ACME01", enabled: false });
  const r2 = await app.sync({}, job);
  assert.equal(r2.channels[0].status, "stale");
  assert.equal(invokes.length, 0, "must not deliver after watched channel is disabled mid-fetch");

  // 3. Re-enable, then owner unwatches channel mid-fetch -> zero invokes!
  app.set_channel_enabled({ channelId: "C01ACME01", enabled: true });
  mutationDuringFetch = () => app.unwatch_channel({ channelId: "C01ACME01" });
  const r3 = await app.sync({}, job);
  assert.equal(r3.channels[0].status, "stale");
  assert.equal(invokes.length, 0, "must not deliver after channel is unwatched mid-fetch");

  // 4. Re-watch and verify multi-batch delivery stops before batch #2 if Brain changes after batch #1.
  app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });
  const bigMessages = Array.from({ length: 8 }, (_, i) => ({
    ts: `${1796659100 + i * 86_400}.000100`,
    text: `big-day-${i}-` + "x".repeat(45_000),
  }));
  const batchInvokes = [];
  const h2 = makeHarness({
    now: () => clock,
    fetchHandler(url) {
      const u = new URL(url);
      const method = u.pathname.replace(/^\/api\//, "");
      if (method === "auth.test") {
        return { body: { ok: true, team_id: "T01FIN", team: "Finite", url: "https://finite.slack.com/" } };
      }
      if (method === "conversations.history") {
        return { body: { ok: true, has_more: false, messages: bigMessages } };
      }
      throw new Error(`unexpected ${method}`);
    },
    invokeHandler(target, _o, { items }) {
      batchInvokes.push({ target, count: items.length });
      h2.app.configure({ brain: "final-brain--e5f6" });
      return {
        commit: "sha-b1",
        created: items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: items.map((it, i) => ({ index: i, externalId: it.externalId, status: "created", commit: "sha-b1" })),
      };
    },
  });
  h2.app.configure({ brain: "old-brain--a1b2", wiki: "customers" });
  h2.app.watch_channel({ channelId: "C01ACME01", name: "acme-finite" });
  const r4 = await h2.app.sync({}, h2.job);
  assert.equal(r4.channels[0].status, "stale");
  assert.equal(batchInvokes.length, 1, "batch #2 must not be delivered to old Brain after redirect");
  assert.equal(h2.app.status().channels[0].cursorTs, null);
});
