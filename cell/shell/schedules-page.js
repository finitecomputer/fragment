// The Schedules page (`/schedules`; FIN-1099): every scheduled job across the
// person's own fragments — agent routines and app cron jobs — in both a
// visual Calendar (Day / Week / Month) and List view, with Pause / Resume /
// Delete controls, past run history, and a bottom "Ask about your week" bar.
//
// Visual design stays faithful to Skyler's PR #1711 calendar pass (quiet
// header, hairline grid, collapsible mini-month & source rail, floating
// popover card, bottom ask composer) while treating fires as instants:
// - Schedules firing > 4 times on their busiest day in view move into a
//   pinned Repeating Band above the grid with 24-hour micro-strips (red tick
//   = recorded failure).
// - Human-scale schedules (1–4/day) render as compact single-line pins on the
//   hour grid; Month collapses daily/frequent repeats into week-spanning bars.
// - The red "now" line is the truth seam: before it, only recorded firings
//   and runs appear (never projected cron); failures stay full-strength red.
//
// Each fragment asked is read on each open, a few at a time (`READS_AT_ONCE`),
// excluding chats, skills and session archives (`asked`), so a person with
// many chats wakes none.

import { calendarSetup } from "./calendar-setup.js";
import {
  DAY_MS,
  HOUR_MS,
  MONTH_BAR_DAYS_CUTOFF,
  REPEAT_DAILY_CUTOFF,
  addDays,
  classifySchedule,
  dayHasFutureOccurrence,
  dayMicroCells,
  formatHourMinute,
  formatTimeShort,
  joinRoutineOutcomes,
  layoutPins,
  localCadence,
  localDayKey,
  localTimeZoneId,
  localTimeZoneLabel,
  normalizeAppRuns,
  normalizeRoutineFires,
  parseCron,
  startOfDay,
  startOfMonth,
  startOfWeek,
} from "./schedules-cron.js";
import {
  formatEventTimeRange,
  invokeCalendarOp,
  isBandEvent,
  isUtcDayAligned,
  layoutTimedEvents,
  normalizeCalendars,
  normalizeEvents,
  parseAllDayRange,
  parseAttendeesInput,
  parseCalendarSource,
  parseLocalDateTimeInput,
  spanAcrossDays,
  toLocalDateInput,
  toLocalDateTimeInput,
} from "./schedules-sources.js";

// fragments read at once
export const READS_AT_ONCE = 4;
// a routine's name: its text's first line, at most this many characters
const NAME_MAX = 80;
// a calendar source's own reason for not loading, as much as one line holds
const ERROR_MAX = 200;
const HOUR_PX = 48;
const HISTORY_LIMIT = 200;
const ASK_MAX_CHARS = 4000;

const TAB_KEY = "finite.schedules.tab.v1";
const VIEW_KEY = "finite.schedules.view.v1";
const HIDDEN_KEY = "finite.schedules.hidden.v1";
const SHOWN_KEY = "finite.schedules.shown.v1";
const PAUSED_KEY = "finite.schedules.showPaused.v1";
const RAIL_KEY = "finite.schedules.rail.v1";

// Non-red fallback palette matching agent-color.js (red stays reserved for
// the "now" line and recorded failures).
const PALETTE = ["#80afe9", "#62c8af", "#a88bea", "#eda978", "#b7c878", "#dc91b6"];

export const asked = (f) => f.role === "owner" && f.kind !== "chat" && f.kind !== "skills" && f.kind !== "sessions";

const firstLine = (text) => (typeof text === "string" ? text.split("\n").map((l) => l.trim()).find(Boolean) ?? "" : "");
const cut = (s) => (s.length > NAME_MAX ? `${s.slice(0, NAME_MAX - 1).trimEnd()}…` : s);

// A scheduled record's name: a routine's text, else its channel.
export function scheduleName(s) {
  const line = s.record?.kind === "routine" ? firstLine(s.record.text) : "";
  return line ? cut(line) : s.channel;
}

function hashColor(id) {
  let h = 0x811c9dc5;
  for (let i = 0; i < id.length; i++) h = Math.imul(h ^ id.charCodeAt(i), 0x01000193) >>> 0;
  return PALETTE[h % PALETTE.length];
}

