// Private Slack Channels Chute (FIN-1126):
// Polls a curated list of read-only Slack channels via the owner's lent
// `slack-user` connection (`Bearer {{SLACK_USER_TOKEN}}`, FIN-1101) and
// delivers normalized `source: "slack"` captures into a target Brain's
// `<wiki>/raw/slack/` via `job.invoke(brain, "ingest", { items }, { wait: true })`
// under an explicit per-target call grant (FIN-1121; docs/brain-ingest.md).
//
// Privacy & durability invariants:
// - This chute's own SQLite tables store zero raw Slack message bodies (only
//   config, watched channel cursors, tracked thread IDs, user display names,
//   and sync status). Note: the platform's Workflow supervisor temporarily
//   holds step results for replay while a run is in flight and deletes them
//   when the run finishes.
// - Per-channel cursors (`cursor_ts`) advance ONLY after every batch on a page
//   returns `rejected === 0` and confirmed non-null commit SHAs, only once a
//   full paginated sweep completes, and only when the channel's epoch/version
//   and destination config generation still match the run's plan.
import { DurableObject } from "cloudflare:workers";

export const DEFAULT_SLACK_API = "https://slack.com";
export const AUTH_HEADER = "Bearer {{SLACK_USER_TOKEN}}";

export const INGEST_BATCH_MAX = 16;
export const INGEST_BATCH_MAX_BYTES = 200_000;
export const ITEM_MARKDOWN_MAX_BYTES = 160_000;
export const TITLE_MAX_CHARS = 200;

export const CHANNELS_MAX = 64;
export const DIRECTORY_MAX = 500;
export const LIST_PAGES_MAX = 5;

export const STEP_BUDGET = 180;
// Conservative aggregate serialized step-result budget (well below the
// platform's 4 MiB total Workflow step-results ceiling, leaving room for
// JSON escaping, one in-flight fetch up to 1 MiB, and final checkpoint steps).
export const STEP_RESULT_BYTES_BUDGET = 1_800_000;
export const DEFAULT_LOOKBACK_DAYS = 30;
export const DEFAULT_MAX_PAGES_PER_CHANNEL = 3;
export const DEFAULT_PAGE_LIMIT = 50;
export const THREAD_PAGES_MAX = 5;
export const TRACKED_THREADS_PER_CHANNEL_MAX = 50;
export const THREAD_TRACK_WINDOW_MS = 14 * 24 * 60 * 60 * 1000;
export const THREAD_RECHECK_INTERVAL_MS = 10 * 60 * 1000;
export const THREAD_REFRESH_PER_CHANNEL_MAX = 5;
export const SLICE_MAX_MESSAGES = 40;
export const USER_LOOKUPS_PER_RUN_MAX = 25;
export const USER_CACHE_TTL_MS = 24 * 60 * 60 * 1000;
export const USER_CACHE_MAX = 2000;

const UTF8 = new TextEncoder();

const VALID_FRAGMENT_NAME = /^[a-z0-9][a-z0-9-]{0,61}--[a-z0-9]+$/;
const VALID_WIKI = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const RESERVED_WIKIS = new Set(["site", "applib"]);
const VALID_CHANNEL_ID = /^[CGD][A-Z0-9]{6,20}$/;
const VALID_SLACK_TS = /^\d{1,12}(?:\.\d{1,9})?$/;
const SAFE_EXTERNAL_ID = /^[A-Za-z0-9][A-Za-z0-9._:@-]{0,127}$/;

const SKIP_SUBTYPES = new Set([
  "channel_join",
  "channel_leave",
  "channel_archive",
  "channel_unarchive",
  "group_join",
  "group_leave",
  "group_archive",
  "group_unarchive",
  "tombstone",
  "message_deleted",
  "message_changed",
  "ekm_access_denied",
]);

const AUTH_ERRORS = new Set([
  "invalid_auth",
  "not_authed",
  "token_revoked",
  "token_expired",
  "account_inactive",
  "org_login_required",
  "ekm_access_denied",
]);

const CURSOR_ERRORS = new Set([
  "invalid_cursor",
  "cursor_expired",
]);

const CHANNEL_ACCESS_ERRORS = new Set([
  "channel_not_found",
  "not_in_channel",
  "is_archived",
  "missing_scope",
  "restricted_action",
]);

const THREAD_GONE_ERRORS = new Set([
  "thread_not_found",
  "message_not_found",
]);

function utf8Bytes(text) {
  return UTF8.encode(String(text)).byteLength;
}

