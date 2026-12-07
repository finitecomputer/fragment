// cell/shell/launcher.js's Knowledge (FIN-238, decision 6: the launcher
// searches across brains): what its question asks, as `fragment search
// --all` does, and where a hit opens.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { knowledgeBatches, knowledgeIn, knownAt, knownOf, mergeKnowledgeAnswers, queryKnowledge } from "../shell/launcher.js";

const row = (name, kind, archived = false, extra = {}) => ({ name, kind, ...(archived ? { archived } : {}), ...extra });

test("the question asks unarchived brains and Session Archives plus owned archived Session Archives, never archived brains nor shared archived archives", () => {
  const list = [
    row("todo--a1b2", "app"),
    row("product--c3d4", "brain"),
    row("talk--e5f6", "chat"),
    row("old--g7h8", "brain", true, { role: "owner" }),
    row("archive--j2k3", "sessions"),
    row("archive-old--q1w2", "sessions", true, { role: "owner" }),
    row("archive-shared-old--z9x8", "sessions", true, { role: "viewer" }),
    row("me--m4n5", "agent"),
    row("sales--p6q7", "brain"),
  ];
  assert.deepEqual(knowledgeIn(list), ["product--c3d4", "archive--j2k3", "archive-old--q1w2", "sales--p6q7"]);
  assert.deepEqual(knowledgeIn([row("todo--a1b2", "app")]), []);
});

test("keeps all eligible destinations past 32 and batches them into <= 32-sized requests (proto's search::IN_MAX)", () => {
  const list = Array.from({ length: 40 }, (_, i) => row(`b${String(i).padStart(2, "0")}--k3x9`, "brain"));
  const asked = knowledgeIn(list);
  assert.equal(asked.length, 40);
  assert.equal(asked[0], "b00--k3x9");
  assert.equal(asked.at(-1), "b39--k3x9");
  const batches = knowledgeBatches(asked);
  assert.deepEqual(batches.map((b) => b.length), [32, 8]);
  assert.equal(batches[0][0], "b00--k3x9");
  assert.equal(batches[0].at(-1), "b31--k3x9");
  assert.equal(batches[1][0], "b32--k3x9");
  assert.equal(batches[1].at(-1), "b39--k3x9");
});

test("a brain's page opens in the desktop at that page; an archive's conversation in its reader", () => {
  assert.deepEqual(knownAt({ source: "wiki/sso/requirements.md" }, "brain"), { app: "/#/wiki%2Fsso%2Frequirements.md" });
  assert.deepEqual(knownAt({ source: "notes/a b&c.md" }, "brain"), { app: "/#/notes%2Fa%20b%26c.md" });
  assert.deepEqual(knownAt({ source: "sessions/hermes-20260930_101500_rb12cd.json" }, "sessions"), { chat: "/?s=hermes-20260930_101500_rb12cd" });
  // a source of the archive that is no conversation: its list
  assert.deepEqual(knownAt({ source: "index/chat.json" }, "sessions"), { chat: "/" });
});

// Alex on #885: the answer comes (200) though a fragment of it failed; that
// is said, never taken for nothing found.
const asked = (name, state, message) => ({ name, state, ...(message ? { message } : {}) });
const hit = (fragment) => ({ fragment, source: "wiki/a.md", title: "A", snippet: "a" });

test("every fragment failed: no hits, each named as not searched", () => {
  const k = knownOf({ results: [], fragments: [asked("product--c3d4", "failed", "the index did not answer"), asked("sales--p6q7", "failed", "refused")], semantic: "on" });
  assert.deepEqual(k, { hits: [], unsearched: [{ name: "product--c3d4", message: "the index did not answer" }, { name: "sales--p6q7", message: "refused" }], unindexed: [] });
});

