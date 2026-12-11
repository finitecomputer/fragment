// cell/shell/schedules-page.js (Paul, 2026-11-10): every scheduled job of
// the person's own fragments in one list. A row's name (a routine's first
// line, an app cron's job, another record's channel), the soonest first and
// the paused last; the fragments asked; and the page itself: a few read at
// once, a failed one a quiet line while the rest stand, an earlier visit's
// answers dropped, and an empty list one line.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { asked, createSchedulesPage, nextSaid, READS_AT_ONCE, scheduleName, scheduleRows } from "../shell/schedules-page.js";

const routine = (id, text, nextAt, extra = {}) => ({ id, cron: "0 9 * * *", said: "every day at 09:00 UTC", channel: "tasks", record: { kind: "routine", text, chat: "c" }, paused: false, nextAt, ...extra });
const cron = (run, nextAt, extra = {}) => ({ cron: "*/15 * * * *", run, said: "every 15 minutes", paused: false, nextAt, ...extra });

test("a row's name: a routine's first line, cut short; any other record's channel", () => {
  assert.equal(scheduleName(routine(1, "\n  water the plants\nand the beans")), "water the plants");
  assert.equal(scheduleName(routine(1, "x".repeat(200))).length, 80);
  assert.match(scheduleName(routine(1, "x".repeat(200))), /…$/);
  assert.equal(scheduleName(routine(1, "   ")), "tasks", "a routine saying nothing is named by its channel");
  assert.equal(scheduleName({ id: 2, channel: "pings", record: { ping: true } }), "pings");
  assert.equal(scheduleName({ id: 3, channel: "talk", record: "hello" }), "talk");
});

test("every job of every fragment, the soonest first, the paused last; a failed fragment named, and the rest stand", () => {
  const answers = new Map([
    ["maple--a1", { schedules: [routine(1, "water the plants", 300), routine(2, "call mum", 100, { paused: true, nextAt: undefined })], triggers: [] }],
    ["garden--b2", { schedules: [{ id: 7, cron: "0 0 1 1 *", said: "every year on Jan 1 at 00:00 UTC", channel: "pings", record: {}, paused: false, nextAt: 900 }], triggers: [cron("tick", 200), { channel: "inbox", run: "ingest", paused: false }, cron("sweep", undefined, { paused: true })] }],
    ["notes--c3", { failed: true }],
  ]);
  const { rows, failed } = scheduleRows(answers);
  assert.deepEqual(
    rows.map((r) => [r.name, r.fragment, r.said, r.nextAt, r.paused]),
    [
      ["tick", "garden--b2", "every 15 minutes", 200, false],
      ["water the plants", "maple--a1", "every day at 09:00 UTC", 300, false],
      ["pings", "garden--b2", "every year on Jan 1 at 00:00 UTC", 900, false],
      ["sweep", "garden--b2", "every 15 minutes", null, true],
      ["call mum", "maple--a1", "every day at 09:00 UTC", null, true],
    ],
  );
  assert.deepEqual(failed, ["notes--c3"]);
  // a cron trigger the platform says no words for says its cron
  assert.equal(scheduleRows(new Map([["a", { schedules: [], triggers: [{ cron: "1 2 3 4 5", run: "x", paused: false, nextAt: 1 }] }]])).rows[0].said, "1 2 3 4 5");
  assert.deepEqual(scheduleRows(new Map()), { rows: [], failed: [] });
});

test("what is asked: the person's own fragments, but chats, skills and session archives", () => {
  const f = (kind, role = "owner") => ({ name: kind, kind, role });
  assert.deepEqual([f("app"), f("agent"), f("brain"), f("other"), f("chat"), f("skills"), f("sessions"), f("app", "editor"), f("agent", "viewer")].filter(asked).map((x) => x.kind), ["app", "agent", "brain", "other"]);
});

test("a next run in the person's own time: today's its time, another day's its day", () => {
  const now = new Date(2026, 10, 10, 8, 0).getTime();
  assert.match(nextSaid(new Date(2026, 10, 10, 9, 0).getTime(), now), /^Today /);
  const later = nextSaid(new Date(2026, 10, 12, 9, 0).getTime(), now);
  assert.doesNotMatch(later, /Today|2026/);
  assert.match(nextSaid(new Date(2027, 0, 1, 0, 0).getTime(), now), /2027/);
});

// The page itself, its DOM faked as far as it draws.
class Node {
  constructor(tag, cls, text) {
    Object.assign(this, { tag, className: cls ?? "", textContent: text ?? "", children: [], dataset: {}, parentNode: null });
  }
  append(...nodes) {
    for (const n of nodes) {
      n.parentNode = this;
      this.children.push(n);
    }
  }
  replaceChildren(...nodes) {
    this.children = [];
    this.append(...nodes);
  }
}
const walk = (n) => [n, ...n.children.flatMap(walk)];
const settle = () => new Promise((r) => setTimeout(r, 0));

function page(fragments) {
  const calls = [];
  const opened = [];
  const h = {
    api: (method, path) => new Promise((ok, fail) => calls.push({ method, path, ok, fail })),
    el: (tag, cls, text) => new Node(tag, cls, text),
    seg: (s) => s,
    art: () => new Node("span", "app-icon"),
    named: (node, name, make = (t) => t) => ((node.textContent = make(`Title of ${name}`)), node),
    fragments: () => fragments,
    openApp: (name) => opened.push(name),
    leaveSidebar() {},
  };
  const root = new Node("section");
  const p = createSchedulesPage(root, h);
  const rows = () => walk(root).filter((n) => n.className === "schedules-row").map((r) => walk(r).filter((n) => n.className === "label" || n.className === "schedules-fragment" || n.className === "schedules-chip").map((n) => n.textContent));
  const quiet = () => walk(root).filter((n) => n.className === "muted").map((n) => n.textContent);
  const empty = () => walk(root).find((n) => n.className === "muted schedules-empty")?.textContent;
  // answers every read out for `name`
  const answer = (name, schedules, triggers = []) => {
    for (const c of calls.filter((c) => c.path.startsWith(`/api/f/${name}/`) && !c.done)) {
      c.done = true;
      c.ok(c.path.endsWith("/schedules") ? { schedules } : { triggers, paused: [] });
    }
  };
  const fail = (name) => {
    for (const c of calls.filter((c) => c.path.startsWith(`/api/f/${name}/`) && !c.done)) {
      c.done = true;
      c.fail(new Error("asleep"));
    }
  };
  return { p, root, calls, opened, rows, quiet, empty, answer, fail };
}

