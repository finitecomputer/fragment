// Unit tests for cell/shell/schedules-sources.js (FIN-1100 Calendar Source v1).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  calKey,
  cleanCalendarError,
  invokeCalendarOp,
  isBandEvent,
  layoutTimedEvents,
  normalizeCalendars,
  normalizeEvents,
  parseAllDayRange,
  parseAttendeesInput,
  parseCalendarSource,
  spanAcrossDays,
  toLocalDateInput,
  toLocalDateTimeInput,
} from "../shell/schedules-sources.js";
import { addDays, startOfDay } from "../shell/schedules-cron.js";

test("parseCalendarSource accepts v1 manifests and infers write capabilities", () => {
  assert.equal(parseCalendarSource(null), null);
  assert.equal(parseCalendarSource({ operations: { calendars: { kind: "query" }, events: { kind: "query" } } }), null);
  assert.equal(parseCalendarSource({ calendar: { version: 2 }, operations: { calendars: { kind: "query" }, events: { kind: "query" } } }), null);
  assert.equal(parseCalendarSource({ calendar: { version: 1 }, operations: { calendars: { kind: "query" } } }), null);

  const ro = parseCalendarSource({
    calendar: { version: 1 },
    operations: { calendars: { kind: "query" }, events: { kind: "query" } },
  });
  assert.deepEqual(ro, {
    version: 1,
    acceptsCalendars: true,
    maxCalendars: null,
    ops: { create: false, update: false, delete: false },
    kinds: { calendars: "query", events: "query", add: null, change: null, remove: null },
  });

  const strictNoCal = parseCalendarSource({
    calendar: { version: 1 },
    operations: {
      calendars: { kind: "query" },
      events: { kind: "query", input: { type: "object", additionalProperties: false, properties: { from: { type: "integer" }, to: { type: "integer" } } } },
    },
  });
  assert.equal(strictNoCal.acceptsCalendars, false);
  assert.equal(strictNoCal.maxCalendars, null);

  const boundedCals = parseCalendarSource({
    calendar: { version: 1 },
    operations: {
      calendars: { kind: "job" },
      events: { kind: "job", input: { type: "object", additionalProperties: false, properties: { from: { type: "integer" }, to: { type: "integer" }, calendars: { type: "array", maxItems: 32 } } } },
    },
  });
  assert.equal(boundedCals.acceptsCalendars, true);
  assert.equal(boundedCals.maxCalendars, 32);

  const rw = parseCalendarSource({
    calendar: { version: 1 },
    operations: {
      calendars: { kind: "query" },
      events: { kind: "query" },
      add: { kind: "mutation" },
      change: { kind: "mutation" },
      remove: { kind: "query" }, // queries are not write ops
    },
  });
  assert.deepEqual(rw, {
    version: 1,
    acceptsCalendars: true,
    maxCalendars: null,
    ops: { create: true, update: true, delete: false },
    kinds: { calendars: "query", events: "query", add: "mutation", change: "mutation", remove: null },
  });

  const liveJob = parseCalendarSource({
    calendar: { version: 1 },
    operations: {
      calendars: { kind: "job" },
      events: { kind: "job" },
      add: { kind: "job" },
      change: { kind: "job" },
      remove: { kind: "job" },
    },
  });
  assert.deepEqual(liveJob, {
    version: 1,
    acceptsCalendars: true,
    maxCalendars: null,
    ops: { create: true, update: true, delete: true },
    kinds: { calendars: "job", events: "job", add: "job", change: "job", remove: "job" },
  });
});

test("invokeCalendarOp supports sync query/mutation and async job polling", async () => {
  const calls = [];
  const seg = (s) => encodeURIComponent(s);
  const syncApi = async (method, path, body) => {
    calls.push([method, path, body]);
    return { result: { calendars: [{ id: "p", name: "Personal" }] } };
  };
  const syncRes = await invokeCalendarOp(syncApi, seg, "cal--k3x9", "calendars", {}, "query");
  assert.deepEqual(syncRes, { calendars: [{ id: "p", name: "Personal" }] });
  assert.equal(calls.length, 1);

  let polls = 0;
  const jobApi = async (method, path) => {
    if (method === "POST") return { result: { run: 42, status: "queued" }, replayed: false };
    polls += 1;
    if (polls < 2) return { id: 42, status: "running" };
    return { id: 42, status: "succeeded", output: { events: [{ id: "ev1" }] } };
  };
  const jobRes = await invokeCalendarOp(jobApi, seg, "gcal--k3x9", "events", { from: 0, to: 10 }, "job", {
    pollMs: 1,
    sleep: async () => {},
  });
  assert.deepEqual(jobRes, { events: [{ id: "ev1" }] });
  assert.equal(polls, 2);

  const heldApi = async (method) => {
    if (method === "POST") return { result: { run: 9, status: "queued" }, replayed: false };
    return { id: 9, status: "held", error: "StepError: This Google connection is read-only." };
  };
  await assert.rejects(
    () => invokeCalendarOp(heldApi, seg, "gcal--k3x9", "add", {}, "job", { pollMs: 1, sleep: async () => {} }),
    /This Google connection is read-only\./,
  );
  const expiredApi = async (method) => {
    if (method === "POST") return { result: { run: 10, status: "queued" }, replayed: false };
    return { id: 10, status: "succeeded", output: null };
  };
  await assert.rejects(
    () => invokeCalendarOp(expiredApi, seg, "gcal--k3x9", "events", {}, "job", { pollMs: 1, sleep: async () => {} }),
    /expired before it could be read/,
  );
  assert.equal(cleanCalendarError("StepError: boom"), "boom");
  assert.deepEqual(parseAttendeesInput("a@example.com, B@example.com; a@example.com\nc@example.com"), [
    "a@example.com",
    "B@example.com",
    "c@example.com",
  ]);
});

