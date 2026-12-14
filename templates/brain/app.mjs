// The brain template's code (docs/cloudflare-v1.md, decision 30). A brain is
// a fragment app whose files are the knowledge, laid out as Finite Brain
// lays it out: each top-level folder a wiki (raw/ wiki/ inventory/
// datasets/ output/, index.md, log.md), and the brain's AGENTS.md on how an
// agent keeps one (the template's, held to applib/guide.mjs). It runs from
// the platform's release (decision 40): a brain's repo holds only its face
// (fragment.json) and its files; the release adds AGENTS.md and a front
// page (index.md) beneath them.
//
// Search is the fragment's own index (docs/api.md, "A fragment's search"),
// by words and by meaning, written and asked through `this.searchIndex`:
// each markdown page a source (its path; its bytes' sha256 under `FORMAT`
// the revision, so a new format writes every page again), cut into sections
// by applib/sections.mjs, a section's wiki links as their words (`linkWords`:
// so every reader of the index, ⌘K's Knowledge, `fragment search` and the
// brain's own page, shows "frost dates", not "[[frost-dates]]"). Each move
// of main runs `changed` (fragment.json's file trigger), and so does each install of a
// new release (its installed trigger: an index of an older `FORMAT` is
// rebuilt with no one acting), a job: it marks the paths that
// moved (`mark`, a mutation, which open pages follow), then takes them in
// batches (`reindex`, a query that reads the files at main and writes the
// index) until none are left for it, and goes on in a run of its own past
// one run's steps. A batch claims its pages (a claim lapses in
// `CLAIM_MS`), so runs side by side take different pages and nothing is
// read or embedded twice: any member may start `changed` (the page does,
// when the index is behind), and a start with nothing left to do takes two
// steps. Each write and delete carries its batch's generation as a fence,
// and the index refuses one below the last it took for the page, so a
// batch that read a page before a newer one wrote or deleted it never
// lands over that. Every page a batch takes is written through its fence,
// its bytes unchanged too: the index writes (and embeds) nothing for a
// revision it holds, but takes the newer fence, so an older batch's write
// still on its way is refused. A full pass (an editor's, or an index its
// embedding model emptied) takes every page; one main deletes leaves the
// index.
//
// Its page is the platform's files view (fragment.json `files`, FIN-372):
// the tree and reader every fragment has, with the fragment's search, and
// this brain's status line (`index_status`'s `line` and `busy`). It catches
// up on its own: each move of main (its file trigger), each new release
// (installed), and when someone comes back to it (woke: once an activation
// of its object, for a person or an agent), a run of `changed`, two steps
// when nothing is left.
import { DurableObject } from "cloudflare:workers";
import { GUIDE } from "./applib/guide.mjs";
import { SECTIONS_MAX, linkWords, sections, stem } from "./applib/sections.mjs";

// The index's shape: a brain whose index is another rebuilds it from its files.
// 2: a section's wiki links as their words (FIN-367)
const FORMAT = "brain-index-2";
// Capability calls (`this.files`, `this.searchIndex`) one call into the
// app may make: one subrequest each (measured on a preview, 2026-11-01).
// The platform once held a call to 50 subrequests, which Cloudflare counts
// for a facet's whole life instead (docs/technical-debt-ledger.md, "An app
// facet's subrequests are the account's"); a batch keeps to them still.
export const CALLS_MAX = 50;
// A page's calls in a batch: its listing, its read, and its write or delete.
const PAGE_CALLS = 3;
// A full pass's own call, before its first batch: the listing of every file.
const PASS_CALLS = 1;
// Files one reindex reads and writes: as many as its calls allow, and no
// more than 8 (each embedded: well inside a call's time).
const BATCH = Math.min(8, Math.floor((CALLS_MAX - PASS_CALLS) / PAGE_CALLS));
// A run's reindex steps (a job takes 256 steps; mark is one, and the next
// run's start another).
const STEPS_MAX = 240;
// Runs that go on from one another (a run's job call is one hop deeper, and
// 16 hops is the platform's bound).
const HOPS_MAX = 12;
// The paths one mark takes (what a file trigger passes: past it, `more`).
const PATHS_MAX = 200;
// A page is read whole up to the platform's read limit; a larger one is a blob.
const PAGE_MAX_BYTES = 1024 * 1024;
// A batch's claim on its pages: past this, another batch may take them.
const CLAIM_MS = 2 * 60 * 1000;
// A wait the search service asks for (429 `rate_limited`, its
// `retry_after_ms`), within these bounds; one that names none, a minute (a
// rate window's).
const WAIT_DEFAULT_MS = 60 * 1000;
const WAIT_MIN_MS = 1000;
const WAIT_MAX_MS = 10 * 60 * 1000;
const RESULTS_DEFAULT = 10;
const RESULTS_MAX = 50;
const SKIPPED_LISTED = 20;
// What a source takes (fragment_proto::search and fragment_core::searchable).
const SOURCE_MAX_BYTES = 512;
const TITLE_MAX_BYTES = 512;
const HEADING_MAX_BYTES = 512;
const CONTEXT_MAX = 8;
const CONTEXT_ITEM_MAX_BYTES = 256;
const FIELD_MAX_BYTES = 64;
// Brain Ingest v1 bounds (docs/brain-ingest.md).
const INGEST_BATCH_MAX = 16;
const INGEST_WRITE_MAX_BYTES = 256 * 1024;
const INGEST_ITEM_MAX_BYTES = 240 * 1024;
const INGEST_PATH_MAX_BYTES = 300;
const INGEST_RETRIES_MAX = 3;
const CAPTURES_LIMIT_DEFAULT = 50;
const CAPTURES_LIMIT_MAX = 200;
const RESERVED_WIKIS = new Set(["site", "applib"]);
const SAFE_SEGMENT = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const SAFE_EXTERNAL_ID = /^[A-Za-z0-9][A-Za-z0-9._:@-]{0,127}$/;
const SAFE_FRAGMENT_NAME = /^[a-z0-9][a-z0-9-]{0,62}--[a-z0-9]{4,16}$/;
const ISO_DATE_PREFIX = /^(\d{4})-(\d{2})-(\d{2})(?:$|T)/;
// Default Brain Gardening presets (UTC cron expressions).
const GARDENER_CRONS = Object.freeze({
  off: null,
  hourly: "0 * * * *",
  daily: "0 9 * * *",
  weekly: "0 9 * * mon",
});
const GARDENER_SUMMARY_MAX = 500;

// the fragment's own machinery, which is not the brain's knowledge
const hidden = (p) =>
  p === "fragment.json" || p === "app.mjs" || p.startsWith("site/") || p.startsWith("applib/") ||
  p.startsWith(".") || p.includes("/.") || p.includes(".conflict-");
// what search reads: markdown, but neither a wiki's instructions nor _index.md (which the platform hides)
const indexable = (p) => /\.(md|markdown)$/i.test(p) && !hidden(p) && !/(^|\/)(AGENTS|_index)\.md$/i.test(p);
const wikiOf = (p) => (p.includes("/") ? p.slice(0, p.indexOf("/")) : "");
const editor = (role) => role === "editor" || role === "owner";
const NOTHING_DONE = Object.freeze({ indexed: 0, unchanged: 0, removed: 0, skipped: 0, stale: 0 });
// The wait a 429 asks for, within bounds.
const waitFor = (ms) => (Number.isFinite(ms) && ms > 0 ? Math.min(Math.max(Math.ceil(ms), WAIT_MIN_MS), WAIT_MAX_MS) : WAIT_DEFAULT_MS);

async function sha256(bytes) {
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
}

const utf8 = new TextEncoder();
// At most `max` bytes of `text`, cut at a whole character.
function clip(text, max) {
  if (utf8.encode(text).length <= max) return text;
  let out = "";
  for (const ch of text) {
    if (utf8.encode(out + ch).length > max) break;
    out += ch;
  }
  return out;
}
// Text as the index takes it: no control characters but newlines and tabs.
const clean = (text) => String(text).replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g, "");
const cleanLine = (text) => String(text).replace(/[\u0000-\u001f\u007f]/g, " ").trim();
const wikiField = (path) => clip(clean(wikiOf(path)), FIELD_MAX_BYTES);

