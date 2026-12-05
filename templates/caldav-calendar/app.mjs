// Live CalDAV (RFC 4791) Calendar connector implementing Calendar Source v1
// (FIN-1104; docs/calendar-source.md).
//
// Your CalDAV server remains the sole source of record:
// - Reads and writes go live via PROPFIND, REPORT, GET, PUT, and DELETE
//   through `job.fetch` and the owner's lent Vault secret (`{{CALDAV_BASIC}}`
//   for Basic auth, or `{{CALDAV_TOKEN}}` for Bearer auth).
// - Zero external event data or credentials are mirrored, cached, or indexed
//   in SQLite; SQLite stores only the configured calendar-home URL, auth
//   scheme, and hidden sub-calendar IDs.
import { DurableObject } from "cloudflare:workers";

export const DAY_MS = 86_400_000;
export const RANGE_MAX_MS = 400 * DAY_MS;
export const CALENDARS_QUERY_MAX = 16;
export const EVENTS_PER_CALENDAR_MAX = 500;
export const HIDDEN_MAX = 100;
export const MAX_ATTENDEES = 50;
export const DEFAULT_COLOR = "#2563eb";
const ID_SEP = "::";

const PROPFIND_CALENDARS_BODY = `<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:a="http://apple.com/ns/ical/">
  <d:prop>
    <d:resourcetype/>
    <d:displayname/>
    <a:calendar-color/>
    <d:current-user-privilege-set/>
  </d:prop>
</d:propfind>`;

function bad(message) {
  const err = new Error(message);
  err.status = 400;
  return err;
}

export function normalizeColor(value) {
  if (typeof value !== "string") return DEFAULT_COLOR;
  const trimmed = value.trim();
  if (/^#[0-9a-fA-F]{6}$/.test(trimmed)) return trimmed.toLowerCase();
  if (/^#[0-9a-fA-F]{8}$/.test(trimmed)) return trimmed.slice(0, 7).toLowerCase();
  return DEFAULT_COLOR;
}

export function normalizeAuthScheme(raw) {
  if (raw == null || raw === "") return "basic";
  if (raw === "basic" || raw === "bearer") return raw;
  throw bad("authScheme must be 'basic' or 'bearer'");
}

export function normalizeHomeUrl(raw) {
  if (typeof raw !== "string" || !raw.trim()) {
    throw bad("calendarHomeUrl is required");
  }
  let parsed;
  try {
    parsed = new URL(raw.trim());
  } catch {
    throw bad("calendarHomeUrl must be a valid URL");
  }
  const localHttp = parsed.protocol === "http:" && (parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost");
  if (parsed.protocol !== "https:" && !localHttp) {
    throw bad("calendarHomeUrl must use https://");
  }
  if (parsed.username || parsed.password) {
    throw bad("do not include credentials in calendarHomeUrl; lend CALDAV_BASIC or CALDAV_TOKEN from Vault instead");
  }
  parsed.hash = "";
  parsed.search = "";
  if (!parsed.pathname.endsWith("/")) parsed.pathname += "/";
  return parsed.toString();
}

function ensureTrailingSlash(path) {
  return path.endsWith("/") ? path : `${path}/`;
}

export function resolveSameOrigin(baseUrl, href) {
  const base = new URL(baseUrl);
  const resolved = new URL(href, base);
  if (resolved.origin !== base.origin) {
    throw bad(`CalDAV href ${href} leaves the configured server origin (${base.origin})`);
  }
  return resolved;
}

export function authHeader(authScheme) {
  return authScheme === "bearer" ? "Bearer {{CALDAV_TOKEN}}" : "Basic {{CALDAV_BASIC}}";
}

function authHint(authScheme) {
  return authScheme === "bearer"
    ? "lend CALDAV_TOKEN (Vault secret or connected account) to this app for your CalDAV host"
    : "lend CALDAV_BASIC (base64 username:app-password from Vault) to this app for your CalDAV host";
}

function readHeader(headers, name) {
  if (!headers) return null;
  if (typeof headers.get === "function") return headers.get(name);
  const lower = name.toLowerCase();
  for (const [k, v] of Object.entries(headers)) {
    if (k.toLowerCase() === lower) return v;
  }
  return null;
}

function validateRange(from, to) {
  if (!Number.isInteger(from) || !Number.isInteger(to)) throw bad("from and to must be integer UTC epoch ms");
  if (to <= from) throw bad("to must be after from");
  if (to - from > RANGE_MAX_MS) throw bad("range is at most 400 days");
}

function validateWindow(start, end) {
  if (!Number.isInteger(start) || !Number.isInteger(end)) throw bad("start and end must be integer UTC epoch ms");
  if (end <= start) throw bad("end must be after start");
}

function cleanAttendees(list) {
  if (list == null) return [];
  if (!Array.isArray(list)) throw bad("attendees must be an array of email addresses");
  const out = [];
  const seen = new Set();
  for (const raw of list) {
    if (typeof raw !== "string") throw bad("each attendee must be a string");
    const email = raw.trim().replace(/^mailto:/i, "").trim();
    if (!email) continue;
    if (email.length > 200 || /\s/.test(email) || !email.includes("@")) {
      throw bad(`attendee "${raw}" is not a valid email address`);
    }
    const key = email.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(email);
    if (out.length >= MAX_ATTENDEES) break;
  }
  return out;
}

export function encodeEventId(calendarId, resource) {
  const cal = ensureTrailingSlash(calendarId);
  const rel = resource.startsWith(cal) ? resource.slice(cal.length) : resource;
  return `${cal}${ID_SEP}${rel}`;
}

export function decodeEventId(id, fallbackCalendar = null) {
  if (typeof id !== "string" || !id.trim()) throw bad("id is required");
  const idx = id.indexOf(ID_SEP);
  if (idx === -1) {
    if (fallbackCalendar) return { calendarId: ensureTrailingSlash(fallbackCalendar), resource: id.trim() };
    throw bad("event id must include its calendar (<calendarId>::<resource>)");
  }
  const calendarId = id.slice(0, idx).trim();
  const resource = id.slice(idx + ID_SEP.length).trim();
  if (!calendarId || !resource) throw bad("event id is malformed");
  return { calendarId: ensureTrailingSlash(calendarId), resource };
}

// ---------------------------------------------------------------------------
// Minimal, namespace-agnostic XML helpers for CalDAV multistatus responses
// ---------------------------------------------------------------------------

export function unescapeXml(text) {
  if (!text) return "";
  return text
    .replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, "$1")
    .replace(/&#x([0-9a-fA-F]+);/g, (_, hex) => {
      const code = parseInt(hex, 16);
      return Number.isFinite(code) ? String.fromCodePoint(code) : "";
    })
    .replace(/&#([0-9]+);/g, (_, dec) => {
      const code = parseInt(dec, 10);
      return Number.isFinite(code) ? String.fromCodePoint(code) : "";
    })
    .replace(/&apos;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/&gt;/g, ">")
    .replace(/&lt;/g, "<")
    .replace(/&amp;/g, "&");
}