test("the page: a few fragments read at once, each drawn as it answers; a failed one a quiet line; an earlier visit's answers dropped", async () => {
  const own = (name, kind = "app") => ({ name, kind, role: "owner" });
  const fragments = [own("maple", "agent"), own("garden"), own("notes"), own("todo"), own("brain", "brain"), own("chat-1", "chat"), { name: "theirs", kind: "app", role: "editor" }];
  const t = page(fragments);
  t.p.open();
  // READS_AT_ONCE fragments asked, two reads each; chats and others' not at all
  assert.equal(READS_AT_ONCE, 4);
  assert.deepEqual(t.calls.map((c) => c.path), ["maple", "garden", "notes", "todo"].flatMap((n) => [`/api/f/${n}/schedules`, `/api/f/${n}/triggers`]));
  assert.equal(t.empty(), undefined, "nothing said while reads are out");
  t.answer("garden", [], [cron("tick", 200)]);
  await settle();
  assert.deepEqual(t.rows(), [["tick", "Title of garden"]]);
  // the next is asked as one answers
  assert.ok(t.calls.some((c) => c.path === "/api/f/brain/schedules"));
  t.answer("maple", [routine(1, "water the plants", 100), routine(2, "call mum", undefined, { paused: true })]);
  t.fail("notes");
  t.answer("todo", []);
  t.answer("brain", []);
  await settle();
  assert.deepEqual(t.rows(), [["water the plants", "Title of maple"], ["tick", "Title of garden"], ["call mum", "Paused", "Title of maple"]]);
  assert.deepEqual(t.quiet(), ["Title of notes was not read"]);
  assert.equal(t.empty(), undefined);
  // a row opens its fragment
  walk(t.root).find((n) => n.className === "schedules-row").onclick();
  assert.deepEqual(t.opened, ["maple"]);

  // opened again: read again; the first visit's late answers change nothing
  const again = page([own("slow")]);
  again.p.open();
  again.p.close();
  again.p.open();
  assert.equal(again.calls.length, 4);
  again.calls[0].done = again.calls[1].done = true;
  again.calls[0].ok({ schedules: [routine(9, "stale", 1)] });
  again.calls[1].ok({ triggers: [] });
  await settle();
  assert.deepEqual(again.rows(), []);
  again.answer("slow", []);
  await settle();
  assert.equal(again.empty(), "No schedules");
});

test("a fragment's one read failing holds its place until the other answers: never more than READS_AT_ONCE out", async () => {
  const own = (name) => ({ name, kind: "app", role: "owner" });
  const t = page(["a", "b", "c", "d", "e"].map(own));
  t.p.open();
  const schedules = t.calls.find((c) => c.path === "/api/f/a/schedules");
  schedules.done = true;
  schedules.fail(new Error("asleep"));
  await settle();
  assert.ok(!t.calls.some((c) => c.path.startsWith("/api/f/e/")), "e waits for a's triggers");
  t.answer("a", [], []);
  await settle();
  assert.ok(t.calls.some((c) => c.path === "/api/f/e/schedules"));
  assert.deepEqual(t.quiet(), ["Title of a was not read"]);
});

test("no fragment to ask: one line, at once", () => {
  const t = page([{ name: "c", kind: "chat", role: "owner" }]);
  t.p.open();
  assert.equal(t.calls.length, 0);
  assert.equal(t.empty(), "No schedules");
});

function richPage(fragments, fixedNow, extra = {}) {
  const calls = [];
  const asked = [];
  const chats = [];
  let billingOpened = 0;
  const h = {
    api: (method, path, body) => new Promise((ok, fail) => calls.push({ method, path, body, ok, fail })),
    el: (tag, cls, text) => new Node(tag, cls, text),
    seg: (s) => s,
    art: () => new Node("span", "app-icon"),
    named: (node, name, make = (t) => t) => ((node.textContent = make(`Title of ${name}`)), node),
    titleOf: (name) => `Title of ${name}`,
    fragments: () => fragments,
    openApp() {},
    openChat: (c) => chats.push(c),
    askAgent: (text) => asked.push(text),
    openBilling: () => { billingOpened++; },
    now: () => fixedNow,
    leaveSidebar() {},
    ...extra,
  };
  const root = new Node("section");
  const p = createSchedulesPage(root, h);
  const settlePending = (match, value) => {
    for (const c of calls.filter((c) => !c.done && match(c))) {
      c.done = true;
      c.ok(value);
    }
  };
  const failPending = (match, err) => {
    for (const c of calls.filter((c) => !c.done && match(c))) {
      c.done = true;
      c.fail(err);
    }
  };
  return { p, root, calls, asked, chats, billingOpened: () => billingOpened, settlePending, failPending };
}

test("a week's heading names its days in one range: one month, two months, two years", async () => {
  const heading = async (y, m, d) => {
    const t = richPage([{ name: "ada", kind: "agent", role: "owner" }], new Date(y, m, d, 11, 15).getTime());
    t.p.open();
    t.settlePending((c) => c.path === "/api/f/ada/schedules", { schedules: [] });
    t.settlePending((c) => c.path === "/api/f/ada/triggers", { triggers: [] });
    await settle();
    return walk(t.root).find((n) => n.className === "schedules-range").textContent.replace(/\s+/g, " ");
  };
  assert.equal(await heading(2026, 11, 9), "Dec 7 – 13, 2026");
  assert.equal(await heading(2026, 11, 2), "Nov 30 – Dec 6, 2026");
  assert.equal(await heading(2026, 11, 30), "Dec 28, 2026 – Jan 3, 2027");
});

