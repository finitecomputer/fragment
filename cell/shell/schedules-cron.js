// Cron parsing, local-time projection, Repeating Band classification, and
// past run history helpers for the Schedules Calendar (FIN-1099).
//
// Cron dialect matches `crates/core/src/cron.rs` exactly: five UTC fields
// (minute hour dom month dow), day-of-week is 1 = Sunday … 7 = Saturday,
// names (`jan`..`dec`, `sun`..`sat`) are accepted, and when both day fields
// are restricted a day matching either one fires.

export const MINUTE_MS = 60_000;
export const HOUR_MS = 3_600_000;
export const DAY_MS = 86_400_000;

// Cutoff agreed for FIN-1099: schedules firing more than 4 times on their
// busiest day in the visible range leave the hour grid for the pinned
// Repeating Band above it.
export const REPEAT_DAILY_CUTOFF = 4;
// In Month view, a schedule active on 4 or more days of a week row collapses
// into one slim bar spanning those days instead of repeating chips.
export const MONTH_BAR_DAYS_CUTOFF = 4;
// Default cap on expanded occurrences for a single visible range.
export const EXPAND_CAP = 5_000;

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const DAYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const DOW_SHORT = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const DOW_PLURAL = ["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"];

function parseValue(x, names, first) {
  if (/^\d+$/.test(x)) return Number(x);
  if (!names) return null;
  const idx = names.indexOf(x.toLowerCase());
  return idx >= 0 ? idx + first : null;
}

function parseField(spec, min, max, names) {
  if (!spec) throw new Error("an empty field");
  const table = new Uint8Array(max + 1);
  const parts = spec.split(",");
  for (const part of parts) {
    const slash = part.indexOf("/");
    let range = part;
    let step = 1;
    if (slash >= 0) {
      if (part.indexOf("/", slash + 1) >= 0) throw new Error(`bad step in ${JSON.stringify(part)}`);
      range = part.slice(0, slash);
      const stepStr = part.slice(slash + 1);
      if (!/^\d+$/.test(stepStr)) throw new Error(`bad step in ${JSON.stringify(part)}`);
      step = Number(stepStr);
      if (step < 1) throw new Error(`bad step in ${JSON.stringify(part)}`);
    }
    let lo;
    let hi;
    if (range === "*") {
      if (parts.length > 1) throw new Error("* inside a list");
      lo = min;
      hi = max;
    } else if (range.includes("-")) {
      const dash = range.indexOf("-");
      if (range.indexOf("-", dash + 1) >= 0) throw new Error(`bad range ${JSON.stringify(range)}`);
      const a = parseValue(range.slice(0, dash), names, min);
      const b = parseValue(range.slice(dash + 1), names, min);
      if (a === null || b === null) throw new Error(`bad range ${JSON.stringify(range)}`);
      if (a > b) throw new Error(`descending range ${JSON.stringify(range)}`);
      lo = a;
      hi = b;
    } else {
      const v = parseValue(range, names, min);
      if (v === null) throw new Error(`bad value ${JSON.stringify(range)}`);
      lo = v;
      hi = slash >= 0 ? max : v;
    }
    if (lo < min || hi > max) throw new Error(`${JSON.stringify(range)} is outside ${min}-${max}`);
    for (let v = lo; v <= hi; v += step) table[v] = 1;
  }
  return table;
}

function listSet(table) {
  const out = [];
  for (let i = 0; i < table.length; i++) if (table[i]) out.push(i);
  return out;
}

/**
 * Parses a Fragment 5-field UTC cron expression (`crates/core/src/cron.rs`).
 * Returns `null` if invalid or if it never fires.
 */