function describeTrigger(t) {
  if (typeof t.channel === "string") return `channel trigger on ${t.channel}`;
  if (typeof t.files === "string") return `file trigger on ${t.files}`;
  if (t.installed) return "install trigger";
  if (t.woke) return "wake trigger";
  if (typeof t.cron === "string") return `cron (${t.said ?? t.cron})`;
  return "trigger";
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
      const isRoutine = s.record?.kind === "routine";
      rows.push({
        key: `schedule:${fragment}:${s.id}`,
        kind: isRoutine ? "routine" : "schedule",
        fragment,
        scheduleId: s.id,
        channel: s.channel,
        record: s.record,
        cron: s.cron ?? "",
        name: scheduleName(s),
        said: s.said ?? s.cron ?? "",
        nextAt: s.paused ? null : s.nextAt ?? null,
        lastAt: s.lastAt ?? null,
        paused: !!s.paused,
      });
    }
    const triggers = a.triggers ?? [];
    for (const t of triggers) {
      if (typeof t.cron !== "string") continue;
      const otherTriggers = triggers.filter((o) => o !== t && o.run === t.run).map(describeTrigger);
      rows.push({
        key: `cron:${fragment}:${t.run}:${t.cron}`,
        kind: "cron",
        fragment,
        op: t.run,
        cron: t.cron,
        name: t.run,
        said: t.said ?? t.cron,
        nextAt: t.paused ? null : t.nextAt ?? null,
        lastAt: null,
        paused: !!t.paused,
        otherTriggers,
      });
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

function readStore(key, fallback) {
  try {
    const v = globalThis.localStorage?.getItem(key);
    return v === null || v === undefined ? fallback : v;
  } catch {
    return fallback;
  }
}

function writeStore(key, value) {
  try {
    globalThis.localStorage?.setItem(key, value);
  } catch {}
}

function readStoredSet(key) {
  try {
    const raw = readStore(key, "[]");
    const parsed = JSON.parse(raw);
    return new Set(Array.isArray(parsed) ? parsed : []);
  } catch {
    return new Set();
  }
}

// Safe DOM attribute/class/style helpers so both real browsers and minimal
// Node unit-test stubs work cleanly without crashing.
function setAttr(node, name, value) {
  if (typeof node.setAttribute === "function") node.setAttribute(name, value);
  else node[name] = value;
}

function setStyle(node, prop, value) {
  if (!node.style) node.style = {};
  if (typeof node.style.setProperty === "function") node.style.setProperty(prop, value);
  else node.style[prop] = value;
}

function toggleClass(node, cls, on) {
  if (node.classList && typeof node.classList.toggle === "function") {
    node.classList.toggle(cls, on);
    return;
  }
  const set = new Set((node.className ?? "").split(/\s+/).filter(Boolean));
  if (on) set.add(cls);
  else set.delete(cls);
  node.className = [...set].join(" ");
}

function isSpendingLimitError(err) {
  if (!err) return false;
  if (err.status === 402 || err.code === "payment_required" || err.code === "overdraft") return true;
  const msg = String(err.message ?? "");
  return /402|spending limit|overdraft|credit|billing/i.test(msg);
}

export function createSchedulesPage(page, h) {
  const { el } = h;
  const nowFn = () => (typeof h.now === "function" ? h.now() : Date.now());
  const isNarrow = () => (typeof h.isNarrow === "function" ? h.isNarrow() : false);

  let shown = false;
  let visit = 0;
  let answers = new Map();
  let reading = 0;
  let parts = null;

  // History cache per visit:
  // appRuns: `${fragment}:${op}` -> { runs: RawRun[], held: RawRun[] }
  // chanRecords: `${fragment}:${channel}` -> { records: RawRecord[], horizonAt: number|null }
  // workRecords: `${chat}` -> RawRecord[] (routine turn.start/turn.end outcomes, S4)
  let appRunsCache = new Map();
  let chanRecordsCache = new Map();
  let workRecordsCache = new Map();
  let historyInflight = new Set();

  // Discovered Calendar Source v1 fragments (FIN-1100):
  // fragmentName -> { fragment, ops, calendars, capabilities, events, loadedRange, failed }
  let calendarSources = new Map();
  // fragmentName -> number of its latest events/discovery read: only that
  // read's answer (or failure) lands, so an older one can't undo a newer one.
  let sourceReqSeq = new Map();
  let sourceDiscSeq = new Map();
  let sourcesDiscovered = false;
  let sourcesDiscovering = false;
  let setupSheet = null;
  let createCalendarError = null;

  // View & filter state (Agents + Apps both ON by default; paused ghosts ON)
  let tab = readStore(TAB_KEY, "calendar") === "list" ? "list" : "calendar";
  let view = (() => {
    const kept = readStore(VIEW_KEY, "");
    if (kept === "day" || kept === "week" || kept === "month") return kept;
    return isNarrow() ? "day" : "week";
  })();
  let anchor = startOfDay(nowFn());
  let miniMonth = startOfMonth(anchor);
  let hiddenSources = readStoredSet(HIDDEN_KEY);
  let shownSources = readStoredSet(SHOWN_KEY);
  let showPaused = readStore(PAUSED_KEY, "1") !== "0";
  // the wide window's rail, kept; a phone's drawer is its own, this visit's
  let railOpen = readStore(RAIL_KEY, "1") !== "0";
  let drawerOpen = false;

  // Interactive popover, overflow list (S10), event detail/editor, & inline confirm state (S1)
  let openItemKey = null;
  let openEventKey = null;
  let openEditor = null;
  let openOverflow = null; // { at, items: Row[] }
  let confirmDeleteKey = null;
  let confirmDeleteEventKey = null;
  let deleteNotifyGuests = false;
  let confirmPauseKey = null;
  let busyKey = null;
  let actionError = null; // { key, message, billing }
  // Scroll of the hour grid: the person's own (savedScrollTop), or the page's
  // choice from what is shown. The page chooses again as runs and events land
  // until the person scrolls (scrollMine: where the page last put it).
  let freshScroll = true;
  let savedScrollTop = null;
  let scrollMine = null;
  let tickTimer = null;

  // Whether the Sources rail shows: on a phone it is a drawer that starts
  // closed each visit and opens only when asked, so the button's pressed
  // state and a tap agree, and the drawer never changes the wide window's rail.
  const railShown = () => (isNarrow() ? drawerOpen : railOpen);

  function setRail(open) {
    if (isNarrow()) drawerOpen = open;
    else {
      railOpen = open;
      writeStore(RAIL_KEY, open ? "1" : "0");
    }
    render();
  }

  const fragmentMeta = (name) => h.fragments().find((f) => f.name === name) ?? null;
  const isAgentFragment = (name) => fragmentMeta(name)?.kind === "agent";
  const labelOf = (name) => (typeof h.titleOf === "function" ? h.titleOf(name) : name);
  const colorFor = (name) => (typeof h.colorOf === "function" ? h.colorOf(name) : hashColor(name));

  function visibleRange() {
    if (view === "day") {
      const from = startOfDay(anchor);
      return { from, to: addDays(from, 1), days: [from] };
    }
    if (view === "week") {
      const from = startOfWeek(anchor);
      const days = Array.from({ length: 7 }, (_, i) => addDays(from, i));
      return { from, to: addDays(from, 7), days };
    }
    // Month: 6 full Monday-start weeks covering the month
    const mStart = startOfMonth(anchor);
    const gridStart = startOfWeek(mStart);
    const days = Array.from({ length: 42 }, (_, i) => addDays(gridStart, i));
    return { from: gridStart, to: addDays(gridStart, 42), days, monthStart: mStart };
  }

  function rangeHeading() {
    const d = new Date(anchor);
    if (view === "day") {
      return d.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric", year: "numeric" });
    }
    if (view === "month") {
      return d.toLocaleDateString([], { month: "long", year: "numeric" });
    }
    const start = new Date(startOfWeek(anchor));
    const end = new Date(addDays(start.getTime(), 6));
    // the locale's own range: "Dec 7 – 13, 2026", "Dec 28, 2026 – Jan 3, 2027"
    return new Intl.DateTimeFormat([], { month: "short", day: "numeric", year: "numeric" }).formatRange(start, end);
  }

  function stepRange(delta) {
    if (view === "day") anchor = addDays(anchor, delta);
    else if (view === "week") anchor = addDays(anchor, delta * 7);
    else {
      const d = new Date(startOfMonth(anchor));
      d.setMonth(d.getMonth() + delta);
      anchor = d.getTime();
    }
    miniMonth = startOfMonth(anchor);
    clearPopovers();
    render();
    if (tab === "calendar") {
      const { rows } = scheduleRows(answers);
      if (rows.length) loadHistoryBatch(rows, visit, false);
      refreshCalendarEvents(visit, false);
    }
  }

  function clearPopovers() {
    openItemKey = null;
    openEventKey = null;
    openEditor = null;
    openOverflow = null;
    confirmDeleteKey = null;
    confirmDeleteEventKey = null;
    confirmPauseKey = null;
  }

  // ---- Calendar Source v1 discovery, reading, and editing (FIN-1100) ----

  function isCalChecked(cal) {
    if (hiddenSources.has(cal.key)) return false;
    if (shownSources.has(cal.key)) return true;
    return cal.shown !== false;
  }

  function setCalChecked(cal, checked) {
    if (checked) {
      hiddenSources.delete(cal.key);
      if (cal.shown === false) shownSources.add(cal.key);
    } else {
      hiddenSources.add(cal.key);
      shownSources.delete(cal.key);
    }
    writeStore(HIDDEN_KEY, JSON.stringify([...hiddenSources]));
    writeStore(SHOWN_KEY, JSON.stringify([...shownSources]));
  }

  function allCalendars() {
    const out = [];
    for (const src of calendarSources.values()) {
      for (const c of src.calendars) out.push(c);
    }
    return out;
  }

  function creatableCalendars() {
    return allCalendars().filter((c) => c.canCreate);
  }

  function allEvents() {
    const out = [];
    for (const src of calendarSources.values()) {
      for (const ev of src.events) out.push(ev);
    }
    return out;
  }

  function visibleEvents(from, to) {
    const calMap = new Map(allCalendars().map((c) => [c.key, c]));
    const out = [];
    for (const ev of allEvents()) {
      if (ev.end <= from || ev.start >= to) continue;
      const cal = calMap.get(ev.calKey);
      if (cal && !isCalChecked(cal)) continue;
      if (!cal && hiddenSources.has(ev.calKey)) continue;
      out.push(ev);
    }
    out.sort((a, b) => a.start - b.start || b.end - a.end || (a.key < b.key ? -1 : 1));
    return out;
  }

  function selectedCalendarIds(calendars) {
    return (calendars || []).filter((c) => isCalChecked(c)).map((c) => c.id);
  }

  function srcSupportsNotify(source) {
    return calendarSources.get(source)?.capabilities?.notify === true;
  }

  function sameStringList(a, b) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) {
      if (a[i].toLowerCase() !== b[i].toLowerCase()) return false;
    }
    return true;
  }

  async function fetchSourceEvents(name, src, reqFrom, reqTo, targetIds) {
    const kind = src.kinds?.events ?? "query";
    if (src.acceptsCalendars === false) {
      const evRes = await invokeCalendarOp(h.api, h.seg, name, "events", { from: reqFrom, to: reqTo }, kind);
      const result = evRes?.result ?? evRes;
      return {
        events: normalizeEvents(name, evRes, src.calendars),
        truncated: Boolean(result?.truncated),
      };
    }
    // Batch selected calendar IDs within the manifest's declared `calendars.maxItems`
    // limit so accounts with >32 calendars never fail input validation (Council S8/A20/N10).
    const chunkSize = src.maxCalendars && src.maxCalendars > 0 ? src.maxCalendars : targetIds.length;
    const merged = [];
    const seen = new Set();
    let truncated = false;
    for (let i = 0; i < targetIds.length; i += chunkSize) {
      const chunk = targetIds.slice(i, i + chunkSize);
      const evRes = await invokeCalendarOp(h.api, h.seg, name, "events", { from: reqFrom, to: reqTo, calendars: chunk }, kind);
      const result = evRes?.result ?? evRes;
      if (result?.truncated) truncated = true;
      for (const ev of normalizeEvents(name, evRes, src.calendars)) {
        if (seen.has(ev.key)) continue;
        seen.add(ev.key);
        merged.push(ev);
      }
    }
    merged.sort((a, b) => a.start - b.start || b.end - a.end || (a.key < b.key ? -1 : 1));
    return { events: merged, truncated };
  }

  async function loadCalendarSource(name, parsed, mine) {
    const discSeq = (sourceDiscSeq.get(name) ?? 0) + 1;
    sourceDiscSeq.set(name, discSeq);
    const kinds = parsed.kinds ?? { calendars: "query", events: "query", add: "mutation", change: "mutation", remove: "mutation" };
    try {
      const calRes = await invokeCalendarOp(h.api, h.seg, name, "calendars", {}, kinds.calendars);
      if (mine !== visit || sourceDiscSeq.get(name) !== discSeq) return;
      const { calendars, capabilities } = normalizeCalendars(name, calRes, parsed.ops);
      const calResult = calRes?.result ?? calRes;
      const entry = {
        fragment: name,
        ops: parsed.ops,
        kinds,
        acceptsCalendars: parsed.acceptsCalendars !== false,
        maxCalendars: parsed.maxCalendars ?? null,
        calendars,
        calendarsTruncated: Boolean(calResult?.truncated),
        capabilities,
        events: calendarSources.get(name)?.events ?? [],
        loadedRange: null,
        loadedCalendars: new Set(),
        inFlightCalendars: null,
        truncated: Boolean(calResult?.truncated),
        failed: false,
        error: null,
        parsed,
      };
      calendarSources.set(name, entry);
      render();
    } catch (e) {
      if (mine !== visit || sourceDiscSeq.get(name) !== discSeq) return;
      const existing = calendarSources.get(name);
      if (existing) markSourceFailed(existing, e);
      else calendarSources.set(name, markSourceFailed({ fragment: name, ops: parsed.ops, kinds, acceptsCalendars: parsed.acceptsCalendars !== false, maxCalendars: parsed.maxCalendars ?? null, calendars: [], calendarsTruncated: false, capabilities: parsed.ops, events: [], loadedRange: null, loadedCalendars: new Set(), inFlightCalendars: null, truncated: false, parsed }, e));
      render();
      return;
    }
    // the range is read once the calendars are in, so dates the person moved
    // to meanwhile are the ones read
    await refreshOneSourceEvents(name, mine, true);
  }

  // A source that did not answer says why (its own words: reconnect, 403, …),
  // and shows none of an earlier range's events as if they were this one's.
  function markSourceFailed(src, e) {
    src.failed = true;
    src.retrying = false;
    const said = typeof e?.message === "string" ? e.message.trim() : "";
    const flat = said.replace(/\s+/g, " ");
    src.error = flat ? (flat.length > ERROR_MAX ? `${flat.slice(0, ERROR_MAX - 1).trimEnd()}…` : flat) : null;
    src.events = [];
    src.loadedRange = null;
    return src;
  }

  function retrySource(name) {
    const src = calendarSources.get(name);
    if (!src || src.retrying) return;
    src.retrying = true;
    render();
    if (src.calendars.length) refreshOneSourceEvents(name, visit, true);
    else loadCalendarSource(name, src.parsed ?? { version: 1, ops: src.ops }, visit);
  }

  async function refreshOneSourceEvents(name, mine, force = false) {
    const src = calendarSources.get(name);
    if (!src) return;
    // Its calendars never loaded: there is nothing to read events from, and
    // the failure stands (with its Retry) until discovery itself succeeds. A
    // forced refresh (the minute tick, Retry) asks for the calendars again.
    if (src.failed && !src.calendars.length) {
      if (force && src.parsed) await loadCalendarSource(name, src.parsed, mine);
      return;
    }
    const vis = visibleRange();
    const reqFrom = vis.from;
    const reqTo = vis.to;
    const targetIds = selectedCalendarIds(src.calendars);
    const hasAllSelected = targetIds.every((id) => src.loadedCalendars?.has(id));
    if (!force && !src.failed && !src.truncated && hasAllSelected && src.loadedRange && reqFrom >= src.loadedRange.from && reqTo <= src.loadedRange.to) return;
    const seq = (sourceReqSeq.get(name) ?? 0) + 1;
    sourceReqSeq.set(name, seq);
    const movedOn = () => {
      const nowVis = visibleRange();
      return nowVis.from !== reqFrom || nowVis.to !== reqTo;
    };
    if (!targetIds.length) {
      src.events = [];
      src.loadedRange = { from: reqFrom, to: reqTo };
      src.loadedCalendars = new Set();
      src.inFlightCalendars = null;
      src.truncated = Boolean(src.calendarsTruncated);
      src.failed = false;
      src.error = null;
      src.retrying = false;
      render();
      return;
    }
    src.inFlightCalendars = new Set(targetIds);
    try {
      const { events, truncated } = await fetchSourceEvents(name, src, reqFrom, reqTo, targetIds);
      if (mine !== visit || sourceReqSeq.get(name) !== seq) return;
      const cur = calendarSources.get(name);
      if (!cur) return;
      cur.inFlightCalendars = null;
      if (movedOn()) {
        refreshOneSourceEvents(name, mine, true);
        return;
      }
      cur.events = events;
      cur.loadedRange = { from: reqFrom, to: reqTo };
      cur.loadedCalendars = new Set(targetIds);
      cur.truncated = Boolean(truncated || cur.calendarsTruncated);
      cur.failed = false;
      cur.error = null;
      cur.retrying = false;
      render();
    } catch (e) {
      if (mine !== visit || sourceReqSeq.get(name) !== seq) return;
      const cur = calendarSources.get(name);
      if (!cur) return;
      cur.inFlightCalendars = null;
      if (movedOn()) {
        refreshOneSourceEvents(name, mine, true);
        return;
      }
      markSourceFailed(cur, e);
      render();
    }
  }

  async function refreshCalendarEvents(mine, force = false) {
    const names = [...calendarSources.keys()];
    if (!names.length) return;
    let idx = 0;
    const worker = async () => {
      while (idx < names.length && mine === visit && shown) {
        await refreshOneSourceEvents(names[idx++], mine, force);
      }
    };
    await Promise.all(Array.from({ length: Math.min(READS_AT_ONCE, names.length) }, worker));
  }

  async function discoverCalendarSources(mine) {
    if (sourcesDiscovered || sourcesDiscovering || mine !== visit) return;
    sourcesDiscovering = true;
    const candidates = h.fragments().filter((f) => asked(f) && f.kind !== "agent").map((f) => f.name);
    let idx = 0;
    const worker = async () => {
      while (idx < candidates.length && mine === visit && shown) {
        const name = candidates[idx++];
        const manifest = await h.api("GET", `/api/f/${h.seg(name)}/manifest`).catch(() => null);
        if (mine !== visit) return;
        const parsed = parseCalendarSource(manifest);
        if (parsed) await loadCalendarSource(name, parsed, mine);
      }
    };
    try {
      await Promise.all(Array.from({ length: Math.min(READS_AT_ONCE, candidates.length) }, worker));
      if (mine === visit) sourcesDiscovered = true;
    } finally {
      if (mine === visit) {
        sourcesDiscovering = false;
        render();
      }
    }
  }

  function addCalendar() {
    if (setupSheet?.open) return;
    const mine = visit;
    createCalendarError = null;
    setupSheet = calendarSetup({
      api: h.api, el, connect: h.connect,
      async onAdded(name) {
        await h.refreshFragments?.().catch?.(() => {});
        if (mine !== visit) return;
        if (isNarrow()) setRail(false);
        try {
          const parsed = parseCalendarSource(await h.api("GET", `/api/f/${h.seg(name)}/manifest`));
          if (mine !== visit) return;
          if (!parsed) throw new Error("Calendar added. Reopen Schedules to load it.");
          await loadCalendarSource(name, parsed, mine);
        } catch (e) {
          if (mine !== visit) return;
          createCalendarError = e.message;
          render();
        }
      },
    });
  }

  function openCreateEditor(dayMs = anchor, hour = null) {
    const cals = creatableCalendars();
    if (!cals.length) return;
    const chosen = cals.find((c) => isCalChecked(c)) ?? cals[0];
    let startMs;
    if (hour !== null) {
      const d = new Date(dayMs);
      d.setHours(Math.max(0, Math.min(23, hour)), 0, 0, 0);
      startMs = d.getTime();
    } else {
      const now = nowFn();
      const d = new Date(dayMs);
      const nd = new Date(now);
      const nextH = d.toDateString() === nd.toDateString() ? Math.min(23, nd.getHours() + 1) : 9;
      d.setHours(nextH, 0, 0, 0);
      startMs = d.getTime();
    }
    const endMs = startMs + HOUR_MS;
    clearPopovers();
    openEditor = {
      mode: "create",
      calKey: chosen.key,
      title: "",
      allDay: false,
      startDT: toLocalDateTimeInput(startMs),
      endDT: toLocalDateTimeInput(endMs),
      startDate: toLocalDateInput(startMs),
      endDate: toLocalDateInput(startMs),
      location: "",
      notes: "",
      attendees: "",
      notify: true,
      busy: false,
      error: null,
    };
    render();
  }

  function openEditEditor(ev) {
    if (!ev?.canUpdate) return;
    clearPopovers();
    const utcDay = isUtcDayAligned(ev);
    const startDT = toLocalDateTimeInput(ev.start);
    const endDT = toLocalDateTimeInput(ev.end);
    const startDate = toLocalDateInput(ev.start, utcDay);
    const endDate = toLocalDateInput(Math.max(ev.start, ev.end - 1), utcDay);
    const location = ev.location || "";
    const notes = ev.notes || "";
    const attendees = Array.isArray(ev.attendees) ? ev.attendees.join(", ") : "";
    openEditor = {
      mode: "edit",
      event: ev,
      calKey: ev.calKey,
      title: ev.title,
      allDay: !!ev.allDay,
      startDT,
      endDT,
      startDate,
      endDate,
      location,
      notes,
      attendees,
      origAllDay: !!ev.allDay,
      origStartDT: startDT,
      origEndDT: endDT,
      origStartDate: startDate,
      origEndDate: endDate,
      origLocation: location,
      origNotes: notes,
      origAttendees: attendees,
      notify: false,
      busy: false,
      error: null,
    };
    render();
  }

  async function submitEventEditor() {
    const ed = openEditor;
    if (!ed || ed.busy) return;
    const title = (ed.title ?? "").trim();
    if (!title) {
      ed.error = "Title is required.";
      render();
      return;
    }
    const allDayChanged = ed.mode === "create" || !!ed.allDay !== !!ed.origAllDay;
    const startChanged =
      ed.mode === "create"
      || allDayChanged
      || (ed.allDay ? ed.startDate !== ed.origStartDate : ed.startDT !== ed.origStartDT);
    const endChanged =
      ed.mode === "create"
      || allDayChanged
      || (ed.allDay ? ed.endDate !== ed.origEndDate : ed.endDT !== ed.origEndDT);
    const timeChanged = allDayChanged || startChanged || endChanged;
    let start;
    let end;
    if (timeChanged) {
      if (ed.allDay) {
        const r = parseAllDayRange(ed.startDate, ed.endDate);
        if (!r) {
          ed.error = ed.startDate && ed.endDate && ed.endDate < ed.startDate
            ? "End date must be on or after the start date."
            : "Choose valid start and end dates.";
          render();
          return;
        }
        start = startChanged ? r.start : ed.event.start;
        end = endChanged ? r.end : ed.event.end;
        if (end <= start) {
          ed.error = "Choose valid start and end dates.";
          render();
          return;
        }
      } else {
        start = startChanged ? parseLocalDateTimeInput(ed.startDT) : ed.event.start;
        end = endChanged ? parseLocalDateTimeInput(ed.endDT) : ed.event.end;
        if (start === null || end === null || end <= start) {
          ed.error = "End time must be after start time.";
          render();
          return;
        }
      }
    }
    const targetCal = allCalendars().find((c) => c.key === ed.calKey);
    const source = ed.mode === "edit" ? ed.event.source : targetCal?.source;
    const calendar = targetCal?.id ?? ed.event?.calendar;
    if (!source || !calendar) {
      ed.error = "Choose a writable calendar.";
      render();
      return;
    }

    const srcKinds = calendarSources.get(source)?.kinds;
    const canNotify = srcSupportsNotify(source);
    const attendees = parseAttendeesInput(ed.attendees ?? "");

    if (ed.mode === "edit") {
      // Send ONLY changed fields so untouched HTML bodies, attendee RSVP metadata,
      // sub-minute timestamps, long notes/locations, or iCalendar properties are
      // never overwritten (Council F2/O2/A7/S3).
      const input = { id: ed.event.id };
      if (calendar !== ed.event.calendar) input.calendar = calendar;
      if (title !== ed.event.title) input.title = title;
      if (allDayChanged) {
        input.start = start;
        input.end = end;
        input.allDay = !!ed.allDay;
      } else {
        if (startChanged) input.start = start;
        if (endChanged) input.end = end;
      }
      const nextLoc = (ed.location ?? "").trim();
      if (nextLoc !== (ed.origLocation ?? "").trim()) input.location = nextLoc;
      const nextNotes = (ed.notes ?? "").trim();
      if (nextNotes !== (ed.origNotes ?? "").trim()) input.notes = nextNotes;
      const origAtt = Array.isArray(ed.event.attendees) ? ed.event.attendees : [];
      // Compare against captured raw input before parsing/deduplicating (Council S3).
      const attendeesEdited = (ed.attendees ?? "").trim() !== (ed.origAttendees ?? "").trim();
      if (attendeesEdited && !sameStringList(attendees, origAtt)) input.attendees = attendees;
      if (Object.keys(input).length === 1) {
        openEditor = null;
        render();
        return;
      }
      if (canNotify && (origAtt.length > 0 || attendees.length > 0)) {
        input.notify = !!ed.notify;
      }
      ed.busy = true;
      ed.error = null;
      render();
      try {
        await invokeCalendarOp(h.api, h.seg, source, "change", input, srcKinds?.change ?? "mutation");
        openEditor = null;
        await refreshOneSourceEvents(source, visit, true);
        render();
      } catch (e) {
        if (openEditor === ed) {
          ed.busy = false;
          ed.error = e?.message ?? String(e);
          render();
        }
      }
      return;
    }

    ed.busy = true;
    ed.error = null;
    render();
    try {
      const input = { calendar, title, start, end, allDay: !!ed.allDay };
      if (ed.location.trim()) input.location = ed.location.trim();
      if (ed.notes.trim()) input.notes = ed.notes.trim();
      if (attendees.length) {
        input.attendees = attendees;
        if (canNotify) input.notify = !!ed.notify;
      }
      await invokeCalendarOp(h.api, h.seg, source, "add", input, srcKinds?.add ?? "mutation");
      if (openEditor === ed) openEditor = null;
      await refreshOneSourceEvents(source, visit, true);
      render();
    } catch (e) {
      if (openEditor === ed) {
        ed.busy = false;
        ed.error = e?.message ?? String(e);
        render();
      }
    }
  }

  async function deleteCalendarEvent(ev) {
    if (!ev?.canDelete || busyKey) return;
    busyKey = ev.key;
    actionError = null;
    render();
    const srcKinds = calendarSources.get(ev.source)?.kinds;
    const input = { id: ev.id };
    if (srcSupportsNotify(ev.source) && (ev.attendees?.length || 0) > 0) {
      input.notify = !!deleteNotifyGuests;
    }
    try {
      await invokeCalendarOp(h.api, h.seg, ev.source, "remove", input, srcKinds?.remove ?? "mutation");
      confirmDeleteEventKey = null;
      deleteNotifyGuests = false;
      if (openEventKey === ev.key) openEventKey = null;
      await refreshOneSourceEvents(ev.source, visit, true);
    } catch (e) {
      actionError = { key: ev.key, message: e?.message ?? String(e), billing: isSpendingLimitError(e) };
    } finally {
      busyKey = null;
      render();
    }
  }

  // Max safe integer cursor so `?before=` fetches the newest retained page (S3).
  const NEWEST_BEFORE = "9007199254740991";
  const CHANNEL_PAGES_MAX = 3;

  function historyFor(item) {
    if (item.kind === "cron") {
      const entry = appRunsCache.get(`${item.fragment}:${item.op}`);
      if (!entry) return { loaded: false, runs: [], horizonAt: null };
      // Merge recent page + held page (dedup by run id) so failures within
      // retention are never hidden behind high-frequency recent runs.
      const merged = new Map();
      for (const r of [...(entry.runs ?? []), ...(entry.held ?? [])]) {
        if (r?.id) merged.set(r.id, r);
      }
      const norm = normalizeAppRuns([...merged.values()], item.cron, HISTORY_LIMIT);
      const recentHorizon = entry.runs?.length >= HISTORY_LIMIT
        ? entry.runs.reduce((m, r) => (typeof r?.createdAt === "number" && (m === null || r.createdAt < m) ? r.createdAt : m), null)
        : null;
      return { loaded: true, runs: norm.runs, horizonAt: recentHorizon };
    }
    const entry = chanRecordsCache.get(`${item.fragment}:${item.channel}`);
    if (!entry) return { loaded: false, runs: [], horizonAt: null };
    const norm = normalizeRoutineFires(entry.records, { id: item.scheduleId, record: item.record }, labelOf(item.fragment));
    let runs = norm.runs;
    // Join turn outcomes from any already-loaded destination chat `work` channels (S4).
    const chats = new Set(runs.map((r) => r.chat).filter(Boolean));
    if (item.record?.chat) chats.add(item.record.chat);
    if (chats.size) {
      const combinedWork = [];
      for (const c of chats) {
        const w = workRecordsCache.get(c);
        if (w?.length) combinedWork.push(...w);
      }
      if (combinedWork.length) {
        runs = joinRoutineOutcomes(runs, combinedWork, item.fragment, item.channel);
      }
    }
    return { loaded: true, runs, horizonAt: entry.horizonAt };
  }

  async function readChannelBackwards(fragment, channel, minAt, mine) {
    const at = `/api/f/${h.seg(fragment)}`;
    const ch = encodeURIComponent(channel);
    const bySeq = new Map();
    let before = NEWEST_BEFORE;
    let horizonAt = null;
    for (let page = 0; page < CHANNEL_PAGES_MAX; page++) {
      const res = await h.api("GET", `${at}/channels/${ch}?before=${before}&limit=${HISTORY_LIMIT}`).catch(() => null);
      if (mine !== visit) return null;
      const recs = res?.records ?? [];
      for (const r of recs) if (typeof r?.seq === "number") bySeq.set(r.seq, r);
      if (recs.length < HISTORY_LIMIT) {
        horizonAt = null;
        break;
      }
      const oldest = recs[0];
      if (!oldest || typeof oldest.seq !== "number" || oldest.seq <= 1) break;
      horizonAt = typeof oldest.at === "number" ? oldest.at : horizonAt;
      if (typeof oldest.at === "number" && oldest.at <= minAt) break;
      before = String(oldest.seq);
    }
    const records = [...bySeq.values()].sort((a, b) => a.seq - b.seq);
    return { records, horizonAt };
  }

  async function ensureWorkHistory(chat, mine, force = false) {
    if (!chat || chat === "none") return;
    const k = `work:${chat}`;
    if ((!force && workRecordsCache.has(chat)) || historyInflight.has(k)) return;
    historyInflight.add(k);
    try {
      const res = await readChannelBackwards(chat, "work", visibleRange().from, mine);
      if (!res || mine !== visit) return;
      workRecordsCache.set(chat, res.records);
      render();
    } finally {
      historyInflight.delete(k);
    }
  }

  async function ensureHistory(item, mine = visit, force = false) {
    if (item.kind === "cron") {
      const k = `${item.fragment}:${item.op}`;
      if ((!force && appRunsCache.has(k)) || historyInflight.has(k)) return;
      historyInflight.add(k);
      const at = `/api/f/${h.seg(item.fragment)}`;
      const opQ = encodeURIComponent(item.op);
      try {
        const [recent, held] = await Promise.allSettled([
          h.api("GET", `${at}/runs?op=${opQ}&limit=${HISTORY_LIMIT}`),
          h.api("GET", `${at}/runs?op=${opQ}&status=held&limit=30`),
        ]);
        if (mine !== visit) return;
        appRunsCache.set(k, {
          runs: recent.status === "fulfilled" ? recent.value?.runs ?? [] : [],
          held: held.status === "fulfilled" ? held.value?.runs ?? [] : [],
        });
        render();
      } finally {
        historyInflight.delete(k);
      }
      return;
    }
    const k = `${item.fragment}:${item.channel}`;
    const existing = chanRecordsCache.get(k);
    const visFrom = visibleRange().from;
    const needsOlder = existing && existing.horizonAt !== null && existing.horizonAt > visFrom;
    if ((!force && existing && !needsOlder) || historyInflight.has(k)) {
      if (item.kind === "routine" && item.record?.chat) {
        await ensureWorkHistory(item.record.chat, mine, force);
      }
      return;
    }
    historyInflight.add(k);
    try {
      const res = await readChannelBackwards(item.fragment, item.channel, visFrom, mine);
      if (!res || mine !== visit) return;
      chanRecordsCache.set(k, res);
      render();
      // Join routine outcomes from destination chat `work` channels (S4).
      if (item.kind === "routine") {
        const chats = new Set();
        if (item.record?.chat) chats.add(item.record.chat);
        for (const r of res.records) {
          if (r.schedule === item.scheduleId && r.body?.chat) chats.add(r.body.chat);
        }
        for (const c of chats) await ensureWorkHistory(c, mine, force);
      }
    } finally {
      historyInflight.delete(k);
    }
  }

  // Lazy background history loader for loaded schedules (bounded concurrency).
  async function loadHistoryBatch(rows, mine, force = false) {
    const targets = [];
    const seen = new Set();
    for (const r of rows) {
      const k = r.kind === "cron" ? `cron:${r.fragment}:${r.op}` : `chan:${r.fragment}:${r.channel}:${r.record?.chat ?? ""}`;
      if (seen.has(k)) continue;
      seen.add(k);
      targets.push(r);
    }
    let idx = 0;
    const worker = async () => {
      while (idx < targets.length && mine === visit && shown) {
        await ensureHistory(targets[idx++], mine, force);
      }
    };
    await Promise.all(Array.from({ length: Math.min(READS_AT_ONCE, targets.length) }, worker));
  }

  // ---- Actions: Pause / Resume / Delete ----

  function requestTogglePause(item) {
    // S1: Pausing a code-declared app cron whose op also has other triggers
    // requires an explicit inline confirmation naming those triggers in both
    // List and Popover before sending `POST /pause`.
    if (item.kind === "cron" && !item.paused && item.otherTriggers?.length && confirmPauseKey !== item.key) {
      confirmPauseKey = item.key;
      confirmDeleteKey = null;
      render();
      return;
    }
    confirmPauseKey = null;
    togglePause(item);
  }

  async function togglePause(item) {
    if (busyKey) return;
    busyKey = item.key;
    confirmPauseKey = null;
    actionError = null;
    const nextPaused = !item.paused;
    render();
    const at = `/api/f/${h.seg(item.fragment)}`;
    try {
      if (item.kind === "cron") {
        await h.api("POST", `${at}/pause`, { op: item.op, paused: nextPaused });
      } else {
        await h.api("PUT", `${at}/schedules/${encodeURIComponent(String(item.scheduleId))}`, { paused: nextPaused });
      }
      await refreshFragment(item.fragment, visit);
      if (tab === "calendar") ensureHistory(item, visit, true);
    } catch (e) {
      actionError = { key: item.key, message: e?.message ?? String(e), billing: !nextPaused && isSpendingLimitError(e) };
    } finally {
      busyKey = null;
      render();
    }
  }

  async function deleteSchedule(item) {
    if (busyKey || item.kind === "cron") return;
    busyKey = item.key;
    actionError = null;
    render();
    const at = `/api/f/${h.seg(item.fragment)}`;
    try {
      await h.api("DELETE", `${at}/schedules/${encodeURIComponent(String(item.scheduleId))}`);
      confirmDeleteKey = null;
      if (openItemKey === item.key) openItemKey = null;
      await refreshFragment(item.fragment, visit);
    } catch (e) {
      actionError = { key: item.key, message: e?.message ?? String(e), billing: false };
    } finally {
      busyKey = null;
      render();
    }
  }

  async function refreshFragment(name, mine) {
    const at = `/api/f/${h.seg(name)}`;
    const [s, t] = await Promise.allSettled([h.api("GET", `${at}/schedules`), h.api("GET", `${at}/triggers`)]);
    if (mine !== visit) return;
    if (s.status === "fulfilled" && t.status === "fulfilled") {
      answers.set(name, { schedules: s.value.schedules, triggers: t.value.triggers });
    }
  }

  function prefillAsk(text) {
    if (parts?.askInput) {
      parts.askInput.value = text;
      parts.askInput.focus?.();
    }
    if (typeof h.askAgent === "function") {
      h.askAgent(text.slice(0, ASK_MAX_CHARS));
    }
  }

  // ---- DOM Construction ----

  function showTab(t) {
    tab = t;
    writeStore(TAB_KEY, t);
    clearPopovers();
    render();
    // S2: Switching from List -> Calendar triggers history load and Calendar Source discovery.
    if (tab === "calendar") {
      const { rows } = scheduleRows(answers);
      if (rows.length) loadHistoryBatch(rows, visit, false);
      discoverCalendarSources(visit);
      refreshCalendarEvents(visit, false);
    }
  }

  function build() {
    const wrap = el("div", "schedules-layout");
    const head = el("header", "schedules-intro");
    const headLeft = el("div", "schedules-head-left");
    headLeft.append(el("h1", null, "Schedules"));

    const tabs = el("div", "apps-tabs schedules-tabs");
    setAttr(tabs, "role", "tablist");
    const tabButtons = ["calendar", "list"].map((t) => {
      const b = el("button", "apps-tab", t === "calendar" ? "Calendar" : "List");
      b.type = "button";
      setAttr(b, "role", "tab");
      b.dataset.tab = t;
      b.onclick = () => showTab(t);
      return b;
    });
    tabs.append(...tabButtons);
    headLeft.append(tabs);

    // Calendar toolbar (Today, arrows, date range + TZ pill, Day/Week/Month, Sources)
    const controls = el("div", "schedules-cal-controls");
    const todayBtn = el("button", "schedules-today", "Today");
    todayBtn.type = "button";
    todayBtn.onclick = () => {
      anchor = startOfDay(nowFn());
      miniMonth = startOfMonth(anchor);
      clearPopovers();
      render();
      refreshCalendarEvents(visit, false);
    };
    const prevBtn = el("button", "schedules-icon-btn", "‹");
    prevBtn.type = "button";
    setAttr(prevBtn, "aria-label", "Previous");
    prevBtn.onclick = () => stepRange(-1);
    const nextBtn = el("button", "schedules-icon-btn", "›");
    nextBtn.type = "button";
    setAttr(nextBtn, "aria-label", "Next");
    nextBtn.onclick = () => stepRange(1);

    const rangeEl = el("span", "schedules-range");
    const tzEl = el("span", "schedules-tz");
    const spacer = el("span", "schedules-spacer");

    const views = el("div", "schedules-views");
    const viewButtons = ["day", "week", "month"].map((v) => {
      const b = el("button", "schedules-view-btn", v.charAt(0).toUpperCase() + v.slice(1));
      b.type = "button";
      b.dataset.view = v;
      b.onclick = () => {
        view = v;
        writeStore(VIEW_KEY, v);
        clearPopovers();
        freshScroll = true;
        render();
        refreshCalendarEvents(visit, false);
      };
      return b;
    });
    views.append(...viewButtons);

    const newEventBtn = el("button", "schedules-new-ev-btn", "+ Event");
    newEventBtn.type = "button";
    newEventBtn.hidden = true;
    newEventBtn.onclick = () => openCreateEditor(anchor);

    const railBtn = el("button", "schedules-rail-btn", "Sources");
    railBtn.type = "button";
    railBtn.onclick = () => setRail(!railShown());

    // the calendar's own controls, set aside in List, which says what it holds
    const calNav = el("span", "schedules-cal-only");
    calNav.append(todayBtn, prevBtn, nextBtn, rangeEl, tzEl);
    const calViews = el("span", "schedules-cal-only");
    calViews.append(newEventBtn, views);
    const listSum = el("span", "schedules-list-sum");
    controls.append(calNav, listSum, spacer, calViews, railBtn);
    head.append(headLeft, controls);

    // Calendar pane
    const calPane = el("div", "schedules-cal-pane");
    const calBody = el("div", "schedules-cal-body");
    const calMain = el("div", "schedules-cal-main");
    const rail = el("aside", "schedules-rail");
    const popover = el("div", "schedules-popover");
    popover.hidden = true;
    const railBackdrop = el("div", "schedules-rail-backdrop");
    railBackdrop.hidden = true;
    railBackdrop.onclick = () => setRail(false);
    // List, in the same frame: the same header, Sources and composer (FIN-1124)
    const listPane = el("div", "schedules-list-pane");
    const listHead = el("div", "schedules-list-head");
    const headCols = el("span", "schedules-list-cols");
    for (const t of ["Schedule", "Repeats", "Next run", "Belongs to"]) headCols.append(el("span", null, t));
    listHead.append(headCols);
    const list = el("div", "schedules-list");
    const failed = el("div", "schedules-failed");
    listPane.append(listHead, list, failed);
    calBody.append(calMain, listPane, railBackdrop, rail, popover);

    // Bottom "Ask about your week" composer (reuses shell's composeApp, never auto-sends)
    const askForm = el("form", "schedules-ask");
    const askInput = el("input", "schedules-ask-input");
    askInput.type = "text";
    askInput.placeholder = "Ask about your week or make a change…";
    setAttr(askInput, "aria-label", "Ask your agent about your schedules");
    const askSend = el("button", "schedules-ask-send", "Ask in chat");
    askSend.type = "submit";
    askForm.append(askInput, askSend);
    askForm.onsubmit = async (ev) => {
      ev?.preventDefault?.();
      const raw = (askInput.value ?? "").trim();
      if (!raw) return;
      const tz = localTimeZoneId() || localTimeZoneLabel(nowFn());
      const msg = `About my schedules (${rangeHeading()}, ${tz}):\n${raw}`;
      if (typeof h.askAgent === "function") {
        // S8: Preserve both drafts and clear Schedules input only after handoff succeeds.
        try {
          const ok = await h.askAgent(msg.slice(0, ASK_MAX_CHARS), { preserve: true });
          if (ok !== false) askInput.value = "";
        } catch {}
      }
    };
    calPane.append(calBody, askForm);

    wrap.append(head, calPane);
    page.replaceChildren(wrap);
    parts = {
      wrap,
      tabButtons,
      controls,
      rangeEl,
      tzEl,
      viewButtons,
      newEventBtn,
      railBtn,
      calPane,
      calBody,
      calMain,
      rail,
      railBackdrop,
      popover,
      askInput,
      listSum,
      listPane,
      listHead,
      list,
      failed,
    };
  }

  // ---- List View Rendering ----

  function listRow(r) {
    const wrap = el("div", "schedules-row-wrap");
    toggleClass(wrap, "is-paused", r.paused);
    setStyle(wrap, "--c", colorFor(r.fragment));
    const open = el("button", "schedules-row");
    open.type = "button";
    open.dataset.key = r.key;
    const line = el("span", "schedules-line");
    line.append(el("span", "schedules-dot"), el("span", "label", r.name));
    if (r.paused) line.append(el("span", "schedules-chip", "Paused"));
    let next;
    if (r.nextAt) {
      next = el("time", "schedules-next", nextSaid(r.nextAt, nowFn()));
      next.dateTime = new Date(r.nextAt).toISOString();
      next.title = new Date(r.nextAt).toLocaleString();
    } else {
      next = el("span", "schedules-next", "—");
    }
    // the calendar's words for it, in the person's own time
    const said = el("span", "schedules-said", localCadence(r.cron, r.said, nowFn()));
    said.title = said.textContent;
    open.append(line, said, next, h.named(el("span", "schedules-fragment"), r.fragment));
    open.onclick = () => {
      h.openApp(r.fragment);
      h.leaveSidebar();
    };

    const actions = el("div", "schedules-row-actions");
    const isConfirmingDel = confirmDeleteKey === r.key;
    const isConfirmingPause = confirmPauseKey === r.key;
    if (isConfirmingDel) {
      const cancelBtn = el("button", "schedules-act", "Cancel");
      cancelBtn.type = "button";
      cancelBtn.onclick = () => { confirmDeleteKey = null; render(); };
      const delBtn = el("button", "schedules-act danger", "Confirm delete");
      delBtn.type = "button";
      delBtn.disabled = busyKey === r.key;
      delBtn.onclick = () => deleteSchedule(r);
      actions.append(cancelBtn, delBtn);
    } else if (isConfirmingPause) {
      const cancelBtn = el("button", "schedules-act", "Cancel");
      cancelBtn.type = "button";
      cancelBtn.onclick = () => { confirmPauseKey = null; render(); };
      const okBtn = el("button", "schedules-act", `Pause all (${r.otherTriggers.length + 1})`);
      okBtn.type = "button";
      okBtn.disabled = busyKey === r.key;
      okBtn.onclick = () => togglePause(r);
      actions.append(cancelBtn, okBtn);
    } else {
      const pauseBtn = el("button", "schedules-act", r.paused ? "Resume" : "Pause");
      pauseBtn.type = "button";
      pauseBtn.disabled = busyKey === r.key;
      pauseBtn.onclick = () => requestTogglePause(r);
      actions.append(pauseBtn);
      if (r.kind !== "cron") {
        const delBtn = el("button", "schedules-act danger", "Delete");
        delBtn.type = "button";
        delBtn.disabled = busyKey === r.key;
        delBtn.onclick = () => { confirmDeleteKey = r.key; confirmPauseKey = null; render(); };
        actions.append(delBtn);
      }
    }
    wrap.append(open, actions);
    if (isConfirmingPause && r.otherTriggers?.length) {
      wrap.append(el("div", "schedules-pop-warn schedules-row-warn", `Pausing "${r.op}" also pauses: ${r.otherTriggers.join(", ")}.`));
    }
    if (actionError && actionError.key === r.key) {
      const errLine = el("div", "schedules-inline-error", actionError.message);
      if (actionError.billing && typeof h.openBilling === "function") {
        const bill = el("button", "schedules-link-btn", "Open billing");
        bill.type = "button";
        bill.onclick = () => h.openBilling();
        errLine.append(bill);
      }
      wrap.append(errLine);
    }
    return wrap;
  }

  // ---- Calendar View Rendering ----

  function buildSources(rows) {
    const agents = new Map();
    const apps = new Map();
    for (const r of rows) {
      const bucket = isAgentFragment(r.fragment) || r.kind === "routine" ? agents : apps;
      bucket.set(r.fragment, (bucket.get(r.fragment) ?? 0) + 1);
    }
    return { agents, apps };
  }

  function renderMiniMonth() {
    const box = el("div", "schedules-mini");
    const top = el("div", "schedules-mini-top");
    const title = el("b", null, new Date(miniMonth).toLocaleDateString([], { month: "long", year: "numeric" }));
    const prev = el("button", "schedules-icon-btn", "‹");
    prev.type = "button";
    prev.onclick = () => {
      const d = new Date(miniMonth);
      d.setMonth(d.getMonth() - 1);
      miniMonth = d.getTime();
      render();
    };
    const next = el("button", "schedules-icon-btn", "›");
    next.type = "button";
    next.onclick = () => {
      const d = new Date(miniMonth);
      d.setMonth(d.getMonth() + 1);
      miniMonth = d.getTime();
      render();
    };
    top.append(title, prev, next);

    const grid = el("div", "schedules-mini-grid");
    for (const w of ["M", "T", "W", "T", "F", "S", "S"]) grid.append(el("span", "schedules-mini-dow", w));
    const start = startOfWeek(miniMonth);
    const curMonth = new Date(miniMonth).getMonth();
    const todayKey = localDayKey(nowFn());
    const vis = visibleRange();
    const visKeys = new Set(vis.days.map(localDayKey));
    for (let i = 0; i < 42; i++) {
      const dayMs = addDays(start, i);
      const d = new Date(dayMs);
      const k = localDayKey(dayMs);
      const btn = el("button", "schedules-mini-day");
      btn.type = "button";
      if (d.getMonth() !== curMonth) toggleClass(btn, "out", true);
      if (visKeys.has(k)) toggleClass(btn, "in", true);
      if (k === todayKey) toggleClass(btn, "today", true);
      btn.append(el("span", "n", String(d.getDate())));
      btn.onclick = () => {
        anchor = startOfDay(dayMs);
        miniMonth = startOfMonth(anchor);
        clearPopovers();
        if (tab === "calendar") {
          render();
          refreshCalendarEvents(visit, false);
        } else {
          showTab("calendar");
        }
      };
      grid.append(btn);
    }
    box.append(top, grid);
    return box;
  }

  function renderRail(rows) {
    // On narrow phone viewports, keep the Sources drawer collapsed unless the
    // user explicitly toggled it open in this session.
    const showRail = railShown();
    parts.rail.hidden = !showRail;
    // On a phone the rail is a drawer over the grid: a press outside it, its
    // ×, or Escape closes it.
    parts.railBackdrop.hidden = !(showRail && isNarrow());
    if (!showRail) return;
    const nodes = [];
    if (isNarrow()) {
      const railHead = el("div", "schedules-rail-head");
      const closeRail = el("button", "schedules-icon-btn schedules-rail-close", "×");
      closeRail.type = "button";
      setAttr(closeRail, "aria-label", "Close sources");
      closeRail.onclick = () => setRail(false);
      railHead.append(el("b", null, "Sources"), closeRail);
      nodes.push(railHead);
    }
    nodes.push(renderMiniMonth());
    const { agents, apps } = buildSources(rows);

    const makeGroup = (heading, map) => {
      if (!map.size) return;
      const g = el("div", "schedules-rail-group");
      g.append(el("h2", null, heading));
      for (const [frag, count] of map) {
        const lbl = el("label", "schedules-rail-check");
        setStyle(lbl, "--c", colorFor(frag));
        const cb = el("input");
        cb.type = "checkbox";
        cb.checked = !hiddenSources.has(frag);
        cb.onchange = () => {
          if (cb.checked) hiddenSources.delete(frag);
          else hiddenSources.add(frag);
          writeStore(HIDDEN_KEY, JSON.stringify([...hiddenSources]));
          render();
        };
        const name = h.named(el("span", "schedules-rail-name"), frag);
        const cnt = el("span", "schedules-rail-count", String(count));
        lbl.append(cb, name, cnt);
        g.append(lbl);
      }
      nodes.push(g);
    };

    makeGroup("Agents", agents);
    makeGroup("Apps", apps);

    // Calendar Sources (FIN-1100): every owned fragment implementing Calendar Source v1
    // (plus any static h.calendarSources() passed by tests/embedders).
    const discoveredSources = [...calendarSources.values()];
    const extSources = typeof h.calendarSources === "function" ? h.calendarSources() : [];
    const calGroup = el("div", "schedules-rail-group");
    calGroup.append(el("h2", null, "Calendars"));
    const showSourceTag = discoveredSources.length > 1;
    for (const src of discoveredSources) {
      if (src.failed && !src.calendars.length) {
        calGroup.append(h.named(el("p", "muted schedules-rail-note"), src.fragment, (t) => `${t} did not load`));
        continue;
      }
      for (const cal of src.calendars) {
        const lbl = el("label", "schedules-rail-check");
        lbl.dataset.calKey = cal.key;
        setStyle(lbl, "--c", cal.color);
        const cb = el("input");
        cb.type = "checkbox";
        cb.checked = isCalChecked(cal);
        cb.onchange = () => {
          setCalChecked(cal, cb.checked);
          render();
          // Check active in-flight calendar set as well as completed response so
          // re-checking a calendar during an excluding fetch still loads it (Council S6).
          const covered = src.inFlightCalendars
            ? src.inFlightCalendars.has(cal.id)
            : src.loadedCalendars?.has(cal.id) && !src.truncated;
          if (cb.checked && !covered) {
            refreshOneSourceEvents(src.fragment, visit, true);
          }
        };
        const nameWrap = el("span", "schedules-rail-name");
        const titleText = showSourceTag && labelOf(src.fragment) !== cal.name
          ? `${cal.name} · ${labelOf(src.fragment)}`
          : cal.name;
        nameWrap.textContent = titleText;
        lbl.append(cb, nameWrap);
        if (!cal.writable) {
          lbl.append(el("span", "schedules-rail-ro", "Read-only"));
        }
        calGroup.append(lbl);
      }
      if (src.truncated) {
        calGroup.append(h.named(el("p", "muted schedules-rail-note"), src.fragment, (t) => `${t}: showing partial events (range limit reached)`));
      }
      if (src.failed) {
        calGroup.append(h.named(el("p", "muted schedules-rail-note"), src.fragment, (t) => `${t} did not load`));
      }
    }
    for (const src of extSources) {
      const lbl = el("label", "schedules-rail-check");
      setStyle(lbl, "--c", src.color ?? hashColor(src.id));
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = !hiddenSources.has(src.id);
      cb.onchange = () => {
        if (cb.checked) hiddenSources.delete(src.id);
        else hiddenSources.add(src.id);
        writeStore(HIDDEN_KEY, JSON.stringify([...hiddenSources]));
        render();
      };
      lbl.append(cb, el("span", "schedules-rail-name", src.name));
      calGroup.append(lbl);
    }
    if (sourcesDiscovered) {
      const addCalBtn = el("button", "schedules-rail-add", "+ Add calendar");
      addCalBtn.type = "button";
      addCalBtn.onclick = addCalendar;
      calGroup.append(addCalBtn);
      if (createCalendarError) {
        calGroup.append(el("div", "schedules-inline-error", createCalendarError));
      }
    }
    nodes.push(calGroup);

    const pausedCount = rows.filter((r) => r.paused).length;
    if (pausedCount > 0) {
      const divider = el("div", "schedules-rail-group schedules-rail-paused");
      const lbl = el("label", "schedules-rail-check");
      setStyle(lbl, "--c", "var(--text-tertiary)");
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = showPaused;
      cb.onchange = () => {
        showPaused = cb.checked;
        writeStore(PAUSED_KEY, showPaused ? "1" : "0");
        render();
      };
      lbl.append(cb, el("span", "schedules-rail-name", "Show paused"), el("span", "schedules-rail-count", String(pausedCount)));
      divider.append(lbl);
      nodes.push(divider);
    }

    parts.rail.replaceChildren(...nodes);
  }

  function openPopoverFor(item) {
    clearPopovers();
    openItemKey = item.key;
    actionError = null;
    ensureHistory(item, visit);
    render();
  }

  function openEventPopover(ev) {
    clearPopovers();
    openEventKey = ev.key;
    actionError = null;
    render();
  }

  function openOverflowFor(at, list) {
    clearPopovers();
    openOverflow = { at, items: list };
    render();
  }

  function renderEventEditorPopover(ed) {
    const cals = ed.mode === "edit"
      ? (calendarSources.get(ed.event.source)?.calendars.filter((c) => c.canUpdate) ?? [])
      : creatableCalendars();
    const chosenCal = cals.find((c) => c.key === ed.calKey) ?? cals[0];
    // The minute tick and every source that answers render the page again:
    // an editor already drawn for the same state keeps its fields, focus and
    // caret (every field writes through to `ed` as it is typed).
    const shape = editorShape(ed, cals);
    if (parts.popover._editor === ed && parts.popover._shape === shape && !parts.popover.hidden) return;
    parts.popover._editor = ed;
    parts.popover._shape = shape;
    parts.popover.hidden = false;
    setStyle(parts.popover, "--c", chosenCal?.color ?? "#80afe9");

    const head = el("div", "schedules-pop-head");
    const swatch = el("span", "schedules-pop-swatch");
    const titles = el("div", "schedules-pop-titles");
    titles.append(el("h3", null, ed.mode === "edit" ? "Edit event" : "New event"));
    const closeBtn = el("button", "schedules-icon-btn schedules-pop-close", "×");
    closeBtn.type = "button";
    setAttr(closeBtn, "aria-label", "Close");
    closeBtn.onclick = () => { openEditor = null; render(); };
    head.append(swatch, titles, closeBtn);

    const form = el("form", "schedules-ev-form");
    form.onsubmit = (e) => {
      e?.preventDefault?.();
      submitEventEditor();
    };

    const titleIn = el("input", "schedules-ev-input");
    titleIn.type = "text";
    titleIn.placeholder = "Event title";
    titleIn.maxLength = 200;
    titleIn.value = ed.title;
    setAttr(titleIn, "aria-label", "Event title");
    titleIn.oninput = () => { ed.title = titleIn.value; };
    form.append(titleIn);

    if (cals.length) {
      const calSel = el("select", "schedules-ev-select");
      setAttr(calSel, "aria-label", "Calendar");
      for (const c of cals) {
        const opt = el("option", null, `${c.name} (${labelOf(c.source)})`);
        opt.value = c.key;
        calSel.append(opt);
      }
      calSel.value = chosenCal ? chosenCal.key : "";
      calSel.onchange = () => { ed.calKey = calSel.value; render(); };
      form.append(calSel);
    }

    const allDayLbl = el("label", "schedules-ev-check");
    const allDayCb = el("input");
    allDayCb.type = "checkbox";
    allDayCb.checked = !!ed.allDay;
    allDayCb.onchange = () => {
      ed.allDay = allDayCb.checked;
      render();
    };
    allDayLbl.append(allDayCb, el("span", null, "All day"));
    form.append(allDayLbl);

    const timeRow = el("div", "schedules-ev-row");
    const startIn = el("input", "schedules-ev-input");
    const endIn = el("input", "schedules-ev-input");
    if (ed.allDay) {
      startIn.type = "date";
      endIn.type = "date";
      startIn.value = ed.startDate;
      endIn.value = ed.endDate;
      setAttr(startIn, "aria-label", "Start date");
      setAttr(endIn, "aria-label", "End date");
      startIn.oninput = () => { ed.startDate = startIn.value; };
      endIn.oninput = () => { ed.endDate = endIn.value; };
    } else {
      startIn.type = "datetime-local";
      endIn.type = "datetime-local";
      startIn.value = ed.startDT;
      endIn.value = ed.endDT;
      setAttr(startIn, "aria-label", "Start time");
      setAttr(endIn, "aria-label", "End time");
      startIn.oninput = () => { ed.startDT = startIn.value; };
      endIn.oninput = () => { ed.endDT = endIn.value; };
    }
    const field = (text, input) => {
      const lbl = el("label", "schedules-ev-field");
      lbl.append(el("span", null, text), input);
      return lbl;
    };
    timeRow.append(field("Start", startIn), field("End", endIn));
    form.append(timeRow);

    const locIn = el("input", "schedules-ev-input");
    locIn.type = "text";
    locIn.placeholder = "Location (optional)";
    locIn.maxLength = 200;
    locIn.value = ed.location;
    setAttr(locIn, "aria-label", "Location");
    locIn.oninput = () => { ed.location = locIn.value; };
    form.append(locIn);

    const attIn = el("input", "schedules-ev-input");
    attIn.type = "text";
    attIn.placeholder = "Invite attendees (comma-separated emails, optional)";
    attIn.maxLength = 1000;
    attIn.value = ed.attendees ?? "";
    setAttr(attIn, "aria-label", "Attendees");
    const chosenSource = ed.mode === "edit" ? ed.event.source : chosenCal?.source;
    const canNotify = chosenSource ? srcSupportsNotify(chosenSource) : false;
    const hasGuestsNow = () =>
      parseAttendeesInput(ed.attendees ?? "").length > 0
      || (ed.mode === "edit" && (ed.event.attendees?.length || 0) > 0);
    let notifyLbl = null;
    if (canNotify) {
      notifyLbl = el("label", "schedules-ev-check");
      const notifyCb = el("input");
      notifyCb.type = "checkbox";
      notifyCb.checked = !!ed.notify;
      notifyCb.onchange = () => { ed.notify = notifyCb.checked; };
      setAttr(notifyCb, "aria-label", ed.mode === "edit" ? "Notify guests of changes" : "Email invitations to guests");
      notifyLbl.append(notifyCb, el("span", null, ed.mode === "edit" ? "Notify guests of changes" : "Email invitations to guests"));
      notifyLbl.hidden = !hasGuestsNow();
    }
    attIn.oninput = () => {
      ed.attendees = attIn.value;
      if (notifyLbl) notifyLbl.hidden = !hasGuestsNow();
    };
    form.append(attIn);
    if (notifyLbl) form.append(notifyLbl);

    const notesIn = el("textarea", "schedules-ev-textarea");
    notesIn.placeholder = "Notes (optional)";
    notesIn.rows = 2;
    notesIn.maxLength = 4000;
    notesIn.value = ed.notes;
    setAttr(notesIn, "aria-label", "Notes");
    notesIn.oninput = () => { ed.notes = notesIn.value; };
    form.append(notesIn);

    if (ed.error) form.append(el("div", "schedules-inline-error", ed.error));

    const acts = el("div", "schedules-pop-acts");
    const cancelBtn = el("button", "schedules-act", "Cancel");
    cancelBtn.type = "button";
    cancelBtn.onclick = () => { openEditor = null; render(); };
    const saveBtn = el("button", "schedules-act primary", ed.busy ? "Saving…" : ed.mode === "edit" ? "Save changes" : "Create event");
    saveBtn.type = "submit";
    saveBtn.disabled = !!ed.busy;
    acts.append(cancelBtn, saveBtn);
    form.append(acts);

    parts.popover.replaceChildren(head, form);
  }

  function renderEventDetailPopover(ev) {
    parts.popover.hidden = false;
    setStyle(parts.popover, "--c", ev.color);

    const head = el("div", "schedules-pop-head");
    const swatch = el("span", "schedules-pop-swatch");
    const titles = el("div", "schedules-pop-titles");
    const sub = el("div", "schedules-pop-sub", `${ev.calendarName || "Calendar"} · `);
    sub.append(h.named(el("span"), ev.source));
    if (!ev.canUpdate && !ev.canDelete) sub.append(el("span", "schedules-chip", "Read-only"));
    titles.append(el("h3", null, ev.title), sub);
    const closeBtn = el("button", "schedules-icon-btn schedules-pop-close", "×");
    closeBtn.type = "button";
    setAttr(closeBtn, "aria-label", "Close");
    closeBtn.onclick = () => { openEventKey = null; confirmDeleteEventKey = null; render(); };
    head.append(swatch, titles, closeBtn);

    const meta = el("div", "schedules-pop-meta");
    meta.append(el("div", "schedules-pop-cadence", formatEventTimeRange(ev)));
    if (ev.location) meta.append(el("div", "schedules-pop-next", `Location: ${ev.location}`));
    if (ev.attendees?.length) meta.append(el("div", "schedules-pop-next", `Attendees: ${ev.attendees.join(", ")}`));
    if (ev.notes) meta.append(el("div", "schedules-pop-prompt", ev.notes));

    const nodes = [head, meta];
    if (actionError && actionError.key === ev.key) {
      const errLine = el("div", "schedules-inline-error", actionError.message);
      if (actionError.billing && typeof h.openBilling === "function") {
        const bill = el("button", "schedules-link-btn", "Open billing");
        bill.type = "button";
        bill.onclick = () => h.openBilling();
        errLine.append(bill);
      }
      nodes.push(errLine);
    }

    const acts = el("div", "schedules-pop-acts");
    if (confirmDeleteEventKey === ev.key && ev.canDelete) {
      acts.append(el("span", "schedules-pop-confirm-text", "Delete this event?"));
      if (srcSupportsNotify(ev.source) && (ev.attendees?.length || 0) > 0) {
        const notifyLbl = el("label", "schedules-ev-check");
        const notifyCb = el("input");
        notifyCb.type = "checkbox";
        notifyCb.checked = !!deleteNotifyGuests;
        notifyCb.onchange = () => { deleteNotifyGuests = notifyCb.checked; };
        setAttr(notifyCb, "aria-label", "Notify guests of cancellation");
        notifyLbl.append(notifyCb, el("span", null, "Notify guests of cancellation"));
        nodes.push(notifyLbl);
      }
      const cancel = el("button", "schedules-act", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => { confirmDeleteEventKey = null; deleteNotifyGuests = false; render(); };
      const confirm = el("button", "schedules-act danger", "Delete");
      confirm.type = "button";
      confirm.disabled = busyKey === ev.key;
      confirm.onclick = () => deleteCalendarEvent(ev);
      acts.append(cancel, confirm);
    } else {
      if (ev.canUpdate) {
        const editBtn = el("button", "schedules-act", "Edit");
        editBtn.type = "button";
        editBtn.onclick = () => openEditEditor(ev);
        acts.append(editBtn);
      }
      const openFragBtn = el("button", "schedules-link-btn", "Open calendar →");
      openFragBtn.type = "button";
      openFragBtn.onclick = () => {
        openEventKey = null;
        h.openApp(ev.source);
        h.leaveSidebar();
      };
      acts.append(openFragBtn);
      if (ev.canDelete) {
        const delBtn = el("button", "schedules-act danger", "Delete");
        delBtn.type = "button";
        delBtn.disabled = busyKey === ev.key;
        delBtn.onclick = () => { confirmDeleteEventKey = ev.key; deleteNotifyGuests = false; render(); };
        acts.append(delBtn);
      }
    }
    nodes.push(acts);
    parts.popover.replaceChildren(...nodes);
  }

  // What an editor's fields are drawn from; a change redraws it.
  function editorShape(ed, cals) {
    return JSON.stringify([ed.mode, ed.calKey, !!ed.allDay, !!ed.busy, ed.error ?? "", cals.map((c) => [c.key, c.name, c.color, c.source])]);
  }

  function renderPopover(rows) {
    if (openEditor) {
      renderEventEditorPopover(openEditor);
      return;
    }
    parts.popover._editor = null;

    if (openEventKey) {
      const ev = allEvents().find((e) => e.key === openEventKey);
      if (ev) {
        renderEventDetailPopover(ev);
        return;
      }
      openEventKey = null;
    }

    // S10: Overflow popover listing every stacked job in a crowded slot.
    if (openOverflow && !openItemKey) {
      parts.popover.hidden = false;
      const head = el("div", "schedules-pop-head");
      const titles = el("div", "schedules-pop-titles");
      titles.append(el("h3", null, `${openOverflow.items.length} scheduled at ${formatTimeShort(openOverflow.at)}`));
      const closeBtn = el("button", "schedules-icon-btn schedules-pop-close", "×");
      closeBtn.type = "button";
      setAttr(closeBtn, "aria-label", "Close");
      closeBtn.onclick = () => { openOverflow = null; render(); };
      head.append(titles, closeBtn);
      const list = el("div", "schedules-pop-runs");
      for (const entry of openOverflow.items) {
        const b = el("button", "schedules-pop-overflow-item");
        b.type = "button";
        setStyle(b, "--c", colorFor(entry.item.fragment));
        b.append(
          el("span", "schedules-pop-swatch"),
          el("span", "schedules-run-time", formatHourMinute(entry.at)),
          el("span", "schedules-run-note", entry.item.name),
        );
        b.onclick = () => openPopoverFor(entry.item);
        list.append(b);
      }
      parts.popover.replaceChildren(head, list);
      return;
    }

    const item = openItemKey ? rows.find((r) => r.key === openItemKey) : null;
    if (!item) {
      parts.popover.hidden = true;
      parts.popover.replaceChildren();
      return;
    }
    parts.popover.hidden = false;
    setStyle(parts.popover, "--c", colorFor(item.fragment));

    const head = el("div", "schedules-pop-head");
    const swatch = el("span", "schedules-pop-swatch");
    const titles = el("div", "schedules-pop-titles");
    const kindLabel = item.kind === "routine" ? "Routine" : item.kind === "cron" ? "App cron" : "Schedule";
    const sub = el("div", "schedules-pop-sub", `${kindLabel} · `);
    sub.append(h.named(el("span"), item.fragment));
    if (item.paused) sub.append(el("span", "schedules-chip", "Paused"));
    titles.append(el("h3", null, item.name), sub);
    const closeBtn = el("button", "schedules-icon-btn schedules-pop-close", "×");
    closeBtn.type = "button";
    setAttr(closeBtn, "aria-label", "Close");
    closeBtn.onclick = () => { openItemKey = null; confirmDeleteKey = null; render(); };
    head.append(swatch, titles, closeBtn);

    const meta = el("div", "schedules-pop-meta");
    meta.append(el("div", "schedules-pop-cadence", localCadence(item.cron, item.said, anchor)));
    if (item.cron) meta.append(el("div", "schedules-pop-cron", `${item.cron} (UTC)`));
    if (item.nextAt && !item.paused) {
      meta.append(el("div", "schedules-pop-next", `Next: ${nextSaid(item.nextAt, nowFn())}`));
    }
    if (item.kind === "routine" && typeof item.record?.text === "string" && item.record.text.includes("\n")) {
      meta.append(el("div", "schedules-pop-prompt", item.record.text.slice(0, 280)));
    }

    const nodes = [head, meta];

    // Multi-trigger warning for code-declared app crons (`POST /pause {op}` pauses all triggers on `op`)
    if (item.kind === "cron" && item.otherTriggers?.length) {
      const warn = el(
        "div",
        "schedules-pop-warn",
        `Pausing "${item.op}" also pauses ${item.otherTriggers.length} other trigger${item.otherTriggers.length === 1 ? "" : "s"}: ${item.otherTriggers.join(", ")}.`,
      );
      nodes.push(warn);
    }

    // Past run history
    const hist = historyFor(item);
    const runsBox = el("div", "schedules-pop-runs");
    runsBox.append(el("div", "schedules-pop-runs-title", hist.horizonAt ? "Recent runs (last 200)" : "Recent runs"));
    if (!hist.loaded) {
      runsBox.append(el("p", "muted schedules-pop-empty", "Loading history…"));
    } else if (!hist.runs.length) {
      runsBox.append(el("p", "muted schedules-pop-empty", item.lastAt ? `Last fired ${nextSaid(item.lastAt, nowFn())}` : "No recorded runs yet"));
    } else {
      for (const run of hist.runs.slice(0, 5)) {
        const rr = el("div", "schedules-pop-run");
        const dot = el("span", `schedules-run-dot is-${run.status}`);
        const when = el("span", "schedules-run-time", nextSaid(run.at, nowFn()));
        const note = el("span", `schedules-run-note${run.status === "failed" ? " is-failed" : ""}`, run.detail);
        rr.append(dot, when, note);
        runsBox.append(rr);
      }
      if (hist.horizonAt) {
        runsBox.append(el("div", "schedules-pop-horizon", `History starts ${nextSaid(hist.horizonAt, nowFn())}`));
      }
    }
    nodes.push(runsBox);

    if (item.kind === "cron") {
      nodes.push(el("div", "schedules-pop-code-note", "Defined in this app's fragment.json (cannot be deleted here)."));
    }

    if (actionError && actionError.key === item.key) {
      const errLine = el("div", "schedules-inline-error", actionError.message);
      if (actionError.billing && typeof h.openBilling === "function") {
        const bill = el("button", "schedules-link-btn", "Open billing");
        bill.type = "button";
        bill.onclick = () => h.openBilling();
        errLine.append(bill);
      }
      nodes.push(errLine);
    }

    // Action footer
    const acts = el("div", "schedules-pop-acts");
    if (confirmDeleteKey === item.key && item.kind !== "cron") {
      acts.append(el("span", "schedules-pop-confirm-text", "Delete this series?"));
      const cancel = el("button", "schedules-act", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => { confirmDeleteKey = null; render(); };
      const confirm = el("button", "schedules-act danger", "Delete");
      confirm.type = "button";
      confirm.disabled = busyKey === item.key;
      confirm.onclick = () => deleteSchedule(item);
      acts.append(cancel, confirm);
    } else if (confirmPauseKey === item.key && item.kind === "cron") {
      acts.append(el("span", "schedules-pop-confirm-text", `Pause all ${item.otherTriggers.length + 1} triggers of ${item.op}?`));
      const cancel = el("button", "schedules-act", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => { confirmPauseKey = null; render(); };
      const confirm = el("button", "schedules-act", `Confirm pause`);
      confirm.type = "button";
      confirm.disabled = busyKey === item.key;
      confirm.onclick = () => togglePause(item);
      acts.append(cancel, confirm);
    } else {
      const pauseLabel = item.kind === "cron"
        ? (item.paused ? `Resume ${item.op}` : `Pause ${item.op}`)
        : (item.paused ? "Resume routine" : "Pause routine");
      const pauseBtn = el("button", "schedules-act", pauseLabel);
      pauseBtn.type = "button";
      pauseBtn.disabled = busyKey === item.key;
      pauseBtn.onclick = () => requestTogglePause(item);
      acts.append(pauseBtn);

      if (item.kind === "routine" && item.record?.chat && typeof h.openChat === "function") {
        const openChatBtn = el("button", "schedules-link-btn", "Open chat →");
        openChatBtn.type = "button";
        openChatBtn.onclick = () => {
          openItemKey = null;
          h.openChat(item.record.chat);
        };
        acts.append(openChatBtn);
      } else {
        const openFragBtn = el("button", "schedules-link-btn", "Open");
        openFragBtn.type = "button";
        openFragBtn.onclick = () => {
          openItemKey = null;
          h.openApp(item.fragment);
          h.leaveSidebar();
        };
        acts.append(openFragBtn);
      }

      if (item.kind === "cron") {
        const editBtn = el("button", "schedules-link-btn", "Ask agent to edit");
        editBtn.type = "button";
        editBtn.onclick = () => prefillAsk(`Edit the "${item.op}" cron schedule (${localCadence(item.cron, item.said, anchor)}) in ${labelOf(item.fragment)}: `);
        acts.append(editBtn);
      } else {
        const changeBtn = el("button", "schedules-link-btn", "Change…");
        changeBtn.type = "button";
        changeBtn.onclick = () => prefillAsk(`Change my "${item.name}" schedule (${localCadence(item.cron, item.said, anchor)}) to `);
        const delBtn = el("button", "schedules-act danger", "Delete");
        delBtn.type = "button";
        delBtn.disabled = busyKey === item.key;
        delBtn.onclick = () => { confirmDeleteKey = item.key; render(); };
        acts.append(changeBtn, delBtn);
      }
    }
    nodes.push(acts);
    parts.popover.replaceChildren(...nodes);
  }

  function renderDaysView(vis, items, events) {
    const now = nowFn();
    const todayKey = localDayKey(now);
    const { days, from, to } = vis;
    const cols = days.length;

    const bandEvents = [];
    const timedEvents = [];
    for (const ev of events) {
      if (isBandEvent(ev)) bandEvents.push(ev);
      else timedEvents.push(ev);
    }

    const repeatItems = [];
    const momentItems = [];
    for (const entry of items) {
      if (entry.cls.placement === "repeating") {
        // S12: When Show paused is OFF, hide paused Repeating Band rows unless
        // they have real recorded runs in the visible range.
        const hasVisiblePast = entry.hist.runs.some((r) => r.at >= from && r.at < to && r.at <= now && r.status !== "blocked");
        if (entry.item.paused && !showPaused && !hasVisiblePast) continue;
        repeatItems.push(entry);
      } else {
        momentItems.push(entry);
      }
    }

    const container = el("div", "schedules-days-wrap");

    // Sticky day headers
    const heads = el("div", "schedules-day-heads");
    setStyle(heads, "--cols", String(cols));
    heads.append(el("div", "schedules-gutter-head"));
    for (const dayMs of days) {
      const d = new Date(dayMs);
      const k = localDayKey(dayMs);
      const cell = el("div", "schedules-day-head");
      if (k === todayKey) toggleClass(cell, "today", true);
      if (addDays(dayMs, 1) <= now) toggleClass(cell, "past", true);
      cell.append(
        el("span", "dow", d.toLocaleDateString([], { weekday: "short" })),
        el("span", "num", String(d.getDate())),
      );
      heads.append(cell);
    }
    container.append(heads);

    // All-day & multi-day events strip (FIN-1100)
    const spannedBand = bandEvents.map((ev) => ({ ev, span: spanAcrossDays(ev, days) })).filter((x) => x.span);
    if (spannedBand.length) {
      const adBand = el("div", "schedules-allday-band");
      setStyle(adBand, "--cols", String(cols));
      const adGutter = el("div", "schedules-band-gutter", "All-day");
      setStyle(adGutter, "grid-row", `1 / span ${spannedBand.length}`);
      adBand.append(adGutter);
      for (const { ev, span } of spannedBand) {
        const bar = el("button", "schedules-allday-bar");
        bar.type = "button";
        bar.dataset.eventKey = ev.key;
        setStyle(bar, "--c", ev.color);
        setStyle(bar, "grid-column", `${span.startCol + 1} / span ${span.span}`);
        bar.append(el("span", "schedules-allday-title", ev.title));
        bar.onclick = () => openEventPopover(ev);
        adBand.append(bar);
      }
      container.append(adBand);
    }

    // Pinned Repeating Band (Option A: > 4 fires/day)
    if (repeatItems.length) {
      const band = el("div", "schedules-repeat-band");
      setStyle(band, "--cols", String(cols));
      const gutter = el("div", "schedules-band-gutter", "Repeat");
      setStyle(gutter, "grid-row", `1 / span ${repeatItems.length}`);
      band.append(gutter);

      for (const { item, cron, hist } of repeatItems) {
        const bar = el("button", "schedules-repeat-bar");
        bar.type = "button";
        bar.dataset.key = item.key;
        setStyle(bar, "--c", colorFor(item.fragment));
        if (item.kind === "cron") toggleClass(bar, "is-app", true);
        if (item.paused) toggleClass(bar, "is-paused", true);
        setStyle(bar, "grid-column", `2 / span ${cols}`);

        const top = el("div", "schedules-repeat-top");
        const badge = el("span", `schedules-src-badge ${item.kind === "cron" ? "is-app" : "is-agent"}`, labelOf(item.fragment).charAt(0).toUpperCase() || "•");
        const title = el("span", "schedules-repeat-title", item.name);
        const cadence = el("span", "schedules-repeat-meta", `· ${localCadence(cron, item.said, anchor)}`);
        top.append(badge, title, cadence);

        if (item.paused) {
          top.append(el("span", "schedules-chip", "Paused"));
        }
        const failCount = hist.runs.filter((r) => r.status === "failed" && r.at >= from && r.at < to).length;
        if (failCount > 0) {
          top.append(el("span", "schedules-fail-pill", `! ${failCount} failed`));
        }

        // 12 two-hour micro-strip cells per visible day column (S5 & S12)
        const strip = el("div", "schedules-micro-days");
        setStyle(strip, "--cols", String(cols));
        const showFuture = !item.paused || showPaused;
        for (const dayMs of days) {
          const dayStrip = el("div", "schedules-micro-day");
          const cells = dayMicroCells(cron, hist.runs, dayMs, now, item.paused, showFuture);
          for (const state of cells) {
            dayStrip.append(el("span", `schedules-micro-cell is-${state}`));
          }
          strip.append(dayStrip);
        }

        bar.append(top, strip);
        bar.onclick = () => openPopoverFor(item);
        band.append(bar);
      }
      container.append(band);
    }

    // Scrollable 24-hour grid
    const scroll = el("div", "schedules-grid-scroll");
    const grid = el("div", "schedules-time-grid");
    setStyle(grid, "--cols", String(cols));
    setStyle(grid, "height", `${24 * HOUR_PX}px`);

    const gutter = el("div", "schedules-time-gutter");
    for (let hr = 1; hr < 24; hr++) {
      const lbl = el("span", "schedules-time-label", hr === 12 ? "12 PM" : hr > 12 ? `${hr - 12} PM` : `${hr} AM`);
      setStyle(lbl, "top", `${hr * HOUR_PX}px`);
      gutter.append(lbl);
    }
    grid.append(gutter);

    let earliestMinute = null;

    for (const dayMs of days) {
      const dayEnd = addDays(dayMs, 1);
      const col = el("div", "schedules-day-col");
      const k = localDayKey(dayMs);
      if (dayEnd <= now) toggleClass(col, "is-past-day", true);
      const canAddHere = creatableCalendars().length > 0;
      if (canAddHere) {
        col.onclick = (clickEv) => {
          if (clickEv?.target && clickEv.target !== col) return;
          const rect = col.getBoundingClientRect?.();
          const relY = rect && typeof clickEv?.clientY === "number" ? clickEv.clientY - rect.top : 9 * HOUR_PX;
          const hr = Math.max(0, Math.min(23, Math.floor(relY / HOUR_PX)));
          openCreateEditor(dayMs, hr);
        };
      }

      // Past veil + red "now" line on today — local clock minutes for DST parity with pins (S9)
      if (k === todayKey) {
        const nd = new Date(now);
        const nowMin = nd.getHours() * 60 + nd.getMinutes();
        const nowPx = Math.max(0, Math.min(24 * HOUR_PX, (nowMin / 60) * HOUR_PX));
        const veil = el("div", "schedules-past-veil");
        setStyle(veil, "height", `${nowPx}px`);
        const line = el("div", "schedules-now-line");
        setStyle(line, "top", `${nowPx}px`);
        col.append(veil, line);
      }

      // Calendar Source duration event blocks (FIN-1100): visually distinct
      // tinted blocks spanning start -> end beneath single-line routine pins.
      const laidEvents = layoutTimedEvents(timedEvents, dayMs, dayEnd);
      for (const { ev, clipStart, clipEnd, lane, lanes } of laidEvents) {
        const sd = new Date(clipStart);
        const startMins = clipStart <= dayMs ? 0 : sd.getHours() * 60 + sd.getMinutes();
        const durationMins = Math.max(20, Math.round((clipEnd - clipStart) / 60_000));
        if (earliestMinute === null || startMins < earliestMinute) earliestMinute = startMins;
        const topPx = Math.max(0, Math.min(24 * HOUR_PX - 22, Math.round((startMins / 60) * HOUR_PX)));
        const heightPx = Math.max(22, Math.min(24 * HOUR_PX - topPx, Math.round((durationMins / 60) * HOUR_PX) - 2));
        const block = el("button", "schedules-ev-block");
        block.type = "button";
        block.dataset.eventKey = ev.key;
        setStyle(block, "--c", ev.color);
        setStyle(block, "top", `${topPx}px`);
        setStyle(block, "height", `${heightPx}px`);
        setStyle(block, "left", `calc(${(lane / lanes) * 100}% + 3px)`);
        setStyle(block, "width", `calc(${100 / lanes}% - 6px)`);
        if (ev.end <= now) toggleClass(block, "is-past", true);
        if (!ev.canUpdate && !ev.canDelete) toggleClass(block, "is-ro", true);
        block.append(el("span", "schedules-ev-title", ev.title));
        if (heightPx >= 34) {
          block.append(el("span", "schedules-ev-time", `${formatTimeShort(ev.start)} – ${formatTimeShort(ev.end)}`));
        }
        if (heightPx >= 52 && ev.location) {
          block.append(el("span", "schedules-ev-loc", ev.location));
        }
        block.onclick = (e) => {
          e?.stopPropagation?.();
          openEventPopover(ev);
        };
        col.append(block);
      }

      // Collect pins for this day:
      // - BEFORE `now`: ONLY recorded runs/firings (truth seam; never fake past cron!)
      // - AFTER `now`: projected future occurrences (including dashed ghosts when paused & showPaused)
      const dayPins = [];
      for (const { item, cls, hist } of momentItems) {
        // Past recorded runs/firings
        for (const run of hist.runs) {
          if (run.at < dayMs || run.at >= dayEnd || run.at > now) continue;
          if (run.status === "blocked") continue; // paused-op blocked runs are not shown as failures
          dayPins.push({
            key: `${item.key}:run:${run.at}`,
            item,
            at: run.at,
            isApp: item.kind === "cron",
            past: true,
            status: run.status,
            pausedGhost: false,
          });
        }
        // Future projections (strictly after `now`)
        if (item.paused && !showPaused) continue;
        for (const t of cls.times) {
          if (t < dayMs || t >= dayEnd || t <= now) continue;
          dayPins.push({
            key: `${item.key}:plan:${t}`,
            item,
            at: t,
            isApp: item.kind === "cron",
            past: false,
            status: "planned",
            pausedGhost: item.paused,
          });
        }
      }

      const { visible, overflows } = layoutPins(dayPins, 25, 2);
      for (const p of visible) {
        const d = new Date(p.at);
        const mins = d.getHours() * 60 + d.getMinutes();
        if (earliestMinute === null || mins < earliestMinute) earliestMinute = mins;
        const topPx = Math.max(0, Math.min(24 * HOUR_PX - 22, Math.round((mins / 60) * HOUR_PX)));
        const pin = el("button", "schedules-pin");
        pin.type = "button";
        pin.dataset.key = p.item.key;
        setStyle(pin, "--c", colorFor(p.item.fragment));
        setStyle(pin, "top", `${topPx}px`);
        setStyle(pin, "left", `calc(${(p.lane / p.lanes) * 100}% + 3px)`);
        setStyle(pin, "width", `calc(${100 / p.lanes}% - 6px)`);
        if (p.isApp) toggleClass(pin, "is-app", true);
        if (p.past) toggleClass(pin, "is-past", true);
        if (p.status === "failed") toggleClass(pin, "is-failed", true);
        if (p.pausedGhost) toggleClass(pin, "is-paused", true);

        pin.append(
          el("span", "schedules-pin-time", formatHourMinute(p.at)),
          el("span", "schedules-pin-name", p.item.name),
        );
        if (p.status === "failed") pin.append(el("span", "schedules-pin-mark is-failed", "!"));
        else if (p.past) pin.append(el("span", "schedules-pin-mark is-ok", p.status === "fired" ? "·" : "✓"));
        else if (p.pausedGhost) pin.append(el("span", "schedules-pin-mark is-paused", "❚❚"));
        pin.onclick = () => openPopoverFor(p.item);
        col.append(pin);
      }

      for (const ov of overflows) {
        const d = new Date(ov.at);
        const mins = d.getHours() * 60 + d.getMinutes();
        const topPx = Math.min(24 * HOUR_PX - 18, Math.round((mins / 60) * HOUR_PX) + 23);
        const more = el("button", "schedules-pin-more", `+${ov.count} more`);
        more.type = "button";
        setStyle(more, "top", `${topPx}px`);
        // S10: Show every job in this stacked slot, not just the first hidden one.
        const cluster = dayPins.filter((p) => Math.abs(p.at - ov.at) < 25 * 60_000);
        more.onclick = () => openOverflowFor(ov.at, cluster.length ? cluster : ov.hidden);
        col.append(more);
      }

      grid.append(col);
    }

    scroll.append(grid);
    container.append(scroll);
    const defaultHour = earliestMinute !== null ? Math.max(0, Math.floor(earliestMinute / 60) - 1) : 7.5;
    container._scrollTarget = savedScrollTop !== null ? savedScrollTop : Math.round(defaultHour * HOUR_PX);

    return container;
  }

  function renderMonthView(vis, items, events) {
    const now = nowFn();
    const todayKey = localDayKey(now);
    const curMonth = new Date(vis.monthStart).getMonth();
    const wrap = el("div", "schedules-month-wrap");

    const dows = el("div", "schedules-month-dows");
    for (const w of ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]) dows.append(el("div", "schedules-month-dow", w));
    wrap.append(dows);

    // Render 6 week rows; daily/frequent schedules (>= 4 days in that week or
    // repeating) collapse into slim week-spanning bars above the day cells!
    for (let w = 0; w < 6; w++) {
      const weekDays = vis.days.slice(w * 7, (w + 1) * 7);
      const weekFrom = weekDays[0];
      const weekTo = addDays(weekDays[6], 1);
      const weekRow = el("div", "schedules-month-week");

      const weekBars = [];
      const dayChips = Array.from({ length: 7 }, () => []);

      for (const { item, cron, cls, hist } of items) {
        // Active days in this week row:
        // - Future: strictly after `now`, checked per day with O(1) `dayHasFutureOccurrence` (S5 & S6).
        // - Past: only real recorded runs (truth seam, S5).
        const showFuture = !item.paused || showPaused;
        const activeIdx = [];
        for (let di = 0; di < 7; di++) {
          const d0 = weekDays[di];
          const d1 = addDays(d0, 1);
          const hasFuture = showFuture && dayHasFutureOccurrence(cron, d0, d1, now);
          const hasPast = hist.runs.some((r) => r.at >= d0 && r.at < d1 && r.at <= now && r.status !== "blocked");
          if (hasFuture || hasPast) activeIdx.push(di);
        }
        if (!activeIdx.length) continue;

        if (cls.placement === "repeating" || activeIdx.length >= MONTH_BAR_DAYS_CUTOFF) {
          const first = activeIdx[0];
          const last = activeIdx[activeIdx.length - 1];
          const failed = hist.runs.some((r) => r.status === "failed" && r.at >= weekFrom && r.at < weekTo && r.at <= now);
          weekBars.push({ item, startCol: first + 1, span: last - first + 1, failed });
        } else {
          for (const di of activeIdx) {
            const d0 = weekDays[di];
            const d1 = addDays(d0, 1);
            const pastDayRuns = hist.runs.filter((r) => r.at >= d0 && r.at < d1 && r.at <= now && r.status !== "blocked");
            const failed = pastDayRuns.some((r) => r.status === "failed");
            const futureT = showFuture ? cls.times.find((t) => t >= d0 && t < d1 && t > now) : null;
            // S5: Use recorded run timestamp for past runs, projected time only for strictly future runs.
            const at = futureT ?? pastDayRuns[0]?.at ?? d0;
            dayChips[di].push({ kind: "schedule", item, at, failed });
          }
        }
      }

      // Overlay Calendar Source events in Month view (FIN-1100):
      // all-day / multi-day spans go in weekBars; single-day timed events in dayChips.
      for (const ev of events) {
        if (ev.end <= weekFrom || ev.start >= weekTo) continue;
        if (isBandEvent(ev)) {
          const sp = spanAcrossDays(ev, weekDays);
          if (sp) weekBars.push({ kind: "event", ev, startCol: sp.startCol, span: sp.span });
        } else {
          for (let di = 0; di < 7; di++) {
            const d0 = weekDays[di];
            const d1 = addDays(d0, 1);
            if (ev.end > d0 && ev.start < d1) {
              dayChips[di].push({ kind: "event", ev, at: Math.max(ev.start, d0) });
            }
          }
        }
      }

      for (const list of dayChips) list.sort((a, b) => a.at - b.at);

      if (weekBars.length) {
        const barsGrid = el("div", "schedules-month-bars");
        for (const b of weekBars.slice(0, 3)) {
          const bar = el("button", "schedules-month-bar");
          bar.type = "button";
          if (b.kind === "event") {
            bar.dataset.eventKey = b.ev.key;
            setStyle(bar, "--c", b.ev.color);
            setStyle(bar, "grid-column", `${b.startCol} / span ${b.span}`);
            toggleClass(bar, "is-event", true);
            bar.append(el("span", "name", b.ev.title));
            bar.onclick = () => openEventPopover(b.ev);
          } else {
            setStyle(bar, "--c", colorFor(b.item.fragment));
            setStyle(bar, "grid-column", `${b.startCol} / span ${b.span}`);
            if (b.item.kind === "cron") toggleClass(bar, "is-app", true);
            if (b.item.paused) toggleClass(bar, "is-paused", true);
            if (b.failed) toggleClass(bar, "is-failed", true);
            bar.append(el("span", "name", b.item.name));
            if (b.failed) bar.append(el("span", "schedules-pin-mark is-failed", "!"));
            bar.onclick = () => openPopoverFor(b.item);
          }
          barsGrid.append(bar);
        }
        if (weekBars.length > 3) {
          // the rest of this week's bars are in its Week (a phone's Day) view
          const extra = el("button", "schedules-month-more-bars", `+${weekBars.length - 3} more`);
          extra.type = "button";
          setStyle(extra, "grid-column", "1 / span 7");
          extra.onclick = () => {
            const today = startOfDay(now);
            anchor = isNarrow() && today >= weekFrom && today < weekTo ? today : weekFrom;
            view = isNarrow() ? "day" : "week";
            writeStore(VIEW_KEY, view);
            miniMonth = startOfMonth(anchor);
            freshScroll = true;
            clearPopovers();
            render();
            refreshCalendarEvents(visit, false);
          };
          barsGrid.append(extra);
        }
        weekRow.append(barsGrid);
      }

      const cellsGrid = el("div", "schedules-month-cells");
      for (let di = 0; di < 7; di++) {
        const dayMs = weekDays[di];
        const d = new Date(dayMs);
        const k = localDayKey(dayMs);
        const cell = el("div", "schedules-month-day");
        if (d.getMonth() !== curMonth) toggleClass(cell, "out", true);
        if (k === todayKey) toggleClass(cell, "today", true);
        const num = el("button", "schedules-month-num", String(d.getDate()));
        num.type = "button";
        num.onclick = () => {
          anchor = startOfDay(dayMs);
          view = "day";
          writeStore(VIEW_KEY, "day");
          freshScroll = true;
          render();
          refreshCalendarEvents(visit, false);
        };
        cell.append(num);
        const chips = dayChips[di];
        for (const ch of chips.slice(0, 3)) {
          const chip = el("button", "schedules-month-chip");
          chip.type = "button";
          if (ch.kind === "event") {
            chip.dataset.eventKey = ch.ev.key;
            setStyle(chip, "--c", ch.ev.color);
            toggleClass(chip, "is-event", true);
            chip.append(el("span", "time", formatTimeShort(ch.at)), el("span", "name", ch.ev.title));
            chip.onclick = () => openEventPopover(ch.ev);
          } else {
            setStyle(chip, "--c", colorFor(ch.item.fragment));
            if (ch.item.paused) toggleClass(chip, "is-paused", true);
            if (ch.failed) toggleClass(chip, "is-failed", true);
            chip.append(el("span", "time", formatTimeShort(ch.at)), el("span", "name", ch.item.name));
            chip.onclick = () => openPopoverFor(ch.item);
          }
          cell.append(chip);
        }
        if (chips.length > 3) {
          const more = el("button", "schedules-month-more", `+${chips.length - 3} more`);
          more.type = "button";
          more.onclick = num.onclick;
          cell.append(more);
        }
        cellsGrid.append(cell);
      }
      weekRow.append(cellsGrid);
      wrap.append(weekRow);
    }

    return wrap;
  }

  // One line per calendar source that did not load, above the grid: its
  // reason in its own words and a Retry (the rail, closed on a phone, is not
  // where a failure can hide).
  function sourceBanners() {
    const out = [];
    for (const src of calendarSources.values()) {
      if (!src.failed) continue;
      const banner = el("div", "schedules-src-banner");
      banner.dataset.source = src.fragment;
      setAttr(banner, "role", "status");
      const text = el("span", "schedules-src-banner-text");
      text.append(h.named(el("b"), src.fragment, (t) => `${t} did not load`));
      if (src.error) text.append(el("span", null, ` · ${src.error}`));
      const retry = el("button", "schedules-act", src.retrying ? "Retrying…" : "Retry");
      retry.type = "button";
      retry.disabled = !!src.retrying;
      retry.onclick = () => retrySource(src.fragment);
      banner.append(text, retry);
      out.push(banner);
    }
    return out;
  }

  function renderCalendar(rows) {
    parts.rangeEl.textContent = rangeHeading();
    parts.tzEl.textContent = localTimeZoneLabel(nowFn());
    for (const b of parts.viewButtons) setAttr(b, "aria-pressed", String(b.dataset.view === view));
    parts.newEventBtn.hidden = creatableCalendars().length === 0;
    renderRail(rows);

    if (!rows.length && !calendarSources.size && !reading && !sourcesDiscovering) {
      parts.calMain.replaceChildren(el("p", "muted schedules-empty schedules-cal-empty", "No schedules or calendars yet. Ask your agent below or add a personal calendar from Sources."));
      renderPopover(rows);
      return;
    }

    const vis = visibleRange();
    const visibleItems = [];
    for (const item of rows) {
      if (hiddenSources.has(item.fragment)) continue;
      const cron = parseCron(item.cron);
      if (!cron) continue;
      const cls = classifySchedule(cron, vis.from, vis.to, REPEAT_DAILY_CUTOFF);
      const hist = historyFor(item);
      visibleItems.push({ item, cron, cls, hist });
    }
    const visEvents = visibleEvents(vis.from, vis.to);

    // S11: Capture scrollTop before replacing calMain so history responses and
    // minute ticks never jump the user back to the top. A grid still where the
    // page put it is not the person's yet: runs and events landing later choose
    // again, so a 7 AM event is not left above the fold (FIN-1099 polish).
    const existingScroll = parts.calMain.querySelector?.(".schedules-grid-scroll");
    if (freshScroll) {
      savedScrollTop = null;
      scrollMine = null;
    } else if (existingScroll && typeof existingScroll.scrollTop === "number") {
      const top = existingScroll.scrollTop;
      if (scrollMine !== null && Math.abs(top - scrollMine) <= 1) savedScrollTop = null;
      else {
        savedScrollTop = top;
        scrollMine = null;
      }
    }
    const body = view === "month" ? renderMonthView(vis, visibleItems, visEvents) : renderDaysView(vis, visibleItems, visEvents);
    parts.calMain.replaceChildren(...sourceBanners(), body);
    // Apply scrollTop AFTER mounting into DOM so browsers don't clamp it to 0 (S11).
    const mountedScroll = parts.calMain.querySelector?.(".schedules-grid-scroll");
    if (mountedScroll && typeof mountedScroll.scrollTop === "number" && typeof body._scrollTarget === "number") {
      mountedScroll.scrollTop = body._scrollTarget;
      if (savedScrollTop === null) scrollMine = mountedScroll.scrollTop;
      freshScroll = false;
    }
    renderPopover(rows);
  }

  function render() {
    if (!shown) return;
    if (!parts) build();

    toggleClass(parts.wrap, "is-list", tab === "list");
    for (const b of parts.tabButtons) setAttr(b, "aria-selected", String(b.dataset.tab === tab));
    parts.calMain.hidden = tab !== "calendar";
    parts.listPane.hidden = tab !== "list";

    const { rows, failed } = scheduleRows(answers);
    // Keep List always rendered cleanly (both for fast tab switching and DOM tests).
    // Sources' choices hold here as on the calendar: a hidden fragment, or
    // paused ones with Show paused off, are not listed.
    const listed = rows.filter((r) => !hiddenSources.has(r.fragment) && (showPaused || !r.paused));
    const paused = rows.filter((r) => r.paused).length;
    parts.listSum.textContent = `${rows.length} ${rows.length === 1 ? "schedule" : "schedules"}${paused ? ` · ${paused} paused` : ""}`;
    parts.listHead.hidden = !listed.length;
    if (listed.length) {
      const nodes = [];
      for (const r of listed) {
        if (r.paused && !nodes.some((n) => n.className === "schedules-list-divider")) nodes.push(el("div", "schedules-list-divider", "Paused"));
        nodes.push(listRow(r));
      }
      parts.list.replaceChildren(...nodes);
    } else if (rows.length) {
      parts.list.replaceChildren(el("p", "muted schedules-empty", "None shown. Turn them on in Sources."));
    } else {
      parts.list.replaceChildren(...(reading ? [] : [el("p", "muted schedules-empty", "No schedules")]));
    }
    parts.failed.replaceChildren(...failed.map((name) => h.named(el("p", "muted"), name, (t) => `${t} was not read`)));

    setAttr(parts.railBtn, "aria-pressed", String(railShown()));
    // the whole sentence where it fits; a phone's field says it short, not cut mid-word
    parts.askInput.placeholder = isNarrow() ? "Ask about your week…" : "Ask about your week or make a change…";
    if (tab === "calendar") renderCalendar(rows);
    else {
      renderRail(rows);
      parts.popover.hidden = true;
    }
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
    appRunsCache = new Map();
    chanRecordsCache = new Map();
    workRecordsCache = new Map();
    historyInflight = new Set();
    calendarSources = new Map();
    sourcesDiscovered = false;
    sourcesDiscovering = false;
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
    if (mine !== visit) return;
    render();
    // Background history fetch & Calendar Source v1 discovery (only when on calendar view)
    if (tab === "calendar") {
      const { rows } = scheduleRows(answers);
      if (rows.length) loadHistoryBatch(rows, mine);
      discoverCalendarSources(mine);
    }
  }

  function onKey(ev) {
    if (ev.key !== "Escape" || setupSheet?.open) return;
    if (openItemKey || openEventKey || openEditor || openOverflow) {
      clearPopovers();
      render();
    } else if (shown && isNarrow() && railShown()) {
      setRail(false);
    }
  }

  function onResize() {
    if (shown) render();
  }

  return {
    open() {
      shown = true;
      freshScroll = true;
      savedScrollTop = null;
      scrollMine = null;
      drawerOpen = false;
      clearPopovers();
      actionError = null;
      createCalendarError = null;
      anchor = startOfDay(nowFn());
      miniMonth = startOfMonth(anchor);
      globalThis.addEventListener?.("keydown", onKey);
      globalThis.addEventListener?.("resize", onResize);
      if (typeof setInterval === "function") {
        clearInterval(tickTimer);
        tickTimer = setInterval(() => {
          if (!shown || tab !== "calendar") return;
          render();
          // S2: Refresh history and calendar source events quietly as the now-line advances.
          const { rows } = scheduleRows(answers);
          if (rows.length) loadHistoryBatch(rows, visit, true);
          refreshCalendarEvents(visit, true);
        }, 60_000);
        tickTimer.unref?.();
      }
      readAll();
    },
    close() {
      setupSheet?.close();
      setupSheet = null;
      shown = false;
      ++visit;
      clearPopovers();
      savedScrollTop = null;
      globalThis.removeEventListener?.("keydown", onKey);
      globalThis.removeEventListener?.("resize", onResize);
      if (tickTimer) {
        clearInterval(tickTimer);
        tickTimer = null;
      }
    },
  };
}
