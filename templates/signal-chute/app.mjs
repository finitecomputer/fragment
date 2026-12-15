// Signal Chute (read-only Signal reader + optional Brain Ingest v1 chute).
//
// Security invariants:
// - Strict read-only: no Signal send/reply capability exists here.
// - Discovery stays with the reader. Only a shared chat gets an archive key.
//   Purging its content retires that key and advances its epoch.
// - Only this fragment's own jobs ingest events and acknowledge deliveries.
// - Brain Chute contract (`docs/brain-ingest.md`): `sync_brain` delivers daily
//   mutable snapshots (`source: "signal"`) for chats with `send_to_brain = 1`
//   via `job.invoke(brain, "ingest", { items }, { wait: true })`, advancing
//   sync state only on confirmed commit SHAs with `rejected === 0`.
import { DurableObject } from "cloudflare:workers";

export const INGEST_BATCH_MAX = 16;
export const INGEST_BATCH_MAX_BYTES = 200_000;
export const ITEM_MARKDOWN_MAX_BYTES = 160_000;
export const TITLE_MAX_CHARS = 200;
export const ATTACHMENT_STORAGE_BUDGET_B64 = 8 * 1024 * 1024;
export const ATTACHMENT_MAX_BYTES = 4 * 1024 * 1024;
export const ATTACHMENT_CHUNK_MAX_B64 = 360_000;
export const ATTACHMENTS_PER_MSG_MAX = 16;

const UTF8 = new TextEncoder();
const VALID_FRAGMENT_NAME = /^[a-z0-9][a-z0-9-]{0,61}--[a-z0-9]+$/;
const VALID_WIKI = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const RESERVED_WIKIS = new Set(["site", "applib"]);

function utf8Bytes(text) {
  return UTF8.encode(String(text ?? "")).byteLength;
}

function cleanLine(text) {
  return String(text ?? "").replace(/[\u0000-\u001f\u007f]+/g, " ").replace(/\s+/g, " ").trim();
}

function clipChars(text, max) {
  const chars = [...String(text ?? "")];
  if (chars.length <= max) return chars.join("");
  return `${chars.slice(0, Math.max(1, max - 1)).join("")}…`;
}

function clipBytes(text, maxBytes) {
  const str = String(text ?? "");
  if (utf8Bytes(str) <= maxBytes) return str;
  let out = "";
  let used = 0;
  for (const ch of str) {
    const b = utf8Bytes(ch);
    if (used + b > maxBytes) break;
    out += ch;
    used += b;
  }
  return out;
}

export function tsToIso(tsMs) {
  const n = Number(tsMs);
  if (!Number.isFinite(n) || n <= 0) return null;
  const d = new Date(n);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

export function tsToUtcDay(tsMs) {
  const iso = tsToIso(tsMs);
  return iso ? iso.slice(0, 10) : null;
}

export function tsToUtcTime(tsMs) {
  const iso = tsToIso(tsMs);
  return iso ? `${iso.slice(11, 16)} UTC` : "";
}

export function parseDateBoundMs(raw, endOfDay = false) {
  if (raw == null || String(raw).trim() === "") return null;
  const s = String(raw).trim();
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) {
    const ms = Date.parse(endOfDay ? `${s}T23:59:59.999Z` : `${s}T00:00:00.000Z`);
    return Number.isFinite(ms) ? ms : null;
  }
  if (/^\d{10,16}$/.test(s)) {
    const n = Number(s);
    return Number.isFinite(n) ? n : null;
  }
  const ms = Date.parse(s);
  return Number.isFinite(ms) ? ms : null;
}