export function parseCron(expr) {
  if (typeof expr !== "string") return null;
  const fields = expr.trim().split(/\s+/).filter(Boolean);
  if (fields.length !== 5) return null;
  if (fields.some((f) => f.includes("?") || f.includes("#"))) return null;
  const dowField = fields[4];
  if (dowField.split(/[,-/]/).some((p) => p === "0")) return null;
  try {
    const minutes = parseField(fields[0], 0, 59, null);
    const hours = parseField(fields[1], 0, 23, null);
    const doms = parseField(fields[2], 1, 31, null);
    const months = parseField(fields[3], 1, 12, MONTHS);
    const dows = parseField(dowField, 1, 7, DAYS);
    const cron = {
      expr: fields.join(" "),
      minutes,
      hours,
      doms,
      months,
      dows,
      minuteList: listSet(minutes),
      hourList: listSet(hours),
      domAny: fields[2] === "*",
      dowAny: dowField === "*",
    };
    if (nextAfter(cron, 0) === null) return null;
    return cron;
  } catch {
    return null;
  }
}

/** Days since 1970-01-01 → [year, month 1..12, day 1..31] (Hinnant civil_from_days). */
export function civil(days) {
  const z = days + 719468;
  const era = Math.floor(z / 146097);
  const doe = z - era * 146097;
  const yoe = Math.floor((doe - Math.floor(doe / 1460) + Math.floor(doe / 36524) - Math.floor(doe / 146096)) / 365);
  const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100));
  const mp = Math.floor((5 * doy + 2) / 153);
  const d = doy - Math.floor((153 * mp + 2) / 5) + 1;
  const m = mp < 10 ? mp + 3 : mp - 9;
  return [yoe + era * 400 + (m <= 2 ? 1 : 0), m, d];
}

function dayMatches(cron, days) {
  const [, month, dom] = civil(days);
  // 1970-01-01 was Thursday (5 in 1 = Sunday numbering).
  const dow = (((days + 4) % 7) + 7) % 7 + 1;
  if (!cron.months[month]) return false;
  const d = Boolean(cron.doms[dom]);
  const w = Boolean(cron.dows[dow]);
  return !cron.domAny && !cron.dowAny ? d || w : d && w;
}

/**
 * First UTC minute strictly after `afterMs` matching `cron` (within 8 years),
 * or `null` if none. Mirrors `Cron::next_after`.
 */
export function nextAfter(cron, afterMs) {
  if (!cron) return null;
  let t = Math.floor(afterMs / MINUTE_MS) * MINUTE_MS + MINUTE_MS;
  const limit = afterMs + 8 * 366 * DAY_MS;
  while (t < limit) {
    const days = Math.floor(t / DAY_MS);
    if (!dayMatches(cron, days)) {
      t = (days + 1) * DAY_MS;
      continue;
    }
    const minuteOfDay = Math.floor((t - days * DAY_MS) / MINUTE_MS);
    const hour = Math.floor(minuteOfDay / 60);
    const minute = minuteOfDay % 60;
    if (!cron.hours[hour]) {
      t = days * DAY_MS + (hour + 1) * HOUR_MS;
      continue;
    }
    if (cron.minutes[minute]) return t;
    t += MINUTE_MS;
  }
  return null;
}

/**
 * Expands every firing timestamp `t` with `fromMs <= t < toMs`, up to `cap`.
 */
export function expandRange(cron, fromMs, toMs, cap = EXPAND_CAP) {
  if (!cron || toMs <= fromMs) return { times: [], truncated: false };
  const times = [];
  let cursor = fromMs - 1;
  while (times.length < cap) {
    const t = nextAfter(cron, cursor);
    if (t === null || t >= toMs) return { times, truncated: false };
    times.push(t);
    cursor = t;
  }
  const more = nextAfter(cron, cursor);
  return { times, truncated: more !== null && more < toMs };
}

/** Fewest minutes between two fires of `cron` (`Cron::closest_minutes`). */
export function closestMinutes(cron) {
  if (!cron) return null;
  const times = [];
  for (const h of cron.hourList) {
    for (const m of cron.minuteList) times.push(h * 60 + m);
  }
  if (!times.length) return null;
  let min = times[0] + 1440 - times[times.length - 1];
  for (let i = 1; i < times.length; i++) {
    const d = times[i] - times[i - 1];
    if (d < min) min = d;
  }
  return min;
}

// ---- Local calendar date helpers ----

