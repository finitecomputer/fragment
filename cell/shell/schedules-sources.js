// Calendar Source v1 client & layout helpers (FIN-1100; docs/calendar-source.md).
// Pure functions for capability detection, response normalization, overlapping
// duration-block layout, all-day spans, and local date/time form inputs.

import { DAY_MS, addDays } from "./schedules-cron.js";

const PALETTE = ["#80afe9", "#62c8af", "#a88bea", "#eda978", "#b7c878", "#dc91b6"];
const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

let opCounter = 0;

export function opId(prefix = "cal") {
  opCounter = (opCounter + 1) % 1_000_000;
  return `sched-${prefix}-${Date.now().toString(36)}-${opCounter}`;
}

export function fallbackColor(id) {
  let h = 0x811c9dc5;
  for (let i = 0; i < id.length; i++) h = Math.imul(h ^ id.charCodeAt(i), 0x01000193) >>> 0;
  return PALETTE[h % PALETTE.length];
}

export function calKey(source, calId) {
  return `cal:${source}:${calId}`;
}

// Inspects a fragment's `fragment.json` manifest (from `GET /api/f/{name}/manifest`).
// Returns `{ version: 1, ops: { create, update, delete } }` if it implements
// Calendar Source v1, or `null` otherwise.
export function parseCalendarSource(manifest) {
  if (!manifest || typeof manifest !== "object") return null;
  const cal = manifest.calendar;
  if (!cal || typeof cal !== "object" || cal.version !== 1) return null;
  const ops = manifest.operations;
  if (!ops || typeof ops !== "object") return null;
  if (ops.calendars?.kind !== "query" || ops.events?.kind !== "query") return null;
  return {
    version: 1,
    ops: {
      create: ops.add?.kind === "mutation",
      update: ops.change?.kind === "mutation",
      delete: ops.remove?.kind === "mutation",
    },
  };
}

// Normalizes the result of `POST /api/f/{name}/ops/calendars`.
export function normalizeCalendars(source, raw, manifestOps) {
  const result = raw?.result ?? raw;
  const caps = result?.capabilities && typeof result.capabilities === "object" ? result.capabilities : {};
  const capabilities = {
    create: !!manifestOps?.create && caps.create !== false,
    update: !!manifestOps?.update && caps.update !== false,
    delete: !!manifestOps?.delete && caps.delete !== false,
  };
  const list = Array.isArray(result?.calendars) ? result.calendars : [];
  const calendars = [];
  const seen = new Set();
  for (const c of list) {
    if (!c || typeof c !== "object" || typeof c.id !== "string" || !c.id) continue;
    if (seen.has(c.id)) continue;
    seen.add(c.id);
    const key = calKey(source, c.id);
    const calWritable = c.writable !== false;
    const canCreate = calWritable && capabilities.create;
    const canUpdate = calWritable && capabilities.update;
    const canDelete = calWritable && capabilities.delete;
    calendars.push({
      key,
      source,
      id: c.id,
      name: typeof c.name === "string" && c.name.trim() ? c.name.trim() : c.id,
      color: typeof c.color === "string" && HEX_COLOR.test(c.color) ? c.color.toLowerCase() : fallbackColor(key),
      shown: c.shown !== false,
      writable: canCreate || canUpdate || canDelete,
      canCreate,
      canUpdate,
      canDelete,
    });
  }
  return { calendars, capabilities };
}

