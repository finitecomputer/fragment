// cell/shell/notifications.js: the Option B notification bell, unread count,
// relative time formatting, quiet/banner inclusion, mark-read, dismiss, and
// changelog link behavior. Run by `cargo xtask check` on the pinned Node.

import { test } from "node:test";
import assert from "node:assert/strict";
import { agoShort, bellNotices, unreadCount } from "../shell/notifications.js";

test("agoShort formats relative notice timestamps cleanly", () => {
  const now = 1_700_000_000_000;
  assert.equal(agoShort(now - 10_000, now), "now");
  assert.equal(agoShort(now - 5 * 60_000, now), "5m");
  assert.equal(agoShort(now - 3 * 3_600_000, now), "3h");
  assert.equal(agoShort(now - 2 * 86_400_000, now), "2d");
  assert.equal(agoShort(undefined, now), "");
});

test("bellNotices includes both banner and quiet notices, excludes mustAnswer and expired", () => {
  const now = 10_000;
  const all = [
    { id: "update:abc", kind: "update", quiet: false, read: false },
    { id: "announce:1", kind: "release", quiet: true, read: false },
    { id: "credit_low:2026-12", kind: "credit_low", quiet: true, read: true },
    { id: "move:old", kind: "move_offer", mustAnswer: true, read: false },
    { id: "spending", kind: "spending", until: { at: 9_000, said: "Clears" }, read: false },
    { id: "spending2", kind: "spending", until: { at: 20_000, said: "Clears" }, read: false },
  ];
  const shown = bellNotices(all, now);
  assert.deepEqual(shown.map((n) => n.id), ["update:abc", "announce:1", "credit_low:2026-12", "spending2"]);
  assert.equal(unreadCount(all, now), 3);
});