function stripXmlComments(xml) {
  return String(xml || "").replace(/<!--[\s\S]*?-->/g, "");
}

function findTagBlocks(xml, localName) {
  const re = new RegExp(
    `<(?:[A-Za-z0-9_.-]+:)?${localName}(?:\\s[^>]*)?>([\\s\\S]*?)<\\/(?:[A-Za-z0-9_.-]+:)?${localName}\\s*>`,
    "gi"
  );
  const blocks = [];
  let m;
  while ((m = re.exec(xml)) !== null) blocks.push(m[1]);
  return blocks;
}

function firstTagText(xml, localName) {
  const blocks = findTagBlocks(xml, localName);
  if (blocks.length === 0) return null;
  return unescapeXml(blocks[0]);
}

function hasLocalTag(xml, localName) {
  const re = new RegExp(`<(?:[A-Za-z0-9_.-]+:)?${localName}(?:\\s[^>]*)?\\/?>`, "i");
  return re.test(xml);
}

function okPropBlocks(responseXml) {
  const propstats = findTagBlocks(responseXml, "propstat");
  if (propstats.length === 0) return [responseXml];
  const ok = [];
  for (const ps of propstats) {
    const status = firstTagText(ps, "status") || "";
    if (/\b2\d\d\b/.test(status)) {
      const props = findTagBlocks(ps, "prop");
      if (props.length > 0) ok.push(...props);
      else ok.push(ps);
    }
  }
  return ok;
}

