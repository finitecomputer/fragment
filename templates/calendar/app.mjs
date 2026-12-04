// The calendar app (FIN-1066): every calendar of the Google and Microsoft
// accounts its owner lends it, read fresh from them for the range a page
// (or an agent) looks at. What it keeps of them is a short-lived copy of
// what was last looked at (KEEP_MS), so the page and an agent's queries
// answer at once; Google and Microsoft stay the one home of the events.
// Its owner's choices (which calendars show, their colours) are its own.
//
// Its only way out is `job.fetch`, with each account's token filled in at
// the platform's egress (`{{connection:google:<account>}}`): this code
// never holds one. `job.connections()` says which accounts are lent.
// Where each provider's API is: Google's and Microsoft's own, unless the
// app's `calendar.json` names a stand-in (a dev stack's fake).
import { DurableObject } from "cloudflare:workers";

// what a refresh may read, and what is kept of it, for how long
const RANGE_MAX_MS = 62 * 86_400_000;
const KEEP_MS = 24 * 3_600_000;
const EVENTS_PER_CALENDAR = 250;
const CALENDARS_MAX = 60;
const EVENTS_MAX = 5_000;
const EMAIL = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;
// a calendar's colour where its account names none
const PALETTE = ["#3b6fd8", "#d9822b", "#2f9e6e", "#b34ab3", "#d64545", "#0f8fa6", "#8a6d3b", "#6b5bd6"];

const BASES = { google: "https://www.googleapis.com/calendar/v3", microsoft: "https://graph.microsoft.com/v1.0" };

// An account's token, as its fetch names it: the platform fills it at the
// egress from the connection its owner lent this app (docs/secrets.md).
const bearer = (account) => `Bearer {{${account.placeholder}}}`;

// ids: a calendar is its provider's, its account's and its own; an event
// is its calendar's and its own
const SEP = "\u001f";
const calendarId = (provider, account, id) => [provider, account, id].join(SEP);
const eventId = (calendar, id) => [calendar, id].join(SEP);
function partsOf(id) {
  const [provider, account, calendar, event] = id.split(SEP);
  if (!provider || !account || !calendar) throw new Error("not a calendar's id: read it from calendars or events");
  return { provider, account, calendar, event, calendarKey: calendarId(provider, account, calendar) };
}

