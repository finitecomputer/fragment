// Live Google Calendar connector template (templates/google-calendar/app.mjs)
// tested against an in-memory SQLite DO and a scripted Google Calendar API v3
// fetch mock: verifies Calendar Source v1 compliance, live reads with zero
// external event storage in SQLite, all-day UTC midnight handling, attendee
// invitations, move+patch, idempotent delete, and OAuth scope/permission errors.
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

const {
  App,
  AUTH_HEADER,
  GOOGLE_API,
  RANGE_MAX_MS,
  encodeEventId,
  decodeEventId,
  googleErrorMessage,
} = await import(new URL("../../../templates/google-calendar/app.mjs", import.meta.url).href);

function makeHarness(handler) {
  const db = new DatabaseSync(":memory:");
  const sql = {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
  const app = new App({ storage: { sql } }, {});
  const requests = [];
  const job = {
    async call(op, input) {
      return app[op](input);
    },
    async fetch(url, init = {}) {
      requests.push({ url, init });
      const res = await handler(url, init);
      const bodyStr = res.body === undefined || res.body === null
        ? ""
        : typeof res.body === "string"
          ? res.body
          : JSON.stringify(res.body);
      return {
        status: res.status ?? 200,
        headers: res.headers ?? {},
        text: () => bodyStr,
        json: () => JSON.parse(bodyStr),
      };
    },
  };
  return { app, db, job, requests };
}

test("calendars maps Google calendarList, respects local hidden preferences, and checks writability", async () => {
  const { app, db, job, requests } = makeHarness((url) => {
    if (url.includes("/users/me/calendarList")) {
      return {
        status: 200,
        body: {
          items: [
            { id: "primary", summary: "Work", backgroundColor: "#4285F4", accessRole: "owner", selected: true },
            { id: "holidays@group.v.calendar.google.com", summary: "US Holidays", summaryOverride: "Holidays", backgroundColor: "#0B8043", accessRole: "reader", selected: true },
            { id: "hidden@example.com", summary: "Archived", accessRole: "writer", hidden: true },
          ],
        },
      };
    }
    return { status: 404, body: {} };
  });

  app.set_calendar_shown({ id: "holidays@group.v.calendar.google.com", shown: false });
  const res = await app.calendars({}, job);

  assert.equal(requests[0].init.headers.authorization, AUTH_HEADER);
  assert.equal(res.calendars.length, 3);
  assert.deepEqual(res.calendars[0], {
    id: "primary",
    name: "Work",
    color: "#4285f4",
    shown: true,
    writable: true,
  });
  assert.deepEqual(res.calendars[1], {
    id: "holidays@group.v.calendar.google.com",
    name: "Holidays",
    color: "#0b8043",
    shown: false,
    writable: false,
  });
  assert.equal(res.calendars[2].shown, false);
  assert.deepEqual(res.capabilities, { create: true, update: true, delete: true });

  // Only hidden_calendars table exists in SQLite (no event mirrors).
  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name);
  assert.deepEqual(tables, ["hidden_calendars"]);
});

test("events reads timed, all-day, and attendee events live without storing any event rows", async () => {
  const from = Date.UTC(2026, 11, 7, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0);
  const { app, db, job, requests } = makeHarness((url) => {
    if (url.includes("/users/me/calendarList")) {
      return {
        body: {
          items: [
            { id: "primary", summary: "Work", accessRole: "owner", selected: true },
            { id: "muted@example.com", summary: "Muted", accessRole: "reader", selected: false },
          ],
        },
      };
    }
    if (url.includes("/calendars/primary/events")) {
      return {
        body: {
          items: [
            {
              id: "ev_timed",
              summary: "Design sync",
              start: { dateTime: "2026-12-08T15:00:00Z" },
              end: { dateTime: "2026-12-08T16:00:00Z" },
              location: "Meet",
              description: "Review calendar",
              attendees: [{ email: "alex@example.com" }, { email: "sam@example.com" }],
            },
            {
              id: "ev_allday",
              summary: "Offsite",
              start: { date: "2026-12-09" },
              end: { date: "2026-12-11" },
            },
            {
              id: "ev_cancelled",
              status: "cancelled",
              summary: "Cancelled",
              start: { dateTime: "2026-12-08T17:00:00Z" },
              end: { dateTime: "2026-12-08T18:00:00Z" },
            },
            {
              id: "ev_bday",
              summary: "Birthday",
              eventType: "birthday",
              start: { date: "2026-12-10" },
              end: { date: "2026-12-11" },
            },
          ],
        },
      };
    }
    return { status: 404, body: {} };
  });

  const { events } = await app.events({ from, to }, job);
  assert.equal(requests.length, 2); // calendarList + primary (muted skipped)
  assert.equal(events.length, 3);
  assert.equal(events[0].id, encodeEventId("primary", "ev_timed"));
  assert.equal(events[0].allDay, false);
  assert.deepEqual(events[0].attendees, ["alex@example.com", "sam@example.com"]);
  assert.equal(events[0].writable, true);
  assert.equal(events[1].title, "Offsite");
  assert.equal(events[1].allDay, true);
  assert.equal(events[1].start, Date.UTC(2026, 11, 9));
  assert.equal(events[1].end, Date.UTC(2026, 11, 11));
  assert.equal(events[2].title, "Birthday");
  assert.equal(events[2].writable, false);

  await assert.rejects(() => app.events({ from, to: from + RANGE_MAX_MS + 1 }, job), /at most 400 days/);

  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name);
  assert.deepEqual(tables, ["hidden_calendars"]);
});

