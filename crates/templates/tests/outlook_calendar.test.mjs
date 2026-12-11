// Live Outlook / Microsoft 365 Calendar connector template
// (templates/outlook-calendar/app.mjs) tested against an in-memory SQLite DO
// and a scripted Microsoft Graph v1.0 fetch mock: verifies Calendar Source v1
// compliance, `Prefer: outlook.timezone="UTC"`, `calendarView` range queries,
// zero external event storage in SQLite, all-day UTC midnight handling,
// attendees, partial PATCH, cross-calendar move refusal, idempotent delete,
// and tenant/read-only 403 error translation.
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
  GRAPH_API,
  PREFER_UTC,
  RANGE_MAX_MS,
  encodeEventId,
  decodeEventId,
  graphErrorMessage,
} = await import(new URL("../../../templates/outlook-calendar/app.mjs", import.meta.url).href);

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

test("calendars maps Microsoft Graph calendars, named/hex colors, and canEdit with zero SQLite tables", async () => {
  const { app, db, job, requests } = makeHarness((url) => {
    if (url.includes("/me/calendars?")) {
      return {
        body: {
          value: [
            { id: "cal-primary", name: "Outlook Calendar", hexColor: "#0078D4", canEdit: true, isDefaultCalendar: true },
            { id: "cal-holidays", name: "Company Holidays", color: "lightGreen", canEdit: false, isDefaultCalendar: false },
            { id: "cal-auto", name: "Team", color: "auto", canEdit: true },
          ],
        },
      };
    }
    return { status: 404, body: {} };
  });

  const res = await app.calendars({}, job);

  assert.equal(requests[0].init.headers.authorization, AUTH_HEADER);
  assert.equal(requests[0].init.headers.prefer, PREFER_UTC);
  assert.equal(res.calendars.length, 3);
  assert.deepEqual(res.calendars[0], {
    id: "cal-primary",
    name: "Outlook Calendar",
    color: "#0078d4",
    shown: true,
    writable: true,
  });
  assert.deepEqual(res.calendars[1], {
    id: "cal-holidays",
    name: "Company Holidays",
    color: "#3aa675",
    shown: true,
    writable: false,
  });
  assert.equal(res.calendars[2].color, undefined);
  assert.deepEqual(res.capabilities, { create: true, update: true, delete: true });

  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name);
  assert.deepEqual(tables, []);
});

test("events queries Microsoft Graph calendarView live with zero event storage in SQLite", async () => {
  const from = Date.UTC(2026, 11, 7, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0);
  const { app, db, job, requests } = makeHarness((url) => {
    if (url.includes("/me/calendars?")) {
      return {
        body: {
          value: [
            { id: "cal-primary", name: "Outlook Calendar", canEdit: true },
            { id: "cal-hidden", name: "Hidden", canEdit: false },
          ],
        },
      };
    }
    if (url.includes("/me/calendars/cal-primary/calendarView?")) {
      return {
        body: {
          value: [
            {
              id: "ms_ev_1",
              subject: "Board Review",
              start: { dateTime: "2026-12-08T14:00:00.0000000", timeZone: "UTC" },
              end: { dateTime: "2026-12-08T15:30:00.0000000", timeZone: "UTC" },
              isAllDay: false,
              isCancelled: false,
              location: { displayName: "Teams" },
              body: { contentType: "text", content: "Q4 numbers" },
              attendees: [{ emailAddress: { address: "pat@contoso.com" }, type: "required" }],
            },
            {
              id: "ms_ev_allday",
              subject: "Summit",
              start: { dateTime: "2026-12-10T00:00:00.0000000", timeZone: "UTC" },
              end: { dateTime: "2026-12-12T00:00:00.0000000", timeZone: "UTC" },
              isAllDay: true,
              isCancelled: false,
            },
            {
              id: "ms_ev_cancelled",
              subject: "Skipped",
              start: { dateTime: "2026-12-09T10:00:00.0000000", timeZone: "UTC" },
              end: { dateTime: "2026-12-09T11:00:00.0000000", timeZone: "UTC" },
              isCancelled: true,
            },
          ],
        },
      };
    }
    return { status: 404, body: {} };
  });

  const { events } = await app.events({ from, to, calendars: ["cal-primary"] }, job);
  assert.equal(requests.length, 2); // calendars + cal-primary calendarView
  assert.equal(events.length, 2);
  assert.equal(events[0].id, encodeEventId("cal-primary", "ms_ev_1"));
  assert.equal(events[0].title, "Board Review");
  assert.equal(events[0].start, Date.UTC(2026, 11, 8, 14, 0));
  assert.equal(events[0].end, Date.UTC(2026, 11, 8, 15, 30));
  assert.equal(events[0].location, "Teams");
  assert.equal(events[0].notes, "Q4 numbers");
  assert.deepEqual(events[0].attendees, ["pat@contoso.com"]);
  assert.equal(events[1].title, "Summit");
  assert.equal(events[1].allDay, true);
  assert.equal(events[1].start, Date.UTC(2026, 11, 10));
  assert.equal(events[1].end, Date.UTC(2026, 11, 12));

  await assert.rejects(() => app.events({ from, to: from + RANGE_MAX_MS + 1 }, job), /at most 400 days/);

  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name);
  assert.deepEqual(tables, []);
});