function checkRange(from, to) {
  if (to <= from) throw new Error("to comes after from");
  if (to - from > RANGE_MAX_MS) throw new Error("at most 62 days at a time");
}
function checkEmails(list = []) {
  const bad = list.find((e) => !EMAIL.test(e));
  if (bad) throw new Error(`${bad} isn't an email address`);
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const sql = ctx.storage.sql;
    sql.exec(`CREATE TABLE IF NOT EXISTS calendars (
      id TEXT PRIMARY KEY, provider TEXT NOT NULL, account TEXT NOT NULL, name TEXT NOT NULL,
      color TEXT NOT NULL, primary_ INTEGER NOT NULL, writable INTEGER NOT NULL, at INTEGER NOT NULL)`);
    // what its owner chose, kept apart from what is read: a calendar read
    // again keeps its colour and whether it shows
    sql.exec(`CREATE TABLE IF NOT EXISTS choices (id TEXT PRIMARY KEY, shown INTEGER, color TEXT)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS accounts (provider TEXT NOT NULL, account TEXT NOT NULL, label TEXT NOT NULL, error TEXT, at INTEGER NOT NULL, PRIMARY KEY (provider, account))`);
    sql.exec(`CREATE TABLE IF NOT EXISTS events (
      id TEXT PRIMARY KEY, calendar TEXT NOT NULL, title TEXT NOT NULL, start INTEGER NOT NULL, end_ INTEGER NOT NULL,
      all_day INTEGER NOT NULL, location TEXT, attendees TEXT NOT NULL, organizer TEXT, at INTEGER NOT NULL)`);
    sql.exec(`CREATE INDEX IF NOT EXISTS events_when ON events (start, end_)`);
  }

  // ---- queries ----

  calendars() {
    const sql = this.ctx.storage.sql;
    const rows = sql.exec(`SELECT c.id, c.provider, c.account, a.label, c.name, COALESCE(k.color, c.color) AS color,
      COALESCE(k.shown, 1) AS shown, c.primary_, c.writable FROM calendars c LEFT JOIN choices k ON k.id = c.id
      JOIN accounts a ON a.provider = c.provider AND a.account = c.account
      ORDER BY a.label, c.primary_ DESC, c.name`).toArray();
    const accounts = sql.exec("SELECT provider, account, label, error FROM accounts ORDER BY label").toArray();
    const synced = sql.exec("SELECT MAX(at) AS at FROM accounts").one().at;
    return {
      calendars: rows.map((r) => ({ id: r.id, provider: r.provider, account: r.label, accountKey: r.account, name: r.name, color: r.color, shown: r.shown === 1, primary: r.primary_ === 1, writable: r.writable === 1 })),
      accounts: accounts.map((a) => ({ provider: a.provider, account: a.label, accountKey: a.account, ...(a.error ? { error: a.error } : {}) })),
      synced: synced ?? null,
    };
  }

  events({ from, to }) {
    checkRange(from, to);
    // what was kept more than KEEP_MS ago is never shown: read it again
    const rows = this.ctx.storage.sql.exec(`SELECT e.* FROM events e JOIN calendars c ON c.id = e.calendar
      LEFT JOIN choices k ON k.id = c.id WHERE COALESCE(k.shown, 1) = 1 AND e.start < ? AND e.end_ > ? AND e.at >= ?
      ORDER BY e.start LIMIT ?`, to, from, Date.now() - KEEP_MS, EVENTS_MAX).toArray();
    const synced = this.ctx.storage.sql.exec("SELECT MAX(at) AS at FROM accounts").one().at;
    return { events: rows.map(eventOut), synced: synced ?? null };
  }

  // free stretches across every shown calendar, in quarter hours inside
  // the working day where `tz` is (all-day events and declined ones don't
  // take time)
  free({ from, to, minutes = 30, tz = "UTC", startHour = 9, endHour = 17 }) {
    checkRange(from, to);
    if (endHour <= startHour) throw new Error("endHour comes after startHour");
    let hourAt;
    try {
      const f = new Intl.DateTimeFormat("en-US", { timeZone: tz, hour: "numeric", hourCycle: "h23" });
      hourAt = (t) => Number(f.format(t));
    } catch {
      throw new Error(`${tz} isn't a time zone (an IANA name, as Europe/Paris)`);
    }
    const busy = this.events({ from, to }).events.filter((e) => !e.allDay && !declinedByOwner(e, this.#accountOf(e.calendar)));
    const SLOT = 15 * 60_000;
    const out = [];
    let open = null;
    for (let t = Math.ceil(from / SLOT) * SLOT; t + SLOT <= to; t += SLOT) {
      const h = hourAt(t);
      const ok = h >= startHour && h < endHour && !busy.some((e) => e.start < t + SLOT && e.end > t);
      if (ok) open ??= { start: t, end: t + SLOT };
      if (ok) open.end = t + SLOT;
      else if (open) { out.push(open); open = null; }
    }
    if (open) out.push(open);
    return { free: out.filter((s) => s.end - s.start >= minutes * 60_000) };
  }

  // ---- what its owner chooses ----

  show({ id, shown, color }) {
    if (color !== undefined && !/^#[0-9a-fA-F]{6}$/.test(color)) throw new Error("a colour is #rrggbb");
    const sql = this.ctx.storage.sql;
    if (!sql.exec("SELECT 1 FROM calendars WHERE id = ?", id).toArray().length) throw new Error("no such calendar: read calendars");
    sql.exec(`INSERT INTO choices (id, shown, color) VALUES (?, ?, ?) ON CONFLICT (id) DO UPDATE SET
      shown = COALESCE(excluded.shown, shown), color = COALESCE(excluded.color, color)`, id, shown === undefined ? null : shown ? 1 : 0, color ?? null);
    const row = sql.exec("SELECT shown, color FROM choices WHERE id = ?", id).one();
    return { id, shown: row.shown !== 0, color: row.color ?? undefined };
  }

  // What a job read, kept in place of what was: an account's calendars,
  // and their events between from and to; or one event added, changed or
  // gone.
  keep({ read }, call) {
    const sql = this.ctx.storage.sql;
    const now = Date.now();
    // what is kept is a day's at most
    sql.exec("DELETE FROM events WHERE at < ?", now - KEEP_MS);
    for (const a of read.accounts ?? []) {
      sql.exec(`INSERT INTO accounts (provider, account, label, error, at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (provider, account)
        DO UPDATE SET label = excluded.label, error = excluded.error, at = excluded.at`, a.provider, a.account, String(a.label).slice(0, 254), a.error ?? null, now);
    }
    if (read.accounts) {
      // an account no longer lent: its calendars and events go
      const lent = new Set(read.accounts.map((a) => `${a.provider}${SEP}${a.account}`));
      for (const a of sql.exec("SELECT provider, account FROM accounts").toArray()) {
        if (lent.has(`${a.provider}${SEP}${a.account}`)) continue;
        sql.exec("DELETE FROM accounts WHERE provider = ? AND account = ?", a.provider, a.account);
        const cals = sql.exec("SELECT id FROM calendars WHERE provider = ? AND account = ?", a.provider, a.account).toArray();
        for (const c of cals) sql.exec("DELETE FROM events WHERE calendar = ?", c.id);
        sql.exec("DELETE FROM calendars WHERE provider = ? AND account = ?", a.provider, a.account);
      }
    }
    for (const c of (read.calendars ?? []).slice(0, CALENDARS_MAX)) {
      sql.exec(`INSERT INTO calendars (id, provider, account, name, color, primary_, writable, at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT (id) DO UPDATE SET name = excluded.name, color = excluded.color, primary_ = excluded.primary_, writable = excluded.writable, at = excluded.at`,
        c.id, c.provider, c.account, String(c.name).slice(0, 200), c.color, c.primary ? 1 : 0, c.writable ? 1 : 0, now);
    }
    // an account read whole: its calendars it no longer has go
    for (const a of (read.accounts ?? []).filter((a) => !a.error)) {
      const have = new Set((read.calendars ?? []).filter((c) => c.provider === a.provider && c.account === a.account).map((c) => c.id));
      for (const c of sql.exec("SELECT id FROM calendars WHERE provider = ? AND account = ?", a.provider, a.account).toArray()) {
        if (have.has(c.id)) continue;
        sql.exec("DELETE FROM events WHERE calendar = ?", c.id);
        sql.exec("DELETE FROM calendars WHERE id = ?", c.id);
      }
    }
    if (read.range) {
      for (const id of read.range.calendars) sql.exec("DELETE FROM events WHERE calendar = ? AND start < ? AND end_ > ?", id, read.range.to, read.range.from);
    }
    for (const e of read.events ?? []) this.#put(e, now);
    for (const id of read.gone ?? []) sql.exec("DELETE FROM events WHERE id = ?", id);
    call.publish("changes", { at: now });
    return { ok: true };
  }

  // ---- jobs: each reaches the accounts through job.fetch ----

  async refresh({ from, to }, job) {
    checkRange(from, to);
    const accounts = await lentAccounts(job);
    const read = { accounts: [], calendars: [], events: [], range: { from, to, calendars: [] } };
    for (const account of accounts) {
      const provider = PROVIDERS[account.provider];
      try {
        const cals = await provider.calendars(job, account);
        read.accounts.push({ provider: account.provider, account: account.key, label: account.label });
        cals.forEach((c, i) => { c.color ??= PALETTE[(read.calendars.length + i) % PALETTE.length]; });
        read.calendars.push(...cals);
        for (const c of cals) {
          read.events.push(...(await provider.events(job, account, c, from, to)));
          read.range.calendars.push(c.id);
        }
      } catch (e) {
        read.accounts.push({ provider: account.provider, account: account.key, label: account.label, error: e.message });
      }
    }
    await job.call("keep", { read });
    return { calendars: read.calendars.length, events: read.events.length };
  }

  async add(input, job) {
    if (input.end <= input.start) throw new Error("an event ends after it starts");
    checkEmails(input.attendees);
    const { provider, account, calendar, calendarKey } = partsOf(input.calendar);
    const its = await this.#lent(job, provider, account);
    const event = await PROVIDERS[provider].add(job, its, { id: calendarKey, calendar }, input);
    await job.call("keep", { read: { events: [event] } });
    return eventOut(event);
  }

  async change(input, job) {
    if (input.attendees) checkEmails(input.attendees);
    const { provider, account, calendar, event, calendarKey } = partsOf(input.id);
    if (!event) throw new Error("not an event's id: read it from events");
    const its = await this.#lent(job, provider, account);
    const changed = await PROVIDERS[provider].change(job, its, { id: calendarKey, calendar }, event, input);
    await job.call("keep", { read: { events: [changed] } });
    return eventOut(changed);
  }

  async remove({ id }, job) {
    const { provider, account, calendar, event } = partsOf(id);
    if (!event) throw new Error("not an event's id: read it from events");
    const its = await this.#lent(job, provider, account);
    await PROVIDERS[provider].remove(job, its, calendar, event);
    await job.call("keep", { read: { gone: [id] } });
    return { id };
  }

  async #lent(job, provider, account) {
    const its = (await lentAccounts(job)).find((a) => a.provider === provider && a.key === account);
    if (!its) throw new Error(`${account} isn't lent to this calendar now`);
    return its;
  }

  #accountOf(calendar) {
    return this.ctx.storage.sql.exec("SELECT a.label FROM calendars c JOIN accounts a ON a.provider = c.provider AND a.account = c.account WHERE c.id = ?", calendar).toArray()[0]?.label;
  }

  #put(e, now) {
    this.ctx.storage.sql.exec(`INSERT INTO events (id, calendar, title, start, end_, all_day, location, attendees, organizer, at)
      VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT (id) DO UPDATE SET calendar = excluded.calendar, title = excluded.title,
      start = excluded.start, end_ = excluded.end_, all_day = excluded.all_day, location = excluded.location,
      attendees = excluded.attendees, organizer = excluded.organizer, at = excluded.at`,
      e.id, e.calendar, String(e.title ?? "").slice(0, 300), e.start, e.end, e.allDay ? 1 : 0, e.location ?? null,
      JSON.stringify((e.attendees ?? []).slice(0, 100)), e.organizer ?? null, now);
  }
}