export function startOfDay(ms) {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

export function addDays(ms, n) {
  const d = new Date(ms);
  d.setDate(d.getDate() + n);
  return d.getTime();
}

/** Monday-start week, matching Skyler's calendar design. */
export function startOfWeek(ms) {
  const d = new Date(startOfDay(ms));
  return addDays(d.getTime(), -((d.getDay() + 6) % 7));
}

export function startOfMonth(ms) {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), 1).getTime();
}

export function localDayKey(ms) {
  const d = new Date(ms);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function localTimeZoneLabel(now = Date.now()) {
  try {
    const parts = new Intl.DateTimeFormat(undefined, { timeZoneName: "short" }).formatToParts(new Date(now));
    return parts.find((p) => p.type === "timeZoneName")?.value ?? "Local";
  } catch {
    return "Local";
  }
}

export function localTimeZoneId() {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
  } catch {
    return "";
  }
}

export function formatTimeShort(ms) {
  const d = new Date(ms);
  const h = d.getHours();
  const m = d.getMinutes();
  const h12 = h % 12 || 12;
  const ap = h < 12 ? "AM" : "PM";
  return m === 0 ? `${h12} ${ap}` : `${h12}:${String(m).padStart(2, "0")} ${ap}`;
}

export function formatHourMinute(ms) {
  const d = new Date(ms);
  const h = d.getHours();
  const m = d.getMinutes();
  const h12 = h % 12 || 12;
  return `${h12}:${String(m).padStart(2, "0")}`;
}

// ---- Repeating Band classification & local cadence wording ----

/**
 * Returns true if `cron` has at least one firing strictly after `nowMs` inside
 * `[dayStartMs, dayEndMs)`. O(1) `nextAfter` call — never truncated by
 * `EXPAND_CAP`, even for an every-minute schedule over a full month (S6).
 */
export function dayHasFutureOccurrence(cron, dayStartMs, dayEndMs, nowMs) {
  if (!cron || dayEndMs <= dayStartMs) return false;
  const start = Math.max(dayStartMs, nowMs + 1);
  if (start >= dayEndMs) return false;
  const t = nextAfter(cron, start - 1);
  return t !== null && t < dayEndMs;
}

/**
 * Classifies one schedule ONCE across the visible range `[fromMs, toMs)`.
 * Returns `{ placement: "repeating" | "moment", times, truncated, perDay, maxPerDay }`.
 */
export function classifySchedule(cron, fromMs, toMs, cutoff = REPEAT_DAILY_CUTOFF) {
  if (!cron) return { placement: "moment", times: [], truncated: false, perDay: new Map(), maxPerDay: 0 };
  // Fast path: if a single day can fire > cutoff times and it matches at least
  // one day in range, we still cap expansion cleanly while knowing per-day counts.
  const { times, truncated } = expandRange(cron, fromMs, toMs, EXPAND_CAP);
  const perDay = new Map();
  for (const t of times) {
    const k = localDayKey(t);
    perDay.set(k, (perDay.get(k) ?? 0) + 1);
  }
  let maxPerDay = 0;
  for (const n of perDay.values()) if (n > maxPerDay) maxPerDay = n;
  const placement = truncated || maxPerDay > cutoff ? "repeating" : "moment";
  return { placement, times, truncated, perDay, maxPerDay };
}

/**
 * Turns a UTC cron expression into plain local-time wording derived from its
 * actual local-timezone projections around `refMs`, so UTC weekday/hour shifts
 * across midnight never confuse the viewer. Falls back to `fallbackSaid`.
 */