test("some failed, some answered: the hits, and the failed ones named beside them", () => {
  const k = knownOf({ results: [hit("product--c3d4")], fragments: [asked("product--c3d4", "searched"), asked("sales--p6q7", "failed")], semantic: "on" });
  assert.deepEqual(k.hits.map((h) => h.fragment), ["product--c3d4"]);
  assert.deepEqual(k.unsearched, [{ name: "sales--p6q7", message: "" }]);
});

test("all searched, nothing found, or no index yet: no failure to say, the not indexed named apart (and a fragment gone since is none either)", () => {
  assert.deepEqual(knownOf({ results: [], fragments: [asked("product--c3d4", "searched"), asked("archive--j2k3", "no_index"), asked("gone--x2y3", "missing"), asked("theirs--z4a5", "denied")], semantic: "on" }), { hits: [], unsearched: [], unindexed: ["archive--j2k3"] });
  assert.deepEqual(knownOf({}), { hits: [], unsearched: [], unindexed: [] });
});

// The Session Archive's rehearsal: one conversation showed three times, once a turn.
test("a page's matches are one row: its best (the first the merge ranked) with how many more, five pages shown", () => {
  const at = (fragment, source, snippet) => ({ fragment, source, title: source, snippet });
  const results = [
    at("archive--j2k3", "sessions/garden.json", "best turn"),
    at("product--c3d4", "wiki/a.md", "a"),
    at("archive--j2k3", "sessions/garden.json", "second turn"),
    at("product--c3d4", "wiki/b.md", "b"),
    at("archive--j2k3", "sessions/garden.json", "third turn"),
    // the same path in another fragment is another page
    at("sales--p6q7", "wiki/a.md", "sales a"),
    at("product--c3d4", "wiki/c.md", "c"),
    at("product--c3d4", "wiki/d.md", "d"),
  ];
  const k = knownOf({ results, fragments: [] });
  assert.deepEqual(k.hits.map((h) => [h.fragment, h.source, h.snippet, h.more]), [
    ["archive--j2k3", "sessions/garden.json", "best turn", 2],
    ["product--c3d4", "wiki/a.md", "a", 0],
    ["product--c3d4", "wiki/b.md", "b", 0],
    ["sales--p6q7", "wiki/a.md", "sales a", 0],
    ["product--c3d4", "wiki/c.md", "c", 0],
  ]);
  assert.equal(knownOf({ results }, 2).hits.length, 2);
});

test("queryKnowledge batches 33+ active Session Archives and surfaces a hit found only in the second batch", async () => {
  const shards = Array.from({ length: 33 }, (_, i) => row(`sessions-${i + 1}--k3x9`, "sessions", false, { role: "owner" }));
  const names = knowledgeIn(shards);
  assert.equal(names.length, 33);
  assert.equal(names[32], "sessions-33--k3x9");

  const calls = [];
  const api = async (method, path, body) => {
    calls.push({ method, path, in: body.in, q: body.q, limit: body.limit });
    if (body.in.includes("sessions-33--k3x9")) {
      return {
        results: [
          {
            fragment: "sessions-33--k3x9",
            rank: 1,
            source: "sessions/fragment-deep-archive--a1b2.json",
            title: "Deep archive chat",
            snippet: "Found only on shard 33",
            score: 0.032,
            semantic: { rank: 1, cosine: 0.91 },
          },
        ],
        fragments: body.in.map((name) => ({ name, state: "searched" })),
        semantic: "on",
      };
    }
    return {
      results: [],
      fragments: body.in.map((name) => ({ name, state: "searched" })),
      semantic: "on",
    };
  };

  const result = await queryKnowledge(api, "shard 33 needle", names);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].in.length, 32);
  assert.equal(calls[1].in.length, 1);
  assert.deepEqual(calls[1].in, ["sessions-33--k3x9"]);
  assert.deepEqual(result.unsearched, []);
  assert.equal(result.hits.length, 1);
  assert.equal(result.hits[0].fragment, "sessions-33--k3x9");
  assert.equal(result.hits[0].snippet, "Found only on shard 33");
  assert.deepEqual(knownAt(result.hits[0], "sessions"), { chat: "/?s=fragment-deep-archive--a1b2" });
});

