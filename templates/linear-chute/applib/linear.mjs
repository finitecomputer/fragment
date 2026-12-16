// Pure Linear GraphQL read-only query builders, issue/document normalizers,
// batch partitioning, and two-phase incremental cursor helpers for templates/linear-chute.

export const LINEAR_API_URL = "https://api.linear.app/graphql";
export const LINEAR_PLACEHOLDER = "LINEAR_TOKEN";
export const SOURCE_KIND = "linear";

// 16 items per GraphQL page maps 1:1 to FIN-1121's max ingest batch size (16).
export const PAGE_SIZE = 16;
// Bounded per cron tick: at most 12 pages (~38 job steps, well below 256 steps
// and 4 MiB step-result budget) and at most 2 MiB cumulative Linear response bytes.
export const MAX_PAGES_PER_RUN = 12;
export const MAX_FETCH_BYTES_PER_RUN = 2 * 1024 * 1024;
// Headroom under BOTH Brain's manifest `markdown` maxLength (196,608 chars)
// and Brain's 240 KiB rendered file cap (frontmatter + markdown).
export const MAX_MARKDOWN_CHARS = 190_000;
export const MAX_MARKDOWN_BYTES = 190 * 1024;
// Headroom under Fragment's 256 KiB operation input limit for `job.invoke(brain, "ingest", { items })`.
export const MAX_INVOKE_INPUT_BYTES = 220 * 1024;
export const COMMENTS_LIMIT = 25;
export const TARGETS_LIMIT = 100;

const SAFE_WIKI = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const RESERVED_WIKIS = new Set(["site", "applib"]);
const SAFE_FRAGMENT_NAME = /^[a-z0-9][a-z0-9-]{0,62}--[a-z0-9]{4,16}$/;
const SAFE_EXTERNAL_ID = /^[A-Za-z0-9][A-Za-z0-9._:@-]{0,127}$/;
const ISO_TIMESTAMP_RE = /^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2}):(\d{2})(?:\.\d{1,9})?(?:Z|[+-]\d{2}:\d{2}))?$/;

const utf8 = new TextEncoder();

// Static, read-only GraphQL query documents. This chute never defines or sends
// any GraphQL mutation or subscription.
export const QUERIES = Object.freeze({
  LIST_TARGETS: `query ListLinearTargets($first: Int!) {
  viewer {
    id
    name
    email
  }
  organization {
    id
    name
    urlKey
  }
  teams(first: $first) {
    nodes {
      id
      key
      name
    }
  }
  projects(first: $first, orderBy: updatedAt) {
    nodes {
      id
      name
      slugId
      state
      teams(first: 10) {
        nodes {
          id
          key
          name
        }
      }
    }
  }
}`,
  LIST_ISSUES: `query ListLinearIssues($first: Int!, $after: String, $filter: IssueFilter, $commentsFirst: Int!) {
  issues(first: $first, after: $after, orderBy: updatedAt, filter: $filter) {
    nodes {
      id
      identifier
      title
      url
      description
      priority
      priorityLabel
      createdAt
      updatedAt
      dueDate
      state {
        name
        type
      }
      team {
        id
        key
        name
      }
      project {
        id
        name
        slugId
      }
      assignee {
        name
        email
      }
      labels(first: 25) {
        nodes {
          name
        }
      }
      comments(first: $commentsFirst) {
        nodes {
          id
          body
          createdAt
          updatedAt
          url
          user {
            name
            email
          }
        }
      }
    }
    pageInfo {
      hasNextPage
      endCursor
    }
  }
}`,
  LIST_DOCUMENTS: `query ListLinearDocuments($first: Int!, $after: String, $filter: DocumentFilter) {
  documents(first: $first, after: $after, orderBy: updatedAt, filter: $filter) {
    nodes {
      id
      title
      slugId
      url
      content
      createdAt
      updatedAt
      creator {
        name
        email
      }
      project {
        id
        name
        slugId
      }
    }
    pageInfo {
      hasNextPage
      endCursor
    }
  }
}`,
});

const ALLOWED_QUERY_SET = new Set(Object.values(QUERIES));