export function localCadence(expr, fallbackSaid = "", refMs = Date.now()) {
  const cron = typeof expr === "string" ? parseCron(expr) : expr;
  const fallback = fallbackSaid ? fallbackSaid.charAt(0).toUpperCase() + fallbackSaid.slice(1) : (typeof expr === "string" ? expr : "");
  if (!cron) return fallback;

  const minGap = closestMinutes(cron);
  const weekStart = startOfWeek(refMs);
  const weekEnd = addDays(weekStart, 7);
  const { times, truncated } = expandRange(cron, weekStart, weekEnd, 12000);
  if (!times.length) return fallback;

  // Inspect local days and local times of day in this week.
  const byDow = new Map();
  for (const t of times) {
    const d = new Date(t);
    const dow = d.getDay();
    const min = d.getHours() * 60 + d.getMinutes();
    if (!byDow.has(dow)) byDow.set(dow, new Set());
    byDow.get(dow).add(min);
  }
  const dows = [...byDow.keys()].sort((a, b) => a - b);
  const allWeek = dows.length === 7;
  const weekdays = dows.length === 5 && dows.every((d, i) => d === i + 1);
  const weekends = dows.length === 2 && dows[0] === 0 && dows[1] === 6;

  // Only describe weekly/daily patterns when dom & month aren't narrowing to a single date.
  const simpleCalendar = cron.domAny && cron.months.reduce((a, b) => a + b, 0) === 12;

  // Every wording below holds only when each active local day runs at the
  // same local times: a UTC day restriction (or an offset zone) shifted
  // across local midnight leaves days that differ, and those keep the
  // server's own words rather than a local wording that isn't true.
  const firstSet = [...(byDow.get(dows[0]) ?? [])].sort((a, b) => a - b);
  const uniform = dows.every((d) => {
    const s = [...byDow.get(d)].sort((a, b) => a - b);
    return s.length === firstSet.length && s.every((v, i) => v === firstSet[i]);
  });

  if (simpleCalendar && !truncated && uniform) {
    // Sub-hourly regular cadence: every N min (24/7 or bounded daily window)
    if (minGap !== null && minGap < 60 && cron.minuteList.length >= 2) {
      const regular = cron.minuteList.every((m, i) => i === 0 || m - cron.minuteList[i - 1] === minGap) && (60 % minGap === 0);
      if (regular) {
        const every = minGap === 1 ? "Every minute" : `Every ${minGap} min`;
        if (allWeek && firstSet.length === 1440 / minGap) return `${every} · all day`;
        const hrs = [...new Set(firstSet.map((m) => Math.floor(m / 60)))].sort((a, b) => a - b);
        const span = formatHourSpan(hrs);
        const daysLabel = allWeek ? "" : weekdays ? " · Mon–Fri" : weekends ? " · Weekends" : ` · ${dows.map((d) => DOW_SHORT[d]).join(", ")}`;
        return `${every}${span ? ` · ${span}` : ""}${daysLabel}`;
      }
    }
    // Hourly cadence, at the minute it runs locally (an offset zone moves it)
    const localMinutes = new Set(firstSet.map((m) => m % 60));
    if (allWeek && firstSet.length === 24 && localMinutes.size === 1) {
      const m = firstSet[0] % 60;
      return m === 0 ? "Every hour" : `Every hour at :${String(m).padStart(2, "0")}`;
    }
    // 1 or 2 fixed times per active day, uniform across active days
    if (firstSet.length >= 1 && firstSet.length <= 3) {
      const timesText = firstSet.map(formatMinuteOfDay).join(", ");
      if (allWeek) return `Every day at ${timesText}`;
      if (weekdays) return `Weekdays at ${timesText}`;
      if (weekends) return `Weekends at ${timesText}`;
      if (dows.length === 1) return `${DOW_PLURAL[dows[0]]} at ${timesText}`;
      return `${dows.map((d) => DOW_SHORT[d]).join(", ")} at ${timesText}`;
    }
  }
  return fallback;
}

function formatMinuteOfDay(total) {
  const h = Math.floor(total / 60);
  const m = total % 60;
  const h12 = h % 12 || 12;
  const ap = h < 12 ? "AM" : "PM";
  return m === 0 ? `${h12}:00 ${ap}` : `${h12}:${String(m).padStart(2, "0")} ${ap}`;
}

function formatHourSpan(hours) {
  if (!hours.length || hours.length === 24) return "";
  const first = hours[0];
  const last = hours[hours.length - 1];
  const contiguous = last - first + 1 === hours.length;
  const fmt = (h) => `${h % 12 || 12}${h < 12 ? "a" : "p"}`;
  if (contiguous) return `${fmt(first)}–${fmt((last + 1) % 24)}`;
  return `${fmt(first)}–${fmt((last + 1) % 24)} (${hours.length}h)`;
}

