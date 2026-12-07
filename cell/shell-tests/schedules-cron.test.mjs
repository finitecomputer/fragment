// cell/shell/schedules-cron.js (FIN-1099): UTC cron parser parity with
// crates/core/src/cron.rs, Repeating Band classification, local cadence
// wording, past run history attribution, and pin pile-up layout.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  DAY_MS,
  HOUR_MS,
  MINUTE_MS,
  REPEAT_DAILY_CUTOFF,
  addDays,
  civil,
  classifySchedule,
  closestMinutes,
  dayHasFutureOccurrence,
  dayMicroCells,
  expandRange,
  joinRoutineOutcomes,
  layoutPins,
  localCadence,
  nextAfter,
  normalizeAppRuns,
  normalizeRoutineFires,
  parseCron,
  startOfDay,
} from "../shell/schedules-cron.js";

// Shared test vectors straight from `crates/core/src/cron.rs::tests`:
// 2026-09-23 12:34:56 UTC, a Wednesday
const NOW = 1_790_166_896_000;

test("civil dates match Rust cron.rs", () => {
  assert.deepEqual(civil(0), [1970, 1, 1]);
  assert.deepEqual(civil(Math.floor(NOW / DAY_MS)), [2026, 9, 23]);
  assert.deepEqual(civil(11_016), [2000, 2, 29]);
});

test("parseCron & nextAfter match Rust cron.rs dialect (1=Sun..7=Sat, UTC, OR dom/dow)", () => {
  const next = (expr, after = NOW) => nextAfter(parseCron(expr), after);
  const minute = Math.floor(NOW / MINUTE_MS) * MINUTE_MS;
  const day = Math.floor(NOW / DAY_MS) * DAY_MS;

  assert.equal(next("* * * * *"), minute + MINUTE_MS);
  assert.equal(next("* * * * *", minute), minute + MINUTE_MS, "strictly after");
  assert.equal(next("*/15 * * * *"), minute + 11 * MINUTE_MS, "12:45 UTC");
  assert.equal(next("0 9 * * *"), day + DAY_MS + 9 * HOUR_MS, "tomorrow 09:00 UTC");
  assert.equal(next("30 14 * * *"), day + 14 * HOUR_MS + 30 * MINUTE_MS, "today 14:30 UTC");
  // Wednesday = 4; next Monday (2) is 2026-09-28
  assert.equal(next("0 0 * * mon"), day + 5 * DAY_MS);
  assert.equal(next("0 0 * * 2"), day + 5 * DAY_MS);
  assert.equal(next("0 0 1 jan *"), Date.UTC(2027, 0, 1, 0, 0));
  // Both dom and dow restricted: OR semantics (1st OR Friday = 6 on 2026-09-25)
  assert.equal(next("0 0 1 * 6"), day + 2 * DAY_MS);
  assert.equal(next("0 0 29 2 *"), Date.UTC(2028, 1, 29, 0, 0));
});

test("parseCron refuses invalid expressions identically to Rust cron.rs", () => {
  for (const bad of ["* * * *", "* * * * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * 0", "* * * * 8", "*/0 * * * *", "5-2 * * * *", "*,1 * * * *", "0 0 ? * *", "0 0 * * 1#2", "0 0 31 2 *"]) {
    assert.equal(parseCron(bad), null, `should refuse ${bad}`);
  }
});

test("closestMinutes matches Rust cron.rs", () => {
  const closest = (expr) => closestMinutes(parseCron(expr));
  assert.equal(closest("* * * * *"), 1);
  assert.equal(closest("*/15 * * * *"), 15);
  assert.equal(closest("0 * * * *"), 60);
  assert.equal(closest("0,10 * * * *"), 10);
  assert.equal(closest("*/25 * * * *"), 10);
  assert.equal(closest("0 9 * * *"), 1440);
  assert.equal(closest("0 0,23 * * *"), 60);
  assert.equal(closest("30 9,17 * * mon-fri"), 480);
});

test("classifySchedule puts >4 fires/day into Repeating Band and keeps <=4/day as moments", () => {
  assert.equal(REPEAT_DAILY_CUTOFF, 4);
  const from = Date.UTC(2026, 11, 7, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0);

  const daily = classifySchedule(parseCron("0 9 * * *"), from, to);
  assert.equal(daily.placement, "moment");
  assert.equal(daily.maxPerDay, 1);

  const fourPerDay = classifySchedule(parseCron("0 2,8,14,20 * * *"), from, to);
  assert.equal(fourPerDay.placement, "moment");
  assert.equal(fourPerDay.maxPerDay, 4);

  const fivePerDay = classifySchedule(parseCron("0 2,6,10,14,18 * * *"), from, to);
  assert.equal(fivePerDay.placement, "repeating");
  assert.ok(fivePerDay.maxPerDay >= 5);

  const every5m = classifySchedule(parseCron("*/5 * * * *"), from, to);
  assert.equal(every5m.placement, "repeating");
  assert.ok(every5m.times.length > 0);
});