function eventOut(r) {
  return {
    id: r.id, calendar: r.calendar, title: r.title, start: r.start, end: r.end_ ?? r.end, allDay: r.all_day === 1 || r.allDay === true,
    ...(r.location ? { location: r.location } : {}),
    attendees: typeof r.attendees === "string" ? JSON.parse(r.attendees) : (r.attendees ?? []),
    ...(r.organizer ? { organizer: r.organizer } : {}),
  };
}

function declinedByOwner(e, account) {
  return e.attendees.some((a) => a.email === account && a.status === "declined");
}

// The accounts its owner lends it, of the providers it reads, each with
// what its fetches name for its token, and where its provider's API is:
// {provider, key (its id, or its provider for one alone), label (its
// email), placeholder, base}.
async function lentAccounts(job) {
  const lent = await job.connections();
  const settings = await job.files.read("calendar.json");
  const bases = { ...BASES, ...(settings ? JSON.parse(settings) : {}) };
  return lent.filter((c) => c.provider in PROVIDERS).flatMap((c) => c.accounts.map((a) => ({
    provider: c.provider,
    key: a.id ?? c.provider,
    label: a.label ?? a.id ?? c.provider,
    placeholder: a.id ? `connection:${c.provider}:${a.id}` : `connection:${c.provider}`,
    base: bases[c.provider],
  })));
}

