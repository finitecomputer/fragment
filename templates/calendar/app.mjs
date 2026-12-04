// The calendar app (FIN-1066): a person's calendar, and their agents',
// held here: its events are the one home of themselves. People and
// agents change them through the same operations. A calendar may be
// mirrored to a Google account its owner lends it (Settings →
// Connections): each change goes out to that account's own calendar, so
// Google sends the invitations, and nothing is read back from it.
//
// The mirror goes through the outbox: a change publishes the event's id,
// whose trigger (`mirror`) sends it by `job.fetch` with `Authorization:
// Bearer {{connection:google:<account>}}`, filled at the platform's
// egress: this code never holds a token. Where Google's API is: its own,
// unless the app's `calendar.json` names a stand-in (a dev stack's fake).
import { DurableObject } from "cloudflare:workers";

const RANGE_MAX_MS = 62 * 86_400_000;
const EVENTS_MAX = 5_000;
const CALENDARS_MAX = 30;
const EMAIL = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;
const COLOR = /^#[0-9a-fA-F]{6}$/;
const PALETTE = ["#3b6fd8", "#2f9e6e", "#d9822b", "#b34ab3", "#d64545", "#0f8fa6", "#8a6d3b", "#6b5bd6"];
const BASES = { google: "https://www.googleapis.com/calendar/v3" };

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
      id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, color TEXT NOT NULL, shown INTEGER NOT NULL DEFAULT 1,
      mirror_provider TEXT, mirror_account TEXT)`);
    // version: each change's, so a mirror's answer counts only for the
    // change it sent; deleted: kept until its mirror is told
    sql.exec(`CREATE TABLE IF NOT EXISTS events (
      id INTEGER PRIMARY KEY AUTOINCREMENT, calendar INTEGER NOT NULL, title TEXT NOT NULL, start INTEGER NOT NULL, end_ INTEGER NOT NULL,
      all_day INTEGER NOT NULL DEFAULT 0, location TEXT, notes TEXT, attendees TEXT NOT NULL DEFAULT '[]',
      version INTEGER NOT NULL DEFAULT 1, remote TEXT, remote_provider TEXT, remote_account TEXT,
      mirror TEXT NOT NULL DEFAULT 'no', mirror_error TEXT, deleted INTEGER NOT NULL DEFAULT 0)`);
    sql.exec("CREATE INDEX IF NOT EXISTS events_when ON events (start, end_)");
    // the accounts lent it, as the accounts job last read them
    sql.exec("CREATE TABLE IF NOT EXISTS accounts (provider TEXT NOT NULL, account TEXT NOT NULL, label TEXT NOT NULL, PRIMARY KEY (provider, account))");
    // a calendar to begin with
    if (sql.exec("SELECT COUNT(*) AS n FROM calendars").one().n === 0) {
      sql.exec("INSERT INTO calendars (name, color) VALUES (?, ?)", "Personal", PALETTE[0]);
    }
  }

  // ---- queries ----

  calendars() {
    const sql = this.ctx.storage.sql;
    const accounts = sql.exec("SELECT provider, account, label FROM accounts ORDER BY label").toArray();
    const label = (p, a) => accounts.find((x) => x.provider === p && x.account === a)?.label ?? a;
    const calendars = sql.exec("SELECT * FROM calendars ORDER BY id").toArray().map((c) => ({
      id: c.id, name: c.name, color: c.color, shown: c.shown === 1,
      mirror: c.mirror_provider ? { provider: c.mirror_provider, account: c.mirror_account, label: label(c.mirror_provider, c.mirror_account) } : null,
    }));
    return { calendars, accounts };
  }

  events({ from, to }) {
    checkRange(from, to);
    const rows = this.ctx.storage.sql.exec(`SELECT e.* FROM events e JOIN calendars c ON c.id = e.calendar
      WHERE c.shown = 1 AND e.deleted = 0 AND e.start < ? AND e.end_ > ? ORDER BY e.start LIMIT ?`, to, from, EVENTS_MAX).toArray();
    return { events: rows.map(eventOut) };
  }

  // free stretches across every shown calendar, in quarter hours inside the
  // working day where `tz` is (all-day events take no time)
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
    const busy = this.events({ from, to }).events.filter((e) => !e.allDay);
    const SLOT = 15 * 60_000;
    const out = [];
    let open = null;
    for (let t = Math.ceil(from / SLOT) * SLOT; t + SLOT <= to; t += SLOT) {
      const h = hourAt(t);
      const ok = h >= startHour && h < endHour && !busy.some((e) => e.start < t + SLOT && e.end > t);
      if (ok) {
        open ??= { start: t, end: t };
        open.end = t + SLOT;
      } else if (open) {
        out.push(open);
        open = null;
      }
    }
    if (open) out.push(open);
    return { free: out.filter((s) => s.end - s.start >= minutes * 60_000) };
  }

  // the mirror job's: one event, and where it goes
  pending({ id }) {
    const e = this.ctx.storage.sql.exec(`SELECT e.*, c.mirror_provider, c.mirror_account FROM events e
      JOIN calendars c ON c.id = e.calendar WHERE e.id = ?`, id).toArray()[0];
    if (!e) return { event: null };
    return {
      event: { ...eventOut(e), version: e.version, deleted: e.deleted === 1, remote: e.remote },
      // an event sent before goes on to where it went: a calendar's mirror
      // moved since mirrors its events from then on
      to: e.remote ? { provider: e.remote_provider, account: e.remote_account } : e.mirror_provider ? { provider: e.mirror_provider, account: e.mirror_account } : null,
    };
  }

  // ---- events ----

  add(input, call) {
    this.#check(input);
    this.#calendar(input.calendar);
    const sql = this.ctx.storage.sql;
    const { id } = sql.exec(`INSERT INTO events (calendar, title, start, end_, all_day, location, notes, attendees)
      VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id`, input.calendar, input.title, input.start, input.end, input.allDay ? 1 : 0,
      input.location ?? null, input.notes ?? null, JSON.stringify(input.attendees ?? [])).one();
    this.#send(id, call);
    return eventOut(this.#event(id));
  }

  change(input, call) {
    const was = this.#event(input.id);
    const next = { ...eventOut(was), ...input };
    this.#check(next);
    if (input.calendar !== undefined) this.#calendar(input.calendar);
    this.ctx.storage.sql.exec(`UPDATE events SET calendar = ?, title = ?, start = ?, end_ = ?, all_day = ?, location = ?, notes = ?,
      attendees = ?, version = version + 1 WHERE id = ?`, next.calendar, next.title, next.start, next.end, next.allDay ? 1 : 0,
      next.location ?? null, next.notes ?? null, JSON.stringify(next.attendees ?? []), input.id);
    this.#send(input.id, call);
    return eventOut(this.#event(input.id));
  }

  remove({ id }, call) {
    const e = this.#event(id);
    const sql = this.ctx.storage.sql;
    // one its mirror holds goes from there too, then from here
    if (e.remote) {
      sql.exec("UPDATE events SET deleted = 1, version = version + 1 WHERE id = ?", id);
      this.#send(id, call);
    } else {
      sql.exec("DELETE FROM events WHERE id = ?", id);
    }
    return { id };
  }

  // ---- calendars ----

  add_calendar({ name, color }) {
    if (color !== undefined && !COLOR.test(color)) throw new Error("a colour is #rrggbb");
    const sql = this.ctx.storage.sql;
    const n = sql.exec("SELECT COUNT(*) AS n FROM calendars").one().n;
    if (n >= CALENDARS_MAX) throw new Error(`at most ${CALENDARS_MAX} calendars`);
    const { id } = sql.exec("INSERT INTO calendars (name, color) VALUES (?, ?) RETURNING id", name, color ?? PALETTE[n % PALETTE.length]).one();
    return this.calendars().calendars.find((c) => c.id === id);
  }

  change_calendar({ id, name, color, shown, mirror }) {
    this.#calendar(id);
    if (color !== undefined && !COLOR.test(color)) throw new Error("a colour is #rrggbb");
    const sql = this.ctx.storage.sql;
    if (mirror) {
      const lent = sql.exec("SELECT 1 FROM accounts WHERE provider = ? AND account = ?", mirror.provider, mirror.account).toArray().length;
      if (!lent) throw new Error("that account isn't lent to this calendar: lend it in Settings → Connections");
    }
    sql.exec(`UPDATE calendars SET name = COALESCE(?, name), color = COALESCE(?, color), shown = COALESCE(?, shown) WHERE id = ?`,
      name ?? null, color ?? null, shown === undefined ? null : shown ? 1 : 0, id);
    if (mirror !== undefined) sql.exec("UPDATE calendars SET mirror_provider = ?, mirror_account = ? WHERE id = ?", mirror?.provider ?? null, mirror?.account ?? null, id);
    return this.calendars().calendars.find((c) => c.id === id);
  }

  remove_calendar({ id }, call) {
    this.#calendar(id);
    const sql = this.ctx.storage.sql;
    if (sql.exec("SELECT COUNT(*) AS n FROM calendars").one().n <= 1) throw new Error("a calendar keeps at least one calendar");
    for (const e of sql.exec("SELECT id, remote FROM events WHERE calendar = ? AND deleted = 0", id).toArray()) this.remove({ id: e.id }, call);
    // what is still to be told stays, on no calendar of its own: the mirror finds its place by its remote
    sql.exec("UPDATE events SET calendar = (SELECT MIN(id) FROM calendars WHERE id != ?) WHERE calendar = ?", id, id);
    sql.exec("DELETE FROM calendars WHERE id = ?", id);
    return { id };
  }

  // ---- the mirror ----

  async accounts(_input, job) {
    const accounts = await lentAccounts(job);
    await job.call("keep_accounts", { accounts: accounts.map(({ provider, account, label }) => ({ provider, account, label })) });
    return { accounts: accounts.length };
  }

  keep_accounts({ accounts }) {
    const sql = this.ctx.storage.sql;
    sql.exec("DELETE FROM accounts");
    for (const a of accounts) sql.exec("INSERT OR REPLACE INTO accounts (provider, account, label) VALUES (?, ?, ?)", String(a.provider), String(a.account), String(a.label).slice(0, 254));
    return { ok: true };
  }

  // One event's change, sent to where it is mirrored: added, changed, or
  // gone. A failure is kept on the event, said on its card.
  async mirror({ record }, job) {
    const id = record?.body?.id;
    if (!Number.isInteger(id)) return { skipped: "no event" };
    const { event, to } = await job.call("pending", { id });
    if (!event || !to) return { skipped: "not mirrored" };
    const account = (await lentAccounts(job)).find((a) => a.provider === to.provider && a.account === to.account);
    if (!account) {
      await job.call("mirrored", { id, version: event.version, error: "its Google account isn't lent to this calendar now" });
      return { failed: "not lent" };
    }
    try {
      const at = `${account.base}/calendars/primary/events`;
      const headers = { authorization: `Bearer {{${account.placeholder}}}`, "content-type": "application/json" };
      if (event.deleted) {
        if (event.remote) await send(job, `${at}/${encodeURIComponent(event.remote)}?sendUpdates=all`, { method: "DELETE", headers }, true);
        await job.call("mirrored", { id, version: event.version, gone: true });
        return { gone: id };
      }
      const body = JSON.stringify(toGoogle(event));
      const sent = event.remote
        ? await send(job, `${at}/${encodeURIComponent(event.remote)}?sendUpdates=all`, { method: "PATCH", headers, body })
        : await send(job, `${at}?sendUpdates=all`, { method: "POST", headers, body });
      await job.call("mirrored", { id, version: event.version, remote: sent.id });
      return { sent: id };
    } catch (e) {
      await job.call("mirrored", { id, version: event.version, error: String(e.message).slice(0, 500) });
      return { failed: e.message };
    }
  }

  mirrored({ id, version, remote, gone, error }) {
    const sql = this.ctx.storage.sql;
    const e = sql.exec(`SELECT e.version, e.remote, c.mirror_provider, c.mirror_account FROM events e LEFT JOIN calendars c ON c.id = e.calendar WHERE e.id = ?`, id).toArray()[0];
    if (!e) return { ok: true };
    if (gone) {
      sql.exec("DELETE FROM events WHERE id = ? AND deleted = 1", id);
      return { ok: true };
    }
    if (remote && !e.remote) sql.exec("UPDATE events SET remote = ?, remote_provider = ?, remote_account = ? WHERE id = ?", remote, e.mirror_provider, e.mirror_account, id);
    // a later change sent since: its own answer says how it went
    if (e.version !== version) return { ok: true };
    sql.exec("UPDATE events SET mirror = ?, mirror_error = ? WHERE id = ?", error ? "failed" : "yes", error ?? null, id);
    return { ok: true };
  }

  // ---- its own ----

  #check({ title, start, end, attendees }) {
    if (title !== undefined && !String(title).trim()) throw new Error("an event has a title");
    if (end <= start) throw new Error("an event ends after it starts");
    checkEmails(attendees);
  }

  #calendar(id) {
    const c = this.ctx.storage.sql.exec("SELECT * FROM calendars WHERE id = ?", id).toArray()[0];
    if (!c) throw new Error(`no calendar ${id}: read calendars`);
    return c;
  }

  #event(id) {
    const e = this.ctx.storage.sql.exec("SELECT * FROM events WHERE id = ? AND deleted = 0", id).toArray()[0];
    if (!e) throw new Error(`no event ${id}`);
    return e;
  }

  // a change on a mirrored calendar (or one sent before) goes out, after it commits
  #send(id, call) {
    const e = this.ctx.storage.sql.exec("SELECT e.remote, c.mirror_provider FROM events e JOIN calendars c ON c.id = e.calendar WHERE e.id = ?", id).toArray()[0];
    if (!e?.remote && !e?.mirror_provider) return;
    this.ctx.storage.sql.exec("UPDATE events SET mirror = 'sending', mirror_error = NULL WHERE id = ?", id);
    call.publish("outbox", { id });
  }
}

function eventOut(r) {
  return {
    id: r.id, calendar: r.calendar, title: r.title, start: r.start, end: r.end_ ?? r.end, allDay: r.all_day === 1 || r.allDay === true,
    ...(r.location ? { location: r.location } : {}),
    ...(r.notes ? { notes: r.notes } : {}),
    attendees: typeof r.attendees === "string" ? JSON.parse(r.attendees) : (r.attendees ?? []),
    mirrored: r.mirror ?? "no",
    ...(r.mirror_error ? { mirrorError: r.mirror_error } : {}),
  };
}

// The accounts its owner lends it, of the providers it mirrors to, each
// with what its fetches name for its token and where its API is:
// {provider, account (its id, or its provider for one alone), label (its
// email), placeholder, base}.
async function lentAccounts(job) {
  const lent = await job.connections();
  const settings = await job.files.read("calendar.json");
  const bases = { ...BASES, ...(settings ? JSON.parse(settings) : {}) };
  return lent.filter((c) => c.provider in BASES).flatMap((c) => c.accounts.map((a) => ({
    provider: c.provider,
    account: a.id ?? c.provider,
    label: a.label ?? a.id ?? c.provider,
    placeholder: a.id ? `connection:${c.provider}:${a.id}` : `connection:${c.provider}`,
    base: bases[c.provider],
  })));
}

// A request to Google: its answer read (a job's fetch answers at once:
// its json() is its body read), or why not.
async function send(job, url, init, gone = false) {
  const res = await job.fetch(url, init);
  if (res.status === 204 || (gone && res.status === 410) || (gone && res.status === 404)) return null;
  let body = null;
  try {
    body = res.json();
  } catch {
    body = null;
  }
  if (!res.ok) {
    const said = body?.error?.message ?? `${res.status}`;
    throw new Error(res.status === 401 || res.status === 403 ? `Google refused: ${said}. Connect it again in Settings → Connections` : said);
  }
  return body;
}

const iso = (t) => new Date(t).toISOString();
const dateOnly = (t) => new Date(t).toISOString().slice(0, 10);

function toGoogle({ title, start, end, allDay, location, notes, attendees }) {
  const when = (t) => (allDay ? { date: dateOnly(t) } : { dateTime: iso(t) });
  return {
    summary: title, start: when(start), end: when(end),
    location: location ?? "", description: notes ?? "",
    attendees: (attendees ?? []).map((email) => ({ email })),
  };
}
