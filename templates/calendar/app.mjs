// Finite native calendar template: implements the Calendar Source v1 contract
// (docs/calendar-source.md) over the fragment's own SQLite Durable Object.
// Both Schedules and any authorized agent call the exact same operations.
import { DurableObject } from "cloudflare:workers";

export const CALENDARS_MAX = 32;
export const EVENTS_MAX_PER_QUERY = 500;
export const RANGE_MAX_MS = 400 * 86_400_000;
export const ATTENDEES_MAX = 50;

const PALETTE = ["#80afe9", "#62c8af", "#a88bea", "#eda978", "#b7c878", "#dc91b6"];
const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;
const CAL_ID = /^[a-z0-9][a-z0-9-]{0,47}$/;

function cleanText(v, max, label) {
  if (typeof v !== "string") throw new Error(`${label} must be text`);
  const s = v.replace(/\s+/g, " ").trim();
  if (!s) throw new Error(`${label} cannot be blank`);
  if (s.length > max) throw new Error(`${label} is longer than ${max} characters`);
  return s;
}

function cleanOptionalText(v, max, label) {
  if (v === undefined || v === null) return "";
  if (typeof v !== "string") throw new Error(`${label} must be text`);
  const s = v.trim();
  if (s.length > max) throw new Error(`${label} is longer than ${max} characters`);
  return s;
}

function cleanColor(v, fallbackIndex = 0) {
  if (v === undefined || v === null) return PALETTE[fallbackIndex % PALETTE.length];
  if (typeof v !== "string" || !HEX_COLOR.test(v)) throw new Error("color must be #rrggbb");
  return v.toLowerCase();
}

function cleanAttendees(v) {
  if (v === undefined || v === null) return [];
  if (!Array.isArray(v)) throw new Error("attendees must be a list");
  if (v.length > ATTENDEES_MAX) throw new Error(`at most ${ATTENDEES_MAX} attendees`);
  const seen = new Set();
  const out = [];
  for (const item of v) {
    const s = cleanText(item, 200, "attendee");
    const k = s.toLowerCase();
    if (!seen.has(k)) {
      seen.add(k);
      out.push(s);
    }
  }
  return out;
}

function slugify(name) {
  const base = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40);
  return base || "cal";
}

function checkRange(from, to) {
  if (!Number.isSafeInteger(from) || !Number.isSafeInteger(to)) throw new Error("from and to must be integer timestamps (UTC ms)");
  if (to <= from) throw new Error("to must be after from");
  if (to - from > RANGE_MAX_MS) throw new Error("range is larger than 400 days");
}

function toCalendar(row) {
  return {
    id: row.id,
    name: row.name,
    color: row.color,
    shown: row.shown === 1,
    writable: true,
  };
}