test("List keeps Calendar's frame: its header, Sources and composer stay; each row in the calendar's words, time and colour; Sources' choices hold", async () => {
  const fixedNow = new Date(2026, 11, 9, 11, 15).getTime();
  const store = new Map([["finite.schedules.tab.v1", "list"]]);
  const prevStorage = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) } });
  try {
    const colours = { ada: "#111111", feeds: "#222222" };
    const t = richPage([{ name: "ada", kind: "agent", role: "owner" }, { name: "feeds", kind: "app", role: "owner" }], fixedNow, { colorOf: (n) => colours[n] });
    t.p.open();
    t.settlePending((c) => c.path === "/api/f/ada/schedules", {
      schedules: [routine(1, "Morning brief", fixedNow + 3600_000, { cron: "30 14 * * *", said: "every day at 14:30 UTC" }), routine(2, "Archive", undefined, { paused: true })],
    });
    t.settlePending((c) => c.path === "/api/f/ada/triggers", { triggers: [] });
    t.settlePending((c) => c.path === "/api/f/feeds/schedules", { schedules: [] });
    t.settlePending((c) => c.path === "/api/f/feeds/triggers", { triggers: [{ cron: "*/5 * * * *", run: "ping", said: "every 5 minutes", paused: false, nextAt: fixedNow + 300_000 }] });
    await settle();
    const all = () => walk(t.root);
    const find = (cls) => all().find((n) => n.className === cls);
    const layout = find("schedules-layout is-list");
    assert.ok(layout, "List is drawn in the page's one frame, marked as List");
    // the same header, Sources and composer as the calendar; only its own controls set aside
    const pane = find("schedules-cal-pane");
    assert.ok(walk(pane).includes(find("schedules-list-pane")), "List sits where the calendar does");
    assert.equal(find("schedules-rail").hidden, false, "Sources stays open beside List");
    assert.ok(find("schedules-ask-input"), "the composer stays");
    assert.equal(find("schedules-cal-main").hidden, true);
    assert.equal(find("schedules-list-sum").textContent, "3 schedules · 1 paused");
    // soonest first, the paused last under its own heading
    const rows = () => all().filter((n) => n.className === "schedules-row").map((r) => walk(r).find((n) => n.className === "label").textContent);
    assert.deepEqual(rows(), ["ping", "Morning brief", "Archive"]);
    const list = find("schedules-list");
    assert.deepEqual(list.children.map((n) => n.className === "schedules-list-divider" ? "— Paused —" : walk(n).find((m) => m.className === "label").textContent), ["ping", "Morning brief", "— Paused —", "Archive"]);
    // the calendar's words in the person's own time, not the server's UTC, and its colour
    const brief = list.children.find((n) => walk(n).some((m) => m.textContent === "Morning brief"));
    const local = new Date(Date.UTC(2026, 11, 9, 14, 30)).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
    assert.equal(walk(brief).find((n) => n.className === "schedules-said").textContent, `Every day at ${local}`);
    assert.equal(brief.style["--c"], "#111111");
    // Sources' choices hold in List: a fragment unticked, then paused ones hidden
    const tick = (name, on) => {
      const lbl = all().find((n) => n.className === "schedules-rail-check" && walk(n).some((m) => m.textContent === name));
      const cb = lbl.children.find((n) => n.tag === "input");
      cb.checked = on;
      cb.onchange();
    };
    tick("Title of ada", false);
    assert.deepEqual(rows(), ["ping"]);
    tick("Title of ada", true);
    tick("Show paused", false);
    assert.deepEqual(rows(), ["ping", "Morning brief"]);
    assert.ok(!find("schedules-list-divider"));
    // a day pressed in Sources' month opens that day on the calendar
    all().find((n) => n.className.startsWith("schedules-mini-day") && walk(n).some((m) => m.textContent === "17")).onclick();
    assert.equal(store.get("finite.schedules.tab.v1"), "calendar");
    assert.ok(find("schedules-layout"), "the frame stays, now as the calendar");
    assert.equal(find("schedules-list-pane").hidden, true);
  } finally {
    if (prevStorage) Object.defineProperty(globalThis, "localStorage", prevStorage);
    else delete globalThis.localStorage;
  }
});

test("calendar separates Repeating Band (>4/day) from timed pins, never projects before now, and marks recorded failures", async () => {
  // Wed Dec 9 2026 11:15 local
  const fixedNow = new Date(2026, 11, 9, 11, 15).getTime();
  const t = richPage([{ name: "ada", kind: "agent", role: "owner" }, { name: "feeds", kind: "app", role: "owner" }], fixedNow);
  t.p.open();
  t.settlePending((c) => c.path === "/api/f/ada/schedules", {
    schedules: [routine(1, "Morning brief", fixedNow + 3600_000, { cron: "0 15 * * *" })],
  });
  t.settlePending((c) => c.path === "/api/f/ada/triggers", { triggers: [] });
  t.settlePending((c) => c.path === "/api/f/feeds/schedules", { schedules: [] });
  t.settlePending((c) => c.path === "/api/f/feeds/triggers", {
    triggers: [
      { cron: "*/5 * * * *", run: "sync_feeds", said: "every 5 minutes", paused: false, nextAt: fixedNow + 300_000 },
      { channel: "inbox", run: "sync_feeds", paused: false },
    ],
  });
  await settle();
  // Settle background history reads: one failed app run on Tue + one blocked run (must not count as failure)
  const tueFail = new Date(2026, 11, 8, 13, 25).getTime();
  t.settlePending((c) => c.path.includes("/runs?op=sync_feeds&limit="), {
    runs: [
      { id: "r1", via: "cron", trigger: "*/5 * * * *", status: "held", createdAt: tueFail, finishedAt: tueFail + 500, error: "503 upstream" },
      { id: "r2", via: "cron", trigger: "*/5 * * * *", status: "blocked", createdAt: tueFail + 300_000, finishedAt: tueFail + 300_000 },
    ],
  });
  t.settlePending((c) => c.path.includes("/runs?op=sync_feeds&status=held"), { runs: [] });
  t.settlePending((c) => c.path.includes("/channels/tasks"), {
    records: [{ seq: 1, at: tueFail, dueAt: tueFail, schedule: 1, author: "platform", kind: "message", body: { kind: "routine", text: "Morning brief", chat: "c" } }],
  });
  await settle();

  const repeatBars = walk(t.root).filter((n) => n.className.includes("schedules-repeat-bar"));
  assert.equal(repeatBars.length, 1, "5-min app cron lands in Repeating Band");
  assert.equal(repeatBars[0].dataset.key, "cron:feeds:sync_feeds:*/5 * * * *");
  const failPill = walk(repeatBars[0]).find((n) => n.className === "schedules-fail-pill");
  assert.equal(failPill?.textContent, "! 1 failed", "only held run counts as failure, not blocked");

  // Click the app cron Repeating Band bar: popover warns about channel trigger & has NO Delete button
  repeatBars[0].onclick();
  const pop = walk(t.root).find((n) => n.className === "schedules-popover");
  assert.equal(pop.hidden, false);
  const popTexts = walk(pop).map((n) => n.textContent);
  assert.ok(popTexts.some((s) => s.includes("channel trigger on inbox")), "warns pausing op affects other triggers");
  assert.ok(!popTexts.includes("Delete"), "code-declared app cron has no Delete button");

  // S1: First click on Pause asks for confirmation (does NOT write yet); second click sends POST /pause
  walk(pop).find((n) => n.textContent === "Pause sync_feeds").onclick();
  assert.equal(t.calls.filter((c) => c.method === "POST" && c.path === "/api/f/feeds/pause").length, 0, "first click confirms before pausing multi-trigger op");
  walk(pop).find((n) => n.textContent === "Confirm pause").onclick();
  const pauseCall = t.calls.find((c) => c.method === "POST" && c.path === "/api/f/feeds/pause");
  assert.deepEqual(pauseCall?.body, { op: "sync_feeds", paused: true });

  // S3: tasks channel read uses backwards `?before=` cursor
  assert.ok(t.calls.some((c) => c.path.includes("/channels/tasks?before=")), "channel history reads newest page backwards");
  t.p.close();
});