test("add, change (including move), and remove send live requests with invites and handle 404/410 idempotently", async () => {
  const { app, job, requests } = makeHarness((url, init) => {
    if (init.method === "POST" && url.includes("/calendars/primary/events?")) {
      const body = JSON.parse(init.body);
      return {
        status: 200,
        body: { id: "g1", ...body },
      };
    }
    if (init.method === "POST" && url.includes("/events/g1/move?destination=team%40example.com")) {
      return { status: 200, body: { id: "g1" } };
    }
    if (init.method === "PATCH" && url.includes("/calendars/team%40example.com/events/g1?")) {
      const body = JSON.parse(init.body);
      return {
        status: 200,
        body: {
          id: "g1",
          summary: body.summary ?? "Kickoff",
          start: body.start ?? { dateTime: "2026-12-08T15:00:00Z" },
          end: body.end ?? { dateTime: "2026-12-08T16:00:00Z" },
        },
      };
    }
    if (init.method === "DELETE" && url.includes("/events/g1?")) {
      const seenDeletes = requests.filter((r) => r.init.method === "DELETE").length;
      return { status: seenDeletes === 1 ? 204 : 410, body: {} };
    }
    return { status: 404, body: {} };
  });

  const start = Date.UTC(2026, 11, 8, 15, 0);
  const end = Date.UTC(2026, 11, 8, 16, 0);
  const added = await app.add({
    title: "Kickoff",
    start,
    end,
    attendees: ["alex@example.com"],
    location: "HQ",
  }, job);
  assert.equal(added.id, encodeEventId("primary", "g1"));
  assert.match(requests[0].url, /sendUpdates=all$/);
  assert.deepEqual(JSON.parse(requests[0].init.body).attendees, [{ email: "alex@example.com" }]);

  const moved = await app.change({
    id: added.id,
    calendar: "team@example.com",
    title: "Kickoff (moved)",
  }, job);
  assert.equal(moved.event.id, encodeEventId("team@example.com", "g1"));
  assert.equal(moved.event.title, "Kickoff (moved)");
  assert.equal(decodeEventId(moved.event.id).calendarId, "team@example.com");

  const rm1 = await app.remove({ id: moved.event.id }, job);
  const rm2 = await app.remove({ id: moved.event.id }, job);
  assert.deepEqual(rm1, { removed: 1 });
  assert.deepEqual(rm2, { removed: 0 });
});

test("googleErrorMessage translates 401 and 403 scope refusals into clear guidance", () => {
  assert.match(googleErrorMessage(401, "{}"), /Reconnect Google/);
  const roWrite = googleErrorMessage(
    403,
    JSON.stringify({ error: { errors: [{ reason: "insufficientPermissions" }], message: "Request had insufficient authentication scopes." } }),
    true,
  );
  assert.match(roWrite, /read-only/i);
  assert.match(roWrite, /Read and write/);

  const missingRead = googleErrorMessage(
    403,
    JSON.stringify({ error: { errors: [{ reason: "insufficientPermissions" }] } }),
    false,
  );
  assert.match(missingRead, /does not include Calendar permission/);

  const calDenied = googleErrorMessage(
    403,
    JSON.stringify({ error: { errors: [{ reason: "requiredAccessLevel" }] } }),
    true,
  );
  assert.match(calDenied, /do not have write permission/);
  assert.equal(GOOGLE_API, "https://www.googleapis.com/calendar/v3");
});