function parseIsoDatePrefix(raw) {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  const m = ISO_DATE_PREFIX.exec(trimmed);
  if (!m) return null;
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  const dt = new Date(Date.UTC(y, mo - 1, d));
  if (dt.getUTCFullYear() !== y || dt.getUTCMonth() !== mo - 1 || dt.getUTCDate() !== d) return null;
  return `${m[1]}-${m[2]}-${m[3]}`;
}

function slugOf(externalId) {
  const s = externalId.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48);
  return s || "item";
}

function validateIngestItem(raw, existingWikis) {
  if (!raw || typeof raw !== "object") return { ok: false, reason: "item must be an object" };
  const wiki = typeof raw.wiki === "string" ? raw.wiki : "";
  const source = typeof raw.source === "string" ? raw.source : "";
  const externalId = typeof raw.externalId === "string" ? raw.externalId : "";
  if (!SAFE_SEGMENT.test(wiki) || RESERVED_WIKIS.has(wiki) || wiki.includes(".conflict-")) {
    return { ok: false, reason: `wiki ${JSON.stringify(wiki)} must be a single safe lowercase segment (not site or applib)` };
  }
  if (!existingWikis.has(wiki)) {
    return { ok: false, reason: `wiki ${JSON.stringify(wiki)} does not exist in this brain; create ${wiki}/index.md first` };
  }
  if (!SAFE_SEGMENT.test(source) || source === "assets" || source.includes(".conflict-")) {
    return { ok: false, reason: `source ${JSON.stringify(source)} must be a single safe lowercase segment (not assets)` };
  }
  if (!SAFE_EXTERNAL_ID.test(externalId) || externalId.includes("..") || externalId.includes(".conflict-")) {
    return { ok: false, reason: `externalId ${JSON.stringify(externalId)} must be a single safe segment without '/', '..', or leading '.'` };
  }
  const title = typeof raw.title === "string" ? cleanLine(raw.title) : "";
  if (!title) return { ok: false, reason: "title must be non-empty" };
  const markdown = typeof raw.markdown === "string" ? clean(raw.markdown) : "";
  if (!markdown.trim()) return { ok: false, reason: "markdown must be non-empty" };
  let url = null;
  if (raw.url !== undefined && raw.url !== null) {
    if (typeof raw.url !== "string" || /[\u0000-\u001f\u007f]/.test(raw.url)) {
      return { ok: false, reason: "url must be a single-line string without control characters" };
    }
    const trimmed = raw.url.trim();
    if (trimmed.length > 2048) return { ok: false, reason: "url exceeds 2048 characters" };
    url = trimmed || null;
  }
  let occurredAt = null;
  let occurredDate = null;
  if (raw.occurredAt !== undefined && raw.occurredAt !== null) {
    if (typeof raw.occurredAt !== "string" || /[\u0000-\u001f\u007f]/.test(raw.occurredAt)) {
      return { ok: false, reason: "occurredAt must be an ISO-8601 date or timestamp" };
    }
    const trimmed = raw.occurredAt.trim();
    if (trimmed) {
      occurredDate = parseIsoDatePrefix(trimmed);
      if (!occurredDate) return { ok: false, reason: `occurredAt ${JSON.stringify(trimmed)} must start with a valid YYYY-MM-DD date` };
      occurredAt = trimmed;
    }
  }
  let origin = null;
  if (raw.origin !== undefined && raw.origin !== null) {
    if (typeof raw.origin !== "string" || /[\u0000-\u001f\u007f]/.test(raw.origin)) {
      return { ok: false, reason: "origin must be a single-line string without control characters" };
    }
    const trimmed = raw.origin.trim();
    if (trimmed.length > 128) return { ok: false, reason: "origin exceeds 128 characters" };
    origin = trimmed || null;
  }
  return { ok: true, item: { wiki, source, externalId, title, url, occurredAt, occurredDate, markdown, origin } };
}

function renderCapture({ title, source, externalId, url, occurredAt, capturedDate, origin, contentHash, markdown }) {
  const lines = [
    "---",
    "type: source",
    `title: ${JSON.stringify(title)}`,
    `source_kind: ${JSON.stringify(source)}`,
    `external_id: ${JSON.stringify(externalId)}`,
  ];
  if (url) lines.push(`source: ${JSON.stringify(url)}`);
  if (occurredAt) lines.push(`occurred_at: ${JSON.stringify(occurredAt)}`);
  lines.push(`captured: ${JSON.stringify(capturedDate)}`);
  if (origin) lines.push(`origin: ${JSON.stringify(origin)}`);
  lines.push(`content_hash: ${JSON.stringify(`sha256:${contentHash}`)}`);
  lines.push("---", "");
  const body = markdown.endsWith("\n") ? markdown : `${markdown}\n`;
  return `${lines.join("\n")}\n${body}`;
}

function frontmatterMatches(text, { source, externalId, contentHash }) {
  if (typeof text !== "string" || !text.startsWith("---\n")) return false;
  const end = text.indexOf("\n---\n", 4);
  if (end === -1) return false;
  const lines = text.slice(4, end).split("\n");
  return (
    lines.includes(`source_kind: ${JSON.stringify(source)}`) &&
    lines.includes(`external_id: ${JSON.stringify(externalId)}`) &&
    lines.includes(`content_hash: ${JSON.stringify(`sha256:${contentHash}`)}`)
  );
}

function defaultGardenerConfig() {
  return {
    revision: 0,
    cadence: "off",
    agent: null,
    agentIdentity: null,
    agentOwner: null,
    digestChat: null,
    scheduleId: null,
    explicitlyDisabled: false,
    autoEnabled: false,
    lastGardenedAt: null,
    lastSummary: null,
    configuredBy: null,
    configuredAt: null,
  };
}

function normalizeFragmentOpt(value, field) {
  if (value === null || value === undefined || value === "") return null;
  if (typeof value !== "string" || !SAFE_FRAGMENT_NAME.test(value.trim())) {
    throw new Error(`${field} must be a full fragment name (<label>--<suffix>) or null`);
  }
  return value.trim();
}

function normalizeIdOpt(value, field) {
  if (value === null || value === undefined || value === "") return null;
  if (typeof value !== "string" || /[\u0000-\u001f\u007f]/.test(value)) {
    throw new Error(`${field} must be a single-line identity string or null`);
  }
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 128) throw new Error(`${field} must be 1..=128 characters`);
  return trimmed;
}

function buildGardenerPrompt({ brain, digestChat }) {
  const target = brain || "<this-brain>";
  const header = brain ? `Garden brain ${brain}` : "Garden brain";
  const delivery = digestChat
    ? "After calling ack_captures, post a concise digest of what you synthesized and which wiki pages changed in this chat."
    : "After calling ack_captures, reply with exactly [SILENT] so no message is posted to chat unless an error prevented gardening.";
  return [
    header,
    "",
    `Follow the brain's gardening guide (fragment call ${target} guide --input '{}'):`,
    `1. List unsynthesized captures: fragment call ${target} pending_captures --input '{"limit":50}'. If pending is 0, stop and reply with exactly [SILENT].`,
    "2. Read each new raw file under <wiki>/raw/ (preferring the latest snapshot if supersededBy is set), synthesize durable knowledge into <wiki>/wiki/, update <wiki>/index.md, append one dated summary entry to <wiki>/log.md, and note follow-ups in <wiki>/inventory/. Never edit files in raw/.",
    `3. Mark swept captures synthesized with a short one-line summary: fragment call ${target} ack_captures --input '{"ids":[...],"summary":"<concise summary>"}'.`,
    `4. ${delivery}`,
  ].join("\n");
}

function buildGardenerRecord({ brain, digestChat }) {
  const record = { kind: "routine", text: buildGardenerPrompt({ brain, digestChat }) };
  if (digestChat) record.chat = digestChat;
  return record;
}

function buildGardenerSchedule(cfg, brain) {
  const cron = GARDENER_CRONS[cfg.cadence] ?? null;
  if (!cron || !cfg.agent || !brain) return null;
  return {
    cron,
    channel: "tasks",
    record: buildGardenerRecord({ brain, digestChat: cfg.digestChat }),
    when: {
      fragment: brain,
      op: "gardener_check",
      input: { agent: cfg.agent, revision: cfg.revision ?? 0 },
      field: "due",
    },
  };
}