test("routine popover supports pause, 402 billing error, inline delete confirmation, and bottom ask composer", async () => {
  const fixedNow = new Date(2026, 11, 9, 11, 15).getTime();
  const t = richPage([{ name: "ada", kind: "agent", role: "owner" }], fixedNow);
  t.p.open();
  t.settlePending((c) => c.path === "/api/f/ada/schedules", {
    schedules: [routine(42, "Check inbox", undefined, { cron: "0 16 * * *", paused: true })],
  });
  t.settlePending((c) => c.path === "/api/f/ada/triggers", { triggers: [] });
  await settle();
  t.settlePending((c) => c.path.includes("/channels/tasks"), { records: [] });
  await settle();

  // Paused ghost pin appears on future slots while Show paused is ON
  const ghostPins = walk(t.root).filter((n) => n.className.includes("schedules-pin") && n.className.includes("is-paused"));
  assert.ok(ghostPins.length > 0, "paused schedule renders as dashed ghost on future slots");

  // Open popover and attempt Resume -> 402 spending limit shows Open billing link
  ghostPins[0].onclick();
  const pop = walk(t.root).find((n) => n.className === "schedules-popover");
  const resumeBtn = walk(pop).find((n) => n.textContent === "Resume routine");
  resumeBtn.onclick();
  const putCall = t.calls.find((c) => c.method === "PUT" && c.path === "/api/f/ada/schedules/42");
  assert.deepEqual(putCall?.body, { paused: false });
  t.failPending((c) => c === putCall, Object.assign(new Error("Spending limit reached"), { status: 402 }));
  await settle();
  const billingBtn = walk(pop).find((n) => n.textContent === "Open billing");
  assert.ok(billingBtn, "402 shows billing link");
  billingBtn.onclick();
  assert.equal(t.billingOpened(), 1);

  // Inline delete confirmation -> DELETE /api/f/ada/schedules/42
  walk(pop).find((n) => n.textContent === "Delete").onclick();
  assert.ok(walk(pop).some((n) => n.textContent === "Delete this series?"));
  walk(pop).find((n) => n.textContent === "Delete").onclick();
  const delCall = t.calls.find((c) => c.method === "DELETE" && c.path === "/api/f/ada/schedules/42");
  assert.ok(delCall, "confirmed delete calls DELETE /schedules/42");

  // S8: Bottom Ask composer calls askAgent and preserves input if handoff fails
  const askForm = walk(t.root).find((n) => n.className === "schedules-ask");
  const askInput = walk(askForm).find((n) => n.className === "schedules-ask-input");
  askInput.value = "Move Check inbox to 9am";
  await askForm.onsubmit({ preventDefault() {} });
  assert.equal(t.asked.length, 1);
  assert.match(t.asked[0], /^About my schedules \(/);
  assert.doesNotMatch(t.asked[0], /\*\*/, "chat displays plain text with no raw Markdown asterisks");
  const expectedTz = Intl.DateTimeFormat().resolvedOptions().timeZone;
  if (expectedTz) {
    assert.ok(t.asked[0].includes(expectedTz), `Ask message includes local IANA timezone ${expectedTz}, got: ${t.asked[0]}`);
  }
  assert.match(t.asked[0], /Move Check inbox to 9am/);
  assert.equal(askInput.value, "", "clears only after handoff succeeds");
  t.p.close();
});

test("Show paused off hides paused Repeating Band rows with no past runs, and List confirms multi-trigger pause (S1 & S12)", async () => {
  const fixedNow = new Date(2026, 11, 9, 11, 15).getTime();
  const t = richPage([{ name: "feeds", kind: "app", role: "owner" }], fixedNow);
  t.p.open();
  t.settlePending((c) => c.path === "/api/f/feeds/schedules", { schedules: [] });
  t.settlePending((c) => c.path === "/api/f/feeds/triggers", {
    triggers: [
      { cron: "*/5 * * * *", run: "sync_feeds", said: "every 5 minutes", paused: true },
      { cron: "0 15 * * *", run: "digest", said: "every day at 15:00 UTC", paused: false, nextAt: fixedNow + 3600_000 },
      { channel: "inbox", run: "digest", paused: false },
    ],
  });
  await settle();
  t.settlePending((c) => c.path.includes("/runs"), { runs: [] });
  await settle();

  // Paused repeating bar is visible initially
  assert.equal(walk(t.root).filter((n) => n.className.includes("schedules-repeat-bar")).length, 1);
  // Turn Show paused OFF -> paused repeating bar with no past runs disappears (S12)
  const showPausedCb = walk(t.root).find((n) => n.tag === "input" && n.parentNode?.children?.some((c) => c.textContent === "Show paused"));
  showPausedCb.checked = false;
  showPausedCb.onchange();
  assert.equal(walk(t.root).filter((n) => n.className.includes("schedules-repeat-bar")).length, 0, "paused repeating bar hidden when Show paused is off");

  // S1: In List, clicking Pause on multi-trigger `digest` asks confirmation before POST /pause
  const digestRowWrap = walk(t.root).find((n) => n.className === "schedules-row-wrap" && walk(n).some((c) => c.textContent === "digest"));
  walk(digestRowWrap).find((n) => n.textContent === "Pause").onclick();
  assert.equal(t.calls.filter((c) => c.method === "POST" && c.path === "/api/f/feeds/pause").length, 0);
  const updatedWrap = walk(t.root).find((n) => n.className === "schedules-row-wrap" && walk(n).some((c) => c.textContent === "digest"));
  assert.ok(walk(updatedWrap).some((n) => n.textContent.includes("channel trigger on inbox")));
  walk(updatedWrap).find((n) => n.textContent === "Pause all (2)").onclick();
  assert.equal(t.calls.filter((c) => c.method === "POST" && c.path === "/api/f/feeds/pause").length, 1);
  t.p.close();
});

test("Calendar Source v1: discovers writable and read-only sources, overlays events alongside schedules, and gates edits by capability", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime(); // Wed Dec 9 2026 10:00 local
  const dayStart = new Date(2026, 11, 9, 0, 0).getTime();
  const H = 3_600_000;
  const t = richPage(
    [
      { name: "cal-home", kind: "app", role: "owner" },
      { name: "releases", kind: "app", role: "owner" },
      { name: "todo-plain", kind: "app", role: "owner" },
    ],
    fixedNow,
  );
  t.p.open();
  // 1. Schedules/triggers finish
  for (const name of ["cal-home", "releases", "todo-plain"]) {
    t.settlePending((c) => c.path === `/api/f/${name}/schedules`, { schedules: [] });
    t.settlePending((c) => c.path === `/api/f/${name}/triggers`, { triggers: [] });
  }
  await settle();

  // 2. Manifest discovery: native writable calendar + custom read-only calendar + non-calendar app
  t.settlePending((c) => c.path === "/api/f/cal-home/manifest", {
    calendar: { version: 1 },
    operations: {
      calendars: { kind: "query" },
      events: { kind: "query" },
      add: { kind: "mutation" },
      change: { kind: "mutation" },
      remove: { kind: "mutation" },
    },
  });
  t.settlePending((c) => c.path === "/api/f/releases/manifest", {
    calendar: { version: 1 },
    operations: {
      calendars: { kind: "query" },
      events: { kind: "query" },
    },
  });
  t.settlePending((c) => c.path === "/api/f/todo-plain/manifest", {
    operations: { list: { kind: "query" } },
  });
  await settle();

  // 3. Calendars ops
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/calendars", {
    result: {
      calendars: [{ id: "personal", name: "Personal", color: "#80afe9", shown: true, writable: true }],
      capabilities: { create: true, update: true, delete: true },
    },
  });
  t.settlePending((c) => c.path === "/api/f/releases/ops/calendars", {
    result: {
      calendars: [{ id: "ship", name: "Ship dates", color: "#a88bea", shown: true, writable: false }],
    },
  });
  await settle();

  // 4. Events ops
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", {
    result: {
      events: [
        { id: "ev_1", calendar: "personal", title: "Design review", start: dayStart + 11 * H, end: dayStart + 12 * H, location: "Studio" },
      ],
    },
  });
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", {
    result: {
      events: [
        { id: "rel_1", calendar: "ship", title: "v1.4 Launch", start: dayStart, end: dayStart + 24 * H, allDay: true },
      ],
    },
  });
  await settle();

  // Both sources appear in rail; read-only source is labeled Read-only.
  const rail = walk(t.root).find((n) => n.className === "schedules-rail");
  assert.ok(walk(rail).some((n) => n.textContent.includes("Personal")));
  assert.ok(walk(rail).some((n) => n.textContent.includes("Ship dates")));
  assert.ok(walk(rail).some((n) => n.className === "schedules-rail-ro" && n.textContent === "Read-only"));

  // Timed event block + All-day band bar both render on the grid.
  const timedBlocks = walk(t.root).filter((n) => n.className.includes("schedules-ev-block"));
  assert.equal(timedBlocks.length, 1);
  assert.ok(walk(timedBlocks[0]).some((n) => n.textContent === "Design review"));
  const allDayBars = walk(t.root).filter((n) => n.className.includes("schedules-allday-bar"));
  assert.equal(allDayBars.length, 1);
  assert.ok(walk(allDayBars[0]).some((n) => n.textContent === "v1.4 Launch"));

  // Clicking read-only event shows Read-only chip and NO Edit/Delete buttons.
  allDayBars[0].onclick();
  const pop = walk(t.root).find((n) => n.className === "schedules-popover");
  assert.equal(pop.hidden, false);
  assert.ok(walk(pop).some((n) => n.textContent === "Read-only"));
  assert.equal(walk(pop).some((n) => n.textContent === "Edit" || n.textContent === "Delete"), false);

  // Clicking writable event shows Edit & Delete; confirming Delete sends ops/remove.
  timedBlocks[0].onclick({ stopPropagation() {} });
  assert.ok(walk(pop).some((n) => n.textContent === "Edit"));
  walk(pop).find((n) => n.textContent === "Delete").onclick();
  assert.ok(walk(pop).some((n) => n.textContent === "Delete this event?"));
  walk(pop).find((n) => n.textContent === "Delete").onclick();
  const rmCall = t.calls.find((c) => c.method === "POST" && c.path === "/api/f/cal-home/ops/remove");
  assert.deepEqual(rmCall?.body?.input, { id: "ev_1" });
  t.settlePending((c) => c === rmCall, { result: { removed: 1 } });
  await settle();
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [] } });
  await settle();
  assert.equal(walk(t.root).filter((n) => n.className.includes("schedules-ev-block")).length, 0);

  // + Event button opens composer and sends ops/add.
  const newEvBtn = walk(t.root).find((n) => n.className === "schedules-new-ev-btn");
  assert.equal(newEvBtn.hidden, false);
  newEvBtn.onclick();
  const form = walk(pop).find((n) => n.className === "schedules-ev-form");
  const titleIn = walk(form).find((n) => n.placeholder === "Event title");
  titleIn.value = "Sync with Maya";
  titleIn.oninput();
  form.onsubmit({ preventDefault() {} });
  const addCall = t.calls.find((c) => c.method === "POST" && c.path === "/api/f/cal-home/ops/add");
  assert.equal(addCall?.body?.input?.title, "Sync with Maya");
  assert.equal(addCall?.body?.input?.calendar, "personal");
  t.p.close();
});