async function json(job, url, init = {}) {
  const res = await job.fetch(url, init);
  if (res.status === 204) return null;
  // a job's fetch answers at once: its json() is its body read, not a promise
  let body = null;
  try {
    body = res.json();
  } catch {
    body = null;
  }
  if (!res.ok) {
    const said = body?.error?.message ?? body?.error_description ?? `${res.status}`;
    throw new Error(res.status === 401 || res.status === 403 ? `the account refused: ${said}. Connect it again in Settings → Connections` : said);
  }
  return body;
}

const iso = (t) => new Date(t).toISOString();
const dateOnly = (t) => new Date(t).toISOString().slice(0, 10);

// ---- Google Calendar (v3) ----
const google = {
  async calendars(job, account) {
    const body = await json(job, `${account.base}/users/me/calendarList?maxResults=${CALENDARS_MAX}`, { headers: { authorization: bearer(account) } });
    return (body.items ?? []).filter((c) => !c.deleted && !c.hidden).map((c) => ({
      id: calendarId("google", account.key, c.id), provider: "google", account: account.key,
      name: c.summaryOverride ?? c.summary ?? c.id, color: c.backgroundColor, primary: !!c.primary,
      writable: c.accessRole === "owner" || c.accessRole === "writer", calendar: c.id,
    }));
  },
  async events(job, account, cal, from, to) {
    const q = new URLSearchParams({ timeMin: iso(from), timeMax: iso(to), singleEvents: "true", orderBy: "startTime", maxResults: String(EVENTS_PER_CALENDAR) });
    const body = await json(job, `${account.base}/calendars/${encodeURIComponent(cal.calendar)}/events?${q}`, { headers: { authorization: bearer(account) } });
    return (body.items ?? []).filter((e) => e.status !== "cancelled").map((e) => fromGoogle(cal.id, e));
  },
  async add(job, account, cal, input) {
    const body = await json(job, `${account.base}/calendars/${encodeURIComponent(cal.calendar)}/events?sendUpdates=all`, {
      method: "POST", headers: { authorization: bearer(account), "content-type": "application/json" }, body: JSON.stringify(toGoogle(input)),
    });
    return fromGoogle(cal.id, body);
  },
  async change(job, account, cal, event, input) {
    const body = await json(job, `${account.base}/calendars/${encodeURIComponent(cal.calendar)}/events/${encodeURIComponent(event)}?sendUpdates=all`, {
      method: "PATCH", headers: { authorization: bearer(account), "content-type": "application/json" }, body: JSON.stringify(toGoogle(input)),
    });
    return fromGoogle(cal.id, body);
  },
  async remove(job, account, calendar, event) {
    await json(job, `${account.base}/calendars/${encodeURIComponent(calendar)}/events/${encodeURIComponent(event)}?sendUpdates=all`, {
      method: "DELETE", headers: { authorization: bearer(account) },
    });
  },
};

