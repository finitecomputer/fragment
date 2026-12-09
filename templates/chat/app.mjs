// The chat template's jobs (docs/chat-records.md, docs/api.md).
//
// 1. `notify_reply` — runs on each record an agent posts to `chat` and pushes
//    the reply's summary to person members not currently viewing this chat.
// 2. `index_chat` — cursor-driven live-chat hybrid search indexer (FIN-1116).
//    Reads authoritative records directly from `this.channels.read("chat")`
//    (never duplicating message bodies into app SQLite), skips `interim: true`
//    agent narration and non-message controls, groups messages into Q+A turns
//    (matching `crates/core/src/session_search.rs`), and upserts bucketed
//    sources (`chat/0000`, `chat/0001`, …; 64 turns or 500 channel records
//    per bucket) into `this.searchIndex`. Coalesced channel triggers plus
//    `installed` and `woke` backfill pre-existing chats and keep busy chats
//    under the hourly breaker.
import { DurableObject } from "cloudflare:workers";

// A push's body: the reply's first characters.
const BODY_CHARS = 120;
// The chat's people one reply is pushed to, at most (a step each: a chat
// is you and your agents, decision 8).
const PEOPLE_MAX = 32;

// ---- live-chat hybrid search indexing constants (FIN-1116) ----

// Index format version; bumping drops disposable index tables and rebuilds from seq 0.
const FORMAT = "chat-index-3";
// Exchanges (Q+A turns) packed into one SearchIndex source (`chat/0000`, …).
export const TURNS_PER_BUCKET = 64;
// Maximum channel sequence span for a single bucket so even 100% max-size (64 KiB)
// interim records stay inside `BUCKET_PAGES_MAX` (16 * 4 MiB = 1,024 max-size records)
// for both bucket flushes and open-tail prefix reads.
export const BUCKET_SPAN_MAX = 500;
// Section text cap strictly under `fragment_proto::search::TEXT_MAX_CHARS` (8,000)
// and 8 KiB bytes.
const SECTION_MAX_CHARS = 7500;
const SECTION_MAX_BYTES = 7500;
// Maximum sections in one SearchIndex source (`fragment_proto::search::SECTIONS_MAX`).
const SECTIONS_MAX = 2000;
// Target byte budget per bucket upsert, safely under `fragment_proto::search::UPSERT_MAX_BYTES` (4 MiB).
const BUCKET_BYTES_MAX = 3 * 1024 * 1024;
// Context breadcrumb cap (`fragment_proto::search::CONTEXT_ITEM_MAX_BYTES`).
const CONTEXT_MAX_BYTES = 256;
// Maximum channel pages scanned per `sync_index` call (stays well under 50 subrequests).
const SCAN_PAGES_MAX = 4;
// Maximum channel pages read to reconstruct one bucket (16 prefix + 4 scan).
const BUCKET_PAGES_MAX = 20;
// Records per channel page read.
const PAGE_LIMIT = 200;
// Dirty buckets flushed per `sync_index` call (bounded subrequest/CPU budget).
const BATCH = 4;
// Steps budget inside one `index_chat` job run (`JOB_STEPS_MAX` = 256).
export const STEPS_MAX = 180;
// Rate-limit / transient-error backoffs per run before handing off to a continuation run.
export const WAITS_MAX = 3;
// Continuation hops chained via `job.call("index_chat", { hop })` (under `HOP_DEPTH_MAX` = 16,
// matching `templates/brain/app.mjs`).
export const HOPS_MAX = 12;
// Coalesced channel-trigger dwell: 10 x 3.5s = 35s (matches cell COALESCE_WINDOW_MS).
const COALESCE_TICKS = 10;
const COALESCE_TICK_MS = 3500;
// Claim lease for a bucket flush in flight.
const CLAIM_MS = 2 * 60 * 1000;
// Speaker display-name refresh TTL (24 hours; cached names stay usable until refreshed).
const SPEAKER_TTL_MS = 24 * 60 * 60 * 1000;
// Backoff bounds on 429 / transient errors.
const WAIT_DEFAULT_MS = 60 * 1000;
const WAIT_MIN_MS = 1000;
const WAIT_MAX_MS = 10 * 60 * 1000;
// Single-turn filler words skipped when alone (`crates/core/src/session_search.rs`).
const FILLER = new Set([
  "ok", "okay", "k", "kk", "yes", "yep", "yeah", "yup", "no", "nope", "nah",
  "sure", "thanks", "thank you", "thx", "ty", "got it", "sounds good",
  "looks good", "lgtm", "nice", "great", "cool", "perfect", "awesome",
  "good", "done", "continue", "go ahead", "go on", "proceed", "carry on",
]);

const NOTHING_DONE = { indexed: 0, unchanged: 0, skipped: 0, full: 0, stale: 0 };

const encoder = new TextEncoder();

function clipBytes(s, maxBytes, maxChars = maxBytes) {
  let out = "";
  let usedBytes = 0;
  let usedChars = 0;
  for (const ch of s) {
    const n = encoder.encode(ch).length;
    if (usedBytes + n > maxBytes || usedChars + 1 > maxChars) break;
    out += ch;
    usedBytes += n;
    usedChars++;
  }
  return out;
}

function cleanText(s) {
  return String(s ?? "").replace(/\r\n?/g, "\n").replace(/\u0000/g, "").trim();
}

function isFiller(text) {
  // Unicode-aware punctuation/symbol trim so non-ASCII questions (e.g. CJK) are never dropped.
  const norm = cleanText(text).toLowerCase().replace(/^[\p{P}\p{S}\s]+|[\p{P}\p{S}\s]+$/gu, "");
  return norm.length === 0 || FILLER.has(norm);
}