test("a phone's Sources drawer: one tap opens it, its button says so, and its ×, a press outside or Escape closes it", async () => {
  const fixedNow = new Date(2026, 11, 9, 11, 15).getTime();
  const keys = [];
  const prevAdd = globalThis.addEventListener;
  const prevRemove = globalThis.removeEventListener;
  globalThis.addEventListener = (type, fn) => { if (type === "keydown") keys.push(fn); };
  globalThis.removeEventListener = () => {};
  // the rail left open on a wide window earlier: a phone still starts closed
  const store = new Map([["finite.schedules.rail.v1", "1"]]);
  const prevStorage = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) } });
  try {
    let narrow = true;
    const t = richPage([{ name: "ada", kind: "agent", role: "owner" }], fixedNow, { isNarrow: () => narrow });
    t.p.open();
    t.settlePending((c) => c.path === "/api/f/ada/schedules", { schedules: [routine(1, "Morning brief", fixedNow + 3600_000, { cron: "0 15 * * *" })] });
    t.settlePending((c) => c.path === "/api/f/ada/triggers", { triggers: [] });
    await settle();
    const find = (cls) => walk(t.root).find((n) => n.className === cls);
    const railBtn = find("schedules-rail-btn");
    assert.equal(find("schedules-rail").hidden, true, "a phone's drawer starts closed");
    assert.equal(railBtn["aria-pressed"], "false", "and its button says so");
    railBtn.onclick();
    assert.equal(find("schedules-rail").hidden, false, "one tap opens it");
    assert.equal(railBtn["aria-pressed"], "true");
    assert.equal(find("schedules-rail-backdrop").hidden, false, "the grid beside it is dimmed");
    walk(t.root).find((n) => n.className.includes("schedules-rail-close")).onclick();
    assert.equal(find("schedules-rail").hidden, true, "its × closes it");
    railBtn.onclick();
    find("schedules-rail-backdrop").onclick();
    assert.equal(find("schedules-rail").hidden, true, "a press outside closes it");
    assert.equal(find("schedules-rail-backdrop").hidden, true);
    railBtn.onclick();
    for (const fn of keys) fn({ key: "Escape" });
    assert.equal(find("schedules-rail").hidden, true, "Escape closes it");
    assert.equal(find("schedules-ask-input").placeholder, "Ask about your week…", "a phone's Ask field is not cut mid-word");
    assert.equal(store.get("finite.schedules.rail.v1"), "1", "a phone's taps leave the wide window's choice alone");
    // back to a wide window: its rail is open as it was left
    narrow = false;
    walk(t.root).find((n) => n.className === "schedules-today").onclick();
    assert.equal(find("schedules-rail").hidden, false, "the wide window's rail is as it was left, not as the drawer was");
    assert.equal(railBtn["aria-pressed"], "true");
    t.p.close();
  } finally {
    if (prevStorage) Object.defineProperty(globalThis, "localStorage", prevStorage);
    else delete globalThis.localStorage;
    globalThis.addEventListener = prevAdd;
    globalThis.removeEventListener = prevRemove;
  }
});