function approxStepBytes(value) {
  try {
    return utf8Bytes(JSON.stringify(value ?? null));
  } catch {
    return 0;
  }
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

export function isValidSlackTs(ts) {
  return typeof ts === "string" && VALID_SLACK_TS.test(ts.trim());
}

export function compareSlackTs(a, b) {
  const [aSecStr, aFrac = ""] = String(a).trim().split(".");
  const [bSecStr, bFrac = ""] = String(b).trim().split(".");
  const aSec = BigInt(aSecStr || "0");
  const bSec = BigInt(bSecStr || "0");
  if (aSec !== bSec) return aSec < bSec ? -1 : 1;
  const len = Math.max(aFrac.length, bFrac.length);
  const aPad = aFrac.padEnd(len, "0");
  const bPad = bFrac.padEnd(len, "0");
  if (aPad === bPad) return 0;
  return aPad < bPad ? -1 : 1;
}

export function maxSlackTs(a, b) {
  if (!isValidSlackTs(a)) return isValidSlackTs(b) ? b.trim() : null;
  if (!isValidSlackTs(b)) return a.trim();
  return compareSlackTs(a, b) >= 0 ? a.trim() : b.trim();
}

export function minSlackTs(a, b) {
  if (!isValidSlackTs(a)) return isValidSlackTs(b) ? b.trim() : null;
  if (!isValidSlackTs(b)) return a.trim();
  return compareSlackTs(a, b) <= 0 ? a.trim() : b.trim();
}

export function slackTsToIso(ts) {
  if (!isValidSlackTs(ts)) return null;
  const [secStr, fracStr = ""] = ts.trim().split(".");
  const sec = Number(secStr);
  if (!Number.isFinite(sec) || sec <= 0) return null;
  const ms = Number(fracStr.slice(0, 3).padEnd(3, "0")) || 0;
  const d = new Date(sec * 1000 + ms);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

export function slackTsToUtcDate(ts) {
  const iso = slackTsToIso(ts);
  return iso ? iso.slice(0, 10) : null;
}

function slackTsToUtcLabel(ts) {
  const iso = slackTsToIso(ts);
  if (!iso) return String(ts);
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}

export function makePermalink(workspaceUrl, channelId, ts, threadTs = null) {
  if (!workspaceUrl || !channelId || !isValidSlackTs(ts)) return null;
  let origin;
  try {
    origin = new URL(workspaceUrl).origin;
  } catch {
    return null;
  }
  const p = ts.trim().replace(".", "");
  const base = `${origin}/archives/${encodeURIComponent(channelId)}/p${p}`;
  if (threadTs && isValidSlackTs(threadTs) && threadTs !== ts) {
    return `${base}?thread_ts=${encodeURIComponent(threadTs)}&cid=${encodeURIComponent(channelId)}`;
  }
  return base;
}

export function makeExternalId(kind, channelId, suffix) {
  const raw = `${kind}:${channelId}:${suffix}`
    .replace(/[^A-Za-z0-9._:@-]+/g, "_")
    .replace(/\.{2,}/g, ".")
    .replace(/\.conflict-/gi, "_conflict-");
  const clipped = raw.slice(0, 128);
  if (!SAFE_EXTERNAL_ID.test(clipped)) {
    throw new Error(`could not derive a safe externalId from ${JSON.stringify(raw)}`);
  }
  return clipped;
}

function unescapeSlackEntities(text) {
  return String(text ?? "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">");
}

export function formatSlackText(text, userMap = {}) {
  const raw = String(text ?? "");
  if (!raw) return "";
  const replaced = raw.replace(/<([^>]+)>/g, (_full, inner) => {
    if (inner.startsWith("@")) {
      const [id, label] = inner.slice(1).split("|");
      const name = userMap[id] || label || id;
      return `@${name}`;
    }
    if (inner.startsWith("#")) {
      const [id, label] = inner.slice(1).split("|");
      return label ? `#${label}` : `#${id}`;
    }
    if (inner.startsWith("!subteam^")) {
      const parts = inner.split("|");
      return parts[1] || "@team";
    }
    if (inner.startsWith("!")) {
      const [cmd, label] = inner.slice(1).split("|");
      return label || `@${cmd}`;
    }
    if (/^https?:\/\//i.test(inner) || /^mailto:/i.test(inner)) {
      const sep = inner.indexOf("|");
      if (sep > 0) {
        const href = inner.slice(0, sep);
        const label = inner.slice(sep + 1);
        return `[${unescapeSlackEntities(label)}](${href})`;
      }
      return inner;
    }
    return `<${inner}>`;
  });
  return unescapeSlackEntities(replaced);
}

export function authorOfMessage(msg, userMap = {}) {
  if (!msg || typeof msg !== "object") return "Unknown";
  if (typeof msg.user === "string" && msg.user) {
    return userMap[msg.user] || msg.user;
  }
  if (typeof msg.bot_profile?.name === "string" && msg.bot_profile.name.trim()) {
    return `${msg.bot_profile.name.trim()} (bot)`;
  }
  if (typeof msg.username === "string" && msg.username.trim()) {
    return msg.username.trim();
  }
  if (typeof msg.bot_id === "string" && msg.bot_id) {
    return `bot:${msg.bot_id}`;
  }
  return "Unknown";
}

export function renderMessageBody(msg, userMap = {}) {
  const parts = [];
  const main = formatSlackText(msg.text || "", userMap).trim();
  if (main) parts.push(main);

  if (Array.isArray(msg.attachments)) {
    for (const att of msg.attachments) {
      if (!att || typeof att !== "object") continue;
      const lines = [];
      if (att.pretext) lines.push(formatSlackText(att.pretext, userMap).trim());
      if (att.title) {
        const title = cleanLine(formatSlackText(att.title, userMap));
        lines.push(att.title_link ? `**[${title}](${att.title_link})**` : `**${title}**`);
      }
      if (att.text) lines.push(formatSlackText(att.text, userMap).trim());
      else if (!att.title && att.fallback) lines.push(formatSlackText(att.fallback, userMap).trim());
      const block = lines.filter(Boolean).join("\n");
      if (block) {
        parts.push(block.split("\n").map((l) => `> ${l}`).join("\n"));
      }
    }
  }

  if (Array.isArray(msg.files) && msg.files.length > 0) {
    const fileLines = msg.files
      .filter((f) => f && typeof f === "object")
      .map((f) => {
        const name = cleanLine(f.name || f.title || "unnamed");
        const meta = [f.mimetype || f.filetype, typeof f.size === "number" ? `${f.size} bytes` : null].filter(Boolean).join(", ");
        return `- [File: ${name}${meta ? ` (${meta})` : ""}]`;
      });
    if (fileLines.length > 0) parts.push(fileLines.join("\n"));
  }

  if (Array.isArray(msg.reactions) && msg.reactions.length > 0) {
    const rx = msg.reactions
      .filter((r) => r && typeof r.name === "string" && Number(r.count) > 0)
      .slice(0, 12)
      .map((r) => `:${r.name}: (${r.count})`);
    if (rx.length > 0) parts.push(`_Reactions: ${rx.join(" · ")}_`);
  }

  return parts.join("\n\n").trim() || "_(empty message)_";
}

function shouldKeepMessage(msg) {
  if (!msg || typeof msg !== "object") return false;
  if (msg.type && msg.type !== "message") return false;
  if (!isValidSlackTs(msg.ts)) return false;
  if (msg.subtype && SKIP_SUBTYPES.has(msg.subtype)) return false;
  return true;
}

export function collectUserIds(messages) {
  const ids = new Set();
  for (const m of messages) {
    if (!m || typeof m !== "object") continue;
    if (typeof m.user === "string" && /^U[A-Z0-9]{4,}$/.test(m.user)) ids.add(m.user);
    if (typeof m.text === "string") {
      for (const match of m.text.matchAll(/<@(U[A-Z0-9]{4,})(?:\|[^>]*)?>/g)) {
        ids.add(match[1]);
      }
    }
  }
  return [...ids];
}

export function normalizeThreadToItem({ channel, threadMessages, workspaceUrl, wiki, origin, userMap = {}, truncated = false }) {
  const kept = (Array.isArray(threadMessages) ? threadMessages : [])
    .filter(shouldKeepMessage)
    .sort((a, b) => compareSlackTs(a.ts, b.ts));
  if (kept.length === 0) return null;

  const parent = kept[0];
  const last = kept[kept.length - 1];
  const threadTs = isValidSlackTs(parent.thread_ts) ? parent.thread_ts : parent.ts;
  const date = slackTsToUtcDate(parent.ts) || "unknown-date";
  const channelLabel = `#${cleanLine(channel.name || channel.channelId)}`;
  const permalink = makePermalink(workspaceUrl, channel.channelId, threadTs);

  const authors = [];
  const seenAuthors = new Set();
  for (const m of kept) {
    const a = authorOfMessage(m, userMap);
    if (!seenAuthors.has(a)) {
      seenAuthors.add(a);
      authors.push(a);
    }
  }

  const parentSnippet = cleanLine(formatSlackText(parent.text || "", userMap));
  const title = clipChars(
    parentSnippet ? `${channelLabel} thread: ${parentSnippet}` : `${channelLabel} thread (${date})`,
    TITLE_MAX_CHARS,
  );

  const headerLines = [
    `# ${channelLabel} — Thread (${date})`,
    "",
    `- **Channel:** \`${channelLabel}\` (\`${channel.channelId}\`)`,
    `- **Thread:** \`${threadTs}\``,
    ...(permalink ? [`- **Permalink:** ${permalink}`] : []),
    `- **Participants:** ${authors.join(", ")}`,
    `- **Messages:** ${kept.length} (${slackTsToIso(parent.ts) || parent.ts} – ${slackTsToIso(last.ts) || last.ts})`,
    "",
    `## ${slackTsToUtcLabel(parent.ts)} — ${authorOfMessage(parent, userMap)}`,
    "",
    renderMessageBody(parent, userMap),
  ];

  let markdown = headerLines.join("\n");
  const replies = kept.slice(1);
  if (replies.length > 0) {
    markdown += "\n\n### Replies\n";
    let omitted = 0;
    for (let i = 0; i < replies.length; i++) {
      const r = replies[i];
      const block = `\n#### ${slackTsToUtcLabel(r.ts)} — ${authorOfMessage(r, userMap)}\n\n${renderMessageBody(r, userMap)}\n`;
      if (utf8Bytes(markdown) + utf8Bytes(block) > ITEM_MARKDOWN_MAX_BYTES - 512) {
        omitted = replies.length - i;
        break;
      }
      markdown += block;
    }
    if (omitted > 0 || truncated) {
      const note = omitted > 0
        ? `\n_… ${omitted} additional repl${omitted === 1 ? "y" : "ies"} omitted to stay within capture size limit._\n`
        : "\n_… additional thread replies truncated at thread page budget._\n";
      markdown += note;
    }
  } else if (truncated) {
    markdown += "\n\n_… additional thread replies truncated at thread page budget._\n";
  }

  markdown = clipBytes(markdown, ITEM_MARKDOWN_MAX_BYTES);

  const item = {
    wiki,
    source: "slack",
    externalId: makeExternalId("thread", channel.channelId, threadTs),
    title,
    occurredAt: slackTsToIso(parent.ts) || undefined,
    markdown,
  };
  if (permalink) item.url = permalink;
  if (origin) item.origin = cleanLine(origin).slice(0, 128);
  return item;
}

export function normalizeChannelMessagesToItems({ channel, messages, workspaceUrl, wiki, origin, userMap = {} }) {
  const kept = (Array.isArray(messages) ? messages : [])
    .filter(shouldKeepMessage)
    .sort((a, b) => compareSlackTs(a.ts, b.ts));
  if (kept.length === 0) return [];

  const byDay = new Map();
  for (const m of kept) {
    const day = slackTsToUtcDate(m.ts) || "unknown";
    if (!byDay.has(day)) byDay.set(day, []);
    byDay.get(day).push(m);
  }

  const channelLabel = `#${cleanLine(channel.name || channel.channelId)}`;
  const items = [];

  for (const [day, dayMessages] of byDay.entries()) {
    let idx = 0;
    while (idx < dayMessages.length) {
      const chunk = [];
      const bodyParts = [];
      let bodyBytes = 0;
      const authors = [];
      const seenAuthors = new Set();

      while (idx < dayMessages.length && chunk.length < SLICE_MAX_MESSAGES) {
        const m = dayMessages[idx];
        const author = authorOfMessage(m, userMap);
        const entry = `## ${slackTsToUtcLabel(m.ts)} — ${author}\n\n${renderMessageBody(m, userMap)}`;
        const entryBytes = utf8Bytes(entry) + 2;
        if (chunk.length > 0 && bodyBytes + entryBytes > ITEM_MARKDOWN_MAX_BYTES - 2048) {
          break;
        }
        chunk.push(m);
        if (!seenAuthors.has(author)) {
          seenAuthors.add(author);
          authors.push(author);
        }
        const boundedEntry = chunk.length === 1 && entryBytes > ITEM_MARKDOWN_MAX_BYTES - 2048
          ? `${clipBytes(entry, ITEM_MARKDOWN_MAX_BYTES - 2200)}\n\n_(message truncated to capture size limit)_`
          : entry;
        bodyParts.push(boundedEntry);
        bodyBytes += utf8Bytes(boundedEntry) + 2;
        idx++;
      }

      const first = chunk[0];
      const last = chunk[chunk.length - 1];
      const permalink = makePermalink(workspaceUrl, channel.channelId, first.ts);
      const firstSnippet = cleanLine(formatSlackText(first.text || "", userMap));
      const title = clipChars(
        chunk.length === 1 && firstSnippet
          ? `${channelLabel} (${day}): ${firstSnippet}`
          : `${channelLabel} — ${day} (${chunk.length} message${chunk.length === 1 ? "" : "s"})`,
        TITLE_MAX_CHARS,
      );

      const header = [
        `# ${channelLabel} — ${day}`,
        "",
        `- **Channel:** \`${channelLabel}\` (\`${channel.channelId}\`)`,
        `- **Date:** ${day}`,
        ...(permalink ? [`- **Permalink:** ${permalink}`] : []),
        `- **Participants:** ${authors.join(", ")}`,
        `- **Messages:** ${chunk.length} (${slackTsToIso(first.ts) || first.ts} – ${slackTsToIso(last.ts) || last.ts})`,
        "",
      ].join("\n");

      const markdown = clipBytes(`${header}\n${bodyParts.join("\n\n")}\n`, ITEM_MARKDOWN_MAX_BYTES);
      const item = {
        wiki,
        source: "slack",
        externalId: makeExternalId("msgs", channel.channelId, `${day}:${first.ts}`),
        title,
        occurredAt: slackTsToIso(first.ts) || undefined,
        markdown,
      };
      if (permalink) item.url = permalink;
      if (origin) item.origin = cleanLine(origin).slice(0, 128);
      items.push(item);
    }
  }

  return items;
}

export function batchIngestItems(items, maxItems = INGEST_BATCH_MAX, maxBytes = INGEST_BATCH_MAX_BYTES) {
  const batches = [];
  let cur = [];
  let curBytes = 0;
  for (const item of items) {
    const size = utf8Bytes(JSON.stringify(item));
    if (cur.length > 0 && (cur.length >= maxItems || curBytes + size > maxBytes)) {
      batches.push(cur);
      cur = [];
      curBytes = 0;
    }
    cur.push(item);
    curBytes += size;
  }
  if (cur.length > 0) batches.push(cur);
  return batches;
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
  const anyCreated = res.items.some((i) => i?.status === "created");
  if (anyCreated && (typeof res.commit !== "string" || !res.commit.trim())) {
    return { ok: false, reason: "brain ingest created items without returning a confirmed commit SHA" };
  }
  let confirmedCommit = typeof res.commit === "string" && res.commit.trim() ? res.commit.trim() : null;
  let created = 0;
  let skippedDuplicate = 0;
  for (const item of res.items) {
    if (item?.status === "created") {
      if (typeof item.commit !== "string" || !item.commit.trim()) {
        return { ok: false, reason: `created item ${item.externalId ?? item.index} is missing a confirmed commit SHA` };
      }
      created++;
    } else if (item?.status === "skipped_duplicate") {
      if (typeof item.commit !== "string" || !item.commit.trim()) {
        return { ok: false, reason: `duplicate item ${item.externalId ?? item.index} is missing its confirmed commit SHA` };
      }
      if (!confirmedCommit) confirmedCommit = item.commit.trim();
      skippedDuplicate++;
    } else {
      return { ok: false, reason: `unexpected brain ingest item status ${JSON.stringify(item?.status)}` };
    }
  }
  if (!confirmedCommit) {
    return { ok: false, reason: "brain ingest returned no confirmed commit SHA" };
  }
  return { ok: true, commit: confirmedCommit, created, skippedDuplicate };
}

export function parseRetryAfterMs(headers, fallbackMs = 60_000) {
  let raw = null;
  if (headers && typeof headers.get === "function") {
    raw = headers.get("retry-after");
  } else if (headers && typeof headers === "object") {
    for (const [k, v] of Object.entries(headers)) {
      if (k.toLowerCase() === "retry-after") {
        raw = v;
        break;
      }
    }
  }
  if (raw != null) {
    const secs = Number(String(raw).trim());
    if (Number.isFinite(secs) && secs > 0) {
      return Math.min(Math.max(Math.ceil(secs * 1000), 5_000), 3_600_000);
    }
  }
  return fallbackMs;
}

export function classifySlackError(status, parsedBody, headers) {
  const code = typeof parsedBody?.error === "string" ? parsedBody.error : "";
  if (status === 429 || code === "ratelimited") {
    const retryAfterMs = parseRetryAfterMs(headers, 60_000);
    const secs = Math.ceil(retryAfterMs / 1000);
    return {
      kind: "rate_limited",
      code: "ratelimited",
      retryAfterMs,
      message: `Slack rate limit reached; retry after ${secs}s.`,
    };
  }
  if (status === 401 || AUTH_ERRORS.has(code)) {
    return {
      kind: "auth",
      code: code || `http_${status}`,
      message: "Slack rejected the connection token. Reconnect Slack in Settings -> Connections and verify the SLACK_USER_TOKEN lend in Settings -> Secrets.",
    };
  }
  if (CURSOR_ERRORS.has(code)) {
    return {
      kind: "cursor",
      code,
      message: `Slack pagination cursor expired (${code}).`,
    };
  }
  if (THREAD_GONE_ERRORS.has(code)) {
    return { kind: "thread_gone", code, message: `Slack thread not found (${code}).` };
  }
  if (CHANNEL_ACCESS_ERRORS.has(code)) {
    const hint = code === "channel_not_found" || code === "not_in_channel"
      ? "Channel not found or you are no longer a member."
      : code === "is_archived"
        ? "Channel is archived."
        : `Slack refused channel access (${code}).`;
    return { kind: "channel", code, message: hint };
  }
  if (code) {
    return { kind: "api", code, message: `Slack API error: ${code}` };
  }
  return { kind: "http", code: `http_${status}`, message: `Slack answered HTTP ${status}.` };
}

class SlackApiError extends Error {
  constructor(info) {
    super(info.message);
    this.name = "SlackApiError";
    this.kind = info.kind;
    this.code = info.code;
    this.retryAfterMs = info.retryAfterMs ?? null;
  }
}

export function classifyStepError(err, phase) {
  const msg = String(err?.message || err || "unknown error");
  if (phase === "slack_fetch" && /\banswered 429\b|\b429\b|ratelimited|rate limit/i.test(msg)) {
    return {
      kind: "rate_limited",
      code: "ratelimited",
      retryAfterMs: 60_000,
      message: `Slack rate limit reached (${msg}); backing off 60s before retrying.`,
    };
  }
  if (/needs SLACK_USER_TOKEN|not lent|unshare|someone else|connector|members only|revoked or changed|needs reconnecting|permissions for SLACK_USER_TOKEN changed|Settings [→-] Secrets/i.test(msg)) {
    return {
      kind: "lend_revoked",
      code: "lend_revoked",
      message: `Slack connection unavailable (${msg}). Ensure this app is members-only (private) and lend slack-user as SLACK_USER_TOKEN in Settings -> Secrets -> Lend connected account.`,
    };
  }
  if (phase === "ingest" && /not granted|recreated|forbidden|403|editor|owner|unshare/i.test(msg)) {
    return {
      kind: "grant_revoked",
      code: "grant_revoked",
      message: `Brain ingest permission refused (${msg}). Run \`fragment grant add <chute> <brain> ingest\` and verify editor access on the brain.`,
    };
  }
  return { kind: phase, code: phase, message: msg };
}

function normalizeApiBase(raw) {
  if (raw == null || String(raw).trim() === "") return DEFAULT_SLACK_API;
  const parsed = new URL(String(raw).trim());
  if (parsed.protocol !== "https:") {
    throw new Error("apiBase must use https://");
  }
  if (parsed.username || parsed.password) {
    throw new Error("apiBase must not include credentials");
  }
  return parsed.origin;
}

function budgetAvailable(budget, stepReserve = 20, byteReserve = 0) {
  return budget.steps + stepReserve <= STEP_BUDGET
    && budget.resultBytes + byteReserve <= STEP_RESULT_BYTES_BUDGET;
}

async function trackedCall(job, op, input, budget) {
  budget.steps++;
  const res = await job.call(op, input);
  budget.resultBytes += approxStepBytes(res) + 64;
  return res;
}

async function slackGet(job, apiBase, method, params, budget) {
  budget.steps++;
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(params || {})) {
    if (v !== undefined && v !== null && v !== "") qs.set(k, String(v));
  }
  const query = qs.toString();
  const url = `${apiBase}/api/${method}${query ? `?${query}` : ""}`;
  let resp;
  try {
    resp = await job.fetch(url, {
      method: "GET",
      headers: { authorization: AUTH_HEADER },
    });
  } catch (err) {
    const info = classifyStepError(err, "slack_fetch");
    throw new SlackApiError(info);
  }
  const text = resp.text();
  // Account for JSON envelope escaping and header overhead in the Workflow step store.
  budget.resultBytes += Math.ceil(utf8Bytes(text) * 1.35) + 512;

  let parsed = null;
  try {
    parsed = text ? JSON.parse(text) : null;
  } catch {
    parsed = null;
  }

  if (resp.status === 429 || !resp.ok || !parsed || parsed.ok !== true) {
    throw new SlackApiError(classifySlackError(resp.status, parsed, resp.headers));
  }
  return parsed;
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const sql = ctx.storage.sql;
    sql.exec("CREATE TABLE IF NOT EXISTS chute_config (k TEXT PRIMARY KEY, v TEXT NOT NULL)");
    sql.exec(`CREATE TABLE IF NOT EXISTS watched_channels (
      channel_id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      is_private INTEGER NOT NULL DEFAULT 0,
      enabled INTEGER NOT NULL DEFAULT 1,
      epoch INTEGER NOT NULL DEFAULT 1,
      version INTEGER NOT NULL DEFAULT 0,
      cursor_ts TEXT,
      sweep_oldest TEXT,
      sweep_latest TEXT,
      sweep_high_ts TEXT,
      sweep_low_ts TEXT,
      sweep_cursor TEXT,
      last_synced_at INTEGER,
      last_commit TEXT,
      captured_count INTEGER NOT NULL DEFAULT 0,
      last_error TEXT,
      retry_after_at INTEGER,
      added_at INTEGER NOT NULL
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS watched_threads (
      channel_id TEXT NOT NULL,
      thread_ts TEXT NOT NULL,
      last_reply_ts TEXT,
      reply_count INTEGER NOT NULL DEFAULT 0,
      last_checked_at INTEGER NOT NULL,
      created_at INTEGER NOT NULL,
      PRIMARY KEY (channel_id, thread_ts)
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS slack_users (
      user_id TEXT PRIMARY KEY,
      display_name TEXT NOT NULL,
      updated_at INTEGER NOT NULL
    )`);
    sql.exec(`CREATE TABLE IF NOT EXISTS channel_directory (
      channel_id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      is_private INTEGER NOT NULL DEFAULT 0,
      is_archived INTEGER NOT NULL DEFAULT 0,
      num_members INTEGER NOT NULL DEFAULT 0,
      purpose TEXT NOT NULL DEFAULT ''
    )`);
    // Upgrade existing watched_channels tables created before epoch/version fencing.
    const cols = new Set(sql.exec("PRAGMA table_info(watched_channels)").toArray().map((r) => r.name));
    if (!cols.has("epoch")) sql.exec("ALTER TABLE watched_channels ADD COLUMN epoch INTEGER NOT NULL DEFAULT 1");
    if (!cols.has("version")) sql.exec("ALTER TABLE watched_channels ADD COLUMN version INTEGER NOT NULL DEFAULT 0");
  }

  #get(k) {
    return this.ctx.storage.sql.exec("SELECT v FROM chute_config WHERE k = ?", k).toArray()[0]?.v ?? null;
  }

  #set(k, v) {
    if (v === null || v === undefined) {
      this.ctx.storage.sql.exec("DELETE FROM chute_config WHERE k = ?", k);
    } else {
      this.ctx.storage.sql.exec(
        "INSERT INTO chute_config (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v",
        k,
        String(v),
      );
    }
  }

  #bumpCounter(k) {
    const next = Number(this.#get(k) || 0) + 1;
    this.#set(k, String(next));
    return next;
  }

  #configGen() {
    return Number(this.#get("config_gen") || 0);
  }

  #config() {
    const rawLookback = this.#get("lookback_days");
    const lookbackRaw = rawLookback === null ? NaN : Number(rawLookback);
    const lookbackDays = Number.isInteger(lookbackRaw) && lookbackRaw >= 0 && lookbackRaw <= 365
      ? lookbackRaw
      : DEFAULT_LOOKBACK_DAYS;
    return {
      brain: this.#get("brain") || null,
      wiki: this.#get("wiki") || null,
      lookbackDays,
      apiBase: this.#get("api_base") || DEFAULT_SLACK_API,
      paused: this.#get("paused") === "1",
    };
  }

  #workspace() {
    const teamId = this.#get("workspace_team_id");
    if (!teamId) return null;
    return {
      teamId,
      teamName: this.#get("workspace_team_name") || teamId,
      url: this.#get("workspace_url") || null,
      userId: this.#get("workspace_user_id") || null,
      userName: this.#get("workspace_user_name") || null,
    };
  }

  #channels(channelId = null, fairOrder = false) {
    const sql = this.ctx.storage.sql;
    const order = fairOrder
      ? "ORDER BY COALESCE(last_synced_at, 0) ASC, name ASC, channel_id ASC"
      : "ORDER BY name ASC, channel_id ASC";
    const rows = channelId
      ? sql.exec(`SELECT * FROM watched_channels WHERE channel_id = ? ${order}`, channelId).toArray()
      : sql.exec(`SELECT * FROM watched_channels ${order}`).toArray();
    return rows.map((r) => ({
      channelId: r.channel_id,
      name: r.name,
      isPrivate: r.is_private === 1,
      enabled: r.enabled === 1,
      epoch: r.epoch ?? 1,
      version: r.version ?? 0,
      cursorTs: r.cursor_ts ?? null,
      sweepOldest: r.sweep_oldest ?? null,
      sweepLatest: r.sweep_latest ?? null,
      sweepHighTs: r.sweep_high_ts ?? null,
      sweepLowTs: r.sweep_low_ts ?? null,
      sweepCursor: r.sweep_cursor ?? null,
      backfilling: Boolean(r.sweep_cursor || r.sweep_latest),
      lastSyncedAt: r.last_synced_at ?? null,
      lastCommit: r.last_commit ?? null,
      capturedCount: r.captured_count ?? 0,
      lastError: r.last_error ?? null,
      retryAfterAt: r.retry_after_at ?? null,
      addedAt: r.added_at,
    }));
  }

  #upsertTrackedThreads(channelId, threads, now) {
    if (!Array.isArray(threads) || threads.length === 0) return;
    const sql = this.ctx.storage.sql;
    for (const t of threads) {
      if (!t || !isValidSlackTs(t.threadTs)) continue;
      const lastReplyTs = isValidSlackTs(t.lastReplyTs) ? t.lastReplyTs : t.threadTs;
      const replyCount = Math.max(0, Math.trunc(Number(t.replyCount) || 0));
      sql.exec(
        `INSERT INTO watched_threads (channel_id, thread_ts, last_reply_ts, reply_count, last_checked_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (channel_id, thread_ts) DO UPDATE SET
           last_reply_ts = excluded.last_reply_ts,
           reply_count = excluded.reply_count,
           last_checked_at = excluded.last_checked_at`,
        channelId,
        t.threadTs,
        lastReplyTs,
        replyCount,
        now,
        now,
      );
    }
    const count = sql.exec("SELECT COUNT(*) AS n FROM watched_threads WHERE channel_id = ?", channelId).one().n;
    if (count > TRACKED_THREADS_PER_CHANNEL_MAX) {
      sql.exec(
        `DELETE FROM watched_threads WHERE channel_id = ? AND thread_ts IN (
           SELECT thread_ts FROM watched_threads WHERE channel_id = ? ORDER BY created_at ASC, thread_ts ASC LIMIT ?
         )`,
        channelId,
        channelId,
        count - TRACKED_THREADS_PER_CHANNEL_MAX,
      );
    }
  }

  // ---- Public queries & mutations ----

  status() {
    const sql = this.ctx.storage.sql;
    const directory = sql
      .exec("SELECT channel_id, name, is_private, is_archived, num_members, purpose FROM channel_directory ORDER BY name ASC, channel_id ASC")
      .toArray()
      .map((r) => ({
        id: r.channel_id,
        name: r.name,
        isPrivate: r.is_private === 1,
        isArchived: r.is_archived === 1,
        numMembers: r.num_members ?? 0,
        purpose: r.purpose || "",
      }));
    const lastSyncAtRaw = this.#get("last_sync_at");
    const lastSyncOkRaw = this.#get("last_sync_ok");
    const globalRetryRaw = this.#get("global_retry_after_at");
    const dirUpdatedRaw = this.#get("directory_updated_at");
    return {
      config: this.#config(),
      workspace: this.#workspace(),
      sync: {
        lastSyncAt: lastSyncAtRaw ? Number(lastSyncAtRaw) : null,
        lastSyncOk: lastSyncOkRaw === null ? null : lastSyncOkRaw === "1",
        lastSyncError: this.#get("last_sync_error"),
        lastSyncSummary: this.#get("last_sync_summary"),
        lastSyncAttempt: this.#get("last_sync_attempt"),
        totalCaptured: Number(this.#get("total_captured") || 0),
        globalRetryAfterAt: globalRetryRaw ? Number(globalRetryRaw) : null,
      },
      channels: this.#channels().map((c) => ({
        channelId: c.channelId,
        name: c.name,
        isPrivate: c.isPrivate,
        enabled: c.enabled,
        cursorTs: c.cursorTs,
        backfilling: c.backfilling,
        sweepCursorPresent: Boolean(c.sweepCursor),
        lastSyncedAt: c.lastSyncedAt,
        lastCommit: c.lastCommit,
        capturedCount: c.capturedCount,
        lastError: c.lastError,
        retryAfterAt: c.retryAfterAt,
        addedAt: c.addedAt,
      })),
      directory: {
        channels: directory,
        updatedAt: dirUpdatedRaw ? Number(dirUpdatedRaw) : null,
        error: this.#get("directory_error"),
        attempt: this.#get("directory_attempt"),
        truncated: this.#get("directory_truncated") === "1",
      },
    };
  }

  configure(input = {}) {
    const prev = this.#config();
    let destChanged = false;
    if ("brain" in input) {
      const brain = input.brain == null ? "" : String(input.brain).trim().toLowerCase();
      if (brain && !VALID_FRAGMENT_NAME.test(brain)) {
        throw new Error("brain must be a valid fragment name (label--suffix)");
      }
      if ((brain || null) !== prev.brain) destChanged = true;
      this.#set("brain", brain || null);
    }
    if ("wiki" in input) {
      const wiki = input.wiki == null ? "" : String(input.wiki).trim().toLowerCase();
      if (wiki && (!VALID_WIKI.test(wiki) || RESERVED_WIKIS.has(wiki))) {
        throw new Error("wiki must be a safe lowercase segment (not site or applib)");
      }
      if ((wiki || null) !== prev.wiki) destChanged = true;
      this.#set("wiki", wiki || null);
    }
    if ("lookbackDays" in input && input.lookbackDays !== undefined) {
      const days = Math.trunc(Number(input.lookbackDays));
      if (!Number.isInteger(days) || days < 0 || days > 365) {
        throw new Error("lookbackDays must be an integer between 0 and 365");
      }
      this.#set("lookback_days", String(days));
    }
    if ("apiBase" in input) {
      const base = normalizeApiBase(input.apiBase);
      this.#set("api_base", base === DEFAULT_SLACK_API ? null : base);
    }
    if ("paused" in input && input.paused !== undefined) {
      this.#set("paused", input.paused ? "1" : "0");
    }
    if (destChanged) {
      this.#bumpCounter("config_gen");
    }
    return { config: this.#config() };
  }

  watch_channel({ channelId, name = "", isPrivate = false } = {}) {
    const id = String(channelId || "").trim().toUpperCase();
    if (!VALID_CHANNEL_ID.test(id)) {
      throw new Error("channelId must be a Slack channel ID (e.g. C0123ABCD or G0123ABCD)");
    }
    const sql = this.ctx.storage.sql;
    const existing = sql.exec("SELECT channel_id, name, is_private FROM watched_channels WHERE channel_id = ?", id).toArray()[0];
    if (!existing) {
      const count = sql.exec("SELECT COUNT(*) AS n FROM watched_channels").one().n;
      if (count >= CHANNELS_MAX) {
        throw new Error(`at most ${CHANNELS_MAX} channels can be watched per chute`);
      }
      const cleanName = cleanLine(name).replace(/^#/, "") || id;
      const epoch = this.#bumpCounter("channel_epoch_seq");
      sql.exec(
        `INSERT INTO watched_channels (channel_id, name, is_private, enabled, epoch, version, added_at)
         VALUES (?, ?, ?, 1, ?, 0, ?)`,
        id,
        cleanName,
        isPrivate ? 1 : 0,
        epoch,
        Date.now(),
      );
    } else {
      const nextName = cleanLine(name).replace(/^#/, "") || existing.name;
      sql.exec(
        "UPDATE watched_channels SET name = ?, is_private = ?, enabled = 1, last_error = NULL WHERE channel_id = ?",
        nextName,
        isPrivate ? 1 : existing.is_private,
        id,
      );
    }
    return { channel: this.#channels(id)[0] };
  }

  unwatch_channel({ channelId } = {}) {
    const id = String(channelId || "").trim().toUpperCase();
    const sql = this.ctx.storage.sql;
    sql.exec("DELETE FROM watched_threads WHERE channel_id = ?", id);
    const res = sql.exec("DELETE FROM watched_channels WHERE channel_id = ? RETURNING channel_id", id).toArray();
    return { removed: res.length };
  }

  set_channel_enabled({ channelId, enabled } = {}) {
    const id = String(channelId || "").trim().toUpperCase();
    const res = this.ctx.storage.sql
      .exec("UPDATE watched_channels SET enabled = ? WHERE channel_id = ? RETURNING channel_id", enabled ? 1 : 0, id)
      .toArray();
    if (res.length === 0) throw new Error(`channel ${id} is not watched`);
    return { channel: this.#channels(id)[0] };
  }

  reset_cursor({ channelId, cursorTs = null } = {}) {
    const id = String(channelId || "").trim().toUpperCase();
    let nextCursor = null;
    if (cursorTs !== null && cursorTs !== undefined && String(cursorTs).trim() !== "") {
      if (!isValidSlackTs(String(cursorTs).trim())) {
        throw new Error("cursorTs must be a valid Slack timestamp (e.g. 1733580000.000100)");
      }
      nextCursor = String(cursorTs).trim();
    }
    const sql = this.ctx.storage.sql;
    const nextEpoch = this.#bumpCounter("channel_epoch_seq");
    sql.exec("DELETE FROM watched_threads WHERE channel_id = ?", id);
    const res = sql
      .exec(
        `UPDATE watched_channels
         SET epoch = ?, version = version + 1, cursor_ts = ?,
             sweep_oldest = NULL, sweep_latest = NULL, sweep_high_ts = NULL,
             sweep_low_ts = NULL, sweep_cursor = NULL, last_error = NULL, retry_after_at = NULL
         WHERE channel_id = ? RETURNING channel_id`,
        nextEpoch,
        nextCursor,
        id,
      )
      .toArray();
    if (res.length === 0) throw new Error(`channel ${id} is not watched`);
    return { channel: this.#channels(id)[0] };
  }

  // ---- Internal deterministic job helpers ----

  sync_plan({ channelId = null } = {}) {
    const now = Date.now();
    const sql = this.ctx.storage.sql;
    const freshCutoff = now - USER_CACHE_TTL_MS;
    const users = {};
    for (const row of sql.exec("SELECT user_id, display_name FROM slack_users WHERE updated_at >= ?", freshCutoff).toArray()) {
      users[row.user_id] = row.display_name;
    }
    const threadCutoff = now - THREAD_TRACK_WINDOW_MS;
    const trackedThreads = {};
    for (const row of sql
      .exec(
        `SELECT channel_id, thread_ts, last_reply_ts, reply_count, last_checked_at
         FROM watched_threads
         WHERE created_at >= ?
         ORDER BY last_checked_at ASC, thread_ts ASC`,
        threadCutoff,
      )
      .toArray()) {
      if (!trackedThreads[row.channel_id]) trackedThreads[row.channel_id] = [];
      trackedThreads[row.channel_id].push({
        threadTs: row.thread_ts,
        lastReplyTs: row.last_reply_ts ?? null,
        replyCount: row.reply_count ?? 0,
        lastCheckedAt: row.last_checked_at,
      });
    }
    const globalRetryRaw = this.#get("global_retry_after_at");
    return {
      now,
      configGen: this.#configGen(),
      config: this.#config(),
      workspace: this.#workspace(),
      globalRetryAfterAt: globalRetryRaw ? Number(globalRetryRaw) : null,
      channels: this.#channels(channelId ? String(channelId).trim().toUpperCase() : null, true),
      trackedThreads,
      cachedUsers: users,
    };
  }

  save_workspace({ teamId, teamName = "", url = null, userId = null, userName = null } = {}) {
    if (teamId) this.#set("workspace_team_id", String(teamId));
    if (teamName) this.#set("workspace_team_name", cleanLine(teamName));
    if (url) this.#set("workspace_url", cleanLine(url));
    if (userId) this.#set("workspace_user_id", String(userId));
    if (userName) this.#set("workspace_user_name", cleanLine(userName));
    return { workspace: this.#workspace() };
  }

  save_directory({ channels = null, truncated = false, error = null, attempt = null, now = null } = {}) {
    const sql = this.ctx.storage.sql;
    if (Array.isArray(channels)) {
      sql.exec("DELETE FROM channel_directory");
      for (const ch of channels.slice(0, DIRECTORY_MAX)) {
        if (!ch || typeof ch.id !== "string") continue;
        sql.exec(
          `INSERT OR REPLACE INTO channel_directory (channel_id, name, is_private, is_archived, num_members, purpose)
           VALUES (?, ?, ?, ?, ?, ?)`,
          ch.id,
          cleanLine(ch.name || ch.id),
          ch.isPrivate ? 1 : 0,
          ch.isArchived ? 1 : 0,
          Math.max(0, Math.trunc(Number(ch.numMembers) || 0)),
          clipChars(cleanLine(ch.purpose || ""), 200),
        );
      }
      this.#set("directory_updated_at", String(now ?? Date.now()));
      this.#set("directory_truncated", truncated ? "1" : "0");
    }
    this.#set("directory_error", error ? cleanLine(error).slice(0, 500) : null);
    if (attempt) this.#set("directory_attempt", String(attempt));
    return { saved: Array.isArray(channels) ? Math.min(channels.length, DIRECTORY_MAX) : 0 };
  }

  cache_users({ users = {}, now = null } = {}) {
    const sql = this.ctx.storage.sql;
    const ts = Number.isFinite(now) ? now : Date.now();
    let count = 0;
    for (const [id, name] of Object.entries(users || {})) {
      if (!/^U[A-Z0-9]{4,}$/.test(id) || typeof name !== "string" || !name.trim()) continue;
      sql.exec(
        `INSERT INTO slack_users (user_id, display_name, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (user_id) DO UPDATE SET display_name = excluded.display_name, updated_at = excluded.updated_at`,
        id,
        cleanLine(name).slice(0, 120),
        ts,
      );
      count++;
    }
    const total = sql.exec("SELECT COUNT(*) AS n FROM slack_users").one().n;
    if (total > USER_CACHE_MAX) {
      sql.exec(
        "DELETE FROM slack_users WHERE user_id IN (SELECT user_id FROM slack_users ORDER BY updated_at ASC LIMIT ?)",
        total - USER_CACHE_MAX,
      );
    }
    return { cached: count };
  }

  check_lease({
    channelId,
    expectedConfigGen = null,
    expectedEpoch = null,
    expectedVersion = null,
    requireEnabled = true,
  } = {}) {
    if (expectedConfigGen !== null && this.#configGen() !== expectedConfigGen) {
      return { ok: false, stale: true, reason: "destination config changed during sync" };
    }
    const existing = this.ctx.storage.sql
      .exec("SELECT epoch, version, enabled FROM watched_channels WHERE channel_id = ?", channelId)
      .toArray()[0];
    if (!existing) return { ok: false, stale: true, reason: "channel removed during sync" };
    if (requireEnabled && existing.enabled !== 1) {
      return { ok: false, stale: true, reason: "channel disabled during sync" };
    }
    if (expectedEpoch !== null && existing.epoch !== expectedEpoch) {
      return { ok: false, stale: true, reason: "channel cursor was reset or re-added during sync" };
    }
    if (expectedVersion !== null && existing.version !== expectedVersion) {
      return { ok: false, stale: true, reason: "channel was updated by a concurrent sync" };
    }
    return { ok: true, stale: false };
  }

  commit_page({
    channelId,
    channelName = null,
    expectedConfigGen = null,
    expectedEpoch = null,
    expectedVersion = null,
    sweepComplete = false,
    highTs = null,
    sweepOldest = null,
    sweepLatest = null,
    sweepHighTs = null,
    sweepLowTs = null,
    sweepCursor = null,
    commit = null,
    created = 0,
    syncedAt = null,
    threads = [],
  } = {}) {
    const sql = this.ctx.storage.sql;
    if (expectedConfigGen !== null && this.#configGen() !== expectedConfigGen) {
      return { updated: false, stale: true, reason: "destination config changed during sync" };
    }
    const existing = sql.exec("SELECT * FROM watched_channels WHERE channel_id = ?", channelId).toArray()[0];
    if (!existing) return { updated: false, stale: true, reason: "channel removed during sync" };
    if (expectedEpoch !== null && existing.epoch !== expectedEpoch) {
      return { updated: false, stale: true, reason: "channel cursor was reset or re-added during sync" };
    }
    if (expectedVersion !== null && existing.version !== expectedVersion) {
      return { updated: false, stale: true, reason: "channel was updated by a concurrent sync" };
    }

    const at = Number.isFinite(syncedAt) ? syncedAt : Date.now();
    const nextName = channelName ? cleanLine(channelName).replace(/^#/, "") : existing.name;
    const nextCommit = commit || existing.last_commit || null;
    const added = Math.max(0, Math.trunc(Number(created) || 0));
    const nextVersion = (existing.version ?? 0) + 1;

    if (sweepComplete) {
      const nextCursor = maxSlackTs(existing.cursor_ts, maxSlackTs(sweepHighTs, highTs));
      sql.exec(
        `UPDATE watched_channels
         SET name = ?, version = ?, cursor_ts = ?,
             sweep_oldest = NULL, sweep_latest = NULL, sweep_high_ts = NULL, sweep_low_ts = NULL, sweep_cursor = NULL,
             last_synced_at = ?, last_commit = ?, captured_count = captured_count + ?,
             last_error = NULL, retry_after_at = NULL
         WHERE channel_id = ?`,
        nextName,
        nextVersion,
        nextCursor,
        at,
        nextCommit,
        added,
        channelId,
      );
    } else {
      const nextHigh = maxSlackTs(existing.sweep_high_ts, maxSlackTs(sweepHighTs, highTs));
      const nextLow = minSlackTs(existing.sweep_low_ts, sweepLowTs);
      sql.exec(
        `UPDATE watched_channels
         SET name = ?, version = ?,
             sweep_oldest = ?, sweep_latest = ?, sweep_high_ts = ?, sweep_low_ts = ?, sweep_cursor = ?,
             last_synced_at = ?, last_commit = ?, captured_count = captured_count + ?,
             last_error = NULL, retry_after_at = NULL
         WHERE channel_id = ?`,
        nextName,
        nextVersion,
        sweepOldest ?? existing.sweep_oldest,
        sweepLatest ?? existing.sweep_latest,
        nextHigh,
        nextLow,
        sweepCursor,
        at,
        nextCommit,
        added,
        channelId,
      );
    }

    this.#upsertTrackedThreads(channelId, threads, at);

    if (added > 0) {
      const prevTotal = Number(this.#get("total_captured") || 0);
      this.#set("total_captured", String(prevTotal + added));
    }
    return { updated: true, stale: false, nextVersion };
  }

  record_thread_refresh({
    channelId,
    expectedConfigGen = null,
    expectedEpoch = null,
    threads = [],
    commit = null,
    created = 0,
    syncedAt = null,
  } = {}) {
    const sql = this.ctx.storage.sql;
    if (expectedConfigGen !== null && this.#configGen() !== expectedConfigGen) {
      return { updated: false, stale: true };
    }
    const existing = sql.exec("SELECT epoch, last_commit FROM watched_channels WHERE channel_id = ?", channelId).toArray()[0];
    if (!existing) return { updated: false, stale: true };
    if (expectedEpoch !== null && existing.epoch !== expectedEpoch) {
      return { updated: false, stale: true };
    }
    const at = Number.isFinite(syncedAt) ? syncedAt : Date.now();
    this.#upsertTrackedThreads(channelId, threads, at);
    const added = Math.max(0, Math.trunc(Number(created) || 0));
    if (added > 0 || commit) {
      sql.exec(
        "UPDATE watched_channels SET last_synced_at = ?, last_commit = COALESCE(?, last_commit), captured_count = captured_count + ? WHERE channel_id = ?",
        at,
        commit,
        added,
        channelId,
      );
    }
    if (added > 0) {
      const prevTotal = Number(this.#get("total_captured") || 0);
      this.#set("total_captured", String(prevTotal + added));
    }
    return { updated: true, stale: false };
  }

  record_channel_error({
    channelId,
    expectedEpoch = null,
    error,
    retryAfterAt = null,
    clearSweepCursor = false,
    recoverLatest = null,
  } = {}) {
    const sql = this.ctx.storage.sql;
    const existing = sql.exec("SELECT epoch FROM watched_channels WHERE channel_id = ?", channelId).toArray()[0];
    if (!existing) return { recorded: false };
    if (expectedEpoch !== null && existing.epoch !== expectedEpoch) return { recorded: false, stale: true };
    const errText = error ? cleanLine(error).slice(0, 500) : null;
    if (clearSweepCursor) {
      sql.exec(
        `UPDATE watched_channels
         SET sweep_cursor = NULL, sweep_latest = ?, last_error = ?, retry_after_at = ?
         WHERE channel_id = ?`,
        recoverLatest,
        errText,
        retryAfterAt,
        channelId,
      );
    } else {
      sql.exec(
        `UPDATE watched_channels
         SET last_error = ?, retry_after_at = ?
         WHERE channel_id = ?`,
        errText,
        retryAfterAt,
        channelId,
      );
    }
    return { recorded: true };
  }

  record_sync_result({ ok, error = null, summary = null, at = null, attempt = null, globalRetryAfterAt = null } = {}) {
    this.#set("last_sync_at", String(Number.isFinite(at) ? at : Date.now()));
    this.#set("last_sync_ok", ok ? "1" : "0");
    this.#set("last_sync_error", error ? cleanLine(error).slice(0, 500) : null);
    this.#set("last_sync_summary", summary ? cleanLine(summary).slice(0, 500) : null);
    if (attempt) this.#set("last_sync_attempt", String(attempt));
    this.#set("global_retry_after_at", globalRetryAfterAt ? String(globalRetryAfterAt) : null);
    return { recorded: true };
  }

  // ---- Jobs ----

  async list_channels(input = {}, job) {
    const budget = { steps: 0, resultBytes: 0 };
    const plan = await trackedCall(job, "sync_plan", {}, budget);
    const apiBase = plan.config.apiBase;
    const types = typeof input.types === "string" && input.types.trim()
      ? input.types.trim()
      : "public_channel,private_channel";
    const excludeArchived = input.includeArchived === true ? "false" : "true";
    const query = typeof input.query === "string" ? input.query.trim().toLowerCase() : "";
    const attempt = typeof input.attempt === "string" && input.attempt.trim() ? input.attempt.trim() : null;

    const all = [];
    let cursor = "";
    let truncated = false;

    try {
      for (let page = 0; page < LIST_PAGES_MAX; page++) {
        if (!budgetAvailable(budget, 10, 0)) {
          truncated = true;
          break;
        }
        const data = await slackGet(
          job,
          apiBase,
          "users.conversations",
          { types, exclude_archived: excludeArchived, limit: "200", ...(cursor ? { cursor } : {}) },
          budget,
        );
        const batch = Array.isArray(data.channels) ? data.channels : [];
        for (const ch of batch) {
          if (!ch || typeof ch.id !== "string") continue;
          if (!VALID_CHANNEL_ID.test(ch.id)) continue;
          all.push({
            id: ch.id,
            name: cleanLine(ch.name || ch.id),
            isPrivate: Boolean(ch.is_private || ch.is_group),
            isArchived: Boolean(ch.is_archived),
            numMembers: Number(ch.num_members) || 0,
            purpose: cleanLine(ch.purpose?.value || ""),
          });
        }
        const nextCursor = typeof data.response_metadata?.next_cursor === "string" ? data.response_metadata.next_cursor.trim() : "";
        if (!nextCursor) break;
        cursor = nextCursor;
        if (page === LIST_PAGES_MAX - 1 || all.length >= DIRECTORY_MAX) {
          truncated = true;
          break;
        }
      }
    } catch (err) {
      const msg = String(err?.message || err);
      await job.call("save_directory", { error: msg, attempt, now: plan.now });
      throw err;
    }

    all.sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
    await trackedCall(
      job,
      "save_directory",
      { channels: all.slice(0, DIRECTORY_MAX), truncated, error: null, attempt, now: plan.now },
      budget,
    );

    const filtered = query
      ? all.filter((c) => c.name.toLowerCase().includes(query) || c.id.toLowerCase().includes(query) || c.purpose.toLowerCase().includes(query))
      : all;
    return { channels: filtered, total: all.length, truncated };
  }

  async sync(input = {}, job) {
    const requestedChannel = typeof input.channelId === "string" && input.channelId.trim()
      ? input.channelId.trim().toUpperCase()
      : null;
    const maxPagesPerChannel = Number.isInteger(input.maxPagesPerChannel)
      ? Math.min(Math.max(input.maxPagesPerChannel, 1), 10)
      : DEFAULT_MAX_PAGES_PER_CHANNEL;
    const pageLimit = Number.isInteger(input.pageLimit)
      ? Math.min(Math.max(input.pageLimit, 1), 200)
      : DEFAULT_PAGE_LIMIT;
    const attempt = typeof input.attempt === "string" && input.attempt.trim() ? input.attempt.trim() : null;

    const budget = { steps: 0, resultBytes: 0 };
    const plan = await trackedCall(job, "sync_plan", { channelId: requestedChannel }, budget);

    if (job.via === "cron" && plan.config.paused) {
      return { ok: true, skipped: "paused", captured: 0 };
    }
    if (!plan.config.brain || !plan.config.wiki) {
      const summary = "Configure target brain and wiki before syncing.";
      await trackedCall(job, "record_sync_result", { ok: true, error: null, summary, at: plan.now, attempt }, budget);
      return { ok: true, skipped: "unconfigured", captured: 0 };
    }
    const targets = plan.channels.filter((c) => (requestedChannel ? c.channelId === requestedChannel : c.enabled));
    if (targets.length === 0) {
      const summary = requestedChannel
        ? `Channel ${requestedChannel} is not in the watched list.`
        : "No enabled watched channels. Pick specific channels to watch.";
      await trackedCall(job, "record_sync_result", { ok: true, error: null, summary, at: plan.now, attempt }, budget);
      return { ok: true, skipped: "no_channels", captured: 0 };
    }
    if (plan.globalRetryAfterAt && plan.now < plan.globalRetryAfterAt) {
      const waitSecs = Math.ceil((plan.globalRetryAfterAt - plan.now) / 1000);
      const summary = `Rate-limited by Slack; waiting ${waitSecs}s before retrying.`;
      await trackedCall(
        job,
        "record_sync_result",
        { ok: true, error: summary, summary, at: plan.now, attempt, globalRetryAfterAt: plan.globalRetryAfterAt },
        budget,
      );
      return { ok: true, rateLimited: true, retryAfterAt: plan.globalRetryAfterAt, captured: 0 };
    }

    const apiBase = plan.config.apiBase;
    const brain = plan.config.brain;
    const wiki = plan.config.wiki;
    const origin = job.fragment || "slack-chute";

    let workspace = plan.workspace;
    if (!workspace || !workspace.url) {
      try {
        const auth = await slackGet(job, apiBase, "auth.test", {}, budget);
        workspace = {
          teamId: auth.team_id || "unknown",
          teamName: auth.team || auth.team_id || "Slack",
          url: auth.url || null,
          userId: auth.user_id || null,
          userName: auth.user || null,
        };
        await trackedCall(job, "save_workspace", workspace, budget);
      } catch (err) {
        if (err instanceof SlackApiError && err.kind === "rate_limited") {
          const retryAt = plan.now + (err.retryAfterMs || 60_000);
          await trackedCall(
            job,
            "record_sync_result",
            { ok: true, error: err.message, summary: err.message, at: plan.now, attempt, globalRetryAfterAt: retryAt },
            budget,
          );
          return { ok: true, rateLimited: true, retryAfterAt: retryAt, captured: 0 };
        }
        const msg = String(err?.message || err);
        await job.call("record_sync_result", { ok: false, error: msg, summary: msg, at: plan.now, attempt });
        throw err;
      }
    }

    const userMap = { ...plan.cachedUsers };
    const newlyResolvedUsers = {};
    let userLookups = 0;

    async function resolveUsers(messages) {
      const ids = collectUserIds(messages);
      for (const uid of ids) {
        if (userMap[uid]) continue;
        if (userLookups >= USER_LOOKUPS_PER_RUN_MAX) break;
        if (!budgetAvailable(budget, 20, 0)) break;
        userLookups++;
        try {
          const info = await slackGet(job, apiBase, "users.info", { user: uid }, budget);
          const u = info.user;
          const display = cleanLine(u?.profile?.real_name || u?.real_name || u?.profile?.display_name || u?.name || "");
          if (display) {
            userMap[uid] = display;
            newlyResolvedUsers[uid] = display;
          }
        } catch (err) {
          if (err instanceof SlackApiError && (err.kind === "auth" || err.kind === "lend_revoked" || err.kind === "rate_limited")) {
            throw err;
          }
        }
      }
    }

    // Fetch a full thread via conversations.replies. Returns:
    // - `{ ok: true, messages, lastReplyTs, replyCount, truncated }` when fetched completely (or capped at THREAD_PAGES_MAX)
    // - `{ ok: false, gone: true }` if Slack permanently reports thread_not_found/message_not_found
    // - `{ ok: false, budgetExceeded: true }` if run step/byte budget ran out mid-thread (caller MUST NOT advance cursor!)
    // - throws SlackApiError on rate_limited / auth / lend_revoked / transient errors (caller MUST NOT advance cursor!)
    async function fetchCompleteThread(channelId, rootTs) {
      const threadMsgs = [];
      let replyCursor = "";
      let truncated = false;
      for (let tp = 0; tp < THREAD_PAGES_MAX; tp++) {
        if (!budgetAvailable(budget, 18, 0)) {
          return { ok: false, budgetExceeded: true };
        }
        let rdata;
        try {
          rdata = await slackGet(
            job,
            apiBase,
            "conversations.replies",
            {
              channel: channelId,
              ts: rootTs,
              limit: String(pageLimit),
              ...(replyCursor ? { cursor: replyCursor } : {}),
            },
            budget,
          );
        } catch (err) {
          if (err instanceof SlackApiError && err.kind === "thread_gone") {
            return { ok: false, gone: true };
          }
          throw err;
        }
        if (Array.isArray(rdata.messages)) threadMsgs.push(...rdata.messages);
        if (!rdata.has_more) break;
        const nextReplyCursor = typeof rdata.response_metadata?.next_cursor === "string"
          ? rdata.response_metadata.next_cursor.trim()
          : "";
        if (!nextReplyCursor) {
          // Slack flagged has_more without a cursor: do not silently pretend we fetched everything.
          truncated = true;
          break;
        }
        if (tp === THREAD_PAGES_MAX - 1) {
          truncated = true;
          break;
        }
        replyCursor = nextReplyCursor;
      }
      const valid = threadMsgs.filter(shouldKeepMessage).sort((a, b) => compareSlackTs(a.ts, b.ts));
      const lastReplyTs = valid.length > 0 ? valid[valid.length - 1].ts : rootTs;
      return {
        ok: true,
        messages: valid,
        lastReplyTs,
        replyCount: Math.max(0, valid.length - 1),
        truncated,
      };
    }

    async function deliverItems(channelId, channelEpoch, expectedVersion, items) {
      const batches = batchIngestItems(items);
      let lastCommit = null;
      let created = 0;
      let duplicates = 0;
      let batchCount = 0;
      for (const batch of batches) {
        const lease = await trackedCall(
          job,
          "check_lease",
          {
            channelId,
            expectedConfigGen: plan.configGen,
            expectedEpoch: channelEpoch,
            expectedVersion,
            requireEnabled: !requestedChannel,
          },
          budget,
        );
        if (!lease?.ok) {
          return {
            stale: true,
            reason: lease?.reason || "destination or channel changed during sync",
            commit: lastCommit,
            created,
            duplicates,
            batchCount,
          };
        }
        budget.steps++;
        let res;
        try {
          res = await job.invoke(brain, "ingest", { items: batch }, { wait: true });
        } catch (err) {
          const info = classifyStepError(err, "ingest");
          await trackedCall(
            job,
            "record_channel_error",
            { channelId, expectedEpoch: channelEpoch, error: info.message, retryAfterAt: null },
            budget,
          );
          throw new Error(info.message);
        }
        budget.resultBytes += approxStepBytes(res) + 64;
        const verified = verifyIngestBatch(res, batch.length);
        if (!verified.ok) {
          await trackedCall(
            job,
            "record_channel_error",
            { channelId, expectedEpoch: channelEpoch, error: verified.reason, retryAfterAt: null },
            budget,
          );
          throw new Error(verified.reason);
        }
        batchCount++;
        lastCommit = verified.commit;
        created += verified.created;
        duplicates += verified.skippedDuplicate;
      }
      return { stale: false, commit: lastCommit, created, duplicates, batchCount };
    }

    let totalCreated = 0;
    let totalDuplicates = 0;
    let totalBatches = 0;
    let rateLimitedChannels = 0;
    let channelErrors = 0;
    let backfillingChannels = 0;
    const channelResults = [];

    try {
      for (const ch of targets) {
        if (!budgetAvailable(budget, 24, 0)) {
          channelResults.push({ channelId: ch.channelId, status: "deferred_budget" });
          break;
        }
        if (ch.retryAfterAt && plan.now < ch.retryAfterAt) {
          rateLimitedChannels++;
          channelResults.push({ channelId: ch.channelId, status: "rate_limited", retryAfterAt: ch.retryAfterAt });
          continue;
        }

        const trackedList = plan.trackedThreads[ch.channelId] || [];
        const trackedByTs = new Map(trackedList.map((t) => [t.threadTs, t]));

        let expectedVersion = ch.version;
        let sweepOldest = ch.sweepOldest;
        let sweepLatest = ch.sweepLatest;
        let sweepHighTs = ch.sweepHighTs;
        let sweepLowTs = ch.sweepLowTs;
        let sweepCursor = ch.sweepCursor;
        const isResumingSweep = Boolean(sweepCursor || sweepLatest);
        // On a fresh incremental sync (cursorTs exists and not resuming a backfill),
        // fetch page 1 without `oldest` so we also observe updated `reply_count` /
        // `latest_reply` on recent pre-cursor parent messages in the same single API call.
        const useIncrementalProbe = Boolean(ch.cursorTs) && !isResumingSweep;

        if (!isResumingSweep) {
          if (ch.cursorTs) {
            sweepOldest = ch.cursorTs;
          } else if (plan.config.lookbackDays > 0) {
            const floorSec = Math.max(0, Math.floor(plan.now / 1000) - plan.config.lookbackDays * 86_400);
            sweepOldest = `${floorSec}.000000`;
          } else {
            sweepOldest = null;
          }
          sweepLatest = `${Math.floor(plan.now / 1000)}.999999`;
          sweepHighTs = null;
          sweepLowTs = null;
          sweepCursor = null;
        }

        let chCreated = 0;
        let chDuplicates = 0;
        let chPages = 0;
        let chStatus = "synced";
        let recoveredCursorOnce = false;
        const checkedThreadTsThisRun = new Set();

        while (chPages < maxPagesPerChannel) {
          if (!budgetAvailable(budget, 24, 0)) {
            chStatus = "backfilling";
            backfillingChannels++;
            break;
          }

          let hist;
          try {
            const probeFirstPage = useIncrementalProbe && chPages === 0 && !sweepCursor && !recoveredCursorOnce;
            const params = {
              channel: ch.channelId,
              limit: String(pageLimit),
              inclusive: "false",
            };
            if (sweepOldest && !probeFirstPage) params.oldest = sweepOldest;
            if (sweepLatest) params.latest = sweepLatest;
            if (sweepCursor) params.cursor = sweepCursor;
            hist = await slackGet(job, apiBase, "conversations.history", params, budget);
          } catch (err) {
            if (err instanceof SlackApiError && err.kind === "cursor" && !recoveredCursorOnce) {
              recoveredCursorOnce = true;
              const recoverLatest = sweepLowTs || sweepLatest;
              sweepCursor = null;
              sweepLatest = recoverLatest;
              await trackedCall(
                job,
                "record_channel_error",
                {
                  channelId: ch.channelId,
                  expectedEpoch: ch.epoch,
                  error: "Recovered from expired Slack cursor; resuming from last confirmed timestamp.",
                  retryAfterAt: null,
                  clearSweepCursor: true,
                  recoverLatest,
                },
                budget,
              );
              continue;
            }
            if (err instanceof SlackApiError && err.kind === "rate_limited") {
              const retryAt = plan.now + (err.retryAfterMs || 60_000);
              await trackedCall(
                job,
                "record_channel_error",
                { channelId: ch.channelId, expectedEpoch: ch.epoch, error: err.message, retryAfterAt: retryAt },
                budget,
              );
              rateLimitedChannels++;
              chStatus = "rate_limited";
              break;
            }
            if (err instanceof SlackApiError && err.kind === "channel") {
              await trackedCall(
                job,
                "record_channel_error",
                { channelId: ch.channelId, expectedEpoch: ch.epoch, error: err.message, retryAfterAt: null },
                budget,
              );
              channelErrors++;
              chStatus = "error";
              break;
            }
            throw err;
          }

          const rawMessages = Array.isArray(hist.messages) ? hist.messages : [];
          const freshMessages = [];
          const olderMessages = [];
          for (const m of rawMessages) {
            if (!isValidSlackTs(m?.ts)) continue;
            if (ch.cursorTs && compareSlackTs(m.ts, ch.cursorTs) <= 0) {
              olderMessages.push(m);
            } else {
              freshMessages.push(m);
            }
          }
          const reachedCursor = Boolean(ch.cursorTs) && olderMessages.length > 0;

          let pageHighTs = null;
          let pageLowTs = null;
          for (const m of freshMessages) {
            pageHighTs = maxSlackTs(pageHighTs, m.ts);
            pageLowTs = minSlackTs(pageLowTs, m.ts);
          }

          // Discover threads from BOTH fresh messages and any recent pre-cursor parent
          // whose `latest_reply` / `reply_count` grew since we last captured it!
          const threadTsSet = new Set();
          const nonThreadMessages = [];
          for (const m of freshMessages) {
            if (!shouldKeepMessage(m)) continue;
            const hasReplies = Number(m.reply_count) > 0;
            const isBroadcast = m.subtype === "thread_broadcast" && isValidSlackTs(m.thread_ts);
            if (hasReplies || isBroadcast) {
              const rootTs = isValidSlackTs(m.thread_ts) ? m.thread_ts : m.ts;
              threadTsSet.add(rootTs);
            } else {
              nonThreadMessages.push(m);
            }
          }
          for (const m of olderMessages) {
            if (!shouldKeepMessage(m)) continue;
            const replyCount = Number(m.reply_count) || 0;
            if (replyCount <= 0) continue;
            const rootTs = isValidSlackTs(m.thread_ts) ? m.thread_ts : m.ts;
            const latestReply = isValidSlackTs(m.latest_reply) ? m.latest_reply : null;
            const prev = trackedByTs.get(rootTs);
            const changed = !prev
              || replyCount > (prev.replyCount || 0)
              || (latestReply && (!prev.lastReplyTs || compareSlackTs(latestReply, prev.lastReplyTs) > 0));
            if (changed) {
              threadTsSet.add(rootTs);
            }
          }

          const allMessagesForUsers = [...nonThreadMessages];
          const fetchedThreads = [];
          let abortPage = false;

          for (const rootTs of threadTsSet) {
            checkedThreadTsThisRun.add(rootTs);
            let tRes;
            try {
              tRes = await fetchCompleteThread(ch.channelId, rootTs);
            } catch (err) {
              if (err instanceof SlackApiError && err.kind === "rate_limited") {
                const retryAt = plan.now + (err.retryAfterMs || 60_000);
                await trackedCall(
                  job,
                  "record_channel_error",
                  { channelId: ch.channelId, expectedEpoch: ch.epoch, error: err.message, retryAfterAt: retryAt },
                  budget,
                );
                rateLimitedChannels++;
                chStatus = "rate_limited";
                abortPage = true;
                break;
              }
              if (err instanceof SlackApiError && (err.kind === "auth" || err.kind === "lend_revoked")) {
                throw err;
              }
              // Non-permanent thread read error: abort BEFORE committing cursor so the next tick retries cleanly.
              await trackedCall(
                job,
                "record_channel_error",
                { channelId: ch.channelId, expectedEpoch: ch.epoch, error: `Thread ${rootTs} fetch failed: ${err?.message || err}`, retryAfterAt: null },
                budget,
              );
              channelErrors++;
              chStatus = "error";
              abortPage = true;
              break;
            }
            if (!tRes.ok) {
              if (tRes.gone) continue;
              // Budget exhausted mid-thread: do NOT commit partial page or advance cursor!
              chStatus = "backfilling";
              backfillingChannels++;
              abortPage = true;
              break;
            }
            allMessagesForUsers.push(...tRes.messages);
            fetchedThreads.push({
              rootTs,
              messages: tRes.messages,
              lastReplyTs: tRes.lastReplyTs,
              replyCount: tRes.replyCount,
              truncated: tRes.truncated,
            });
          }

          if (abortPage) {
            break;
          }

          try {
            await resolveUsers(allMessagesForUsers);
          } catch (err) {
            if (err instanceof SlackApiError && err.kind === "rate_limited") {
              const retryAt = plan.now + (err.retryAfterMs || 60_000);
              await trackedCall(
                job,
                "record_channel_error",
                { channelId: ch.channelId, expectedEpoch: ch.epoch, error: err.message, retryAfterAt: retryAt },
                budget,
              );
              rateLimitedChannels++;
              chStatus = "rate_limited";
              break;
            }
            throw err;
          }

          const items = [];
          for (const t of fetchedThreads) {
            const item = normalizeThreadToItem({
              channel: ch,
              threadMessages: t.messages,
              workspaceUrl: workspace.url,
              wiki,
              origin,
              userMap,
              truncated: t.truncated,
            });
            if (item) items.push(item);
          }
          items.push(
            ...normalizeChannelMessagesToItems({
              channel: ch,
              messages: nonThreadMessages,
              workspaceUrl: workspace.url,
              wiki,
              origin,
              userMap,
            }),
          );

          const delivery = await deliverItems(ch.channelId, ch.epoch, expectedVersion, items);
          totalBatches += delivery.batchCount;
          if (delivery.stale) {
            chStatus = "stale";
            break;
          }

          // Determine whether more history remains for this sweep.
          // Handle BOTH cursor-based pagination AND Slack timestamp-based pagination
          // (`has_more: true` without `next_cursor`): never mark an unfinished sweep complete!
          const nextCursor = typeof hist.response_metadata?.next_cursor === "string"
            ? hist.response_metadata.next_cursor.trim()
            : "";
          let sweepComplete = false;
          let nextSweepCursor = null;
          let nextSweepLatest = sweepLatest;

          if (reachedCursor || !hist.has_more) {
            sweepComplete = true;
          } else if (nextCursor) {
            sweepComplete = false;
            nextSweepCursor = nextCursor;
          } else if (pageLowTs && (!sweepLatest || compareSlackTs(pageLowTs, sweepLatest) < 0)) {
            // Timestamp-based pagination fallback when Slack sets has_more=true without next_cursor.
            sweepComplete = false;
            nextSweepCursor = null;
            nextSweepLatest = pageLowTs;
          } else {
            // Degenerate has_more=true with neither next_cursor nor an older timestamp:
            // never advance cursor_ts on an unfinished sweep.
            await trackedCall(
              job,
              "record_channel_error",
              {
                channelId: ch.channelId,
                expectedEpoch: ch.epoch,
                error: "Slack returned has_more without a pagination cursor or older timestamp; paused without advancing cursor.",
                retryAfterAt: null,
              },
              budget,
            );
            channelErrors++;
            chStatus = "error";
            break;
          }

          sweepHighTs = maxSlackTs(sweepHighTs, pageHighTs);
          sweepLowTs = minSlackTs(sweepLowTs, pageLowTs);
          sweepCursor = nextSweepCursor;
          sweepLatest = nextSweepLatest;

          const committed = await trackedCall(
            job,
            "commit_page",
            {
              channelId: ch.channelId,
              channelName: ch.name,
              expectedConfigGen: plan.configGen,
              expectedEpoch: ch.epoch,
              expectedVersion,
              sweepComplete,
              highTs: pageHighTs,
              sweepOldest,
              sweepLatest,
              sweepHighTs,
              sweepLowTs,
              sweepCursor,
              commit: delivery.commit,
              created: delivery.created,
              syncedAt: plan.now,
              threads: fetchedThreads.map((t) => ({
                threadTs: t.rootTs,
                lastReplyTs: t.lastReplyTs,
                replyCount: t.replyCount,
              })),
            },
            budget,
          );

          if (committed?.stale) {
            chStatus = "stale";
            break;
          }
          expectedVersion = committed.nextVersion;

          chCreated += delivery.created;
          chDuplicates += delivery.duplicates;
          totalCreated += delivery.created;
          totalDuplicates += delivery.duplicates;
          chPages++;

          if (sweepComplete) {
            chStatus = "synced";
            break;
          }
          if (chPages >= maxPagesPerChannel) {
            chStatus = "backfilling";
            backfillingChannels++;
            break;
          }
        }

        // Refresh previously tracked active threads (older than the latest history page)
        // so late replies on active customer support threads are captured cleanly!
        if (chStatus === "synced" && budgetAvailable(budget, 26, 0)) {
          const dueThreads = trackedList
            .filter((t) => !checkedThreadTsThisRun.has(t.threadTs))
            .filter((t) => requestedChannel || (plan.now - t.lastCheckedAt >= THREAD_RECHECK_INTERVAL_MS))
            .slice(0, THREAD_REFRESH_PER_CHANNEL_MAX);

          const refreshedMeta = [];
          const updatedThreadPayloads = [];
          for (const t of dueThreads) {
            if (!budgetAvailable(budget, 22, 0)) break;
            let tRes;
            try {
              tRes = await fetchCompleteThread(ch.channelId, t.threadTs);
            } catch (err) {
              if (err instanceof SlackApiError && err.kind === "rate_limited") {
                const retryAt = plan.now + (err.retryAfterMs || 60_000);
                await trackedCall(
                  job,
                  "record_channel_error",
                  { channelId: ch.channelId, expectedEpoch: ch.epoch, error: err.message, retryAfterAt: retryAt },
                  budget,
                );
                rateLimitedChannels++;
                chStatus = "rate_limited";
                break;
              }
              if (err instanceof SlackApiError && (err.kind === "auth" || err.kind === "lend_revoked")) {
                throw err;
              }
              continue;
            }
            if (!tRes.ok) break;
            const changed = tRes.replyCount > (t.replyCount || 0)
              || (tRes.lastReplyTs && (!t.lastReplyTs || compareSlackTs(tRes.lastReplyTs, t.lastReplyTs) > 0));
            refreshedMeta.push({
              threadTs: t.threadTs,
              lastReplyTs: tRes.lastReplyTs,
              replyCount: tRes.replyCount,
            });
            if (changed) {
              updatedThreadPayloads.push({
                rootTs: t.threadTs,
                messages: tRes.messages,
                truncated: tRes.truncated,
              });
            }
          }

          if (updatedThreadPayloads.length > 0) {
            const msgs = updatedThreadPayloads.flatMap((u) => u.messages);
            await resolveUsers(msgs);
            const items = updatedThreadPayloads
              .map((u) => normalizeThreadToItem({
                channel: ch,
                threadMessages: u.messages,
                workspaceUrl: workspace.url,
                wiki,
                origin,
                userMap,
                truncated: u.truncated,
              }))
              .filter(Boolean);
            const delivery = await deliverItems(ch.channelId, ch.epoch, expectedVersion, items);
            totalBatches += delivery.batchCount;
            if (delivery.stale) {
              chStatus = "stale";
            } else {
              chCreated += delivery.created;
              chDuplicates += delivery.duplicates;
              totalCreated += delivery.created;
              totalDuplicates += delivery.duplicates;
              await trackedCall(
                job,
                "record_thread_refresh",
                {
                  channelId: ch.channelId,
                  expectedConfigGen: plan.configGen,
                  expectedEpoch: ch.epoch,
                  threads: refreshedMeta,
                  commit: delivery.commit,
                  created: delivery.created,
                  syncedAt: plan.now,
                },
                budget,
              );
            }
          } else if (refreshedMeta.length > 0) {
            await trackedCall(
              job,
              "record_thread_refresh",
              {
                channelId: ch.channelId,
                expectedConfigGen: plan.configGen,
                expectedEpoch: ch.epoch,
                threads: refreshedMeta,
                syncedAt: plan.now,
              },
              budget,
            );
          }
        }

        channelResults.push({
          channelId: ch.channelId,
          name: ch.name,
          status: chStatus,
          pages: chPages,
          created: chCreated,
          duplicates: chDuplicates,
        });
      }
    } catch (err) {
      if (Object.keys(newlyResolvedUsers).length > 0) {
        await job.call("cache_users", { users: newlyResolvedUsers, now: plan.now });
      }
      const msg = String(err?.message || err);
      await job.call("record_sync_result", {
        ok: false,
        error: msg,
        summary: msg,
        at: plan.now,
        attempt,
      });
      throw err;
    }

    if (Object.keys(newlyResolvedUsers).length > 0) {
      await trackedCall(job, "cache_users", { users: newlyResolvedUsers, now: plan.now }, budget);
    }

    const parts = [`Synced ${targets.length} channel${targets.length === 1 ? "" : "s"}`];
    parts.push(`${totalCreated} new`);
    if (totalDuplicates > 0) parts.push(`${totalDuplicates} duplicate`);
    if (backfillingChannels > 0) parts.push(`${backfillingChannels} backfilling`);
    if (rateLimitedChannels > 0) parts.push(`${rateLimitedChannels} rate-limited`);
    if (channelErrors > 0) parts.push(`${channelErrors} with error`);
    const summary = `${parts.join(", ")}.`;

    await trackedCall(
      job,
      "record_sync_result",
      {
        ok: channelErrors === 0,
        error: channelErrors > 0 ? `${channelErrors} channel(s) reported an error; see channel list.` : null,
        summary,
        at: plan.now,
        attempt,
        globalRetryAfterAt: null,
      },
      budget,
    );

    return {
      ok: channelErrors === 0,
      created: totalCreated,
      duplicates: totalDuplicates,
      batches: totalBatches,
      backfilling: backfillingChannels > 0,
      rateLimited: rateLimitedChannels > 0,
      channels: channelResults,
      summary,
    };
  }
}
