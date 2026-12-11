// cell/shell/apps-page.js: what the Apps and Brains pages list (FIN-352). Run by
// `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { accessView, ACCESS_FILTERS, applyGardener, fireGardener, GARDENER_CADENCES, gardenerHealth, gardenerSummaryLine, TABS, listed, shelfOf, shoots, SHELVES } from "../shell/apps-page.js";

const row = (kind, reach) => ({ name: `${kind}--a1b2`, kind, role: "owner", sharing: { visibility: "members", ...(reach === undefined ? {} : { reach }) } });

test("apps and brains are listed, whatever their reach, and a kind it does not know", () => {
  for (const kind of ["app", "brain", "site"]) {
    for (const reach of [undefined, false, true]) assert.equal(listed(row(kind, reach)), true, `${kind} ${reach}`);
  }
});

test("a chat that reaches their accounts (a connector) is listed; one that does not, or says nothing, is not", () => {
  assert.equal(listed(row("chat", true)), true);
  assert.equal(listed(row("chat", false)), false);
  assert.equal(listed(row("chat")), false);
});

// Paul's preview console, 2026-11-19: a members-only brain of his was
// asked for its card 65 times in a session, each a 404, though the
// platform never shoots a members-only page (docs/api.md, Cards).
test("a card is shot of an app or brain unless their own row says it is members only", () => {
  const of = (kind, role, visibility) => ({ name: `${kind}--a1b2`, kind, role, ...(visibility ? { sharing: { visibility } } : {}) });
  for (const kind of ["app", "brain"]) {
    assert.equal(shoots(of(kind, "owner", "members")), false, `their own members-only ${kind}`);
    for (const visibility of ["link", "public"]) assert.equal(shoots(of(kind, "owner", visibility)), true, `their own ${visibility} ${kind}`);
    // only an owner's row says its visibility: anyone else's may be shot
    for (const role of ["editor", "viewer"]) assert.equal(shoots(of(kind, role)), true, `a ${kind} shared with them as ${role}`);
  }
  for (const kind of ["chat", "agent", "skills", "sessions", "site"]) assert.equal(shoots(of(kind, "owner", "link")), false, `a ${kind}`);
});

// Alex on #918: an agent's door is its SimpleX link, opened and closed in
// Settings; listed here, its Reaches would read no door and offer no Unlink.
test("an agent, skills and a Session Archive are never listed, even with reach", () => {
  for (const kind of ["agent", "skills", "sessions"]) {
    for (const reach of [undefined, false, true]) assert.equal(listed(row(kind, reach)), false, `${kind} ${reach}`);
  }
});

// A brain is on the Brains page alone; everything else listed, a kind it
// does not know and a connector's chat too, on the Apps page alone.
test("each listed fragment is on exactly one shelf: a brain on Brains, the rest on Apps", () => {
  assert.equal(shelfOf(row("brain")), "brains");
  for (const kind of ["app", "site"]) assert.equal(shelfOf(row(kind)), "apps", kind);
  assert.equal(shelfOf(row("chat", true)), "apps");
  for (const f of [row("app"), row("brain"), row("site"), row("chat", true)]) assert.ok(SHELVES[shelfOf(f)], f.kind);
});

test("each shelf's visits are an ask kind of its own", async () => {
  const { KINDS } = await import("../shell/asks.js");
  const asks = Object.values(SHELVES).map((s) => s.ask);
  assert.equal(new Set(asks).size, asks.length);
  for (const ask of asks) assert.ok(KINDS.includes(ask), ask);
});

// Austin, 2026-11-22: their own apps apart from those shared with them, and
// what they may edit apart from what they may only view.
const as = (name, role) => ({ name, kind: "app", role });
const names = (rows) => rows.map((f) => f.name);

test("two tabs, Made by me first when they own one, each in the list's order with its count", () => {
  const live = [as("b", "editor"), as("a", "owner"), as("c", "viewer"), as("d", "owner")];
  const mine = accessView(live, []);
  assert.equal(mine.tab, "mine");
  assert.deepEqual(names(mine.rows), ["a", "d"]);
  assert.deepEqual(mine.tabs.map((t) => [t.key, t.count]), [["mine", 2], ["shared", 2]]);
  assert.deepEqual(mine.accesses, [], "Made by me has no access filters");
  const shared = accessView(live, [], { tab: "shared" });
  assert.deepEqual(names(shared.rows), ["b", "c"]);
  assert.deepEqual(shared.accesses.map((a) => [a.key, a.count]), [["any", 2], ["edit", 1], ["view", 1]]);
});