// Normalizes the result of `POST /api/f/{name}/ops/events`.
export function normalizeEvents(source, raw, calendars) {
  const result = raw?.result ?? raw;
  const list = Array.isArray(result?.events) ? result.events : [];
  const calById = new Map((calendars ?? []).map((c) => [c.id, c]));
  const events = [];
  for (const ev of list) {
    if (!ev || typeof ev !== "object") continue;
    if (typeof ev.id !== "string" || !ev.id) continue;
    if (typeof ev.title !== "string" || !ev.title.trim()) continue;
    if (typeof ev.start !== "number" || !Number.isFinite(ev.start)) continue;
    if (typeof ev.end !== "number" || !Number.isFinite(ev.end)) continue;
    const start = ev.start;
    const end = Math.max(ev.end, start);
    const calendar = typeof ev.calendar === "string" && ev.calendar ? ev.calendar : calendars?.[0]?.id ?? "";
    const cal = calById.get(calendar);
    const ck = cal ? cal.key : calKey(source, calendar);
    const evWritable = ev.writable !== false;
    events.push({
      key: `ev:${source}:${ev.id}`,
      source,
      id: ev.id,
      calendar,
      calKey: ck,
      calendarName: cal?.name ?? calendar,
      title: ev.title.trim(),
      start,
      end,
      allDay: !!ev.allDay,
      location: typeof ev.location === "string" ? ev.location.trim() : "",
      notes: typeof ev.notes === "string" ? ev.notes.trim() : "",
      attendees: Array.isArray(ev.attendees) ? ev.attendees.filter((a) => typeof a === "string" && a.trim()) : [],
      color: cal?.color ?? fallbackColor(ck),
      canUpdate: evWritable && !!cal?.canUpdate,
      canDelete: evWritable && !!cal?.canDelete,
    });
  }
  events.sort((a, b) => a.start - b.start || b.end - a.end || (a.key < b.key ? -1 : 1));
  return events;
}

// All-day events and multi-day spans (>= 24h) live in the top All-Day band
// instead of blocking the entire 24-hour grid.
export function isBandEvent(ev) {
  return !!ev.allDay || ev.end - ev.start >= DAY_MS;
}

// UTC-midnight-aligned all-day events (standard timezone-independent format:
// e.g. 2026-12-04T00:00:00Z -> 2026-12-05T00:00:00Z) map to their exact civil
// calendar day in every viewer's local timezone rather than bleeding onto the
// previous day in Americas offsets.
export function isUtcDayAligned(ev) {
  return !!ev?.allDay && ev.start % DAY_MS === 0 && ev.end % DAY_MS === 0 && ev.end > ev.start;
}

// Computes 1-based grid column span for a band/month event across `days`
// (each entry is local midnight ms of a consecutive day). Returns null if the
// event does not overlap `days`.
export function spanAcrossDays(ev, days) {
  if (!days.length) return null;
  if (isUtcDayAligned(ev)) {
    let startIdx = -1;
    let endIdx = -1;
    for (let i = 0; i < days.length; i++) {
      const ld = new Date(days[i]);
      const utcDay = Date.UTC(ld.getFullYear(), ld.getMonth(), ld.getDate());
      if (utcDay >= ev.start && utcDay < ev.end) {
        if (startIdx === -1) startIdx = i;
        endIdx = i;
      }
    }
    return startIdx === -1 ? null : { startCol: startIdx + 1, span: endIdx - startIdx + 1 };
  }
  const firstStart = days[0];
  const lastEnd = addDays(days[days.length - 1], 1);
  if (ev.end <= firstStart || ev.start >= lastEnd) return null;
  let startIdx = -1;
  let endIdx = -1;
  for (let i = 0; i < days.length; i++) {
    const d0 = days[i];
    const d1 = addDays(d0, 1);
    if (ev.end > d0 && ev.start < d1) {
      if (startIdx === -1) startIdx = i;
      endIdx = i;
    }
  }
  if (startIdx === -1) return null;
  return { startCol: startIdx + 1, span: endIdx - startIdx + 1 };
}