test("Month: a week's hidden repeating bars are one press away, in that week", async () => {
  const fixedNow = new Date(2026, 11, 9, 11, 15).getTime();
  const t = richPage([{ name: "feeds", kind: "app", role: "owner" }], fixedNow);
  t.p.open();
  t.settlePending((c) => c.path === "/api/f/feeds/schedules", { schedules: [] });
  t.settlePending((c) => c.path === "/api/f/feeds/triggers", {
    triggers: ["a", "b", "c", "d"].map((run) => ({ cron: "*/5 * * * *", run, said: "every 5 minutes", paused: false, nextAt: fixedNow + 300_000 })),
  });
  await settle();
  walk(t.root).find((n) => n.className === "schedules-view-btn" && n.dataset.view === "month").onclick();
  const more = walk(t.root).filter((n) => n.className === "schedules-month-more-bars");
  assert.ok(more.length > 0, "a week with four repeating jobs shows three and says how many more");
  assert.equal(more[0].tag, "button", "and that line is a button");
  more[0].onclick();
  assert.equal(walk(t.root).find((n) => n.className === "schedules-view-btn" && n.dataset.view === "week")["aria-pressed"], "true", "it opens that week");
  assert.equal(walk(t.root).filter((n) => n.className.includes("schedules-repeat-bar")).length, 4, "where every repeating job has its bar");
  t.p.close();
});

// One writable Calendar Source (`cal-home`) and one read-only (`releases`),
// answered as far as `upTo` says.
async function sourcesPage(fixedNow, { failReleases = null } = {}) {
  const t = richPage([{ name: "cal-home", kind: "app", role: "owner" }, { name: "releases", kind: "app", role: "owner" }], fixedNow);
  t.p.open();
  for (const name of ["cal-home", "releases"]) {
    t.settlePending((c) => c.path === `/api/f/${name}/schedules`, { schedules: [] });
    t.settlePending((c) => c.path === `/api/f/${name}/triggers`, { triggers: [] });
  }
  await settle();
  const ops = (w) => ({ calendars: { kind: "query" }, events: { kind: "query" }, ...(w ? { add: { kind: "mutation" }, change: { kind: "mutation" }, remove: { kind: "mutation" } } : {}) });
  t.settlePending((c) => c.path === "/api/f/cal-home/manifest", { calendar: { version: 1 }, operations: ops(true) });
  t.settlePending((c) => c.path === "/api/f/releases/manifest", { calendar: { version: 1 }, operations: ops(false) });
  await settle();
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/calendars", { result: { calendars: [{ id: "personal", name: "Personal", color: "#80afe9", writable: true }], capabilities: { create: true, update: true, delete: true } } });
  t.settlePending((c) => c.path === "/api/f/releases/ops/calendars", { result: { calendars: [{ id: "ship", name: "Ship dates", color: "#a88bea", writable: false }] } });
  await settle();
  const dayStart = new Date(fixedNow).setHours(0, 0, 0, 0);
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [{ id: "ev_1", calendar: "personal", title: "Design review", start: dayStart + 15 * 3_600_000, end: dayStart + 16 * 3_600_000 }] } });
  if (failReleases) t.failPending((c) => c.path === "/api/f/releases/ops/events", failReleases);
  await settle();
  return t;
}

