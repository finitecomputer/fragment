// The chat template's code (docs/chat-records.md, "Push"; docs/cloudflare-v1.md,
// decisions 9 and 40; FIN-1116). It runs from the platform's release, like the
// page, on two triggers (fragment.json):
//
// 1. `notify_reply`: each non-interim reply an agent posts on `chat` pushes a
//    notification to chat members who are not looking at it.
// 2. `index_chat`: each indexable message on `chat` is recorded in the chat's
//    SQLite, grouped into speaker-labelled Question + Answer exchanges (skipping
//    interim narration, control records, and standalone filler), and upserted in
//    64-exchange buckets (`chat/0000`, `chat/0001`, …) into this fragment's own
//    `SearchIndex` DO (`this.searchIndex`), so live chats participate in unified
//    hybrid search (`POST /api/search`) for both humans and agents (`for=`).
import { DurableObject } from "cloudflare:workers";

// A push's body: the reply's first characters.
const BODY_CHARS = 120;
// The chat's people one reply is pushed to, at most (a step each: a chat
// is you and your agents, decision 8).
const PEOPLE_MAX = 32;

// Index shape version: bumping this rebuilds every bucket cleanly.
const FORMAT = "chat-index-1";
// Grouped Q+A exchanges per search source (`chat/0000`, `chat/0001`, …).
// Kept small so tail updates only touch the newest bucket and existing turns
// reuse cached embeddings by text hash inside `SearchIndex`.
export const TURNS_PER_BUCKET = 64;
// Maximum characters per section (`fragment_proto::search::TEXT_MAX_CHARS`).
export const TEXT_MAX_CHARS = 8_000;
// Maximum attachment name length in bytes.
const NAME_MAX_BYTES = 64;
// Dirty buckets flushed per `flush_index` call (well inside facet subrequest cap).
const BATCH = 4;
// Maximum job loop steps per `index_chat` run.
const STEPS_MAX = 40;
// A batch's claim on dirty buckets before another batch may reclaim them.
const CLAIM_MS = 2 * 60 * 1000;
// Cached speaker display name TTL so `index_chat` avoids `job.people` on every message.
const SPEAKER_TTL_MS = 10 * 60 * 1000;
// Bounds on a 429 `retry_after_ms` wait from the search service.
const WAIT_DEFAULT_MS = 60 * 1000;
const WAIT_MIN_MS = 1000;
const WAIT_MAX_MS = 10 * 60 * 1000;

const NOTHING_DONE = Object.freeze({ indexed: 0, unchanged: 0, skipped: 0, stale: 0, full: 0 });
const waitFor = (ms) => (Number.isFinite(ms) && ms > 0 ? Math.min(Math.max(Math.ceil(ms), WAIT_MIN_MS), WAIT_MAX_MS) : WAIT_DEFAULT_MS);
const utf8 = new TextEncoder();

// Low-signal standalone acknowledgments dropped when they are the ONLY content
// in an exchange (never dropped when attached to a real question or answer).
const FILLER = new Set([
  "ok", "okay", "k", "kk", "yes", "yep", "yeah", "yup", "no", "nope",
  "thanks", "thank you", "thx", "ty", "cool", "nice", "great", "sure",
  "got it", "sounds good", "makes sense", "sgtm", "lgtm", "ack", "done",
]);
const FILLER_EMOJI = /^[\s👍👌🙏✅🎉💯❤️🔥]+$/u;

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

function cleanText(text) {
  return String(text ?? "").replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g, "");
}

function clipBytes(text, max) {
  if (utf8.encode(text).length <= max) return text;
  let out = "";
  for (const ch of text) {
    if (utf8.encode(out + ch).length > max) break;
    out += ch;
  }
  return out;
}

function shortName(text, max = NAME_MAX_BYTES) {
  const collapsed = String(text ?? "").replace(/[\s\u0000-\u001f\u007f]+/g, " ").trim().replace(/=/g, " ");
  return clipBytes(collapsed, max).trimEnd();
}

/// Whether `text` is pure low-signal filler (e.g. "ok", "thanks", "👍") when
/// standing alone as a single-message turn.
export function isFiller(text) {
  const raw = String(text ?? "").trim();
  if (!raw) return true;
  if (FILLER_EMOJI.test(raw)) return true;
  const norm = raw.toLowerCase().replace(/[.!?,;:…]+$/g, "").replace(/\s+/g, " ").trim();
  return !norm || FILLER.has(norm);
}

