// cell/shell/admin-glance.js: the glance's trouble rows in words. A failed
// save whose reason the glance read says it, after a short label when its
// words are of one of a few kinds, and when; a reason of no known kind
// stands alone; another kind of trouble, or a failed save with no reason
// read (an older cell, or its lines past those read), says only its kind.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { ago, isWaitingMove, loadWaitingMoves, troubleWhat, waitingMoves, waitingMovesView, waitingMoveStatus } from "../shell/admin-glance.js";

const AT = Date.UTC(2026, 10, 18, 14, 2);
const when = (ms) => new Date(ms).toISOString().slice(0, 16).replace("T", " ");
const failed = (text) => ({ computer: "computer:17c33cdf88c6d1d8f58b7a0f", kind: "saves_failing", lines: 3, npub: null, email: null, why: { at: AT, text } });

test("a failed save's reason of a known kind: its label, when, then the reason as read", () => {
  const cases = [
    ["backup '/data': No space left on device (os error 28)", "disk full"],
    ["the backup of /data: no answer within 727000 ms", "timed out"],
    ["its container is not running", "container gone"],
    ["start 4 is not the running one", "container gone"],
    ["backup '/data': part upload failed with status 500", "upload failed"],
  ];
  for (const [text, label] of cases) {
    assert.deepEqual(troubleWhat(failed(text), when), { what: "a save failed", why: `${label} · 2026-11-18 14:02 · ${text}` });
  }
});

test("a reason of no known kind stands alone, after when", () => {
  assert.deepEqual(troubleWhat(failed("backup …: Permission denied (os error 13)"), when), {
    what: "a save failed",
    why: "2026-11-18 14:02 · backup …: Permission denied (os error 13)",
  });
});

test("no reason read, or another kind: its kind alone", () => {
  const { why: _, ...unread } = failed("x");
  assert.deepEqual(troubleWhat(unread, when), { what: "a save failed", why: null });
  assert.deepEqual(troubleWhat({ ...unread, kind: "wont_wake" }, when), { what: "won't wake", why: null });
  assert.deepEqual(troubleWhat({ ...unread, kind: "disk_filling" }, when), { what: "disk nearly full", why: null });
  // a kind a newer cell names, as it is
  assert.deepEqual(troubleWhat({ ...unread, kind: "something_new" }, when), { what: "something_new", why: null });
});

test("how old the logs' numbers are: just now under a minute, then minutes, then hours; a clock behind is just now", () => {
  const now = AT;
  const cases = [
    [now, "just now"],
    [now - 59_999, "just now"],
    [now - 60_000, "a minute ago"],
    [now - 2 * 60_000, "2 minutes ago"],
    [now - 59 * 60_000 - 59_999, "59 minutes ago"],
    [now - 3_600_000, "an hour ago"],
    [now - 3 * 3_600_000, "3 hours ago"],
    [now + 5_000, "just now"],
  ];
  for (const [at, said] of cases) assert.equal(ago(at, now), said, `${now - at} ms`);
});

test("waiting moves: retiring without a command and held, oldest first", () => {
  const input = [
    { old: "p_newer", state: "retiring", command: null, since_ms: AT + 60_000 },
    { old: "p_busy", state: "retiring", command: "p_busy:1:retire_migrated", since_ms: AT - 60_000 },
    { old: "p_held", state: "held", reason: "import_timed_out", since_ms: AT - 120_000 },
    { old: "p_tie_b", state: "retiring", command: null, since_ms: AT },
    { old: "p_tie_a", state: "held", reason: null, since_ms: AT },
    { old: "p_listed", state: "listed", command: null, since_ms: AT - 200_000 },
    { old: "p_moved", state: "moved", command: null, since_ms: AT - 300_000 },
    { old: "p_withdrawn", state: "withdrawn", why: "skip", since_ms: AT - 400_000 },
  ];
  assert.equal(isWaitingMove(null), false);
  const out = waitingMoves(input);
  assert.deepEqual(
    out.map((m) => [m.old, waitingMoveStatus(m)]),
    [
      ["p_held", "held (import_timed_out)"],
      ["p_tie_a", "held"],
      ["p_tie_b", "waiting for retire"],
      ["p_newer", "waiting for retire"],
    ],
  );
});

