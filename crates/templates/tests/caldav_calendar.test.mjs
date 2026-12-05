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
    shown: true,
    writable: false,
  });
  assert.deepEqual(res.capabilities, { create: true, update: true, delete: true });

  const tables = db.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").all().map((r) => r.name);
  assert.deepEqual(tables, ["config"]);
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

  // 1. Live REPORT read
  const from = Date.UTC(2026, 11, 7, 0, 0, 0);
  const to = Date.UTC(2026, 11, 14, 0, 0, 0);
  const listed = await app.events({ from, to, calendars: ["/dav/user/ada/personal/"] }, job);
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
  assert.deepEqual(tables, ["config"]);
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

test("in-place edit preserves VALARM/ORGANIZER/PARTSTAT/X-*, protects recurring series, uses deterministic UID, and blocks collection deletes", async () => {
  const richSingle = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "BEGIN:VEVENT",
    "UID:rich-1@caldav.test",
    "SEQUENCE:2",
    "DTSTART:20261208T150000Z",
    "DTEND:20261208T160000Z",
    "SUMMARY:Original",
    "ORGANIZER:mailto:boss@example.com",
    "CATEGORIES:WORK,FINANCE",
    "X-CUSTOM-PROP:keep-me",
    "ATTENDEE;PARTSTAT=ACCEPTED;ROLE=OPT-PARTICIPANT:mailto:sam@example.com",
    "BEGIN:VALARM",
    "ACTION:DISPLAY",
    "TRIGGER:-PT15M",
    "DESCRIPTION:Reminder",
    "END:VALARM",
    "END:VEVENT",
    "END:VCALENDAR",
    "",
  ].join("\r\n");

  const recurringSeries = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "BEGIN:VEVENT",
    "UID:weekly-1@caldav.test",
    "DTSTART:20261208T100000Z",
    "DTEND:20261208T110000Z",
    "RRULE:FREQ=WEEKLY",
    "SUMMARY:Weekly Sync",
    "END:VEVENT",
    "END:VCALENDAR",
    "",
  ].join("\r\n");

  let lastPutBody = "";
  const { app, job } = makeHarness((url, init) => {
    const pathname = new URL(url).pathname;
    if (init.method === "GET" && pathname === "/dav/user/ada/personal/rich.ics") {
      return { status: 200, headers: { etag: '"e1"' }, body: richSingle };
    }
    if (init.method === "GET" && pathname === "/dav/user/ada/personal/weekly.ics") {
      return { status: 200, headers: { etag: '"e2"' }, body: recurringSeries };
    }
    if (init.method === "PUT") {
      lastPutBody = init.body;
      return { status: 204, body: "" };
    }
    if (init.method === "DELETE") {
      return { status: 412, body: "Precondition Failed" };
    }
    return { status: 404, body: "" };
  });
  app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/" });

  // 1. In-place edit preserves untouched properties & bumps SEQUENCE
  await app.change({ id: "/dav/user/ada/personal/::rich.ics", title: "Renamed" }, job);
  assert.match(lastPutBody, /SUMMARY:Renamed/);
  assert.match(lastPutBody, /SEQUENCE:3/);
  assert.match(lastPutBody, /ORGANIZER:mailto:boss@example\.com/);
  assert.match(lastPutBody, /CATEGORIES:WORK,FINANCE/);
  assert.match(lastPutBody, /X-CUSTOM-PROP:keep-me/);
  assert.match(lastPutBody, /ATTENDEE;PARTSTAT=ACCEPTED;ROLE=OPT-PARTICIPANT:mailto:sam@example\.com/);
  assert.match(lastPutBody, /BEGIN:VALARM[\s\S]*TRIGGER:-PT15M[\s\S]*END:VALARM/);

  // 2. Recurring resources are refused on both change and remove
  await assert.rejects(() => app.change({ id: "/dav/user/ada/personal/::weekly.ics", title: "Break" }, job), /Recurring or multi-event/i);
  await assert.rejects(() => app.remove({ id: "/dav/user/ada/personal/::weekly.ics" }, job), /Recurring or multi-event/i);

  // 3. Collection path target is refused before sending DELETE
  await assert.rejects(() => app.remove({ id: "/dav/user/ada/personal/::../personal/" }, job), /must be an event file inside calendar/i);

  // 4. Deterministic UID from job.runKey / job.fragment+run returns the exact same ID on replay,
  //    while independent installations with the same local run number get distinct UIDs (Council F8/A19/S2).
  const runJobA = { ...job, fragment: "cal-a--1111", run: 42, runKey: "npuba-1000-r42" };
  const runJobB = { ...job, fragment: "cal-b--2222", run: 42, runKey: "npubb-1000-r42" };
  const a1 = await app.add({ calendar: "/dav/user/ada/personal/", title: "Replay Safe", start: Date.UTC(2026, 11, 8, 12), end: Date.UTC(2026, 11, 8, 13) }, runJobA);
  const a2 = await app.add({ calendar: "/dav/user/ada/personal/", title: "Replay Safe", start: Date.UTC(2026, 11, 8, 12), end: Date.UTC(2026, 11, 8, 13) }, runJobA);
  const b1 = await app.add({ calendar: "/dav/user/ada/personal/", title: "Replay Safe", start: Date.UTC(2026, 11, 8, 12), end: Date.UTC(2026, 11, 8, 13) }, runJobB);
  assert.equal(a1.id, a2.id);
  assert.notEqual(a1.id, b1.id);
  assert.match(a1.id, /^\/dav\/user\/ada\/personal\/::frag-[0-9a-f]{32}@finite\.chat\.ics$/);

  // 5. Cross-calendar move surfaces source DELETE 412 failure
  await assert.rejects(
    () => app.change({ id: "/dav/user/ada/personal/::rich.ics", calendar: "/dav/user/ada/work/" }, job),
    /removing the original failed \(412\)/i,
  );
});