test("the event editor keeps its fields, focus and caret while sources answer, and a save finishing late leaves a newer draft alone", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = await sourcesPage(fixedNow);
  const pop = () => walk(t.root).find((n) => n.className === "schedules-popover");
  walk(t.root).find((n) => n.className === "schedules-new-ev-btn").onclick();
  const form = walk(pop()).find((n) => n.className === "schedules-ev-form");
  const titleIn = walk(form).find((n) => n.placeholder === "Event title");
  titleIn.value = "Half-typed";
  titleIn.oninput();
  // the read-only source answers while the person types: the page renders again
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  assert.equal(walk(pop()).find((n) => n.className === "schedules-ev-form"), form, "the same form stays: nothing under the cursor is rebuilt");
  assert.ok(walk(pop()).some((n) => n.className === "schedules-ev-field" && walk(n).some((x) => x.textContent === "Start")), "Start and End are labelled where they are seen");

  // Save, then close and start another before the first save answers
  form.onsubmit({ preventDefault() {} });
  const add = t.calls.find((c) => c.method === "POST" && c.path === "/api/f/cal-home/ops/add");
  assert.equal(add?.body?.input?.title, "Half-typed");
  walk(pop()).find((n) => n.className.includes("schedules-pop-close")).onclick();
  walk(t.root).find((n) => n.className === "schedules-new-ev-btn").onclick();
  const second = walk(pop()).find((n) => n.placeholder === "Event title");
  second.value = "Second draft";
  second.oninput();
  t.settlePending((c) => c === add, { result: { event: { id: "ev_2" } } });
  await settle();
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [] } });
  await settle();
  assert.equal(pop().hidden, false, "the newer draft is still open");
  assert.equal(walk(pop()).find((n) => n.placeholder === "Event title")?.value, "Second draft", "and still holds what was typed");
  t.p.close();
});

test("an all-day end date before its start is refused with a reason, not swapped", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = await sourcesPage(fixedNow);
  const pop = () => walk(t.root).find((n) => n.className === "schedules-popover");
  walk(t.root).find((n) => n.className === "schedules-new-ev-btn").onclick();
  const title = walk(pop()).find((n) => n.placeholder === "Event title");
  title.value = "Trip";
  title.oninput();
  const allDay = walk(pop()).find((n) => n.tag === "input" && n.type === "checkbox");
  allDay.checked = true;
  allDay.onchange();
  const [startIn, endIn] = walk(pop()).filter((n) => n.tag === "input" && n.type === "date");
  startIn.value = "2026-12-12";
  startIn.oninput();
  endIn.value = "2026-12-10";
  endIn.oninput();
  walk(pop()).find((n) => n.className === "schedules-ev-form").onsubmit({ preventDefault() {} });
  assert.ok(walk(pop()).some((n) => n.className === "schedules-inline-error" && n.textContent === "End date must be on or after the start date."));
  assert.equal(t.calls.filter((c) => c.path === "/api/f/cal-home/ops/add").length, 0, "nothing is written");
  t.p.close();
});

test("a calendar source that fails says why above the grid, shows none of its old events, and Retry asks again", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = await sourcesPage(fixedNow, { failReleases: new Error("Google access was revoked: reconnect it in Settings → Connections") });
  const banner = () => walk(t.root).find((n) => n.className === "schedules-src-banner");
  assert.ok(banner(), "a failed source has a line above the grid, not only in the rail");
  assert.match(walk(banner()).map((n) => n.textContent).join(""), /Title of releases did not load · Google access was revoked: reconnect it in Settings → Connections/);
  const before = t.calls.filter((c) => c.path === "/api/f/releases/ops/events").length;
  walk(banner()).find((n) => n.textContent === "Retry").onclick();
  assert.equal(walk(banner()).find((n) => n.className === "schedules-act").disabled, true, "Retry waits for its answer");
  assert.equal(t.calls.filter((c) => c.path === "/api/f/releases/ops/events").length, before + 1, "Retry asks again");
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  assert.equal(banner(), undefined, "an answer clears it");

  // a later refresh failing drops the source's events instead of showing them as current
  const evs = () => walk(t.root).filter((n) => n.className.includes("schedules-ev-block"));
  assert.equal(evs().length, 1);
  walk(t.root).find((n) => n.className === "schedules-today").onclick();
  walk(t.root).find((n) => n.className === "schedules-view-btn" && n.dataset.view === "month").onclick();
  t.failPending((c) => c.path === "/api/f/cal-home/ops/events", new Error("503 upstream"));
  await settle();
  assert.ok(walk(t.root).some((n) => n.className === "schedules-src-banner" && n.dataset.source === "cal-home"));
  assert.equal(walk(t.root).filter((n) => n.className.includes("schedules-month-chip") && n.className.includes("is-event")).length, 0, "no stale event is shown as this range's");
  t.p.close();
});

test("a week's events answering after the person has moved on read the shown week again, not leave it empty", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = await sourcesPage(fixedNow);
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  const evs = () => walk(t.root).filter((n) => n.className.includes("schedules-ev-block"));
  assert.equal(evs().length, 1);
  walk(t.root).find((n) => n["aria-label"] === "Next" || n.getAttribute?.("aria-label") === "Next").onclick();
  await settle();
  walk(t.root).find((n) => n.className === "schedules-today").onclick();
  await settle();
  // next week's read answers last, with this week back on screen
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [] } });
  await settle();
  const thisWeek = t.calls.filter((c) => !c.done && c.path === "/api/f/cal-home/ops/events");
  assert.equal(thisWeek.length, 1, "the shown week is read again");
  assert.ok(thisWeek[0].body.input.from <= fixedNow && thisWeek[0].body.input.to > fixedNow, "for the dates shown");
  const dayStart = new Date(fixedNow).setHours(0, 0, 0, 0);
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [{ id: "ev_1", calendar: "personal", title: "Design review", start: dayStart + 15 * 3_600_000, end: dayStart + 16 * 3_600_000 }] } });
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  assert.equal(evs().length, 1, "its events are back");
  t.p.close();
});

