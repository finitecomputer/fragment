// Linear Board Chute template tests (templates/linear-chute/):
// - Read-only GraphQL query construction & mutation/subscription rejection
// - Issue + comment + document markdown normalization, char/byte limits, lone surrogates, timestamps, identity checks
// - Sub-batch partitioning under 256 KiB operation input limit
// - Multi-page pagination, fair round-robin scheduling between issues & docs, MAX_PAGES_PER_RUN checkpointing
// - Expired-cursor fallback & malformed pagination refusal
// - Exclusive sync lease & revisioned stale-checkpoint protection across reconfigurations
// - Mutable updates, duplicate confirmation, and sanitized error messages
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";

const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
}`;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") {
    return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  }
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));

const linear = await import(new URL("../../../templates/linear-chute/applib/linear.mjs", import.meta.url).href);
const { App } = await import(new URL("../../../templates/linear-chute/app.mjs", import.meta.url).href);

const it = (name, fn) => test(name, { timeout: 10_000 }, fn);

function makeApp() {
  const db = new DatabaseSync(":memory:");
  const sql = {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
  const published = [];
  const callCtx = {
    role: "editor",
    principal: "npub1owner",
    publish(channel, body, kind) {
      published.push({ channel, body, kind });
    },
  };
  const app = new App({ storage: { sql } }, {});
  return { app, published, callCtx };
}

function makeJob(app, callCtx, { onFetch, onInvoke, fragment = "linear-chute--a1b2", run = 1 }) {
  return {
    run,
    fragment,
    principal: "npub1owner",
    role: "editor",
    async call(op, input = {}) {
      return app[op](input, callCtx);
    },
    async fetch(url, init = {}) {
      const res = await onFetch(url, init);
      const bodyStr = typeof res.body === "string" ? res.body : JSON.stringify(res.body ?? {});
      const status = res.status ?? 200;
      return {
        status,
        ok: status >= 200 && status < 300,
        body: bodyStr,
        text: () => bodyStr,
        json: () => JSON.parse(bodyStr),
      };
    },
    async invoke(target, op, input, opts) {
      return await onInvoke(target, op, input, opts);
    },
  };
}

function sampleIssue(overrides = {}) {
  return {
    id: "iss-1",
    identifier: "BIZ-72",
    title: "Customer cannot reset password",
    url: "https://linear.app/finite/issue/BIZ-72",
    description: "User clicked reset link and saw 404.",
    priority: 2,
    priorityLabel: "High",
    createdAt: "2026-12-06T10:00:00.000Z",
    updatedAt: "2026-12-07T12:00:00.000Z",
    dueDate: "2026-12-10",
    state: { name: "In Progress", type: "started" },
    team: { id: "team-biz", key: "BIZ", name: "Finite Support" },
    project: { id: "proj-sup", name: "Support Queue", slugId: "support-queue" },
    assignee: { name: "Ada Lovelace", email: "ada@finite.chat" },
    labels: { nodes: [{ name: "bug" }, { name: "support" }] },
    comments: {
      nodes: [
        {
          id: "c2",
          body: "Deployed hotfix to preview.",
          createdAt: "2026-12-07T11:30:00.000Z",
          updatedAt: "2026-12-07T11:30:00.000Z",
          user: { name: "Bob", email: "bob@finite.chat" },
        },
        {
          id: "c1",
          body: "Reproduced locally on Safari.",
          createdAt: "2026-12-07T10:15:00.000Z",
          updatedAt: "2026-12-07T10:15:00.000Z",
          user: { name: "Ada Lovelace", email: "ada@finite.chat" },
        },
      ],
    },
    ...overrides,
  };
}

function sampleDoc(overrides = {}) {
  return {
    id: "doc-uuid-42",
    title: "Support Escalation Runbook",
    slugId: "support-escalation-runbook",
    url: "https://linear.app/finite/document/support-escalation-runbook",
    content: "## Steps\n\n1. Check logs.\n2. Escalate to eng.",
    createdAt: "2026-12-05T09:00:00.000Z",
    updatedAt: "2026-12-07T13:00:00.000Z",
    creator: { name: "Ada Lovelace", email: "ada@finite.chat" },
    project: { id: "proj-sup", name: "Support Queue", slugId: "support-queue" },
    ...overrides,
  };
}

it("manifest declares discover and sync as non-ephemeral jobs with a cron trigger", () => {
  const manifest = JSON.parse(readFileSync(new URL("../../../templates/linear-chute/fragment.json", import.meta.url), "utf8"));
  assert.equal(manifest.name, "linear-chute");
  assert.equal(manifest.operations.sync.kind, "job");
  assert.equal(manifest.operations.sync.ephemeral, undefined);
  assert.equal(manifest.operations.discover.kind, "job");
  assert.equal(manifest.operations.discover.ephemeral, undefined);
  assert.equal(manifest.triggers.length, 1);
  assert.equal(manifest.triggers[0].run, "sync");
  assert.ok(typeof manifest.triggers[0].cron === "string" && manifest.triggers[0].cron.length > 0);
  for (const [op, decl] of Object.entries(manifest.operations)) {
    assert.ok(typeof decl.description === "string" && decl.description.length > 0, `operation ${op} has description`);
  }
  const missingMsg = linear.summarizeError(new Error("This app needs LINEAR_TOKEN"));
  assert.match(missingMsg, /Settings → Secrets → Lend connected account/);
  assert.match(missingMsg, /fragment vault set linear-chute --connection linear --app <this-chute>=LINEAR_TOKEN/);
  assert.doesNotMatch(missingMsg, /fragment connection lend/);
});

it("read-only GraphQL guard allows static queries and rejects mutations, subscriptions, and custom queries", () => {
  for (const [name, q] of Object.entries(linear.QUERIES)) {
    assert.equal(linear.assertReadOnlyQuery(q), q, `${name} passes`);
    const req = linear.buildLinearRequest(q, { first: 16 });
    assert.equal(req.url, "https://api.linear.app/graphql");
    assert.equal(req.init.method, "POST");
    assert.equal(req.init.headers.authorization, "Bearer {{LINEAR_TOKEN}}");
  }

  assert.throws(() => linear.assertReadOnlyQuery("query { viewer { id } }"), /allowlisted/);

  const forbidden = [
    "mutation { issueCreate(input: {}) { success } }",
    "mutation CreateIssue($in: IssueCreateInput!) { issueCreate(input: $in) { success } }",
    "# query sneaky\nmutation { issueUpdate(id: \"1\", input: {}) { success } }",
    "query A { viewer { id } }\nmutation B { issueDelete(id: \"1\") { success } }",
    "subscription { issueUpdated { id } }",
    "",
  ];
  for (const bad of forbidden) {
    assert.throws(() => linear.assertReadOnlyQuery(bad, { allowCustom: true }), /read-only/i, `rejected: ${bad}`);
  }
});

it("GraphQL variable builders scope cleanly to team or project with optional updatedAt filter", () => {
  const teamIssues = linear.buildIssuesVariables({
    scopeType: "team",
    scopeId: "team-biz",
    since: "2026-12-07T00:00:00Z",
    after: "cur-1",
    first: 16,
  });
  assert.deepEqual(teamIssues, {
    first: 16,
    after: "cur-1",
    filter: {
      team: { id: { eq: "team-biz" } },
      updatedAt: { gte: "2026-12-07T00:00:00Z" },
    },
    commentsFirst: linear.COMMENTS_LIMIT,
  });

  const projIssues = linear.buildIssuesVariables({ scopeType: "project", scopeId: "proj-1" });
  assert.deepEqual(projIssues.filter, { project: { id: { eq: "proj-1" } } });
  assert.equal(projIssues.after, null);

  const teamDocs = linear.buildDocumentsVariables({
    scopeType: "team",
    scopeId: "team-biz",
    since: "2026-12-07T00:00:00Z",
  });
  assert.deepEqual(teamDocs.filter, {
    project: { accessibleTeams: { some: { id: { eq: "team-biz" } } } },
    updatedAt: { gte: "2026-12-07T00:00:00Z" },
  });

  const projDocs = linear.buildDocumentsVariables({ scopeType: "project", scopeId: "proj-1" });
  assert.deepEqual(projDocs.filter, { project: { id: { eq: "proj-1" } } });
});

it("normalizes issues & docs cleanly, enforces Brain char/byte caps, repairs lone surrogates, and rejects missing identities", () => {
  const item = linear.normalizeIssue(sampleIssue(), { wiki: "support", origin: "linear-chute--a1b2" });
  assert.equal(item.source, "linear");
  assert.equal(item.externalId, "BIZ-72");
  assert.equal(item.wiki, "support");
  assert.equal(item.title, "BIZ-72: Customer cannot reset password");
  assert.equal(item.url, "https://linear.app/finite/issue/BIZ-72");
  assert.equal(item.occurredAt, "2026-12-07T12:00:00.000Z");
  assert.equal(item.origin, "linear-chute--a1b2");
  assert.match(item.markdown, /- \*\*Team:\*\* Finite Support \(`BIZ`\)/);
  const idxC1 = item.markdown.indexOf("Reproduced locally on Safari.");
  const idxC2 = item.markdown.indexOf("Deployed hotfix to preview.");
  assert.ok(idxC1 > 0 && idxC2 > idxC1, "comments sorted chronologically");

  // Document normalization uses stable doc:<id> externalId.
  const docItem = linear.normalizeDocument(sampleDoc(), { wiki: "support", origin: "linear-chute--a1b2" });
  assert.equal(docItem.source, "linear");
  assert.equal(docItem.externalId, "doc:doc-uuid-42");

  // ASCII > 196,608 chars clips under MAX_MARKDOWN_CHARS (190,000 <= Brain manifest 196,608).
  const hugeAscii = "a".repeat(250_000);
  const clippedAscii = linear.normalizeIssue(sampleIssue({ description: hugeAscii }), { wiki: "support" });
  assert.ok([...clippedAscii.markdown].length <= linear.MAX_MARKDOWN_CHARS);
  assert.ok(clippedAscii.markdown.length <= 196_608);

  // Preexisting lone UTF-16 surrogates are normalized to U+FFFD so JSON never contains \ud800..\udfff.
  const loneSurrogate = `broken \uD83D end \uDE00`;
  const repaired = linear.normalizeIssue(sampleIssue({ title: loneSurrogate, description: loneSurrogate }), { wiki: "support" });
  assert.doesNotMatch(JSON.stringify(repaired), /(?<!\\)(?:\\\\)*\\ud[89a-f]/i, "no lone surrogates in JSON");

  // Malformed timestamps are rejected (omitted rather than passed invalid to Brain).
  assert.equal(linear.validIsoTimestamp("2026-12-07Tgarbage-trailing"), null);
  assert.equal(linear.validIsoTimestamp("2026-02-31T10:00:00Z"), null);
  assert.equal(linear.validIsoTimestamp("2026-12-07T10:00:00Z"), "2026-12-07T10:00:00Z");

  // Missing identities throw instead of collapsing into a shared fallback ID.
  assert.throws(() => linear.normalizeIssue({ title: "No ID" }, { wiki: "support" }), /missing a usable identifier/);
  assert.throws(() => linear.normalizeDocument({ title: "No ID" }, { wiki: "support" }), /missing a usable id/);
});

it("partitions a 16-item page exceeding 256 KiB into bounded sub-batches and checkpoints only after every sub-batch confirms", async () => {
  const { app, callCtx } = makeApp();
  app.configure({
    scopeType: "team",
    scopeId: "team-biz",
    includeIssues: true,
    includeDocs: false,
    brain: "support-brain--k3x9",
    wiki: "support",
  }, callCtx);

  // 16 issues × 40 KiB each (~640 KiB total > 256 KiB op-input limit).
  const bigNodes = Array.from({ length: 16 }, (_, i) =>
    sampleIssue({
      id: `big-${i}`,
      identifier: `BIZ-${100 + i}`,
      title: `Big issue ${i}`,
      description: `payload-${i}-` + "x".repeat(40_000),
      updatedAt: `2026-12-07T12:${String(16 - i).padStart(2, "0")}:00.000Z`,
    }),
  );

  // Partition helper keeps every sub-batch <= MAX_INVOKE_INPUT_BYTES (220 KiB < 256 KiB).
  const items = bigNodes.map((n) => linear.normalizeIssue(n, { wiki: "support" }));
  const batches = linear.partitionIngestBatches(items);
  assert.ok(batches.length >= 3, `expected >= 3 sub-batches, got ${batches.length}`);
  const enc = new TextEncoder();
  for (const b of batches) {
    assert.ok(enc.encode(JSON.stringify({ items: b })).length <= linear.MAX_INVOKE_INPUT_BYTES);
  }

  // If sub-batch #2 fails, cursor MUST NOT advance!
  let invokeCalls = 0;
  const failJob = makeJob(app, callCtx, {
    run: 10,
    async onFetch() {
      return { status: 200, body: { data: { issues: { nodes: bigNodes, pageInfo: { hasNextPage: false, endCursor: null } } } } };
    },
    async onInvoke(_t, _o, input) {
      invokeCalls++;
      if (invokeCalls === 2) {
        return {
          commit: null,
          created: 0,
          skipped_duplicate: 0,
          rejected: 1,
          items: [{ index: 0, externalId: input.items[0].externalId, status: "rejected", reason: "simulated sub-batch failure" }],
        };
      }
      return {
        commit: `sha-part-${invokeCalls}`,
        created: input.items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: input.items.map((x, i) => ({ index: i, externalId: x.externalId, status: "created", commit: `sha-part-${invokeCalls}` })),
      };
    },
  });
  await assert.rejects(() => app.sync({}, failJob), /cursor not advanced/);
  assert.equal(app.status().streams.issues.since, null, "partial sub-batch failure must not advance since");

  // On retry when all sub-batches confirm, cursor advances cleanly.
  let okCalls = 0;
  const okJob = makeJob(app, callCtx, {
    run: 11,
    async onFetch() {
      return { status: 200, body: { data: { issues: { nodes: bigNodes, pageInfo: { hasNextPage: false, endCursor: null } } } } };
    },
    async onInvoke(_t, _o, input) {
      okCalls++;
      assert.ok(enc.encode(JSON.stringify(input)).length <= 256 * 1024, "every invoke fits under 256 KiB");
      return {
        commit: `sha-ok-${okCalls}`,
        created: input.items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: input.items.map((x, i) => ({ index: i, externalId: x.externalId, status: "created", commit: `sha-ok-${okCalls}` })),
      };
    },
  });
  const res = await app.sync({}, okJob);
  assert.equal(res.created, 16);
  assert.equal(okCalls, batches.length);
  assert.equal(res.cursors.issuesSince, "2026-12-07T12:16:00.000Z");
});

it("round-robins issues and documents fairly so docs never starve behind a deep issue backlog", async () => {
  const { app, callCtx } = makeApp();
  app.configure({
    scopeType: "team",
    scopeId: "team-biz",
    includeIssues: true,
    includeDocs: true,
    brain: "support-brain--k3x9",
    wiki: "support",
  }, callCtx);

  // 20 pages of issues + 2 pages of docs: within MAX_PAGES_PER_RUN (12),
  // round-robin MUST process BOTH docs pages AND 10 issue pages (never starving docs!).
  const fetchedStreams = [];
  const job = makeJob(app, callCtx, {
    run: 20,
    async onFetch(_url, init) {
      const { query, variables } = JSON.parse(init.body);
      const isDoc = query.includes("ListLinearDocuments");
      fetchedStreams.push(isDoc ? "docs" : "issues");
      const idx = variables.after ? Number(variables.after.replace("cur-", "")) : 0;
      if (isDoc) {
        const hasNext = idx + 1 < 2;
        return {
          status: 200,
          body: {
            data: {
              documents: {
                nodes: [sampleDoc({ id: `doc-${idx}`, updatedAt: `2026-12-07T11:0${2 - idx}:00.000Z` })],
                pageInfo: { hasNextPage: hasNext, endCursor: hasNext ? `cur-${idx + 1}` : null },
              },
            },
          },
        };
      }
      const hasNext = idx + 1 < 20;
      return {
        status: 200,
        body: {
          data: {
            issues: {
              nodes: [sampleIssue({ id: `iss-${idx}`, identifier: `BIZ-${20 - idx}`, updatedAt: `2026-12-07T10:${String(20 - idx).padStart(2, "0")}:00.000Z` })],
              pageInfo: { hasNextPage: hasNext, endCursor: hasNext ? `cur-${idx + 1}` : null },
            },
          },
        },
      };
    },
    async onInvoke(_t, _o, input) {
      return {
        commit: "sha-rr",
        created: input.items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: input.items.map((x, i) => ({ index: i, externalId: x.externalId, status: "created", commit: "sha-rr" })),
      };
    },
  });

  const tick1 = await app.sync({}, job);
  assert.equal(tick1.pages, linear.MAX_PAGES_PER_RUN);
  assert.equal(tick1.hasMore, true);
  assert.equal(fetchedStreams.filter((s) => s === "docs").length, 2, "docs finished both pages in tick 1");
  assert.equal(fetchedStreams.filter((s) => s === "issues").length, 10, "issues processed 10 pages in tick 1");
  assert.equal(app.status().streams.docs.since, "2026-12-07T11:02:00.000Z");
  assert.equal(app.status().streams.issues.since, null, "issues still mid-sweep");
  assert.equal(app.status().streams.issues.cursor, "cur-10");
});

it("enforces exclusive sync lease and refuses stale checkpoints after reconfiguration", async () => {
  const { app, callCtx } = makeApp();
  app.configure({
    scopeType: "team",
    scopeId: "team-biz",
    includeIssues: true,
    includeDocs: false,
    brain: "support-brain--k3x9",
    wiki: "support",
  }, callCtx);

  // Overlapping sync while run 1 holds lease is skipped cleanly.
  const lease1 = app.begin_sync({ runId: 1, force: true }, callCtx);
  assert.equal(lease1.acquired, true);
  const overlapJob = makeJob(app, callCtx, { run: 2, onFetch: async () => { throw new Error("should not fetch"); }, onInvoke: async () => { throw new Error("should not invoke"); } });
  const skipped = await app.sync({ force: true }, overlapJob);
  assert.deepEqual(skipped, { skipped: true, reason: "already_running" });

  // If the owner reconfigures to a new team/brain while run 1 was in flight,
  // run 1's checkpoint is rejected as stale and leaves the new config's cursors untouched!
  app.configure({
    scopeType: "project",
    scopeId: "proj-new",
    includeIssues: true,
    includeDocs: false,
    brain: "other-brain--z9y8",
    wiki: "ops",
  }, callCtx);

  const staleCp = app.checkpoint_stream({
    revision: lease1.revision,
    runId: 1,
    stream: "issues",
    state: { since: "2026-12-07T12:00:00.000Z", cursor: null, sweepSince: null, sweepHighWater: null },
    created: 5,
    commit: "stale-sha",
  }, callCtx);
  assert.equal(staleCp.stale, true);
  assert.equal(app.status().streams.issues.since, null, "stale checkpoint did not pollute new config");
  assert.equal(app.status().telemetry.totalCreated, 0);
});

it("rejects malformed GraphQL connection and pagination responses without advancing cursors", async () => {
  const badBodies = [
    { data: {} },
    { data: { issues: { nodes: [sampleIssue()], pageInfo: { hasNextPage: true, endCursor: null } } } },
    { data: { issues: { nodes: "not-an-array", pageInfo: { hasNextPage: false, endCursor: null } } } },
  ];

  for (let i = 0; i < badBodies.length; i++) {
    const { app, callCtx } = makeApp();
    app.configure({
      scopeType: "team",
      scopeId: "team-biz",
      includeIssues: true,
      includeDocs: false,
      brain: "support-brain--k3x9",
      wiki: "support",
    }, callCtx);

    const job = makeJob(app, callCtx, {
      run: 30 + i,
      async onFetch() {
        return { status: 200, body: badBodies[i] };
      },
      async onInvoke() {
        throw new Error("should not invoke on malformed response");
      },
    });

    await assert.rejects(() => app.sync({}, job), /Malformed Linear/);
    assert.equal(app.status().streams.issues.since, null);
    assert.equal(app.status().streams.issues.cursor, null);
  }
});

it("falls back safely on expired pagination cursor and never leaks raw HTTP bodies into lastError", async () => {
  const { app, callCtx } = makeApp();
  app.configure({
    scopeType: "project",
    scopeId: "proj-sup",
    includeIssues: true,
    includeDocs: false,
    brain: "support-brain--k3x9",
    wiki: "support",
  }, callCtx);

  // Seed mid-sweep cursor via active lease.
  const l = app.begin_sync({ runId: 40, force: true }, callCtx);
  app.checkpoint_stream({
    revision: l.revision,
    runId: 40,
    stream: "issues",
    state: {
      since: "2026-12-06T00:00:00.000Z",
      cursor: "expired-cursor-xyz",
      sweepSince: "2026-12-06T00:00:00.000Z",
      sweepHighWater: "2026-12-07T12:00:00.000Z",
    },
  }, callCtx);
  app.finish_sync({ revision: l.revision, runId: 40, hasMore: true }, callCtx);

  const seenCursors = [];
  const job = makeJob(app, callCtx, {
    run: 41,
    async onFetch(_url, init) {
      const { variables } = JSON.parse(init.body);
      seenCursors.push({ after: variables.after, gte: variables.filter.updatedAt?.gte });
      if (variables.after === "expired-cursor-xyz") {
        return {
          status: 200,
          body: { errors: [{ message: "Invalid cursor provided", extensions: { code: "INVALID_INPUT" } }] },
        };
      }
      return {
        status: 200,
        body: {
          data: {
            issues: {
              nodes: [sampleIssue({ updatedAt: "2026-12-07T15:00:00.000Z" })],
              pageInfo: { hasNextPage: false, endCursor: null },
            },
          },
        },
      };
    },
    async onInvoke(_target, _op, input) {
      return {
        commit: null,
        created: 0,
        skipped_duplicate: input.items.length,
        rejected: 0,
        items: input.items.map((x, i) => ({ index: i, externalId: x.externalId, status: "skipped_duplicate", commit: "old-commit-sha" })),
      };
    },
  });

  const out = await app.sync({}, job);
  assert.deepEqual(seenCursors, [
    { after: "expired-cursor-xyz", gte: "2026-12-06T00:00:00.000Z" },
    { after: null, gte: "2026-12-06T00:00:00.000Z" },
  ]);
  assert.equal(out.duplicates, 1);
  assert.equal(out.cursors.issuesSince, "2026-12-07T15:00:00.000Z");

  // Raw non-JSON 502 error body must NOT be persisted verbatim into lastError.
  const errJob = makeJob(app, callCtx, {
    run: 42,
    async onFetch() {
      return { status: 502, body: "SENSITIVE_UPSTREAM_DUMP_SECRET_12345" };
    },
    async onInvoke() {
      throw new Error("should not invoke");
    },
  });
  await assert.rejects(() => app.sync({}, errJob));
  const lastErr = app.status().telemetry.lastError || "";
  assert.ok(!lastErr.includes("SENSITIVE_UPSTREAM_DUMP_SECRET_12345"), "raw upstream body never persisted");
  assert.match(lastErr, /HTTP 502/);
});

it("handles mutable updates cleanly on subsequent incremental syncs and supports discover + clear_config", async () => {
  const { app, callCtx } = makeApp();
  let version = 1;
  const sentBodies = [];

  const makeSyncJob = (run) =>
    makeJob(app, callCtx, {
      run,
      async onFetch(_url, init) {
        const { query } = JSON.parse(init.body);
        if (query.includes("ListLinearTargets")) {
          return {
            status: 200,
            body: {
              data: {
                viewer: { id: "u1", name: "Ada", email: "ada@finite.chat" },
                organization: { id: "org1", name: "Finite", urlKey: "finite" },
                teams: { nodes: [{ id: "team-biz", key: "BIZ", name: "Finite Support" }] },
                projects: { nodes: [{ id: "proj-sup", name: "Support Queue", slugId: "support-queue", state: "started", teams: { nodes: [] } }] },
              },
            },
          };
        }
        if (query.includes("ListLinearDocuments")) {
          return {
            status: 200,
            body: {
              data: {
                documents: {
                  nodes: version === 1 ? [sampleDoc()] : [],
                  pageInfo: { hasNextPage: false, endCursor: null },
                },
              },
            },
          };
        }
        const iss = version === 1
          ? sampleIssue({ description: "Initial v1 details", updatedAt: "2026-12-07T12:00:00.000Z" })
          : sampleIssue({ description: "Updated v2 resolution", updatedAt: "2026-12-07T14:30:00.000Z" });
        return {
          status: 200,
          body: {
            data: {
              issues: {
                nodes: [iss],
                pageInfo: { hasNextPage: false, endCursor: null },
              },
            },
          },
        };
      },
      async onInvoke(_target, _op, input) {
        sentBodies.push(input.items);
        const commit = `sha-v${version}-${sentBodies.length}`;
        return {
          commit,
          created: input.items.length,
          skipped_duplicate: 0,
          rejected: 0,
          items: input.items.map((x, i) => ({ index: i, externalId: x.externalId, status: "created", commit })),
        };
      },
    });

  const disc = await app.discover({}, makeSyncJob(50));
  assert.equal(disc.readOnly, true);
  assert.equal(disc.teams[0].key, "BIZ");
  assert.equal(app.status().targets.organization.name, "Finite");

  app.configure({
    scopeType: "team",
    scopeId: "team-biz",
    scopeLabel: "BIZ · Finite Support",
    includeIssues: true,
    includeDocs: true,
    brain: "support-brain--k3x9",
    wiki: "support",
  }, callCtx);

  const s1 = await app.sync({}, makeSyncJob(51));
  assert.equal(s1.created, 2);
  assert.equal(s1.cursors.issuesSince, "2026-12-07T12:00:00.000Z");
  assert.equal(s1.cursors.docsSince, "2026-12-07T13:00:00.000Z");

  version = 2;
  const s2 = await app.sync({}, makeSyncJob(52));
  assert.equal(s2.created, 1);
  assert.equal(s2.cursors.issuesSince, "2026-12-07T14:30:00.000Z");
  assert.match(sentBodies[2][0].markdown, /Updated v2 resolution/);

  const cleared = app.clear_config({}, callCtx);
  assert.equal(cleared.config, null);
  assert.equal(cleared.streams.issues.since, null);
});

it("aborts before delivering any ingest batch when destination changes mid-fetch or between sub-batches", async () => {
  const { app, callCtx } = makeApp();
  app.configure({
    scopeType: "team",
    scopeId: "team-biz",
    includeIssues: true,
    includeDocs: false,
    brain: "old-brain--a1b2",
    wiki: "support",
  }, callCtx);

  // Case 1: owner redirects Brain while Linear GraphQL fetch is in flight -> zero invokes to old Brain.
  const invokesCase1 = [];
  const job1 = makeJob(app, callCtx, {
    run: 60,
    async onFetch() {
      app.configure({
        scopeType: "team",
        scopeId: "team-biz",
        includeIssues: true,
        includeDocs: false,
        brain: "new-brain--c3d4",
        wiki: "support",
      }, callCtx);
      return {
        status: 200,
        body: { data: { issues: { nodes: [sampleIssue()], pageInfo: { hasNextPage: false, endCursor: null } } } },
      };
    },
    async onInvoke(target, _op, input) {
      invokesCase1.push({ target, count: input.items.length });
      return { commit: "should-not-happen", created: input.items.length, skipped_duplicate: 0, rejected: 0, items: [] };
    },
  });
  const res1 = await app.sync({}, job1);
  assert.equal(res1.aborted, true);
  assert.equal(res1.reason, "config_changed");
  assert.equal(invokesCase1.length, 0, "must not deliver to previous Brain after mid-fetch reconfiguration");
  assert.equal(app.status().streams.issues.since, null, "aborted sync must not advance cursor");

  // Case 2: owner redirects Brain between sub-batches -> sub-batch #2 is never delivered to old Brain.
  const bigNodes = Array.from({ length: 12 }, (_, i) =>
    sampleIssue({
      id: `stale-big-${i}`,
      identifier: `BIZ-${200 + i}`,
      title: `Big issue ${i}`,
      description: `payload-${i}-` + "x".repeat(40_000),
      updatedAt: `2026-12-07T15:${String(12 - i).padStart(2, "0")}:00.000Z`,
    }),
  );
  const invokesCase2 = [];
  const job2 = makeJob(app, callCtx, {
    run: 61,
    async onFetch() {
      return {
        status: 200,
        body: { data: { issues: { nodes: bigNodes, pageInfo: { hasNextPage: false, endCursor: null } } } },
      };
    },
    async onInvoke(target, _op, input) {
      invokesCase2.push({ target, count: input.items.length });
      // Redirect after sub-batch #1 completes
      app.configure({
        scopeType: "team",
        scopeId: "team-biz",
        includeIssues: true,
        includeDocs: false,
        brain: "third-brain--e5f6",
        wiki: "support",
      }, callCtx);
      return {
        commit: "sha-b1",
        created: input.items.length,
        skipped_duplicate: 0,
        rejected: 0,
        items: input.items.map((x, i) => ({ index: i, externalId: x.externalId, status: "created", commit: "sha-b1" })),
      };
    },
  });
  const res2 = await app.sync({}, job2);
  assert.equal(res2.aborted, true);
  assert.equal(res2.reason, "config_changed");
  assert.equal(invokesCase2.length, 1, "sub-batch #2 must be stopped before invoking the previous Brain");
  assert.equal(app.status().streams.issues.since, null, "aborted multi-batch sync must not advance cursor");
});