test("expandRange respects cap for every-minute schedules over a month", () => {
  const from = Date.UTC(2026, 11, 1, 0, 0);
  const to = Date.UTC(2027, 0, 1, 0, 0);
  const res = expandRange(parseCron("* * * * *"), from, to, 200);
  assert.equal(res.times.length, 200);
  assert.equal(res.truncated, true);
});

test("localCadence produces readable local wording", () => {
  const ref = Date.UTC(2026, 11, 9, 12, 0);
  assert.equal(localCadence("*/5 * * * *", "every 5 minutes", ref), "Every 5 min · all day");
  assert.equal(localCadence("0 * * * *", "every hour at :00", ref), "Every hour");
  assert.match(localCadence("30 14 * * *", "every day at 14:30 UTC", ref), /^Every day at \d{1,2}:30 (AM|PM)$/);
});

test("localCadence says a local wording only when it is true there: an offset zone's minute, a day restriction across midnight", () => {
  const prev = process.env.TZ;
  const ref = Date.UTC(2026, 11, 9, 12, 0);
  try {
    // UTC :30 is :00 in India (UTC+5:30)
    process.env.TZ = "Asia/Kolkata";
    assert.equal(localCadence("30 * * * *", "every hour at :30", ref), "Every hour");
    assert.equal(localCadence("*/15 * * * *", "every 15 minutes", ref), "Every 15 min · all day");
    // Monday to Saturday in UTC is Sunday evening to Saturday evening in
    // Chicago: no local day runs all day every day, so the server's words stay
    process.env.TZ = "America/Chicago";
    assert.equal(localCadence("*/15 * * * mon-sat", "every 15 minutes, Monday to Saturday", ref), "Every 15 minutes, Monday to Saturday");
    assert.equal(localCadence("*/15 * * * *", "every 15 minutes", ref), "Every 15 min · all day");
    assert.equal(localCadence("0 * * * *", "every hour at :00", ref), "Every hour");
  } finally {
    if (prev === undefined) delete process.env.TZ;
    else process.env.TZ = prev;
  }
});

test("normalizeAppRuns filters by via=cron & exact trigger, maps held->failed and blocked!=failed, tracks horizon", () => {
  const raw = [
    { id: "r1", via: "cron", trigger: "*/5 * * * *", status: "succeeded", createdAt: 3000, finishedAt: 3400 },
    { id: "r2", via: "cron", trigger: "*/5 * * * *", status: "held", createdAt: 2000, finishedAt: 2800, error: "503 upstream\nstack" },
    { id: "r3", via: "cron", trigger: "*/5 * * * *", status: "blocked", createdAt: 1500, finishedAt: 1500 },
    { id: "r4", via: "channel", trigger: "inbox", status: "held", createdAt: 2500 },
    { id: "r5", via: "cron", trigger: "0 * * * *", status: "held", createdAt: 2600 },
  ];
  const { runs, horizonAt } = normalizeAppRuns(raw, "*/5 * * * *", 200);
  assert.equal(horizonAt, null);
  assert.deepEqual(runs.map((r) => [r.id, r.status]), [["r1", "ok"], ["r2", "failed"], ["r3", "blocked"]]);
  assert.equal(runs[1].detail, "Failed · 503 upstream");
  // When raw hits limit, horizonAt is the oldest timestamp in raw
  const bounded = normalizeAppRuns(raw, "*/5 * * * *", 5);
  assert.equal(bounded.horizonAt, 1500);
});

test("normalizeRoutineFires attributes strictly by scheduleId and never cross-attributes unkeyed records (S13)", () => {
  const s1 = { id: 10, record: { kind: "routine", text: "Check inbox", chat: "c1" } };
  const s2 = { id: 11, record: { kind: "routine", text: "Check inbox", chat: "c1" } };
  const records = [
    { seq: 1, at: 1000, dueAt: 1000, scheduleId: 10, author: "platform", kind: "message", body: { kind: "routine", text: "Check inbox", chat: "c1" } },
    { seq: 2, at: 2000, dueAt: 2000, scheduleId: 11, author: "platform", kind: "message", body: { kind: "routine", text: "Check inbox", chat: "c1" } },
    // Unkeyed platform message must NOT be attributed to either schedule
    { seq: 3, at: 500, author: "platform", kind: "message", body: { kind: "routine", text: "Check inbox", chat: "c1" } },
  ];
  const m1 = normalizeRoutineFires(records, s1, "Ada").runs;
  const m2 = normalizeRoutineFires(records, s2, "Ada").runs;
  assert.deepEqual(m1.map((r) => r.seq), [1]);
  assert.deepEqual(m2.map((r) => r.seq), [2]);
  assert.equal(m1[0].detail, "Handed to Ada");
  assert.equal(m1[0].chat, "c1");
});

