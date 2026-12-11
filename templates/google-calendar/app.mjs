// Live Google Calendar connector implementing Calendar Source v1
// (FIN-1102; docs/calendar-source.md).
//
// Google Calendar remains the sole source of record:
// - Reads and writes go live to Google Calendar API v3 through `job.fetch`
//   and the owner's lent Google connection (`{{GOOGLE_TOKEN}}`, FIN-1101).
// - Zero SQLite tables: job outputs are declared `ephemeral: true` so the
//   platform scrubs `runs.output` after the short delivery window.
import { DurableObject } from "cloudflare:workers";

export const GOOGLE_API = "https://www.googleapis.com/calendar/v3";
export const AUTH_HEADER = "Bearer {{GOOGLE_TOKEN}}";
export const DAY_MS = 86_400_000;
export const RANGE_MAX_MS = 400 * DAY_MS;
export const CALENDARS_QUERY_MAX = 32;
export const EVENTS_PER_CALENDAR_MAX = 250;
export const PAGES_MAX = 4;
export const OUTPUT_MAX_BYTES = 900_000;

const UTF8 = new TextEncoder();

function stableHex128(text) {
  const seeds = [0x811c9dc5, 0x9e3779b9, 0x85ebca6b, 0xc2b2ae35];
  const primes = [0x01000193, 0x010001b5, 0x010001cb, 0x010001e3];
  const bytes = UTF8.encode(String(text));
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i];
    for (let k = 0; k < 4; k++) {
      seeds[k] = Math.imul((seeds[k] ^ (b + k * 31)) >>> 0, primes[k]) >>> 0;
      seeds[k] = ((seeds[k] << 13) | (seeds[k] >>> 19)) >>> 0;
    }
  }
  return seeds.map((n) => (n >>> 0).toString(16).padStart(8, "0")).join("");
}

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

export function deterministicGoogleEventId(jobOrRun, input = null) {
  let scope = null;
  if (jobOrRun && typeof jobOrRun === "object") {
    if (jobOrRun.runKey) scope = `key:${jobOrRun.runKey}`;
    else if (jobOrRun.run != null) scope = `frag:${jobOrRun.fragment || ""}:run:${jobOrRun.run}`;
  } else if (jobOrRun != null) {
    scope = `run:${jobOrRun}`;
  }
  if (!scope) return null;
  const cal = typeof input?.calendar === "string" && input.calendar.trim() ? input.calendar.trim() : "primary";
  const title = typeof input?.title === "string" ? input.title.trim() : "";
  const seed = `${scope}|${cal}|${title}|${input?.start ?? 0}|${input?.end ?? 0}|${Boolean(input?.allDay)}`;
  // Hex characters [0-9a-f] are a valid subset of Google Calendar's RFC 4648 base32hex [0-9a-v] (len 32).
  return `frag${stableHex128(seed).slice(0, 28)}`;
}

function sameCreatedEvent(event, input) {
  if (!event) return false;
  const title = typeof input?.title === "string" ? input.title.trim() : "";
  if (String(event.title || "").trim() !== title) return false;
  if (input?.allDay) {
    // Match sourceInputToGoogleBody normalization: same-day all-day end is sent as next UTC day.
    const wantStart = utcMsToDateOnly(input.start);
    const rawEnd = utcMsToDateOnly(input.end);
    const wantEnd = rawEnd > wantStart ? rawEnd : utcMsToDateOnly(input.start + DAY_MS);
    return Boolean(event.allDay)
      && utcMsToDateOnly(event.start) === wantStart
      && utcMsToDateOnly(event.end) === wantEnd;
  }
  // Google preserves milliseconds when present or truncates to whole seconds (.000);
  // reject any response carrying a different non-zero millisecond fraction (Council A32/S14).
  const sameMs = (got, want) =>
    got === want || (got % 1000 === 0 && Math.floor(want / 1000) * 1000 === got);
  return !event.allDay && sameMs(event.start, input.start) && sameMs(event.end, input.end);
}

export function googleCalendarToSource(entry) {
  if (!entry || typeof entry !== "object" || typeof entry.id !== "string" || !entry.id) return null;
  const id = entry.id;
  const name = (typeof entry.summaryOverride === "string" && entry.summaryOverride.trim())
    || (typeof entry.summary === "string" && entry.summary.trim())
    || id;
  const color = typeof entry.backgroundColor === "string" && HEX_COLOR.test(entry.backgroundColor)
    ? entry.backgroundColor.toLowerCase()
    : undefined;
  const writable = entry.accessRole === "owner" || entry.accessRole === "writer";
  const shown = !entry.hidden && entry.selected !== false;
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
      throw new Error("start and end must be UTC epoch milliseconds");
    }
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
      || (statusStr === "PERMISSION_DENIED" && /insufficient|scope/i.test(msg))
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