test("CalDAV remove fails closed on non-2xx GET and non-VEVENT resources, and events falls back when <c:expand> is rejected", async () => {
  let deleted = false;
  let reportCalls = 0;
  const { app, job } = makeHarness((url, init) => {
    if (init.method === "GET" && url.endsWith("/err500.ics")) return { status: 500, body: "boom" };
    if (init.method === "GET" && url.endsWith("/empty.ics")) {
      return { status: 200, body: "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n" };
    }
    if (init.method === "DELETE") {
      deleted = true;
      return { status: 204, body: "" };
    }
    if (init.method === "PROPFIND") {
      return {
        status: 207,
        body: '<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/dav/user/ada/personal/</d:href><d:propstat><d:prop><d:resourcetype><c:calendar/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>',
      };
    }
    if (init.method === "REPORT") {
      reportCalls++;
      if (init.body.includes("<c:expand")) return { status: 501, body: "expand unsupported" };
      return {
        status: 207,
        body: '<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/dav/user/ada/personal/e1.ics</d:href><d:propstat><d:prop><c:calendar-data>BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20261208T100000Z\r\nDTEND:20261208T110000Z\r\nSUMMARY:Fallback Event\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n</c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>',
      };
    }
    return { status: 404, body: "" };
  });
  app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/" });

  await assert.rejects(() => app.remove({ id: "/dav/user/ada/personal/::err500.ics" }, job), /GET before DELETE failed \(500\)/i);
  await assert.rejects(() => app.remove({ id: "/dav/user/ada/personal/::empty.ics" }, job), /did not contain a single VEVENT/i);
  assert.equal(deleted, false);

  const res = await app.events({ from: Date.UTC(2026, 11, 8, 0), to: Date.UTC(2026, 11, 9, 0) }, job);
  assert.equal(reportCalls, 2);
  assert.equal(res.events.length, 1);
  assert.equal(res.events[0].title, "Fallback Event");
});