// Strip GraphQL comments (#...) and string literals ("""...""" / "...") so
// operation-type inspection cannot be bypassed or confused by string contents.
function stripGraphQLStringsAndComments(src) {
  let out = "";
  let i = 0;
  while (i < src.length) {
    const ch = src[i];
    if (ch === "#") {
      while (i < src.length && src[i] !== "\n" && src[i] !== "\r") i++;
      continue;
    }
    if (src.startsWith('"""', i)) {
      i += 3;
      while (i < src.length) {
        if (src[i] === "\\" && src.startsWith('"""', i + 1)) {
          i += 4;
          continue;
        }
        if (src.startsWith('"""', i)) {
          i += 3;
          break;
        }
        i++;
      }
      out += '""';
      continue;
    }
    if (ch === '"') {
      i++;
      while (i < src.length) {
        if (src[i] === "\\") {
          i += 2;
          continue;
        }
        if (src[i] === '"') {
          i++;
          break;
        }
        i++;
      }
      out += '""';
      continue;
    }
    out += ch;
    i++;
  }
  return out;
}

// Enforce strictly read-only GraphQL queries. Rejects any mutation,
// subscription, or non-query document before a network call can be made.
export function assertReadOnlyQuery(query, { allowCustom = false } = {}) {
  if (typeof query !== "string" || !query.trim()) {
    throw new Error("Linear chute is strictly read-only: GraphQL query must be a non-empty string");
  }
  if (!allowCustom && !ALLOWED_QUERY_SET.has(query)) {
    throw new Error("Linear chute is strictly read-only: only static allowlisted read-only queries are permitted");
  }
  const stripped = stripGraphQLStringsAndComments(query);
  let depth = 0;
  let topLevel = "";
  for (let i = 0; i < stripped.length; i++) {
    const ch = stripped[i];
    if (ch === "{") {
      if (depth === 0) topLevel += " { ";
      depth++;
      continue;
    }
    if (ch === "}") {
      depth = Math.max(0, depth - 1);
      if (depth === 0) topLevel += " } ";
      continue;
    }
    if (depth === 0) topLevel += ch;
  }
  const tokens = topLevel.match(/[A-Za-z_][A-Za-z0-9_]*|[{}]/g) || [];
  if (tokens.length === 0) {
    throw new Error("Linear chute is strictly read-only: empty GraphQL document");
  }
  const first = tokens[0];
  if (first !== "query" && first !== "{" && first !== "fragment") {
    throw new Error(`Linear chute is strictly read-only: operation ${JSON.stringify(first)} is forbidden`);
  }
  for (const tok of tokens) {
    if (tok === "mutation" || tok === "subscription") {
      throw new Error(`Linear chute is strictly read-only: ${tok} operations are forbidden`);
    }
  }
  return query;
}