test("add, change, cross-calendar move refusal, and idempotent remove work against Microsoft Graph", async () => {
  const { app, job, requests } = makeHarness((url, init) => {
    if (init.method === "POST" && url.endsWith("/me/calendars/cal-primary/events")) {
      const body = JSON.parse(init.body);
      return { status: 201, body: { id: "m1", ...body } };
    }
    if (init.method === "PATCH" && url.endsWith("/me/calendars/cal-primary/events/m1")) {
      const body = JSON.parse(init.body);
      return {
        status: 200,
        body: {
          id: "m1",
          subject: body.subject ?? "Sync",
          start: body.start ?? { dateTime: "2026-12-08T15:00:00", timeZone: "UTC" },
          end: body.end ?? { dateTime: "2026-12-08T16:00:00", timeZone: "UTC" },
          isAllDay: false,
        },
      };
    }
    if (init.method === "DELETE" && url.endsWith("/me/calendars/cal-primary/events/m1")) {
      const seenDeletes = requests.filter((r) => r.init.method === "DELETE").length;
      return { status: seenDeletes === 1 ? 204 : 404, body: {} };
    }
    return { status: 404, body: {} };
  });

  const start = Date.UTC(2026, 11, 8, 15, 0);
  const end = Date.UTC(2026, 11, 8, 16, 0);
  const added = await app.add({
    calendar: "cal-primary",
    title: "Sync",
    start,
    end,
    attendees: ["pat@contoso.com"],
    location: "Conf A",
  }, job);
  assert.equal(added.id, encodeEventId("cal-primary", "m1"));
  assert.deepEqual(JSON.parse(requests[0].init.body).attendees, [
    { emailAddress: { address: "pat@contoso.com" }, type: "required" },
  ]);

  const updated = await app.change({ id: added.id, title: "Sync (Updated)" }, job);
  assert.equal(updated.event.title, "Sync (Updated)");
  assert.equal(decodeEventId(updated.event.id).calendarId, "cal-primary");

  await assert.rejects(
    () => app.change({ id: added.id, calendar: "cal-other", title: "Move" }, job),
    /not supported by Microsoft Graph/,
  );

  const rm1 = await app.remove({ id: added.id }, job);
  const rm2 = await app.remove({ id: added.id }, job);
  assert.deepEqual(rm1, { removed: 1 });
  assert.deepEqual(rm2, { removed: 0 });
});

test("graphErrorMessage translates 401, 403 tenant/scope, and 429 errors cleanly", () => {
  assert.match(graphErrorMessage(401, JSON.stringify({ error: { code: "InvalidAuthenticationToken" } })), /Reconnect Microsoft 365/);
  assert.match(
    graphErrorMessage(403, JSON.stringify({ error: { code: "ErrorAccessDenied" } }), true),
    /Read and write|tenant/,
  );
  assert.match(
    graphErrorMessage(403, JSON.stringify({ error: { code: "Authorization_RequestDenied" } }), false),
    /tenant admin consent/,
  );
  assert.match(graphErrorMessage(429, JSON.stringify({ error: { code: "ApplicationThrottled" } })), /rate limit/);
  assert.equal(GRAPH_API, "https://graph.microsoft.com/v1.0");
});

