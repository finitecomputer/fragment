// cell/shell/session-archive.js & history-page.js: sharded archive merge,
// search partial-failure surfacing, archived-archive visibility, and History
// dedupe/Continue shard routing.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createSessionArchive, foundSessions, mergeArchiveEntries } from "../shell/session-archive.js";
import { historyRows } from "../shell/history-page.js";

function installDomStubs() {
  globalThis.document = { hidden: false, addEventListener() {} };
  globalThis.addEventListener = () => {};
}

test("each conversation once, best first, its key from its file and its best snippet", () => {
  const results = [
    { rank: 1, source: "sessions/hermes-beans.json", section: "t2", snippet: "in spring" },
    { rank: 2, source: "sessions/finitechat-trip.json", section: "t1", snippet: "flights" },
    { rank: 3, source: "sessions/hermes-beans.json", section: "t1", snippet: "plant beans?" },
  ];
  assert.deepEqual(foundSessions(results), [{ key: "hermes-beans", snippet: "in spring" }, { key: "finitechat-trip", snippet: "flights" }]);
});

test("a result of any other source is left out; none, nothing", () => {
  const results = [
    { source: "index/chat.json", snippet: "x" },
    { source: "sessions/a/b.json", snippet: "x" },
    { source: "sessions/.json", snippet: "x" },
    { source: "media/abc.png", snippet: "x" },
    { snippet: "no source" },
    { source: "sessions/kept.json" },
  ];
  assert.deepEqual(foundSessions(results), [{ key: "kept", snippet: "" }]);
  assert.deepEqual(foundSessions(undefined), []);
  assert.deepEqual(foundSessions([]), []);
});

test("mergeArchiveEntries merges multiple shards newest-first, keeping newest copy per key and tagging _archive", () => {
  const merged = mergeArchiveEntries([
    {
      name: "sessions--a1b2",
      sessions: [
        { key: "fragment-chat1", title: "Old chat", ended_at: "2026-10-01T10:00:00.000Z" },
        { key: "fragment-chat2", title: "Moved chat (older)", ended_at: "2026-10-05T10:00:00.000Z" },
      ],
    },
    {
      name: "sessions-2--c3d4",
      sessions: [
        { key: "fragment-chat2", title: "Moved chat (newer)", ended_at: "2026-11-01T10:00:00.000Z" },
        { key: "fragment-chat3", title: "Newest chat", ended_at: "2026-12-01T10:00:00.000Z" },
      ],
    },
  ]);
  assert.deepEqual(merged.map((e) => [e.key, e.title, e._archive]), [
    ["fragment-chat3", "Newest chat", "sessions-2--c3d4"],
    ["fragment-chat2", "Moved chat (newer)", "sessions-2--c3d4"],
    ["fragment-chat1", "Old chat", "sessions--a1b2"],
  ]);
});

test("historyRows deduplicates against visible live chats without hiding archive-only search hits or Imported filter", () => {
  const chats = [{ name: "launch--a1b2", title: "Launch plan", at: Date.parse("2026-11-02T00:00:00.000Z"), archived: false, preview: "Friday" }];
  const entries = [
    { key: "fragment-launch--a1b2", title: "Launch plan", ended_at: "2026-11-01T00:00:00.000Z", _archive: "sessions-2--c3d4" },
    { key: "fragment-gone--e5f6", title: "Old removed chat", ended_at: "2026-10-01T00:00:00.000Z", _archive: "sessions-2--c3d4" },
  ];
  // Default view: live chat row is shown, so duplicate archive snapshot is hidden.
  const allRows = historyRows({ chats, entries });
  assert.deepEqual(allRows.map((r) => r.key), ["chat:launch--a1b2", "imported:fragment-gone--e5f6"]);
  // Archive-only search match (pruned from live channel): live chat didn't match, so archive match stays visible.
  const searchRows = historyRows({
    chats,
    entries,
    q: "ancient",
    found: new Map(),
    foundImported: new Map([["fragment-launch--a1b2", "ancient archived snippet"]]),
  });
  assert.deepEqual(searchRows.map((r) => r.key), ["imported:fragment-launch--a1b2"]);
  // Imported filter: archive snapshots remain visible.
  const importedRows = historyRows({ chats, entries, filter: "imported" });
  assert.deepEqual(importedRows.map((r) => r.key), ["imported:fragment-launch--a1b2", "imported:fragment-gone--e5f6"]);
});

test("createSessionArchive keeps archived Session Archives visible and surfaces failed shards on search", async () => {
  installDomStubs();
  const fragments = [
    { name: "sessions--a1b2", kind: "sessions", archived: true },
    { name: "sessions-2--c3d4", kind: "sessions", archived: false },
  ];
  const calls = [];
  const archive = createSessionArchive({
    api: async (method, path, body) => {
      calls.push([method, path, body]);
      if (method === "GET" && path.includes("sessions--a1b2")) return { sessions: [{ key: "k1", title: "One", ended_at: "2026-10-01T00:00:00.000Z" }] };
      if (method === "GET" && path.includes("sessions-2--c3d4")) return { sessions: [{ key: "k2", title: "Two", ended_at: "2026-11-01T00:00:00.000Z" }] };
      if (method === "POST" && path === "/api/search") {
        return {
          results: [],
          fragments: [
            { name: "sessions--a1b2", state: "searched" },
            { name: "sessions-2--c3d4", state: "failed", message: "index unavailable" },
          ],
        };
      }
      throw new Error(`unexpected ${method} ${path}`);
    },
    ui: { renderHeading() {} },
    data: { allFragments: () => fragments, own: () => true, seg: (s) => encodeURIComponent(s) },
    selection: { getFrame: () => null },
    navigation: { openChat() {}, leaveSidebar() {} },
    continuing: { ask() {} },
    store: null,
    changed() {},
  });
  await archive.load(true);
  assert.deepEqual(archive.archives(), ["sessions--a1b2", "sessions-2--c3d4"]);
  assert.deepEqual(archive.entries().map((e) => [e.key, e._archive]), [
    ["k2", "sessions-2--c3d4"],
    ["k1", "sessions--a1b2"],
  ]);
  await assert.rejects(() => archive.search("needle"), /index unavailable/);
});