test("normalizeCalendars intersects manifest ops with source capabilities and per-calendar writable", () => {
  const { calendars, capabilities } = normalizeCalendars(
    "cal--1",
    {
      result: {
        calendars: [
          { id: "personal", name: "Personal", color: "#80AFE9", writable: true },
          { id: "holidays", name: "Holidays", color: "invalid", shown: false, writable: false },
        ],
        capabilities: { create: true, update: true, delete: false },
      },
    },
    { create: true, update: true, delete: true },
  );
  assert.deepEqual(capabilities, { create: true, update: true, delete: false, notify: false });
  assert.equal(calendars.length, 2);
  assert.equal(calendars[0].key, calKey("cal--1", "personal"));
  assert.equal(calendars[0].color, "#80afe9");
  assert.deepEqual([calendars[0].canCreate, calendars[0].canUpdate, calendars[0].canDelete], [true, true, false]);
  assert.equal(calendars[1].shown, false);
  assert.equal(calendars[1].writable, false);
  assert.match(calendars[1].color, /^#[0-9a-f]{6}$/);
});

test("normalizeEvents respects per-event writable override and sorts chronologically", () => {
  const { calendars } = normalizeCalendars(
    "cal--1",
    { calendars: [{ id: "p", name: "Personal", color: "#62c8af", writable: true }] },
    { create: true, update: true, delete: true },
  );
  const events = normalizeEvents(
    "cal--1",
    {
      result: {
        events: [
          { id: "b", calendar: "p", title: "Later", start: 2000, end: 3000, writable: false },
          { id: "a", calendar: "p", title: "Earlier", start: 1000, end: 2000, location: "Room 2", attendees: ["a@b.c"] },
          { id: "bad", calendar: "p", title: "", start: 1000, end: 2000 },
        ],
      },
    },
    calendars,
  );
  assert.deepEqual(events.map((e) => e.id), ["a", "b"]);
  assert.equal(events[0].canUpdate, true);
  assert.equal(events[0].canDelete, true);
  assert.equal(events[1].canUpdate, false);
  assert.equal(events[1].canDelete, false);
  assert.equal(events[0].color, "#62c8af");
});

test("layoutTimedEvents packs overlapping clusters into side-by-side lanes", () => {
  const day = startOfDay(new Date(2026, 10, 9, 0, 0).getTime());
  const next = addDays(day, 1);
  const H = 3_600_000;
  const laid = layoutTimedEvents(
    [
      { id: "1", start: day + 9 * H, end: day + 10.5 * H },
      { id: "2", start: day + 9.5 * H, end: day + 11 * H },
      { id: "3", start: day + 14 * H, end: day + 15 * H },
    ],
    day,
    next,
  );
  assert.deepEqual(laid.map((x) => [x.ev.id, x.lane, x.lanes]), [
    ["1", 0, 2],
    ["2", 1, 2],
    ["3", 0, 1],
  ]);
});

test("isBandEvent and spanAcrossDays place all-day and multi-day events across week columns", () => {
  const mon = startOfDay(new Date(2026, 10, 9, 0, 0).getTime());
  const days = Array.from({ length: 7 }, (_, i) => addDays(mon, i));
  const ev = { start: addDays(mon, 1), end: addDays(mon, 4), allDay: true };
  assert.equal(isBandEvent(ev), true);
  assert.deepEqual(spanAcrossDays(ev, days), { startCol: 2, span: 3 });

  const outside = { start: addDays(mon, 8), end: addDays(mon, 9), allDay: true };
  assert.equal(spanAcrossDays(outside, days), null);

  const range = parseAllDayRange("2026-11-10", "2026-11-12");
  assert.equal(toLocalDateInput(range.start, true), "2026-11-10");
  assert.equal(toLocalDateInput(range.end - 1, true), "2026-11-12");
  assert.equal(parseAllDayRange("2026-11-12", "2026-11-10"), null, "an end date before the start is refused, not swapped");
  assert.equal(parseAllDayRange("2026-11-12", "2026-11-12").end - parseAllDayRange("2026-11-12", "2026-11-12").start, 86_400_000, "one day is one day");
  assert.deepEqual(spanAcrossDays({ start: range.start, end: range.end, allDay: true }, days), { startCol: 2, span: 3 });
  assert.deepEqual(spanAcrossDays({ start: Date.UTC(2026, 10, 11), end: Date.UTC(2026, 10, 12), allDay: true }, days), { startCol: 3, span: 1 });
  assert.match(toLocalDateTimeInput(mon + 9 * 3_600_000), /^2026-11-09T09:00$/);
});