function fromGoogle(cal, e) {
  const allDay = !!e.start?.date;
  const at = (t) => (t.dateTime ? Date.parse(t.dateTime) : Date.parse(`${t.date}T00:00:00Z`));
  return {
    id: eventId(cal, e.id), calendar: cal, title: e.summary ?? "", start: at(e.start), end: at(e.end), allDay,
    location: e.location, organizer: e.organizer?.email,
    attendees: (e.attendees ?? []).map((a) => ({ email: a.email, status: a.responseStatus })),
  };
}

function toGoogle({ title, start, end, allDay, location, notes, attendees, tz }) {
  const when = (t) => (allDay ? { date: dateOnly(t) } : { dateTime: iso(t), ...(tz ? { timeZone: tz } : {}) });
  return {
    ...(title !== undefined ? { summary: title } : {}),
    ...(start !== undefined ? { start: when(start) } : {}),
    ...(end !== undefined ? { end: when(end) } : {}),
    ...(location !== undefined ? { location } : {}),
    ...(notes !== undefined ? { description: notes } : {}),
    ...(attendees !== undefined ? { attendees: attendees.map((email) => ({ email })) } : {}),
  };
}

// ---- Microsoft 365 (Graph) ----
const microsoft = {
  async calendars(job, account) {
    const body = await json(job, `${account.base}/me/calendars?$top=${CALENDARS_MAX}`, { headers: { authorization: bearer(account) } });
    return (body.value ?? []).map((c) => ({
      id: calendarId("microsoft", account.key, c.id), provider: "microsoft", account: account.key,
      name: c.name, color: /^#[0-9a-fA-F]{6}$/.test(c.hexColor ?? "") ? c.hexColor : undefined, primary: !!c.isDefaultCalendar,
      writable: c.canEdit !== false, calendar: c.id,
    }));
  },
  async events(job, account, cal, from, to) {
    const q = new URLSearchParams({ startDateTime: iso(from), endDateTime: iso(to), $top: String(EVENTS_PER_CALENDAR), $orderby: "start/dateTime" });
    const body = await json(job, `${account.base}/me/calendars/${encodeURIComponent(cal.calendar)}/calendarView?${q}`, {
      headers: { authorization: bearer(account), prefer: 'outlook.timezone="UTC"' },
    });
    return (body.value ?? []).filter((e) => !e.isCancelled).map((e) => fromGraph(cal.id, e));
  },
  async add(job, account, cal, input) {
    const body = await json(job, `${account.base}/me/calendars/${encodeURIComponent(cal.calendar)}/events`, {
      method: "POST", headers: { authorization: bearer(account), "content-type": "application/json", prefer: 'outlook.timezone="UTC"' }, body: JSON.stringify(toGraph(input)),
    });
    return fromGraph(cal.id, body);
  },
  async change(job, account, cal, event, input) {
    const body = await json(job, `${account.base}/me/events/${encodeURIComponent(event)}`, {
      method: "PATCH", headers: { authorization: bearer(account), "content-type": "application/json", prefer: 'outlook.timezone="UTC"' }, body: JSON.stringify(toGraph(input)),
    });
    return fromGraph(cal.id, body);
  },
  async remove(job, account, _calendar, event) {
    await json(job, `${account.base}/me/events/${encodeURIComponent(event)}`, { method: "DELETE", headers: { authorization: bearer(account) } });
  },
};