function shortName(s, max = 64) {
  return clipBytes(cleanText(s).replace(/\s+/g, " "), max, max);
}

function waitFor(retryAfterMs) {
  const n = Number(retryAfterMs);
  if (!Number.isFinite(n) || n <= 0) return WAIT_DEFAULT_MS;
  return Math.max(WAIT_MIN_MS, Math.min(WAIT_MAX_MS, Math.ceil(n)));
}

async function sha256Hex(text) {
  const buf = await crypto.subtle.digest("SHA-256", encoder.encode(text));
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

// ---- push notification helpers (exact match to origin/master) ----

/// The reply's text as a notification shows it: one line, its first
/// characters; a reply with no words says what it carries.
function summary(body) {
  const text = typeof body.text === "string" ? body.text.replace(/\s+/g, " ").trim() : "";
  if (text) return [...text].length > BODY_CHARS ? `${[...text].slice(0, BODY_CHARS - 1).join("")}…` : text;
  const files = Array.isArray(body.attachments) ? body.attachments : [];
  if (files.some((f) => typeof f?.type === "string" && f.type.startsWith("audio/"))) return "Sent a voice memo";
  return files.length === 1 ? "Sent a file" : files.length ? `Sent ${files.length} files` : "Replied";
}

/// An agent's reply, as docs/chat-records.md shapes it: `{text, turn,
/// attachments?}` (any other `kind` on `chat` is a page's own).
function isReply(body) {
  return !!body && typeof body === "object" && !Array.isArray(body) && typeof body.turn === "string" && (body.kind === undefined || body.kind === "message");
}

// ---- pure message extraction & Q+A turn grouping (exported for unit tests) ----

/// Extracts indexable content from a `chat` channel record, or `null` when
/// the record is interim agent narration, a non-message control (`stop`,
/// `steer`, prompt answers, history card), or empty.
export function extractMessage(record) {
  if (!record || typeof record !== "object") return null;
  const seq = Number(record.seq);
  if (!Number.isSafeInteger(seq) || seq < 1) return null;
  const body = record.body;
  let text = "";
  let attachments = [];
  let turn = null;
  if (typeof body === "string") {
    text = cleanText(body);
  } else if (body && typeof body === "object") {
    if (typeof body.kind === "string" && body.kind !== "message") return null;
    if (body.interim === true) return null;
    if (typeof body.text === "string") text = cleanText(body.text);
    if (Array.isArray(body.attachments)) {
      attachments = body.attachments
        .map((a) => (a && typeof a.name === "string" ? shortName(a.name, 128) : ""))
        .filter(Boolean);
    }
    if (typeof body.turn === "string" && body.turn.trim()) turn = body.turn.trim();
  } else {
    return null;
  }
  const attLine = attachments.length ? `[Attachments: ${attachments.join(", ")}]` : "";
  const combined = text && attLine ? `${text}\n${attLine}` : text || attLine;
  if (!combined) return null;
  return {
    seq,
    at: Number.isFinite(Number(record.at)) ? Number(record.at) : 0,
    principal: typeof record.principal === "string" ? record.principal : "",
    author: typeof record.author === "string" ? record.author : null,
    turn,
    text: combined,
  };
}

/// Derives authoritative speaker role from platform-stamped `author` first,
/// falling back to body `turn` only for unstamped legacy records.
export function roleOfRecord(msg) {
  if (msg.author === "code" || msg.author === "platform") return "app";
  if (msg.author === "agent") return "agent";
  if (msg.author === "person") return "person";
  if (msg.turn !== null) return "agent";
  return "person";
}

/// Groups ordered messages (`{ seq, at, principal, role, speaker, text }`)
/// into Q+A turns matching `crates/core/src/session_search.rs`:
/// - Each human message burst starts a new turn; subsequent agent/app replies
///   attach to that turn.
/// - Standalone filler human messages ("ok", "thanks", ...) act as turn
///   boundaries and are dropped when unanswered, without collapsing flanking
///   real questions into one exchange.
/// - Leading agent/app messages before any human message form their own turn.
export function groupTurns(messages) {
  const ordered = [...messages].sort((a, b) => a.seq - b.seq);
  const humanPrincipals = new Set(ordered.filter((m) => m.role === "person" && m.principal).map((m) => m.principal));
  const multiPerson = humanPrincipals.size > 1;
  const raw = [];
  let cur = null;

  for (const m of ordered) {
    const isHuman = m.role === "person";
    if (isHuman) {
      const fillerMsg = isFiller(m.text);
      const curOnlyFiller = cur && !cur.hasReply && isFiller(cur.rawHumanTexts.join(" "));
      if (!cur || cur.hasReply || fillerMsg || curOnlyFiller) {
        cur = { from: m.seq, to: m.seq, at: m.at, hasReply: false, lines: [], rawHumanTexts: [] };
        raw.push(cur);
      }
      cur.to = m.seq;
      cur.at = Math.max(cur.at, m.at);
      cur.rawHumanTexts.push(m.text);
      const label = multiPerson ? `${m.speaker || "Person"}: ` : "User: ";
      cur.lines.push(`${label}${m.text}`);
    } else {
      if (!cur) {
        cur = { from: m.seq, to: m.seq, at: m.at, hasReply: true, lines: [], rawHumanTexts: [] };
        raw.push(cur);
      }
      cur.hasReply = true;
      cur.to = m.seq;
      cur.at = Math.max(cur.at, m.at);
      const who = m.role === "app" ? "App" : (m.speaker || "Agent");
      cur.lines.push(`${who}: ${m.text}`);
    }
  }

  const kept = raw.filter((t) => {
    if (t.hasReply) return true;
    const joined = t.rawHumanTexts.join(" ");
    return !isFiller(joined);
  });
  const finalTurns = kept.length > 0 ? kept : raw.slice(-1);
  return finalTurns.map((t, i) => ({
    index: i,
    from: t.from,
    to: t.to,
    at: t.at,
    text: t.lines.join("\n\n"),
    heading: shortName(t.lines[0]?.replace(/^[^:]+:\s*/, "") ?? "", 120),
  }));
}

function estimateTurnBudget(turn) {
  const full = cleanText(turn.text);
  if (!full) return { sections: 0, bytes: 0 };
  const bytes = encoder.encode(full).length;
  const chars = [...full].length;
  const sections = Math.max(1, Math.ceil(bytes / SECTION_MAX_BYTES), Math.ceil(chars / SECTION_MAX_CHARS));
  // Count JSON-escaped byte length so quote/backslash-heavy text stays strictly
  // under `UPSERT_MAX_BYTES` (4 MiB), plus ~512 B envelope/metadata per section.
  const jsonBytes = encoder.encode(JSON.stringify(full)).length;
  return { sections, bytes: jsonBytes + sections * 512 };
}

function sectionsOfTurn(turn, globalIndex, remainingBudget) {
  const full = cleanText(turn.text);
  if (!full || remainingBudget <= 0) return [];
  const iso = turn.at > 0 ? new Date(turn.at).toISOString() : undefined;
  const ctx = turn.heading ? [clipBytes(turn.heading, CONTEXT_MAX_BYTES, CONTEXT_MAX_BYTES)] : [];
  if (encoder.encode(full).length <= SECTION_MAX_BYTES && [...full].length <= SECTION_MAX_CHARS) {
    return [{
      id: `t${globalIndex}`,
      heading: turn.heading || undefined,
      context: ctx,
      text: full,
      at: iso,
    }];
  }
  const out = [];
  let rest = full;
  let part = 0;
  while (rest.length > 0 && out.length < remainingBudget) {
    const piece = clipBytes(rest, SECTION_MAX_BYTES, SECTION_MAX_CHARS);
    if (!piece) break;
    out.push({
      id: part === 0 ? `t${globalIndex}` : `t${globalIndex}p${part}`,
      heading: turn.heading || undefined,
      context: ctx,
      text: piece,
      at: iso,
    });
    rest = rest.slice(piece.length);
    part++;
  }
  return out;
}

/// Builds a `SearchIndex` upsert payload for one bucket (`chat/0000`, …) from
/// that bucket's turns and `turnOffset`, or `null` if the bucket has no text.
export async function buildBucketUpsert(bucket, bucketTurns, title = "Chat", turnOffset = bucket * TURNS_PER_BUCKET) {
  if (!bucketTurns.length) return null;
  const sections = [];
  // Reserve 1 KiB for the outer upsert envelope (`source`, `revision`, `title`, `fields`).
  let usedBytes = 1024;
  for (let i = 0; i < bucketTurns.length && sections.length < SECTIONS_MAX; i++) {
    const budget = SECTIONS_MAX - sections.length;
    for (const sec of sectionsOfTurn(bucketTurns[i], turnOffset + i, budget)) {
      const secBytes = encoder.encode(JSON.stringify(sec)).length + 1;
      if (sections.length > 0 && usedBytes + secBytes > BUCKET_BYTES_MAX) break;
      sections.push(sec);
      usedBytes += secBytes;
    }
    if (usedBytes >= BUCKET_BYTES_MAX) break;
  }
  if (!sections.length) return null;
  const source = `chat/${String(bucket).padStart(4, "0")}`;
  const hash = (await sha256Hex(JSON.stringify(sections))).slice(0, 24);
  return {
    source,
    revision: `${FORMAT}:${hash}`,
    title: clipBytes(cleanText(title || "Chat"), 512, 512) || "Chat",
    fields: { kind: "chat" },
    sections,
  };
}

function displayName(who, role) {
  if (typeof who?.title === "string" && who.title.trim()) return shortName(who.title, 64);
  if (typeof who?.name === "string" && who.name.trim()) {
    const n = shortName(who.name, 64);
    return role === "agent" ? n.charAt(0).toUpperCase() + n.slice(1) : n;
  }
  if (typeof who?.email === "string" && who.email.includes("@")) return shortName(who.email.split("@")[0], 64);
  return role === "agent" ? "Agent" : "Person";
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const sql = ctx.storage.sql;
    sql.exec("CREATE TABLE IF NOT EXISTS chat_state (k TEXT PRIMARY KEY, v TEXT NOT NULL)");
    if (this.#get("format") !== FORMAT) {
      ctx.storage.transactionSync(() => {
        const hasBuckets = sql
          .exec("SELECT 1 AS ok FROM sqlite_master WHERE type = 'table' AND name = 'chat_buckets'")
          .toArray().length > 0;
        if (hasBuckets) {
          const oldMax = sql.exec("SELECT MAX(bucket) AS m FROM chat_buckets").toArray()[0]?.m;
          if (oldMax !== null && oldMax !== undefined) {
            const prevStale = this.#get("stale_max");
            const nextStale = prevStale !== null ? Math.max(Number(prevStale), Number(oldMax)) : Number(oldMax);
            this.#set("stale_max", String(nextStale));
            this.#bump("rebuild_gen");
          }
        }
        sql.exec("DROP TABLE IF EXISTS chat_messages");
        sql.exec("DROP TABLE IF EXISTS chat_dirty");
        sql.exec("DROP TABLE IF EXISTS chat_buckets");
        sql.exec("DROP TABLE IF EXISTS chat_speakers");
        this.#set("format", FORMAT);
        this.#set("full", "1");
      });
    }
    sql.exec(`CREATE TABLE IF NOT EXISTS chat_speakers (
      principal TEXT PRIMARY KEY, name TEXT NOT NULL, at INTEGER NOT NULL)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS chat_buckets (
      bucket INTEGER PRIMARY KEY,
      start_seq INTEGER NOT NULL,
      last_seq INTEGER NOT NULL,
      end_seq INTEGER,
      turn_offset INTEGER NOT NULL,
      turn_count INTEGER NOT NULL,
      dirty_gen INTEGER,
      claimed INTEGER,
      by TEXT,
      skipped TEXT)`);
  }

  #get(k) {
    return this.ctx.storage.sql.exec("SELECT v FROM chat_state WHERE k = ?", k).toArray()[0]?.v ?? null;
  }

  #set(k, v) {
    this.ctx.storage.sql.exec("INSERT INTO chat_state (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v", k, String(v));
  }

  #unset(k) {
    this.ctx.storage.sql.exec("DELETE FROM chat_state WHERE k = ?", k);
  }

  #bump(k) {
    const n = Number(this.#get(k) ?? 0) + 1;
    this.#set(k, n);
    return n;
  }

  #pending() {
    return (
      this.ctx.storage.sql
        .exec("SELECT COUNT(*) AS n FROM chat_buckets WHERE dirty_gen IS NOT NULL AND skipped IS NULL")
        .one().n +
      (this.#get("full") !== null ? 1 : 0) +
      (this.#get("stale_max") !== null ? 1 : 0)
    );
  }

  #speakerName(principal, role) {
    if (role === "app") return "App";
    if (!principal) return role === "agent" ? "Agent" : "Person";
    const row = this.ctx.storage.sql
      .exec("SELECT name FROM chat_speakers WHERE principal = ?", principal)
      .toArray()[0];
    // Keep using a cached name even past TTL so old lines in an open bucket
    // never flap back to "Agent"/"Person" and churn embeddings; TTL only
    // decides when `#missingSpeakers` asks for a refresh.
    if (row?.name) return row.name;
    return role === "agent" ? "Agent" : "Person";
  }

  #missingSpeakers(msgs) {
    const now = Date.now();
    const seen = new Set();
    const missing = [];
    for (const m of msgs) {
      const role = roleOfRecord(m);
      if (role === "app" || !m.principal || seen.has(m.principal)) continue;
      seen.add(m.principal);
      const row = this.ctx.storage.sql
        .exec("SELECT at FROM chat_speakers WHERE principal = ?", m.principal)
        .toArray()[0];
      if (!row || now - row.at > SPEAKER_TTL_MS) missing.push(m.principal);
    }
    return missing;
  }

  #enrich(rawRecords) {
    const out = [];
    for (const r of rawRecords) {
      const m = extractMessage(r);
      if (!m) continue;
      const role = roleOfRecord(m);
      out.push({
        seq: m.seq,
        at: m.at,
        principal: m.principal,
        role,
        speaker: this.#speakerName(m.principal, role),
        text: m.text,
      });
    }
    return out;
  }

  async #readChannelRange(afterSeq, endSeq, maxPages) {
    let cursor = Math.max(0, afterSeq);
    const records = [];
    let more = false;
    for (let p = 0; p < maxPages; p++) {
      const page = await this.channels.read("chat", { after: cursor, limit: PAGE_LIMIT });
      const batch = Array.isArray(page?.records) ? page.records : [];
      for (const r of batch) {
        if (endSeq !== null && r.seq > endSeq) {
          return { records, lastSeq: endSeq, more: false };
        }
        records.push(r);
      }
      const next = Number.isFinite(Number(page?.next)) ? Number(page.next) : cursor;
      more = page?.more === true;
      if (!batch.length || next <= cursor) {
        more = false;
        break;
      }
      cursor = next;
      if (endSeq !== null && cursor >= endSeq) {
        more = false;
        break;
      }
      if (!more) break;
    }
    return { records, lastSeq: cursor, more };
  }

  async notify_reply({ record } = {}, job) {
    // its trigger's runs alone (as the chat itself): a member who calls it pushes nothing
    if (job.via !== "channel") return { pushed: 0, why: "only the chat's trigger pushes" };
    if (!isReply(record?.body)) return { pushed: 0, why: "not a reply" };
    // the agent's words before a tool call, said while it works: its
    // answer, a question or the words before a card are pushed, not these
    if (record.body.interim === true) return { pushed: 0, why: "an interim reply" };
    const members = await job.members();
    // the trigger takes only an agent's records; asked again of who it is now
    if (members.find((m) => m.principal === record.principal)?.kind !== "agent") return { pushed: 0, why: "not an agent's" };
    const looking = new Set((await job.presence()).filter((p) => p.data?.looking === true).map((p) => p.principal));
    const people = members.filter((m) => m.kind === "person" && !looking.has(m.principal)).slice(0, PEOPLE_MAX);
    if (!people.length) return { pushed: 0, why: "no one away to tell" };
    // the agent as every page shows it: its agent fragment's title and
    // picture (docs/api.md, "An agent's name and picture"), else its label
    const who = (await job.people([record.principal]))?.[record.principal] ?? {};
    const name = typeof who.title === "string" && who.title ? who.title : typeof who.name === "string" && who.name ? who.name.charAt(0).toUpperCase() + who.name.slice(1) : "Your agent";
    const payload = {
      title: name,
      body: summary(record.body),
      tag: job.fragment,
      url: "./",
      ...(typeof who.picture === "string" && who.picture ? { icon: who.picture } : {}),
    };
    let pushed = 0;
    // bounded: at most PEOPLE_MAX, one step each
    for (const person of people) pushed += (await job.push(person.principal, payload)).queued;
    return { pushed, to: people.length };
  }

  // ---- live-chat hybrid search indexing (FIN-1116) ----

  /// Advances the durable channel cursor from `this.channels.read("chat")` and
  /// flushes up to `BATCH` dirty buckets to `this.searchIndex`. Holds only
  /// compact bucket boundaries in app SQLite (never raw message bodies).
  async sync_index({ full = false, speakers = null } = {}, call) {
    // Internal indexer helper driven by `index_chat`; direct non-job calls
    // cannot resolve speaker names via `job.members()`/`job.people()` and must
    // neither update `chat_speakers` nor advance `cursor_seq` with unresolved names.
    if (call?.via !== "job") {
      return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: 0, more: false, why: "run index_chat job to sync" };
    }
    const sql = this.ctx.storage.sql;
    if (speakers && typeof speakers === "object") {
      const now = Date.now();
      this.ctx.storage.transactionSync(() => {
        for (const [principal, rawName] of Object.entries(speakers)) {
          if (typeof principal !== "string" || !principal || typeof rawName !== "string") continue;
          const name = shortName(rawName, 64);
          if (!name) continue;
          sql.exec(
            "INSERT INTO chat_speakers (principal, name, at) VALUES (?, ?, ?) ON CONFLICT (principal) DO UPDATE SET name = excluded.name, at = excluded.at",
            principal, name, now,
          );
        }
      });
    }

    if (full === true) this.#set("full", "1");

    const until = Number(this.#get("waiting") ?? 0);
    if (until > Date.now()) {
      return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: until - Date.now(), more: false };
    }
    if (until) this.#unset("waiting");

    if (this.#get("full") !== null) {
      this.ctx.storage.transactionSync(() => {
        const oldMax = sql.exec("SELECT MAX(bucket) AS m FROM chat_buckets").toArray()[0]?.m;
        if (oldMax !== null && oldMax !== undefined) {
          const prevStale = this.#get("stale_max");
          const nextStale = prevStale !== null ? Math.max(Number(prevStale), Number(oldMax)) : Number(oldMax);
          this.#set("stale_max", String(nextStale));
          this.#bump("rebuild_gen");
        }
        sql.exec("DELETE FROM chat_buckets");
        this.#set("cursor_seq", "0");
        this.#unset("full");
      });
    }

    // Phase A: scan new authoritative records from `chat` channel past `cursor_seq`.
    const cursorSeq = Number(this.#get("cursor_seq") ?? 0);
    const scan = await this.#readChannelRange(cursorSeq, null, SCAN_PAGES_MAX);
    const newExtracted = scan.records.map(extractMessage).filter(Boolean);

    if (newExtracted.length > 0 && speakers === null) {
      const missing = this.#missingSpeakers(newExtracted);
      if (missing.length > 0) {
        return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: 0, more: true, need_speakers: missing.slice(0, 50) };
      }
    }

    if (newExtracted.length > 0) {
      const tail = sql
        .exec("SELECT bucket, start_seq, last_seq, end_seq, turn_offset, turn_count FROM chat_buckets ORDER BY bucket DESC LIMIT 1")
        .toArray()[0];

      // Close the open tail bucket early only when a long non-message gap
      // (`>= BUCKET_SPAN_MAX`) separates it from the new message (or a single-turn
      // tail would stretch past `BUCKET_SPAN_MAX`). Otherwise merge the tail's
      // existing range `[start_seq..last_seq]` with `scan.records` so an in-flight
      // Q+A pair across a scan boundary stays intact in one turn/bucket.
      let closeTailFirst = false;
      if (tail && tail.end_seq === null) {
        const gapFromLast = newExtracted[0].seq - tail.last_seq;
        const spanFromStart = newExtracted[0].seq - tail.start_seq;
        if (gapFromLast >= BUCKET_SPAN_MAX || (tail.turn_count <= 1 && spanFromStart >= BUCKET_SPAN_MAX)) {
          closeTailFirst = true;
        }
      }

      let bucket = tail && tail.end_seq === null && !closeTailFirst ? tail.bucket : tail ? tail.bucket + 1 : 0;
      let startSeq = tail && tail.end_seq === null && !closeTailFirst ? tail.start_seq : newExtracted[0].seq;
      let turnOffset = tail && tail.end_seq === null && !closeTailFirst
        ? tail.turn_offset
        : tail ? tail.turn_offset + tail.turn_count : 0;

      let windowRecords = scan.records;
      if (tail && tail.end_seq === null && !closeTailFirst && tail.start_seq <= cursorSeq) {
        // Read through `cursorSeq` (not just `tail.last_seq`) so an unanswered
        // filler message between `last_seq` and `cursorSeq` stays in Phase A's
        // window when its answer arrives in the next scan; bounded because an
        // open tail always has `cursorSeq - tail.start_seq < 2 * BUCKET_SPAN_MAX`.
        const prefix = await this.#readChannelRange(tail.start_seq - 1, cursorSeq, BUCKET_PAGES_MAX);
        windowRecords = [...prefix.records, ...scan.records];
      }
      const turns = groupTurns(this.#enrich(windowRecords));

      let raced = false;
      this.ctx.storage.transactionSync(() => {
        // Compare-and-set `cursor_seq` so concurrent runs draining the same
        // backlog never write overlapping buckets or invert `start_seq > end_seq`.
        if (Number(this.#get("cursor_seq") ?? 0) !== cursorSeq) {
          raced = true;
          return;
        }
        const gen = this.#bump("gen");
        if (closeTailFirst && tail) {
          // Close at the last indexed message (never `cursorSeq`) and leave an
          // already-clean tail clean so closing never churns SearchIndex.
          sql.exec(
            "UPDATE chat_buckets SET end_seq = last_seq WHERE bucket = ? AND end_seq IS NULL",
            tail.bucket,
          );
        }
        let idx = 0;
        while (idx < turns.length) {
          const slice = [];
          let sliceSections = 0;
          let sliceBytes = 0;
          const bStart = idx === 0 ? startSeq : turns[idx].from;
          while (idx < turns.length && slice.length < TURNS_PER_BUCKET) {
            const nextTurn = turns[idx];
            const est = estimateTurnBudget(nextTurn);
            if (
              slice.length > 0 &&
              (nextTurn.to - bStart >= BUCKET_SPAN_MAX ||
                sliceSections + est.sections > SECTIONS_MAX ||
                sliceBytes + est.bytes > BUCKET_BYTES_MAX)
            ) {
              break;
            }
            slice.push(nextTurn);
            sliceSections += est.sections;
            sliceBytes += est.bytes;
            idx++;
          }
          const bLast = slice[slice.length - 1].to;
          const spanFull = bLast - bStart >= BUCKET_SPAN_MAX;
          const budgetFull = sliceSections >= SECTIONS_MAX || sliceBytes >= BUCKET_BYTES_MAX;
          const isClosed = idx < turns.length || spanFull || budgetFull;
          const bEnd = isClosed ? bLast : null;
          sql.exec(
            `INSERT INTO chat_buckets (bucket, start_seq, last_seq, end_seq, turn_offset, turn_count, dirty_gen, claimed, by, skipped)
             VALUES (?, ?, ?, ?, ?, ?, ?, NULL, NULL, NULL)
             ON CONFLICT (bucket) DO UPDATE SET
               start_seq = excluded.start_seq, last_seq = excluded.last_seq, end_seq = excluded.end_seq,
               turn_offset = excluded.turn_offset, turn_count = excluded.turn_count,
               dirty_gen = excluded.dirty_gen, skipped = NULL`,
            bucket, bStart, bLast, bEnd, turnOffset, slice.length, gen,
          );
          bucket++;
          turnOffset += slice.length;
        }
        this.#set("cursor_seq", String(scan.lastSeq));
      });
      if (raced) {
        return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: 0, more: true };
      }
    } else if (scan.lastSeq > cursorSeq) {
      let raced = false;
      this.ctx.storage.transactionSync(() => {
        if (Number(this.#get("cursor_seq") ?? 0) !== cursorSeq) {
          raced = true;
          return;
        }
        // Close an open tail bucket at its last indexed message once a long
        // interim/control gap passes `BUCKET_SPAN_MAX`, keeping clean tails clean.
        const tail = sql
          .exec("SELECT bucket, last_seq, end_seq FROM chat_buckets ORDER BY bucket DESC LIMIT 1")
          .toArray()[0];
        if (tail && tail.end_seq === null && scan.lastSeq - tail.last_seq >= BUCKET_SPAN_MAX) {
          sql.exec(
            "UPDATE chat_buckets SET end_seq = last_seq WHERE bucket = ? AND end_seq IS NULL",
            tail.bucket,
          );
        }
        this.#set("cursor_seq", String(scan.lastSeq));
      });
      if (raced) {
        return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: 0, more: true };
      }
    }

    // Phase B: claim and flush up to `BATCH` dirty buckets.
    const now = Date.now();
    const by = crypto.randomUUID();
    const rows = sql.exec(
      `UPDATE chat_buckets SET claimed = ?, by = ? WHERE bucket IN
         (SELECT bucket FROM chat_buckets
           WHERE dirty_gen IS NOT NULL AND skipped IS NULL AND (claimed IS NULL OR claimed < ?)
           ORDER BY bucket LIMIT ?)
       RETURNING bucket, start_seq, last_seq, end_seq, turn_offset, dirty_gen`,
      now, by, now - CLAIM_MS, BATCH,
    ).toArray();
    if (!rows.length) {
      let prune = { more: false, wait: 0 };
      if (!scan.more && this.#get("stale_max") !== null) {
        prune = await this.#pruneStaleSources();
      }
      return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: prune.wait, more: scan.more || prune.more };
    }

    const done = { ...NOTHING_DONE };
    try {
      for (const row of rows) {
        const rangeEnd = row.end_seq !== null ? row.end_seq : row.last_seq;
        const page = await this.#readChannelRange(row.start_seq - 1, rangeEnd, BUCKET_PAGES_MAX);
        if (page.more && page.lastSeq < rangeEnd) {
          // Terminal skip instead of infinite release-retry spin.
          sql.exec(
            "UPDATE chat_buckets SET dirty_gen = NULL, claimed = NULL, by = NULL, skipped = ? WHERE bucket = ? AND by = ?",
            "bucket span exceeded read limit", row.bucket, by,
          );
          done.skipped++;
          continue;
        }
        const turns = groupTurns(this.#enrich(page.records)).slice(0, TURNS_PER_BUCKET);
        const upsert = await buildBucketUpsert(row.bucket, turns, "Chat", row.turn_offset);
        let outcome = "skipped";
        let skipReason = null;
        if (upsert) {
          try {
            const wrote = await this.searchIndex.upsert({ ...upsert, fence: row.dirty_gen });
            if (wrote.cleared) this.#set("full", "1");
            outcome = wrote.written === false ? "unchanged" : "indexed";
          } catch (e) {
            if (e.cleared) this.#set("full", "1");
            if (e.code === "storage_full") {
              outcome = "full";
            } else if (e.code === "conflict" && e.fence != null) {
              outcome = "stale";
            } else if (e.code === "rate_limited") {
              sql.exec("UPDATE chat_buckets SET claimed = NULL, by = NULL WHERE by = ?", by);
              const wait = waitFor(e.retry_after_ms);
              this.#set("waiting", String(Date.now() + wait));
              return { ...done, claimed: rows.length, pending: this.#pending(), wait, more: scan.more };
            } else if (e.status === 400 || e.status === 413 || e.status === 422) {
              // Permanent payload rejection: skip this bucket so it never head-of-line blocks later buckets.
              outcome = "skipped";
              skipReason = clipBytes(String(e.message || `status ${e.status}`), 256, 256);
            } else {
              // Transient 5xx, spend refusal (402/403), or upstream error: back off cleanly instead of tripping AUTO_PAUSE_HELD.
              sql.exec("UPDATE chat_buckets SET claimed = NULL, by = NULL WHERE by = ?", by);
              this.#set("waiting", String(Date.now() + WAIT_DEFAULT_MS));
              return { ...done, claimed: rows.length, pending: this.#pending(), wait: WAIT_DEFAULT_MS, more: scan.more, error: String(e.message || e) };
            }
          }
        }
        done[outcome]++;
        this.ctx.storage.transactionSync(() => {
          const cur = sql.exec("SELECT dirty_gen, by FROM chat_buckets WHERE bucket = ?", row.bucket).toArray()[0];
          if (cur?.by !== by) return;
          if (skipReason !== null) {
            sql.exec("UPDATE chat_buckets SET dirty_gen = NULL, claimed = NULL, by = NULL, skipped = ? WHERE bucket = ?", skipReason, row.bucket);
          } else if (cur.dirty_gen === row.dirty_gen) {
            sql.exec("UPDATE chat_buckets SET dirty_gen = NULL, claimed = NULL, by = NULL WHERE bucket = ?", row.bucket);
          } else {
            sql.exec("UPDATE chat_buckets SET claimed = NULL, by = NULL WHERE bucket = ?", row.bucket);
          }
        });
      }
    } catch (e) {
      sql.exec("UPDATE chat_buckets SET claimed = NULL, by = NULL WHERE by = ?", by);
      this.#set("waiting", String(Date.now() + WAIT_DEFAULT_MS));
      return { ...done, claimed: rows.length, pending: this.#pending(), wait: WAIT_DEFAULT_MS, more: scan.more, error: String(e.message || e) };
    }
    let prune = { more: false, wait: 0 };
    if (!scan.more && this.#get("stale_max") !== null) {
      prune = await this.#pruneStaleSources();
    }
    return { ...done, claimed: rows.length, pending: this.#pending(), wait: prune.wait, more: scan.more || prune.more };
  }

  /// Deletes leftover `chat/XXXX` sources past the current max bucket after a
  /// `{ full: true }` or format-upgrade rebuild repacks into fewer buckets.
  /// Reserves ONE prune fence before awaiting and re-checks live `MAX(bucket)`
  /// before every delete so an overlapping run creating new buckets can never
  /// have its live sources deleted or tombstoned; CASes `stale_max` against
  /// `rebuild_gen` and propagates transient errors via `wait` backoff.
  async #pruneStaleSources() {
    const raw = this.#get("stale_max");
    if (raw === null) return { more: false, wait: 0 };
    if (typeof this.searchIndex?.delete !== "function") {
      this.#unset("stale_max");
      return { more: false, wait: 0 };
    }
    const sql = this.ctx.storage.sql;
    const rebuildGen = this.#get("rebuild_gen");
    const hi = Number(raw);
    const initialMax = sql.exec("SELECT MAX(bucket) AS m FROM chat_buckets").toArray()[0]?.m;
    const keepThrough = initialMax !== null && initialMax !== undefined ? Number(initialMax) : -1;
    if (!Number.isFinite(hi) || hi <= keepThrough) {
      if (this.#get("rebuild_gen") === rebuildGen && this.#get("stale_max") === raw) {
        this.#unset("stale_max");
      }
      return { more: false, wait: 0 };
    }
    // Allocate a single fence BEFORE any await so any bucket created/flushed
    // by a concurrent run afterwards carries a strictly higher `dirty_gen`
    // and always outranks these deletes.
    const pruneFence = this.#bump("gen");
    const floor = Math.max(keepThrough, hi - BATCH);
    for (let b = hi; b > floor; b--) {
      if (this.#get("rebuild_gen") !== rebuildGen) {
        return { more: true, wait: 0 };
      }
      const liveMax = sql.exec("SELECT MAX(bucket) AS m FROM chat_buckets").toArray()[0]?.m;
      if (liveMax !== null && liveMax !== undefined && b <= Number(liveMax)) {
        if (this.#get("rebuild_gen") === rebuildGen && this.#get("stale_max") === raw) {
          this.#unset("stale_max");
        }
        return { more: false, wait: 0 };
      }
      const source = `chat/${String(b).padStart(4, "0")}`;
      try {
        await this.searchIndex.delete({ source, fence: pruneFence });
      } catch (e) {
        if (e.code === "conflict" && e.fence != null) {
          // Newer writer already superseded this source.
        } else {
          const wait = e.code === "rate_limited" ? waitFor(e.retry_after_ms) : WAIT_DEFAULT_MS;
          if (this.#get("rebuild_gen") === rebuildGen && this.#get("stale_max") === raw) {
            this.#set("stale_max", String(b));
          }
          this.#set("waiting", String(Date.now() + wait));
          return { more: false, wait };
        }
      }
    }
    if (this.#get("rebuild_gen") === rebuildGen && this.#get("stale_max") === raw) {
      if (floor <= keepThrough) {
        this.#unset("stale_max");
        return { more: false, wait: 0 };
      }
      this.#set("stale_max", String(floor));
      return { more: true, wait: 0 };
    }
    return { more: true, wait: 0 };
  }

  /// Triggered on `chat` (coalesced), `installed`, `woke`, continuation (`job`),
  /// or manual `{ full: true }`. Drains authoritative channel records via
  /// `sync_index` into `SearchIndex`, keeping each run bounded by `STEPS_MAX`
  /// and `WAITS_MAX` and chaining a durable continuation (`job.call("index_chat",
  /// { hop })`, up to `HOPS_MAX`) whenever retryable work remains.
  async index_chat({ full = false, hop = 0 } = {}, job) {
    const allowed =
      job.via === "channel" ||
      job.via === "installed" ||
      job.via === "woke" ||
      job.via === "job" ||
      full === true;
    if (!allowed) return { indexed: 0, why: "only channel/installed/woke/job trigger or full reindex" };

    const curHop = job.via === "job" && Number.isSafeInteger(hop) && hop > 0 ? hop : 0;
    let steps = 0;
    let totalIndexed = 0;
    let waits = 0;
    let firstFull = full === true;
    let last = { claimed: 0, pending: 0, wait: 0, more: false };
    let remaining = false;

    const drain = async () => {
      let speakers = null;
      remaining = false;
      while (steps < STEPS_MAX) {
        const input = {};
        if (firstFull) input.full = true;
        if (speakers !== null) input.speakers = speakers;
        const res = await job.call("sync_index", input);
        firstFull = false;
        speakers = null;
        last = res;
        steps++;
        totalIndexed += res.indexed ?? 0;
        if (Array.isArray(res.need_speakers) && res.need_speakers.length > 0) {
          if (steps + 3 >= STEPS_MAX) {
            remaining = true;
            break;
          }
          const members = await job.members();
          steps++;
          const people = (await job.people(res.need_speakers)) ?? {};
          steps++;
          const resolved = {};
          for (const p of res.need_speakers) {
            const kind = members.find((m) => m.principal === p)?.kind;
            const role = kind === "agent" ? "agent" : "person";
            resolved[p] = displayName(people[p] ?? {}, role);
          }
          speakers = resolved;
          continue;
        }
        if (res.wait > 0) {
          if (waits >= WAITS_MAX || steps >= STEPS_MAX) {
            remaining = true;
            break;
          }
          await job.sleep(res.wait);
          steps++;
          waits++;
          continue;
        }
        if (!res.more && (res.pending ?? 0) === 0) {
          remaining = false;
          break;
        }
        const progressed = (res.indexed ?? 0) + (res.unchanged ?? 0) + (res.skipped ?? 0) + (res.full ?? 0) + (res.stale ?? 0) > 0;
        if (res.more || (res.claimed > 0 && progressed)) continue;
        if (waits >= WAITS_MAX || steps >= STEPS_MAX) {
          remaining = true;
          break;
        }
        await job.sleep(CLAIM_MS + 5000);
        steps++;
        waits++;
      }
      if (!remaining && (last.wait > 0 || last.more === true || (last.pending ?? 0) > 0)) {
        remaining = true;
      }
    };

    await drain();

    // Coalesce dwell for channel-triggered runs: stay active for ~35s (matching
    // cell COALESCE_WINDOW_MS) while polling every 3.5s so bursts of interim or
    // back-to-back messages index within <= 3.5s without tripping the 120/hr breaker.
    // Skip dwell when exiting early with remaining work so the continuation starts promptly.
    if (job.via === "channel" && !remaining) {
      for (let t = 0; t < COALESCE_TICKS && steps + 4 < STEPS_MAX; t++) {
        await job.sleep(COALESCE_TICK_MS);
        steps++;
        await drain();
        if (remaining) break;
      }
    }

    let next = false;
    if (remaining) {
      if (curHop < HOPS_MAX) {
        const queued = await job.call("index_chat", { hop: curHop + 1 });
        steps++;
        if (queued?.status === "blocked") {
          throw new Error(`index_chat: continuation blocked at hop ${curHop + 1} (pending=${last.pending ?? 0})`);
        }
        next = true;
      } else {
        throw new Error(
          `index_chat: retryable work remains after ${HOPS_MAX} continuation hops (pending=${last.pending ?? 0}, wait=${last.wait ?? 0})`,
        );
      }
    }

    return { indexed: totalIndexed, steps, waits, pending: last.pending ?? 0, next };
  }
}
