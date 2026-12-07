// The glance's trouble rows in words (admin.js): what each kind of
// trouble is, and for a failed save, why, as the glance read its newest
// line (`GET /api/admin/glance`, `why`: the platform's words, short, a
// person's paths left out), with when, and a short label when the words
// are of one of a few kinds.

const TROUBLE = { wont_wake: "won't wake", saves_failing: "a save failed", disk_filling: "disk nearly full" };

// A failed save's kinds, by the words that say each: the disk's own (the
// OS's ENOSPC), the bound on a backup (cell/entry.mjs `Overdue`), its
// container gone (cell/src/computer.rs `hold`, or a start that is no
// longer the running one), an upload to storage (the Sandbox SDK's).
const KINDS = [
  [/no space left|ENOSPC/i, "disk full"],
  [/no answer within/, "timed out"],
  [/container is not running|is not the running one/, "container gone"],
  [/upload/i, "upload failed"],
];

/** What a trouble row says: its kind in words, and for a failed save
 * whose reason was read, that reason after its label and when (`when`
 * formats a time); `why` is null otherwise. */
export function troubleWhat(t, when) {
  const what = TROUBLE[t.kind] || t.kind;
  if (!t.why) return { what, why: null };
  const label = KINDS.find(([words]) => words.test(t.why.text))?.[1];
  return { what, why: [label, when(t.why.at), t.why.text].filter(Boolean).join(" · ") };
}

/** How old the logs' numbers are, in words: `at`, when they were read,
 * against `now`, both the glance's own clock's (its `logs.at` and `at`,
 * never the browser's). The admin keeps a read for two minutes
 * (fragment_core::glance::LOGS_FRESH_MS), and longer only when a newer
 * read fails. */
export function ago(at, now) {
  const minutes = Math.floor(Math.max(0, now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return minutes === 1 ? "a minute ago" : `${minutes} minutes ago`;
  const hours = Math.floor(minutes / 60);
  return hours === 1 ? "an hour ago" : `${hours} hours ago`;
}

/** Whether a finite.computer move waits on staff (FIN-1136): a finished
 * import waiting for staff's retire (`retiring` with no command), or a
 * `held` move. */
export function isWaitingMove(m) {
  if (!m) return false;
  return m.state === "held" || (m.state === "retiring" && !m.command);
}

/** Moves waiting on staff, oldest first by `since_ms` (tie-broken by `old`). */
export function waitingMoves(moves) {
  return (moves || [])
    .filter(isWaitingMove)
    .sort((a, b) => (a.since_ms ?? Number.MAX_SAFE_INTEGER) - (b.since_ms ?? Number.MAX_SAFE_INTEGER) || String(a.old || "").localeCompare(String(b.old || "")));
}

/** Plain words for what a waiting move waits on. */
export function waitingMoveStatus(m) {
  if (m.state === "retiring") return "waiting for retire";
  if (m.state === "held") return m.reason ? `held (${m.reason})` : "held";
  return m.state || "";
}

export const MOVES_PAGES_MAX = 100;

/** Load every page of `/api/admin/migrations` and return a tagged state so
 * Glance never mistakes a failed or truncated read for zero waiting moves:
 * - `{ state: "disabled" }`: page 1 returned 404 (migrations disabled here)
 * - `{ state: "ok", moves }`: every page read cleanly
 * - `{ state: "incomplete", moves, partial, why }`: a page failed or the
 *   page cap was reached with a cursor remaining. */
export async function loadWaitingMoves(fetchPage, { maxPages = MOVES_PAGES_MAX } = {}) {
  const all = [];
  let after = "";
  let pagesRead = 0;
  const fail = (why) => ({ state: "incomplete", moves: waitingMoves(all), partial: pagesRead > 0, why });
  for (let i = 0; i < maxPages; i++) {
    let r;
    try {
      r = await fetchPage(after);
    } catch (e) {
      return fail(e?.message || String(e));
    }
    if (r.status === 404 && !after) return { state: "disabled" };
    let v = null;
    try {
      v = await r.json();
    } catch {
      v = null;
    }
    if (!r.ok) return fail(v?.message || `GET /api/admin/migrations: ${r.status}`);
    if (!v || !Array.isArray(v.moves)) return fail("GET /api/admin/migrations: unexpected response");
    all.push(...v.moves);
    pagesRead++;
    if (!v.next) return { state: "ok", moves: waitingMoves(all) };
    after = v.next;
  }
  return fail(`stopped after ${maxPages} pages with more moves unread`);
}

/** Decide what Glance's waiting-moves section shows for a `loadWaitingMoves`
 * result. Hides the section only when migrations are disabled or a complete
 * read found zero waiting moves. */
export function waitingMovesView(result) {
  if (!result || result.state === "disabled") {
    return { showSection: false, showTable: false, note: "", moves: [] };
  }
  if (result.state === "ok") {
    const hasMoves = result.moves.length > 0;
    return { showSection: hasMoves, showTable: hasMoves, note: "", moves: result.moves };
  }
  const prefix = result.partial ? "Waiting moves list is incomplete" : "Waiting moves couldn't be read";
  return {
    showSection: true,
    showTable: result.moves.length > 0,
    note: `${prefix}: ${result.why}`,
    moves: result.moves,
  };
}