// ---- Past run history normalization ----

/**
 * Normalizes app `/runs` entries for one cron trigger (`via === "cron"` and
 * matching `trigger === cronExpr`). Paused-op `blocked` runs are kept distinct
 * from `failed` (`held`) so they are never painted red.
 */
export function normalizeAppRuns(runs, cronExpr, limit = 200) {
  if (!Array.isArray(runs)) return { runs: [], horizonAt: null };
  let oldest = null;
  for (const r of runs) {
    if (typeof r?.createdAt === "number" && (oldest === null || r.createdAt < oldest)) oldest = r.createdAt;
  }
  const horizonAt = runs.length >= limit ? oldest : null;
  const out = [];
  for (const r of runs) {
    if (!r || r.via !== "cron" || r.trigger !== cronExpr) continue;
    const status =
      r.status === "succeeded" ? "ok"
      : r.status === "held" ? "failed"
      : r.status === "blocked" ? "blocked"
      : r.status === "queued" || r.status === "running" ? "running"
      : "unknown";
    const elapsedMs = typeof r.finishedAt === "number" && typeof r.createdAt === "number" ? Math.max(0, r.finishedAt - r.createdAt) : null;
    const elapsed = elapsedMs === null ? "" : elapsedMs < 1000 ? `${elapsedMs}ms` : `${(elapsedMs / 1000).toFixed(1)}s`;
    const detail =
      status === "ok" ? `Succeeded${elapsed ? ` · ${elapsed}` : ""}`
      : status === "failed" ? `Failed${r.error ? ` · ${String(r.error).split("\n")[0]}` : ""}`
      : status === "blocked" ? "Paused / blocked"
      : status === "running" ? "Running"
      : String(r.status ?? "Unknown");
    out.push({
      id: r.id,
      at: r.createdAt,
      status,
      detail,
      error: r.error ?? null,
      attempt: r.attempt ?? 1,
      elapsedMs,
    });
  }
  out.sort((a, b) => b.at - a.at);
  return { runs: out, horizonAt };
}

/**
 * Normalizes agent routine / scheduled record firings from a channel's records.
 * Attributes strictly by `record.scheduleId === schedule.id` (FIN-1099 / S13)
 * so two schedules with identical bodies never cross-attribute.
 */
export function normalizeRoutineFires(records, schedule, agentTitle = "") {
  if (!Array.isArray(records) || !schedule) return { runs: [], horizonAt: null };
  const out = [];
  for (const r of records) {
    if (!r || typeof r.at !== "number") continue;
    if (typeof r.scheduleId !== "number" || r.scheduleId !== schedule.id) continue;
    const chat = r.body?.chat ?? schedule.record?.chat ?? null;
    out.push({
      seq: r.seq,
      at: r.at,
      dueAt: typeof r.dueAt === "number" ? r.dueAt : r.at,
      status: "fired",
      detail: agentTitle ? `Handed to ${agentTitle}` : "Fired",
      chat,
    });
  }
  out.sort((a, b) => b.at - a.at);
  return { runs: out, horizonAt: null };
}

/**
 * Joins normalized routine firings against a chat's `work` channel records
 * (`turn.start` with `cause: { fragment, channel: "tasks", seq }` and the
 * matching poster's `turn.end` `{ turn, outcome, error? }`, S4).
 * Silent turns ending with `outcome: "idle"` count as ordinary success (`ok`);
 * `outcome: "error"` becomes `failed` so it stands out in red.
 */
