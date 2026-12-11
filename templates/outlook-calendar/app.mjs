// Live Outlook / Microsoft 365 Calendar connector implementing Calendar Source v1
// (FIN-1103; docs/calendar-source.md).
//
// Outlook / Microsoft 365 remains the sole source of record:
// - Reads and writes go live to Microsoft Graph v1.0 through `job.fetch`
//   and the owner's lent Microsoft 365 connection (`{{MICROSOFT_TOKEN}}`, FIN-1101).
// - Zero SQLite tables: job outputs are declared `ephemeral: true` so the
//   platform scrubs `runs.output` after the short delivery window.
import { DurableObject } from "cloudflare:workers";

export const GRAPH_API = "https://graph.microsoft.com/v1.0";
export const AUTH_HEADER = "Bearer {{MICROSOFT_TOKEN}}";
export const PREFER_UTC = 'outlook.timezone="UTC"';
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

export function deterministicTransactionId(job, input = null) {
  const scope = job?.runKey
    ? `key:${job.runKey}`
    : job?.run != null
      ? `frag:${job?.fragment || ""}:run:${job.run}`
      : null;
  if (!scope) return null;
  const cal = typeof input?.calendar === "string" && input.calendar.trim() ? input.calendar.trim() : "default";
  const title = typeof input?.title === "string" ? input.title.trim() : "";
  const seed = `${scope}|${cal}|${title}|${input?.start ?? 0}|${input?.end ?? 0}|${Boolean(input?.allDay)}`;
  return `frag-${stableHex128(seed)}`;
}

const GRAPH_ORIGIN = new URL(GRAPH_API).origin;
const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;
const DATE_PREFIX = /^(\d{4})-(\d{2})-(\d{2})/;
const HAS_OFFSET = /(?:[zZ]|[+-]\d{2}:?\d{2})$/;
const ID_SEP = "::";

const GRAPH_NAMED_COLORS = {
  lightblue: "#4a90d9",
  lightgreen: "#3aa675",
  lightorange: "#e08b4f",
  lightgray: "#8d949e",
  lightyellow: "#d9b44a",
  lightteal: "#38a3a5",
  lightpink: "#d97ba3",
  lightbrown: "#a67c52",
  lightred: "#d96b6b",
};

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
  return { calendarId: "default", eventId: composite };
}