/// Extracts indexable message content from a `chat` channel record, or `null`
/// for control records (`stop`, `steer`, prompt answers, etc.), interim agent
/// narration (`interim: true`), or empty records.
export function extractMessage(record) {
  if (!record || typeof record !== "object") return null;
  const seq = Number(record.seq);
  const at = Number(record.at);
  if (!Number.isSafeInteger(seq) || seq < 1 || !Number.isFinite(at) || at < 0) return null;
  const body = record.body;
  let text = "";
  let files = [];
  let turn = null;
  if (typeof body === "string") {
    text = cleanText(body).trim();
  } else if (body && typeof body === "object" && !Array.isArray(body)) {
    if (body.kind !== undefined && body.kind !== "message") return null;
    if (body.interim === true) return null;
    text = cleanText(typeof body.text === "string" ? body.text : "").trim();
    if (Array.isArray(body.attachments)) {
      files = body.attachments
        .map((a) => shortName(typeof a?.name === "string" ? a.name : ""))
        .filter(Boolean);
    }
    if (typeof body.turn === "string" && body.turn) turn = body.turn.slice(0, 128);
  } else {
    return null;
  }
  const parts = [];
  if (text) parts.push(text);
  if (files.length) parts.push(`[${files.join(", ")}]`);
  if (!parts.length) return null;
  return {
    seq,
    at: Math.trunc(at),
    principal: typeof record.principal === "string" ? record.principal : "",
    author: typeof record.author === "string" ? record.author : null,
    text: parts.join(" "),
    turn,
  };
}

/// Cuts a single string to at most `max` Unicode code points, preferring a
/// whitespace boundary past the halfway mark (mirrors `session_search.rs`).
function splitLongLine(line, max = TEXT_MAX_CHARS) {
  const chars = [...line];
  if (chars.length <= max) return [line];
  const out = [];
  let rest = chars;
  while (rest.length > max) {
    const slice = rest.slice(0, max);
    let cutAt = max;
    for (let i = slice.length - 1; i > Math.floor(max / 2); i--) {
      if (/\s/.test(slice[i])) {
        cutAt = i;
        break;
      }
    }
    const piece = rest.slice(0, cutAt).join("").trimEnd();
    if (piece) out.push(piece);
    rest = rest.slice(cutAt);
    while (rest.length && /\s/.test(rest[0])) rest.shift();
  }
  const tail = rest.join("").trim();
  if (tail) out.push(tail);
  return out;
}

/// Groups ordered chat messages into speaker-labelled Question + Answer
/// exchanges:
/// - A person's message starts a new exchange (consecutive messages from the
///   same person before an agent answers stay in that exchange).
/// - An agent's (or app's) reply attaches to the current open exchange.
/// - Standalone 1-message filler turns ("ok", "thanks", "👍") are omitted.
export function groupTurns(messages) {
  const raw = [];
  for (const m of messages) {
    const last = raw[raw.length - 1];
    const isPerson = m.role === "person";
    const lastAllFiller = last && last.onlyPerson && last.messages.every((x) => isFiller(x.text));
    const samePersonBurst = isPerson && last && last.onlyPerson && last.principal === m.principal && !lastAllFiller && !isFiller(m.text);
    const attachReply = !isPerson && last;
    if (samePersonBurst || attachReply) {
      last.messages.push(m);
      if (!isPerson) last.onlyPerson = false;
    } else {
      raw.push({
        principal: m.principal,
        onlyPerson: isPerson,
        messages: [m],
      });
    }
  }
  const kept = raw.filter((t) => !t.messages.every((m) => isFiller(m.text)));
  return kept.map((t, index) => ({
    index,
    at: t.messages[0].at,
    from: t.messages[0].seq,
    to: t.messages[t.messages.length - 1].seq,
    messages: t.messages,
  }));
}

/// Converts a grouped turn into one or more bounded `SearchIndex` sections
/// (`t<n>`, or `t<n>.<k>` when split past `TEXT_MAX_CHARS`).
function sectionsOfTurn(turn) {
  const parts = [];
  let cur = null;
  const flush = () => {
    if (cur) {
      parts.push(cur);
      cur = null;
    }
  };
  for (const m of turn.messages) {
    const line = `${shortName(m.speaker, 64) || (m.role === "agent" ? "Agent" : "Person")}: ${cleanText(m.text).trim()}`;
    const chunks = splitLongLine(line, TEXT_MAX_CHARS);
    for (const chunk of chunks) {
      const len = [...chunk].length;
      if (cur && cur.len + 1 + len <= TEXT_MAX_CHARS) {
        cur.text += `\n${chunk}`;
        cur.to = m.seq;
        cur.len += 1 + len;
      } else {
        flush();
        cur = { from: m.seq, to: m.seq, text: chunk, len };
      }
    }
  }
  flush();
  const atIso = new Date(turn.at).toISOString();
  return parts.map((p, k) => ({
    id: k === 0 ? `t${turn.index}` : `t${turn.index}.${k}`,
    text: p.text,
    at: atIso,
    location: { from: p.from, to: p.to },
  }));
}