export function parseMultistatus(xml) {
  const cleaned = stripXmlComments(xml);
  const responses = findTagBlocks(cleaned, "response");
  const out = [];
  for (const resp of responses) {
    const hrefRaw = firstTagText(resp, "href");
    if (!hrefRaw) continue;
    const propsXml = okPropBlocks(resp).join("\n");
    const resourceType = findTagBlocks(propsXml, "resourcetype").join("\n");
    const isCalendar = hasLocalTag(resourceType, "calendar");
    const displayNameRaw = firstTagText(propsXml, "displayname");
    const colorRaw = firstTagText(propsXml, "calendar-color");
    const etagRaw = firstTagText(propsXml, "getetag");
    const calendarData = firstTagText(propsXml, "calendar-data");
    const privBlocks = findTagBlocks(propsXml, "current-user-privilege-set");
    let writable = true;
    if (privBlocks.length > 0) {
      const priv = privBlocks.join("\n");
      writable = hasLocalTag(priv, "all") || hasLocalTag(priv, "write") || hasLocalTag(priv, "write-content");
    }
    out.push({
      href: hrefRaw.trim(),
      isCalendar,
      displayName: displayNameRaw != null ? displayNameRaw.trim() : "",
      color: colorRaw != null ? colorRaw.trim() : "",
      etag: etagRaw != null ? etagRaw.trim() : null,
      calendarData: calendarData != null ? calendarData : null,
      writable,
    });
  }
  return out;
}

// ---------------------------------------------------------------------------
// RFC 5545 iCalendar (VCALENDAR / VEVENT) parser & serializer
// ---------------------------------------------------------------------------

function pad2(n) {
  return String(n).padStart(2, "0");
}

function pad4(n) {
  return String(n).padStart(4, "0");
}

export function formatIcsUtc(ms) {
  const d = new Date(ms);
  return `${pad4(d.getUTCFullYear())}${pad2(d.getUTCMonth() + 1)}${pad2(d.getUTCDate())}T${pad2(d.getUTCHours())}${pad2(d.getUTCMinutes())}${pad2(d.getUTCSeconds())}Z`;
}

export function formatIcsDate(ms) {
  const d = new Date(ms);
  return `${pad4(d.getUTCFullYear())}${pad2(d.getUTCMonth() + 1)}${pad2(d.getUTCDate())}`;
}

export function escapeIcsText(value) {
  return String(value ?? "")
    .replace(/\\/g, "\\\\")
    .replace(/\r\n|\r|\n/g, "\\n")
    .replace(/;/g, "\\;")
    .replace(/,/g, "\\,");
}

export function unescapeIcsText(value) {
  let out = "";
  const s = String(value ?? "");
  for (let i = 0; i < s.length; i++) {
    if (s[i] === "\\" && i + 1 < s.length) {
      const next = s[i + 1];
      if (next === "n" || next === "N") {
        out += "\n";
        i++;
        continue;
      }
      if (next === "\\" || next === "," || next === ";") {
        out += next;
        i++;
        continue;
      }
    }
    out += s[i];
  }
  return out;
}

function zonedWallTimeToUtcMs(y, m, d, H, M, S, tzid) {
  const guess = Date.UTC(y, m - 1, d, H, M, S);
  if (!tzid || tzid.toUpperCase() === "UTC" || tzid.toUpperCase() === "ETC/UTC") return guess;
  try {
    const fmt = new Intl.DateTimeFormat("en-US", {
      timeZone: tzid,
      hour12: false,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
    const parts = (ms) => {
      const map = {};
      for (const p of fmt.formatToParts(new Date(ms))) {
        if (p.type !== "literal") map[p.type] = Number(p.value);
      }
      const hr = map.hour === 24 ? 0 : map.hour;
      return Date.UTC(map.year, map.month - 1, map.day, hr, map.minute, map.second);
    };
    const firstOffset = parts(guess) - guess;
    const candidate = guess - firstOffset;
    const secondOffset = parts(candidate) - candidate;
    return guess - secondOffset;
  } catch {
    return guess;
  }
}

export function parseIcsDateTime(rawValue, params = {}) {
  const v = String(rawValue || "").trim();
  const isDateOnly = (params.VALUE && params.VALUE.toUpperCase() === "DATE") || /^\d{8}$/.test(v);
  if (isDateOnly) {
    const m = /^(\d{4})(\d{2})(\d{2})$/.exec(v);
    if (!m) return null;
    return {
      ms: Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])),
      allDay: true,
    };
  }
  const m = /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})(Z)?$/i.exec(v);
  if (!m) return null;
  const [, y, mo, d, H, M, S, z] = m;
  if (z) {
    return {
      ms: Date.UTC(Number(y), Number(mo) - 1, Number(d), Number(H), Number(M), Number(S)),
      allDay: false,
    };
  }
  return {
    ms: zonedWallTimeToUtcMs(Number(y), Number(mo), Number(d), Number(H), Number(M), Number(S), params.TZID),
    allDay: false,
  };
}

