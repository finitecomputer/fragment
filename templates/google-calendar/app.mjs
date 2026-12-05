// Live Google Calendar connector implementing Calendar Source v1
// (FIN-1102; docs/calendar-source.md).
//
// Google Calendar remains the sole source of record:
// - Reads and writes go live to Google Calendar API v3 through `job.fetch`
//   and the owner's lent Google connection (`{{GOOGLE_TOKEN}}`, FIN-1101).
// - Zero external event data is mirrored, cached, or indexed in SQLite;
//   the only local table stores sub-calendar hide/show preference IDs.
import { DurableObject } from "cloudflare:workers";

export const GOOGLE_API = "https://www.googleapis.com/calendar/v3";
export const AUTH_HEADER = "Bearer {{GOOGLE_TOKEN}}";
export const DAY_MS = 86_400_000;
export const RANGE_MAX_MS = 400 * DAY_MS;
export const CALENDARS_QUERY_MAX = 16;
export const HIDDEN_MAX = 100;
export const EVENTS_PER_CALENDAR_MAX = 250;

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;
const DATE_ONLY = /^(\d{4})-(\d{2})-(\d{2})$/;
const ID_SEP = "::";

const READONLY_EVENT_TYPES = new Set(["birthday", "fromGmail"]);

export function encodeEventId(calendarId, eventId) {
  return `${encodeURIComponent(calendarId)}${ID_SEP}${encodeURIComponent(eventId)}`;
}

export function decodeEventId(composite, fallbackCalendar = null) {
  if (typeof composite !== "string" || !composite) {
    throw new Error("event id is required");
  }
  const idx = composite.indexOf(ID_SEP);
  if (idx > 0) {
    const cal = decodeURIComponent(composite.slice(0, idx));
    const ev = decodeURIComponent(composite.slice(idx + ID_SEP.length));
    if (cal && ev) return { calendarId: cal, eventId: ev };
  }
  if (fallbackCalendar) {
    return { calendarId: fallbackCalendar, eventId: composite };
  }
  return { calendarId: "primary", eventId: composite };
}

export function utcMsToDateOnly(ms) {
  const d = new Date(ms);
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;
}

export function dateOnlyToUtcMs(ymd) {
  const m = typeof ymd === "string" ? DATE_ONLY.exec(ymd.trim()) : null;
  if (!m) return null;
  return Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
}

export function googleCalendarToSource(entry, hiddenSet = new Set()) {
  if (!entry || typeof entry !== "object" || typeof entry.id !== "string" || !entry.id) return null;
  const id = entry.id;
  const name = (typeof entry.summaryOverride === "string" && entry.summaryOverride.trim())
    || (typeof entry.summary === "string" && entry.summary.trim())
    || id;
  const color = typeof entry.backgroundColor === "string" && HEX_COLOR.test(entry.backgroundColor)
    ? entry.backgroundColor.toLowerCase()
    : undefined;
  const writable = entry.accessRole === "owner" || entry.accessRole === "writer";
  const defaultShown = !entry.hidden && entry.selected !== false;
  const shown = hiddenSet.has(id) ? false : defaultShown;
  const out = { id, name, shown, writable };
  if (color) out.color = color;
  return out;
}