export function buildLinearRequest(query, variables = {}) {
  assertReadOnlyQuery(query);
  return {
    url: LINEAR_API_URL,
    init: {
      method: "POST",
      headers: {
        authorization: `Bearer {{${LINEAR_PLACEHOLDER}}}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ query, variables }),
    },
  };
}

export function buildIssuesVariables({ scopeType, scopeId, since = null, after = null, first = PAGE_SIZE }) {
  const filter = {};
  if (scopeType === "team") {
    filter.team = { id: { eq: scopeId } };
  } else if (scopeType === "project") {
    filter.project = { id: { eq: scopeId } };
  } else {
    throw new Error(`unsupported scopeType: ${scopeType}`);
  }
  if (since) {
    filter.updatedAt = { gte: since };
  }
  return {
    first: Math.min(Math.max(1, Number(first) || PAGE_SIZE), PAGE_SIZE),
    after: after || null,
    filter,
    commentsFirst: COMMENTS_LIMIT,
  };
}

export function buildDocumentsVariables({ scopeType, scopeId, since = null, after = null, first = PAGE_SIZE }) {
  const filter = {};
  if (scopeType === "project") {
    filter.project = { id: { eq: scopeId } };
  } else if (scopeType === "team") {
    filter.project = { accessibleTeams: { some: { id: { eq: scopeId } } } };
  } else {
    throw new Error(`unsupported scopeType: ${scopeType}`);
  }
  if (since) {
    filter.updatedAt = { gte: since };
  }
  return {
    first: Math.min(Math.max(1, Number(first) || PAGE_SIZE), PAGE_SIZE),
    after: after || null,
    filter,
  };
}

// Replace any preexisting lone UTF-16 surrogates with U+FFFD so serialized
// JSON never contains invalid \ud800..\udfff escapes (rejected by platform).
function toWellFormed(text) {
  const str = String(text ?? "");
  if (typeof str.toWellFormed === "function") return str.toWellFormed();
  let out = "";
  for (let i = 0; i < str.length; i++) {
    const code = str.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = i + 1 < str.length ? str.charCodeAt(i + 1) : 0;
      if (next >= 0xdc00 && next <= 0xdfff) {
        out += str[i] + str[i + 1];
        i++;
      } else {
        out += "\uFFFD";
      }
    } else if (code >= 0xdc00 && code <= 0xdfff) {
      out += "\uFFFD";
    } else {
      out += str[i];
    }
  }
  return out;
}

export function cleanText(text) {
  return toWellFormed(text).replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g, "");
}

export function cleanLine(text) {
  return toWellFormed(text).replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim();
}

// Clip by BOTH UTF-16/Unicode character count AND UTF-8 byte count on whole
// code-point boundaries, so output satisfies both Brain's schema char limit
// (196,608 chars) and Brain's 240 KiB rendered file byte limit.
export function clipMarkdown(text, { maxBytes = MAX_MARKDOWN_BYTES, maxChars = MAX_MARKDOWN_CHARS, suffix = "" } = {}) {
  const str = toWellFormed(text);
  const strChars = [...str].length;
  if (strChars <= maxChars && utf8.encode(str).length <= maxBytes) return str;
  const suffixChars = [...suffix].length;
  const suffixBytes = utf8.encode(suffix).length;
  const charLimit = Math.max(0, maxChars - suffixChars);
  const byteLimit = Math.max(0, maxBytes - suffixBytes);
  let out = "";
  let usedChars = 0;
  let usedBytes = 0;
  for (const ch of str) {
    const chBytes = utf8.encode(ch).length;
    if (usedChars + 1 > charLimit || usedBytes + chBytes > byteLimit) break;
    out += ch;
    usedChars++;
    usedBytes += chBytes;
  }
  return suffix ? out + suffix : out;
}

export function clipChars(text, maxChars) {
  const chars = [...toWellFormed(text)];
  return chars.length <= maxChars ? chars.join("") : chars.slice(0, maxChars).join("");
}

export function validIsoTimestamp(raw) {
  if (typeof raw !== "string") return null;
  const trimmed = cleanLine(raw);
  if (!trimmed || trimmed.length > 64) return null;
  const m = ISO_TIMESTAMP_RE.exec(trimmed);
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const dt = new Date(Date.UTC(y, mo - 1, d));
  if (dt.getUTCFullYear() !== y || dt.getUTCMonth() !== mo - 1 || dt.getUTCDate() !== d) return null;
  if (m[4] !== undefined) {
    const [hh, mm, ss] = [Number(m[4]), Number(m[5]), Number(m[6])];
    if (hh > 23 || mm > 59 || ss > 59) return null;
  }
  return trimmed;
}

export function maxIsoTimestamp(a, b) {
  const va = validIsoTimestamp(a);
  const vb = validIsoTimestamp(b);
  if (!va) return vb;
  if (!vb) return va;
  const ta = Date.parse(va);
  const tb = Date.parse(vb);
  if (Number.isFinite(ta) && Number.isFinite(tb)) {
    return tb > ta ? vb : va;
  }
  return vb > va ? vb : va;
}

export function sanitizeExternalId(raw, fallbackPrefix, fallbackId) {
  const tryCandidate = (s) => {
    const cleaned = cleanLine(s);
    if (!cleaned) return null;
    if (SAFE_EXTERNAL_ID.test(cleaned) && !cleaned.includes("..") && !cleaned.includes(".conflict-")) {
      return cleaned;
    }
    return null;
  };
  const direct = tryCandidate(raw);
  if (direct) return direct;
  const rawFallback = cleanLine(fallbackId);
  if (!rawFallback) {
    throw new Error(`Linear ${fallbackPrefix} node is missing a usable identifier/id`);
  }
  const normalized = rawFallback
    .replace(/[^A-Za-z0-9._:@-]+/g, "-")
    .replace(/\.{2,}/g, "-")
    .replace(/\.conflict-/g, "-")
    .replace(/^\.+/, "");
  const fb = `${fallbackPrefix}:${normalized}`;
  const safeFb = tryCandidate(fb.slice(0, 128));
  if (!safeFb) {
    throw new Error(`Linear ${fallbackPrefix} node id could not be sanitized into a safe externalId`);
  }
  return safeFb;
}

function sanitizeUrl(raw) {
  if (typeof raw !== "string") return undefined;
  const trimmed = cleanLine(raw);
  if (!trimmed || trimmed.length > 2048) return undefined;
  return trimmed;
}

function formatPriority(issue) {
  if (typeof issue?.priorityLabel === "string" && issue.priorityLabel.trim()) {
    return cleanLine(issue.priorityLabel);
  }
  const map = { 0: "No priority", 1: "Urgent", 2: "High", 3: "Medium", 4: "Low" };
  return map[issue?.priority] ?? null;
}

// Guarantee a single item fits inside the 256 KiB `job.invoke` input envelope
// even if heavy JSON escaping (quotes, backslashes, newlines) inflates size.
function fitItemToInvokeEnvelope(item, maxBytes = MAX_INVOKE_INPUT_BYTES) {
  const suffix = "\n\n_(Truncated to fit Brain ingest size limit.)_\n";
  let current = item;
  for (let limit = MAX_MARKDOWN_BYTES; limit >= 4096; limit = Math.floor(limit * 0.75)) {
    const payloadBytes = utf8.encode(JSON.stringify({ items: [current] })).length;
    if (payloadBytes <= maxBytes) return current;
    current = {
      ...current,
      markdown: clipMarkdown(current.markdown, { maxBytes: limit, maxChars: Math.min(limit, MAX_MARKDOWN_CHARS), suffix }),
    };
  }
  return current;
}

export function normalizeIssue(issue, { wiki, origin = null } = {}) {
  if (!issue || typeof issue !== "object") {
    throw new Error("Linear issue node must be an object");
  }
  const externalId = sanitizeExternalId(issue.identifier, "issue", issue.id);
  const identifier = cleanLine(issue.identifier || "") || externalId;
  const rawTitle = cleanLine(issue.title || "") || identifier;
  const fullTitle = rawTitle.startsWith(`${identifier}:`) ? rawTitle : `${identifier}: ${rawTitle}`;
  const title = clipChars(fullTitle, 256);
  const occurredAt = validIsoTimestamp(issue.updatedAt) || validIsoTimestamp(issue.createdAt);
  const url = sanitizeUrl(issue.url);

  const lines = [`# ${fullTitle}`, ""];
  if (issue.team?.name || issue.team?.key) {
    const teamLabel = issue.team.name && issue.team.key
      ? `${cleanLine(issue.team.name)} (\`${cleanLine(issue.team.key)}\`)`
      : cleanLine(issue.team.name || issue.team.key);
    lines.push(`- **Team:** ${teamLabel}`);
  }
  if (issue.project?.name) {
    lines.push(`- **Project:** ${cleanLine(issue.project.name)}`);
  }
  if (issue.state?.name) {
    lines.push(`- **State:** ${cleanLine(issue.state.name)}`);
  }
  const prio = formatPriority(issue);
  if (prio) {
    lines.push(`- **Priority:** ${prio}`);
  }
  if (issue.assignee?.name || issue.assignee?.email) {
    lines.push(`- **Assignee:** ${cleanLine(issue.assignee.name || issue.assignee.email)}`);
  }
  const labelNodes = Array.isArray(issue.labels?.nodes) ? issue.labels.nodes : [];
  const labelNames = labelNodes.map((l) => cleanLine(l?.name || "")).filter(Boolean);
  if (labelNames.length > 0) {
    lines.push(`- **Labels:** ${labelNames.join(", ")}`);
  }
  if (issue.dueDate) {
    lines.push(`- **Due:** ${cleanLine(issue.dueDate)}`);
  }
  if (occurredAt) {
    lines.push(`- **Updated:** ${occurredAt}`);
  }
  if (url) {
    lines.push(`- **URL:** ${url}`);
  }

  lines.push("", "## Description", "");
  const desc = cleanText(issue.description || "").trim();
  lines.push(desc || "(No description)");

  const rawComments = Array.isArray(issue.comments?.nodes) ? issue.comments.nodes : [];
  const comments = rawComments
    .filter((c) => c && typeof c === "object" && cleanText(c.body || "").trim())
    .slice()
    .sort((a, b) => String(a.createdAt || "").localeCompare(String(b.createdAt || "")) || String(a.id || "").localeCompare(String(b.id || "")));

  if (comments.length > 0) {
    lines.push("", "## Comments", "");
    for (const c of comments) {
      const author = cleanLine(c.user?.name || c.user?.email || "Unknown");
      const at = validIsoTimestamp(c.createdAt) || validIsoTimestamp(c.updatedAt) || "";
      lines.push(at ? `### ${author} — ${at}` : `### ${author}`, "");
      lines.push(cleanText(c.body).trim(), "");
    }
  }

  const markdown = clipMarkdown(lines.join("\n").trimEnd() + "\n", {
    maxBytes: MAX_MARKDOWN_BYTES,
    maxChars: MAX_MARKDOWN_CHARS,
    suffix: "\n\n_(Truncated to fit Brain ingest size limit.)_\n",
  });
  const item = {
    source: SOURCE_KIND,
    externalId,
    wiki,
    title,
    markdown,
  };
  if (url) item.url = url;
  if (occurredAt) item.occurredAt = occurredAt;
  if (origin) item.origin = clipChars(cleanLine(origin), 128);
  return fitItemToInvokeEnvelope(item);
}

export function normalizeDocument(doc, { wiki, origin = null } = {}) {
  if (!doc || typeof doc !== "object") {
    throw new Error("Linear document node must be an object");
  }
  const rawId = cleanLine(doc.id || doc.slugId || "");
  if (!rawId) {
    throw new Error("Linear document node is missing a usable id/slugId");
  }
  const externalId = sanitizeExternalId(`doc:${rawId}`, "doc", rawId);
  const rawTitle = cleanLine(doc.title || "") || cleanLine(doc.slugId || "") || externalId;
  const title = clipChars(rawTitle, 256);
  const occurredAt = validIsoTimestamp(doc.updatedAt) || validIsoTimestamp(doc.createdAt);
  const url = sanitizeUrl(doc.url);

  const lines = [`# ${rawTitle}`, "", "- **Type:** Linear Document"];
  if (doc.project?.name) {
    lines.push(`- **Project:** ${cleanLine(doc.project.name)}`);
  }
  if (doc.creator?.name || doc.creator?.email) {
    lines.push(`- **Author:** ${cleanLine(doc.creator.name || doc.creator.email)}`);
  }
  if (occurredAt) {
    lines.push(`- **Updated:** ${occurredAt}`);
  }
  if (url) {
    lines.push(`- **URL:** ${url}`);
  }

  lines.push("");
  const content = cleanText(doc.content || "").trim();
  lines.push(content || "(Empty document)");

  const markdown = clipMarkdown(lines.join("\n").trimEnd() + "\n", {
    maxBytes: MAX_MARKDOWN_BYTES,
    maxChars: MAX_MARKDOWN_CHARS,
    suffix: "\n\n_(Truncated to fit Brain ingest size limit.)_\n",
  });
  const item = {
    source: SOURCE_KIND,
    externalId,
    wiki,
    title,
    markdown,
  };
  if (url) item.url = url;
  if (occurredAt) item.occurredAt = occurredAt;
  if (origin) item.origin = clipChars(cleanLine(origin), 128);
  return fitItemToInvokeEnvelope(item);
}

// Partition normalized items into `job.invoke(brain, "ingest", { items })`
// batches bounded by BOTH item count (<= 16) AND serialized JSON byte size
// (<= 220 KiB, safely inside Fragment's 256 KiB operation input limit).
export function partitionIngestBatches(items, { maxItems = PAGE_SIZE, maxBytes = MAX_INVOKE_INPUT_BYTES } = {}) {
  const batches = [];
  let current = [];
  for (const item of items) {
    const fitted = fitItemToInvokeEnvelope(item, maxBytes);
    if (current.length > 0) {
      const candidate = [...current, fitted];
      const bytes = utf8.encode(JSON.stringify({ items: candidate })).length;
      if (candidate.length > maxItems || bytes > maxBytes) {
        batches.push(current);
        current = [fitted];
        continue;
      }
      current = candidate;
    } else {
      current = [fitted];
    }
  }
  if (current.length > 0) batches.push(current);
  return batches;
}

export function validateConfig(input) {
  if (!input || typeof input !== "object") {
    throw new Error("configuration must be an object");
  }
  const scopeType = input.scopeType;
  if (scopeType !== "team" && scopeType !== "project") {
    throw new Error("scopeType must be \"team\" or \"project\"");
  }
  const scopeId = cleanLine(input.scopeId || "");
  if (!scopeId || scopeId.length > 128) {
    throw new Error("scopeId must be a non-empty Linear team or project ID");
  }
  const scopeLabel = clipChars(cleanLine(input.scopeLabel || scopeId), 160);
  const includeIssues = input.includeIssues !== undefined ? Boolean(input.includeIssues) : true;
  const includeDocs = input.includeDocs !== undefined ? Boolean(input.includeDocs) : true;
  if (!includeIssues && !includeDocs) {
    throw new Error("enable at least one of includeIssues or includeDocs");
  }
  const brain = cleanLine(input.brain || "");
  if (!SAFE_FRAGMENT_NAME.test(brain)) {
    throw new Error("brain must be a full fragment name (label--suffix, e.g. support-brain--a1b2)");
  }
  const wiki = cleanLine(input.wiki || "");
  if (!SAFE_WIKI.test(wiki) || RESERVED_WIKIS.has(wiki) || wiki.includes(".conflict-")) {
    throw new Error("wiki must be a safe lowercase folder name (not site or applib)");
  }
  const enabled = input.enabled !== undefined ? Boolean(input.enabled) : true;
  return {
    scopeType,
    scopeId,
    scopeLabel,
    includeIssues,
    includeDocs,
    brain,
    wiki,
    enabled,
  };
}

// Validate a Linear GraphQL connection object (`issues` or `documents`) before
// processing or advancing any cursor so malformed payloads never silently finish a sweep.
export function extractConnectionPage(data, fieldName) {
  if (!data || typeof data !== "object") {
    throw new Error(`Malformed Linear response: missing data for ${fieldName}`);
  }
  const conn = data[fieldName];
  if (!conn || typeof conn !== "object" || !Array.isArray(conn.nodes)) {
    throw new Error(`Malformed Linear response: missing ${fieldName}.nodes array`);
  }
  const pageInfo = conn.pageInfo;
  if (!pageInfo || typeof pageInfo !== "object" || typeof pageInfo.hasNextPage !== "boolean") {
    throw new Error(`Malformed Linear response: missing ${fieldName}.pageInfo.hasNextPage`);
  }
  if (pageInfo.hasNextPage && (typeof pageInfo.endCursor !== "string" || !pageInfo.endCursor.trim())) {
    throw new Error(`Malformed Linear response: ${fieldName}.pageInfo.hasNextPage is true without endCursor`);
  }
  return {
    nodes: conn.nodes,
    pageInfo: {
      hasNextPage: pageInfo.hasNextPage,
      endCursor: typeof pageInfo.endCursor === "string" && pageInfo.endCursor.trim() ? pageInfo.endCursor : null,
    },
  };
}

// Cursor discipline: a batch is confirmed ONLY when rejected === 0, every item
// succeeded as "created" or "skipped_duplicate" with a non-empty commit, and
// res.commit is non-null whenever any item was newly created.
export function isBatchConfirmed(res, expectedCount) {
  if (!res || typeof res !== "object") return false;
  if (res.rejected !== 0) return false;
  if (!Array.isArray(res.items) || res.items.length !== expectedCount) return false;
  const created = Number(res.created ?? 0);
  if (created > 0 && (typeof res.commit !== "string" || !res.commit.trim())) {
    return false;
  }
  for (const item of res.items) {
    if (!item || typeof item !== "object") return false;
    if (item.status !== "created" && item.status !== "skipped_duplicate") return false;
    if (typeof item.commit !== "string" || !item.commit.trim()) return false;
  }
  return true;
}

export function emptyStreamState() {
  return {
    since: null,
    cursor: null,
    sweepSince: null,
    sweepHighWater: null,
  };
}

// Two-phase watermark + active sweep cursor transition (called ONLY after
// isBatchConfirmed returns true for EVERY sub-batch of the page, or for an empty page).
export function computeNextStreamState(current, { nodes = [], pageInfo } = {}) {
  if (!pageInfo || typeof pageInfo !== "object" || typeof pageInfo.hasNextPage !== "boolean") {
    throw new Error("Malformed Linear pageInfo: hasNextPage must be a boolean");
  }
  if (pageInfo.hasNextPage && (typeof pageInfo.endCursor !== "string" || !pageInfo.endCursor.trim())) {
    throw new Error("Malformed Linear pageInfo: hasNextPage is true without endCursor");
  }
  const prev = current || emptyStreamState();
  const activeSweepSince = prev.cursor !== null ? prev.sweepSince : prev.since;
  let highWater = prev.cursor !== null ? prev.sweepHighWater : null;
  for (const node of nodes) {
    highWater = maxIsoTimestamp(highWater, node?.updatedAt || node?.createdAt);
  }
  if (pageInfo.hasNextPage) {
    return {
      since: prev.since,
      cursor: pageInfo.endCursor,
      sweepSince: activeSweepSince,
      sweepHighWater: highWater,
      hasMore: true,
    };
  }
  return {
    since: maxIsoTimestamp(prev.since, highWater),
    cursor: null,
    sweepSince: null,
    sweepHighWater: null,
    hasMore: false,
  };
}

export function isExpiredCursorError(message, graphqlErrors = []) {
  const texts = [String(message || "")];
  for (const e of Array.isArray(graphqlErrors) ? graphqlErrors : []) {
    if (e?.message) texts.push(String(e.message));
    if (e?.extensions?.userPresentableMessage) texts.push(String(e.extensions.userPresentableMessage));
  }
  const combined = texts.join(" ").toLowerCase();
  return /\bcursor\b/.test(combined) && /(invalid|expired|malformed|not found|argument)/.test(combined);
}

// Never echo raw HTTP response bodies into persisted errors (privacy).
export function classifyLinearError(status, parsedBody) {
  const errors = Array.isArray(parsedBody?.errors) ? parsedBody.errors : [];
  const first = errors[0];
  const code = typeof first?.extensions?.code === "string" ? cleanLine(first.extensions.code) : "";
  if (status === 401 || code === "AUTHENTICATION_ERROR") {
    return "Linear authentication failed (401). Reconnect Linear in Settings → Connections → Linear.";
  }
  if (status === 403 || code === "FORBIDDEN") {
    return "Linear refused access (403). Check your Linear connection and workspace permissions.";
  }
  if (status === 429 || code === "RATELIMITED") {
    return "Linear rate limit reached (429). Sync will retry on the next tick.";
  }
  if (code) {
    return `Linear GraphQL error (${code}).`;
  }
  if (first && typeof first.message === "string" && first.message.trim()) {
    // Only preserve short, non-echoing structural error text (e.g. cursor/query error).
    return cleanLine(first.message).slice(0, 160);
  }
  return `Linear API request failed (HTTP ${status}).`;
}

export function summarizeError(err) {
  const msg = err instanceof Error ? err.message : String(err ?? "unknown error");
  if (msg.includes(`This app needs ${LINEAR_PLACEHOLDER}`)) {
    return `Linear connection is not lent yet. Lend Linear as ${LINEAR_PLACEHOLDER} in Settings → Secrets → Lend connected account (or run: fragment vault set linear-chute --connection linear --app <this-chute>=${LINEAR_PLACEHOLDER}).`;
  }
  if (msg.includes("not granted")) {
    return `${cleanLine(msg).slice(0, 200)}. Run: fragment grant add <this-chute> <brain> ingest`;
  }
  return cleanLine(msg).slice(0, 280);
}