export function parseIcsDurationMs(raw) {
  const m = /^([+-])?P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/i.exec(String(raw || "").trim());
  if (!m) return null;
  const sign = m[1] === "-" ? -1 : 1;
  const weeks = Number(m[2] || 0);
  const days = Number(m[3] || 0);
  const hours = Number(m[4] || 0);
  const minutes = Number(m[5] || 0);
  const seconds = Number(m[6] || 0);
  const total = (((weeks * 7 + days) * 24 + hours) * 60 + minutes) * 60 + seconds;
  return total > 0 ? sign * total * 1000 : null;
}

function parseContentLine(line) {
  let inQuote = false;
  let colon = -1;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (ch === '"') inQuote = !inQuote;
    else if (ch === ":" && !inQuote) {
      colon = i;
      break;
    }
  }
  if (colon === -1) return null;
  const head = line.slice(0, colon);
  const value = line.slice(colon + 1);
  const parts = [];
  let cur = "";
  inQuote = false;
  for (let i = 0; i < head.length; i++) {
    const ch = head[i];
    if (ch === '"') {
      inQuote = !inQuote;
      cur += ch;
    } else if (ch === ";" && !inQuote) {
      parts.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  parts.push(cur);
  const name = (parts[0] || "").trim().toUpperCase();
  const params = {};
  for (let i = 1; i < parts.length; i++) {
    const eq = parts[i].indexOf("=");
    if (eq === -1) continue;
    const k = parts[i].slice(0, eq).trim().toUpperCase();
    const v = parts[i].slice(eq + 1).trim().replace(/^"(.*)"$/, "$1");
    params[k] = v;
  }
  return { name, params, value };
}

export function parseVEvents(icsText) {
  if (!icsText) return [];
  const unfolded = String(icsText).replace(/\r?\n[ \t]/g, "");
  const lines = unfolded.split(/\r?\n/);
  const events = [];
  let cur = null;
  let nestedDepth = 0;

  for (const rawLine of lines) {
    const line = rawLine.trimEnd();
    if (!line) continue;
    const upper = line.toUpperCase();
    if (upper === "BEGIN:VEVENT") {
      cur = { attendees: [] };
      nestedDepth = 0;
      continue;
    }
    if (upper === "END:VEVENT") {
      if (cur && cur.start != null && (cur.status || "").toUpperCase() !== "CANCELLED") {
        let end = cur.end;
        if (end == null && cur.durationMs != null && cur.durationMs > 0) {
          end = cur.start + cur.durationMs;
        }
        if (end == null || end <= cur.start) {
          end = cur.allDay ? cur.start + DAY_MS : cur.start + 3_600_000;
        }
        events.push({
          uid: cur.uid || "",
          title: cur.title || "(No title)",
          start: cur.start,
          end,
          allDay: Boolean(cur.allDay),
          location: cur.location || "",
          notes: cur.notes || "",
          attendees: cur.attendees,
        });
      }
      cur = null;
      nestedDepth = 0;
      continue;
    }
    if (!cur) continue;
    if (upper.startsWith("BEGIN:")) {
      nestedDepth++;
      continue;
    }
    if (upper.startsWith("END:")) {
      if (nestedDepth > 0) nestedDepth--;
      continue;
    }
    if (nestedDepth > 0) continue;

    const parsed = parseContentLine(line);
    if (!parsed) continue;
    const { name, params, value } = parsed;
    if (name === "UID") {
      cur.uid = value.trim();
    } else if (name === "SUMMARY") {
      cur.title = unescapeIcsText(value).trim();
    } else if (name === "LOCATION") {
      cur.location = unescapeIcsText(value).trim();
    } else if (name === "DESCRIPTION") {
      cur.notes = unescapeIcsText(value);
    } else if (name === "STATUS") {
      cur.status = value.trim();
    } else if (name === "DTSTART") {
      const dt = parseIcsDateTime(value, params);
      if (dt) {
        cur.start = dt.ms;
        cur.allDay = dt.allDay;
      }
    } else if (name === "DTEND") {
      const dt = parseIcsDateTime(value, params);
      if (dt) cur.end = dt.ms;
    } else if (name === "DURATION") {
      cur.durationMs = parseIcsDurationMs(value);
    } else if (name === "ATTENDEE") {
      const addr = value.trim().replace(/^mailto:/i, "").trim();
      if (addr && !cur.attendees.some((a) => a.toLowerCase() === addr.toLowerCase()) && cur.attendees.length < MAX_ATTENDEES) {
        cur.attendees.push(addr);
      }
    }
  }
  return events;
}

export function buildIcs({ uid, title, start, end, allDay, location, notes, attendees, nowMs = Date.now() }) {
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Finite//Fragment CalDAV Connector//EN",
    "BEGIN:VEVENT",
    `UID:${uid}`,
    `DTSTAMP:${formatIcsUtc(nowMs)}`,
  ];
  if (allDay) {
    const endDay = Math.max(start + DAY_MS, end);
    lines.push(`DTSTART;VALUE=DATE:${formatIcsDate(start)}`);
    lines.push(`DTEND;VALUE=DATE:${formatIcsDate(endDay)}`);
  } else {
    lines.push(`DTSTART:${formatIcsUtc(start)}`);
    lines.push(`DTEND:${formatIcsUtc(end)}`);
  }
  lines.push(`SUMMARY:${escapeIcsText(title)}`);
  if (location) lines.push(`LOCATION:${escapeIcsText(location)}`);
  if (notes) lines.push(`DESCRIPTION:${escapeIcsText(notes)}`);
  for (const addr of attendees || []) {
    lines.push(`ATTENDEE:mailto:${addr}`);
  }
  lines.push("END:VEVENT", "END:VCALENDAR", "");
  return lines.join("\r\n");
}

