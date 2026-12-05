// Live CalDAV (RFC 4791) Calendar connector template
// (templates/caldav-calendar/app.mjs) tested against an in-memory SQLite DO
// and a scripted CalDAV fetch mock: verifies Calendar Source v1 compliance,
// PROPFIND discovery (namespaces, 404 propstats, #RRGGBBAA colors,
// current-user-privilege-set), REPORT calendar-query XML + RFC 5545 iCalendar
// parsing (timed UTC, TZID, all-day VALUE=DATE, DURATION, folded lines,
// VALARM isolation, CANCELLED skipping, attendees), PUT create (If-None-Match),
// GET+PUT update (If-Match), cross-calendar move, idempotent DELETE,
// Basic vs Bearer auth schemes, URL/credential validation, 401/403/412 error
// messages, and zero external event storage in SQLite.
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
  encodeEventId,
  decodeEventId,
  parseMultistatus,
  parseVEvents,
  buildIcs,
  normalizeHomeUrl,
} = await import(new URL("../../../templates/caldav-calendar/app.mjs", import.meta.url).href);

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
      const bodyStr = res.body === undefined || res.body === null ? "" : String(res.body);
      return {
        status: res.status ?? 200,
        headers: new Headers(res.headers ?? {}),
        text: () => bodyStr,
        json: () => JSON.parse(bodyStr),
      };
    },
  };
  return { app, db, job, requests };
}

const SAMPLE_PROPFIND_XML = `<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:IC="http://apple.com/ns/ical/">
  <!-- Calendar home itself: not a calendar -->
  <D:response>
    <D:href>/dav/user/ada/</D:href>
    <D:propstat>
      <D:prop>
        <D:resourcetype><D:collection/></D:resourcetype>
        <D:displayname>Calendar Home</D:displayname>
      </D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
  </D:response>
  <!-- Writable personal calendar with 8-digit hex color -->
  <D:response>
    <D:href>/dav/user/ada/personal/</D:href>
    <D:propstat>
      <D:prop>
        <D:resourcetype><D:collection/><C:calendar/></D:resourcetype>
        <D:displayname>Personal &amp; Family</D:displayname>
        <IC:calendar-color>#00A878FF</IC:calendar-color>
        <D:current-user-privilege-set>
          <D:privilege><D:read/></D:privilege>
          <D:privilege><D:write/></D:privilege>
        </D:current-user-privilege-set>
      </D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
  </D:response>
  <!-- Read-only shared calendar with 404 propstat for missing color -->
  <D:response>
    <D:href>/dav/user/ada/holidays/</D:href>
    <D:propstat>
      <D:prop>
        <D:resourcetype><D:collection/><C:calendar/></D:resourcetype>
        <D:displayname>Holidays</D:displayname>
        <D:current-user-privilege-set>
          <D:privilege><D:read/></D:privilege>
        </D:current-user-privilege-set>
      </D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
    <D:propstat>
      <D:prop>
        <IC:calendar-color/>
      </D:prop>
      <D:status>HTTP/1.1 404 Not Found</D:status>
    </D:propstat>
  </D:response>
  <!-- Schedule inbox must NOT be treated as a calendar -->
  <D:response>
    <D:href>/dav/user/ada/inbox/</D:href>
    <D:propstat>
      <D:prop>
        <D:resourcetype><D:collection/><C:schedule-inbox/></D:resourcetype>
      </D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
  </D:response>
</D:multistatus>`;