function fromGraph(cal, e) {
  const at = (t) => Date.parse(`${t.dateTime.replace(/\.\d+$/, "")}Z`);
  return {
    id: eventId(cal, e.id), calendar: cal, title: e.subject ?? "", start: at(e.start), end: at(e.end), allDay: !!e.isAllDay,
    location: e.location?.displayName || undefined, organizer: e.organizer?.emailAddress?.address,
    attendees: (e.attendees ?? []).map((a) => ({ email: a.emailAddress?.address, status: graphStatus(a.status?.response) })),
  };
}
const graphStatus = (r) => ({ accepted: "accepted", declined: "declined", tentativelyAccepted: "tentative", none: "needsAction", notResponded: "needsAction", organizer: "accepted" })[r] ?? "needsAction";

function toGraph({ title, start, end, allDay, location, notes, attendees }) {
  const when = (t) => ({ dateTime: allDay ? `${dateOnly(t)}T00:00:00` : iso(t).replace("Z", ""), timeZone: "UTC" });
  return {
    ...(title !== undefined ? { subject: title } : {}),
    ...(start !== undefined ? { start: when(start) } : {}),
    ...(end !== undefined ? { end: when(end) } : {}),
    ...(allDay !== undefined ? { isAllDay: allDay } : {}),
    ...(location !== undefined ? { location: { displayName: location } } : {}),
    ...(notes !== undefined ? { body: { contentType: "text", content: notes } } : {}),
    ...(attendees !== undefined ? { attendees: attendees.map((address) => ({ emailAddress: { address }, type: "required" })) } : {}),
  };
}

const PROVIDERS = { google, microsoft };
