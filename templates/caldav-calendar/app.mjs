// Live CalDAV (RFC 4791) Calendar connector implementing Calendar Source v1
// (FIN-1104; docs/calendar-source.md).
//
// Your CalDAV server remains the sole source of record:
// - Reads and writes go live via PROPFIND, REPORT, GET, PUT, and DELETE
//   through `job.fetch` and the owner's lent Vault secret (`{{CALDAV_BASIC}}`
//   for Basic auth, or `{{CALDAV_TOKEN}}` for Bearer auth).
// - App SQLite stores ONLY the configured calendar-home URL and auth scheme
//   (no mirrored events or credentials). Job outputs are declared
//   `ephemeral: true` so the platform scrubs `runs.output` after delivery.
import { DurableObject } from "cloudflare:workers";

export const DAY_MS = 86_400_000;
export const RANGE_MAX_MS = 400 * DAY_MS;
export const CALENDARS_QUERY_MAX = 32;
export const EVENTS_PER_CALENDAR_MAX = 500;
export const OUTPUT_MAX_BYTES = 900_000;
export const MAX_ATTENDEES = 50;
export const DEFAULT_COLOR = "#2563eb";
const ID_SEP = "::";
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

// Strict event-resource URL check (Council A16): guarantees the target is a
// non-collection child object strictly inside `calendarId`, never the calendar
// collection itself or a parent path.
export function resolveEventResourceUrl(calendarHomeUrl, calendarId, resource) {
  const calUrl = resolveSameOrigin(calendarHomeUrl, ensureTrailingSlash(calendarId));
  const eventUrl = resolveSameOrigin(calUrl.toString(), resource);
  if (
    !eventUrl.pathname.startsWith(calUrl.pathname)
    || eventUrl.pathname === calUrl.pathname
    || eventUrl.pathname.endsWith("/")
  ) {
    throw bad(`CalDAV event resource "${resource}" must be an event file inside calendar "${calUrl.pathname}"`);
  }
  return { calUrl, eventUrl };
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
// RFC 5545 iCalendar (VCALENDAR / VEVENT) parser, in-place patcher & serializer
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

const utf8Encoder = new TextEncoder();

// RFC 5545 §3.1 line folding at 75 UTF-8 octets.
export function foldIcsLine(line) {
  if (utf8Encoder.encode(line).length <= 75) return line;
  const chunks = [];
  let cur = "";
  let curBytes = 0;
  let limit = 75;
  for (const ch of line) {
    const chBytes = utf8Encoder.encode(ch).length;
    if (curBytes + chBytes > limit && cur.length > 0) {
      chunks.push(cur);
      cur = ch;
      curBytes = chBytes;
      limit = 74; // leading space takes 1 octet
    } else {
      cur += ch;
      curBytes += chBytes;
    }
  }
  if (cur.length > 0) chunks.push(cur);
  return chunks.join("\r\n ");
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

// True when a CalDAV resource contains recurrence rules, recurrence overrides,
// or multiple VEVENT components (so in-place single-event edits or whole-file
// DELETEs would corrupt or wipe a recurring series; Council F1/O1/A2/S1/G1).
export function isRecurringOrMultiEvent(icsText) {
  if (!icsText) return false;
  const unfolded = String(icsText).replace(/\r?\n[ \t]/g, "");
  const lines = unfolded.split(/\r?\n/);
  let veventCount = 0;
  let inVevent = false;
  let nestedDepth = 0;
  for (const rawLine of lines) {
    const line = rawLine.trimEnd();
    if (!line) continue;
    const upper = line.toUpperCase();
    if (upper === "BEGIN:VEVENT") {
      veventCount++;
      if (veventCount > 1) return true;
      inVevent = true;
      nestedDepth = 0;
      continue;
    }
    if (upper === "END:VEVENT") {
      inVevent = false;
      nestedDepth = 0;
      continue;
    }
    if (!inVevent) continue;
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
    if (parsed.name === "RRULE" || parsed.name === "RDATE" || parsed.name === "EXDATE" || parsed.name === "RECURRENCE-ID") {
      return true;
    }
  }
  return false;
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

// iCalendar DTSTART/DTEND have whole-second precision; ensure DTEND is always
// at least 1 second after DTSTART so sub-second intervals never serialize with
// equal timestamps (which parseVEvents would read back as +1h; Council A27).
function normalizedTimedSeconds(start, end) {
  const startSec = Math.floor(start / 1000);
  const endSec = Math.max(Math.floor(end / 1000), startSec + 1);
  return { startSec, endSec };
}

// Matches the timestamps stored in the serialized ICS so initial write responses
// and 412 replays return identical start/end values (Council A35).
function normalizedStoredRange(start, end, allDay) {
  if (allDay) {
    const endDay = Math.max(start + DAY_MS, end);
    const s = new Date(start);
    const e = new Date(endDay);
    return {
      start: Date.UTC(s.getUTCFullYear(), s.getUTCMonth(), s.getUTCDate()),
      end: Date.UTC(e.getUTCFullYear(), e.getUTCMonth(), e.getUTCDate()),
    };
  }
  const { startSec, endSec } = normalizedTimedSeconds(start, end);
  return { start: startSec * 1000, end: endSec * 1000 };
}

export function buildIcs({ uid, title, start, end, allDay, location, notes, attendees, nowMs = Date.now() }) {
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Finite//Fragment CalDAV Connector//EN",
    "BEGIN:VEVENT",
    `UID:${uid}`,
    `DTSTAMP:${formatIcsUtc(nowMs)}`,
    "SEQUENCE:0",
  ];
  if (allDay) {
    const endDay = Math.max(start + DAY_MS, end);
    lines.push(`DTSTART;VALUE=DATE:${formatIcsDate(start)}`);
    lines.push(`DTEND;VALUE=DATE:${formatIcsDate(endDay)}`);
  } else {
    const { startSec, endSec } = normalizedTimedSeconds(start, end);
    lines.push(`DTSTART:${formatIcsUtc(startSec * 1000)}`);
    lines.push(`DTEND:${formatIcsUtc(endSec * 1000)}`);
  }
  lines.push(`SUMMARY:${escapeIcsText(title)}`);
  if (location) lines.push(`LOCATION:${escapeIcsText(location)}`);
  if (notes) lines.push(`DESCRIPTION:${escapeIcsText(notes)}`);
  for (const addr of attendees || []) {
    lines.push(`ATTENDEE:mailto:${addr}`);
  }
  lines.push("END:VEVENT", "END:VCALENDAR");
  return `${lines.map(foldIcsLine).join("\r\n")}\r\n`;
}

// Updates ONLY the requested fields inside an existing single-VEVENT iCalendar
// resource, preserving untouched properties (ORGANIZER, CATEGORIES, X-*,
// ATTENDEE parameters when attendees didn't change) and sibling/nested
// components (VTIMEZONE, VALARM), while bumping SEQUENCE and DTSTAMP.
export function patchIcsInPlace(rawIcs, patch, nowMs = Date.now()) {
  const unfolded = String(rawIcs || "").replace(/\r?\n[ \t]/g, "");
  const lines = unfolded.split(/\r?\n/);
  const out = [];
  let inVevent = false;
  let patchedVevent = false;
  let nestedDepth = 0;
  let seqValue = 0;

  const replaceNames = new Set(["DTSTAMP", "SEQUENCE"]);
  if (patch.title !== undefined) replaceNames.add("SUMMARY");
  if (patch.timeChanged) {
    replaceNames.add("DTSTART");
    replaceNames.add("DTEND");
    replaceNames.add("DURATION");
  }
  if (patch.location !== undefined) replaceNames.add("LOCATION");
  if (patch.notes !== undefined) replaceNames.add("DESCRIPTION");
  if (patch.attendees !== undefined) replaceNames.add("ATTENDEE");

  for (const rawLine of lines) {
    const line = rawLine.trimEnd();
    if (!line) continue;
    const upper = line.toUpperCase();

    if (upper === "BEGIN:VEVENT" && !patchedVevent) {
      inVevent = true;
      nestedDepth = 0;
      out.push(line);
      continue;
    }
    if (upper === "END:VEVENT" && inVevent) {
      // Emit updated fields right before END:VEVENT (preserving nested VALARMs above).
      out.push(`DTSTAMP:${formatIcsUtc(nowMs)}`);
      out.push(`SEQUENCE:${seqValue + 1}`);
      if (patch.title !== undefined) {
        out.push(`SUMMARY:${escapeIcsText(patch.title)}`);
      }
      if (patch.timeChanged) {
        if (patch.allDay) {
          const endDay = Math.max(patch.start + DAY_MS, patch.end);
          out.push(`DTSTART;VALUE=DATE:${formatIcsDate(patch.start)}`);
          out.push(`DTEND;VALUE=DATE:${formatIcsDate(endDay)}`);
        } else {
          const { startSec, endSec } = normalizedTimedSeconds(patch.start, patch.end);
          out.push(`DTSTART:${formatIcsUtc(startSec * 1000)}`);
          out.push(`DTEND:${formatIcsUtc(endSec * 1000)}`);
        }
      }
      if (patch.location !== undefined && patch.location !== "") {
        out.push(`LOCATION:${escapeIcsText(patch.location)}`);
      }
      if (patch.notes !== undefined && patch.notes !== "") {
        out.push(`DESCRIPTION:${escapeIcsText(patch.notes)}`);
      }
      if (patch.attendees !== undefined) {
        for (const addr of patch.attendees) {
          out.push(`ATTENDEE:mailto:${addr}`);
        }
      }
      out.push(line);
      inVevent = false;
      patchedVevent = true;
      continue;
    }

    if (!inVevent) {
      out.push(line);
      continue;
    }
    if (upper.startsWith("BEGIN:")) {
      nestedDepth++;
      out.push(line);
      continue;
    }
    if (upper.startsWith("END:")) {
      if (nestedDepth > 0) nestedDepth--;
      out.push(line);
      continue;
    }
    if (nestedDepth > 0) {
      out.push(line);
      continue;
    }

    const parsed = parseContentLine(line);
    if (parsed && parsed.name === "SEQUENCE") {
      const n = Number.parseInt(parsed.value.trim(), 10);
      if (Number.isFinite(n) && n >= 0) seqValue = n;
    }
    if (parsed && replaceNames.has(parsed.name)) {
      continue;
    }
    out.push(line);
  }

  return `${out.map(foldIcsLine).join("\r\n")}\r\n`;
}

function buildCalendarQueryXml(from, to, expand = true) {
  const startUtc = formatIcsUtc(from);
  const endUtc = formatIcsUtc(to);
  const calData = expand
    ? `<c:calendar-data>
      <c:expand start="${startUtc}" end="${endUtc}"/>
    </c:calendar-data>`
    : "<c:calendar-data/>";
  return `<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop>
    <d:getetag/>
    ${calData}
  </d:prop>
  <c:filter>
    <c:comp-filter name="VCALENDAR">
      <c:comp-filter name="VEVENT">
        <c:time-range start="${startUtc}" end="${endUtc}"/>
      </c:comp-filter>
    </c:comp-filter>
  </c:filter>
</c:calendar-query>`;
}

// Deterministic UID across durable Workflow step replays, namespaced by the
// fragment's stable incarnation (`job.runKey`, falling back to `job.fragment` + `job.run`)
// and input fields so independent installations never collide (Council F8/O14/A19/S2).
export function deterministicUid(job, input) {
  const scope = job?.runKey
    ? `key:${job.runKey}`
    : job?.run != null
      ? `frag:${job?.fragment || ""}:run:${job.run}`
      : "norun";
  const cal = input?.calendar ? ensureTrailingSlash(String(input.calendar).trim()) : "";
  const title = String(input?.title || "").trim();
  const seed = `${scope}|${cal}|${title}|${input?.start ?? 0}|${input?.end ?? 0}|${Boolean(input?.allDay)}`;
  return `frag-${stableHex128(seed)}@finite.chat`;
}

function sameCreatedEvent(parsed, title, start, end, allDay) {
  if (!parsed) return false;
  if (String(parsed.title || "").trim() !== title) return false;
  if (allDay) {
    // Match buildIcs normalization: same-day all-day end is serialized as next UTC day.
    const wantStart = formatIcsDate(start);
    const rawEnd = formatIcsDate(end);
    const wantEnd = rawEnd > wantStart ? rawEnd : formatIcsDate(start + DAY_MS);
    return Boolean(parsed.allDay)
      && formatIcsDate(parsed.start) === wantStart
      && formatIcsDate(parsed.end) === wantEnd;
  }
  // buildIcs serializes DTSTART/DTEND to normalized whole UTC seconds.
  const { startSec, endSec } = normalizedTimedSeconds(start, end);
  return !parsed.allDay
    && Math.floor(parsed.start / 1000) === startSec
    && Math.floor(parsed.end / 1000) === endSec;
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
    const err = new Error(`CalDAV server rejected credentials (401): check your lent ${authScheme === "bearer" ? "CALDAV_TOKEN" : "CALDAV_BASIC"} secret in Vault`);
    err.status = 401;
    throw err;
  }
  if (res.status === 403) {
    const err = new Error("CalDAV server refused this action (403): this calendar may be read-only or your account lacks write permission");
    err.status = 403;
    throw err;
  }
  if (res.status === 412) {
    const err = new Error("CalDAV event changed on the server meanwhile (412): reload Schedules and try again");
    err.status = 412;
    throw err;
  }
  if (res.status >= 300 && res.status < 400) {
    const loc = readHeader(res.headers, "location") || "";
    const err = new Error(`CalDAV server redirected (${res.status}${loc ? ` -> ${loc}` : ""}): update calendarHomeUrl to the canonical CalDAV URL`);
    err.status = res.status;
    throw err;
  }
  if (res.status < 200 || res.status >= 300) {
    const detail = (res.text() || "").replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim().slice(0, 200);
    const err = new Error(`CalDAV ${method} failed (${res.status})${detail ? `: ${detail}` : ""}`);
    err.status = res.status;
    throw err;
  }
  return res;
}

async function loadPrefs(job) {
  const prefs = await job.call("preferences", {});
  const calendarHomeUrl = prefs?.calendarHomeUrl || null;
  const authScheme = prefs?.authScheme === "bearer" ? "bearer" : "basic";
  if (!calendarHomeUrl) {
    throw new Error("CalDAV connector is not configured yet: open this app and save your CalDAV calendar-home URL");
  }
  return { calendarHomeUrl, authScheme };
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

async function discoverCalendars(job, { calendarHomeUrl, authScheme }) {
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
      shown: true,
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

// ---------------------------------------------------------------------------
// App Durable Object (SQLite holds ONLY server URL & authScheme config)
// ---------------------------------------------------------------------------

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.sql.exec(
      `CREATE TABLE IF NOT EXISTS config (
         id INTEGER PRIMARY KEY CHECK (id = 1),
         calendar_home_url TEXT NOT NULL,
         auth_scheme TEXT NOT NULL DEFAULT 'basic'
       )`
    );
  }

  preferences() {
    const rows = this.ctx.storage.sql.exec("SELECT calendar_home_url, auth_scheme FROM config WHERE id = 1").toArray();
    const row = rows[0] || null;
    return {
      calendarHomeUrl: row ? row.calendar_home_url : null,
      authScheme: row ? row.auth_scheme : "basic",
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
    if (Array.isArray(requested)) {
      targetIds = [...new Set(requested.map((r) => ensureTrailingSlash(String(r).trim())).filter((r) => r && r !== "/"))];
    } else {
      targetIds = discovered.calendars.filter((c) => c.shown).map((c) => c.id);
    }
    let truncated = false;
    if (targetIds.length > CALENDARS_QUERY_MAX) {
      targetIds = targetIds.slice(0, CALENDARS_QUERY_MAX);
      truncated = true;
    }

    const queryBody = buildCalendarQueryXml(from, to, true);
    const events = [];
    let outBytes = 32;
    let budgetHit = false;
    for (const calId of targetIds) {
      if (budgetHit) break;
      const calMeta = byId.get(calId);
      const calWritable = calMeta ? calMeta.writable : true;
      const calUrl = resolveSameOrigin(prefs.calendarHomeUrl, calId).toString();
      let res;
      let expanded = true;
      try {
        res = await caldavFetch(job, calUrl, {
          method: "REPORT",
          headers: {
            depth: "1",
            "content-type": "application/xml; charset=utf-8",
          },
          body: queryBody,
          authScheme: prefs.authScheme,
        });
      } catch (err) {
        // Servers that reject <c:expand> (4xx other than 401/403, or 501 which
        // job.fetch returns directly) still answer a plain time-range REPORT (Council A28/N11).
        const status = err?.status;
        const msg = String(err?.message || "");
        const expandRejected =
          (status >= 400 && status < 500 && status !== 401 && status !== 403)
          || status === 501
          || /\banswered 501\b/i.test(msg);
        if (expandRejected) {
          expanded = false;
          res = await caldavFetch(job, calUrl, {
            method: "REPORT",
            headers: {
              depth: "1",
              "content-type": "application/xml; charset=utf-8",
            },
            body: buildCalendarQueryXml(from, to, false),
            authScheme: prefs.authScheme,
          });
        } else {
          throw err;
        }
      }
      const responses = parseMultistatus(res.text());
      let calCount = 0;
      let calFull = false;
      for (const item of responses) {
        if (calFull || budgetHit) break;
        if (!item.calendarData) continue;
        let eventUrl;
        try {
          eventUrl = resolveSameOrigin(calUrl, item.href);
        } catch {
          continue;
        }
        const recurringOrMulti = isRecurringOrMultiEvent(item.calendarData);
        // Without server-side <c:expand>, recurrence masters whose DTSTART predates
        // the window cannot be expanded locally; flag truncated so Schedules surfaces
        // partial results rather than silently showing empty (Council S12/A29/F-S2).
        if (!expanded && recurringOrMulti) truncated = true;
        const evWritable = calWritable && !recurringOrMulti;
        const parsedEvents = parseVEvents(item.calendarData);
        for (const ev of parsedEvents) {
          if (ev.end <= from || ev.start >= to) continue;
          if (calCount >= EVENTS_PER_CALENDAR_MAX) {
            truncated = true;
            calFull = true;
            break;
          }
          const formatted = formatCalendarEvent(ev, calId, eventUrl.pathname, evWritable);
          if (recurringOrMulti) formatted.id = `${formatted.id}#${ev.start}`;
          const evBytes = UTF8.encode(JSON.stringify(formatted)).byteLength + 1;
          if (outBytes + evBytes > OUTPUT_MAX_BYTES) {
            truncated = true;
            budgetHit = true;
            break;
          }
          outBytes += evBytes;
          events.push(formatted);
          calCount++;
        }
      }
    }

    events.sort((a, b) => a.start - b.start || a.title.localeCompare(b.title) || a.id.localeCompare(b.id));
    const out = { events };
    if (truncated) out.truncated = true;
    return out;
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

    const uid = deterministicUid(job, { ...input, calendar: calId, title });
    const resource = `${uid}.ics`;
    const { eventUrl } = resolveEventResourceUrl(prefs.calendarHomeUrl, calId, resource);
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
      nowMs: input.start,
    });

    try {
      await caldavFetch(job, eventUrl.toString(), {
        method: "PUT",
        headers: {
          "content-type": "text/calendar; charset=utf-8",
          "if-none-match": "*",
        },
        body: ics,
        authScheme: prefs.authScheme,
      });
    } catch (err) {
      // Idempotent retry: if a prior attempt created this run's deterministic
      // resource before the response arrived, verify UID AND content match
      // before treating it as our own retry (Council F8/O14/A19/S2).
      if (err?.status === 412 && (job?.runKey || job?.run != null)) {
        const existing = await caldavFetch(job, eventUrl.toString(), {
          method: "GET",
          headers: { accept: "text/calendar" },
          authScheme: prefs.authScheme,
        });
        const parsed = parseVEvents(existing.text())[0];
        if (!parsed || parsed.uid !== uid || !sameCreatedEvent(parsed, title, input.start, input.end, allDay)) {
          throw err;
        }
        const event = formatCalendarEvent(parsed, calId, resource, true);
        return { id: event.id, event };
      }
      throw err;
    }

    const storedRange = normalizedStoredRange(input.start, input.end, allDay);
    const event = formatCalendarEvent(
      { uid, title, start: storedRange.start, end: storedRange.end, allDay, location, notes, attendees },
      calId,
      resource,
      true
    );
    return { id: event.id, event };
  }

  async change(input, job) {
    const { calendarId, resource } = decodeEventId(input.id, input.calendar);
    const prefs = await loadPrefs(job);
    const { eventUrl: oldEventUrl } = resolveEventResourceUrl(prefs.calendarHomeUrl, calendarId, resource);

    const existingRes = await caldavFetch(job, oldEventUrl.toString(), {
      method: "GET",
      headers: { accept: "text/calendar" },
      authScheme: prefs.authScheme,
    });
    const etag = readHeader(existingRes.headers, "etag");
    const existingText = existingRes.text();
    if (isRecurringOrMultiEvent(existingText)) {
      throw bad("Recurring or multi-event CalDAV resources are read-only here to preserve recurrence rules and overrides; edit them in your CalDAV app.");
    }
    const current = parseVEvents(existingText)[0];
    if (!current) throw bad("CalDAV resource contained no VEVENT");

    const title = input.title !== undefined ? String(input.title).trim() : current.title;
    if (!title) throw bad("title cannot be empty");
    const allDay = input.allDay !== undefined ? Boolean(input.allDay) : current.allDay;
    const start = input.start !== undefined ? input.start : current.start;
    const end = input.end !== undefined ? input.end : current.end;
    validateWindow(start, end);
    const timeChanged = input.start !== undefined || input.end !== undefined || input.allDay !== undefined;
    const location = input.location !== undefined ? String(input.location).trim() : current.location;
    const notes = input.notes !== undefined ? String(input.notes) : current.notes;
    const attendees = input.attendees !== undefined ? cleanAttendees(input.attendees) : current.attendees;
    const uid = current.uid || deterministicUid(job, { calendar: calendarId, title, start, end });

    const patchedIcs = patchIcsInPlace(existingText, {
      title: input.title !== undefined ? title : undefined,
      timeChanged,
      start,
      end,
      allDay,
      location: input.location !== undefined ? location : undefined,
      notes: input.notes !== undefined ? notes : undefined,
      attendees: input.attendees !== undefined ? attendees : undefined,
    });

    const targetCalId = input.calendar ? ensureTrailingSlash(String(input.calendar).trim()) : calendarId;
    if (targetCalId !== calendarId) {
      const targetResource = `${uid}.ics`;
      const { eventUrl: targetEventUrl } = resolveEventResourceUrl(prefs.calendarHomeUrl, targetCalId, targetResource);
      await caldavFetch(job, targetEventUrl.toString(), {
        method: "PUT",
        headers: {
          "content-type": "text/calendar; charset=utf-8",
          "if-none-match": "*",
        },
        body: patchedIcs,
        authScheme: prefs.authScheme,
      });
      // Check DELETE explicitly so a failed removal never reports a clean move (Council F6/A3/S5/G4).
      const delHeaders = { authorization: authHeader(prefs.authScheme) };
      if (etag) delHeaders["if-match"] = etag;
      const delRes = await job.fetch(oldEventUrl.toString(), { method: "DELETE", headers: delHeaders });
      if (delRes.status !== 404 && delRes.status !== 410 && (delRes.status < 200 || delRes.status >= 300)) {
        throw new Error(`CalDAV move copied the event to ${targetCalId} (${encodeEventId(targetCalId, targetResource)}), but removing the original failed (${delRes.status}).`);
      }
      const movedRange = normalizedStoredRange(start, end, allDay);
      return {
        event: formatCalendarEvent(
          { uid, title, start: movedRange.start, end: movedRange.end, allDay, location, notes, attendees },
          targetCalId,
          targetResource,
          true
        ),
      };
    }

    const putHeaders = { "content-type": "text/calendar; charset=utf-8" };
    if (etag) putHeaders["if-match"] = etag;
    await caldavFetch(job, oldEventUrl.toString(), {
      method: "PUT",
      headers: putHeaders,
      body: patchedIcs,
      authScheme: prefs.authScheme,
    });

    const savedRange = normalizedStoredRange(start, end, allDay);
    return {
      event: formatCalendarEvent(
        { uid, title, start: savedRange.start, end: savedRange.end, allDay, location, notes, attendees },
        calendarId,
        resource,
        true
      ),
    };
  }

  async remove({ id, calendar }, job) {
    const { calendarId, resource } = decodeEventId(id, calendar);
    const prefs = await loadPrefs(job);
    const { eventUrl } = resolveEventResourceUrl(prefs.calendarHomeUrl, calendarId, resource);

    // Inspect the resource first so deleting a recurring series file is refused
    // instead of wiping the whole series, and 404/410 stays idempotent (Council F1/O1/A16).
    let getRes;
    try {
      getRes = await job.fetch(eventUrl.toString(), {
        method: "GET",
        headers: { authorization: authHeader(prefs.authScheme), accept: "text/calendar" },
      });
    } catch (e) {
      const msg = String(e?.message || e || "");
      if (/CALDAV_BASIC|CALDAV_TOKEN|secret|unopened|lends nothing/i.test(msg)) {
        throw new Error(`CalDAV credentials are not lent to this app: ${authHint(prefs.authScheme)} (${msg})`);
      }
      throw e;
    }
    if (getRes.status === 404 || getRes.status === 410) return { removed: 0 };
    if (getRes.status === 401) {
      throw new Error(`CalDAV server rejected credentials (401): check your lent ${prefs.authScheme === "bearer" ? "CALDAV_TOKEN" : "CALDAV_BASIC"} secret in Vault`);
    }
    if (getRes.status === 403) {
      throw new Error("CalDAV server refused access (403): this calendar may be read-only");
    }
    if (getRes.status < 200 || getRes.status >= 300) {
      throw new Error(`CalDAV GET before DELETE failed (${getRes.status}): refusing to delete without inspecting the event`);
    }
    const existingText = getRes.text();
    if (isRecurringOrMultiEvent(existingText)) {
      throw bad("Recurring or multi-event CalDAV resources cannot be deleted from Schedules; delete them in your CalDAV app to avoid removing the entire series.");
    }
    const vevents = parseVEvents(existingText);
    if (vevents.length !== 1) {
      throw bad("CalDAV target resource did not contain a single VEVENT; refusing to delete.");
    }

    const delHeaders = { authorization: authHeader(prefs.authScheme) };
    const etag = readHeader(getRes.headers, "etag");
    if (etag) delHeaders["if-match"] = etag;
    const res = await job.fetch(eventUrl.toString(), {
      method: "DELETE",
      headers: delHeaders,
    });
    if (res.status === 404 || res.status === 410) return { removed: 0 };
    if (res.status === 401) {
      throw new Error(`CalDAV server rejected credentials (401): check your lent ${prefs.authScheme === "bearer" ? "CALDAV_TOKEN" : "CALDAV_BASIC"} secret in Vault`);
    }
    if (res.status === 403) {
      throw new Error("CalDAV server refused deletion (403): this calendar may be read-only");
    }
    if (res.status === 412) {
      throw new Error("CalDAV event changed on the server meanwhile (412): reload Schedules and try again");
    }
    if (res.status < 200 || res.status >= 300) {
      throw new Error(`CalDAV DELETE failed (${res.status})`);
    }
    return { removed: 1 };
  }
}
