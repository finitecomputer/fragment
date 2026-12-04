// The Schedules page (`/schedules`; Paul, 2026-11-10): every scheduled job
// across the person's own fragments, read-only, in one list: the soonest
// next run first, the paused last. A job is
// - a scheduled record (`GET /api/f/{name}/schedules`): an agent's routine
//   (`{kind: "routine", text}` on its agent fragment's `tasks`, named by
//   its text's first line) or any other (named by its channel);
// - an app's cron trigger (`GET /api/f/{name}/triggers`), named by the job
//   it runs.
// A row says its name, its schedule in words (the platform's `said`, in
// UTC), its next run in the person's own time, and its fragment, which it
// opens; "Paused" on a paused one. Pausing and removing stay where they
// are (the CLI, an agent's own tools).
//
// Each fragment asked is read on each open, a few at a time, and the page
// drawn as each answers; one that failed is one quiet line, and the rest
// stand. What is asked: the person's own fragments but chats, skills and
// session archives (`asked`), so a person with many chats wakes none.
//
// Its first tab is the person's calendar (FIN-1066): their own app made
// from the `calendar` template, by its label (`calendar--…`, as Set up
// makes it), framed here as its window would be; none yet, a card that
// makes one. Their agents plan in it too, through its operations.
//
// The shell owns the page's place and its helpers (`h`): `api`, `el`,
// `seg`, `art` (a fragment's icon), `named`, `fragments` (the person's
// list), `openApp`, `leaveSidebar`, `frame` (a fragment's framed page),
// `labelOf` and `reload` (the list read again).

// fragments read at once
export const READS_AT_ONCE = 4;
// a routine's name: its text's first line, at most this many characters
const NAME_MAX = 80;

export const asked = (f) => f.role === "owner" && f.kind !== "chat" && f.kind !== "skills" && f.kind !== "sessions";

const firstLine = (text) => (typeof text === "string" ? text.split("\n").map((l) => l.trim()).find(Boolean) ?? "" : "");
const cut = (s) => (s.length > NAME_MAX ? `${s.slice(0, NAME_MAX - 1).trimEnd()}…` : s);

// A scheduled record's name: a routine's text, else its channel.
export function scheduleName(s) {
  const line = s.record?.kind === "routine" ? firstLine(s.record.text) : "";
  return line ? cut(line) : s.channel;
}

// The rows of what each fragment answered (`answers`: name → {schedules,
// triggers}, or {failed: true}), soonest first, paused last; and the
// fragments that failed, in the order given.
export function scheduleRows(answers) {
  const rows = [];
  const failed = [];
  for (const [fragment, a] of answers) {
    if (a.failed) {
      failed.push(fragment);
      continue;
    }
    for (const s of a.schedules ?? []) {
      rows.push({ key: `schedule:${fragment}:${s.id}`, fragment, name: scheduleName(s), said: s.said, nextAt: s.paused ? null : s.nextAt ?? null, paused: !!s.paused });
    }
    for (const t of a.triggers ?? []) {
      if (typeof t.cron !== "string") continue;
      rows.push({ key: `cron:${fragment}:${t.run}:${t.cron}`, fragment, name: t.run, said: t.said ?? t.cron, nextAt: t.paused ? null : t.nextAt ?? null, paused: !!t.paused });
    }
  }
  const at = (r) => (r.paused ? Infinity : r.nextAt ?? Number.MAX_SAFE_INTEGER);
  rows.sort((a, b) => Number(a.paused) - Number(b.paused) || at(a) - at(b) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  return { rows, failed };
}

// A next run in the person's own time: "Today 9:00 AM", else its day.
export function nextSaid(at, now = Date.now()) {
  const d = new Date(at), today = new Date(now);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === today.toDateString()) return `Today ${time}`;
  const year = d.getFullYear() === today.getFullYear() ? {} : { year: "numeric" };
  return d.toLocaleString([], { weekday: "short", month: "short", day: "numeric", ...year, hour: "numeric", minute: "2-digit" });
}

// the person's calendar: their own app labelled `calendar`
export const calendarOf = (fragments, labelOf) => fragments.find((f) => f.kind === "app" && f.role === "owner" && labelOf(f.name) === "calendar") ?? null;

// the tab last chosen, kept on this device
const TAB = "finite.schedules.tab.v1";
const tabKept = () => { try { return localStorage.getItem(TAB) === "routines" ? "routines" : "calendar"; } catch { return "calendar"; } };