export function joinRoutineOutcomes(fires, workRecords, agentFragment, channel = "tasks") {
  if (!Array.isArray(fires) || !fires.length || !Array.isArray(workRecords) || !workRecords.length) return fires ?? [];
  // Map cause seq -> { turn, principal } from turn.start
  const startBySeq = new Map();
  const endByKey = new Map();
  for (const rec of workRecords) {
    const b = rec?.body;
    if (!b || typeof b !== "object" || typeof b.turn !== "string") continue;
    const who = rec.principal ?? "";
    if (b.kind === "turn.start" && b.cause?.fragment === agentFragment && b.cause?.channel === channel && typeof b.cause?.seq === "number") {
      startBySeq.set(b.cause.seq, { turn: b.turn, principal: who });
    } else if (b.kind === "turn.end") {
      endByKey.set(`${who}:${b.turn}`, { outcome: b.outcome, error: b.error ?? null });
    }
  }
  return fires.map((f) => {
    const started = startBySeq.get(f.seq);
    if (!started) return f;
    const ended = endByKey.get(`${started.principal}:${started.turn}`);
    if (!ended) return { ...f, status: "running", detail: "Running" };
    if (ended.outcome === "error") {
      const first = ended.error ? String(ended.error).split("\n")[0] : "";
      return { ...f, status: "failed", detail: first ? `Error · ${first}` : "Error", error: ended.error };
    }
    if (ended.outcome === "stopped") {
      return { ...f, status: "stopped", detail: "Stopped" };
    }
    return { ...f, status: "ok", detail: "Finished" };
  });
}

/**
 * Builds 12 two-hour micro-strip cells for one local day of a Repeating Band
 * bar (`"off" | "past-ok" | "future" | "paused" | "failed"`).
 * Truth seam (S5): past hours with zero recorded runs stay `"off"` (never
 * colored from cron projections); future hours use local clock buckets for
 * timestamps strictly after `nowMs`. Red ticks mark recorded failures;
 * paused-op `blocked` runs never turn red.
 */
export function dayMicroCells(cron, runs, dayStartMs, nowMs, paused = false, showFuture = true) {
  const dayEndMs = addDays(dayStartMs, 1);
  const futurePlanned = new Uint8Array(12);
  if (showFuture && dayEndMs > nowMs) {
    const from = Math.max(dayStartMs, nowMs + 1);
    const { times } = expandRange(cron, from, dayEndMs, 1500);
    for (const t of times) {
      const slot = Math.min(11, Math.floor(new Date(t).getHours() / 2));
      futurePlanned[slot] = 1;
    }
  }
  const hadFail = new Uint8Array(12);
  const hadOk = new Uint8Array(12);
  for (const r of runs ?? []) {
    if (r.at < dayStartMs || r.at >= dayEndMs || r.at > nowMs) continue;
    const slot = Math.min(11, Math.floor(new Date(r.at).getHours() / 2));
    if (r.status === "failed") hadFail[slot] = 1;
    else if (r.status === "ok" || r.status === "fired" || r.status === "running" || r.status === "stopped") hadOk[slot] = 1;
  }
  const cells = [];
  for (let s = 0; s < 12; s++) {
    if (hadFail[s]) cells.push("failed");
    else if (hadOk[s]) cells.push("past-ok");
    else if (futurePlanned[s]) cells.push(paused ? "paused" : "future");
    else cells.push("off");
  }
  return cells;
}

/**
 * Groups timed pins that land within `clusterMinutes` of each other into side-by-side
 * lanes, capping visible lanes at `maxLanes` (default 2) and collapsing any extras
 * into an overflow count (`+N`).
 */
export function layoutPins(pins, clusterMinutes = 25, maxLanes = 2) {
  const sorted = [...pins].sort((a, b) => a.at - b.at || (a.isApp ? 1 : 0) - (b.isApp ? 1 : 0) || (a.key < b.key ? -1 : 1));
  const groups = [];
  for (const p of sorted) {
    const last = groups[groups.length - 1];
    if (last && p.at - last[0].at < clusterMinutes * MINUTE_MS) last.push(p);
    else groups.push([p]);
  }
  const visible = [];
  const overflows = [];
  for (const g of groups) {
    const shown = g.slice(0, maxLanes);
    const extra = g.length - shown.length;
    const cols = extra > 0 ? maxLanes : shown.length;
    for (let i = 0; i < shown.length; i++) {
      visible.push({ ...shown[i], lane: i, lanes: cols });
    }
    if (extra > 0) {
      overflows.push({ at: g[0].at, count: extra, hidden: g.slice(maxLanes) });
    }
  }
  return { visible, overflows };
}
