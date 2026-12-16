// Hosted read-only Signal linked-device container daemon.
//
// Security invariants:
// - Zero outbound Signal messaging: never invokes `send`, `sendReaction`, or
//   any user-content send RPC.
// - Local opt-in filtering inside the container: drops unchecked chats,
//   Note to Self, disappearing messages (`expiresInSeconds > 0`), and
//   view-once messages in memory before anything leaves the container.
// - Unlinks local attachment files for every message after processing (and
//   immediately for dropped messages).
// - Communicates with its owning `SignalReader` Durable Object solely through
//   the intercepted `http://signal.fragment.internal` egress.

import { execFile, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { pathToFileURL } from "node:url";
import readline from "node:readline";

const DATA_DIR = process.env.SIGNAL_DATA_DIR || "/data/signal-cli";
const PORT = Number(process.env.SIGNAL_PORT || 8080);
const EGRESS = (process.env.SIGNAL_EGRESS || "http://signal.fragment.internal").replace(/\/$/, "");
const DEVICE_NAME = process.env.SIGNAL_DEVICE_NAME || "Finite Signal";
// A base64 chunk, sealed and base64-encoded again, must fit a 64 KiB inbox record.
const CHUNK_RAW_BYTES = 33_000;
const ATTACHMENT_MAX_BYTES = 4 * 1024 * 1024;
const SAVE_INTERVAL_MS = 60_000;
const DIR_REFRESH_MS = 180_000;
const SETTLE_POLL_MS = 2_500;
const RPC_TIMEOUT_MS = 8_000;
const GROUP_BATCH_SIZE = 5;
const GROUP_BATCH_TIMEOUT_MS = 30_000;
const DELIVERY_RETRIES = [1000, 3000, 8000, 20000, 45000];
const retryDelay = ms => Number(process.env.SIGNAL_RETRY_MS) || ms;
const deliveries = [];
let deliveryTimer = null;
let subscribed = false;
let subscribing = false;
let subscriptionTimer = null;

let mode = "idle"; // idle | restoring | linking | qr | finishing | running | error
let currentOffer = null;
let linkedAccount = null;
let selfIds = new Set();
let allowlist = new Map();
let nameMap = new Map();
const published = new Map();
const publishedRows = new Map();
const knownGroups = new Map();
const groupBackoff = new Map();
const inFlight = new Map();
let contactsRunning = false;
let contactsPending = false;
let groupsRunning = false;
let groupsPending = false;
let dbFailures = 0;
let linking = null;
let booting = null;
let rpcProc = null;
let rpcId = 1;
const pendingRpc = new Map();
let saveTimer = null;
let dirTimer = null;
let refreshTimer = null;
let settleTimer = null;
let settleUntil = 0;
let saving = false;
let dirtyState = false;

function log(msg, extra) {
  console.log(JSON.stringify({ signal_reader: msg, ...(extra || {}) }));
}

export function chunkBufferB64(buf, rawChunkBytes = CHUNK_RAW_BYTES) {
  const bytes = Buffer.isBuffer(buf) ? buf : Buffer.from(buf);
  const step = Math.max(3, Math.floor(rawChunkBytes / 3) * 3);
  const chunks = [];
  for (let off = 0; off < bytes.length; off += step) {
    chunks.push(bytes.subarray(off, off + step).toString("base64"));
  }
  return chunks;
}

export function sha256Hex(buf) {
  return createHash("sha256").update(buf).digest("hex");
}

function encodeQrMatrix(uri) {
  const res = spawnSync("qrencode", ["-t", "ASCII", "-m", "0", uri], { encoding: "utf8" });
  if (res.status !== 0 || !res.stdout) return null;
  const lines = res.stdout.split(/\r?\n/).filter((l) => l.length > 0);
  if (lines.length < 17) return null;
  const size = lines.length;
  const rows = [];
  for (const line of lines) {
    let row = "";
    for (let i = 0; i < line.length; i += 2) row += line[i] === "#" ? "1" : "0";
    if (row.length !== size) return null;
    rows.push(row);
  }
  return { size, dark: rows.join("") };
}

// Intercepts match Host. Use the deployment's measured address to avoid
// public DNS for .internal (docs/computers.md, "The platform's names").
function egress(pathname, method, body, type = "application/json") {
  const url = new URL(EGRESS + pathname);
  const pin = process.env.SIGNAL_INTERNAL_PIN;
  return new Promise((resolve, reject) => {
    const req = http.request(url, {
      method, headers: { "content-type": type },
      ...(pin && url.hostname === "signal.fragment.internal" ? {
        family: 4, lookup: (_, opts, done) => opts?.all ? done(null, [{ address: pin, family: 4 }]) : done(null, pin, 4),
      } : {}),
    }, res => {
      const chunks = [];
      res.on("data", chunk => chunks.push(chunk));
      res.on("error", reject);
      res.on("end", () => {
        if (pathname === "/save" && res.statusCode === 404 && method === "GET") return resolve(null);
        if (res.statusCode >= 300) return reject(Object.assign(new Error("Signal callback refused: " + res.statusCode), { status: res.statusCode }));
        resolve(Buffer.concat(chunks));
      });
    });
    req.setTimeout(15_000, () => req.destroy(new Error("Signal callback timed out")));
    req.on("error", reject);
    req.end(body);
  });
}

async function egressJson(pathname, body, method = "POST") {
  const bytes = await egress(pathname, method, method === "GET" ? undefined : JSON.stringify(body));
  return JSON.parse(bytes.toString() || "{}");
}

async function restoreSave() {
  const buf = await egress("/save", "GET");
  if (!buf) return false;
  if (spawnSync("tar", ["-xzf", "-", "-C", DATA_DIR], { input: buf }).status !== 0) throw new Error("Restore failed");
  return true;
}

async function persistSave(force = false) {
  if (saving || (!force && !dirtyState) || !linkedAccount) return;
  saving = true;
  dirtyState = false;
  const tmp = path.join(DATA_DIR, "../signal-save.tar.gz");
  try {
    // Exclude volatile downloaded attachments directory from credential snapshot.
    // Compressing a large account must not block the HTTP or RPC event loop.
    const tar = spawn("tar", ["--exclude=./attachments", "--exclude=attachments", "-czf", tmp, "-C", DATA_DIR, "."], { stdio: "ignore" });
    const [status] = await once(tar, "close");
    if (status !== 0) throw new Error("Snapshot interrupted");
    await egress("/save", "PUT", await fs.promises.readFile(tmp), "application/gzip");
  } catch {
    dirtyState = true;
    log("save.failed");
  } finally {
    try { fs.unlinkSync(tmp); } catch { /* ignore */ }
    saving = false;
  }
}

async function pushOffer(offer) {
  currentOffer = { ...offer, updatedAt: Date.now() };
  const sent = currentOffer;
  while (sent === currentOffer) {
    try { await egressJson("/link-offer", sent); return; }
    catch { log("offer.retry"); await new Promise(resolve => setTimeout(resolve, 1000)); }
  }
}

function messageParts(envelope) {
  const dataMsg = envelope?.dataMessage || null;
  const syncSent = envelope?.syncMessage?.sentMessage || null;
  const editEnvelope = envelope?.editMessage || syncSent?.editMessage || null;
  const payload = dataMsg || editEnvelope?.dataMessage || syncSent || null;
  return { syncSent, editEnvelope, payload };
}

function resolveConversation(envelope, selfIds, syncSent, payload) {
  const isSelf = (id) => Boolean(id && selfIds.has(String(id).toLowerCase()));

  const groupId = payload?.groupInfo?.groupId || payload?.groupV2?.id || null;
  if (groupId) {
    return {
      chatId: `group:${groupId}`,
      kind: "group",
      isNoteToSelf: false,
      fromMe: Boolean(syncSent) || isSelf(envelope?.sourceUuid || envelope?.sourceNumber || envelope?.source),
    };
  }
  if (syncSent) {
    const dest = syncSent.destinationUuid || syncSent.destinationNumber || syncSent.destination || null;
    if (!dest) return null;
    return { chatId: `dm:${dest}`, kind: "dm", isNoteToSelf: isSelf(dest), fromMe: true };
  }
  const src = envelope?.sourceUuid || envelope?.sourceNumber || envelope?.source || null;
  if (!src) return null;
  return { chatId: `dm:${src}`, kind: "dm", isNoteToSelf: isSelf(src), fromMe: false };
}

function makeMsgId(authorId, tsMs) {
  return `${String(authorId || "unknown")}:${Number(tsMs)}`;
}

export function normalizeEnvelope(envelope, { selfIds, allowlist, nameMap, attachmentDir = path.join(DATA_DIR, "attachments") }) {
  const { syncSent, editEnvelope, payload: activeMsg } = messageParts(envelope);
  const conv = resolveConversation(envelope, selfIds, syncSent, activeMsg);
  if (!activeMsg) return { dropped: "empty", events: [], files: [] };

  const rawAtts = Array.isArray(activeMsg.attachments) ? activeMsg.attachments : [];
  const attachmentPath = id => id && path.basename(String(id)) === String(id) && id !== "." && id !== ".."
    ? path.join(attachmentDir, String(id)) : null;
  const files = rawAtts.map(a => attachmentPath(a?.id)).filter(Boolean);

  if (!conv || conv.isNoteToSelf) return { dropped: "excluded", events: [], files };
  const allowed = allowlist.get(conv.chatId);
  if (!allowed) return { dropped: "not_opted_in", events: [], files };

  if (Number(activeMsg.expiresInSeconds || 0) > 0 || Boolean(activeMsg.viewOnce)) {
    return { dropped: "ephemeral", events: [], files };
  }

  const epoch = Number(allowed.epoch || 1);
  const senderId = conv.fromMe
    ? ([...selfIds][0] || linkedAccount || "self")
    : (envelope?.sourceUuid || envelope?.sourceNumber || envelope?.source || "unknown");
  const senderName = conv.fromMe
    ? "You"
    : (envelope?.sourceName || nameMap.get(senderId) || envelope?.sourceNumber || senderId);
  const tsMs = Number(activeMsg.timestamp || syncSent?.timestamp || envelope?.timestamp || Date.now());
  const events = [];

  if (activeMsg.reaction && typeof activeMsg.reaction === "object") {
    const rx = activeMsg.reaction;
    const targetAuthor = rx.targetAuthorUuid || rx.targetAuthorNumber || rx.targetAuthor || "";
    const targetTs = Number(rx.targetSentTimestamp || 0);
    if (targetAuthor && targetTs > 0) {
      events.push({
        kind: "reaction",
        chatId: conv.chatId,
        epoch,
        targetMsgId: makeMsgId(targetAuthor, targetTs),
        reactorId: senderId,
        reactorName: senderName,
        emoji: String(rx.emoji || ""),
        remove: Boolean(rx.isRemove),
        tsMs,
      });
    }
    return { dropped: null, events, files };
  }

  if (activeMsg.remoteDelete && typeof activeMsg.remoteDelete === "object") {
    const targetTs = Number(activeMsg.remoteDelete.timestamp || 0);
    if (targetTs > 0) {
      events.push({
        kind: "delete",
        chatId: conv.chatId,
        epoch,
        targetMsgId: makeMsgId(senderId, targetTs),
        tsMs,
      });
    }
    return { dropped: null, events, files };
  }

  if (editEnvelope && Number(editEnvelope.targetSentTimestamp || 0) > 0) {
    events.push({
      kind: "edit",
      chatId: conv.chatId,
      epoch,
      targetMsgId: makeMsgId(senderId, Number(editEnvelope.targetSentTimestamp)),
      body: String(activeMsg.message || ""),
      tsMs,
    });
    return { dropped: null, events, files };
  }

  const body = String(activeMsg.message || "");
  if (!body && rawAtts.length === 0) return { dropped: "empty", events: [], files };

  const msgId = makeMsgId(senderId, tsMs);
  let quoteMsgId = null;
  if (activeMsg.quote && Number(activeMsg.quote.id || 0) > 0) {
    const qAuthor = activeMsg.quote.authorUuid || activeMsg.quote.authorNumber || activeMsg.quote.author || "";
    if (qAuthor) quoteMsgId = makeMsgId(qAuthor, Number(activeMsg.quote.id));
  }

  const attachmentsMeta = [];
  const chunkEvents = [];
  for (let i = 0; i < rawAtts.length; i++) {
    const a = rawAtts[i];
    const attId = String(a.id || `${msgId}-att-${i}`);
    const filePath = attachmentPath(a.id);
    let buf = null;
    if (filePath && fs.existsSync(filePath)) {
      const stat = fs.statSync(filePath);
      if (stat.size <= ATTACHMENT_MAX_BYTES) buf = fs.readFileSync(filePath);
    }
    const sizeBytes = buf ? buf.length : Number(a.size || 0);
    const chunks = buf ? chunkBufferB64(buf) : [];
    const sha = buf ? sha256Hex(buf) : null;

    attachmentsMeta.push({
      id: attId,
      filename: a.filename || null,
      contentType: String(a.contentType || "application/octet-stream"),
      sizeBytes,
      width: a.width ?? null,
      height: a.height ?? null,
      voiceNote: Boolean(a.isVoiceNote ?? a.voiceNote),
      caption: a.caption || null,
      sha256: sha,
      totalChunks: chunks.length,
    });
    for (let ci = 0; ci < chunks.length; ci++) {
      chunkEvents.push({
        kind: "attachment_chunk",
        chatId: conv.chatId,
        epoch,
        attachmentId: attId,
        chunkIndex: ci,
        totalChunks: chunks.length,
        dataB64: chunks[ci],
      });
    }
  }

  events.push({
    kind: "message",
    chatId: conv.chatId,
    epoch,
    msgId,
    tsMs,
    senderId,
    senderName,
    fromMe: conv.fromMe,
    body,
    quoteMsgId,
    expiresInSeconds: 0,
    viewOnce: false,
    ...(attachmentsMeta.length > 0 ? { attachments: attachmentsMeta } : {}),
  });
  events.push(...chunkEvents);
  return { dropped: null, events, files };
}

function sendRpc(method, params = {}, timeoutMs = method === "finishLink" ? 150_000 : RPC_TIMEOUT_MS) {
  return new Promise((resolve, reject) => {
    if (!rpcProc || rpcProc.killed) return reject(new Error("signal-cli rpc not running"));
    const id = String(rpcId++);
    // finishLink waits up to two minutes for the user to scan the QR.
    const timeout = setTimeout(() => {
      pendingRpc.delete(id);
      reject(new Error("Signal RPC timed out: " + method));
    }, timeoutMs);
    pendingRpc.set(id, { resolve, reject, timeout });
    rpcProc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", method, params, id })}\n`);
  });
}

function findAccountDb(account) {
  const dataRoot = path.join(DATA_DIR, "data");
  try {
    const stored = JSON.parse(fs.readFileSync(path.join(dataRoot, "accounts.json"), "utf8"));
    for (const a of stored?.accounts || []) {
      if (a.path && (a.number === account || a.uuid === account || a.aci === account)) {
        const candidate = path.join(dataRoot, `${a.path}.d`, "account.db");
        if (fs.existsSync(candidate)) return candidate;
      }
    }
  } catch { /* fall through to directory scan */ }
  try {
    const dbs = fs.readdirSync(dataRoot)
      .filter(name => name.endsWith(".d"))
      .map(name => path.join(dataRoot, name, "account.db"))
      .filter(p => fs.existsSync(p));
    if (dbs.length === 1) return dbs[0];
  } catch { /* no data directory yet */ }
  return null;
}

function querySqlite(dbPath, sql) {
  return new Promise((resolve, reject) => {
    execFile("sqlite3", ["-readonly", "-json", "-cmd", ".timeout 2000", dbPath, sql], {
      maxBuffer: 8 * 1024 * 1024,
      timeout: 5_000,
    }, (err, stdout) => {
      if (err) return reject(err);
      const out = String(stdout || "").trim();
      if (!out) return resolve([]);
      try { resolve(JSON.parse(out)); }
      catch (parseErr) { reject(parseErr); }
    });
  });
}

function normalizeGroupRows(groups) {
  const out = [];
  for (const g of groups || []) {
    if (g.id && g.isMember !== false && g.isBlocked !== true) out.push({
      chatId: `group:${g.id}`, kind: "group", name: g.name || "Signal group",
      memberCount: Array.isArray(g.members) ? g.members.length : null,
    });
  }
  return out;
}

async function mergeAndPublishGroups(groups) {
  const normalized = normalizeGroupRows(groups);
  for (const chat of normalized) knownGroups.set(chat.chatId, chat);
  if (normalized.length) await publish("group", normalized);
}

// Read contacts straight from signal-cli's local SQLite account.db so the
// picker shows them in ~2s instead of waiting minutes for ProfileHelper's
// synchronous HTTPS profile fetches across every contact.
async function syncContactsFromDb(dbPath, followUp = false) {
  if (!linkedAccount || mode !== "running") return;
  if (contactsRunning) {
    if (followUp) contactsPending = true;
    return;
  }
  contactsRunning = true;
  try {
    do {
      contactsPending = false;
      const rows = await querySqlite(
        dbPath,
        `SELECT aci, number, username, given_name, family_name, nick_name,
                nick_name_given_name, nick_name_family_name,
                profile_given_name, profile_family_name
         FROM recipient
         WHERE blocked = 0 AND hidden = 0`,
      );
      dbFailures = 0;
      const chats = [];
      for (const c of rows) {
        const id = c.aci || c.number;
        if (!id || [c.aci, c.number].some(value => value && selfIds.has(value))) continue;
        const given = [c.given_name, c.family_name].filter(Boolean).join(" ").trim();
        const nick = c.nick_name || [c.nick_name_given_name, c.nick_name_family_name].filter(Boolean).join(" ").trim();
        const prof = [c.profile_given_name, c.profile_family_name].filter(Boolean).join(" ").trim();
        const name = nick || given || prof || c.username || c.number;
        if (!name) continue;
        nameMap.set(id, name);
        chats.push({ chatId: `dm:${id}`, kind: "dm", name });
      }
      if (linkedAccount && mode === "running") await publish("dm", chats);
    } while (contactsPending && linkedAccount && mode === "running");
  } catch {
    dbFailures += 1;
    log("contacts_db.failed");
  } finally {
    contactsRunning = false;
  }
}

function recordGroupFailure(ids) {
  const now = Date.now();
  for (const gid of ids) {
    const tries = (groupBackoff.get(gid)?.tries || 0) + 1;
    const delay = tries === 1 ? 15_000 : tries === 2 ? 45_000 : 120_000;
    groupBackoff.set(gid, { tries, until: now + delay });
  }
}

// Group V2 titles live encrypted on Signal's group server until filled once.
// Resolving the first group individually then small batches of 5 streams the
// first group immediately while avoiding timeouts and Signal 429 storms.
async function syncGroupsFromDb(dbPath, followUp = false) {
  if (!linkedAccount || mode !== "running") return;
  if (groupsRunning) {
    if (followUp) groupsPending = true;
    return;
  }
  groupsRunning = true;
  try {
    do {
      groupsPending = false;
      const account = linkedAccount;
      const v2 = await querySqlite(
        dbPath,
        `SELECT hex(group_id) AS id_hex, group_data IS NOT NULL AS ready
         FROM group_v2
         WHERE blocked = 0 AND permission_denied = 0
         ORDER BY _id DESC`,
      );
      dbFailures = 0;

      const now = Date.now();
      const unresolved = [];
      const missingReady = [];
      for (const g of v2) {
        if (!g.id_hex) continue;
        const id = Buffer.from(g.id_hex, "hex").toString("base64");
        if (g.ready) {
          groupBackoff.delete(id);
          if (!publishedRows.has(`group:${id}`)) missingReady.push(id);
        } else if ((groupBackoff.get(id)?.until || 0) <= now) {
          unresolved.push(id);
        }
      }

      let cursor = 0;
      while (cursor < unresolved.length && linkedAccount === account && mode === "running") {
        // Resolve the very first group by itself so the UI shows a group immediately.
        const step = !published.has("group") && cursor === 0 ? 1 : GROUP_BATCH_SIZE;
        const batch = unresolved.slice(cursor, cursor + step);
        cursor += batch.length;
        try {
          const groups = await sendRpc("listGroups", { account, groupId: batch }, GROUP_BATCH_TIMEOUT_MS);
          if (linkedAccount !== account) return;
          const seen = new Set((groups || []).map(g => g.id).filter(Boolean));
          for (const gid of seen) groupBackoff.delete(gid);
          const failed = batch.filter(gid => !seen.has(gid));
          if (failed.length) recordGroupFailure(failed);
          await mergeAndPublishGroups(groups);
        } catch (err) {
          if (revoked(err)) { lostLink(); return; }
          recordGroupFailure(batch);
          log("listGroups.batch_failed");
        }
      }

      const stillPending = await querySqlite(
        dbPath,
        `SELECT COUNT(*) AS n FROM group_v2 WHERE blocked = 0 AND permission_denied = 0 AND group_data IS NULL`,
      ).then(rows => Number(rows[0]?.n || 0)).catch(() => 0);

      if (stillPending <= GROUP_BATCH_SIZE && linkedAccount === account && mode === "running") {
        try {
          const groups = await sendRpc("listGroups", { account }, GROUP_BATCH_TIMEOUT_MS);
          if (linkedAccount === account) await mergeAndPublishGroups(groups);
        } catch (err) {
          if (revoked(err)) { lostLink(); return; }
          log("listGroups.failed");
        }
      } else if (missingReady.length && linkedAccount === account && mode === "running") {
        // Never hide already-resolved groups behind 6+ failing unresolved groups.
        for (let i = 0; i < missingReady.length && linkedAccount === account && mode === "running"; i += GROUP_BATCH_SIZE) {
          const batch = missingReady.slice(i, i + GROUP_BATCH_SIZE);
          try {
            const groups = await sendRpc("listGroups", { account, groupId: batch }, GROUP_BATCH_TIMEOUT_MS);
            if (linkedAccount === account) await mergeAndPublishGroups(groups);
          } catch (err) {
            if (revoked(err)) { lostLink(); return; }
            log("listGroups.ready_failed");
          }
        }
      }
    } while (groupsPending && linkedAccount && mode === "running");
  } catch {
    dbFailures += 1;
    log("groups_db.failed");
  } finally {
    groupsRunning = false;
  }
}

function revoked(error) {
  return /unregistered|not registered|authorization failed|unauthori[sz]ed|authorizationfailed|authentication failed|\b401\b|403 forbidden|user is not registered/i.test(String(error));
}

function lostLink(message = "This device was unlinked in Signal.") {
  if (mode === "revoked") return;
  mode = "revoked";
  linkedAccount = null;
  subscribed = false;
  clearTimeout(subscriptionTimer);
  clearTimeout(deliveryTimer);
  deliveries.length = 0;
  allowlist.clear();
  knownGroups.clear();
  published.clear();
  publishedRows.clear();
  groupBackoff.clear();
  contactsPending = false;
  groupsPending = false;
  dbFailures = 0;
  clearInterval(saveTimer);
  clearInterval(dirTimer);
  clearTimeout(refreshTimer);
  clearInterval(settleTimer);
  settleTimer = null;
  void pushOffer({ state: "revoked", message });
}

// signal-cli runs stdin requests on separate threads. Keep one outstanding
// call per method, including the write back to the picker. A slow profile
// lookup must never hold up groups (or vice versa).
async function poll(method, params = {}, consume, followUp = false) {
  if (!linkedAccount || mode !== "running") return;
  if (inFlight.has(method)) {
    // Timer ticks can be skipped. An envelope arriving after the read
    // started, or the last full scan, needs one fresh pass after it.
    if (followUp) inFlight.set(method, { ...params, ...inFlight.get(method) });
    return;
  }
  do {
    inFlight.set(method, null);
    try {
      const result = await sendRpc(method, { account: linkedAccount, ...params });
      if (linkedAccount && consume) await consume(result);
    } catch (err) {
      if (revoked(err)) lostLink();
      else log(method + ".failed");
    }
    params = inFlight.get(method);
  } while (linkedAccount && params);
  inFlight.delete(method);
}

async function publish(kind, chats) {
  // The owner upserts by chatId. Send only newly discovered or changed rows,
  // and mark them published only after acknowledgment so failures stay retryable.
  const changed = [];
  const nextHashes = [];
  for (const chat of chats) {
    const hash = sha256Hex(JSON.stringify(chat));
    if (publishedRows.get(chat.chatId) === hash) continue;
    changed.push(chat);
    nextHashes.push([chat.chatId, hash]);
  }
  if (!changed.length) return;
  await egressJson("/directory", { chats: changed });
  const first = !published.has(kind);
  for (const [chatId, hash] of nextHashes) publishedRows.set(chatId, hash);
  const count = [...publishedRows.keys()].filter(id => id.startsWith(kind === "group" ? "group:" : "dm:")).length;
  published.set(kind, { count });
  dirtyState = true;
  if (first) void persistSave(true);
}

function syncDirectory(allRecipients = false, followUp = allRecipients) {
  if (!linkedAccount || mode !== "running") return;
  const dbPath = dbFailures < 2 ? findAccountDb(linkedAccount) : null;
  if (dbPath) {
    void syncContactsFromDb(dbPath, followUp);
    void syncGroupsFromDb(dbPath, followUp);
    return;
  }
  void poll("listGroups", {}, groups => mergeAndPublishGroups(groups), followUp);
  // 0.14.11 waits on missing/stale profiles. Include non-contacts on
  // the final and periodic passes, not on every short poll.
  void poll("listContacts", allRecipients ? { allRecipients } : {}, contacts => {
    const chats = [];
    for (const c of contacts) {
      if (c.isBlocked || c.isHidden) continue;
      const id = c.uuid || c.aci || c.number;
      if (!id || [id, c.number].some(value => selfIds.has(value))) continue;
      const name = c.name || c.profileName || [c.profile?.givenName, c.profile?.familyName].filter(Boolean).join(" ") || c.givenName || c.nickName || c.username || c.number;
      if (!name) continue;
      nameMap.set(id, name);
      chats.push({ chatId: `dm:${id}`, kind: "dm", name });
    }
    return publish("dm", chats);
  }, followUp);
}

// Contacts and groups arrive in separate batches, sometimes without a
// receive notification. A manual refresh can extend the link window.
function settleDirectory(duration, { requestSyncNow = true, freshLink = false } = {}) {
  if (mode !== "running") return;
  settleUntil = Math.max(settleUntil, Date.now() + duration);
  if (requestSyncNow) void poll("sendSyncRequest");
  syncDirectory(false, true);
  void poll("listDevices");
  if (settleTimer) return;
  let ticks = 0;
  settleTimer = setInterval(() => {
    ticks += 1;
    const final = Date.now() >= settleUntil;
    if (final) {
      clearInterval(settleTimer);
      settleTimer = null;
    }
    // If either contacts or groups are still missing after ~5s, send one recovery sync request.
    if (ticks === 2 && (freshLink ? (!published.has("dm") || !published.has("group")) : !published.size)) {
      void poll("sendSyncRequest");
    }
    syncDirectory(final, final);
  }, SETTLE_POLL_MS);
}

function refreshSoon() {
  if (refreshTimer) return;
  refreshTimer = setTimeout(() => {
    refreshTimer = null;
    syncDirectory(false, true);
  }, 500);
}

function setAllowed(chats) {
  allowlist = new Map(chats.map(c => [c.chatId, c]));
}

// Only the head batch drains. A retry resumes at its first unconfirmed event.
async function deliver(attempt = 0) {
  while (linkedAccount && deliveries.length) {
    const batch = deliveries[0];
    const event = batch[0];
    if (allowlist.get(event.chatId)?.epoch !== event.epoch) {
      deliveries.shift();
      continue;
    }
    try {
      await egressJson("/events", { events: [event] });
      batch.shift();
      attempt = 0;
    } catch (error) {
      if (!linkedAccount) return;
      const transient = !error.status || [408, 429].includes(error.status) || error.status >= 500;
      if (transient && attempt < DELIVERY_RETRIES.length) {
        deliveryTimer = setTimeout(() => deliver(attempt + 1), retryDelay(DELIVERY_RETRIES[attempt]));
        return;
      }
      log("events.failed");
      deliveries.shift();
      attempt = 0;
      continue;
    }
    if (!batch.length) deliveries.shift();
  }
}

async function receive(params) {
  const { account, envelope, error } = params?.result || params || {};
  if (error && revoked(JSON.stringify(error))) return lostLink();
  if (!linkedAccount || !envelope || (account && !selfIds.has(account))) return;
  dirtyState = true;
  if (envelope.syncMessage) refreshSoon();
  const { events, files } = normalizeEnvelope(envelope, { selfIds, allowlist, nameMap });
  // Normalization has already read the bytes. Retries need no files.
  for (const file of files) try { fs.unlinkSync(file); } catch { /* already removed */ }
  if (!events.length) return;
  if (deliveries.length >= 128) return log("events.queue_full");
  deliveries.push(events);
  if (deliveries.length === 1) await deliver();
}

function spawnRpc() {
  const proc = rpcProc = spawn("signal-cli", [
    "--config", DATA_DIR, "--output=json", "jsonRpc",
    "--ignore-avatars", "--ignore-stories", "--ignore-stickers", "--receive-mode=manual",
  ], {
    stdio: ["pipe", "pipe", "pipe"],
  });
  // Never log phone numbers, message contents or provisioning URIs.
  proc.stderr.on("data", chunk => {
    const text = String(chunk);
    if (linkedAccount && revoked(text)) lostLink();
    else if (mode === "qr" && /linking in progress/i.test(text)) {
      mode = "finishing";
      void pushOffer({ state: "linking" });
    }
  });
  proc.stdin.on("error", () => proc.kill());
  proc.on("error", () => log("rpc.failed"));
  proc.on("close", () => {
    if (rpcProc !== proc) return;
    rpcProc = null;
    for (const p of pendingRpc.values()) {
      clearTimeout(p.timeout);
      p.reject(new Error("signal-cli closed"));
    }
    pendingRpc.clear();
    // A failed JVM must not leave a healthy-looking server with a dead reader.
    if (mode !== "revoked") process.exit(1);
  });
  readline.createInterface({ input: proc.stdout }).on("line", line => {
    let msg;
    try { msg = JSON.parse(line); } catch { return; }
    const pending = pendingRpc.get(String(msg.id));
    if (pending) {
      clearTimeout(pending.timeout);
      pendingRpc.delete(String(msg.id));
      if (msg.error) pending.reject(new Error(msg.error.message || "Signal RPC failed"));
      else pending.resolve(msg.result);
    } else if (msg.method === "receive") {
      receive(msg.params).catch(() => log("receive.failed"));
    }
  });
}

async function ensureSubscribed() {
  if (!linkedAccount || subscribed || subscribing) return;
  subscribing = true;
  clearTimeout(subscriptionTimer);
  try {
    for (let i = 0; i < 3 && linkedAccount; i++) {
      try {
        await sendRpc("subscribeReceive", { account: linkedAccount });
        if (linkedAccount) subscribed = true;
        return;
      } catch (error) {
        if (revoked(error)) return lostLink();
        if (i < 2) await new Promise(resolve => setTimeout(resolve, retryDelay(250 * (i + 1))));
      }
    }
    if (linkedAccount) {
      log("subscribe.failed");
      subscriptionTimer = setTimeout(ensureSubscribed, retryDelay(5000));
    }
  } finally {
    subscribing = false;
  }
}

async function connected({ number, aci, uuid }, { freshLink = false, allowlistReady = Promise.resolve() } = {}) {
  const account = number || aci || uuid;
  if (!account) throw new Error("Signal returned no account");
  // Both finishLink and listAccounts return `number` for numbered accounts and
  // `aci` for numberless accounts, so hashing `account` stays stable on restart.
  const fingerprint = sha256Hex(account);
  if (process.env.SIGNAL_ACCOUNT && process.env.SIGNAL_ACCOUNT !== fingerprint) {
    return lostLink("Reconnect with the same Signal account, or disconnect to start over.");
  }
  linkedAccount = account;
  const ids = [aci, uuid, number];
  try {
    const stored = JSON.parse(fs.readFileSync(path.join(DATA_DIR, "data", "accounts.json"), "utf8"));
    for (const a of stored?.accounts || []) {
      if (a.number === account || a.uuid === account || a.aci === account) ids.push(a.number, a.uuid, a.aci);
    }
  } catch { /* accounts.json may not exist yet or differ in layout */ }
  selfIds = new Set(ids.filter(Boolean).flatMap(v => [String(v), String(v).toLowerCase()]));
  dirtyState = true;
  // Completion has no dependency on an upload, contact sync or inbox.
  await pushOffer({ state: "linked", account: fingerprint, accountHint: number?.slice(-4) || null });
  if (!linkedAccount) return;
  // Ensure the allowlist is installed before subscribing to receive.
  await allowlistReady;
  if (!linkedAccount) return;
  // Subscribe before requesting sync so the primary phone's contact/group
  // response arrives on the open receiver and isn't missed.
  await ensureSubscribed();
  if (!linkedAccount) return;
  mode = "running";
  void persistSave(true);
  // finishDeviceLink already calls requestAllSyncData; avoid an immediate duplicate storm.
  settleDirectory(45_000, { requestSyncNow: !freshLink && !findAccountDb(account), freshLink });
  saveTimer = setInterval(() => persistSave(), SAVE_INTERVAL_MS);
  dirTimer = setInterval(() => {
    void ensureSubscribed();
    syncDirectory(true);
    void poll("listDevices");
    const before = allowlist;
    egressJson("/allowlist", null, "GET").then(({ chats }) => {
      if (linkedAccount && before === allowlist) setAllowed(chats);
    }).catch(() => log("allowlist.failed"));
  }, DIR_REFRESH_MS);
}

async function link() {
  currentOffer = null;
  mode = "linking";
  const { deviceLinkUri } = await sendRpc("startLink");
  const qr = encodeQrMatrix(deviceLinkUri);
  if (!qr) throw new Error("Could not encode QR");
  mode = "qr";
  await pushOffer({ state: "qr", qr });
  const account = await sendRpc("finishLink", { deviceLinkUri, deviceName: DEVICE_NAME });
  await connected(account, { freshLink: true });
}

async function boot() {
  mode = "restoring";
  const before = allowlist;
  const allowlistReady = egressJson("/allowlist", null, "GET").then(({ chats }) => {
    if (before === allowlist) setAllowed(chats);
  });
  allowlistReady.catch(() => {});
  const restored = await restoreSave();
  if (!rpcProc) spawnRpc();
  const accounts = await sendRpc("listAccounts");
  if (accounts.length) return connected(accounts[0], { freshLink: false, allowlistReady });
  await allowlistReady;
  if (restored) return lostLink();
  mode = "idle";
}

function warm() {
  if (!booting) booting = boot().catch(() => {
    booting = null;
    mode = "error";
    return pushOffer({ state: "error", message: "Couldn’t start Signal. Try again." });
  });
  return booting;
}

async function start() {
  await warm();
  if (!booting || !rpcProc || linkedAccount || linking || mode === "revoked") return;
  linking = link().catch(() => {
    const state = mode === "qr" ? "expired" : "error";
    mode = "error";
    return pushOffer({ state, message: state === "expired" ? "The QR code expired." : "Couldn’t create a QR code." });
  }).finally(() => { linking = null; });
}

const server = http.createServer(async (req, res) => {
  const json = (status, body) => {
    res.writeHead(status, { "content-type": "application/json" });
    res.end(JSON.stringify(body));
  };
  try {
    if (req.method === "GET" && req.url === "/health") return json(200, { mode, offer: currentOffer });
    if (req.method !== "POST") return json(404, {});
    if (req.url === "/start") {
      req.resume();
      void start();
      void poll("listDevices");
      return json(200, { offer: currentOffer });
    }
    if (req.url === "/allowlist") {
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      setAllowed(JSON.parse(Buffer.concat(chunks)).chats);
      return json(200, { ok: true });
    }
    if (req.url === "/refresh") {
      req.resume();
      if (mode === "running") void ensureSubscribed();
      groupBackoff.clear();
      settleDirectory(15_000, { requestSyncNow: true });
      return json(200, { chatsCount: (published.get("dm")?.count ?? 0) + (published.get("group")?.count ?? 0) });
    }
    return json(404, {});
  } catch { return json(500, { error: "Signal reader failed." }); }
});

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) server.listen(PORT, "0.0.0.0", () => {
  fs.mkdirSync(DATA_DIR, { recursive: true, mode: 0o700 });
  log("listening", { port: server.address().port });
  void warm();
});