async function sha256Hex(text) {
  const digest = await crypto.subtle.digest("SHA-256", utf8.encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/// Builds a `SearchIndex` upsert payload for bucket `bucket` (64 grouped
/// exchanges: `chat/0000`, `chat/0001`, …), or `null` if the bucket has no
/// surviving turns.
export async function buildBucketUpsert(bucket, turns, title = "Chat") {
  const start = bucket * TURNS_PER_BUCKET;
  const slice = turns.slice(start, start + TURNS_PER_BUCKET);
  if (!slice.length) return null;
  const sections = [];
  for (const turn of slice) {
    for (const sec of sectionsOfTurn(turn)) sections.push(sec);
  }
  if (!sections.length) return null;
  const source = `chat/${String(bucket).padStart(4, "0")}`;
  const hash = (await sha256Hex(JSON.stringify(sections))).slice(0, 24);
  return {
    source,
    revision: `${FORMAT}:${hash}`,
    title: clipBytes(cleanText(title || "Chat"), 512) || "Chat",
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
        sql.exec("DROP TABLE IF EXISTS chat_dirty");
        this.#set("format", FORMAT);
        this.#set("full", "1");
      });
    }
    sql.exec(`CREATE TABLE IF NOT EXISTS chat_speakers (
      principal TEXT PRIMARY KEY, role TEXT NOT NULL, name TEXT NOT NULL, at INTEGER NOT NULL)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS chat_messages (
      seq INTEGER PRIMARY KEY, at INTEGER NOT NULL, principal TEXT NOT NULL,
      role TEXT NOT NULL, speaker TEXT NOT NULL, text TEXT NOT NULL, turn_id TEXT)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS chat_dirty (
      bucket INTEGER PRIMARY KEY, gen INTEGER NOT NULL, claimed INTEGER, by TEXT)`);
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
    return this.ctx.storage.sql.exec("SELECT COUNT(*) AS n FROM chat_dirty").one().n + (this.#get("full") !== null ? 1 : 0);
  }

  #markDirty(bucket, gen) {
    this.ctx.storage.sql.exec(
      "INSERT INTO chat_dirty (bucket, gen) VALUES (?, ?) ON CONFLICT (bucket) DO UPDATE SET gen = excluded.gen",
      bucket, gen,
    );
  }

  #allMessages() {
    return this.ctx.storage.sql
      .exec("SELECT seq, at, principal, role, speaker, text, turn_id FROM chat_messages ORDER BY seq ASC")
      .toArray();
  }

  #markAllBuckets() {
    const turns = groupTurns(this.#allMessages());
    const count = Math.ceil(turns.length / TURNS_PER_BUCKET);
    this.ctx.storage.transactionSync(() => {
      const gen = this.#bump("gen");
      for (let b = 0; b < count; b++) this.#markDirty(b, gen);
      this.#unset("full");
    });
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

  /// Cached speaker role and display name, or `{ hit: false }` when missing or stale.
  speaker_cached({ principal }) {
    const row = this.ctx.storage.sql
      .exec("SELECT role, name, at FROM chat_speakers WHERE principal = ?", principal)
      .toArray()[0];
    if (!row || Date.now() - row.at > SPEAKER_TTL_MS) return { hit: false };
    return { hit: true, role: row.role, speaker: row.name };
  }

  /// Persists one indexable message and marks its exchange bucket dirty for
  /// `flush_index`. Synchronous mutation: commits with the ledger row.
  record_message({ seq, at, principal, role, speaker, text, turn = null }) {
    const sql = this.ctx.storage.sql;
    const now = Date.now();
    sql.exec(
      "INSERT INTO chat_speakers (principal, role, name, at) VALUES (?, ?, ?, ?) ON CONFLICT (principal) DO UPDATE SET role = excluded.role, name = excluded.name, at = excluded.at",
      principal, role, speaker, now,
    );
    const existing = sql.exec("SELECT seq FROM chat_messages WHERE seq = ?", seq).toArray()[0];
    if (existing) return { stored: false, pending: this.#pending() };
    sql.exec(
      "INSERT INTO chat_messages (seq, at, principal, role, speaker, text, turn_id) VALUES (?, ?, ?, ?, ?, ?, ?)",
      seq, at, principal, role, speaker, text, turn,
    );
    const turns = groupTurns(this.#allMessages());
    const gen = this.#bump("gen");
    const lastBucket = turns.length > 0 ? Math.floor((turns.length - 1) / TURNS_PER_BUCKET) : -1;
    // Mark the affected bucket (and if a late/out-of-order seq landed earlier, mark from there onward).
    const hitTurn = turns.find((t) => seq >= t.from && seq <= t.to);
    if (hitTurn) {
      const firstBucket = Math.floor(hitTurn.index / TURNS_PER_BUCKET);
      for (let b = firstBucket; b <= lastBucket; b++) this.#markDirty(b, gen);
    }
    return { stored: true, turns: turns.length, pending: this.#pending() };
  }

  /// Flushes up to `BATCH` dirty exchange buckets into `this.searchIndex`.
  /// Handles 429 rate limits (returns `wait`), embedding space changes
  /// (`cleared` marks all buckets dirty), and `storage_full` cleanly.
  async flush_index({ full = false } = {}) {
    const sql = this.ctx.storage.sql;
    if (full === true) this.#set("full", "1");
    const until = Number(this.#get("waiting") ?? 0);
    if (until > Date.now()) return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: until - Date.now() };
    if (until) this.#unset("waiting");
    if (this.#get("full") !== null) this.#markAllBuckets();

    const now = Date.now();
    const by = crypto.randomUUID();
    const rows = sql.exec(
      `UPDATE chat_dirty SET claimed = ?, by = ? WHERE bucket IN
         (SELECT bucket FROM chat_dirty WHERE claimed IS NULL OR claimed < ? ORDER BY bucket LIMIT ?)
       RETURNING bucket, gen`,
      now, by, now - CLAIM_MS, BATCH,
    ).toArray();
    if (!rows.length) return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: 0 };

    const turns = groupTurns(this.#allMessages());
    const done = { ...NOTHING_DONE };
    try {
      for (const row of rows) {
        const upsert = await buildBucketUpsert(row.bucket, turns);
        let outcome = "skipped";
        if (upsert) {
          try {
            const wrote = await this.searchIndex.upsert({ ...upsert, fence: row.gen });
            if (wrote.cleared) this.#set("full", "1");
            outcome = wrote.written === false ? "unchanged" : "indexed";
          } catch (e) {
            if (e.cleared) this.#set("full", "1");
            if (e.code === "storage_full") outcome = "full";
            else if (e.code === "conflict" && e.fence != null) outcome = "stale";
            else throw e;
          }
        }
        done[outcome]++;
        this.ctx.storage.transactionSync(() => {
          const cur = sql.exec("SELECT gen, by FROM chat_dirty WHERE bucket = ?", row.bucket).toArray()[0];
          if (cur?.by !== by) return;
          if (cur.gen === row.gen) sql.exec("DELETE FROM chat_dirty WHERE bucket = ?", row.bucket);
          else sql.exec("UPDATE chat_dirty SET claimed = NULL, by = NULL WHERE bucket = ?", row.bucket);
        });
      }
    } catch (e) {
      sql.exec("UPDATE chat_dirty SET claimed = NULL, by = NULL WHERE by = ?", by);
      if (e.code !== "rate_limited") throw e;
      const wait = waitFor(e.retry_after_ms);
      this.#set("waiting", String(Date.now() + wait));
      return { ...done, claimed: rows.length, pending: this.#pending(), wait };
    }
    return { ...done, claimed: rows.length, pending: this.#pending(), wait: 0 };
  }

  /// Triggered on each `chat` channel record: records indexable messages and
  /// flushes dirty Q+A buckets to this chat's `SearchIndex` DO.
  async index_chat({ record, full = false } = {}, job) {
    if (job.via === "channel") {
      const msg = extractMessage(record);
      if (!msg) return { indexed: 0, why: "skipped" };
      let role = msg.author === "code" ? "app" : null;
      let speaker = msg.author === "code" ? "App" : null;
      if (!role) {
        const cached = msg.principal ? await job.call("speaker_cached", { principal: msg.principal }) : { hit: false };
        if (cached.hit) {
          role = cached.role;
          speaker = cached.speaker;
        } else {
          const members = await job.members();
          const kind = members.find((m) => m.principal === msg.principal)?.kind;
          role = kind === "agent" ? "agent" : "person";
          const who = msg.principal ? (await job.people([msg.principal]))?.[msg.principal] ?? {} : {};
          speaker = displayName(who, role);
        }
      }
      await job.call("record_message", {
        seq: msg.seq,
        at: msg.at,
        principal: msg.principal || "anonymous",
        role,
        speaker,
        text: msg.text,
        turn: msg.turn,
      });
    } else if (full !== true) {
      return { indexed: 0, why: "only channel trigger or full reindex" };
    }

    let steps = 0;
    let totalIndexed = 0;
    let rated = 0;
    let firstFull = full === true;
    while (steps < STEPS_MAX) {
      const res = await job.call("flush_index", firstFull ? { full: true } : {});
      firstFull = false;
      steps++;
      totalIndexed += res.indexed ?? 0;
      if (res.wait > 0) {
        await job.sleep(res.wait);
        steps++;
        rated++;
        continue;
      }
      if (res.claimed > 0) continue;
      if (res.pending === 0) break;
      await job.sleep(CLAIM_MS + 5000);
      steps++;
    }
    return { indexed: totalIndexed, steps, rated };
  }
}