// Interval-packs timed events overlapping `[dayStart, dayEnd)` into side-by-side
// overlap lanes (connected clusters share a uniform `lanes` count).
export function layoutTimedEvents(events, dayStart, dayEnd, minDurationMs = 15 * 60_000) {
  const clipped = [];
  for (const ev of events) {
    if (ev.end <= dayStart || ev.start >= dayEnd) continue;
    const clipStart = Math.max(ev.start, dayStart);
    const clipEnd = Math.min(Math.max(ev.end, ev.start + minDurationMs), dayEnd);
    clipped.push({ ev, clipStart, clipEnd });
  }
  clipped.sort((a, b) => a.clipStart - b.clipStart || b.clipEnd - a.clipEnd);

  const out = [];
  let cluster = [];
  let clusterEnd = -Infinity;

  const flush = () => {
    if (!cluster.length) return;
    const laneEnds = [];
    const placed = [];
    for (const item of cluster) {
      let lane = laneEnds.findIndex((end) => end <= item.clipStart);
      if (lane === -1) {
        lane = laneEnds.length;
        laneEnds.push(item.clipEnd);
      } else {
        laneEnds[lane] = item.clipEnd;
      }
      placed.push({ ...item, lane });
    }
    const lanes = Math.max(1, laneEnds.length);
    for (const p of placed) out.push({ ...p, lanes });
    cluster = [];
    clusterEnd = -Infinity;
  };

  for (const item of clipped) {
    if (cluster.length && item.clipStart >= clusterEnd) flush();
    cluster.push(item);
    if (item.clipEnd > clusterEnd) clusterEnd = item.clipEnd;
  }
  flush();
  return out;
}

const pad2 = (n) => String(n).padStart(2, "0");

export function toLocalDateTimeInput(ms) {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}T${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

export function toLocalDateInput(ms, utc = false) {
  const d = new Date(ms);
  const y = utc ? d.getUTCFullYear() : d.getFullYear();
  const m = (utc ? d.getUTCMonth() : d.getMonth()) + 1;
  const day = utc ? d.getUTCDate() : d.getDate();
  return `${y}-${pad2(m)}-${pad2(day)}`;
}

export function parseLocalDateTimeInput(str) {
  if (typeof str !== "string" || !str) return null;
  const ms = new Date(str).getTime();
  return Number.isFinite(ms) ? ms : null;
}

export function parseAllDayRange(startDate, endDate) {
  const parse = (s) => {
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(s ?? "").trim());
    if (!m) return null;
    return Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  };
  const s = parse(startDate);
  const eDay = parse(endDate || startDate);
  // an end before the start is refused, never quietly swapped or shortened
  if (s === null || eDay === null || eDay < s) return null;
  return { start: s, end: eDay + DAY_MS };
}

export function formatEventTimeRange(ev) {
  if (ev.allDay) {
    const utc = isUtcDayAligned(ev);
    const s = new Date(ev.start);
    const last = new Date(Math.max(ev.start, ev.end - 1));
    const opts = { weekday: "short", month: "short", day: "numeric", ...(utc ? { timeZone: "UTC" } : {}) };
    const same = utc
      ? s.getUTCFullYear() === last.getUTCFullYear() && s.getUTCMonth() === last.getUTCMonth() && s.getUTCDate() === last.getUTCDate()
      : s.toDateString() === last.toDateString();
    if (same) {
      return `${s.toLocaleDateString([], opts)} · All day`;
    }
    return `${s.toLocaleDateString([], opts)} – ${last.toLocaleDateString([], opts)} · All day`;
  }
  const s = new Date(ev.start);
  const e = new Date(ev.end);
  const sameDay = s.toDateString() === e.toDateString();
  const tOpts = { hour: "numeric", minute: "2-digit" };
  const dOpts = { weekday: "short", month: "short", day: "numeric" };
  if (sameDay) {
    return `${s.toLocaleDateString([], dOpts)} · ${s.toLocaleTimeString([], tOpts)} – ${e.toLocaleTimeString([], tOpts)}`;
  }
  return `${s.toLocaleString([], { ...dOpts, ...tOpts })} – ${e.toLocaleString([], { ...dOpts, ...tOpts })}`;
}