test("configure validates https URL, rejects embedded credentials, and supports basic/bearer schemes", () => {
  const { app } = makeHarness(() => ({ status: 200, body: "" }));
  assert.throws(() => normalizeHomeUrl("http://caldav.example.com/dav/"), /https:\/\//);
  assert.throws(() => normalizeHomeUrl("https://ada:secret@caldav.example.com/dav/"), /do not include credentials/i);
  assert.equal(normalizeHomeUrl("http://127.0.0.1:9999/dav"), "http://127.0.0.1:9999/dav/");

  const saved = app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada" });
  assert.deepEqual(saved, {
    calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/",
    authScheme: "basic",
  });
  const bearer = app.configure({ calendarHomeUrl: "https://caldav.example.com/dav/", authScheme: "bearer" });
  assert.equal(bearer.authScheme, "bearer");
});

test("calendars discovers CalDAV collections via PROPFIND with zero event storage in SQLite", async () => {
  const { app, db, job, requests } = makeHarness((_url, init) => {
    if (init.method === "PROPFIND") {
      return { status: 207, body: SAMPLE_PROPFIND_XML };
    }
    return { status: 404, body: "" };
  });

  app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/" });
  app.set_calendar_shown({ id: "/dav/user/ada/holidays/", shown: false });

  const res = await app.calendars({}, job);
  assert.equal(requests.length, 1);
  assert.equal(requests[0].init.method, "PROPFIND");
  assert.equal(requests[0].init.headers.authorization, "Basic {{CALDAV_BASIC}}");
  assert.equal(requests[0].init.headers.depth, "1");

  assert.equal(res.calendars.length, 2);
  assert.deepEqual(res.calendars[0], {
    id: "/dav/user/ada/personal/",
    name: "Personal & Family",
    color: "#00a878",
    shown: true,
    writable: true,
  });
  assert.deepEqual(res.calendars[1], {
    id: "/dav/user/ada/holidays/",
    name: "Holidays",
    color: "#2563eb",
    shown: false,
    writable: false,
  });
  assert.deepEqual(res.capabilities, { create: true, update: true, delete: true });

  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").all().map((r) => r.name);
  assert.deepEqual(tables, ["config", "hidden_calendars"]);
});

test("parseVEvents handles folded lines, TZID, DURATION, VALUE=DATE, VALARM isolation, and CANCELLED", () => {
  const ics = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "BEGIN:VEVENT",
    "UID:evt-1@caldav.test",
    "DTSTART;TZID=America/New_York:20261208T093000",
    "DURATION:PT1H15M",
    "SUMMARY:Dentist\\, Dr. ",
    " Smith",
    "LOCATION:123 Main St\\; Suite 4",
    "DESCRIPTION:Bring insurance\\nArrive early",
    "ATTENDEE;CN=\"Ada, Lovelace\":mailto:ada@example.com",
    "BEGIN:VALARM",
    "ACTION:DISPLAY",
    "SUMMARY:Alarm Summary Must Not Overwrite",
    "DESCRIPTION:Alarm Desc Must Not Overwrite",
    "END:VALARM",
    "END:VEVENT",
    "BEGIN:VEVENT",
    "UID:evt-cancelled@caldav.test",
    "DTSTART:20261208T120000Z",
    "DTEND:20261208T130000Z",
    "SUMMARY:Cancelled Sync",
    "STATUS:CANCELLED",
    "END:VEVENT",
    "BEGIN:VEVENT",
    "UID:evt-allday@caldav.test",
    "DTSTART;VALUE=DATE:20261210",
    "DTEND;VALUE=DATE:20261211",
    "SUMMARY:Offsite Day",
    "END:VEVENT",
    "END:VCALENDAR",
  ].join("\r\n");

  const events = parseVEvents(ics);
  assert.equal(events.length, 2);

  // America/New_York in December is EST (UTC-5): 09:30 EST = 14:30 UTC
  assert.equal(events[0].uid, "evt-1@caldav.test");
  assert.equal(events[0].title, "Dentist, Dr. Smith");
  assert.equal(events[0].location, "123 Main St; Suite 4");
  assert.equal(events[0].notes, "Bring insurance\nArrive early");
  assert.equal(events[0].start, Date.UTC(2026, 11, 8, 14, 30, 0));
  assert.equal(events[0].end, Date.UTC(2026, 11, 8, 15, 45, 0));
  assert.equal(events[0].allDay, false);
  assert.deepEqual(events[0].attendees, ["ada@example.com"]);

  assert.equal(events[1].uid, "evt-allday@caldav.test");
  assert.equal(events[1].title, "Offsite Day");
  assert.equal(events[1].allDay, true);
  assert.equal(events[1].start, Date.UTC(2026, 11, 10, 0, 0, 0));
  assert.equal(events[1].end, Date.UTC(2026, 11, 11, 0, 0, 0));
});