export function googleEventToSource(calendarId, raw, calendarWritable = true) {
  if (!raw || typeof raw !== "object") return null;
  if (raw.status === "cancelled") return null;
  if (typeof raw.id !== "string" || !raw.id) return null;

  let start = null;
  let end = null;
  let allDay = false;

  if (typeof raw.start?.date === "string") {
    start = dateOnlyToUtcMs(raw.start.date);
    end = typeof raw.end?.date === "string" ? dateOnlyToUtcMs(raw.end.date) : null;
    if (start === null) return null;
    if (end === null || end <= start) end = start + DAY_MS;
    allDay = true;
  } else if (typeof raw.start?.dateTime === "string") {
    start = Date.parse(raw.start.dateTime);
    end = typeof raw.end?.dateTime === "string" ? Date.parse(raw.end.dateTime) : start;
    if (!Number.isFinite(start)) return null;
    if (!Number.isFinite(end) || end < start) end = start;
    allDay = false;
  } else {
    return null;
  }

  const title = typeof raw.summary === "string" && raw.summary.trim() ? raw.summary.trim() : "(No title)";
  const attendees = Array.isArray(raw.attendees)
    ? raw.attendees
        .map((a) => (typeof a?.email === "string" ? a.email.trim() : ""))
        .filter(Boolean)
    : [];
  const writable = !!calendarWritable && !raw.locked && !READONLY_EVENT_TYPES.has(raw.eventType);

  const out = {
    id: encodeEventId(calendarId, raw.id),
    calendar: calendarId,
    title,
    start,
    end,
    allDay,
    writable,
  };
  if (typeof raw.location === "string" && raw.location.trim()) out.location = raw.location.trim();
  if (typeof raw.description === "string" && raw.description.trim()) out.notes = raw.description.trim();
  if (attendees.length) out.attendees = attendees;
  return out;
}

export function sourceInputToGoogleBody(input, isPatch = false) {
  const body = {};
  if (!isPatch || input.title !== undefined) {
    const title = typeof input.title === "string" ? input.title.trim() : "";
    if (!title) throw new Error("title is required");
    body.summary = title;
  }
  if (!isPatch || input.start !== undefined || input.end !== undefined || input.allDay !== undefined) {
    if (typeof input.start !== "number" || typeof input.end !== "number" || !Number.isFinite(input.start) || !Number.isFinite(input.end)) {
      if (!isPatch || input.start !== undefined || input.end !== undefined) {
        throw new Error("start and end must be UTC epoch milliseconds");
      }
    } else {
      if (input.end <= input.start) throw new Error("end must be after start");
      if (input.allDay) {
        const startDate = utcMsToDateOnly(input.start);
        let endDate = utcMsToDateOnly(input.end);
        if (endDate <= startDate) endDate = utcMsToDateOnly(input.start + DAY_MS);
        body.start = { date: startDate };
        body.end = { date: endDate };
      } else {
        body.start = { dateTime: new Date(input.start).toISOString() };
        body.end = { dateTime: new Date(input.end).toISOString() };
      }
    }
  }
  if (input.location !== undefined) body.location = typeof input.location === "string" ? input.location.trim() : "";
  if (input.notes !== undefined) body.description = typeof input.notes === "string" ? input.notes.trim() : "";
  if (Array.isArray(input.attendees)) {
    body.attendees = input.attendees
      .map((a) => (typeof a === "string" ? a.trim() : ""))
      .filter(Boolean)
      .map((email) => ({ email }));
  }
  return body;
}

export function googleErrorMessage(status, text, isWrite = false) {
  let parsed = null;
  try {
    parsed = JSON.parse(text);
  } catch {}
  const err = parsed?.error ?? parsed;
  const reasons = Array.isArray(err?.errors) ? err.errors.map((e) => e?.reason).filter(Boolean) : [];
  const msg = typeof err?.message === "string" ? err.message : "";
  const statusStr = typeof err?.status === "string" ? err.status : "";

  if (status === 401) {
    return "Google rejected the access token. Reconnect Google in Settings -> Connections.";
  }
  if (status === 403) {
    if (
      reasons.includes("insufficientPermissions")
      || statusStr === "PERMISSION_DENIED" && /insufficient|scope/i.test(msg)
      || /insufficient authentication scopes/i.test(msg)
    ) {
      return isWrite
        ? "This Google connection is read-only. Reconnect Google with Read and write in Settings -> Connections to create, update, or delete events."
        : "This Google connection does not include Calendar permission. Reconnect Google in Settings -> Connections and leave Calendar ticked.";
    }
    if (reasons.includes("forbidden") || reasons.includes("requiredAccessLevel")) {
      return isWrite
        ? "You do not have write permission on this Google calendar."
        : "You do not have permission to read this Google calendar.";
    }
    if (reasons.includes("rateLimitExceeded") || reasons.includes("userRateLimitExceeded")) {
      return "Google Calendar rate limit reached. Try again in a moment.";
    }
  }
  if (status === 404 || status === 410) {
    return "That Google Calendar or event was not found.";
  }
  if (msg) return `Google Calendar (${status}): ${msg}`;
  return `Google Calendar answered HTTP ${status}.`;
}