test("a week's events failing after the person has moved on read the shown week again, not empty it as failed", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = await sourcesPage(fixedNow);
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  const evs = () => walk(t.root).filter((n) => n.className.includes("schedules-ev-block"));
  assert.equal(evs().length, 1);
  walk(t.root).find((n) => n["aria-label"] === "Next" || n.getAttribute?.("aria-label") === "Next").onclick();
  await settle();
  walk(t.root).find((n) => n.className === "schedules-today").onclick();
  await settle();
  // next week's read fails last, with this week back on screen
  t.failPending((c) => c.path === "/api/f/cal-home/ops/events", new Error("upstream timed out"));
  await settle();
  const thisWeek = t.calls.filter((c) => !c.done && c.path === "/api/f/cal-home/ops/events");
  assert.equal(thisWeek.length, 1, "the shown week is read again");
  assert.ok(thisWeek[0].body.input.from <= fixedNow && thisWeek[0].body.input.to > fixedNow, "for the dates shown");
  const dayStart = new Date(fixedNow).setHours(0, 0, 0, 0);
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [{ id: "ev_1", calendar: "personal", title: "Design review", start: dayStart + 15 * 3_600_000, end: dayStart + 16 * 3_600_000 }] } });
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  assert.equal(evs().length, 1, "its events are shown");
  assert.equal(walk(t.root).some((n) => n.textContent === "upstream timed out"), false, "no failure is shown for a read nobody is looking at");
  t.p.close();
});

test("an older read of the shown week answering after a deletion's read leaves the event deleted", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = await sourcesPage(fixedNow);
  t.settlePending((c) => c.path === "/api/f/releases/ops/events", { result: { events: [] } });
  await settle();
  const evs = () => walk(t.root).filter((n) => n.className.includes("schedules-ev-block"));
  walk(t.root).find((n) => n["aria-label"] === "Next" || n.getAttribute?.("aria-label") === "Next").onclick();
  await settle();
  walk(t.root).find((n) => n.className === "schedules-today").onclick();
  await settle();
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/events", { result: { events: [] } });
  await settle();
  const older = t.calls.filter((c) => !c.done && c.path === "/api/f/cal-home/ops/events");
  assert.equal(older.length, 1, "the shown week is being read again");
  // the person deletes the event while that read is out
  assert.equal(evs().length, 1);
  evs()[0].onclick({ stopPropagation() {} });
  const pop = walk(t.root).find((n) => n.className === "schedules-popover");
  walk(pop).find((n) => n.textContent === "Delete").onclick();
  walk(pop).find((n) => n.textContent === "Delete").onclick();
  t.settlePending((c) => c.path === "/api/f/cal-home/ops/remove", { result: { removed: 1 } });
  await settle();
  const newer = t.calls.filter((c) => !c.done && c.path === "/api/f/cal-home/ops/events" && c !== older[0]);
  assert.equal(newer.length, 1, "the deletion reads the week");
  t.settlePending((c) => c === newer[0], { result: { events: [] } });
  await settle();
  assert.equal(evs().length, 0, "deleted");
  const dayStart = new Date(fixedNow).setHours(0, 0, 0, 0);
  t.settlePending((c) => c === older[0], { result: { events: [{ id: "ev_1", calendar: "personal", title: "Design review", start: dayStart + 15 * 3_600_000, end: dayStart + 16 * 3_600_000 }] } });
  await settle();
  assert.equal(evs().length, 0, "the older answer doesn't bring it back");
  t.p.close();
});

test("+ Personal calendar waits until discovery has looked for calendars", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = richPage([{ name: "notes", kind: "app", role: "owner" }], fixedNow);
  t.p.open();
  t.settlePending((c) => c.path === "/api/f/notes/schedules", { schedules: [] });
  t.settlePending((c) => c.path === "/api/f/notes/triggers", { triggers: [] });
  await settle();
  const add = () => walk(t.root).find((n) => n.className === "schedules-rail-add");
  assert.equal(add(), undefined, "not offered while calendars are still being looked for");
  t.settlePending((c) => c.path === "/api/f/notes/manifest", { operations: { list: { kind: "query" } } });
  await settle();
  assert.equal(add()?.textContent, "+ Personal calendar", "offered once none is found");
  t.p.close();
});

test("a source whose calendars never loaded keeps its failure and Retry through navigation; Retry asks for its calendars again", async () => {
  const fixedNow = new Date(2026, 11, 9, 10, 0).getTime();
  const t = richPage([{ name: "gcal", kind: "app", role: "owner" }], fixedNow);
  t.p.open();
  t.settlePending((c) => c.path === "/api/f/gcal/schedules", { schedules: [] });
  t.settlePending((c) => c.path === "/api/f/gcal/triggers", { triggers: [] });
  await settle();
  t.settlePending((c) => c.path === "/api/f/gcal/manifest", { calendar: { version: 1 }, operations: { calendars: { kind: "query" }, events: { kind: "query" } } });
  await settle();
  t.failPending((c) => c.path === "/api/f/gcal/ops/calendars", new Error("Reconnect Google in Settings → Connections"));
  await settle();
  const banner = () => walk(t.root).find((n) => n.className === "schedules-src-banner");
  assert.ok(banner(), "the failed discovery has its line");
  walk(t.root).find((n) => n.getAttribute?.("aria-label") === "Next" || n["aria-label"] === "Next").onclick();
  await settle();
  walk(t.root).find((n) => n.className === "schedules-today").onclick();
  await settle();
  // any events read the page makes meanwhile answers with nothing
  t.settlePending((c) => c.path === "/api/f/gcal/ops/events", { result: { events: [] } });
  await settle();
  assert.ok(banner(), "moving through dates does not turn the failure into an empty calendar");
  assert.match(walk(banner()).map((n) => n.textContent).join(""), /Reconnect Google/);
  const asked = t.calls.filter((c) => c.path === "/api/f/gcal/ops/calendars").length;
  walk(banner()).find((n) => n.textContent === "Retry").onclick();
  assert.equal(t.calls.filter((c) => c.path === "/api/f/gcal/ops/calendars").length, asked + 1, "Retry asks for the calendars again");
  t.p.close();
});