const jsonRes = (status, body) => ({
  ok: status >= 200 && status < 300,
  status,
  json: async () => body,
});

test("waiting moves section hides only when migrations are disabled or a complete read is empty", async () => {
  const disabled = waitingMovesView(await loadWaitingMoves(async () => jsonRes(404, {})));
  assert.deepEqual(disabled, { showSection: false, showTable: false, note: "", moves: [] });

  const empty = waitingMovesView(
    await loadWaitingMoves(async () => jsonRes(200, { moves: [{ old: "p_done", state: "moved", since_ms: AT }], next: null })),
  );
  assert.deepEqual(empty, { showSection: false, showTable: false, note: "", moves: [] });
});

test("waiting moves later-page 503 keeps section visible with partial rows, then a healthy refresh recovers", async () => {
  const held = { old: "p_held", state: "held", reason: "import_timed_out", since_ms: AT - 60_000 };
  const retiring = { old: "p_retire", state: "retiring", command: null, since_ms: AT };

  // First refresh: page 1 has a held move, page 2 fails with 503.
  const failed = waitingMovesView(
    await loadWaitingMoves(async (after) => {
      if (!after) return jsonRes(200, { moves: [held], next: "p_held" });
      return jsonRes(503, { message: "migrations unavailable" });
    }),
  );
  assert.equal(failed.showSection, true);
  assert.equal(failed.showTable, true);
  assert.match(failed.note, /incomplete.*migrations unavailable/);
  assert.deepEqual(failed.moves.map((m) => m.old), ["p_held"]);

  // Second refresh: both pages succeed; warning clears and every waiting move shows.
  const recovered = waitingMovesView(
    await loadWaitingMoves(async (after) => {
      if (!after) return jsonRes(200, { moves: [held], next: "p_held" });
      return jsonRes(200, { moves: [retiring], next: null });
    }),
  );
  assert.equal(recovered.showSection, true);
  assert.equal(recovered.showTable, true);
  assert.equal(recovered.note, "");
  assert.deepEqual(recovered.moves.map((m) => m.old), ["p_held", "p_retire"]);

  // Third refresh: once all moves are handled, section hides cleanly.
  const cleared = waitingMovesView(
    await loadWaitingMoves(async () => jsonRes(200, { moves: [], next: null })),
  );
  assert.deepEqual(cleared, { showSection: false, showTable: false, note: "", moves: [] });
});

test("waiting moves page-1 failure, mid-pagination 404, and page cap never masquerade as empty", async () => {
  const netFail = waitingMovesView(
    await loadWaitingMoves(async () => {
      throw new Error("network down");
    }),
  );
  assert.equal(netFail.showSection, true);
  assert.equal(netFail.showTable, false);
  assert.match(netFail.note, /couldn't be read.*network down/);

  const mid404 = waitingMovesView(
    await loadWaitingMoves(async (after) => {
      if (!after) return jsonRes(200, { moves: [], next: "cursor1" });
      return jsonRes(404, {});
    }),
  );
  assert.equal(mid404.showSection, true);
  assert.equal(mid404.showTable, false);
  assert.match(mid404.note, /incomplete.*404/);

  const capped = waitingMovesView(
    await loadWaitingMoves(
      async (after) => {
        const page = after ? Number(after) : 1;
        return jsonRes(200, {
          moves: [{ old: `p_${page}`, state: "retiring", command: null, since_ms: AT + page }],
          next: String(page + 1),
        });
      },
      { maxPages: 2 },
    ),
  );
  assert.equal(capped.showSection, true);
  assert.equal(capped.showTable, true);
  assert.match(capped.note, /incomplete.*2 pages/);
  assert.deepEqual(capped.moves.map((m) => m.old), ["p_1", "p_2"]);
});