async function googleRequest(job, path, { method = "GET", body = null, isWrite = false } = {}) {
  const headers = { authorization: AUTH_HEADER };
  const init = { method, headers };
  if (body !== null) {
    headers["content-type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  const resp = await job.fetch(`${GOOGLE_API}${path}`, init);
  if (resp.status >= 200 && resp.status < 300) {
    if (resp.status === 204) return null;
    const text = resp.text();
    return text ? JSON.parse(text) : null;
  }
  const err = new Error(googleErrorMessage(resp.status, resp.text(), isWrite));
  err.status = resp.status;
  throw err;
}

function sendUpdatesParam(input) {
  if (input.sendUpdates === "all" || input.sendUpdates === "externalOnly" || input.sendUpdates === "none") {
    return input.sendUpdates;
  }
  return Array.isArray(input.attendees) && input.attendees.length > 0 ? "all" : "none";
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // Stores ONLY sub-calendar hide/show preference IDs; zero external event data.
    ctx.storage.sql.exec(
      "CREATE TABLE IF NOT EXISTS hidden_calendars (id TEXT PRIMARY KEY)",
    );
  }

  preferences() {
    const rows = this.ctx.storage.sql.exec("SELECT id FROM hidden_calendars ORDER BY id").toArray();
    return { hidden: rows.map((r) => r.id) };
  }

  set_calendar_shown({ id, shown }) {
    const clean = typeof id === "string" ? id.trim() : "";
    if (!clean) throw new Error("calendar id is required");
    if (shown) {
      this.ctx.storage.sql.exec("DELETE FROM hidden_calendars WHERE id = ?", clean);
    } else {
      const count = this.ctx.storage.sql.exec("SELECT COUNT(*) AS n FROM hidden_calendars").one().n;
      if (count >= HIDDEN_MAX) throw new Error(`at most ${HIDDEN_MAX} hidden calendars`);
      this.ctx.storage.sql.exec("INSERT OR IGNORE INTO hidden_calendars (id) VALUES (?)", clean);
    }
    return { id: clean, shown: !!shown };
  }

  async calendars(_input, job) {
    const prefs = await job.call("preferences", {});
    const hiddenSet = new Set(Array.isArray(prefs?.hidden) ? prefs.hidden : []);
    const data = await googleRequest(job, "/users/me/calendarList?minAccessRole=reader&maxResults=250");
    const items = Array.isArray(data?.items) ? data.items : [];
    const calendars = [];
    for (const item of items) {
      const mapped = googleCalendarToSource(item, hiddenSet);
      if (mapped) calendars.push(mapped);
    }
    const anyWritable = calendars.some((c) => c.writable);
    return {
      calendars,
      capabilities: {
        create: anyWritable,
        update: anyWritable,
        delete: anyWritable,
      },
    };
  }

  async events({ from, to, calendars: requested }, job) {
    if (typeof from !== "number" || typeof to !== "number" || !Number.isFinite(from) || !Number.isFinite(to) || to <= from) {
      throw new Error("from and to must be UTC epoch ms with to > from");
    }
    if (to - from > RANGE_MAX_MS) {
      throw new Error("date range is at most 400 days");
    }

    const prefs = await job.call("preferences", {});
    const hiddenSet = new Set(Array.isArray(prefs?.hidden) ? prefs.hidden : []);
    const listData = await googleRequest(job, "/users/me/calendarList?minAccessRole=reader&maxResults=250");
    const allCals = (Array.isArray(listData?.items) ? listData.items : [])
      .map((item) => googleCalendarToSource(item, hiddenSet))
      .filter(Boolean);

    let targets;
    if (Array.isArray(requested) && requested.length > 0) {
      const want = new Set(requested);
      targets = allCals.filter((c) => want.has(c.id));
    } else {
      targets = allCals.filter((c) => c.shown);
    }
    targets = targets.slice(0, CALENDARS_QUERY_MAX);

    const timeMin = encodeURIComponent(new Date(from).toISOString());
    const timeMax = encodeURIComponent(new Date(to).toISOString());
    const events = [];

    for (const cal of targets) {
      const path = `/calendars/${encodeURIComponent(cal.id)}/events?singleEvents=true&orderBy=startTime&timeMin=${timeMin}&timeMax=${timeMax}&maxResults=${EVENTS_PER_CALENDAR_MAX}`;
      const data = await googleRequest(job, path);
      const items = Array.isArray(data?.items) ? data.items : [];
      for (const raw of items) {
        const mapped = googleEventToSource(cal.id, raw, cal.writable);
        if (mapped && mapped.end > from && mapped.start < to) {
          events.push(mapped);
        }
      }
    }

    events.sort((a, b) => a.start - b.start || b.end - a.end || (a.id < b.id ? -1 : 1));
    return { events };
  }

  async add(input, job) {
    const calendarId = typeof input.calendar === "string" && input.calendar.trim() ? input.calendar.trim() : "primary";
    const body = sourceInputToGoogleBody(input, false);
    const sendUpdates = sendUpdatesParam(input);
    const created = await googleRequest(
      job,
      `/calendars/${encodeURIComponent(calendarId)}/events?sendUpdates=${sendUpdates}`,
      { method: "POST", body, isWrite: true },
    );
    const event = googleEventToSource(calendarId, created, true);
    if (!event) throw new Error("Google Calendar returned an unreadable event.");
    return { id: event.id, event };
  }

  async change(input, job) {
    const { calendarId, eventId } = decodeEventId(input.id, input.calendar);
    let targetCalendar = calendarId;
    if (typeof input.calendar === "string" && input.calendar.trim() && input.calendar.trim() !== calendarId) {
      const dest = input.calendar.trim();
      await googleRequest(
        job,
        `/calendars/${encodeURIComponent(calendarId)}/events/${encodeURIComponent(eventId)}/move?destination=${encodeURIComponent(dest)}&sendUpdates=${sendUpdatesParam(input)}`,
        { method: "POST", isWrite: true },
      );
      targetCalendar = dest;
    }
    const body = sourceInputToGoogleBody(input, true);
    const updated = Object.keys(body).length > 0
      ? await googleRequest(
          job,
          `/calendars/${encodeURIComponent(targetCalendar)}/events/${encodeURIComponent(eventId)}?sendUpdates=${sendUpdatesParam(input)}`,
          { method: "PATCH", body, isWrite: true },
        )
      : await googleRequest(
          job,
          `/calendars/${encodeURIComponent(targetCalendar)}/events/${encodeURIComponent(eventId)}`,
        );
    const event = googleEventToSource(targetCalendar, updated, true);
    if (!event) throw new Error("Google Calendar returned an unreadable event.");
    return { event };
  }

  async remove(input, job) {
    const { calendarId, eventId } = decodeEventId(input.id, input.calendar);
    const sendUpdates = sendUpdatesParam(input);
    try {
      await googleRequest(
        job,
        `/calendars/${encodeURIComponent(calendarId)}/events/${encodeURIComponent(eventId)}?sendUpdates=${sendUpdates}`,
        { method: "DELETE", isWrite: true },
      );
      return { removed: 1 };
    } catch (e) {
      if (e?.status === 404 || e?.status === 410) {
        return { removed: 0 };
      }
      throw e;
    }
  }
}