export function createSchedulesPage(page, h) {
  const { el } = h;
  let shown = false;
  let tab = tabKept();
  let framedName = null;
  // each open is a visit: what answers for an earlier one changes nothing
  let visit = 0;
  let answers = new Map();
  let reading = 0;
  let parts = null;

  function build() {
    const wrap = el("div", "schedules-layout");
    const head = el("header", "schedules-intro");
    head.append(el("h1", null, "Schedules"));
    // Calendar or Routines, as the Apps page's tabs
    const tabs = el("div", "apps-tabs schedules-tabs");
    tabs.setAttribute("role", "tablist");
    const tabButtons = ["calendar", "routines"].map((t) => {
      const b = el("button", "apps-tab", t === "calendar" ? "Calendar" : "Routines");
      b.type = "button";
      b.setAttribute("role", "tab");
      b.dataset.tab = t;
      b.onclick = () => {
        tab = t;
        try { localStorage.setItem(TAB, t); } catch {}
        render();
      };
      return b;
    });
    tabs.append(...tabButtons);
    head.append(tabs);
    const calendar = el("div", "schedules-calendar");
    const routines = el("div", "schedules-routines");
    const list = el("div", "schedules-list");
    const failed = el("div", "schedules-failed");
    routines.append(list, failed);
    wrap.append(head, calendar, routines);
    page.replaceChildren(wrap);
    parts = { wrap, list, failed, calendar, routines, tabButtons };
  }

  // The calendar's tab: its page in a frame, kept while it is the same
  // app; none, a card that makes one.
  function drawCalendar() {
    const app = calendarOf(h.fragments(), h.labelOf ?? ((n) => n));
    if (app && app.name === framedName) return;
    framedName = app?.name ?? null;
    if (app && h.frame) {
      parts.calendar.replaceChildren(h.frame(app.name));
      return;
    }
    const card = el("div", "schedules-setup");
    card.append(el("h2", null, "Your calendar"), el("p", "muted schedules-setup-text", "Plan your days, and let your agents plan with you: they see and change the same events. Mirror it to your Google account so invitations go out from there."));
    const make = el("button", "primary", "Set up calendar");
    make.type = "button";
    make.onclick = async () => {
      make.disabled = true;
      try {
        // members only: what a link opens is lent nothing (its mirror stops)
        await h.api("POST", "/api/fragments", { label: "calendar", template: "calendar", title: "Calendar", visibility: "members" });
        await h.reload?.();
        render();
      } catch (e) {
        make.disabled = false;
        card.append(el("p", "muted schedules-setup-text", `It was not made: ${e.message}`));
      }
    };
    card.append(make);
    parts.calendar.replaceChildren(card);
  }

  function row(r) {
    const open = el("button", "schedules-row");
    open.type = "button";
    open.dataset.key = r.key;
    const face = el("span", "schedules-art");
    face.append(h.art(r.fragment));
    const main = el("span", "schedules-main");
    const line = el("span", "schedules-line");
    line.append(el("span", "label", r.name));
    if (r.paused) line.append(el("span", "schedules-chip", "Paused"));
    if (r.nextAt) {
      const time = el("time", null, nextSaid(r.nextAt));
      time.dateTime = new Date(r.nextAt).toISOString();
      time.title = new Date(r.nextAt).toLocaleString();
      line.append(time);
    }
    const sub = el("span", "schedules-sub");
    sub.append(el("span", "schedules-said", r.said.charAt(0).toUpperCase() + r.said.slice(1)), h.named(el("span", "schedules-fragment"), r.fragment));
    main.append(line, sub);
    open.append(face, main);
    open.onclick = () => {
      h.openApp(r.fragment);
      h.leaveSidebar();
    };
    return open;
  }

  function render() {
    if (!shown) return;
    if (!parts) build();
    parts.wrap.classList.toggle("on-calendar", tab === "calendar");
    for (const b of parts.tabButtons) b.setAttribute("aria-selected", String(b.dataset.tab === tab));
    parts.calendar.hidden = tab !== "calendar";
    parts.routines.hidden = tab !== "routines";
    if (tab === "calendar") drawCalendar();
    const { rows, failed } = scheduleRows(answers);
    if (rows.length) parts.list.replaceChildren(...rows.map(row));
    else parts.list.replaceChildren(...(reading ? [] : [el("p", "muted schedules-empty", "No schedules")]));
    parts.failed.replaceChildren(...failed.map((name) => h.named(el("p", "muted"), name, (t) => `${t} was not read`)));
  }

  // One fragment's schedules and cron triggers, kept for this visit.
  async function read(name, mine) {
    const at = `/api/f/${h.seg(name)}`;
    // both settled before the next is asked: a quick failure of one holds
    // its place until the other answers
    const [s, t] = await Promise.allSettled([h.api("GET", `${at}/schedules`), h.api("GET", `${at}/triggers`)]);
    const answer = s.status === "fulfilled" && t.status === "fulfilled" ? { schedules: s.value.schedules, triggers: t.value.triggers } : { failed: true };
    if (mine !== visit) return;
    answers.set(name, answer);
    render();
  }

  // Every fragment asked, `READS_AT_ONCE` at a time.
  async function readAll() {
    const mine = ++visit;
    answers = new Map();
    const names = h.fragments().filter(asked).map((f) => f.name);
    reading = names.length;
    let next = 0;
    const worker = async () => {
      while (next < names.length && mine === visit) {
        await read(names[next++], mine);
        if (mine === visit) reading--;
      }
    };
    render();
    await Promise.all(Array.from({ length: Math.min(READS_AT_ONCE, names.length) }, worker));
    if (mine === visit) render();
  }

  return {
    open() {
      shown = true;
      readAll();
    },
    close() {
      shown = false;
      ++visit;
      // its frame goes with the page: opened again, it is framed again
      framedName = null;
      parts?.calendar.replaceChildren();
    },
  };
}