test("joinRoutineOutcomes surfaces turn.end error, stopped, and idle outcomes from chat work channel (S4)", () => {
  const fires = [
    { seq: 10, at: 1000, status: "fired", detail: "Handed to Ada", chat: "c1" },
    { seq: 11, at: 2000, status: "fired", detail: "Handed to Ada", chat: "c1" },
    { seq: 12, at: 3000, status: "fired", detail: "Handed to Ada", chat: "c1" },
    { seq: 13, at: 4000, status: "fired", detail: "Handed to Ada", chat: "c1" },
  ];
  const work = [
    { principal: "npub1ada", body: { kind: "turn.start", turn: "t1", cause: { fragment: "ada", channel: "tasks", seq: 10 } } },
    { principal: "npub1ada", body: { kind: "turn.end", turn: "t1", outcome: "error", error: "model timeout\ndetail" } },
    { principal: "npub1ada", body: { kind: "turn.start", turn: "t2", cause: { fragment: "ada", channel: "tasks", seq: 11 } } },
    { principal: "npub1ada", body: { kind: "turn.end", turn: "t2", outcome: "idle" } },
    { principal: "npub1ada", body: { kind: "turn.start", turn: "t3", cause: { fragment: "ada", channel: "tasks", seq: 12 } } },
    { principal: "npub1ada", body: { kind: "turn.end", turn: "t3", outcome: "stopped" } },
  ];
  const joined = joinRoutineOutcomes(fires, work, "ada");
  assert.equal(joined[0].status, "failed");
  assert.equal(joined[0].detail, "Error · model timeout");
  assert.equal(joined[1].status, "ok");
  assert.equal(joined[2].status, "stopped");
  assert.equal(joined[3].status, "fired");
});

test("dayHasFutureOccurrence checks strictly after now without EXPAND_CAP truncation (S5 & S6)", () => {
  const everyMin = parseCron("* * * * *");
  const now = Date.UTC(2026, 11, 1, 12, 30);
  const lateMonthStart = Date.UTC(2026, 11, 28, 0, 0);
  const lateMonthEnd = Date.UTC(2026, 11, 29, 0, 0);
  assert.equal(dayHasFutureOccurrence(everyMin, lateMonthStart, lateMonthEnd, now), true);
  // Daily 10:00 UTC checked at 12:30 UTC today has NO future occurrence today
  const morning = parseCron("0 10 * * *");
  assert.equal(dayHasFutureOccurrence(morning, Date.UTC(2026, 11, 1, 0, 0), Date.UTC(2026, 11, 2, 0, 0), now), false);
});

test("dayMicroCells keeps past slots with zero runs off, marks failed red, and ignores blocked runs (S5)", () => {
  const dayStart = startOfDay(Date.UTC(2026, 11, 9, 12, 0));
  const now = dayStart + 11 * HOUR_MS; // 11:00 local
  const runs = [
    { at: dayStart + 4 * HOUR_MS + 10 * MINUTE_MS, status: "ok" },      // slot 2 (4-6am)
    { at: dayStart + 6 * HOUR_MS + 5 * MINUTE_MS, status: "failed" },   // slot 3 (6-8am)
    { at: dayStart + 8 * HOUR_MS + 5 * MINUTE_MS, status: "blocked" },  // slot 4 (8-10am) -> NOT failed!
  ];
  const cells = dayMicroCells(parseCron("*/15 * * * *"), runs, dayStart, now, false, true);
  assert.equal(cells.length, 12);
  assert.equal(cells[0], "off", "past slot with no recorded runs stays off");
  assert.equal(cells[2], "past-ok");
  assert.equal(cells[3], "failed");
  assert.equal(cells[4], "off", "blocked run does not count as ok or failed");
  assert.equal(cells[8], "future");
  const noFuture = dayMicroCells(parseCron("*/15 * * * *"), runs, dayStart, now, true, false);
  assert.equal(noFuture[8], "off", "paused schedule with showFuture=false paints no future cells");
});

test("layoutPins caps simultaneous pile-ups at 2 lanes and reports overflow", () => {
  const t0 = Date.UTC(2026, 11, 9, 15, 0);
  const pins = [
    { key: "a", at: t0, isApp: false },
    { key: "b", at: t0 + 5 * MINUTE_MS, isApp: false },
    { key: "c", at: t0 + 10 * MINUTE_MS, isApp: true },
    { key: "d", at: t0 + 15 * MINUTE_MS, isApp: true },
    { key: "e", at: addDays(t0, 0) + 2 * HOUR_MS, isApp: false },
  ];
  const { visible, overflows } = layoutPins(pins, 25, 2);
  assert.equal(visible.length, 3);
  assert.equal(overflows.length, 1);
  assert.equal(overflows[0].count, 2);
  assert.deepEqual(overflows[0].hidden.map((p) => p.key), ["c", "d"]);
});