test("pagination (@odata.nextLink), transactionId on add, and partial end edit work cleanly", async () => {
  const from = Date.UTC(2026, 11, 7, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0);
  const { app, job, requests } = makeHarness((url, init) => {
    if (url.includes("/me/calendars?")) {
      return { body: { value: [{ id: "cal-1", name: "Primary", canEdit: true }] } };
    }
    if (url.includes("/calendarView?") && !url.includes("page=2")) {
      return { body: { value: [], "@odata.nextLink": `${GRAPH_API}/me/calendars/cal-1/calendarView?page=2` } };
    }
    if (url.includes("page=2")) {
      return { body: { value: [{ id: "m2", subject: "Page 2 Outlook", start: { dateTime: "2026-12-08T10:00:00", timeZone: "UTC" }, end: { dateTime: "2026-12-08T11:00:00", timeZone: "UTC" }, isAllDay: false }] } };
    }
    if (init.method === "POST") {
      const body = JSON.parse(init.body);
      return { status: 201, body: { id: "m-new", ...body } };
    }
    if (init.method === "GET" && url.endsWith("/me/calendars/cal-1/events/m2")) {
      return { body: { id: "m2", subject: "Page 2 Outlook", start: { dateTime: "2026-12-08T10:00:00", timeZone: "UTC" }, end: { dateTime: "2026-12-08T11:00:00", timeZone: "UTC" }, isAllDay: false } };
    }
    if (init.method === "PATCH") {
      const body = JSON.parse(init.body);
      return { body: { id: "m2", subject: "Page 2 Outlook", start: body.start, end: body.end, isAllDay: body.isAllDay } };
    }
    return { status: 404, body: {} };
  });

  const listed = await app.events({ from, to }, job);
  assert.equal(listed.events.length, 1);
  assert.equal(listed.events[0].title, "Page 2 Outlook");

  const addInput = { calendar: "cal-1", title: "Idempotent", start: Date.UTC(2026, 11, 8, 12), end: Date.UTC(2026, 11, 8, 13) };
  await app.add(addInput, { ...job, fragment: "out-a--1111", run: 77, runKey: "npuba-1000-r77" });
  await app.add(addInput, { ...job, fragment: "out-b--2222", run: 77, runKey: "npubb-1000-r77" });
  const postTxIds = requests.filter((r) => r.init.method === "POST").map((r) => JSON.parse(r.init.body).transactionId);
  assert.equal(postTxIds.length, 2);
  assert.match(postTxIds[0], /^frag-[0-9a-f]{32}$/);
  assert.notEqual(postTxIds[0], postTxIds[1]);

  const extended = await app.change({ id: encodeEventId("cal-1", "m2"), end: Date.UTC(2026, 11, 8, 12) }, job);
  assert.equal(extended.event.start, Date.UTC(2026, 11, 8, 10));
  assert.equal(extended.event.end, Date.UTC(2026, 11, 8, 12));
});

test("a read-only grant overrides an owner calendar and its events", async () => {
  const { app, job } = makeHarness((url) => ({
    connectionScopes: ["https://graph.microsoft.com/Calendars.Read"],
    body: url.includes("/me/calendars?")
      ? { value: [{ id: "work", name: "Work", canEdit: true }] }
      : { value: [{ id: "e", summary: "Review", subject: "Review",
          start: { dateTime: "2026-01-05T10:00:00Z", timeZone: "UTC" },
          end: { dateTime: "2026-01-05T11:00:00Z", timeZone: "UTC" } }] },
  }));
  const result = await app.calendars({}, job);
  assert.equal(result.calendars[0].writable, false);
  for (const op of ["create", "update", "delete"]) assert.equal(result.capabilities[op], false);
  const { events } = await app.events({ from: Date.parse("2026-01-05"), to: Date.parse("2026-01-06") }, job);
  assert.equal(events[0].writable, false);
});
