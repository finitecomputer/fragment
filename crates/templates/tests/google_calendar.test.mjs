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
        connectionScopes: res.connectionScopes,
        text: () => bodyStr,
        json: () => JSON.parse(bodyStr),
      };
    },
  };
  return { app, db, job, requests };
}

test("calendars maps Google calendarList with zero SQLite tables and advertises notify capability", async () => {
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
    shown: true,
    writable: false,
  });
  assert.equal(res.calendars[2].shown, false);
  assert.deepEqual(res.capabilities, { create: true, update: true, delete: true, notify: true });

  // Zero SQLite tables created by the live connector.
  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name);
  assert.deepEqual(tables, []);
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
  assert.deepEqual(tables, []);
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

test("pagination, notify flag, deterministic create id, partial end edit, and validate-before-move work cleanly", async () => {
  const from = Date.UTC(2026, 11, 7, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0);
  const { app, job, requests } = makeHarness((url, init) => {
    if (url.includes("/users/me/calendarList")) {
      return { body: { items: [{ id: "primary", summary: "Work", accessRole: "owner", selected: true }] } };
    }
    if (url.includes("/calendars/primary/events?") && init.method !== "POST") {
      const token = new URL(url).searchParams.get("pageToken");
      if (!token) return { body: { items: [], nextPageToken: "p2" } };
      return { body: { items: [{ id: "e2", summary: "Page 2 Event", start: { dateTime: "2026-12-08T10:00:00Z" }, end: { dateTime: "2026-12-08T11:00:00Z" } }] } };
    }
    if (init.method === "POST" && url.includes("/calendars/primary/events?")) {
      const body = JSON.parse(init.body);
      return { status: 200, body };
    }
    if (init.method === "GET" && url.endsWith("/calendars/primary/events/e2")) {
      return { body: { id: "e2", summary: "Page 2 Event", start: { dateTime: "2026-12-08T10:00:00Z" }, end: { dateTime: "2026-12-08T11:00:00Z" } } };
    }
    if (init.method === "PATCH" && url.includes("/calendars/primary/events/e2?")) {
      const body = JSON.parse(init.body);
      return { body: { id: "e2", summary: "Page 2 Event", start: body.start, end: body.end } };
    }
    if (init.method === "DELETE" && url.includes("/events/e2?")) {
      return { status: 204, body: {} };
    }
    return { status: 404, body: {} };
  });

  // 1. Pagination across empty first page
  const listed = await app.events({ from, to }, job);
  assert.equal(listed.events.length, 1);
  assert.equal(listed.events[0].title, "Page 2 Event");

  // 2. Deterministic id namespaced by runKey/fragment + notify: false -> sendUpdates=none
  const addInput = { title: "Silent Invite", start: Date.UTC(2026, 11, 8, 12), end: Date.UTC(2026, 11, 8, 13), attendees: ["a@example.com"], notify: false };
  const added = await app.add(addInput, { ...job, fragment: "gcal-a--1111", run: 99, runKey: "npuba-1000-r99" });
  const addedOther = await app.add(addInput, { ...job, fragment: "gcal-b--2222", run: 99, runKey: "npubb-1000-r99" });
  assert.match(added.id, /^primary::frag[0-9a-f]{28}$/);
  assert.notEqual(added.id, addedOther.id);
  const postReq = requests.find((r) => r.init.method === "POST");
  assert.match(postReq.url, /sendUpdates=none$/);

  // 3. Partial change({id, end}) fetches existing start and PATCHes with sendUpdates=none by default
  const extended = await app.change({ id: encodeEventId("primary", "e2"), end: Date.UTC(2026, 11, 8, 12) }, job);
  assert.equal(extended.event.start, Date.UTC(2026, 11, 8, 10));
  assert.equal(extended.event.end, Date.UTC(2026, 11, 8, 12));
  assert.match(requests.find((r) => r.init.method === "PATCH").url, /sendUpdates=none$/);

  // 4. Invalid patch refuses BEFORE issuing move
  const beforeMove = requests.length;
  await assert.rejects(() => app.change({ id: encodeEventId("primary", "e2"), calendar: "other@example.com", start: Date.UTC(2026, 11, 8, 12), end: Date.UTC(2026, 11, 8, 11) }, job), /end must be after start/);
  assert.equal(requests.length, beforeMove);

  // 5. remove with notify: true sends sendUpdates=all
  await app.remove({ id: encodeEventId("primary", "e2"), notify: true }, job);
  assert.match(requests.find((r) => r.init.method === "DELETE").url, /sendUpdates=all$/);
});

test("Google 409 replay recovers same-day all-day events and rejects mismatched conflicts", async () => {
  const stored = new Map();
  const { app, job } = makeHarness((url, init) => {
    if (init.method === "POST") {
      const body = JSON.parse(init.body);
      if (stored.has(body.id)) return { status: 409, body: { error: { message: "duplicate" } } };
      stored.set(body.id, body);
      return { status: 200, body };
    }
    if (init.method === "GET") {
      const id = decodeURIComponent(new URL(url).pathname.split("/").pop());
      if (stored.has(id)) return { status: 200, body: stored.get(id) };
    }
    return { status: 404, body: {} };
  });
  const runJob = { ...job, run: 5, runKey: "npub-1-r5" };
  const input = { title: "Holiday", start: Date.UTC(2026, 11, 9, 0), end: Date.UTC(2026, 11, 9, 12), allDay: true };
  const r1 = await app.add(input, runJob);
  const r2 = await app.add(input, runJob);
  assert.equal(r2.id, r1.id);

  // Tamper stored summary under the same id -> 409 must reject instead of returning wrong event
  const rawId = r1.id.split("::")[1];
  stored.set(rawId, { ...stored.get(rawId), summary: "Different Event" });
  await assert.rejects(() => app.add(input, runJob), /409/);

  // Timed event with different non-zero millisecond fraction -> 409 must reject (Council A32/S14)
  const timedJob = { ...job, run: 6, runKey: "npub-1-r6" };
  const baseSec = Date.UTC(2026, 11, 9, 12);
  const timedInput = { title: "Exact Ms", start: baseSec + 123, end: baseSec + 3600456 };
  const t1 = await app.add(timedInput, timedJob);
  const tRawId = t1.id.split("::")[1];
  stored.set(tRawId, { ...stored.get(tRawId), start: { dateTime: new Date(baseSec + 987).toISOString() } });
  await assert.rejects(() => app.add(timedInput, timedJob), /409/);
});

test("a read-only grant overrides an owner calendar and its events", async () => {
  const { app, job } = makeHarness((url) => ({
    connectionScopes: ["https://www.googleapis.com/auth/calendar.readonly"],
    body: url.includes("/users/me/calendarList")
      ? { items: [{ id: "work", summary: "Work", accessRole: "owner" }] }
      : { items: [{ id: "e", summary: "Review", subject: "Review",
          start: { dateTime: "2026-01-05T10:00:00Z", timeZone: "UTC" },
          end: { dateTime: "2026-01-05T11:00:00Z", timeZone: "UTC" } }] },
  }));
  const result = await app.calendars({}, job);
  assert.equal(result.calendars[0].writable, false);
  for (const op of ["create", "update", "delete"]) assert.equal(result.capabilities[op], false);
  const { events } = await app.events({ from: Date.parse("2026-01-05"), to: Date.parse("2026-01-06") }, job);
  assert.equal(events[0].writable, false);
});