async function googleRequest(job, path, { method = "GET", body = null, isWrite = false, onScopes } = {}) {
  const headers = { authorization: AUTH_HEADER };
  const init = { method, headers };
  if (body !== null) {
    headers["content-type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  const resp = await job.fetch(`${GOOGLE_API}${path}`, init);
  if (resp.status >= 200 && resp.status < 300) {
    onScopes?.(resp.connectionScopes);
    if (resp.status === 204) return null;
    const text = resp.text();
    return text ? JSON.parse(text) : null;
  }
  const err = new Error(googleErrorMessage(resp.status, resp.text(), isWrite));
  err.status = resp.status;
  throw err;
}

export function sendUpdatesParam(input, mode = "change") {
  if (input.sendUpdates === "all" || input.sendUpdates === "externalOnly" || input.sendUpdates === "none") {
    return input.sendUpdates;
  }
  if (typeof input.notify === "boolean") {
    return input.notify ? "all" : "none";
  }
  if (mode === "add") {
    return Array.isArray(input.attendees) && input.attendees.length > 0 ? "all" : "none";
  }
  return "none";
}

async function listAllCalendars(job) {
  const items = [];
  // Calendar ownership alone cannot grant the connection write access.
  let canWrite = true;
  const onScopes = (scopes) => {
    if (scopes && !scopes.includes("https://www.googleapis.com/auth/calendar")) canWrite = false;
  };
  let pageToken = "";
  let truncated = false;
  for (let page = 0; page < PAGES_MAX; page++) {
    const suffix = pageToken ? `&pageToken=${encodeURIComponent(pageToken)}` : "";
    const data = await googleRequest(job, `/users/me/calendarList?minAccessRole=reader&maxResults=250${suffix}`, { onScopes });
    if (Array.isArray(data?.items)) items.push(...data.items);
    if (!data?.nextPageToken) break;
    pageToken = data.nextPageToken;
    if (page === PAGES_MAX - 1) truncated = true;
  }
  const calendars = items.map(googleCalendarToSource).filter(Boolean);
  if (!canWrite) for (const cal of calendars) cal.writable = false;
  return { calendars, truncated };
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
  }

  async calendars(_input, job) {
    const { calendars, truncated } = await listAllCalendars(job);
    const anyWritable = calendars.some((c) => c.writable);
    const out = {
      calendars,
      capabilities: {
        create: anyWritable,
        update: anyWritable,
        delete: anyWritable,
        notify: true,
      },
    };
    if (truncated) out.truncated = true;
    return out;
  }

  async events({ from, to, calendars: requested }, job) {
    if (typeof from !== "number" || typeof to !== "number" || !Number.isFinite(from) || !Number.isFinite(to) || to <= from) {
      throw new Error("from and to must be UTC epoch ms with to > from");
    }
    if (to - from > RANGE_MAX_MS) {
      throw new Error("date range is at most 400 days");
    }

    const { calendars: allCals, truncated: calListTruncated } = await listAllCalendars(job);
    let truncated = calListTruncated;

    let targets;
    if (Array.isArray(requested)) {
      const want = new Set(requested);
      targets = allCals.filter((c) => want.has(c.id));
    } else {
      targets = allCals.filter((c) => c.shown);
    }
    if (targets.length > CALENDARS_QUERY_MAX) {
      targets = targets.slice(0, CALENDARS_QUERY_MAX);
      truncated = true;
    }

    const timeMin = encodeURIComponent(new Date(from).toISOString());
    const timeMax = encodeURIComponent(new Date(to).toISOString());
    const events = [];
    let outBytes = 32;
    let budgetHit = false;

    for (const cal of targets) {
      if (budgetHit) break;
      let pageToken = "";
      for (let page = 0; page < PAGES_MAX; page++) {
        if (budgetHit) break;
        const suffix = pageToken ? `&pageToken=${encodeURIComponent(pageToken)}` : "";
        const path = `/calendars/${encodeURIComponent(cal.id)}/events?singleEvents=true&orderBy=startTime&timeMin=${timeMin}&timeMax=${timeMax}&maxResults=${EVENTS_PER_CALENDAR_MAX}${suffix}`;
        const data = await googleRequest(job, path);
        const items = Array.isArray(data?.items) ? data.items : [];
        for (const raw of items) {
          const mapped = googleEventToSource(cal.id, raw, cal.writable);
          if (mapped && mapped.end > from && mapped.start < to) {
            const evBytes = UTF8.encode(JSON.stringify(mapped)).byteLength + 1;
            if (outBytes + evBytes > OUTPUT_MAX_BYTES) {
              truncated = true;
              budgetHit = true;
              break;
            }
            outBytes += evBytes;
            events.push(mapped);
          }
        }
        if (budgetHit) break;
        if (!data?.nextPageToken) break;
        pageToken = data.nextPageToken;
        if (page === PAGES_MAX - 1) truncated = true;
      }
    }

    events.sort((a, b) => a.start - b.start || b.end - a.end || (a.id < b.id ? -1 : 1));
    const out = { events };
    if (truncated) out.truncated = true;
    return out;
  }

  async add(input, job) {
    const calendarId = typeof input.calendar === "string" && input.calendar.trim() ? input.calendar.trim() : "primary";
    const body = sourceInputToGoogleBody(input, false);
    const deterministicId = deterministicGoogleEventId(job, { ...input, calendar: calendarId });
    if (deterministicId) body.id = deterministicId;
    const sendUpdates = sendUpdatesParam(input, "add");
    let created;
    try {
      created = await googleRequest(
        job,
        `/calendars/${encodeURIComponent(calendarId)}/events?sendUpdates=${sendUpdates}`,
        { method: "POST", body, isWrite: true },
      );
    } catch (err) {
      // Idempotent retry: if a prior attempt created this run's deterministic ID
      // before its response was received, verify the existing event matches our
      // input before returning it (Council F8/O14/A19/S2).
      if (err?.status === 409 && deterministicId) {
        const fetched = await googleRequest(
          job,
          `/calendars/${encodeURIComponent(calendarId)}/events/${encodeURIComponent(deterministicId)}`,
        );
        const candidate = googleEventToSource(calendarId, fetched, true);
        if (!sameCreatedEvent(candidate, input)) throw err;
        created = fetched;
      } else {
        throw err;
      }
    }
    const event = googleEventToSource(calendarId, created, true);
    if (!event) throw new Error("Google Calendar returned an unreadable event.");
    return { id: event.id, event };
  }

  async change(input, job) {
    const { calendarId, eventId } = decodeEventId(input.id, input.calendar);
    const merged = { ...input };
    if (merged.start !== undefined && merged.end !== undefined && merged.end <= merged.start) {
      throw new Error("end must be after start");
    }
    const needsExisting =
      (merged.start !== undefined || merged.end !== undefined || merged.allDay !== undefined)
      && (merged.start === undefined || merged.end === undefined || merged.allDay === undefined);
    if (needsExisting) {
      const existingRaw = await googleRequest(
        job,
        `/calendars/${encodeURIComponent(calendarId)}/events/${encodeURIComponent(eventId)}`,
      );
      const existing = googleEventToSource(calendarId, existingRaw, true);
      if (!existing) throw new Error("Google Calendar event could not be read for partial update.");
      if (merged.start === undefined) merged.start = existing.start;
      if (merged.end === undefined) merged.end = existing.end;
      if (merged.allDay === undefined) merged.allDay = existing.allDay;
    }
    // Validate the complete patch BEFORE moving across calendars (Council A18).
    const body = sourceInputToGoogleBody(merged, true);
    const sendUpdates = sendUpdatesParam(merged, "change");

    let targetCalendar = calendarId;
    if (typeof merged.calendar === "string" && merged.calendar.trim() && merged.calendar.trim() !== calendarId) {
      const dest = merged.calendar.trim();
      await googleRequest(
        job,
        `/calendars/${encodeURIComponent(calendarId)}/events/${encodeURIComponent(eventId)}/move?destination=${encodeURIComponent(dest)}&sendUpdates=${sendUpdates}`,
        { method: "POST", isWrite: true },
      );
      targetCalendar = dest;
    }

    const updated = Object.keys(body).length > 0
      ? await googleRequest(
          job,
          `/calendars/${encodeURIComponent(targetCalendar)}/events/${encodeURIComponent(eventId)}?sendUpdates=${sendUpdates}`,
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
    const sendUpdates = sendUpdatesParam(input, "remove");
    try {
      await googleRequest(
        job,
        `/calendars/${encodeURIComponent(calendarId)}/events/${encodeURIComponent(eventId)}?sendUpdates=${sendUpdates}`,
        { method: "DELETE", isWrite: true },
      );
      return { removed: 1 };
    } catch (err) {
      if (err?.status === 404 || err?.status === 410) return { removed: 0 };
      throw err;
    }
  }
}