export function utcMsToDateOnly(ms) {
  const d = new Date(ms);
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`;
}

export function parseGraphDateTime(dt, isAllDay = false) {
  const raw = typeof dt?.dateTime === "string" ? dt.dateTime.trim() : "";
  if (!raw) return null;
  if (isAllDay) {
    const m = DATE_PREFIX.exec(raw);
    return m ? Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : null;
  }
  const iso = HAS_OFFSET.test(raw) ? raw : `${raw}Z`;
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : null;
}

export function graphColorToHex(entry) {
  if (typeof entry?.hexColor === "string" && HEX_COLOR.test(entry.hexColor.trim())) {
    return entry.hexColor.trim().toLowerCase();
  }
  if (typeof entry?.color === "string") {
    const mapped = GRAPH_NAMED_COLORS[entry.color.trim().toLowerCase()];
    if (mapped) return mapped;
  }
  return undefined;
}

export function graphCalendarToSource(entry) {
  if (!entry || typeof entry !== "object" || typeof entry.id !== "string" || !entry.id) return null;
  const id = entry.id;
  const name = (typeof entry.name === "string" && entry.name.trim()) || id;
  const color = graphColorToHex(entry);
  const writable = entry.canEdit === true;
  const out = { id, name, shown: true, writable };
  if (color) out.color = color;
  return out;
}

export function graphEventToSource(calendarId, raw, calendarWritable = true) {
  if (!raw || typeof raw !== "object") return null;
  if (raw.isCancelled === true) return null;
  if (typeof raw.id !== "string" || !raw.id) return null;

  const allDay = raw.isAllDay === true;
  const start = parseGraphDateTime(raw.start, allDay);
  if (start === null) return null;
  let end = parseGraphDateTime(raw.end, allDay);
  if (allDay) {
    if (end === null || end <= start) end = start + DAY_MS;
  } else if (end === null || end < start) {
    end = start;
  }

  const title = typeof raw.subject === "string" && raw.subject.trim() ? raw.subject.trim() : "(No title)";
  const location = typeof raw.location?.displayName === "string" ? raw.location.displayName.trim() : "";
  const bodyText = raw.body?.contentType?.toLowerCase() === "text" && typeof raw.body?.content === "string"
    ? raw.body.content.trim()
    : typeof raw.bodyPreview === "string"
      ? raw.bodyPreview.trim()
      : "";
  const attendees = Array.isArray(raw.attendees)
    ? raw.attendees
        .map((a) => (typeof a?.emailAddress?.address === "string" ? a.emailAddress.address.trim() : ""))
        .filter(Boolean)
    : [];

  const out = {
    id: encodeEventId(calendarId, raw.id),
    calendar: calendarId,
    title,
    start,
    end,
    allDay,
    writable: !!calendarWritable,
  };
  if (location) out.location = location;
  if (bodyText) out.notes = bodyText;
  if (attendees.length) out.attendees = attendees;
  return out;
}

export function sourceInputToGraphBody(input, isPatch = false) {
  const body = {};
  if (!isPatch || input.title !== undefined) {
    const title = typeof input.title === "string" ? input.title.trim() : "";
    if (!title) throw new Error("title is required");
    body.subject = title;
  }
  if (!isPatch || input.start !== undefined || input.end !== undefined || input.allDay !== undefined) {
    if (typeof input.start !== "number" || typeof input.end !== "number" || !Number.isFinite(input.start) || !Number.isFinite(input.end)) {
      throw new Error("start and end must be UTC epoch milliseconds");
    }
    if (input.end <= input.start) throw new Error("end must be after start");
    const allDay = !!input.allDay;
    body.isAllDay = allDay;
    if (allDay) {
      const startDate = utcMsToDateOnly(input.start);
      let endDate = utcMsToDateOnly(input.end);
      if (endDate <= startDate) endDate = utcMsToDateOnly(input.start + DAY_MS);
      body.start = { dateTime: `${startDate}T00:00:00`, timeZone: "UTC" };
      body.end = { dateTime: `${endDate}T00:00:00`, timeZone: "UTC" };
    } else {
      body.start = { dateTime: new Date(input.start).toISOString().replace(/Z$/, ""), timeZone: "UTC" };
      body.end = { dateTime: new Date(input.end).toISOString().replace(/Z$/, ""), timeZone: "UTC" };
    }
  }
  if (input.location !== undefined) {
    body.location = { displayName: typeof input.location === "string" ? input.location.trim() : "" };
  }
  if (input.notes !== undefined) {
    body.body = { contentType: "text", content: typeof input.notes === "string" ? input.notes.trim() : "" };
  }
  if (Array.isArray(input.attendees)) {
    body.attendees = input.attendees
      .map((a) => (typeof a === "string" ? a.trim() : ""))
      .filter(Boolean)
      .map((address) => ({ emailAddress: { address }, type: "required" }));
  }
  return body;
}

export function graphErrorMessage(status, text, isWrite = false) {
  let parsed = null;
  try {
    parsed = JSON.parse(text);
  } catch {}
  const err = parsed?.error ?? parsed;
  const code = typeof err?.code === "string" ? err.code : "";
  const msg = typeof err?.message === "string" ? err.message : "";

  if (status === 401 || code === "InvalidAuthenticationToken") {
    return "Microsoft rejected the access token. Reconnect Microsoft 365 in Settings -> Connections.";
  }
  if (status === 403 || code === "ErrorAccessDenied" || code === "Authorization_RequestDenied" || code === "AccessDenied") {
    return isWrite
      ? "This Microsoft 365 connection cannot modify this calendar. Reconnect Microsoft 365 with Read and write in Settings -> Connections, or check that your tenant allows calendar edits."
      : "This Microsoft 365 connection does not have permission to read this calendar. Reconnect Microsoft 365 in Settings -> Connections or check your tenant admin consent.";
  }
  if (status === 404 || status === 410 || code === "ErrorItemNotFound") {
    return "That Outlook calendar or event was not found.";
  }
  if (status === 429 || code === "ApplicationThrottled") {
    return "Microsoft Graph rate limit reached. Try again in a moment.";
  }
  if (msg) return `Microsoft Graph (${status}): ${msg}`;
  return `Microsoft Graph answered HTTP ${status}.`;
}

function nextLinkToUrl(nextLink) {
  if (typeof nextLink !== "string" || !nextLink.trim()) return null;
  try {
    const parsed = new URL(nextLink, GRAPH_API);
    if (parsed.origin !== GRAPH_ORIGIN) return null;
    return parsed.toString();
  } catch {
    return null;
  }
}

async function graphRequest(job, pathOrUrl, { method = "GET", body = null, isWrite = false, onScopes } = {}) {
  const url = pathOrUrl.startsWith("https://") ? pathOrUrl : `${GRAPH_API}${pathOrUrl}`;
  const headers = {
    authorization: AUTH_HEADER,
    prefer: PREFER_UTC,
  };
  const init = { method, headers };
  if (body !== null) {
    headers["content-type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  const resp = await job.fetch(url, init);
  if (resp.status >= 200 && resp.status < 300) {
    onScopes?.(resp.connectionScopes);
    if (resp.status === 204) return null;
    const text = resp.text();
    return text ? JSON.parse(text) : null;
  }
  const err = new Error(graphErrorMessage(resp.status, resp.text(), isWrite));
  err.status = resp.status;
  throw err;
}

function eventPath(calendarId, eventId = null) {
  const base = calendarId && calendarId !== "default"
    ? `/me/calendars/${encodeURIComponent(calendarId)}/events`
    : "/me/events";
  return eventId ? `${base}/${encodeURIComponent(eventId)}` : base;
}

async function listAllCalendars(job) {
  const items = [];
  // Calendar ownership alone cannot grant the connection write access.
  let canWrite = true;
  const onScopes = (scopes) => {
    if (scopes && !scopes.includes("https://graph.microsoft.com/Calendars.ReadWrite")) canWrite = false;
  };
  let url = "/me/calendars?$top=250&$select=id,name,hexColor,color,canEdit,isDefaultCalendar";
  let truncated = false;
  for (let page = 0; page < PAGES_MAX && url; page++) {
    const data = await graphRequest(job, url, { onScopes });
    if (Array.isArray(data?.value)) items.push(...data.value);
    const next = nextLinkToUrl(data?.["@odata.nextLink"]);
    if (!next) break;
    url = next;
    if (page === PAGES_MAX - 1) truncated = true;
  }
  const calendars = items.map(graphCalendarToSource).filter(Boolean);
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

    const startDateTime = encodeURIComponent(new Date(from).toISOString());
    const endDateTime = encodeURIComponent(new Date(to).toISOString());
    const events = [];
    let outBytes = 32;
    let budgetHit = false;

    for (const cal of targets) {
      if (budgetHit) break;
      let url = `/me/calendars/${encodeURIComponent(cal.id)}/calendarView?startDateTime=${startDateTime}&endDateTime=${endDateTime}&$top=${EVENTS_PER_CALENDAR_MAX}&$select=id,subject,start,end,isAllDay,isCancelled,location,bodyPreview,body,attendees,type`;
      for (let page = 0; page < PAGES_MAX && url; page++) {
        if (budgetHit) break;
        const data = await graphRequest(job, url);
        const items = Array.isArray(data?.value) ? data.value : [];
        for (const raw of items) {
          const mapped = graphEventToSource(cal.id, raw, cal.writable);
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
        const next = nextLinkToUrl(data?.["@odata.nextLink"]);
        if (!next) break;
        url = next;
        if (page === PAGES_MAX - 1) truncated = true;
      }
    }

    events.sort((a, b) => a.start - b.start || b.end - a.end || (a.id < b.id ? -1 : 1));
    const out = { events };
    if (truncated) out.truncated = true;
    return out;
  }

  async add(input, job) {
    const calendarId = typeof input.calendar === "string" && input.calendar.trim() ? input.calendar.trim() : "default";
    const body = sourceInputToGraphBody(input, false);
    const txId = deterministicTransactionId(job, { ...input, calendar: calendarId });
    if (txId) body.transactionId = txId;
    const created = await graphRequest(job, eventPath(calendarId), { method: "POST", body, isWrite: true });
    const event = graphEventToSource(calendarId, created, true);
    if (!event) throw new Error("Microsoft Graph returned an unreadable event.");
    return { id: event.id, event };
  }

  async change(input, job) {
    const { calendarId, eventId } = decodeEventId(input.id, input.calendar);
    if (typeof input.calendar === "string" && input.calendar.trim() && input.calendar.trim() !== calendarId) {
      throw new Error("Moving an existing event between Outlook calendars is not supported by Microsoft Graph.");
    }
    const merged = { ...input };
    if (merged.start !== undefined && merged.end !== undefined && merged.end <= merged.start) {
      throw new Error("end must be after start");
    }
    const needsExisting =
      (merged.start !== undefined || merged.end !== undefined || merged.allDay !== undefined)
      && (merged.start === undefined || merged.end === undefined || merged.allDay === undefined);
    if (needsExisting) {
      const existingRaw = await graphRequest(job, eventPath(calendarId, eventId));
      const existing = graphEventToSource(calendarId, existingRaw, true);
      if (!existing) throw new Error("Outlook event could not be read for partial update.");
      if (merged.start === undefined) merged.start = existing.start;
      if (merged.end === undefined) merged.end = existing.end;
      if (merged.allDay === undefined) merged.allDay = existing.allDay;
    }
    const body = sourceInputToGraphBody(merged, true);
    const updated = Object.keys(body).length > 0
      ? await graphRequest(job, eventPath(calendarId, eventId), { method: "PATCH", body, isWrite: true })
      : await graphRequest(job, eventPath(calendarId, eventId));
    const event = graphEventToSource(calendarId, updated, true);
    if (!event) throw new Error("Microsoft Graph returned an unreadable event.");
    return { event };
  }

  async remove(input, job) {
    const { calendarId, eventId } = decodeEventId(input.id, input.calendar);
    try {
      await graphRequest(job, eventPath(calendarId, eventId), { method: "DELETE", isWrite: true });
      return { removed: 1 };
    } catch (err) {
      if (err?.status === 404 || err?.status === 410) return { removed: 0 };
      throw err;
    }
  }
}