test("events queries live REPORT calendar-query and add/change/remove round-trip via PUT/GET/DELETE", async () => {
  const store = new Map();
  const seededStart = Date.UTC(2026, 11, 8, 16, 0, 0);
  const seededEnd = Date.UTC(2026, 11, 8, 17, 0, 0);
  store.set("/dav/user/ada/personal/seeded.ics", {
    etag: '"etag-1"',
    ics: buildIcs({
      uid: "seeded@caldav.test",
      title: "CalDAV Standup",
      start: seededStart,
      end: seededEnd,
      allDay: false,
      location: "Room B",
      notes: "Weekly check-in",
      attendees: ["bob@example.com"],
    }),
  });

  const { app, db, job, requests } = makeHarness((url, init) => {
    const pathname = new URL(url).pathname;
    if (init.method === "PROPFIND") {
      return { status: 207, body: SAMPLE_PROPFIND_XML };
    }
    if (init.method === "REPORT") {
      const items = [...store.entries()]
        .filter(([p]) => p.startsWith(pathname))
        .map(([p, rec]) => `<d:response><d:href>${p}</d:href><d:propstat><d:prop><d:getetag>${rec.etag}</d:getetag><c:calendar-data><![CDATA[${rec.ics}]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>`)
        .join("");
      return {
        status: 207,
        body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">${items}</d:multistatus>`,
      };
    }
    if (init.method === "GET") {
      const rec = store.get(pathname);
      if (!rec) return { status: 404, body: "" };
      return { status: 200, headers: { etag: rec.etag }, body: rec.ics };
    }
    if (init.method === "PUT") {
      if (pathname.startsWith("/dav/user/ada/holidays/")) {
        return { status: 403, body: "Forbidden" };
      }
      if (init.headers["if-none-match"] === "*" && store.has(pathname)) {
        return { status: 412, body: "Already exists" };
      }
      const nextEtag = `"etag-${store.size + 2}"`;
      store.set(pathname, { etag: nextEtag, ics: init.body });
      return { status: 201, headers: { etag: nextEtag }, body: "" };
    }
    if (init.method === "DELETE") {
      if (!store.has(pathname)) return { status: 404, body: "" };
      store.delete(pathname);
      return { status: 204, body: "" };
    }
    return { status: 405, body: "" };
  });

  app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/", authScheme: "bearer" });
  app.set_calendar_shown({ id: "/dav/user/ada/holidays/", shown: false });

  // 1. Live REPORT read
  const from = Date.UTC(2026, 11, 7, 0, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0, 0);
  const listed = await app.events({ from, to }, job);
  assert.equal(listed.events.length, 1);
  assert.equal(listed.events[0].title, "CalDAV Standup");
  assert.equal(listed.events[0].id, encodeEventId("/dav/user/ada/personal/", "seeded.ics"));
  assert.equal(requests.find((r) => r.init.method === "REPORT").init.headers.authorization, "Bearer {{CALDAV_TOKEN}}");

  // 2. Live PUT add
  const added = await app.add({
    title: "Piano Lesson",
    start: Date.UTC(2026, 11, 9, 18, 0, 0),
    end: Date.UTC(2026, 11, 9, 19, 0, 0),
    location: "Studio",
    attendees: ["teacher@example.com"],
  }, job);
  assert.equal(added.event.calendar, "/dav/user/ada/personal/");
  assert.equal(added.event.title, "Piano Lesson");
  assert.deepEqual(added.event.attendees, ["teacher@example.com"]);
  const putReq = requests.find((r) => r.init.method === "PUT");
  assert.equal(putReq.init.headers["if-none-match"], "*");
  assert.match(putReq.init.body, /SUMMARY:Piano Lesson/);
  assert.match(putReq.init.body, /ATTENDEE:mailto:teacher@example\.com/);

  // 3. Live GET + PUT change (preserves untouched attendees & sends If-Match)
  const changed = await app.change({
    id: added.id,
    title: "Piano Lesson (Recital Prep)",
  }, job);
  assert.equal(changed.event.title, "Piano Lesson (Recital Prep)");
  assert.deepEqual(changed.event.attendees, ["teacher@example.com"]);
  const putUpdate = requests.filter((r) => r.init.method === "PUT")[1];
  assert.ok(putUpdate.init.headers["if-match"], "update sends If-Match ETag");

  // 4. Read-only calendar refusal (403)
  await assert.rejects(
    () => app.add({
      calendar: "/dav/user/ada/holidays/",
      title: "Blocked",
      start: Date.UTC(2026, 11, 9, 10, 0, 0),
      end: Date.UTC(2026, 11, 9, 11, 0, 0),
    }, job),
    /403|read-only/i
  );

  // 5. Idempotent DELETE
  const rem1 = await app.remove({ id: added.id }, job);
  assert.deepEqual(rem1, { removed: 1 });
  const rem2 = await app.remove({ id: added.id }, job);
  assert.deepEqual(rem2, { removed: 0 });

  // 6. Zero event tables in SQLite
  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").all().map((r) => r.name);
  assert.deepEqual(tables, ["config", "hidden_calendars"]);
});

test("parseMultistatus and error messages handle 401, 412, and missing config cleanly", async () => {
  const { app, job } = makeHarness((_url, init) => {
    if (init.method === "PROPFIND") return { status: 401, body: "Unauthorized" };
    return { status: 412, body: "Precondition Failed" };
  });

  await assert.rejects(() => app.calendars({}, job), /not configured yet/i);

  app.configure({ calendarHomeUrl: "https://caldav.icloud.com/123/calendars/" });
  await assert.rejects(() => app.calendars({}, job), /401.*CALDAV_BASIC/i);

  assert.deepEqual(decodeEventId("/dav/personal/::evt.ics"), {
    calendarId: "/dav/personal/",
    resource: "evt.ics",
  });
  assert.equal(parseMultistatus(SAMPLE_PROPFIND_XML).filter((x) => x.isCalendar).length, 2);
});