function buildCalendarQueryXml(from, to) {
  return `<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop>
    <d:getetag/>
    <c:calendar-data/>
  </d:prop>
  <c:filter>
    <c:comp-filter name="VCALENDAR">
      <c:comp-filter name="VEVENT">
        <c:time-range start="${formatIcsUtc(from)}" end="${formatIcsUtc(to)}"/>
      </c:comp-filter>
    </c:comp-filter>
  </c:filter>
</c:calendar-query>`;
}

// ---------------------------------------------------------------------------
// CalDAV HTTP transport through job.fetch (zero external event storage)
// ---------------------------------------------------------------------------

async function caldavFetch(job, url, { method = "GET", headers = {}, body, authScheme }) {
  const reqHeaders = {
    authorization: authHeader(authScheme),
    ...headers,
  };
  let res;
  try {
    res = await job.fetch(url, { method, headers: reqHeaders, body });
  } catch (e) {
    const msg = String(e?.message || e || "");
    if (/CALDAV_BASIC|CALDAV_TOKEN|secret|unopened|lends nothing/i.test(msg)) {
      throw new Error(`CalDAV credentials are not lent to this app: ${authHint(authScheme)} (${msg})`);
    }
    throw e;
  }
  if (res.status === 401) {
    throw new Error(`CalDAV server rejected credentials (401): check your lent ${authScheme === "bearer" ? "CALDAV_TOKEN" : "CALDAV_BASIC"} secret in Vault`);
  }
  if (res.status === 403) {
    throw new Error("CalDAV server refused this action (403): this calendar may be read-only or your account lacks write permission");
  }
  if (res.status === 412) {
    throw new Error("CalDAV event changed on the server meanwhile (412): reload Schedules and try again");
  }
  if (res.status >= 300 && res.status < 400) {
    const loc = readHeader(res.headers, "location") || "";
    throw new Error(`CalDAV server redirected (${res.status}${loc ? ` -> ${loc}` : ""}): update calendarHomeUrl to the canonical CalDAV URL`);
  }
  if (res.status < 200 || res.status >= 300) {
    const detail = (res.text() || "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim().slice(0, 200);
    throw new Error(`CalDAV ${method} failed (${res.status})${detail ? `: ${detail}` : ""}`);
  }
  return res;
}

async function loadPrefs(job) {
  const prefs = await job.call("preferences", {});
  const calendarHomeUrl = prefs?.calendarHomeUrl || null;
  const authScheme = prefs?.authScheme === "bearer" ? "bearer" : "basic";
  const hidden = new Set(Array.isArray(prefs?.hidden) ? prefs.hidden : []);
  if (!calendarHomeUrl) {
    throw new Error("CalDAV connector is not configured yet: open this app and save your CalDAV calendar-home URL");
  }
  return { calendarHomeUrl, authScheme, hidden };
}

function defaultCalendarName(pathname) {
  const trimmed = pathname.replace(/\/+$/, "");
  const last = trimmed.slice(trimmed.lastIndexOf("/") + 1);
  if (!last) return "Calendar";
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

async function discoverCalendars(job, { calendarHomeUrl, authScheme, hidden }) {
  const res = await caldavFetch(job, calendarHomeUrl, {
    method: "PROPFIND",
    headers: {
      depth: "1",
      "content-type": "application/xml; charset=utf-8",
    },
    body: PROPFIND_CALENDARS_BODY,
    authScheme,
  });
  const items = parseMultistatus(res.text());
  const seen = new Set();
  const calendars = [];
  for (const item of items) {
    if (!item.isCalendar) continue;
    let resolved;
    try {
      resolved = resolveSameOrigin(calendarHomeUrl, item.href);
    } catch {
      continue;
    }
    const id = ensureTrailingSlash(resolved.pathname);
    if (seen.has(id)) continue;
    seen.add(id);
    calendars.push({
      id,
      name: item.displayName || defaultCalendarName(id),
      color: normalizeColor(item.color),
      shown: !hidden.has(id),
      writable: Boolean(item.writable),
    });
  }
  const canWrite = calendars.some((c) => c.writable);
  return {
    calendars,
    capabilities: { create: canWrite, update: canWrite, delete: canWrite },
  };
}

function formatCalendarEvent(ev, calendarId, resource, writable) {
  const out = {
    id: encodeEventId(calendarId, resource),
    calendar: calendarId,
    title: ev.title,
    start: ev.start,
    end: ev.end,
    allDay: Boolean(ev.allDay),
    writable: Boolean(writable),
  };
  if (ev.location) out.location = ev.location;
  if (ev.notes) out.notes = ev.notes;
  if (ev.attendees && ev.attendees.length) out.attendees = ev.attendees;
  return out;
}

function generateUid() {
  const rand = Math.random().toString(16).slice(2, 10);
  return `frag-${Date.now()}-${rand}@finite.chat`;
}

// ---------------------------------------------------------------------------
// App Durable Object (SQLite holds ONLY connector config + hidden calendars)
// ---------------------------------------------------------------------------

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // Stores ONLY CalDAV URL/authScheme config and hidden sub-calendar IDs;
    // zero external event data or credentials ever touch SQLite.
    ctx.storage.sql.exec(
      `CREATE TABLE IF NOT EXISTS config (
         id INTEGER PRIMARY KEY CHECK (id = 1),
         calendar_home_url TEXT NOT NULL,
         auth_scheme TEXT NOT NULL DEFAULT 'basic'
       )`
    );
    ctx.storage.sql.exec(
      "CREATE TABLE IF NOT EXISTS hidden_calendars (id TEXT PRIMARY KEY)"
    );
  }

  preferences() {
    const rows = this.ctx.storage.sql.exec("SELECT calendar_home_url, auth_scheme FROM config WHERE id = 1").toArray();
    const row = rows[0] || null;
    const hiddenRows = this.ctx.storage.sql.exec("SELECT id FROM hidden_calendars ORDER BY id").toArray();
    return {
      calendarHomeUrl: row ? row.calendar_home_url : null,
      authScheme: row ? row.auth_scheme : "basic",
      hidden: hiddenRows.map((r) => r.id),
    };
  }

  configure({ calendarHomeUrl, authScheme }) {
    const normalizedUrl = normalizeHomeUrl(calendarHomeUrl);
    const scheme = normalizeAuthScheme(authScheme);
    this.ctx.storage.sql.exec(
      `INSERT INTO config (id, calendar_home_url, auth_scheme) VALUES (1, ?, ?)
       ON CONFLICT(id) DO UPDATE SET calendar_home_url = excluded.calendar_home_url, auth_scheme = excluded.auth_scheme`,
      normalizedUrl,
      scheme
    );
    return { calendarHomeUrl: normalizedUrl, authScheme: scheme };
  }

  set_calendar_shown({ id, shown }) {
    const clean = typeof id === "string" ? id.trim() : "";
    if (!clean) throw bad("calendar id is required");
    const calId = ensureTrailingSlash(clean);
    if (calId === "/") throw bad("calendar id is required");
    if (shown) {
      this.ctx.storage.sql.exec("DELETE FROM hidden_calendars WHERE id = ?", calId);
    } else {
      const count = this.ctx.storage.sql.exec("SELECT COUNT(*) AS n FROM hidden_calendars").one().n;
      if (count >= HIDDEN_MAX) throw bad(`at most ${HIDDEN_MAX} hidden calendars`);
      this.ctx.storage.sql.exec("INSERT OR IGNORE INTO hidden_calendars (id) VALUES (?)", calId);
    }
    return { id: calId, shown: !!shown };
  }

  async calendars(_input, job) {
    const prefs = await loadPrefs(job);
    return discoverCalendars(job, prefs);
  }

  async events({ from, to, calendars: requested }, job) {
    validateRange(from, to);
    const prefs = await loadPrefs(job);
    const discovered = await discoverCalendars(job, prefs);
    const byId = new Map(discovered.calendars.map((c) => [c.id, c]));

    let targetIds;
    if (Array.isArray(requested) && requested.length > 0) {
      targetIds = [...new Set(requested.map((r) => ensureTrailingSlash(String(r).trim())).filter((r) => r && r !== "/"))];
    } else {
      targetIds = discovered.calendars.filter((c) => c.shown).map((c) => c.id);
    }
    targetIds = targetIds.slice(0, CALENDARS_QUERY_MAX);

    const queryBody = buildCalendarQueryXml(from, to);
    const events = [];
    for (const calId of targetIds) {
      const calMeta = byId.get(calId);
      const writable = calMeta ? calMeta.writable : true;
      const calUrl = resolveSameOrigin(prefs.calendarHomeUrl, calId).toString();
      const res = await caldavFetch(job, calUrl, {
        method: "REPORT",
        headers: {
          depth: "1",
          "content-type": "application/xml; charset=utf-8",
        },
        body: queryBody,
        authScheme: prefs.authScheme,
      });
      const responses = parseMultistatus(res.text());
      let calCount = 0;
      for (const item of responses) {
        if (!item.calendarData) continue;
        let eventUrl;
        try {
          eventUrl = resolveSameOrigin(calUrl, item.href);
        } catch {
          continue;
        }
        const parsedEvents = parseVEvents(item.calendarData);
        for (const ev of parsedEvents) {
          if (ev.end <= from || ev.start >= to) continue;
          events.push(formatCalendarEvent(ev, calId, eventUrl.pathname, writable));
          calCount++;
          if (calCount >= EVENTS_PER_CALENDAR_MAX) break;
        }
        if (calCount >= EVENTS_PER_CALENDAR_MAX) break;
      }
    }

    events.sort((a, b) => a.start - b.start || a.title.localeCompare(b.title) || a.id.localeCompare(b.id));
    return { events };
  }

  async add(input, job) {
    const title = String(input.title || "").trim();
    if (!title) throw bad("title is required");
    validateWindow(input.start, input.end);
    const attendees = cleanAttendees(input.attendees);
    const prefs = await loadPrefs(job);

    let calId = input.calendar ? ensureTrailingSlash(String(input.calendar).trim()) : "";
    if (!calId || calId === "/") {
      const discovered = await discoverCalendars(job, prefs);
      const firstWritable = discovered.calendars.find((c) => c.writable);
      if (!firstWritable) throw bad("no writable CalDAV calendar found");
      calId = firstWritable.id;
    }

    const calUrl = resolveSameOrigin(prefs.calendarHomeUrl, calId).toString();
    const uid = generateUid();
    const resource = `${uid}.ics`;
    const eventUrl = resolveSameOrigin(calUrl, resource).toString();
    const allDay = Boolean(input.allDay);
    const location = typeof input.location === "string" ? input.location.trim() : "";
    const notes = typeof input.notes === "string" ? input.notes : "";

    const ics = buildIcs({
      uid,
      title,
      start: input.start,
      end: input.end,
      allDay,
      location,
      notes,
      attendees,
    });

    await caldavFetch(job, eventUrl, {
      method: "PUT",
      headers: {
        "content-type": "text/calendar; charset=utf-8",
        "if-none-match": "*",
      },
      body: ics,
      authScheme: prefs.authScheme,
    });

    const event = formatCalendarEvent(
      { uid, title, start: input.start, end: input.end, allDay, location, notes, attendees },
      calId,
      resource,
      true
    );
    return { id: event.id, event };
  }

  async change(input, job) {
    const { calendarId, resource } = decodeEventId(input.id, input.calendar);
    const prefs = await loadPrefs(job);
    const oldCalUrl = resolveSameOrigin(prefs.calendarHomeUrl, calendarId).toString();
    const oldEventUrl = resolveSameOrigin(oldCalUrl, resource).toString();

    const existingRes = await caldavFetch(job, oldEventUrl, {
      method: "GET",
      headers: { accept: "text/calendar" },
      authScheme: prefs.authScheme,
    });
    const etag = readHeader(existingRes.headers, "etag");
    const existingList = parseVEvents(existingRes.text());
    const current = existingList[0];
    if (!current) throw bad("CalDAV resource contained no VEVENT");

    const title = input.title !== undefined ? String(input.title).trim() : current.title;
    if (!title) throw bad("title cannot be empty");
    const allDay = input.allDay !== undefined ? Boolean(input.allDay) : current.allDay;
    const start = input.start !== undefined ? input.start : current.start;
    const end = input.end !== undefined ? input.end : current.end;
    validateWindow(start, end);
    const location = input.location !== undefined ? String(input.location).trim() : current.location;
    const notes = input.notes !== undefined ? String(input.notes) : current.notes;
    const attendees = input.attendees !== undefined ? cleanAttendees(input.attendees) : current.attendees;
    const uid = current.uid || generateUid();

    const targetCalId = input.calendar ? ensureTrailingSlash(String(input.calendar).trim()) : calendarId;
    const ics = buildIcs({ uid, title, start, end, allDay, location, notes, attendees });

    if (targetCalId !== calendarId) {
      const targetCalUrl = resolveSameOrigin(prefs.calendarHomeUrl, targetCalId).toString();
      const targetResource = `${uid}.ics`;
      const targetEventUrl = resolveSameOrigin(targetCalUrl, targetResource).toString();
      await caldavFetch(job, targetEventUrl, {
        method: "PUT",
        headers: {
          "content-type": "text/calendar; charset=utf-8",
          "if-none-match": "*",
        },
        body: ics,
        authScheme: prefs.authScheme,
      });
      const delHeaders = { authorization: authHeader(prefs.authScheme) };
      if (etag) delHeaders["if-match"] = etag;
      await job.fetch(oldEventUrl, { method: "DELETE", headers: delHeaders });
      return {
        event: formatCalendarEvent(
          { uid, title, start, end, allDay, location, notes, attendees },
          targetCalId,
          targetResource,
          true
        ),
      };
    }

    const putHeaders = { "content-type": "text/calendar; charset=utf-8" };
    if (etag) putHeaders["if-match"] = etag;
    await caldavFetch(job, oldEventUrl, {
      method: "PUT",
      headers: putHeaders,
      body: ics,
      authScheme: prefs.authScheme,
    });

    return {
      event: formatCalendarEvent(
        { uid, title, start, end, allDay, location, notes, attendees },
        calendarId,
        resource,
        true
      ),
    };
  }

  async remove({ id, calendar }, job) {
    const { calendarId, resource } = decodeEventId(id, calendar);
    const prefs = await loadPrefs(job);
    const calUrl = resolveSameOrigin(prefs.calendarHomeUrl, calendarId).toString();
    const eventUrl = resolveSameOrigin(calUrl, resource).toString();

    let res;
    try {
      res = await job.fetch(eventUrl, {
        method: "DELETE",
        headers: { authorization: authHeader(prefs.authScheme) },
      });
    } catch (e) {
      const msg = String(e?.message || e || "");
      if (/CALDAV_BASIC|CALDAV_TOKEN|secret|unopened|lends nothing/i.test(msg)) {
        throw new Error(`CalDAV credentials are not lent to this app: ${authHint(prefs.authScheme)} (${msg})`);
      }
      throw e;
    }
    if (res.status === 404 || res.status === 410) return { removed: 0 };
    if (res.status === 401) {
      throw new Error(`CalDAV server rejected credentials (401): check your lent ${prefs.authScheme === "bearer" ? "CALDAV_TOKEN" : "CALDAV_BASIC"} secret in Vault`);
    }
    if (res.status === 403) {
      throw new Error("CalDAV server refused deletion (403): this calendar may be read-only");
    }
    if (res.status < 200 || res.status >= 300) {
      throw new Error(`CalDAV DELETE failed (${res.status})`);
    }
    return { removed: 1 };
  }
}