test("queryKnowledge searches owned archived Session Archive shards and surfaces hits inside them", async () => {
  const list = [
    row("product--c3d4", "brain", false, { role: "owner" }),
    row("old-brain--d4e5", "brain", true, { role: "owner" }),
    row("sessions--a1b2", "sessions", true, { role: "owner" }),
    row("sessions-2--b2c3", "sessions", false, { role: "owner" }),
    row("someone-elses--e5f6", "sessions", true, { role: "viewer" }),
  ];
  const names = knowledgeIn(list);
  assert.deepEqual(names, ["product--c3d4", "sessions--a1b2", "sessions-2--b2c3"]);

  const seenIn = [];
  const api = async (_method, _path, body) => {
    seenIn.push(...body.in);
    return {
      results: [
        {
          fragment: "sessions--a1b2",
          rank: 1,
          source: "sessions/fragment-launch--f7g8.json",
          title: "Archived launch discussion",
          snippet: "Translation arrives Thursday night.",
          score: 0.031,
        },
      ],
      fragments: body.in.map((name) => ({ name, state: "searched" })),
      semantic: "on",
    };
  };

  const result = await queryKnowledge(api, "translation arrives Thursday", names);
  assert.ok(seenIn.includes("sessions--a1b2"), "owned archived shard must be queried");
  assert.ok(!seenIn.includes("old-brain--d4e5"), "archived brain stays excluded");
  assert.ok(!seenIn.includes("someone-elses--e5f6"), "non-owned archived shard stays excluded");
  assert.equal(result.hits.length, 1);
  assert.equal(result.hits[0].fragment, "sessions--a1b2");
  assert.deepEqual(knownAt(result.hits[0], "sessions"), { chat: "/?s=fragment-launch--f7g8" });
});

test("mergeKnowledgeAnswers ranks stronger batch-2 hits first and queryKnowledge surfaces partial batch failures without dropping hits", async () => {
  const merged = mergeKnowledgeAnswers([
    {
      results: [{ fragment: "sessions-1--k3x9", source: "sessions/a.json", rank: 1, score: 1 / 61, semantic: { rank: 1, cosine: 0.31 }, snippet: "weak" }],
      fragments: [{ name: "sessions-1--k3x9", state: "searched" }],
    },
    {
      results: [{ fragment: "sessions-33--k3x9", source: "sessions/b.json", rank: 1, score: 1 / 61, semantic: { rank: 1, cosine: 0.92 }, snippet: "strong" }],
      fragments: [{ name: "sessions-33--k3x9", state: "searched" }],
    },
  ]);
  assert.deepEqual(merged.results.map((r) => r.fragment), ["sessions-33--k3x9", "sessions-1--k3x9"]);

  const shards = Array.from({ length: 33 }, (_, i) => `sessions-${i + 1}--k3x9`);
  const partial = await queryKnowledge(
    async (_m, _p, body) => {
      if (body.in.includes("sessions-33--k3x9")) throw new Error("shard 33 timeout");
      return {
        results: [{ fragment: "sessions-1--k3x9", source: "sessions/a.json", title: "A", snippet: "ok", score: 0.02 }],
        fragments: body.in.map((name) => ({ name, state: "searched" })),
      };
    },
    "needle",
    shards,
  );
  assert.deepEqual(partial.hits.map((h) => h.fragment), ["sessions-1--k3x9"]);
  assert.deepEqual(partial.unsearched, [{ name: "sessions-33--k3x9", message: "shard 33 timeout" }]);

  const allFailed = await queryKnowledge(
    async () => {
      throw new Error("network down");
    },
    "needle",
    shards,
  );
  assert.deepEqual(allFailed, { failed: "network down" });
});