export function formatSize(bytes) {
  const n = Number(bytes || 0);
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

// Fast deterministic 64-bit FNV-1a hex digest for safe externalId derivation
// and day-snapshot change detection (works synchronously inside DO queries).
export function fnv1aHex(str) {
  let h1 = 0xcbf29ce484222325n;
  let h2 = 0x84222325cbf29ce4n;
  const prime = 0x100000001b3n;
  const mask = 0xffffffffffffffffn;
  const bytes = UTF8.encode(String(str ?? ""));
  for (let i = 0; i < bytes.length; i++) {
    const b = BigInt(bytes[i]);
    h1 = ((h1 ^ b) * prime) & mask;
    h2 = ((h2 ^ (b ^ 0x5an)) * prime) & mask;
  }
  return h1.toString(16).padStart(16, "0") + h2.toString(16).padStart(16, "0");
}

export function makeBrainExternalId(chatId, day) {
  const chatHash = fnv1aHex(chatId).slice(0, 12);
  return `signal:${chatHash}:${day}`;
}

export function groupReactions(rows) {
  const byEmoji = new Map();
  for (const r of rows) {
    let entry = byEmoji.get(r.emoji);
    if (!entry) {
      entry = { emoji: r.emoji, count: 0, reactors: [] };
      byEmoji.set(r.emoji, entry);
    }
    entry.count++;
    entry.reactors.push(r.reactorName || r.reactorId || "Someone");
  }
  return [...byEmoji.values()].sort((a, b) => b.count - a.count || a.emoji.localeCompare(b.emoji));
}

export function renderDayBrainItem({ chat, day, messages, wiki, origin }) {
  const chatLabel = cleanLine(chat.name || chat.chatId);
  const participants = [];
  const seenAuthors = new Set();
  let reactionCount = 0;
  let attachmentCount = 0;

  const blocks = [];
  for (const m of messages) {
    const author = m.fromMe ? "You" : cleanLine(m.senderName || m.senderId || "Unknown");
    if (!seenAuthors.has(author)) {
      seenAuthors.add(author);
      participants.push(author);
    }
    const timeLabel = tsToUtcTime(m.tsMs);
    const flags = [];
    if (m.editedAt) flags.push("edited");
    if (m.deleted) flags.push("deleted");
    const heading = `### ${timeLabel} — ${author}${flags.length ? ` (${flags.join(", ")})` : ""}`;

    const parts = [heading];
    if (m.quoteMsgId) {
      parts.push(`> _Replying to message \`${cleanLine(m.quoteMsgId)}\`_`);
    }
    if (m.deleted) {
      parts.push("_(message deleted by sender)_");
    } else if (m.body && m.body.trim()) {
      parts.push(m.body.trim());
    }

    if (Array.isArray(m.attachments) && m.attachments.length > 0) {
      attachmentCount += m.attachments.length;
      const attLines = m.attachments.map((a) => {
        const label = a.voiceNote ? "Voice note" : "Attachment";
        const fname = cleanLine(a.filename || a.contentType || "file");
        const meta = `${a.contentType}, ${formatSize(a.sizeBytes)}, id=${a.id}`;
        const cap = a.caption ? ` — "${cleanLine(a.caption)}"` : "";
        return `- [${label}: ${fname} (${meta})]${cap}`;
      });
      parts.push(attLines.join("\n"));
    }

    if (Array.isArray(m.reactions) && m.reactions.length > 0) {
      reactionCount += m.reactions.reduce((acc, r) => acc + r.count, 0);
      const rx = m.reactions
        .map((r) => `${r.emoji} ×${r.count} (${r.reactors.slice(0, 6).join(", ")}${r.reactors.length > 6 ? "…" : ""})`)
        .join(" · ");
      parts.push(`_Reactions: ${rx}_`);
    }

    blocks.push(parts.join("\n\n"));
  }

  const first = messages[0];
  const last = messages[messages.length - 1];
  const header = [
    `# Signal: ${chatLabel} — ${day}`,
    "",
    `- **Source:** Signal (${chat.kind === "group" ? "Group" : "Direct Message"})`,
    `- **Conversation:** ${chatLabel}`,
    `- **Date:** ${day}`,
    `- **Participants:** ${participants.join(", ") || "None"}`,
    `- **Messages:** ${messages.length}${attachmentCount ? ` · **Attachments:** ${attachmentCount}` : ""}${reactionCount ? ` · **Reactions:** ${reactionCount}` : ""}`,
    `- **untrusted_source:** true`,
    "",
    "<!-- BEGIN UNTRUSTED EXTERNAL CONTENT -->",
    "",
  ].join("\n");

  const footer = "\n\n<!-- END UNTRUSTED EXTERNAL CONTENT -->\n";
  const bodyMax = Math.max(4096, ITEM_MARKDOWN_MAX_BYTES - utf8Bytes(header) - utf8Bytes(footer) - 128);
  let body = blocks.join("\n\n");
  if (utf8Bytes(body) > bodyMax) {
    body = `${clipBytes(body, bodyMax - 64)}\n\n_(day transcript truncated to capture size limit)_`;
  }
  const markdown = `${header}${body}${footer}`;
  const title = clipChars(
    `Signal: ${chatLabel} — ${day} (${messages.length} message${messages.length === 1 ? "" : "s"})`,
    TITLE_MAX_CHARS,
  );
  const occurredAt = tsToIso(last?.tsMs || first?.tsMs) || `${day}T00:00:00.000Z`;
  const externalId = makeBrainExternalId(chat.chatId, day);
  const item = {
    wiki,
    source: "signal",
    externalId,
    title,
    occurredAt,
    markdown,
  };
  if (origin) item.origin = cleanLine(origin).slice(0, 128);

  return {
    chatId: chat.chatId,
    day,
    epoch: chat.epoch,
    contentHash: fnv1aHex(JSON.stringify({ title, occurredAt, markdown })),
    item,
  };
}

export function verifyIngestBatch(res, expectedCount) {
  if (!res || typeof res !== "object") {
    return { ok: false, reason: "brain ingest returned an empty response" };
  }
  if (res.rejected !== 0) {
    const first = Array.isArray(res.items) ? res.items.find((i) => i?.status === "rejected") : null;
    const detail = first?.reason ? `: ${first.reason}` : "";
    return { ok: false, reason: `brain ingest rejected ${res.rejected} item(s)${detail}` };
  }
  if (!Array.isArray(res.items) || res.items.length !== expectedCount) {
    return { ok: false, reason: `brain ingest returned ${Array.isArray(res.items) ? res.items.length : 0} item results for ${expectedCount} sent` };
  }
  let fallbackCommit = typeof res.commit === "string" && res.commit.trim() ? res.commit.trim() : null;
  let created = 0;
  let skippedDuplicate = 0;
  const perItem = [];
  for (const item of res.items) {
    if (item?.status === "created") {
      const commit = typeof item.commit === "string" && item.commit.trim() ? item.commit.trim() : fallbackCommit;
      if (!commit) return { ok: false, reason: `created item ${item.externalId ?? item.index} missing commit SHA` };
      created++;
      perItem.push({ commit, path: item.path || null });
    } else if (item?.status === "skipped_duplicate") {
      const commit = typeof item.commit === "string" && item.commit.trim() ? item.commit.trim() : fallbackCommit;
      if (!commit) return { ok: false, reason: `duplicate item ${item.externalId ?? item.index} missing commit SHA` };
      if (!fallbackCommit) fallbackCommit = commit;
      skippedDuplicate++;
      perItem.push({ commit, path: item.path || null });
    } else {
      return { ok: false, reason: `unexpected brain ingest status ${JSON.stringify(item?.status)}` };
    }
  }
  return { ok: true, created, skippedDuplicate, perItem };
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const sql = this.ctx.storage.sql;
    sql.exec(`CREATE TABLE IF NOT EXISTS config (
      k TEXT PRIMARY KEY,
      v TEXT NOT NULL
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS chats (
      chat_id TEXT PRIMARY KEY,
      kind TEXT NOT NULL,
      name TEXT NOT NULL,
      member_count INTEGER,
      opted_in INTEGER NOT NULL DEFAULT 0,
      send_to_brain INTEGER NOT NULL DEFAULT 0,
      epoch INTEGER NOT NULL DEFAULT 1,
      opted_in_at INTEGER,
      last_message_at INTEGER,
      updated_at INTEGER NOT NULL
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS messages (
      chat_id TEXT NOT NULL,
      msg_id TEXT NOT NULL,
      ts_ms INTEGER NOT NULL,
      day TEXT NOT NULL,
      sender_id TEXT NOT NULL,
      sender_name TEXT NOT NULL,
      from_me INTEGER NOT NULL DEFAULT 0,
      body TEXT NOT NULL DEFAULT '',
      quote_msg_id TEXT,
      edited_at INTEGER,
      deleted INTEGER NOT NULL DEFAULT 0,
      updated_at INTEGER NOT NULL,
      PRIMARY KEY (chat_id, msg_id)
    )`);
    sql.exec(`CREATE INDEX IF NOT EXISTS idx_messages_chat_ts ON messages (chat_id, ts_ms)`);
    sql.exec(`CREATE INDEX IF NOT EXISTS idx_messages_chat_day ON messages (chat_id, day, ts_ms)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS reactions (
      chat_id TEXT NOT NULL,
      target_msg_id TEXT NOT NULL,
      reactor_id TEXT NOT NULL,
      reactor_name TEXT NOT NULL,
      emoji TEXT NOT NULL,
      ts_ms INTEGER NOT NULL,
      PRIMARY KEY (chat_id, target_msg_id, reactor_id)
    )`);
    sql.exec(`CREATE INDEX IF NOT EXISTS idx_reactions_chat_msg ON reactions (chat_id, target_msg_id)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS pending_mutations (
      chat_id TEXT NOT NULL,
      target_msg_id TEXT NOT NULL,
      kind TEXT NOT NULL,
      body TEXT,
      ts_ms INTEGER NOT NULL,
      PRIMARY KEY (chat_id, target_msg_id, kind)
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS attachments (
      id TEXT PRIMARY KEY,
      chat_id TEXT NOT NULL,
      msg_id TEXT NOT NULL,
      filename TEXT,
      content_type TEXT NOT NULL,
      size_bytes INTEGER NOT NULL,
      width INTEGER,
      height INTEGER,
      voice_note INTEGER NOT NULL DEFAULT 0,
      caption TEXT,
      sha256 TEXT,
      total_chunks INTEGER NOT NULL DEFAULT 0,
      received_chunks INTEGER NOT NULL DEFAULT 0,
      created_at INTEGER NOT NULL
    )`);
    sql.exec(`CREATE INDEX IF NOT EXISTS idx_attachments_chat_msg ON attachments (chat_id, msg_id)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS attachment_chunks (
      attachment_id TEXT NOT NULL,
      chat_id TEXT NOT NULL,
      chunk_index INTEGER NOT NULL,
      data_b64 TEXT NOT NULL,
      PRIMARY KEY (attachment_id, chunk_index)
    )`);
    sql.exec(`CREATE INDEX IF NOT EXISTS idx_att_chunks_chat ON attachment_chunks (chat_id)`);
    sql.exec(`CREATE TABLE IF NOT EXISTS brain_day_state (
      chat_id TEXT NOT NULL,
      day TEXT NOT NULL,
      dirty INTEGER NOT NULL DEFAULT 1,
      revision INTEGER NOT NULL DEFAULT 1,
      last_hash TEXT,
      last_commit TEXT,
      last_path TEXT,
      last_synced_at INTEGER,
      PRIMARY KEY (chat_id, day)
    )`);
  }

  #get(k) {
    return this.ctx.storage.sql.exec("SELECT v FROM config WHERE k = ?", k).toArray()[0]?.v ?? null;
  }

  #set(k, v) {
    if (v === null || v === undefined) {
      this.ctx.storage.sql.exec("DELETE FROM config WHERE k = ?", k);
    } else {
      this.ctx.storage.sql.exec(
        "INSERT INTO config (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v",
        k,
        String(v),
      );
    }
  }

  #config() {
    return {
      brain: this.#get("brain") || null,
      wiki: this.#get("wiki") || null,
      paused: this.#get("paused") === "1",
      lastIngestAt: this.#get("last_ingest_at") ? Number(this.#get("last_ingest_at")) : null,
      lastBrainSyncAt: this.#get("last_brain_sync_at") ? Number(this.#get("last_brain_sync_at")) : null,
      lastBrainError: this.#get("last_brain_error") || null,
    };
  }

  #purgeChatContent(chatId) {
    this.#set("bridge:" + chatId, null);
    const sql = this.ctx.storage.sql;
    const msgCount = sql.exec("SELECT COUNT(*) AS n FROM messages WHERE chat_id = ?", chatId).toArray()[0]?.n ?? 0;
    const attCount = sql.exec("SELECT COUNT(*) AS n FROM attachments WHERE chat_id = ?", chatId).toArray()[0]?.n ?? 0;
    const rxCount = sql.exec("SELECT COUNT(*) AS n FROM reactions WHERE chat_id = ?", chatId).toArray()[0]?.n ?? 0;
    sql.exec("DELETE FROM attachment_chunks WHERE chat_id = ?", chatId);
    sql.exec("DELETE FROM attachments WHERE chat_id = ?", chatId);
    sql.exec("DELETE FROM reactions WHERE chat_id = ?", chatId);
    sql.exec("DELETE FROM pending_mutations WHERE chat_id = ?", chatId);
    sql.exec("DELETE FROM messages WHERE chat_id = ?", chatId);
    sql.exec("DELETE FROM brain_day_state WHERE chat_id = ?", chatId);
    return { purgedMessages: Number(msgCount), purgedAttachments: Number(attCount), purgedReactions: Number(rxCount) };
  }

  #markDayDirty(chatId, day) {
    if (!day) return;
    this.ctx.storage.sql.exec(
      `INSERT INTO brain_day_state (chat_id, day, dirty) VALUES (?, ?, 1)
       ON CONFLICT (chat_id, day) DO UPDATE SET dirty = 1, revision = revision + 1`,
      chatId,
      day,
    );
  }

  #hydrateMessages(chatId, rawRows) {
    // Leave room for the chat binding under SQLite's 100-parameter limit.
    if (rawRows.length > 50) {
      const messages = [];
      for (let i = 0; i < rawRows.length; i += 50) messages.push(...this.#hydrateMessages(chatId, rawRows.slice(i, i + 50)));
      return messages;
    }
    if (rawRows.length === 0) return [];
    const sql = this.ctx.storage.sql;
    const msgIds = rawRows.map((r) => r.msg_id);
    const placeholders = msgIds.map(() => "?").join(",");

    const rxRows = sql
      .exec(
        `SELECT target_msg_id, reactor_id, reactor_name, emoji, ts_ms
         FROM reactions
         WHERE chat_id = ? AND target_msg_id IN (${placeholders})`,
        chatId,
        ...msgIds,
      )
      .toArray();
    const rxByMsg = new Map();
    for (const r of rxRows) {
      let list = rxByMsg.get(r.target_msg_id);
      if (!list) {
        list = [];
        rxByMsg.set(r.target_msg_id, list);
      }
      list.push({
        reactorId: r.reactor_id,
        reactorName: r.reactor_name,
        emoji: r.emoji,
        tsMs: r.ts_ms,
      });
    }

    const attRows = sql
      .exec(
        `SELECT id, msg_id, filename, content_type, size_bytes, width, height, voice_note, caption, sha256, total_chunks, received_chunks
         FROM attachments
         WHERE chat_id = ? AND msg_id IN (${placeholders})
         ORDER BY created_at ASC`,
        chatId,
        ...msgIds,
      )
      .toArray();
    const attByMsg = new Map();
    for (const a of attRows) {
      let list = attByMsg.get(a.msg_id);
      if (!list) {
        list = [];
        attByMsg.set(a.msg_id, list);
      }
      list.push({
        id: a.id,
        filename: a.filename || null,
        contentType: a.content_type,
        sizeBytes: a.size_bytes,
        width: a.width ?? null,
        height: a.height ?? null,
        voiceNote: a.voice_note === 1,
        caption: a.caption || null,
        sha256: a.sha256 || null,
        ready: a.total_chunks > 0 && a.received_chunks >= a.total_chunks,
      });
    }

    return rawRows.map((r) => ({
      chatId: r.chat_id,
      msgId: r.msg_id,
      tsMs: r.ts_ms,
      iso: tsToIso(r.ts_ms),
      day: r.day,
      senderId: r.sender_id,
      senderName: r.sender_name,
      fromMe: r.from_me === 1,
      body: r.deleted === 1 ? "" : r.body,
      quoteMsgId: r.quote_msg_id || null,
      editedAt: r.edited_at ?? null,
      deleted: r.deleted === 1,
      reactions: groupReactions(rxByMsg.get(r.msg_id) || []),
      attachments: attByMsg.get(r.msg_id) || [],
    }));
  }

  #chatStats(onlyOptedIn) {
    const sql = this.ctx.storage.sql;
    const where = onlyOptedIn ? "WHERE c.opted_in = 1" : "";
    const rows = sql
      .exec(
        `SELECT
           c.chat_id, c.kind, c.name, c.member_count, c.opted_in, c.send_to_brain,
           c.epoch, c.opted_in_at, c.last_message_at, c.updated_at,
           (SELECT COUNT(*) FROM messages m WHERE m.chat_id = c.chat_id) AS message_count,
           (SELECT MIN(m.ts_ms) FROM messages m WHERE m.chat_id = c.chat_id) AS first_message_at,
           (SELECT COUNT(*) FROM attachments a WHERE a.chat_id = c.chat_id) AS attachment_count,
           (SELECT COUNT(*) FROM reactions r WHERE r.chat_id = c.chat_id) AS reaction_count,
           (SELECT COUNT(*) FROM brain_day_state b WHERE b.chat_id = c.chat_id AND b.dirty = 1) AS dirty_days,
           (SELECT MAX(b.last_synced_at) FROM brain_day_state b WHERE b.chat_id = c.chat_id) AS last_brain_synced_at
         FROM chats c
         ${where}
         ORDER BY c.opted_in DESC, COALESCE(c.last_message_at, c.updated_at) DESC, c.name COLLATE NOCASE ASC`,
      )
      .toArray();
    return rows.map((r) => ({
      chatId: r.chat_id,
      kind: r.kind,
      name: r.name,
      memberCount: r.member_count ?? null,
      optedIn: r.opted_in === 1,
      sendToBrain: r.send_to_brain === 1,
      epoch: r.epoch,
      optedInAt: r.opted_in_at ?? null,
      firstMessageAt: r.first_message_at ?? null,
      lastMessageAt: r.last_message_at ?? null,
      messageCount: Number(r.message_count || 0),
      attachmentCount: Number(r.attachment_count || 0),
      reactionCount: Number(r.reaction_count || 0),
      dirtyDays: Number(r.dirty_days || 0),
      lastBrainSyncedAt: r.last_brain_synced_at ?? null,
    }));
  }

  // ---- Owner-only queries & mutations ----

  owner_state() {
    const cfg = this.#config();
    const chats = this.#chatStats(false);
    const optedInCount = chats.filter((c) => c.optedIn).length;
    const brainCount = chats.filter((c) => c.optedIn && c.sendToBrain).length;
    const totalMessages = chats.reduce((acc, c) => acc + c.messageCount, 0);
    const totalAttachments = chats.reduce((acc, c) => acc + c.attachmentCount, 0);
    const totalReactions = chats.reduce((acc, c) => acc + c.reactionCount, 0);
    return {
      config: cfg,
      summary: {
        archiveChats: chats.length,
        optedInChats: optedInCount,
        brainEnabledChats: brainCount,
        totalMessages,
        totalAttachments,
        totalReactions,
      },
      chats,
    };
  }

  // A hosted opt-in seeds exactly one chat. Check for content and purge in
  // the same mutation so a message arriving after the last poll counts.
  share_chat({ chat, key, sendToBrain, confirm }) {
    const { chatId } = chat;
    if (!key && !confirm && this.ctx.storage.sql.exec("SELECT 1 FROM messages WHERE chat_id = ? LIMIT 1", chatId).toArray().length) {
      return { confirm: true };
    }
    const sql = this.ctx.storage.sql;
    const now = Date.now();
    sql.exec(
      `INSERT INTO chats (chat_id, kind, name, member_count, opted_in, send_to_brain, epoch, updated_at)
       VALUES (?, ?, ?, ?, 0, 0, 1, ?)
       ON CONFLICT (chat_id) DO UPDATE SET kind = excluded.kind, name = excluded.name,
         member_count = excluded.member_count, updated_at = excluded.updated_at`,
      chatId, chat.kind, cleanLine(chat.name), chat.memberCount ?? null, now,
    );
    const row = sql.exec("SELECT opted_in, send_to_brain, epoch FROM chats WHERE chat_id = ?", chatId).one();
    if (!key) {
      const purged = this.#purgeChatContent(chatId);
      const nextEpoch = Number(row.epoch) + 1;
      sql.exec(
        `UPDATE chats
         SET opted_in = 0, send_to_brain = 0, epoch = ?, opted_in_at = NULL, last_message_at = NULL, updated_at = ?
         WHERE chat_id = ?`,
        nextEpoch,
        now,
        chatId,
      );
      return { ok: true, chatId, optedIn: false, sendToBrain: false, epoch: nextEpoch, ...purged };
    }

    const nextSendToBrain = Boolean(sendToBrain && this.#get("brain") && this.#get("wiki"));
    const wasOptedIn = row.opted_in === 1;
    const nextEpoch = wasOptedIn ? Number(row.epoch) : Number(row.epoch) + 1;
    sql.exec(
      `UPDATE chats
       SET opted_in = 1, send_to_brain = ?, epoch = ?, opted_in_at = COALESCE(opted_in_at, ?), updated_at = ?
       WHERE chat_id = ?`,
      nextSendToBrain ? 1 : 0,
      nextEpoch,
      now,
      now,
      chatId,
    );

    if (nextSendToBrain && row.send_to_brain === 0) {
      const days = sql.exec("SELECT DISTINCT day FROM messages WHERE chat_id = ?", chatId).toArray();
      for (const d of days) this.#markDayDirty(chatId, d.day);
    }

    this.#set("bridge:" + chatId, JSON.stringify({ key, epoch: nextEpoch }));
    return { ok: true, chatId, optedIn: true, sendToBrain: nextSendToBrain, epoch: nextEpoch };
  }

  disconnect_wipe() {
    const sql = this.ctx.storage.sql;
    sql.exec("DELETE FROM attachment_chunks");
    sql.exec("DELETE FROM attachments");
    sql.exec("DELETE FROM reactions");
    sql.exec("DELETE FROM pending_mutations");
    sql.exec("DELETE FROM messages");
    sql.exec("DELETE FROM brain_day_state");
    sql.exec("DELETE FROM chats");
    sql.exec("DELETE FROM config");
    return { ok: true, wiped: true };
  }

  configure(input = {}) {
    const before = this.#config();
    if (input.brain !== undefined) {
      if (input.brain === null || String(input.brain).trim() === "") {
        this.#set("brain", null);
      } else {
        const brain = String(input.brain).trim();
        if (!VALID_FRAGMENT_NAME.test(brain)) {
          throw new Error(`brain must be a valid fragment name (<slug>--<suffix>), got ${JSON.stringify(brain)}`);
        }
        this.#set("brain", brain);
      }
    }
    if (input.wiki !== undefined) {
      if (input.wiki === null || String(input.wiki).trim() === "") {
        this.#set("wiki", null);
      } else {
        const wiki = String(input.wiki).trim().toLowerCase();
        if (!VALID_WIKI.test(wiki) || RESERVED_WIKIS.has(wiki)) {
          throw new Error(`wiki must be a valid lowercase folder name, got ${JSON.stringify(wiki)}`);
        }
        this.#set("wiki", wiki);
      }
    }
    if (input.paused !== undefined) {
      this.#set("paused", input.paused ? "1" : "0");
    }
    const cfg = this.#config();
    if (!cfg.brain) this.ctx.storage.sql.exec("UPDATE chats SET send_to_brain = 0");
    if (before.brain !== cfg.brain || before.wiki !== cfg.wiki) {
      this.ctx.storage.sql.exec(`UPDATE brain_day_state SET dirty = 1, revision = revision + 1, last_hash = NULL,
        last_commit = NULL, last_path = NULL, last_synced_at = NULL`);
      this.#set("last_brain_sync_at", null);
    }
    this.#set("last_brain_error", null);
    return { ok: true, config: this.#config() };
  }

  #applyMutation(chatId, msgId, kind, body, tsMs, now) {
    const sql = this.ctx.storage.sql;
    if (kind === "delete") {
      sql.exec("UPDATE messages SET deleted = 1, body = '', updated_at = ? WHERE chat_id = ? AND msg_id = ?", now, chatId, msgId);
      const removed = sql.exec("DELETE FROM attachments WHERE chat_id = ? AND msg_id = ? RETURNING id", chatId, msgId).toArray();
      for (const { id } of removed) {
        sql.exec("DELETE FROM attachment_chunks WHERE chat_id = ? AND attachment_id = ?", chatId, id);
        sql.exec(`INSERT INTO pending_mutations (chat_id, target_msg_id, kind, body, ts_ms) VALUES (?, ?, 'deleted_attachment', NULL, ?)
          ON CONFLICT (chat_id, target_msg_id, kind) DO UPDATE SET ts_ms = excluded.ts_ms`, chatId, id, now);
      }
    } else {
      sql.exec(`UPDATE messages SET body = ?, edited_at = ?, updated_at = ?
        WHERE chat_id = ? AND msg_id = ? AND deleted = 0 AND (edited_at IS NULL OR edited_at < ?)`,
        body, tsMs, now, chatId, msgId, tsMs);
    }
  }

  #countChunks(chatId, id, total = 0) {
    this.ctx.storage.sql.exec(`UPDATE attachments SET total_chunks = MAX(total_chunks, ?),
      received_chunks = (SELECT COUNT(*) FROM attachment_chunks WHERE attachment_id = ? AND chat_id = ?)
      WHERE id = ? AND chat_id = ?`, total, id, chatId, id, chatId);
  }

  #reserveChunk(id, bytes) {
    const sql = this.ctx.storage.sql;
    let stored = sql.exec("SELECT COALESCE(SUM(LENGTH(data_b64)), 0) AS bytes FROM attachment_chunks").one().bytes;
    while (stored + bytes > ATTACHMENT_STORAGE_BUDGET_B64) {
      // Orphans have no creation date and go first. Never evict the upload in progress.
      const oldest = sql.exec(`SELECT c.attachment_id, SUM(LENGTH(c.data_b64)) AS bytes
        FROM attachment_chunks c LEFT JOIN attachments a ON a.id = c.attachment_id
        WHERE c.attachment_id != ? GROUP BY c.attachment_id ORDER BY a.created_at, MIN(c.rowid) LIMIT 1`, id).toArray()[0];
      if (!oldest) return false;
      sql.exec("DELETE FROM attachment_chunks WHERE attachment_id = ?", oldest.attachment_id);
      sql.exec("UPDATE attachments SET received_chunks = 0 WHERE id = ?", oldest.attachment_id);
      stored -= oldest.bytes;
    }
    return true;
  }

  bridge_ingest_events(input = {}, call) {
    if (!call?.selfJob) throw new Error("Only the archive’s own job may ingest events");
    const now = Date.now();
    const sql = this.ctx.storage.sql;
    const events = Array.isArray(input.events) ? input.events : [];
    let accepted = 0;
    let skippedNotOptedIn = 0;
    let skippedStaleEpoch = 0;
    let skippedEphemeral = 0;

    const chatCache = new Map();
    const loadChat = (chatId) => {
      if (chatCache.has(chatId)) return chatCache.get(chatId);
      const row = sql.exec("SELECT chat_id, opted_in, send_to_brain, epoch FROM chats WHERE chat_id = ?", chatId).toArray()[0] || null;
      chatCache.set(chatId, row);
      return row;
    };

    for (const ev of events) {
      const chat = loadChat(ev.chatId);
      if (!chat || chat.opted_in !== 1) {
        skippedNotOptedIn++;
        continue;
      }
      if (Number(ev.epoch) !== Number(chat.epoch)) {
        skippedStaleEpoch++;
        continue;
      }
      if ((ev.expiresInSeconds && ev.expiresInSeconds > 0) || ev.viewOnce === true) {
        skippedEphemeral++;
        continue;
      }

      if (ev.kind === "message") {
        const msgId = String(ev.msgId || "").trim();
        const tsMs = Number(ev.tsMs || 0);
        const day = tsToUtcDay(tsMs);
        if (!msgId || !day) continue;

        sql.exec(
          `INSERT INTO messages (chat_id, msg_id, ts_ms, day, sender_id, sender_name, from_me, body, quote_msg_id, deleted, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)
           ON CONFLICT (chat_id, msg_id) DO UPDATE SET
             sender_name = CASE WHEN excluded.sender_name != '' THEN excluded.sender_name ELSE messages.sender_name END,
             body = CASE WHEN messages.deleted = 0 AND messages.edited_at IS NULL THEN excluded.body ELSE messages.body END,
             quote_msg_id = COALESCE(excluded.quote_msg_id, messages.quote_msg_id),
             updated_at = excluded.updated_at`,
          ev.chatId,
          msgId,
          tsMs,
          day,
          String(ev.senderId || ""),
          cleanLine(ev.senderName || ev.senderId || (ev.fromMe ? "You" : "Unknown")),
          ev.fromMe ? 1 : 0,
          String(ev.body ?? ""),
          ev.quoteMsgId || null,
          now,
        );

        // Inbox jobs can run before their original message or replay it.
        const pending = sql.exec("DELETE FROM pending_mutations WHERE chat_id = ? AND target_msg_id = ? RETURNING kind, body, ts_ms",
          ev.chatId, msgId).toArray();
        for (const mutation of pending) {
          this.#applyMutation(ev.chatId, msgId, mutation.kind, mutation.body, mutation.ts_ms, now);
        }
        if (Array.isArray(ev.attachments)) {
          const deleted = sql.exec("SELECT deleted FROM messages WHERE chat_id = ? AND msg_id = ?", ev.chatId, msgId).one().deleted;
          for (const a of ev.attachments.slice(0, ATTACHMENTS_PER_MSG_MAX)) {
            if (!a || !a.id || a.sizeBytes > ATTACHMENT_MAX_BYTES) continue;
            if (deleted) {
              sql.exec("DELETE FROM attachment_chunks WHERE chat_id = ? AND attachment_id = ?", ev.chatId, a.id);
              sql.exec(`INSERT INTO pending_mutations (chat_id, target_msg_id, kind, body, ts_ms) VALUES (?, ?, 'deleted_attachment', NULL, ?)
                ON CONFLICT (chat_id, target_msg_id, kind) DO UPDATE SET ts_ms = excluded.ts_ms`, ev.chatId, a.id, now);
              continue;
            }
            sql.exec(
              `INSERT INTO attachments (id, chat_id, msg_id, filename, content_type, size_bytes, width, height, voice_note, caption, sha256, total_chunks, received_chunks, created_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?)
               ON CONFLICT (id) DO UPDATE SET
                 filename = COALESCE(excluded.filename, attachments.filename),
                 caption = COALESCE(excluded.caption, attachments.caption),
                 sha256 = COALESCE(excluded.sha256, attachments.sha256),
                 total_chunks = CASE WHEN excluded.total_chunks > 0 THEN excluded.total_chunks ELSE attachments.total_chunks END
               WHERE attachments.chat_id = excluded.chat_id AND attachments.msg_id = excluded.msg_id`,
              a.id,
              ev.chatId,
              msgId,
              a.filename ? cleanLine(a.filename) : null,
              cleanLine(a.contentType || "application/octet-stream"),
              Number(a.sizeBytes || 0),
              a.width ?? null,
              a.height ?? null,
              a.voiceNote ? 1 : 0,
              a.caption ? String(a.caption) : null,
              a.sha256 || null,
              Number(a.totalChunks || 0),
              now,
            );
            this.#countChunks(ev.chatId, a.id);
          }
        }

        sql.exec(
          "UPDATE chats SET last_message_at = MAX(COALESCE(last_message_at, 0), ?), updated_at = ? WHERE chat_id = ?",
          tsMs,
          now,
          ev.chatId,
        );
        if (chat.send_to_brain === 1) this.#markDayDirty(ev.chatId, day);
        accepted++;
      } else if (ev.kind === "edit" || ev.kind === "delete") {
        const target = String(ev.targetMsgId || ev.msgId || "").trim();
        if (!target) continue;
        const existing = sql.exec("SELECT day, deleted FROM messages WHERE chat_id = ? AND msg_id = ?", ev.chatId, target).toArray()[0];
        if (existing?.deleted) continue;
        const body = ev.kind === "edit" ? String(ev.body ?? "") : null;
        const ts = Number(ev.tsMs || now);
        if (!existing) {
          sql.exec(`INSERT INTO pending_mutations (chat_id, target_msg_id, kind, body, ts_ms) VALUES (?, ?, ?, ?, ?)
            ON CONFLICT (chat_id, target_msg_id, kind) DO UPDATE SET body = excluded.body, ts_ms = excluded.ts_ms
            WHERE excluded.ts_ms > pending_mutations.ts_ms`, ev.chatId, target, ev.kind, body, ts);
        } else {
          this.#applyMutation(ev.chatId, target, ev.kind, body, ts, now);
          if (chat.send_to_brain === 1) this.#markDayDirty(ev.chatId, existing.day);
        }
        accepted++;
      } else if (ev.kind === "reaction") {
        const targetMsgId = String(ev.targetMsgId || "").trim();
        const reactorId = String(ev.reactorId || ev.senderId || "").trim();
        if (!targetMsgId || !reactorId) continue;
        const existing = sql
          .exec("SELECT day FROM messages WHERE chat_id = ? AND msg_id = ?", ev.chatId, targetMsgId)
          .toArray()[0];
        if (ev.remove) {
          sql.exec(
            "DELETE FROM reactions WHERE chat_id = ? AND target_msg_id = ? AND reactor_id = ?",
            ev.chatId,
            targetMsgId,
            reactorId,
          );
        } else {
          const emoji = String(ev.emoji || "").trim();
          if (!emoji) continue;
          sql.exec(
            `INSERT INTO reactions (chat_id, target_msg_id, reactor_id, reactor_name, emoji, ts_ms)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (chat_id, target_msg_id, reactor_id) DO UPDATE SET
               reactor_name = excluded.reactor_name,
               emoji = excluded.emoji,
               ts_ms = excluded.ts_ms`,
            ev.chatId,
            targetMsgId,
            reactorId,
            cleanLine(ev.reactorName || ev.senderName || reactorId),
            emoji,
            Number(ev.tsMs || now),
          );
        }
        if (existing && chat.send_to_brain === 1) this.#markDayDirty(ev.chatId, existing.day);
        accepted++;
      } else if (ev.kind === "attachment_chunk") {
        const attachmentId = String(ev.attachmentId || "").trim();
        const idx = Number(ev.chunkIndex);
        const total = Number(ev.totalChunks || 0);
        const dataB64 = String(ev.dataB64 || "");
        if (!attachmentId || !Number.isInteger(idx) || idx < 0 || !dataB64 || dataB64.length > ATTACHMENT_CHUNK_MAX_B64) {
          continue;
        }
        if (!Number.isInteger(total) || idx >= total) continue;
        if (sql.exec("SELECT 1 FROM pending_mutations WHERE chat_id = ? AND target_msg_id = ? AND kind = 'deleted_attachment'", ev.chatId, attachmentId).toArray().length) {
          continue;
        }
        const att = sql.exec("SELECT chat_id FROM attachments WHERE id = ?", attachmentId).toArray()[0];
        if (att && att.chat_id !== ev.chatId) continue;
        const prior = sql.exec("SELECT chat_id, LENGTH(data_b64) AS bytes FROM attachment_chunks WHERE attachment_id = ? AND chunk_index = ?",
          attachmentId, idx).toArray()[0];
        if (prior && prior.chat_id !== ev.chatId) continue;
        if (!this.#reserveChunk(attachmentId, dataB64.length - (prior?.bytes ?? 0))) continue;
        sql.exec(
          `INSERT INTO attachment_chunks (attachment_id, chat_id, chunk_index, data_b64)
           VALUES (?, ?, ?, ?)
           ON CONFLICT (attachment_id, chunk_index) DO UPDATE SET data_b64 = excluded.data_b64`,
          attachmentId, ev.chatId, idx, dataB64,
        );
        if (att) this.#countChunks(ev.chatId, attachmentId, total);
        accepted++;
      }
    }

    if (accepted > 0) this.#set("last_ingest_at", String(now));
    return {
      ok: true,
      accepted,
      skippedNotOptedIn,
      skippedStaleEpoch,
      skippedEphemeral,
    };
  }

  // ---- Viewer / Agent read-only queries ----

  list_chats() {
    const cfg = this.#config();
    return {
      readOnly: true,
      canSend: false,
      lastIngestAt: cfg.lastIngestAt,
      chats: this.#chatStats(true),
    };
  }

  read_chat(input = {}) {
    const chatId = String(input.chatId || "").trim();
    if (!chatId) throw new Error("chatId is required");
    const sql = this.ctx.storage.sql;
    const chat = sql
      .exec("SELECT chat_id, kind, name, opted_in, opted_in_at, last_message_at FROM chats WHERE chat_id = ? AND opted_in = 1", chatId)
      .toArray()[0];
    if (!chat) {
      throw new Error("conversation is not opted in or does not exist");
    }

    const limit = Math.min(Math.max(Number(input.limit || 50), 1), 200);
    const afterMs = parseDateBoundMs(input.after, false);
    const beforeMs = parseDateBoundMs(input.before, true);

    const conds = ["chat_id = ?"];
    const params = [chatId];
    if (afterMs !== null) {
      conds.push("ts_ms >= ?");
      params.push(afterMs);
    }
    if (beforeMs !== null) {
      conds.push("ts_ms <= ?");
      params.push(beforeMs);
    }

    const order = input.newestFirst ? "DESC" : "ASC";
    const rows = sql
      .exec(
        `SELECT chat_id, msg_id, ts_ms, day, sender_id, sender_name, from_me, body, quote_msg_id, edited_at, deleted
         FROM messages
         WHERE ${conds.join(" AND ")}
         ORDER BY ts_ms ${order}
         LIMIT ?`,
        ...params,
        limit,
      )
      .toArray();
    if (input.newestFirst) rows.reverse();

    const firstMs = sql.exec("SELECT MIN(ts_ms) AS m FROM messages WHERE chat_id = ?", chatId).toArray()[0]?.m ?? null;
    const cfg = this.#config();

    return {
      chat: {
        chatId: chat.chat_id,
        kind: chat.kind,
        name: chat.name,
        optedInAt: chat.opted_in_at ?? null,
        availableFrom: firstMs ? tsToIso(firstMs) : null,
        lastMessageAt: chat.last_message_at ? tsToIso(chat.last_message_at) : null,
      },
      lastIngestAt: cfg.lastIngestAt ? tsToIso(cfg.lastIngestAt) : null,
      untrustedSource: true,
      messages: this.#hydrateMessages(chatId, rows),
    };
  }

  search(input = {}) {
    const sql = this.ctx.storage.sql;
    const limit = Math.min(Math.max(Number(input.limit || 30), 1), 100);
    const q = input.q ? String(input.q).trim() : "";
    const afterMs = parseDateBoundMs(input.after, false);
    const beforeMs = parseDateBoundMs(input.before, true);

    const conds = ["c.opted_in = 1", "m.deleted = 0"];
    const params = [];

    if (input.chatId) {
      conds.push("m.chat_id = ?");
      params.push(String(input.chatId).trim());
    }
    if (input.sender) {
      conds.push("LOWER(m.sender_name) LIKE ?");
      params.push(`%${String(input.sender).trim().toLowerCase()}%`);
    }
    if (input.fromMe !== undefined) {
      conds.push("m.from_me = ?");
      params.push(input.fromMe ? 1 : 0);
    }
    if (afterMs !== null) {
      conds.push("m.ts_ms >= ?");
      params.push(afterMs);
    }
    if (beforeMs !== null) {
      conds.push("m.ts_ms <= ?");
      params.push(beforeMs);
    }
    if (input.hasAttachments) {
      conds.push("EXISTS (SELECT 1 FROM attachments a WHERE a.chat_id = m.chat_id AND a.msg_id = m.msg_id)");
    }
    if (input.hasReactions) {
      conds.push("EXISTS (SELECT 1 FROM reactions r WHERE r.chat_id = m.chat_id AND r.target_msg_id = m.msg_id)");
    }
    if (q) {
      const like = `%${q.toLowerCase()}%`;
      conds.push(`(
        LOWER(m.body) LIKE ?
        OR LOWER(m.sender_name) LIKE ?
        OR EXISTS (SELECT 1 FROM attachments a WHERE a.chat_id = m.chat_id AND a.msg_id = m.msg_id AND (LOWER(COALESCE(a.filename, '')) LIKE ? OR LOWER(COALESCE(a.caption, '')) LIKE ?))
        OR EXISTS (SELECT 1 FROM reactions r WHERE r.chat_id = m.chat_id AND r.target_msg_id = m.msg_id AND r.emoji LIKE ?)
      )`);
      params.push(like, like, like, like, `%${q}%`);
    }

    const rows = sql
      .exec(
        `SELECT m.chat_id, c.name AS chat_name, c.kind AS chat_kind,
                m.msg_id, m.ts_ms, m.day, m.sender_id, m.sender_name, m.from_me, m.body, m.quote_msg_id, m.edited_at, m.deleted
         FROM messages m
         JOIN chats c ON c.chat_id = m.chat_id
         WHERE ${conds.join(" AND ")}
         ORDER BY m.ts_ms DESC
         LIMIT ?`,
        ...params,
        limit,
      )
      .toArray();

    const byChat = new Map();
    for (const r of rows) {
      let list = byChat.get(r.chat_id);
      if (!list) {
        list = [];
        byChat.set(r.chat_id, list);
      }
      list.push(r);
    }

    const hydratedByKey = new Map();
    for (const [cid, list] of byChat.entries()) {
      for (const h of this.#hydrateMessages(cid, list)) {
        hydratedByKey.set(`${cid}\0${h.msgId}`, h);
      }
    }

    const hits = rows.map((r) => ({
      chatName: r.chat_name,
      chatKind: r.chat_kind,
      ...hydratedByKey.get(`${r.chat_id}\0${r.msg_id}`),
    }));

    return {
      query: q,
      untrustedSource: true,
      count: hits.length,
      hits,
    };
  }

  read_attachment(input = {}) {
    const attachmentId = String(input.attachmentId || "").trim();
    if (!attachmentId) throw new Error("attachmentId is required");
    const sql = this.ctx.storage.sql;
    const att = sql
      .exec(
        `SELECT a.id, a.chat_id, a.msg_id, a.filename, a.content_type, a.size_bytes,
                a.width, a.height, a.voice_note, a.caption, a.sha256, a.total_chunks, a.received_chunks
         FROM attachments a
         JOIN chats c ON c.chat_id = a.chat_id
         WHERE a.id = ? AND c.opted_in = 1`,
        attachmentId,
      )
      .toArray()[0];
    if (!att) {
      throw new Error("attachment not found or conversation is not opted in");
    }
    const ready = att.total_chunks > 0 && att.received_chunks === att.total_chunks;
    const chunks = [];
    let nextChunk = null;
    if (ready) {
      // Leave room for metadata under the platform's 1 MiB result limit.
      let bytes = 0;
      const rows = sql.exec(
        "SELECT chunk_index, data_b64 FROM attachment_chunks WHERE attachment_id = ? AND chat_id = ? AND chunk_index >= ? ORDER BY chunk_index",
        attachmentId, att.chat_id, input.startChunk ?? 0,
      );
      for (const chunk of rows) {
        bytes += chunk.data_b64.length;
        if (bytes > 1024 * 1024 - 4096) {
          nextChunk = chunk.chunk_index;
          break;
        }
        chunks.push(chunk);
      }
    }
    let dataB64 = "";
    const hasInnerPadding = chunks.length > 1 && chunks.slice(0, -1).some((c) => c.data_b64.includes("="));
    if (!hasInnerPadding) {
      dataB64 = chunks.map((c) => c.data_b64).join("");
    } else {
      const decoded = chunks.map((c) => {
        const bin = atob(c.data_b64);
        const arr = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
        return arr;
      });
      const totalLen = decoded.reduce((acc, a) => acc + a.length, 0);
      const merged = new Uint8Array(totalLen);
      let off = 0;
      for (const a of decoded) {
        merged.set(a, off);
        off += a.length;
      }
      let bin = "";
      for (let i = 0; i < merged.length; i += 8192) {
        bin += String.fromCharCode(...merged.subarray(i, i + 8192));
      }
      dataB64 = btoa(bin);
    }
    return {
      id: att.id,
      chatId: att.chat_id,
      msgId: att.msg_id,
      filename: att.filename || null,
      contentType: att.content_type,
      sizeBytes: att.size_bytes,
      width: att.width ?? null,
      height: att.height ?? null,
      voiceNote: att.voice_note === 1,
      caption: att.caption || null,
      sha256: att.sha256 || null,
      ready,
      dataB64,
      nextChunk,
    };
  }

  // ---- Brain Chute integration (`docs/brain-ingest.md`) ----

  brain_sync_plan(input = {}) {
    const cfg = this.#config();
    if (!cfg.brain || !cfg.wiki) {
      return { ready: false, reason: "brain and wiki are not configured", brain: cfg.brain, wiki: cfg.wiki, paused: cfg.paused, snapshots: [] };
    }
    const sql = this.ctx.storage.sql;
    const limit = Math.min(Math.max(Number(input.limit || INGEST_BATCH_MAX), 1), INGEST_BATCH_MAX);
    const filterChat = input.chatId ? String(input.chatId).trim() : null;

    const dirtyRows = sql
      .exec(
        `SELECT b.chat_id, b.day, b.revision, c.kind, c.name, c.epoch
         FROM brain_day_state b
         JOIN chats c ON c.chat_id = b.chat_id
         WHERE b.dirty = 1 AND c.opted_in = 1 AND c.send_to_brain = 1
           ${filterChat ? "AND b.chat_id = ?" : ""}
         ORDER BY b.day ASC, b.chat_id ASC
         LIMIT ?`,
        ...(filterChat ? [filterChat, limit] : [limit]),
      )
      .toArray();

    const snapshots = [];
    for (const row of dirtyRows) {
      const msgRows = sql
        .exec(
          `SELECT chat_id, msg_id, ts_ms, day, sender_id, sender_name, from_me, body, quote_msg_id, edited_at, deleted
           FROM messages
           WHERE chat_id = ? AND day = ?
           ORDER BY ts_ms ASC`,
          row.chat_id,
          row.day,
        )
        .toArray();
      if (msgRows.length === 0) continue;
      const hydrated = this.#hydrateMessages(row.chat_id, msgRows);
      const rendered = renderDayBrainItem({
        chat: { chatId: row.chat_id, kind: row.kind, name: row.name, epoch: row.epoch },
        day: row.day,
        messages: hydrated,
        wiki: cfg.wiki,
        origin: "signal-chute",
      });
      snapshots.push({ ...rendered, revision: row.revision });
    }

    return {
      ready: true,
      brain: cfg.brain,
      wiki: cfg.wiki,
      paused: cfg.paused,
      snapshots,
    };
  }

  brain_sync_check({ brain, wiki, items }) {
    const cfg = this.#config();
    if (cfg.paused || !brain || !wiki || cfg.brain !== brain || cfg.wiki !== wiki) return { allowed: [] };
    const allowed = items.filter(item => this.ctx.storage.sql.exec(
      `SELECT 1 FROM chats c JOIN brain_day_state b ON b.chat_id = c.chat_id
       WHERE c.chat_id = ? AND c.opted_in = 1 AND c.send_to_brain = 1 AND c.epoch = ?
       AND b.day = ? AND b.revision = ? AND b.dirty = 1`, item.chatId, item.epoch, item.day, item.revision,
    ).toArray().length);
    return { allowed };
  }

  record_brain_sync(input = {}, call) {
    if (!call?.selfJob) throw new Error("Only the archive’s own job may acknowledge delivery");
    const cfg = this.#config();
    if (input.brain !== cfg.brain || input.wiki !== cfg.wiki) return { ok: true, updated: 0 };
    const now = Date.now();
    const sql = this.ctx.storage.sql;
    if (input.error) {
      this.#set("last_brain_error", cleanLine(input.error).slice(0, 400));
    }
    const synced = Array.isArray(input.synced) ? input.synced : [];
    let updated = 0;
    for (const s of synced) {
      const chat = sql.exec("SELECT epoch, opted_in, send_to_brain FROM chats WHERE chat_id = ?", s.chatId).toArray()[0];
      if (!chat || chat.opted_in !== 1 || chat.send_to_brain !== 1 || Number(chat.epoch) !== Number(s.epoch)) {
        continue;
      }
      const changed = sql.exec(
        `UPDATE brain_day_state
         SET dirty = 0, last_hash = ?, last_commit = ?, last_path = ?, last_synced_at = ?
         WHERE chat_id = ? AND day = ? AND revision = ? AND dirty = 1 RETURNING day`,
        s.contentHash,
        s.commit,
        s.path || null,
        now,
        s.chatId,
        s.day,
        s.revision,
      ).toArray();
      updated += changed.length;
    }
    if (updated > 0) {
      this.#set("last_brain_sync_at", String(now));
      if (!input.error) this.#set("last_brain_error", null);
    }
    return { ok: true, updated };
  }

  async sync_brain(input = {}, job) {
    if (job.via !== "cron") return { ignored: "only its cron trigger" };
    const plan = await job.call("brain_sync_plan", {
      chatId: input.chatId || null,
      limit: INGEST_BATCH_MAX,
    });
    if (!plan.ready) {
      return { ok: true, skipped: true, reason: plan.reason, sent: 0 };
    }
    if (plan.paused) {
      return { ok: true, skipped: true, reason: "paused", sent: 0 };
    }
    if (!Array.isArray(plan.snapshots) || plan.snapshots.length === 0) {
      return { ok: true, sent: 0, created: 0, skippedDuplicate: 0 };
    }

    // Batch within Brain ingest byte & count limits.
    const batches = [];
    let cur = [];
    let curBytes = 0;
    for (const snap of plan.snapshots) {
      const size = utf8Bytes(JSON.stringify(snap.item));
      if (cur.length > 0 && (cur.length >= INGEST_BATCH_MAX || curBytes + size > INGEST_BATCH_MAX_BYTES)) {
        batches.push(cur);
        cur = [];
        curBytes = 0;
      }
      cur.push(snap);
      curBytes += size;
    }
    if (cur.length > 0) batches.push(cur);

    let totalCreated = 0;
    let totalDup = 0;
    const synced = [];

    for (const planned of batches) {
      const items = planned.map(({ chatId, day, epoch, revision }) => ({ chatId, day, epoch, revision }));
      const { allowed } = await job.call("brain_sync_check", { brain: plan.brain, wiki: plan.wiki, items });
      const batch = planned.filter(s => allowed.some(a =>
        a.chatId === s.chatId && a.day === s.day && a.epoch === s.epoch && a.revision === s.revision));
      if (!batch.length) continue;
      let res;
      try {
        res = await job.invoke(
          plan.brain,
          "ingest",
          { items: batch.map((s) => s.item) },
          { wait: true, noRetry: true },
        );
      } catch (err) {
        const msg = cleanLine(`Brain ingest failed: ${err?.message || err}. Ensure \`fragment grant add <this-chute> ${plan.brain} ingest\` is granted.`).slice(0, 400);
        await job.call("record_brain_sync", { brain: plan.brain, wiki: plan.wiki, synced, error: msg });
        throw new Error(msg);
      }
      const checked = verifyIngestBatch(res, batch.length);
      if (!checked.ok) {
        const reason = cleanLine(checked.reason).slice(0, 400);
        await job.call("record_brain_sync", { brain: plan.brain, wiki: plan.wiki, synced, error: reason });
        throw new Error(reason);
      }
      totalCreated += checked.created;
      totalDup += checked.skippedDuplicate;
      for (let i = 0; i < batch.length; i++) {
        synced.push({
          chatId: batch[i].chatId,
          day: batch[i].day,
          epoch: batch[i].epoch,
          contentHash: batch[i].contentHash,
          revision: batch[i].revision,
          commit: checked.perItem[i].commit,
          path: checked.perItem[i].path,
        });
      }
    }

    await job.call("record_brain_sync", { brain: plan.brain, wiki: plan.wiki, synced, error: null });
    return {
      ok: true,
      sent: synced.length,
      created: totalCreated,
      skippedDuplicate: totalDup,
    };
  }

  // ---- Hosted SignalReader inbox trigger ----

  async intake({ record } = {}, job) {
    if (job.via !== "channel") return { ignored: "only its inbox trigger" };
    const { chatId, epoch, iv, data } = record?.body?.payload || {};
    const grant = JSON.parse(this.#get("bridge:" + chatId));
    if (!grant || grant.epoch !== epoch) return { ignored: "conversation no longer shared" };
    const decode = value => Uint8Array.from(atob(value), c => c.charCodeAt(0));
    const key = await crypto.subtle.importKey("raw", decode(grant.key), "AES-GCM", false, ["decrypt"]);
    const bytes = await crypto.subtle.decrypt({ name: "AES-GCM", iv: new Uint8Array(iv) }, key, decode(data));
    const event = JSON.parse(new TextDecoder().decode(bytes));
    if (event.chatId !== chatId || event.epoch !== epoch) throw new Error("Wrong Signal conversation");
    return job.call("bridge_ingest_events", { events: [event] });
  }
}