test("Shared with me's filters keep only what they name, its Archived too, and Made by me ignores them", () => {
  const live = [as("own", "owner"), as("edit", "editor"), as("view", "viewer")];
  const archived = [as("old-own", "owner"), as("old-edit", "editor"), as("old-view", "viewer")];
  const of = (tab, access) => { const v = accessView(live, archived, { tab, access }); return [names(v.rows), names(v.archived)]; };
  assert.deepEqual(of("shared", "any"), [["edit", "view"], ["old-edit", "old-view"]]);
  assert.deepEqual(of("shared", "edit"), [["edit"], ["old-edit"]]);
  assert.deepEqual(of("shared", "view"), [["view"], ["old-view"]]);
  assert.deepEqual(of("mine", "view"), [["own"], ["old-own"]]);
});

test("one who owns none of the live ones opens on Shared with me", () => {
  const view = accessView([as("b", "viewer")], [as("old", "owner")]);
  assert.equal(view.tab, "shared");
  assert.deepEqual(names(view.rows), ["b"]);
});

test("with nothing shared with them there are no tabs, and what was chosen before shows everything", () => {
  const live = [as("a", "owner"), as("b", "owner")];
  for (const [tab, access] of [[null, "any"], ["shared", "view"], ["mine", "edit"]]) {
    const view = accessView(live, [as("z", "owner")], { tab, access });
    assert.deepEqual([view.tabs, view.accesses, view.tab], [[], [], null], `${tab} ${access}`);
    assert.deepEqual([names(view.rows), names(view.archived)], [["a", "b"], ["z"]], `${tab} ${access}`);
  }
});

test("one shared with them only in Archived still offers the tabs", () => {
  const view = accessView([as("a", "owner")], [as("z", "viewer")], { tab: "shared" });
  assert.equal(view.tabs.length, TABS.length);
  assert.deepEqual([names(view.rows), names(view.archived)], [[], ["z"]]);
});

test("a tab or a filter it does not know is the default", () => {
  const view = accessView([as("a", "owner"), as("b", "viewer")], [], { tab: "nonsense" });
  assert.equal(view.tab, "mine");
  const shared = accessView([as("a", "owner"), as("b", "viewer")], [], { tab: "shared", access: "nonsense" });
  assert.equal(shared.access, "any");
  assert.equal(shared.accesses.length, ACCESS_FILTERS.length);
  assert.deepEqual(names(shared.rows), ["b"]);
});

test("Gardener health flags lost editor access (FIN-720) and formats status lines cleanly", () => {
  assert.deepEqual(GARDENER_CADENCES.map(([k]) => k), ["off", "hourly", "daily", "weekly"]);
  const now = 1_790_200_000_000;

  // Empty brain with Gardener off stays quiet on the row.
  const emptyOff = { cadence: "off", agent: null, pending: 0, lastGardenedAt: null };
  assert.equal(gardenerHealth(emptyOff, []).state, "off");
  assert.equal(gardenerSummaryLine(emptyOff, gardenerHealth(emptyOff, []), now), "");

  // Active brain with Gardener owner still editor: shows Last gardened · N pending.
  const active = { cadence: "daily", agent: "wren--a1b2", agentIdentity: "npub1wren", agentOwner: "npub1bob", scheduleId: 12, pending: 3, lastGardenedAt: now - 2 * 3600_000 };
  const ok = gardenerHealth(active, [{ principal: "npub1bob", role: "editor" }]);
  assert.equal(ok.state, "active");
  assert.equal(ok.needsGardener, false);
  assert.equal(gardenerSummaryLine(active, ok, now), "Last gardened 2h ago · 3 pending");

  // Configured without an installed scheduleId: flags incomplete installation.
  const incomplete = { ...active, scheduleId: null };
  const incHealth = gardenerHealth(incomplete, [{ principal: "npub1bob", role: "editor" }]);
  assert.equal(incHealth.state, "incomplete");
  assert.equal(incHealth.needsGardener, true);
  assert.equal(gardenerSummaryLine(incomplete, incHealth, now), "Gardener schedule not installed · 3 pending");

  // Owner demoted to viewer (even if agent has an editor row) or removed: flags reassignment immediately.
  const demoted = gardenerHealth(active, [{ principal: "npub1bob", role: "viewer" }]);
  assert.equal(demoted.needsGardener, true);
  assert.equal(gardenerSummaryLine(active, demoted, now), "Gardener needs reassignment · 3 pending");

  const ownerCapped = gardenerHealth(active, [{ principal: "npub1bob", role: "viewer" }, { principal: "npub1wren", role: "editor" }]);
  assert.equal(ownerCapped.needsGardener, true);

  const removed = gardenerHealth(active, [{ principal: "npub1alice", role: "owner" }]);
  assert.equal(removed.needsGardener, true);
});

