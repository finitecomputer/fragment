// Native calendar template (templates/calendar/app.mjs) against an in-memory
// SQLite Durable Object. Checks the Calendar Source v1 contract: default
// personal calendar, event CRUD, range overlap bounds, free slot merging,
// sub-calendar management, and invalid input guards.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";

const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
}`;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));

const { App, CALENDARS_MAX, RANGE_MAX_MS } = await import(new URL("../../../templates/calendar/app.mjs", import.meta.url).href);

function makeApp() {
  const db = new DatabaseSync(":memory:");
  const published = [];
  const sql = {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
  const call = {
    principal: "npub1owner",
    publish: (channel, body) => published.push({ channel, body }),
  };
  return { app: new App({ storage: { sql } }, {}), call, published };
}

const H = 3_600_000;
const D = 86_400_000;
const BASE_MS = Date.UTC(2026, 10, 9, 0, 0);

test("seeds a writable Personal calendar and advertises full CRUD capabilities", () => {
  const { app } = makeApp();
  const res = app.calendars();
  assert.equal(res.calendars.length, 1);
  assert.deepEqual(res.calendars[0], {
    id: "personal",
    name: "Personal",
    color: "#80afe9",
    shown: true,
    writable: true,
  });
  assert.deepEqual(res.capabilities, { create: true, update: true, delete: true });
});

test("add, events range overlap, change, and remove follow Calendar Source v1", () => {
  const { app, call, published } = makeApp();
  const added = app.add(
    {
      title: "  Design   review ",
      start: BASE_MS + 9 * H,
      end: BASE_MS + 10 * H,
      location: "Studio",
      notes: "Bring slides",
      attendees: ["alex@example.com", "Alex@example.com", "bea@example.com"],
    },
    call,
  );
  assert.equal(added.id, "ev_1");
  assert.equal(added.event.calendar, "personal");
  assert.equal(added.event.title, "Design review");
  assert.deepEqual(added.event.attendees, ["alex@example.com", "bea@example.com"]);
  assert.equal(added.event.writable, true);

  // Overlapping window finds it; touching boundary [10:00, 11:00) excludes it.
  assert.equal(app.events({ from: BASE_MS + 9.5 * H, to: BASE_MS + 12 * H }).events.length, 1);
  assert.equal(app.events({ from: BASE_MS + 10 * H, to: BASE_MS + 12 * H }).events.length, 0);
  assert.equal(app.events({ from: BASE_MS, to: BASE_MS + 9 * H }).events.length, 0);

  // Update title & move to a second calendar.
  const work = app.add_calendar({ name: "Work", color: "#62c8af" }, call).calendar;
  assert.equal(work.id, "work");
  const changed = app.change({ id: added.id, calendar: "work", title: "Weekly design review", allDay: true }, call);
  assert.equal(changed.event.calendar, "work");
  assert.equal(changed.event.title, "Weekly design review");
  assert.equal(changed.event.allDay, true);
  assert.equal(changed.event.location, "Studio", "omitted fields stay intact");

  // Filter by calendar id.
  assert.equal(app.events({ from: BASE_MS, to: BASE_MS + D, calendars: ["personal"] }).events.length, 0);
  assert.equal(app.events({ from: BASE_MS, to: BASE_MS + D, calendars: ["work"] }).events.length, 1);

  // Delete is idempotent.
  assert.deepEqual(app.remove({ id: added.id }, call), { removed: 1 });
  assert.deepEqual(app.remove({ id: added.id }, call), { removed: 0 });
  assert.equal(app.events({ from: BASE_MS, to: BASE_MS + D }).events.length, 0);
  assert.ok(published.some((p) => p.channel === "activity" && p.body.did === "removed"));
});

test("free computes merged open slots for agents", () => {
  const { app, call } = makeApp();
  app.add({ title: "A", start: BASE_MS + 9 * H, end: BASE_MS + 10 * H }, call);
  app.add({ title: "B", start: BASE_MS + 9.5 * H, end: BASE_MS + 11 * H }, call);
  app.add({ title: "C", start: BASE_MS + 11 * H + 15 * 60_000, end: BASE_MS + 12 * H }, call);
  const { slots } = app.free({ from: BASE_MS + 8 * H, to: BASE_MS + 14 * H, minutes: 30 });
  assert.deepEqual(slots, [
    { start: BASE_MS + 8 * H, end: BASE_MS + 9 * H, minutes: 60 },
    { start: BASE_MS + 12 * H, end: BASE_MS + 14 * H, minutes: 120 },
  ]);
});

test("sub-calendar management validates limits, ids, and last-calendar guard", () => {
  const { app, call } = makeApp();
  assert.throws(() => app.remove_calendar({ id: "personal" }, call), /last calendar/);
  const c2 = app.add_calendar({ name: "Team Sync" }, call).calendar;
  assert.equal(c2.id, "team-sync");
  const updated = app.change_calendar({ id: "team-sync", name: "Team", color: "#a88bea", shown: false }, call).calendar;
  assert.deepEqual([updated.name, updated.color, updated.shown], ["Team", "#a88bea", false]);
  assert.deepEqual(app.remove_calendar({ id: "team-sync" }, call), { removed: 1 });
  assert.deepEqual(app.remove_calendar({ id: "team-sync" }, call), { removed: 0 });

  assert.throws(() => app.add({ title: "Bad", start: BASE_MS + H, end: BASE_MS }, call), /after start/);
  assert.throws(() => app.events({ from: BASE_MS, to: BASE_MS + RANGE_MAX_MS + 1 }), /400 days/);
  assert.throws(() => app.add_calendar({ name: "Bad Color", color: "red" }, call), /#rrggbb/);
  assert.throws(() => app.add_calendar({ id: "BAD ID", name: "X" }, call), /calendar id/);

  for (let i = 1; i < CALENDARS_MAX; i++) app.add_calendar({ name: `Cal ${i}` }, call);
  assert.throws(() => app.add_calendar({ name: "Too many" }, call), /at most/);
});

test("free computes availability across more than 500 overlapping events without display-cap truncation", () => {
  const { app } = makeApp();
  const base = Date.UTC(2026, 11, 1, 0, 0);
  for (let i = 0; i < 501; i++) {
    app.add({ title: `Slot ${i}`, start: base + i * 3_600_000, end: base + (i + 1) * 3_600_000 }, { principal: "npub1ada" });
  }
  const { slots } = app.free({ from: base, to: base + 501 * 3_600_000, minutes: 30 });
  assert.deepEqual(slots, []);
});