// A page as its index's source: its sections, each with the headings above
// it as context, its wiki a field (a search narrows by it).
function source(path, revision, page) {
  const wiki = wikiField(path);
  const out = { source: path, revision, title: clip(clean(page.title), TITLE_MAX_BYTES), sections: [] };
  if (wiki) out.fields = { wiki };
  page.sections.forEach((s, i) => {
    const text = clean(linkWords(s.body));
    if (!text.trim()) return;
    const section = { id: `s${i}`, text, context: s.ancestry.slice(-CONTEXT_MAX).map((a) => clip(clean(a), CONTEXT_ITEM_MAX_BYTES)) };
    if (s.heading) section.heading = clip(clean(s.heading), HEADING_MAX_BYTES);
    out.sections.push(section);
  });
  return out;
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    const sql = ctx.storage.sql;
    sql.exec("CREATE TABLE IF NOT EXISTS brain_state (k TEXT PRIMARY KEY, v TEXT NOT NULL)");
    if (this.#get("format") !== FORMAT) {
      // a new shape (or none yet): drop what was (an older index of the
      // app's own included), and rebuild it all from the files
      ctx.storage.transactionSync(() => {
        sql.exec("DROP TABLE IF EXISTS sections");
        sql.exec("DROP TABLE IF EXISTS pages");
        sql.exec("DROP TABLE IF EXISTS dirty");
        this.#set("format", FORMAT);
        this.#set("full", "1");
      });
    }
    // a marked path: its newest mark's generation, and a batch's claim on
    // it (when, and which batch)
    sql.exec("CREATE TABLE IF NOT EXISTS dirty (path TEXT PRIMARY KEY, gen INTEGER NOT NULL, claimed INTEGER, by TEXT)");
    // a page as last written (its hash) or left out (`skipped`, why)
    sql.exec(`CREATE TABLE IF NOT EXISTS pages (
      path TEXT PRIMARY KEY, wiki TEXT NOT NULL, title TEXT NOT NULL, hash TEXT NOT NULL,
      bytes INTEGER NOT NULL, sections INTEGER NOT NULL, skipped TEXT, at INTEGER NOT NULL)`);
    // Brain Ingest v1: durable capture ledger (kept across index format rebuilds).
    // Deduplicates identical captures by (wiki, source, external_id, content_hash)
    // and tracks unsynthesized raw captures for the Gardener routine.
    sql.exec(`CREATE TABLE IF NOT EXISTS captures (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      wiki TEXT NOT NULL,
      source TEXT NOT NULL,
      external_id TEXT NOT NULL,
      content_hash TEXT NOT NULL,
      path TEXT NOT NULL UNIQUE,
      title TEXT NOT NULL,
      url TEXT,
      occurred_at TEXT,
      origin TEXT,
      commit_sha TEXT NOT NULL,
      captured_at INTEGER NOT NULL,
      synthesized_at INTEGER,
      UNIQUE (wiki, source, external_id, content_hash))`);
    sql.exec("CREATE INDEX IF NOT EXISTS captures_pending ON captures (synthesized_at, id) WHERE synthesized_at IS NULL");
    sql.exec("CREATE INDEX IF NOT EXISTS captures_entity ON captures (wiki, source, external_id, id)");
    // Latest snapshot per (wiki, source, external_id): only the latest snapshot is
    // indexed in search; older immutable snapshots stay in git/raw for citations.
    sql.exec(`CREATE TABLE IF NOT EXISTS latest_captures (
      wiki TEXT NOT NULL,
      source TEXT NOT NULL,
      external_id TEXT NOT NULL,
      capture_id INTEGER NOT NULL,
      path TEXT NOT NULL,
      content_hash TEXT NOT NULL,
      updated_at INTEGER NOT NULL,
      PRIMARY KEY (wiki, source, external_id))`);
    // Per-run capture timestamp anchor so explicit workflow replays derive the
    // exact same dated paths as attempt 1 even across a UTC day boundary.
    sql.exec(`CREATE TABLE IF NOT EXISTS ingest_runs (
      run_id INTEGER PRIMARY KEY,
      captured_at INTEGER NOT NULL,
      captured_date TEXT NOT NULL)`);
  }

  #get(k) {
    return this.ctx.storage.sql.exec("SELECT v FROM brain_state WHERE k = ?", k).toArray()[0]?.v ?? null;
  }

  #set(k, v) {
    this.ctx.storage.sql.exec("INSERT INTO brain_state (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v", k, String(v));
  }

  #unset(k) {
    this.ctx.storage.sql.exec("DELETE FROM brain_state WHERE k = ?", k);
  }

  // A counter of the index's own: generations of marks, and pages written.
  #bump(k) {
    const n = Number(this.#get(k) ?? 0) + 1;
    this.#set(k, n);
    return n;
  }

  #pending() {
    return this.ctx.storage.sql.exec("SELECT COUNT(*) AS n FROM dirty").one().n + (this.#get("full") !== null ? 1 : 0);
  }

  // What is left of a wait the search service asked for, in milliseconds.
  #waiting() {
    return Math.max(0, Number(this.#get("waiting") ?? 0) - Date.now());
  }

  // Whether a batch is on the index now (a claim is fresh).
  #running() {
    return this.ctx.storage.sql.exec("SELECT COUNT(*) AS n FROM dirty WHERE claimed >= ?", Date.now() - CLAIM_MS).one().n > 0;
  }

  // `path` marked at `gen`. A batch's claim on it stays: that batch, done,
  // lets it go to be read again, so one batch at a time reads a page.
  #dirty(path, gen) {
    this.ctx.storage.sql.exec("INSERT INTO dirty (path, gen) VALUES (?, ?) ON CONFLICT (path) DO UPDATE SET gen = excluded.gen", path, gen);
  }

  // Whether `path` is an older immutable raw capture superseded by a newer
  // snapshot of the same (wiki, source, external_id). Older snapshots remain
  // in git for citations but are excluded from search so stale hits do not
  // fill the search index cap.
  #isSuperseded(path) {
    const sql = this.ctx.storage.sql;
    const cap = sql.exec("SELECT wiki, source, external_id FROM captures WHERE path = ?", path).toArray()[0];
    if (!cap) return false;
    const latest = sql
      .exec("SELECT path FROM latest_captures WHERE wiki = ? AND source = ? AND external_id = ?", cap.wiki, cap.source, cap.external_id)
      .toArray()[0];
    return latest !== undefined && latest.path !== path;
  }

  // ---- the index, kept by the file trigger (or a member's start) ----

  // A run: mark what moved, then index it a batch at a time until no page
  // is left for it; past its steps, a run of its own goes on. What is left
  // that another batch holds, it waits out one claim for, then takes what a
  // batch that died left.
  async changed(input = {}, job) {
    const paths = (Array.isArray(input.paths) ? input.paths : []).filter((p) => typeof p === "string").slice(0, PATHS_MAX);
    // `full` (or more paths than a mark takes) reads every file again
    const full = input.full === true || (Number.isSafeInteger(input.more) && input.more > 0);
    const hop = Number.isSafeInteger(input.hop) && input.hop > 0 ? input.hop : 0;
    const marked = await job.call("mark", { paths, full });
    let last = { claimed: 0, pending: 0 };
    let steps = 0;
    let waited = false;
    let rated = 0;
    while (steps < STEPS_MAX) {
      last = await job.call("reindex", {});
      steps++;
      // the search service asked for a wait (its claims let go): slept out,
      // a durable step, and the run goes on. In the run, not a run of its
      // own: a rebuild may meet more rate windows than a chain has hops.
      if (last.wait > 0) {
        await job.sleep(last.wait);
        steps++;
        rated++;
        continue;
      }
      if (last.claimed > 0) continue;
      if (last.pending === 0 || waited) break;
      await job.sleep(CLAIM_MS + 5000);
      steps++;
      waited = true;
    }
    // its steps ran out with pages left: the work goes on in a run of its own
    const next = (last.claimed > 0 || last.wait > 0) && hop < HOPS_MAX;
    if (next) await job.call("changed", { hop: hop + 1 });
    return { marked: marked.marked, full: marked.full, steps, pending: last.pending, rated, next };
  }

  // The paths that moved, each at a new generation; `full`, an editor's (or
  // a trigger's), asks for every file to be read again. Marking indexes
  // nothing: `changed` does, which a move of main starts, and a wake only
  // when main moved or its last run did not succeed. Its answer says so.
  mark({ paths = [], full = false }, call) {
    const gen = this.#bump("gen");
    const mine = paths.filter(indexable);
    for (const p of mine) this.#dirty(p, gen);
    const may = editor(call.role);
    if (full && may) this.#set("full", "1");
    return { marked: mine.length, full: full && may, gen, hint: "Marked, not indexed: call changed after mark (fragment call <this brain> changed --input '{}')" };
  }

  // One batch: up to `BATCH` marked files no other batch holds, claimed,
  // read at main and written to the index. `full` (an editor's) reads every
  // file again. `claimed` 0: nothing was left for it. A batch that fails
  // lets go of what it holds, for the next to take at once. One the search
  // service turns away for now (429) lets go too, and answers `wait`, its
  // milliseconds: until then a batch claims nothing, and answers what is
  // left of it.
  async reindex({ full = false } = {}, call) {
    const sql = this.ctx.storage.sql;
    // an editor's full pass is kept first: a pause defers it, never drops it
    if (full === true && editor(call?.role)) this.#set("full", "1");
    const until = Number(this.#get("waiting") ?? 0);
    if (until > Date.now()) return { ...NOTHING_DONE, claimed: 0, pending: this.#pending(), wait: until - Date.now() };
    if (until) this.#unset("waiting");
    if (this.#get("full") !== null) await this.#markAll();
    const now = Date.now();
    const by = crypto.randomUUID();
    const rows = sql.exec(
      `UPDATE dirty SET claimed = ?, by = ? WHERE path IN
         (SELECT path FROM dirty WHERE claimed IS NULL OR claimed < ? ORDER BY path LIMIT ?)
       RETURNING path, gen`,
      now, by, now - CLAIM_MS, BATCH,
    ).toArray();
    const done = { ...NOTHING_DONE };
    try {
      for (const row of rows) done[await this.#index(row, by)]++;
    } catch (e) {
      sql.exec("UPDATE dirty SET claimed = NULL, by = NULL WHERE by = ?", by);
      if (e.code !== "rate_limited") throw e;
      const wait = waitFor(e.retry_after_ms);
      this.#set("waiting", String(Date.now() + wait));
      return { ...done, claimed: rows.length, pending: this.#pending(), wait };
    }
    return { ...done, claimed: rows.length, pending: this.#pending(), wait: 0 };
  }

  // A full pass: every markdown file at main, and every page that left it.
  async #markAll() {
    const listed = (await this.files.list("")).map((f) => f.path).filter(indexable);
    const sql = this.ctx.storage.sql;
    this.ctx.storage.transactionSync(() => {
      const gen = this.#bump("gen");
      const have = new Set(listed);
      const gone = sql.exec("SELECT path FROM pages").toArray().map((r) => r.path).filter((p) => !have.has(p));
      for (const p of [...listed, ...gone]) this.#dirty(p, gen);
      this.#unset("full");
    });
  }

  // `src` written at fence `gen`. "indexed", "held" (the index held that
  // revision already), "full" (refused for room), or "stale": a newer
  // batch's write or delete of the page was taken, and this one is not.
  async #write(src, gen) {
    try {
      const wrote = await this.searchIndex.upsert({ ...src, fence: gen });
      if (wrote.cleared) this.#cleared();
      return wrote.written === false ? "held" : "indexed";
    } catch (e) {
      // whatever came of the write, an index it emptied is written whole again
      if (e.cleared) this.#cleared();
      if (e.code === "storage_full") return "full";
      if (e.code === "conflict" && e.fence != null) return "stale";
      throw e;
    }
  }

  // `path` out of the index at fence `gen` (its tombstone stays): false if
  // a newer batch's write or delete of it was taken.
  async #remove(path, gen) {
    try {
      await this.searchIndex.delete({ source: path, fence: gen });
      return true;
    } catch (e) {
      if (e.code === "conflict" && e.fence != null) return false;
      throw e;
    }
  }

  // The index was emptied (its embedding model changed): every page is
  // written again.
  #cleared() {
    this.#set("full", "1");
  }

  // One page, as main holds it now, by the batch `by` that claimed it at
  // `gen`: written to the index (which writes nothing for a revision it
  // holds), or taken out when it is gone, each at fence `gen`. Answers what
  // happened to it.
  // Marked again while it was read, it stays marked, its claim let go, and
  // a batch reads it again; taken by another batch (this one's claim
  // lapsed), that batch decides, and the fences keep this one's effects
  // from landing over its.
  async #index({ path, gen }, by) {
    const sql = this.ctx.storage.sql;
    const prior = sql.exec("SELECT hash FROM pages WHERE path = ?", path).toArray()[0] ?? null;
    const listed = indexable(path) ? ((await this.files.list(path)).find((f) => f.path === path) ?? null) : null;
    const large = listed !== null && (listed.blob === true || listed.size > PAGE_MAX_BYTES);
    const bytes = listed && !large ? await this.files.readBytes(path) : null;
    // what the page is now: its bytes' hash, or its size when it is too large to read
    const hash = listed === null ? null : large ? `large:${listed.size}` : await sha256(bytes);
    let outcome;
    let page = { title: stem(path), sections: [], truncated: false };
    let why = null;
    if (listed === null) {
      // gone, or no longer searched: out of the index, its tombstone kept
      // (the platform forgets a file main deletes too)
      outcome = !(await this.#remove(path, gen)) ? "stale" : prior === null ? "unchanged" : "removed";
    } else if (large || utf8.encode(path).length > SOURCE_MAX_BYTES) {
      outcome = (await this.#remove(path, gen)) ? "skipped" : "stale";
      why = large ? "1 MiB or more: a blob, not read" : `its path is over ${SOURCE_MAX_BYTES} bytes`;
    } else if (this.#isSuperseded(path)) {
      outcome = (await this.#remove(path, gen)) ? "skipped" : "stale";
      why = "superseded by a newer snapshot";
    } else {
      page = sections(path, new TextDecoder().decode(bytes));
      outcome = await this.#write(source(path, `${FORMAT}:${hash}`, page), gen);
      if (outcome === "indexed" || outcome === "held") {
        if (page.truncated) why = `only its first ${SECTIONS_MAX} sections`;
      } else if (outcome === "full") {
        outcome = "skipped";
        why = "the index is full: split this brain into child brains";
      }
    }
    // a revision the index held already is no write
    const told = outcome === "held" ? "unchanged" : outcome;
    return this.ctx.storage.transactionSync(() => {
      const row = sql.exec("SELECT gen, by FROM dirty WHERE path = ?", path).toArray()[0];
      if (row?.by !== by) return told;
      if (row.gen === gen) sql.exec("DELETE FROM dirty WHERE path = ?", path);
      else sql.exec("UPDATE dirty SET claimed = NULL, by = NULL WHERE path = ?", path);
      if (outcome === "unchanged" || outcome === "stale") return told;
      if (outcome === "removed") {
        sql.exec("DELETE FROM pages WHERE path = ?", path);
        this.#bump("writes");
        return told;
      }
      const written = outcome === "indexed" || outcome === "held";
      sql.exec(
        `INSERT INTO pages (path, wiki, title, hash, bytes, sections, skipped, at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (path) DO UPDATE SET wiki = excluded.wiki, title = excluded.title, hash = excluded.hash,
           bytes = excluded.bytes, sections = excluded.sections, skipped = excluded.skipped, at = excluded.at`,
        path, wikiOf(path), page.title, hash, listed.size,
        written ? page.sections.length : 0, why, Date.now(),
      );
      if (outcome !== "held") this.#bump("writes");
      return told;
    });
  }

  // ---- what agents and pages ask ----

  // Ranked sections, by words and by meaning: `{q, results: [{rank, path,
  // wiki, title, heading, ancestry, snippet, signals}], semantic, pending,
  // indexing, waiting_ms, hint?}`. While the index is behind (`indexing`),
  // its answer may be incomplete, and `hint` says how to finish it, or that
  // the search service asked for a pause (`waiting_ms` left of it).
  async search({ q, limit = RESULTS_DEFAULT, wiki = null }) {
    const question = { q, limit: Math.min(Math.max(1, Math.trunc(limit)), RESULTS_MAX) };
    if (wiki !== null) question.fields = { wiki: clip(clean(wiki), FIELD_MAX_BYTES) };
    const found = await this.searchIndex.query(question);
    const results = found.results.map((h, i) => ({
      rank: i + 1,
      path: h.source,
      wiki: wikiOf(h.source),
      title: h.title,
      heading: h.heading ?? null,
      ancestry: h.context ?? [],
      snippet: h.snippet,
      signals: h.signals,
    }));
    const pending = this.#pending();
    const waiting_ms = pending > 0 ? this.#waiting() : 0;
    const answer = { q, results, semantic: found.semantic, pending, indexing: pending > 0, waiting_ms };
    if (waiting_ms > 0) answer.hint = "Indexing: waiting for the search service, which asked for a pause. Its changed job goes on by itself.";
    else if (pending > 0) answer.hint = "Indexing: results may be incomplete. Its changed job finishes it: fragment call <this brain> changed";
    return answer;
  }

  // What the index holds: the brain's pages and their sections, what is
  // pending, whether a run is on it and what is left of a pause the search
  // service asked for, how many pages it has written, the pages it skipped,
  // and the fragment's index's own counts and limits; and, for its page's
  // status line (fragment.json `files.status`), all that said in a `line`,
  // `busy` while there is work under way.
  async index_status() {
    const sql = this.ctx.storage.sql;
    const one = (q) => sql.exec(q).one().n;
    const skipped = sql.exec("SELECT path, skipped FROM pages WHERE skipped IS NOT NULL ORDER BY path LIMIT ?", SKIPPED_LISTED).toArray();
    const pending = this.#pending();
    const waiting_ms = pending > 0 ? this.#waiting() : 0;
    const pages = one("SELECT COUNT(*) AS n FROM pages WHERE skipped IS NULL");
    const left_out = one("SELECT COUNT(*) AS n FROM pages WHERE skipped IS NOT NULL");
    const index = await this.searchIndex.status();
    const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;
    const line =
      waiting_ms > 0
        ? "Indexing: waiting for the search service"
        : pending > 0
          ? `Indexing: ${plural(pending, "page")} to go`
          : pages === 0
            ? "No pages yet"
            : left_out > 0
              ? `${plural(pages, "page")} searchable, ${left_out} left out`
              : `${plural(pages, "page")}, all searchable`;
    return {
      line,
      busy: pending > 0,
      format: FORMAT,
      pages: one("SELECT COUNT(*) AS n FROM pages"),
      sections: one("SELECT COALESCE(SUM(sections), 0) AS n FROM pages"),
      pending,
      indexing: pending > 0,
      running: this.#running(),
      waiting_ms,
      writes: Number(this.#get("writes") ?? 0),
      skipped: skipped.map((r) => ({ path: r.path, why: r.skipped })),
      index: { chunks: index.chunks, chunks_split: index.chunks_split, chunks_max: index.chunks_max, semantic: index.semantic },
    };
  }

  // ---- Brain Ingest v1: batched raw capture + Gardener queue ----

  // Batched ingest job (up to 16 normalized source items per call): validates
  // every item strictly, deduplicates against SQLite and git, writes all new
  // raw snapshots in one atomic commit with `expect: null` (never overwriting
  // existing raw/ files), records captures + latest-snapshot pointers, and
  // ensures superseded snapshots leave the search index.
  async ingest(input = {}, job) {
    const rawItems = Array.isArray(input.items) ? input.items : [];
    if (rawItems.length === 0 || rawItems.length > INGEST_BATCH_MAX) {
      throw new Error(`ingest accepts 1 to ${INGEST_BATCH_MAX} items`);
    }
    const listed = await job.files.list("");
    const existingWikis = new Set();
    const existingPaths = new Set();
    for (const f of listed) {
      existingPaths.add(f.path);
      if (f.path.includes("/") && !hidden(f.path)) {
        const w = wikiOf(f.path);
        if (w && !RESERVED_WIKIS.has(w)) existingWikis.add(w);
      }
    }
    const results = new Array(rawItems.length);
    const valid = [];
    for (let i = 0; i < rawItems.length; i++) {
      const raw = rawItems[i];
      const checked = validateIngestItem(raw, existingWikis);
      if (!checked.ok) {
        results[i] = {
          index: i,
          source: typeof raw?.source === "string" ? raw.source : "",
          externalId: typeof raw?.externalId === "string" ? raw.externalId : "",
          wiki: typeof raw?.wiki === "string" ? raw.wiki : "",
          status: "rejected",
          reason: checked.reason,
        };
        continue;
      }
      const item = checked.item;
      const canonical = JSON.stringify({
        title: item.title,
        url: item.url,
        occurredAt: item.occurredAt,
        markdown: item.markdown,
      });
      const contentHash = await sha256(utf8.encode(canonical));
      valid.push({ index: i, ...item, contentHash });
    }
    if (valid.length === 0) {
      return { commit: null, created: 0, skipped_duplicate: 0, rejected: results.length, items: results };
    }
    const planned = await job.call("ingest_plan", {
      run: Number.isSafeInteger(job?.run) && job.run >= 1 ? job.run : null,
      items: valid.map((v) => ({ index: v.index, wiki: v.wiki, source: v.source, externalId: v.externalId, contentHash: v.contentHash })),
    });
    const capturedDate = planned.capturedDate;
    const seenInBatch = new Map();
    const seenWritePaths = new Set();
    const toWrite = [];
    const recoveredFromGit = [];
    for (const v of valid) {
      const dup = planned.existing[String(v.index)];
      if (dup) {
        results[v.index] = {
          index: v.index,
          source: v.source,
          externalId: v.externalId,
          wiki: v.wiki,
          status: "skipped_duplicate",
          path: dup.path,
          contentHash: v.contentHash,
          commit: dup.commit,
        };
        continue;
      }
      const dedupKey = `${v.wiki}\0${v.source}\0${v.externalId}\0${v.contentHash}`;
      const batchPrior = seenInBatch.get(dedupKey);
      if (batchPrior) {
        results[v.index] = {
          index: v.index,
          source: v.source,
          externalId: v.externalId,
          wiki: v.wiki,
          status: "skipped_duplicate",
          path: batchPrior.path,
          contentHash: v.contentHash,
          commit: null,
          _sameBatchOf: batchPrior.index,
        };
        continue;
      }
      const datePrefix = v.occurredDate || capturedDate;
      // Include (source, externalId, contentHash) in the filename hash so
      // distinct entities whose slugs collapse identically (e.g. foo_bar vs
      // foo-bar) never collide even with identical content.
      const fileHash = await sha256(
        utf8.encode(JSON.stringify({ source: v.source, externalId: v.externalId, contentHash: v.contentHash })),
      );
      const path = `${v.wiki}/raw/${v.source}/${datePrefix}-${slugOf(v.externalId)}-${fileHash.slice(0, 12)}.md`;
      if (utf8.encode(path).length > INGEST_PATH_MAX_BYTES) {
        results[v.index] = {
          index: v.index,
          source: v.source,
          externalId: v.externalId,
          wiki: v.wiki,
          status: "rejected",
          reason: `derived path exceeds ${INGEST_PATH_MAX_BYTES} bytes`,
        };
        continue;
      }
      const rendered = renderCapture({
        title: v.title,
        source: v.source,
        externalId: v.externalId,
        url: v.url,
        occurredAt: v.occurredAt,
        capturedDate,
        origin: v.origin,
        contentHash: v.contentHash,
        markdown: v.markdown,
      });
      const bytes = utf8.encode(rendered).length;
      if (bytes > INGEST_ITEM_MAX_BYTES) {
        results[v.index] = {
          index: v.index,
          source: v.source,
          externalId: v.externalId,
          wiki: v.wiki,
          status: "rejected",
          reason: `rendered capture (${bytes} bytes) exceeds ${INGEST_ITEM_MAX_BYTES} bytes`,
        };
        continue;
      }
      if (existingPaths.has(path)) {
        const existingText = await job.files.read(path);
        if (existingText !== null) {
          if (typeof existingText === "string" && frontmatterMatches(existingText, v)) {
            const st = await job.files.stat(path);
            const commit = st?.commit || "existing";
            seenInBatch.set(dedupKey, { path, index: v.index });
            recoveredFromGit.push({ ...v, path, commit });
            results[v.index] = {
              index: v.index,
              source: v.source,
              externalId: v.externalId,
              wiki: v.wiki,
              status: "skipped_duplicate",
              path,
              contentHash: v.contentHash,
              commit: st?.commit ?? null,
            };
          } else {
            results[v.index] = {
              index: v.index,
              source: v.source,
              externalId: v.externalId,
              wiki: v.wiki,
              status: "rejected",
              reason: "target path already exists with different content",
            };
          }
          continue;
        }
      }
      if (seenWritePaths.has(path)) {
        results[v.index] = {
          index: v.index,
          source: v.source,
          externalId: v.externalId,
          wiki: v.wiki,
          status: "rejected",
          reason: "target path collided with another item in the same batch",
        };
        continue;
      }
      seenWritePaths.add(path);
      seenInBatch.set(dedupKey, { path, index: v.index });
      toWrite.push({ ...v, path, rendered, bytes });
    }
    // Group writes into chunks <= INGEST_WRITE_MAX_BYTES (1 chunk for normal batches).
    const chunks = [];
    let current = [];
    let currentBytes = 0;
    for (const item of toWrite) {
      if (current.length > 0 && currentBytes + item.bytes > INGEST_WRITE_MAX_BYTES) {
        chunks.push(current);
        current = [];
        currentBytes = 0;
      }
      current.push(item);
      currentBytes += item.bytes;
    }
    if (current.length > 0) chunks.push(current);

    let lastCommit = null;
    const toRecord = [...recoveredFromGit];
    for (const chunk of chunks) {
      let pending = chunk;
      for (let attempt = 0; attempt <= INGEST_RETRIES_MAX && pending.length > 0; attempt++) {
        try {
          const wrote = await job.files.writeBatch(
            pending.map((item) => ({ path: item.path, content: item.rendered, expect: null })),
          );
          lastCommit = wrote.commit;
          for (const item of pending) {
            toRecord.push({ ...item, commit: wrote.commit });
            results[item.index] = {
              index: item.index,
              source: item.source,
              externalId: item.externalId,
              wiki: item.wiki,
              status: "created",
              path: item.path,
              contentHash: item.contentHash,
              commit: wrote.commit,
              superseded: null,
            };
          }
          pending = [];
        } catch (e) {
          const msg = String(e?.message || e);
          if (!msg.startsWith("conflict:") || attempt === INGEST_RETRIES_MAX) throw e;
          const remaining = [];
          for (const item of pending) {
            const st = await job.files.stat(item.path);
            if (st) {
              const existingText = await job.files.read(item.path);
              if (typeof existingText === "string" && frontmatterMatches(existingText, item)) {
                toRecord.push({ ...item, commit: st.commit || "existing" });
                results[item.index] = {
                  index: item.index,
                  source: item.source,
                  externalId: item.externalId,
                  wiki: item.wiki,
                  status: "skipped_duplicate",
                  path: item.path,
                  contentHash: item.contentHash,
                  commit: st.commit ?? null,
                };
              } else {
                results[item.index] = {
                  index: item.index,
                  source: item.source,
                  externalId: item.externalId,
                  wiki: item.wiki,
                  status: "rejected",
                  reason: "target path already exists with different content",
                };
              }
            } else {
              remaining.push(item);
            }
          }
          pending = remaining;
        }
      }
    }

    if (toRecord.length > 0) {
      const recorded = await job.call("ingest_record", {
        capturedAt: planned.capturedAt,
        items: toRecord.map((item) => ({
          wiki: item.wiki,
          source: item.source,
          externalId: item.externalId,
          contentHash: item.contentHash,
          path: item.path,
          title: item.title,
          url: item.url,
          occurredAt: item.occurredAt,
          origin: item.origin,
          commit: item.commit,
        })),
      });
      for (const r of results) {
        if (r && r.status === "created" && recorded.superseded[r.path] !== undefined) {
          r.superseded = recorded.superseded[r.path];
        }
      }
      // Ensure superseded older snapshots are removed from the search index
      // even if the git commit's `changed` trigger finished before `ingest_record`.
      if (recorded.supersededPaths.length > 0) {
        await job.call("changed", { paths: recorded.supersededPaths });
      }
    }

    // Back-fill commit SHA (or rejection) for in-batch duplicates.
    for (const r of results) {
      if (r && r._sameBatchOf !== undefined) {
        const ref = results[r._sameBatchOf];
        if (ref?.status === "rejected") {
          r.status = "rejected";
          r.reason = ref.reason;
          delete r.path;
          delete r.contentHash;
          delete r.commit;
        } else {
          r.commit = ref?.commit ?? null;
        }
        delete r._sameBatchOf;
      }
    }

    let created = 0;
    let skipped_duplicate = 0;
    let rejected = 0;
    for (const r of results) {
      if (r.status === "created") created++;
      else if (r.status === "skipped_duplicate") skipped_duplicate++;
      else rejected++;
    }
    return { commit: lastCommit, created, skipped_duplicate, rejected, items: results };
  }

  // Helper mutation for `ingest`: pins capturedAt/capturedDate per run_id (so
  // explicit workflow replays derive identical filenames even across midnight)
  // and checks which prepared items already exist in `captures`.
  ingest_plan({ run = null, items = [] } = {}) {
    const sql = this.ctx.storage.sql;
    let capturedAt = Date.now();
    let capturedDate = new Date(capturedAt).toISOString().slice(0, 10);
    if (Number.isSafeInteger(run) && run >= 1) {
      sql.exec(
        "INSERT OR IGNORE INTO ingest_runs (run_id, captured_at, captured_date) VALUES (?, ?, ?)",
        run, capturedAt, capturedDate,
      );
      const pinned = sql.exec("SELECT captured_at, captured_date FROM ingest_runs WHERE run_id = ?", run).toArray()[0];
      if (pinned) {
        capturedAt = pinned.captured_at;
        capturedDate = pinned.captured_date;
      }
    }
    const existing = {};
    for (const item of items) {
      const row = sql
        .exec(
          "SELECT path, commit_sha FROM captures WHERE wiki = ? AND source = ? AND external_id = ? AND content_hash = ?",
          item.wiki, item.source, item.externalId, item.contentHash,
        )
        .toArray()[0];
      existing[String(item.index)] = row ? { path: row.path, commit: row.commit_sha } : null;
    }
    return { capturedAt, capturedDate, existing };
  }

  // Helper mutation for `ingest`: records committed captures atomically,
  // advances `latest_captures` monotonically (never rolling back to an older
  // or already-recorded snapshot), and marks superseded snapshot paths `dirty`
  // so `changed` removes stale snapshots from the search index.
  ingest_record({ capturedAt, items = [] } = {}) {
    const sql = this.ctx.storage.sql;
    const superseded = {};
    const supersededSet = new Set();
    let dirtyGen = null;
    for (const item of items) {
      const existing = sql
        .exec(
          "SELECT id, path FROM captures WHERE wiki = ? AND source = ? AND external_id = ? AND content_hash = ?",
          item.wiki, item.source, item.externalId, item.contentHash,
        )
        .toArray()[0];
      if (existing) {
        // Already recorded: never roll back `latest_captures` to an older snapshot.
        superseded[item.path] = null;
        continue;
      }
      const inserted = sql
        .exec(
          `INSERT INTO captures (wiki, source, external_id, content_hash, path, title, url, occurred_at, origin, commit_sha, captured_at, synthesized_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)
           ON CONFLICT DO NOTHING RETURNING id`,
          item.wiki, item.source, item.externalId, item.contentHash, item.path,
          item.title, item.url ?? null, item.occurredAt ?? null, item.origin ?? null,
          item.commit, capturedAt,
        )
        .toArray()[0];
      if (!inserted) {
        superseded[item.path] = null;
        continue;
      }
      const captureId = inserted.id;
      const prev = sql
        .exec("SELECT capture_id, path, updated_at FROM latest_captures WHERE wiki = ? AND source = ? AND external_id = ?", item.wiki, item.source, item.externalId)
        .toArray()[0];
      // A delayed recording with an older timestamp must not roll back an
      // already-recorded newer latest snapshot; instead mark this older path
      // dirty so the search index evicts it as superseded. A genuinely newer
      // snapshot recovered from git after an interruption has
      // `capturedAt >= prev.updated_at` and advances `latest_captures`.
      if (prev && (capturedAt < prev.updated_at || prev.capture_id >= captureId)) {
        if (prev.path !== item.path) {
          if (dirtyGen === null) dirtyGen = this.#bump("gen");
          this.#dirty(item.path, dirtyGen);
          supersededSet.add(item.path);
        }
        superseded[item.path] = null;
        continue;
      }
      let prevPath = null;
      if (prev && prev.path !== item.path) {
        prevPath = prev.path;
        if (dirtyGen === null) dirtyGen = this.#bump("gen");
        this.#dirty(prevPath, dirtyGen);
        supersededSet.add(prevPath);
      }
      sql.exec(
        `INSERT INTO latest_captures (wiki, source, external_id, capture_id, path, content_hash, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (wiki, source, external_id) DO UPDATE SET
           capture_id = excluded.capture_id, path = excluded.path, content_hash = excluded.content_hash, updated_at = excluded.updated_at`,
        item.wiki, item.source, item.externalId, captureId, item.path, item.contentHash, capturedAt,
      );
      superseded[item.path] = prevPath;
    }
    return { superseded, supersededPaths: [...supersededSet] };
  }

  // Gardener read query: lists unsynthesized captures (or all captures when
  // `includeSynthesized: true`), ordered oldest first with cursor pagination.
  pending_captures({ wiki = null, source = null, after = 0, limit = CAPTURES_LIMIT_DEFAULT, includeSynthesized = false } = {}) {
    const sql = this.ctx.storage.sql;
    const bounded = Math.min(Math.max(1, Math.trunc(limit)), CAPTURES_LIMIT_MAX);
    const clauses = ["c.id > ?"];
    const args = [Math.max(0, Math.trunc(after))];
    if (!includeSynthesized) clauses.push("c.synthesized_at IS NULL");
    if (wiki !== null) {
      clauses.push("c.wiki = ?");
      args.push(wiki);
    }
    if (source !== null) {
      clauses.push("c.source = ?");
      args.push(source);
    }
    const where = clauses.join(" AND ");
    const rows = sql
      .exec(
        `SELECT c.id, c.wiki, c.source, c.external_id, c.content_hash, c.path, c.title, c.url,
                c.occurred_at, c.origin, c.commit_sha, c.captured_at, c.synthesized_at,
                l.path AS latest_path
         FROM captures c
         LEFT JOIN latest_captures l ON l.wiki = c.wiki AND l.source = c.source AND l.external_id = c.external_id
         WHERE ${where}
         ORDER BY c.id ASC LIMIT ?`,
        ...args, bounded + 1,
      )
      .toArray();
    const more = rows.length > bounded;
    const page = rows.slice(0, bounded).map((r) => ({
      id: r.id,
      wiki: r.wiki,
      source: r.source,
      externalId: r.external_id,
      path: r.path,
      title: r.title,
      url: r.url ?? null,
      occurredAt: r.occurred_at ?? null,
      origin: r.origin ?? null,
      contentHash: r.content_hash,
      commit: r.commit_sha,
      capturedAt: r.captured_at,
      synthesizedAt: r.synthesized_at ?? null,
      latest: r.latest_path === r.path,
      supersededBy: r.latest_path && r.latest_path !== r.path ? r.latest_path : null,
    }));
    const countClauses = ["synthesized_at IS NULL"];
    const countArgs = [];
    if (wiki !== null) {
      countClauses.push("wiki = ?");
      countArgs.push(wiki);
    }
    if (source !== null) {
      countClauses.push("source = ?");
      countArgs.push(source);
    }
    const pending = sql.exec(`SELECT COUNT(*) AS n FROM captures WHERE ${countClauses.join(" AND ")}`, ...countArgs).one().n;
    return { captures: page, pending, more };
  }

  // Gardener acknowledgement mutation: marks captures as synthesized (or
  // clears synthesized_at when `synthesized: false`), and records
  // `lastGardenedAt` / `lastSummary` on the brain's Gardener state.
  ack_captures({ ids = null, paths = null, upToId = null, wiki = null, source = null, synthesized = true, summary = null } = {}) {
    const sql = this.ctx.storage.sql;
    const cleanedSummary = typeof summary === "string" ? cleanLine(summary).slice(0, GARDENER_SUMMARY_MAX) : "";
    const hasFilter = (Array.isArray(ids) && ids.length > 0) || (Array.isArray(paths) && paths.length > 0) || Number.isSafeInteger(upToId);
    if (!hasFilter && !(synthesized && cleanedSummary)) {
      throw new Error("ack_captures requires ids, paths, upToId, or summary");
    }
    const now = Date.now();
    const stamp = synthesized ? now : null;
    let updated = 0;
    if (Array.isArray(ids) && ids.length > 0) {
      for (const id of ids) {
        const res = sql.exec("UPDATE captures SET synthesized_at = ? WHERE id = ? AND ((? IS NOT NULL AND synthesized_at IS NULL) OR (? IS NULL AND synthesized_at IS NOT NULL)) RETURNING id", stamp, id, stamp, stamp).toArray();
        updated += res.length;
      }
    }
    if (Array.isArray(paths) && paths.length > 0) {
      for (const p of paths) {
        const res = sql.exec("UPDATE captures SET synthesized_at = ? WHERE path = ? AND ((? IS NOT NULL AND synthesized_at IS NULL) OR (? IS NULL AND synthesized_at IS NOT NULL)) RETURNING id", stamp, p, stamp, stamp).toArray();
        updated += res.length;
      }
    }
    if (Number.isSafeInteger(upToId)) {
      const clauses = ["id <= ?", synthesized ? "synthesized_at IS NULL" : "synthesized_at IS NOT NULL"];
      const args = [stamp, upToId];
      if (wiki !== null) {
        clauses.push("wiki = ?");
        args.push(wiki);
      }
      if (source !== null) {
        clauses.push("source = ?");
        args.push(source);
      }
      const res = sql.exec(`UPDATE captures SET synthesized_at = ? WHERE ${clauses.join(" AND ")} RETURNING id`, ...args).toArray();
      updated += res.length;
    }
    if (synthesized && (updated > 0 || cleanedSummary)) {
      const cfg = this.#gardenerConfig();
      cfg.lastGardenedAt = now;
      if (cleanedSummary) cfg.lastSummary = cleanedSummary;
      else if (updated > 0) cfg.lastSummary = `Synthesized ${updated} capture${updated === 1 ? "" : "s"}`;
      this.#setGardenerConfig(cfg);
    }
    const remaining = sql.exec("SELECT COUNT(*) AS n FROM captures WHERE synthesized_at IS NULL").one().n;
    return { updated, remaining };
  }

  #gardenerConfig() {
    const raw = this.#get("gardener");
    if (!raw) return defaultGardenerConfig();
    try {
      const parsed = JSON.parse(raw);
      return { ...defaultGardenerConfig(), ...(parsed && typeof parsed === "object" ? parsed : {}) };
    } catch {
      return defaultGardenerConfig();
    }
  }

  #setGardenerConfig(cfg) {
    this.#set("gardener", JSON.stringify(cfg));
  }

  #captureCounts() {
    const sql = this.ctx.storage.sql;
    const pending = sql.exec("SELECT COUNT(*) AS n FROM captures WHERE synthesized_at IS NULL").one().n;
    const totalCaptures = sql.exec("SELECT COUNT(*) AS n FROM captures").one().n;
    return { pending, totalCaptures };
  }

  #gardenerView(cfg, brain = null) {
    const { pending, totalCaptures } = this.#captureCounts();
    const cron = GARDENER_CRONS[cfg.cadence] ?? null;
    const schedule = buildGardenerSchedule(cfg, brain);
    const manualRecord = brain ? buildGardenerRecord({ brain, digestChat: cfg.digestChat }) : null;
    return {
      revision: cfg.revision ?? 0,
      cadence: cfg.cadence,
      cron,
      agent: cfg.agent,
      agentIdentity: cfg.agentIdentity,
      agentOwner: cfg.agentOwner,
      digestChat: cfg.digestChat,
      scheduleId: cfg.scheduleId,
      explicitlyDisabled: cfg.explicitlyDisabled,
      autoEnabled: cfg.autoEnabled,
      lastGardenedAt: cfg.lastGardenedAt,
      lastSummary: cfg.lastSummary,
      pending,
      totalCaptures,
      configuredBy: cfg.configuredBy,
      configuredAt: cfg.configuredAt,
      schedule,
      manualRecord,
    };
  }

  // Gardener status query (viewer): returns the designated Gardener config,
  // live pending count, last gardened timestamp/summary, and schedule spec.
  gardener_status({ brain = null } = {}) {
    const brainName = normalizeFragmentOpt(brain, "brain");
    return this.#gardenerView(this.#gardenerConfig(), brainName);
  }

  // Gardener configuration mutation (editor): updates cadence, designated
  // agent, digest chat, or scheduleId. Uses monotonic `revision` and optional
  // `expectedRevision` compare-and-swap so concurrent editors cannot clobber
  // each other and orphaned schedules from earlier revisions never fire again.
  // With `auto: true`, enables the default daily quiet Gardener once (e.g.
  // when the first chute is configured) without overwriting existing config or
  // an explicit "off" choice; `resetAuto: true` rolls back an incomplete auto
  // enable without marking the brain explicitly disabled.
  gardener_configure(input = {}, call) {
    const cfg = this.#gardenerConfig();
    cfg.revision = Number.isSafeInteger(cfg.revision) && cfg.revision >= 0 ? cfg.revision : 0;
    const brainName = normalizeFragmentOpt(input.brain, "brain");
    const previousAgent = cfg.agent;
    const previousScheduleId = cfg.scheduleId;
    const auto = input.auto === true;
    const resetAuto = input.resetAuto === true;

    if (input.expectedRevision !== undefined) {
      if (!Number.isSafeInteger(input.expectedRevision) || input.expectedRevision < 0) {
        throw new Error("expectedRevision must be a non-negative integer");
      }
      if (cfg.revision !== input.expectedRevision) {
        throw new Error(`conflict: Gardener settings changed (expected revision ${input.expectedRevision}, current is ${cfg.revision}); reload and try again`);
      }
    }

    if (resetAuto) {
      if (!cfg.autoEnabled || cfg.scheduleId !== null) {
        return { changed: false, previousAgent, previousScheduleId, ...this.#gardenerView(cfg, brainName) };
      }
      const next = {
        ...cfg,
        revision: cfg.revision + 1,
        cadence: "off",
        agent: null,
        agentIdentity: null,
        agentOwner: null,
        digestChat: null,
        scheduleId: null,
        explicitlyDisabled: false,
        autoEnabled: false,
        configuredBy: call?.principal ?? cfg.configuredBy,
        configuredAt: Date.now(),
      };
      this.#setGardenerConfig(next);
      return { changed: true, previousAgent, previousScheduleId, ...this.#gardenerView(next, brainName) };
    }

    if (auto) {
      if (cfg.explicitlyDisabled || cfg.cadence !== "off" || cfg.agent !== null) {
        return { changed: false, previousAgent, previousScheduleId, ...this.#gardenerView(cfg, brainName) };
      }
      const agent = normalizeFragmentOpt(input.agent, "agent");
      if (!agent) throw new Error("auto gardener_configure requires agent");
      const cadence = input.cadence !== undefined ? input.cadence : "daily";
      if (!Object.hasOwn(GARDENER_CRONS, cadence) || cadence === "off") {
        throw new Error("auto gardener_configure requires cadence hourly, daily, or weekly");
      }
      cfg.revision += 1;
      cfg.cadence = cadence;
      cfg.agent = agent;
      cfg.agentIdentity = normalizeIdOpt(input.agentIdentity, "agentIdentity");
      cfg.agentOwner = normalizeIdOpt(input.agentOwner, "agentOwner") ?? call?.principal ?? null;
      cfg.digestChat = normalizeFragmentOpt(input.digestChat, "digestChat");
      cfg.scheduleId = Number.isSafeInteger(input.scheduleId) && input.scheduleId >= 1 ? input.scheduleId : null;
      cfg.explicitlyDisabled = false;
      cfg.autoEnabled = true;
      cfg.configuredBy = call?.principal ?? null;
      cfg.configuredAt = Date.now();
      this.#setGardenerConfig(cfg);
      return { changed: true, previousAgent, previousScheduleId, ...this.#gardenerView(cfg, brainName) };
    }

    const scheduleOnly =
      input.scheduleId !== undefined &&
      input.cadence === undefined &&
      input.agent === undefined &&
      input.agentIdentity === undefined &&
      input.agentOwner === undefined &&
      input.digestChat === undefined;
    if (scheduleOnly) {
      const next = { ...cfg };
      if (input.scheduleId === null) next.scheduleId = null;
      else if (Number.isSafeInteger(input.scheduleId) && input.scheduleId >= 1) next.scheduleId = input.scheduleId;
      else throw new Error("scheduleId must be a positive integer or null");
      if (next.cadence === "off" && next.scheduleId !== null) {
        throw new Error("cannot bind a scheduleId while Gardener cadence is off");
      }
      this.#setGardenerConfig(next);
      return { changed: true, previousAgent, previousScheduleId, ...this.#gardenerView(next, brainName) };
    }

    const next = { ...cfg };
    if (input.cadence !== undefined) {
      if (!Object.hasOwn(GARDENER_CRONS, input.cadence)) {
        throw new Error("cadence must be off, hourly, daily, or weekly");
      }
      next.cadence = input.cadence;
    }
    if (input.agent !== undefined) {
      const nextAgent = normalizeFragmentOpt(input.agent, "agent");
      if (nextAgent !== next.agent) {
        next.agent = nextAgent;
        next.agentIdentity = null;
        next.agentOwner = nextAgent ? (call?.principal ?? null) : null;
      }
    }
    if (input.agentIdentity !== undefined) next.agentIdentity = normalizeIdOpt(input.agentIdentity, "agentIdentity");
    if (input.agentOwner !== undefined) next.agentOwner = normalizeIdOpt(input.agentOwner, "agentOwner") ?? (next.agent ? (call?.principal ?? null) : null);
    if (input.digestChat !== undefined) next.digestChat = normalizeFragmentOpt(input.digestChat, "digestChat");
    if (input.scheduleId !== undefined) {
      if (input.scheduleId === null) next.scheduleId = null;
      else if (Number.isSafeInteger(input.scheduleId) && input.scheduleId >= 1) next.scheduleId = input.scheduleId;
      else throw new Error("scheduleId must be a positive integer or null");
    } else {
      // Any config save starts a fresh revision whose schedule must be installed
      // and committed before Gardener health reports active.
      next.scheduleId = null;
    }
    if (next.cadence !== "off" && !next.agent) {
      throw new Error("enabling the Gardener requires a designated agent");
    }
    if (next.cadence === "off") {
      next.explicitlyDisabled = true;
      next.autoEnabled = false;
      next.scheduleId = null;
    } else {
      next.explicitlyDisabled = false;
      next.autoEnabled = false;
    }
    next.revision = cfg.revision + 1;
    next.configuredBy = call?.principal ?? next.configuredBy;
    next.configuredAt = Date.now();
    this.#setGardenerConfig(next);
    return { changed: true, previousAgent, previousScheduleId, ...this.#gardenerView(next, brainName) };
  }

  // Pre-fire guard query (editor role, enforced live by permit::decide for
  // FIN-720): returns `due: true` only when gardening is active, `agent`
  // matches the brain's single designated Gardener, `revision` matches the
  // current Gardener configuration revision, and `pending > 0`. A stale
  // `revision` throws (non-2xx) so neither scheduled ticks nor `force: true`
  // can ever revive a superseded schedule.
  gardener_check({ agent = null, revision = null } = {}) {
    const cfg = this.#gardenerConfig();
    const currentRev = Number.isSafeInteger(cfg.revision) && cfg.revision >= 0 ? cfg.revision : 0;
    const { pending } = this.#captureCounts();
    const checkedAgent = normalizeFragmentOpt(agent, "agent");
    if (revision !== null && revision !== undefined) {
      if (!Number.isSafeInteger(revision) || revision < 0) {
        throw new Error("revision must be a non-negative integer or null");
      }
      if (currentRev !== revision) {
        throw new Error(`stale Gardener schedule revision ${revision} (current is ${currentRev})`);
      }
    }
    const active = cfg.cadence !== "off";
    const designated = checkedAgent === null ? cfg.agent !== null : cfg.agent !== null && cfg.agent === checkedAgent;
    if (revision !== null && revision !== undefined && (!active || !designated)) {
      throw new Error("Gardener schedule is no longer active for this agent");
    }
    const due = active && designated && pending > 0;
    return { due, pending, active, designated, revision: currentRev, revisionMatches: true, cadence: cfg.cadence, agent: cfg.agent };
  }

  // The brain's AGENTS.md, for an agent with the CLI.
  guide() {
    return { text: GUIDE };
  }
}