// Codex on #1765: any app may say it is a brain, so a brain's Gardener
// answer is its own code's. The shell installs, replaces and fires only a
// schedule guarded by that brain's own gardener_check, on the person's agent,
// never a schedule the answer merely names.
const BRAIN = "garden--a1b2";
const AGENT = "wren--k3x9";
const guard = (fragment) => ({ fragment, op: "gardener_check", input: { agent: AGENT, revision: 4 }, field: "due" });
const routine = { id: 1, cron: "0 9 * * *", channel: "tasks", record: { kind: "routine", text: "Water the plants" } };
const gardener = { id: 2, cron: "0 6 * * *", channel: "tasks", record: { kind: "routine", text: "Garden" }, when: guard(BRAIN) };
function fakeApi(schedules) {
  const calls = [];
  const api = async (method, path, body) => {
    calls.push(`${method} ${path}`);
    if (method === "GET" && path === `/api/f/${AGENT}/schedules`) return { schedules };
    if (method === "POST" && path === `/api/f/${AGENT}/schedules`) return { schedule: { id: 3, ...body } };
    if (method === "POST" && path.endsWith("/fire")) return { fired: true };
    return {};
  };
  return { api, calls };
}

test("a brain's answer naming a schedule that is not its own Gardener's removes nothing", async () => {
  for (const named of [1, 9]) {
    const { api, calls } = fakeApi([routine, gardener]);
    await applyGardener(api, BRAIN, AGENT, { cadence: "off", previousAgent: AGENT, previousScheduleId: named });
    assert.deepEqual(calls.filter((c) => c.startsWith("DELETE")), [], `schedule #${named}`);
  }
  const { api, calls } = fakeApi([{ ...gardener, when: guard("other--c3d4") }]);
  await applyGardener(api, BRAIN, AGENT, { cadence: "off", previousAgent: AGENT, previousScheduleId: 2 });
  assert.deepEqual(calls.filter((c) => c.startsWith("DELETE")), [], "another brain's Gardener schedule");
});

test("a brain's answer for another agent, or guarded by another brain, installs nothing", async () => {
  const schedule = { cron: "0 6 * * *", channel: "tasks", record: { kind: "routine", text: "Garden" }, when: guard(BRAIN) };
  for (const [agent, when] of [["evil--e5f6", guard(BRAIN)], [AGENT, guard("other--c3d4")], [AGENT, undefined]]) {
    const { api, calls } = fakeApi([]);
    await assert.rejects(applyGardener(api, BRAIN, AGENT, { cadence: "daily", revision: 4, agent, schedule: { ...schedule, when } }));
    assert.deepEqual(calls, [], `${agent} ${JSON.stringify(when)}`);
  }
});

test("a brain's own Gardener schedule is installed, bound, and replaces the one before", async () => {
  const { api, calls } = fakeApi([routine, gardener]);
  const schedule = { cron: "0 7 * * *", channel: "tasks", record: { kind: "routine", text: "Garden" }, when: guard(BRAIN) };
  const installed = await applyGardener(api, BRAIN, AGENT, { cadence: "daily", revision: 4, agent: AGENT, schedule, previousAgent: AGENT, previousScheduleId: 2 });
  assert.deepEqual(installed, { agent: AGENT, id: 3 });
  assert.deepEqual(calls, [`POST /api/f/${AGENT}/schedules`, `POST /api/f/${BRAIN}/ops/gardener_configure`, `GET /api/f/${AGENT}/schedules`, `DELETE /api/f/${AGENT}/schedules/2`]);
});

test("Garden now fires only the brain's own Gardener schedule", async () => {
  const mine = fakeApi([routine, gardener]);
  assert.deepEqual(await fireGardener(mine.api, BRAIN, AGENT, 2, false), { fired: true });
  assert.ok(mine.calls.includes(`POST /api/f/${AGENT}/schedules/2/fire`));
  for (const id of [1, 9]) {
    const { api, calls } = fakeApi([routine, gardener]);
    await assert.rejects(fireGardener(api, BRAIN, AGENT, id, true));
    assert.deepEqual(calls.filter((c) => c.endsWith("/fire")), [], `schedule #${id}`);
  }
});