test("CalDAV 412 replay handles sub-second and same-day all-day inputs, and rejects mismatched conflicts", async () => {
  const stored = new Map();
  const { app, job } = makeHarness((url, init) => {
    const pathname = new URL(url).pathname;
    if (init.method === "PUT") {
      if (stored.has(pathname)) return { status: 412, body: "" };
      stored.set(pathname, init.body);
      return { status: 201, body: "" };
    }
    if (init.method === "GET" && stored.has(pathname)) {
      return { status: 200, body: stored.get(pathname) };
    }
    return { status: 404, body: "" };
  });
  app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/" });

  const runJob = { ...job, run: 7, runKey: "npub-1-r7" };
  const msInput = { calendar: "/dav/user/ada/personal/", title: "Ms Event", start: Date.UTC(2026, 11, 8, 12, 0, 0, 123), end: Date.UTC(2026, 11, 8, 13, 0, 0, 456) };
  const first = await app.add(msInput, runJob);
  const retry = await app.add(msInput, runJob);
  assert.equal(retry.id, first.id);

  const dayJob = { ...job, run: 8, runKey: "npub-1-r8" };
  const allDayInput = { calendar: "/dav/user/ada/personal/", title: "Offsite", start: Date.UTC(2026, 11, 9, 0), end: Date.UTC(2026, 11, 9, 23, 59), allDay: true };
  const d1 = await app.add(allDayInput, dayJob);
  const d2 = await app.add(allDayInput, dayJob);
  assert.equal(d2.id, d1.id);

  // Sub-second interval within the same second normalizes to +1s and recovers cleanly on 412
  // with identical start/end on both initial write and replay (Council A27/A35)
  const shortJob = { ...job, run: 9, runKey: "npub-1-r9" };
  const shortInput = { calendar: "/dav/user/ada/personal/", title: "Quick Ping", start: Date.UTC(2026, 11, 9, 12, 0, 0, 100), end: Date.UTC(2026, 11, 9, 12, 0, 0, 900) };
  const s1 = await app.add(shortInput, shortJob);
  const s2 = await app.add(shortInput, shortJob);
  assert.equal(s2.id, s1.id);
  assert.equal(s1.event.start, s2.event.start);
  assert.equal(s1.event.end, s2.event.end);

  // Overwrite stored event with a different title under the same path -> 412 must NOT silently return it
  const [, resName] = first.id.split("::");
  stored.set(`/dav/user/ada/personal/${resName}`, stored.get(`/dav/user/ada/personal/${resName}`).replace("SUMMARY:Ms Event", "SUMMARY:Other Event"));
  await assert.rejects(() => app.add(msInput, runJob), /412/);
});

test("CalDAV unexpanded fallback marks truncated when recurring master falls outside window", async () => {
  const { app, job } = makeHarness((url, init) => {
    if (init.method === "PROPFIND") {
      return {
        status: 207,
        body: '<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/dav/user/ada/personal/</d:href><d:propstat><d:prop><d:resourcetype><c:calendar/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>',
      };
    }
    if (init.method === "REPORT") {
      if (init.body.includes("<c:expand")) return { status: 501, body: "unsupported" };
      return {
        status: 207,
        body: '<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/dav/user/ada/personal/weekly.ics</d:href><d:propstat><d:prop><c:calendar-data>BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:w1\r\nDTSTART:20261201T100000Z\r\nDTEND:20261201T110000Z\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:Weekly\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n</c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>',
      };
    }
    return { status: 404, body: "" };
  });
  app.configure({ calendarHomeUrl: "https://caldav.fastmail.com/dav/user/ada/" });
  const res = await app.events({ from: Date.UTC(2026, 11, 8, 0), to: Date.UTC(2026, 11, 9, 0) }, job);
  assert.equal(res.events.length, 0);
  assert.equal(res.truncated, true);
});