function toEvent(row) {
  let attendees = [];
  if (row.attendees) {
    try {
      const parsed = JSON.parse(row.attendees);
      if (Array.isArray(parsed)) attendees = parsed;
    } catch {}
  }
  return {
    id: row.id,
    calendar: row.calendar_id,
    title: row.title,
    start: row.start_ms,
    end: row.end_ms,
    allDay: row.all_day === 1,
    location: row.location || "",
    notes: row.notes || "",
    attendees,
    writable: true,
  };
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const sql = ctx.storage.sql;
    sql.exec(`CREATE TABLE IF NOT EXISTS calendars (
      id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      color TEXT NOT NULL,
      shown INTEGER NOT NULL DEFAULT 1,
      sort_order INTEGER NOT NULL DEFAULT 0,
      created_at INTEGER NOT NULL
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS events (
      id TEXT PRIMARY KEY,
      calendar_id TEXT NOT NULL,
      title TEXT NOT NULL,
      start_ms INTEGER NOT NULL,
      end_ms INTEGER NOT NULL,
      all_day INTEGER NOT NULL DEFAULT 0,
      location TEXT NOT NULL DEFAULT '',
      notes TEXT NOT NULL DEFAULT '',
      attendees TEXT NOT NULL DEFAULT '[]',
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      by TEXT NOT NULL DEFAULT ''
    )`);
    sql.exec("CREATE INDEX IF NOT EXISTS events_range ON events (start_ms, end_ms)");
    sql.exec("CREATE INDEX IF NOT EXISTS events_calendar ON events (calendar_id, start_ms)");
    sql.exec("CREATE TABLE IF NOT EXISTS seq (id INTEGER PRIMARY KEY CHECK (id = 1), n INTEGER NOT NULL)");
    const count = sql.exec("SELECT COUNT(*) AS n FROM calendars").one().n;
    if (count === 0) {
      sql.exec(
        "INSERT INTO calendars (id, name, color, shown, sort_order, created_at) VALUES (?, ?, ?, 1, 0, ?)",
        "personal",
        "Personal",
        PALETTE[0],
        Date.now(),
      );
    }
  }

  #nextEventId() {
    const sql = this.ctx.storage.sql;
    sql.exec("INSERT INTO seq (id, n) VALUES (1, 1) ON CONFLICT(id) DO UPDATE SET n = n + 1");
    const { n } = sql.exec("SELECT n FROM seq WHERE id = 1").one();
    return `ev_${n}`;
  }

  #defaultCalendarId() {
    const row = this.ctx.storage.sql.exec("SELECT id FROM calendars ORDER BY sort_order ASC, created_at ASC, id ASC LIMIT 1").toArray()[0];
    if (!row) throw new Error("no calendars exist");
    return row.id;
  }

  #requireCalendar(id) {
    const row = this.ctx.storage.sql.exec("SELECT * FROM calendars WHERE id = ?", id).toArray()[0];
    if (!row) throw new Error(`no calendar ${id}`);
    return row;
  }

  #requireEvent(id) {
    const row = this.ctx.storage.sql.exec("SELECT * FROM events WHERE id = ?", id).toArray()[0];
    if (!row) throw new Error(`no event ${id}`);
    return row;
  }

  calendars() {
    const rows = this.ctx.storage.sql.exec("SELECT * FROM calendars ORDER BY sort_order ASC, created_at ASC, id ASC").toArray();
    return {
      calendars: rows.map(toCalendar),
      capabilities: { create: true, update: true, delete: true },
    };
  }

  events({ from, to, calendars } = {}) {
    checkRange(from, to);
    const sql = this.ctx.storage.sql;
    let rows;
    if (Array.isArray(calendars)) {
      if (calendars.length === 0) return { events: [] };
      const placeholders = calendars.map(() => "?").join(", ");
      rows = sql
        .exec(
          `SELECT * FROM events WHERE calendar_id IN (${placeholders}) AND end_ms > ? AND start_ms < ? ORDER BY start_ms ASC, end_ms ASC, id ASC LIMIT ?`,
          ...calendars,
          from,
          to,
          EVENTS_MAX_PER_QUERY,
        )
        .toArray();
    } else {
      rows = sql
        .exec(
          "SELECT * FROM events WHERE end_ms > ? AND start_ms < ? ORDER BY start_ms ASC, end_ms ASC, id ASC LIMIT ?",
          from,
          to,
          EVENTS_MAX_PER_QUERY,
        )
        .toArray();
    }
    return { events: rows.map(toEvent) };
  }

  free({ from, to, minutes = 30, calendars } = {}) {
    checkRange(from, to);
    if (!Number.isSafeInteger(minutes) || minutes < 5 || minutes > 1440) throw new Error("minutes must be between 5 and 1440");
    const minMs = minutes * 60_000;
    // Query all overlapping busy windows directly (not the 500-row display cap in `events`).
    let rows;
    if (Array.isArray(calendars) && calendars.length > 0) {
      const ids = [...new Set(calendars.map((c) => cleanText(c, 64, "calendar")))];
      const qs = ids.map(() => "?").join(", ");
      rows = this.ctx.storage.sql
        .exec(
          `SELECT start_ms, end_ms FROM events WHERE calendar_id IN (${qs}) AND end_ms > ? AND start_ms < ? ORDER BY start_ms ASC, end_ms ASC`,
          ...ids,
          from,
          to,
        )
        .toArray();
    } else {
      rows = this.ctx.storage.sql
        .exec(
          "SELECT start_ms, end_ms FROM events WHERE end_ms > ? AND start_ms < ? ORDER BY start_ms ASC, end_ms ASC",
          from,
          to,
        )
        .toArray();
    }
    const busy = [];
    for (const row of rows) {
      const s = Math.max(from, row.start_ms);
      const e = Math.min(to, row.end_ms);
      if (e <= s) continue;
      if (!busy.length || s > busy[busy.length - 1][1]) busy.push([s, e]);
      else if (e > busy[busy.length - 1][1]) busy[busy.length - 1][1] = e;
    }
    const slots = [];
    let cursor = from;
    for (const [s, e] of busy) {
      if (s - cursor >= minMs) {
        slots.push({ start: cursor, end: s, minutes: Math.floor((s - cursor) / 60_000) });
      }
      if (e > cursor) cursor = e;
    }
    if (to - cursor >= minMs) {
      slots.push({ start: cursor, end: to, minutes: Math.floor((to - cursor) / 60_000) });
    }
    return { slots };
  }

  add(input, call) {
    const calId = input.calendar ? this.#requireCalendar(input.calendar).id : this.#defaultCalendarId();
    const title = cleanText(input.title, 200, "title");
    if (!Number.isSafeInteger(input.start) || !Number.isSafeInteger(input.end)) throw new Error("start and end must be integer timestamps (UTC ms)");
    if (input.end <= input.start) throw new Error("end must be after start");
    const allDay = input.allDay === true ? 1 : 0;
    const location = cleanOptionalText(input.location, 200, "location");
    const notes = cleanOptionalText(input.notes, 4000, "notes");
    const attendees = cleanAttendees(input.attendees);
    const id = this.#nextEventId();
    const now = Date.now();
    this.ctx.storage.sql.exec(
      "INSERT INTO events (id, calendar_id, title, start_ms, end_ms, all_day, location, notes, attendees, created_at, updated_at, by) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      id,
      calId,
      title,
      input.start,
      input.end,
      allDay,
      location,
      notes,
      JSON.stringify(attendees),
      now,
      now,
      call?.principal ?? "",
    );
    const event = toEvent(this.#requireEvent(id));
    call?.publish?.("activity", { did: "added", id, calendar: calId, title, by: call.principal });
    return { id, event };
  }

  change(input, call) {
    const existing = this.#requireEvent(input.id);
    const calId = input.calendar !== undefined ? this.#requireCalendar(input.calendar).id : existing.calendar_id;
    const title = input.title !== undefined ? cleanText(input.title, 200, "title") : existing.title;
    const start = input.start !== undefined ? input.start : existing.start_ms;
    const end = input.end !== undefined ? input.end : existing.end_ms;
    if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end)) throw new Error("start and end must be integer timestamps (UTC ms)");
    if (end <= start) throw new Error("end must be after start");
    const allDay = input.allDay !== undefined ? (input.allDay ? 1 : 0) : existing.all_day;
    const location = input.location !== undefined ? cleanOptionalText(input.location, 200, "location") : existing.location;
    const notes = input.notes !== undefined ? cleanOptionalText(input.notes, 4000, "notes") : existing.notes;
    const attendees = input.attendees !== undefined ? JSON.stringify(cleanAttendees(input.attendees)) : existing.attendees;
    this.ctx.storage.sql.exec(
      "UPDATE events SET calendar_id = ?, title = ?, start_ms = ?, end_ms = ?, all_day = ?, location = ?, notes = ?, attendees = ?, updated_at = ? WHERE id = ?",
      calId,
      title,
      start,
      end,
      allDay,
      location,
      notes,
      attendees,
      Date.now(),
      existing.id,
    );
    const event = toEvent(this.#requireEvent(existing.id));
    call?.publish?.("activity", { did: "changed", id: existing.id, calendar: calId, title, by: call.principal });
    return { event };
  }

  remove({ id }, call) {
    const existing = this.ctx.storage.sql.exec("SELECT id, calendar_id, title FROM events WHERE id = ?", id).toArray()[0];
    if (!existing) return { removed: 0 };
    this.ctx.storage.sql.exec("DELETE FROM events WHERE id = ?", id);
    call?.publish?.("activity", { did: "removed", id, calendar: existing.calendar_id, title: existing.title, by: call.principal });
    return { removed: 1 };
  }

  add_calendar(input, call) {
    const sql = this.ctx.storage.sql;
    const count = sql.exec("SELECT COUNT(*) AS n FROM calendars").one().n;
    if (count >= CALENDARS_MAX) throw new Error(`at most ${CALENDARS_MAX} calendars`);
    const name = cleanText(input.name, 80, "name");
    let id;
    if (input.id !== undefined) {
      if (typeof input.id !== "string" || !CAL_ID.test(input.id)) throw new Error("calendar id must match ^[a-z0-9][a-z0-9-]{0,47}$");
      id = input.id;
      if (sql.exec("SELECT 1 FROM calendars WHERE id = ?", id).toArray().length) throw new Error(`calendar ${id} already exists`);
    } else {
      const base = slugify(name);
      id = base;
      for (let i = 2; sql.exec("SELECT 1 FROM calendars WHERE id = ?", id).toArray().length; i++) {
        id = `${base}-${i}`;
      }
    }
    const color = cleanColor(input.color, count);
    const order = sql.exec("SELECT COALESCE(MAX(sort_order), -1) + 1 AS next FROM calendars").one().next;
    sql.exec(
      "INSERT INTO calendars (id, name, color, shown, sort_order, created_at) VALUES (?, ?, ?, 1, ?, ?)",
      id,
      name,
      color,
      order,
      Date.now(),
    );
    const calendar = toCalendar(this.#requireCalendar(id));
    call?.publish?.("activity", { did: "added_calendar", id, name, by: call.principal });
    return { calendar };
  }

  change_calendar(input, call) {
    const existing = this.#requireCalendar(input.id);
    const name = input.name !== undefined ? cleanText(input.name, 80, "name") : existing.name;
    const color = input.color !== undefined ? cleanColor(input.color) : existing.color;
    const shown = input.shown !== undefined ? (input.shown ? 1 : 0) : existing.shown;
    this.ctx.storage.sql.exec("UPDATE calendars SET name = ?, color = ?, shown = ? WHERE id = ?", name, color, shown, existing.id);
    const calendar = toCalendar(this.#requireCalendar(existing.id));
    call?.publish?.("activity", { did: "changed_calendar", id: existing.id, name, by: call.principal });
    return { calendar };
  }

  remove_calendar({ id }, call) {
    const sql = this.ctx.storage.sql;
    const existing = sql.exec("SELECT id, name FROM calendars WHERE id = ?", id).toArray()[0];
    if (!existing) return { removed: 0 };
    const count = sql.exec("SELECT COUNT(*) AS n FROM calendars").one().n;
    if (count <= 1) throw new Error("cannot remove the last calendar");
    sql.exec("DELETE FROM events WHERE calendar_id = ?", id);
    sql.exec("DELETE FROM calendars WHERE id = ?", id);
    call?.publish?.("activity", { did: "removed_calendar", id, name: existing.name, by: call.principal });
    return { removed: 1 };
  }
}
