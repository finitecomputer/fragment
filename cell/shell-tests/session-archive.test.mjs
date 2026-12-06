// cell/shell/session-archive.js's search: its archive's search results as
// the conversations History lists, by key, best first.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { foundSessions, mergeArchiveEntries } from "../shell/session-archive.js";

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
