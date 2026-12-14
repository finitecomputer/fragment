// The brain's index upkeep (templates/brain/app.mjs) against an in-memory
// SQLite (as a Durable Object's) and fakes of its two capabilities: the
// files at main and the fragment's search index, the index's fences and
// tombstones (cell/src/search_index.rs) and its `cleared` answer included,
// the index answering as the `Search` capability does across Workers RPC
// (`{answer}` or a plain `{error}`, thrown on the app's side as
// cell/platform.mjs throws it). Each test sets up an interleaving the
// platform allows (Alex's reviews of #869): batches side by side, a claim
// that lapses, a page deleted or made while read, a newer batch that finds
// the same bytes as the last it wrote, an index emptied by an embeddings
// change, a batch that fails, a search service that asks for a pause.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// the brain's base class as the platform's wrapper gives it: its env's
// capabilities behind `files` and `searchIndex`, a refusal thrown on the
// app's side with its fields (cell/platform.mjs, `searchIndex`)
const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
  get files() { return this.env.FILES; }
  get searchIndex() {
    const cap = this.env.SEARCH;
    const answered = async (pending) => { const { answer, error } = await pending; if (error) throw Object.assign(new Error(error.message), error); return answer; };
    return { upsert: (s) => answered(cap.upsert(s)), delete: (d) => answered(cap.delete(d)), query: (q) => answered(cap.query(q)), status: () => answered(cap.status()) };
  }
}`;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const { App, CALLS_MAX } = await import(new URL("../../../templates/brain/app.mjs", import.meta.url).href);

const CLAIM_MS = 2 * 60 * 1000;
// each test's own bound: a batch waiting on a gate that never opens (a
// second batch reading a page another holds) fails, never hangs the run
const it = (name, fn) => test(name, { timeout: 10_000 }, fn);
const EDITOR = { role: "editor" };

function storage() {
  const db = new DatabaseSync(":memory:");
  const sql = {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
  const transactionSync = (fn) => {
    db.exec("BEGIN");
    try {
      const out = fn();
      db.exec("COMMIT");
      return out;
    } catch (e) {
      db.exec("ROLLBACK");
      throw e;
    }
  };
  return { sql, transactionSync };
}

// The files at main: a read or a listing takes them as they are when it
// starts, and waits on the path's gate (`read:<path>`, `list:<path>`), if
// one is set, before it answers.
function files(initial) {
  const at = new Map(Object.entries(initial));
  const gates = new Map();
  const wait = async (key) => {
    const gate = gates.get(key);
    if (gate) await gate;
  };
  return {
    at,
    gate(key) {
      let open;
      gates.set(key, new Promise((resolve) => (open = resolve)));
      return () => {
        gates.delete(key);
        open();
      };
    },
    async list(prefix) {
      const listed = [...at].filter(([p]) => p.startsWith(prefix)).map(([path, text]) => ({ path, size: Buffer.byteLength(text) }));
      await wait(`list:${prefix}`);
      return listed;
    },
    async readBytes(path) {
      const text = at.get(path);
      await wait(`read:${path}`);
      return text === undefined ? null : new TextEncoder().encode(text);
    },
  };
}

// The fragment's index as the Search capability answers it: each source's
// revision and text, each source's fence (kept past a delete: a
// tombstone), a fence below the stored one refused (409 naming it);
// `clearNext` makes the next write empty it first, as a write in a new
// embeddings space does, its fences kept, the clear said on whatever comes
// of the write. `forget` is the platform's own delete, which sends no fence;
// `holdDelete` holds the next delete until it is let go; each of `limited`
// turns one write away as a rate limit does (429 `rate_limited`, with the
// `retry_after_ms` it names, if it names one).
function index() {
  const sources = new Map();
  const fences = new Map();
  const refused = (code, status, extra) => ({ error: { message: code, code, status, cleared: false, fence: null, ...extra } });
  const ix = {
    sources,
    fences,
    writes: 0,
    fail: null,
    limited: [],
    clearNext: false,
    text: (source) => sources.get(source)?.text ?? null,
    forget: (source) => sources.delete(source),
    held: null,
    holdDelete() {
      let go;
      ix.held = new Promise((resolve) => (go = resolve));
      return go;
    },
    async upsert(src) {
      if (ix.fail?.(src)) return refused("upstream_failed", 502);
      const limited = ix.limited.shift();
      if (limited) return refused("rate_limited", 429, limited);
      const stored = fences.get(src.source);
      if (src.fence !== undefined && stored !== undefined && src.fence < stored) return refused("conflict", 409, { fence: stored });
      let cleared = false;
      if (ix.clearNext) {
        sources.clear();
        ix.clearNext = false;
        cleared = true;
      }
      const written = sources.get(src.source)?.revision !== src.revision;
      if (src.fence !== undefined) fences.set(src.source, Math.max(stored ?? 0, src.fence));
      if (written) ix.writes++;
      sources.set(src.source, { revision: src.revision, text: src.sections.map((s) => s.text).join("\n") });
      return { answer: { source: src.source, revision: src.revision, written, chunks: src.sections.length, cleared } };
    },
    async delete({ source, fence }) {
      const held = ix.held;
      ix.held = null;
      if (held) await held;
      const stored = fences.get(source);
      if (fence !== undefined && stored !== undefined && fence < stored) return refused("conflict", 409, { fence: stored });
      if (fence !== undefined) fences.set(source, Math.max(stored ?? 0, fence));
      return { answer: { source, deleted: sources.delete(source) } };
    },
    async query() {
      return { answer: { results: [], semantic: "off" } };
    },
    async status() {
      return { answer: { chunks: sources.size, chunks_split: 25000, chunks_max: 50000, semantic: "off" } };
    },
  };
  return ix;
}

// A brain over `pages`, its first full pass done.
async function brain(pages) {
  const fs = files(pages);
  const ix = index();
  const ctx = { storage: storage() };
  const app = new App(ctx, { FILES: fs, SEARCH: ix });
  await settle(app);
  return { app, fs, ix, ctx };
}

// Batches until nothing is pending.
async function settle(app) {
  for (let i = 0; i < 20; i++) {
    const r = await app.reindex({}, EDITOR);
    if (r.pending === 0) return r;
  }
  throw new Error("the index never settled");
}

const mark = (app, ...paths) => app.mark({ paths, full: false }, EDITOR);
const claims = (ctx) => ctx.storage.sql.exec("SELECT path, by FROM dirty ORDER BY path").toArray();

// A clock that tests move: Date.now, for the claims.
function clock(t) {
  const real = Date.now;
  let now = real();
  Date.now = () => now;
  t.after(() => (Date.now = real));
  return (ms) => (now += ms);
}

// FIN-372: its page is the files view, whose status line is index_status's
// `line`, busy while pages are left; and the AGENTS.md every brain lists
// (the template's file, the release's data) is the guide its operation answers.
it("its status line says what the index holds, busy while pages are left", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({ "w/a.md": "# A\n\none" });
  assert.deepEqual(await app.index_status().then((s) => [s.line, s.busy]), ["1 page, all searchable", false]);
  fs.at.set("w/b.md", "# B\n\ntwo");
  fs.at.set("w/c.md", "# C\n\nthree");
  mark(app, "w/b.md", "w/c.md");
  assert.deepEqual(await app.index_status().then((s) => [s.line, s.busy]), ["Indexing: 2 pages to go", true]);
  ix.limited.push({ retry_after_ms: 5000 });
  await app.reindex({}, EDITOR);
  assert.deepEqual(await app.index_status().then((s) => [s.line, s.busy]), ["Indexing: waiting for the search service", true]);
  tick(5000);
  await settle(app);
  assert.deepEqual(await app.index_status().then((s) => [s.line, s.busy]), ["3 pages, all searchable", false]);
  const empty = await brain({});
  assert.equal((await empty.app.index_status()).line, "No pages yet");
});

it("fragment verify --page can identify the exact bytes in search", async () => {
  const path = "sales/wiki/pricing.md";
  const text = "# Pricing\n22% off – approved\n";
  const { ix } = await brain({ [path]: text });
  assert.equal(ix.sources.get(path).revision, "brain-index-2:" + createHash("sha256").update(text).digest("hex"));
});

it("the AGENTS.md every brain lists is the guide its operation answers", async () => {
  const { app } = await brain({});
  const listed = readFileSync(new URL("../../../templates/brain/AGENTS.md", import.meta.url), "utf8");
  assert.equal(listed, app.guide().text, "templates/brain/AGENTS.md is applib/guide.mjs's GUIDE: write it again from there");
});

// FIN-367: what every reader of the index shows (⌘K, `fragment search`, the
// brain's page) is its section text, so a link is its words there.
it("a page's wiki links are their words in its index", async () => {
  const { ix } = await brain({ "w/a.md": "# A\n\nTransplant after the last frost (see [[frost-dates]]), and [[home/lease.md|the lease]] says when." });
  assert.equal(ix.text("w/a.md"), "Transplant after the last frost (see frost dates), and the lease says when.");
});

// An index the last format wrote holds every page under its bytes' bare
// hash, its links bracketed: the release that changed the text writes every
// page again, with no one acting (its installed trigger runs the full pass
// an older `FORMAT` sets), and the index holds the words.
it("a brain indexed in the last format writes every page again, its links as words", async () => {
  const text = "# A\n\nsee [[frost-dates]]";
  const fs = files({ "w/a.md": text });
  const ix = index();
  const old = createHash("sha256").update(text).digest("hex");
  ix.sources.set("w/a.md", { revision: old, text: "see [[frost-dates]]" });
  const ctx = { storage: storage() };
  ctx.storage.sql.exec("CREATE TABLE brain_state (k TEXT PRIMARY KEY, v TEXT NOT NULL)");
  ctx.storage.sql.exec("INSERT INTO brain_state (k, v) VALUES ('format', 'brain-index-1')");
  const app = new App(ctx, { FILES: fs, SEARCH: ix });
  await settle(app);
  assert.equal(ix.text("w/a.md"), "see frost dates");
  assert.notEqual(ix.sources.get("w/a.md").revision, old);
  assert.equal(ix.writes, 1);
  // replayed: the same bytes under the same format write nothing
  mark(app, "w/a.md");
  await settle(app);
  assert.equal(ix.writes, 1);
});

it("a batch that read a page before a newer change never writes the older over it", async () => {
  const { app, fs, ix } = await brain({ "w/a.md": "# A\n\nfirst" });
  fs.at.set("w/a.md", "# A\n\nsecond");
  mark(app, "w/a.md");
  const open = fs.gate("read:w/a.md");
  const a = app.reindex({}, EDITOR); // reads "second", and waits
  await new Promise((r) => setImmediate(r));
  fs.at.set("w/a.md", "# A\n\nthird");
  mark(app, "w/a.md");
  // a new mark keeps the claim: no other batch reads the page meanwhile
  assert.equal((await app.reindex({}, EDITOR)).claimed, 0);
  open();
  await a;
  await settle(app);
  assert.equal(ix.text("w/a.md"), "third");
});

it("a batch whose claim lapsed loses to the one that took the page, whichever writes first", async (t) => {
  const tick = clock(t);
  for (const firstWriter of ["late", "early"]) {
    const { app, fs, ix } = await brain({ "w/a.md": "# A\n\nfirst" });
    fs.at.set("w/a.md", "# A\n\nsecond");
    mark(app, "w/a.md");
    const openA = fs.gate("read:w/a.md");
    const a = app.reindex({}, EDITOR); // reads "second", and waits past its claim
    await new Promise((r) => setImmediate(r));
    fs.at.set("w/a.md", "# A\n\nthird");
    mark(app, "w/a.md");
    tick(CLAIM_MS + 1);
    const openB = fs.gate("read:w/a.md");
    const b = app.reindex({}, EDITOR); // takes the lapsed claim, reads "third", and waits
    await new Promise((r) => setImmediate(r));
    if (firstWriter === "late") {
      openB();
      await b;
      openA();
      await a;
    } else {
      openA();
      await a;
      openB();
      await b;
    }
    const after = await settle(app);
    assert.equal(ix.text("w/a.md"), "third", `the stale batch wrote ${firstWriter}`);
    assert.equal(after.pending, 0);
  }
});

it("a page deleted while it is read is not left in the index", async () => {
  for (const fresh of [false, true]) {
    const { app, fs, ix } = await brain(fresh ? {} : { "w/a.md": "# A\n\nfirst" });
    fs.at.set("w/a.md", "# A\n\nsecond");
    mark(app, "w/a.md");
    const open = fs.gate("read:w/a.md");
    const a = app.reindex({}, EDITOR);
    await new Promise((r) => setImmediate(r));
    // main deletes it: the platform forgets its source, and the trigger marks it
    fs.at.delete("w/a.md");
    ix.forget("w/a.md");
    mark(app, "w/a.md");
    open();
    await a;
    await settle(app);
    assert.equal(ix.text("w/a.md"), null, fresh ? "a page made and deleted while read" : "a page changed and deleted while read");
  }
});

it("an index emptied by an embeddings change is written whole again", async () => {
  const { app, fs, ix } = await brain({ "w/a.md": "# A\n\none", "w/b.md": "# B\n\ntwo", "w/c.md": "# C\n\nthree" });
  ix.clearNext = true;
  fs.at.set("w/a.md", "# A\n\nuno");
  mark(app, "w/a.md");
  await settle(app);
  assert.deepEqual([ix.text("w/a.md"), ix.text("w/b.md"), ix.text("w/c.md")], ["uno", "two", "three"]);
});

it("an unchanged sync writes nothing; an editor's full pass writes back what the index lost", async () => {
  const { app, ix } = await brain({ "w/a.md": "# A\n\none", "w/b.md": "# B\n\ntwo" });
  const before = ix.writes;
  mark(app, "w/a.md", "w/b.md");
  await settle(app);
  assert.equal(ix.writes, before, "the same bytes again write nothing");
  ix.sources.clear();
  await app.reindex({ full: true }, EDITOR);
  await settle(app);
  assert.deepEqual([ix.text("w/a.md"), ix.text("w/b.md")], ["one", "two"]);
  // a viewer's full pass is no rebuild
  ix.sources.clear();
  await app.reindex({ full: true }, { role: "viewer" });
  await settle(app);
  assert.equal(ix.text("w/a.md"), null);
});

it("a batch that fails lets go of its claims, and a retry at once does the work", async () => {
  const { app, fs, ix, ctx } = await brain({});
  fs.at.set("w/a.md", "# A\n\none");
  mark(app, "w/a.md");
  ix.fail = () => true;
  await assert.rejects(app.reindex({}, EDITOR));
  ix.fail = null;
  const r = await app.reindex({}, EDITOR);
  assert.deepEqual([r.claimed, r.indexed, r.pending], [1, 1, 0]);
  assert.equal(ix.text("w/a.md"), "one");
  // a failed batch lets go of its own claims only
  fs.at.set("w/b.md", "# B\n\ntwo");
  fs.at.set("w/c.md", "# C\n\nthree");
  mark(app, "w/b.md");
  const open = fs.gate("read:w/b.md");
  const holder = app.reindex({}, EDITOR); // holds b
  await new Promise((r) => setImmediate(r));
  mark(app, "w/c.md");
  ix.fail = (src) => src.source === "w/c.md";
  await assert.rejects(app.reindex({}, EDITOR));
  const held = claims(ctx).find((c) => c.path === "w/b.md");
  assert.ok(held?.by, "the other batch's claim stays");
  ix.fail = null;
  open();
  await holder;
  await settle(app);
  assert.deepEqual([ix.text("w/b.md"), ix.text("w/c.md")], ["two", "three"]);
});

it("a run that finds the rest held waits out one claim, then takes what a batch that died left", async (t) => {
  const tick = clock(t);
  const { app, fs, ix, ctx } = await brain({});
  fs.at.set("w/a.md", "# A\n\none");
  mark(app, "w/a.md");
  // a batch that claimed it and died
  ctx.storage.sql.exec("UPDATE dirty SET claimed = ?, by = 'dead'", Date.now());
  let slept = 0;
  const job = {
    run: 1,
    call: (op, input) => app[op](input, EDITOR),
    sleep: async (ms) => {
      slept++;
      tick(ms);
    },
  };
  const out = await app.changed({}, job);
  assert.deepEqual([slept, out.pending], [1, 0]);
  assert.equal(ix.text("w/a.md"), "one");
  // with nothing to do: two steps, no wait
  const idle = await app.changed({}, job);
  assert.deepEqual([slept, idle.steps], [1, 1]);
});

it("a write whose claim lapsed never brings back a page a newer batch deleted", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({});
  fs.at.set("w/a.md", "# A\n\nnew");
  mark(app, "w/a.md");
  const open = fs.gate("read:w/a.md");
  const a = app.reindex({}, EDITOR); // reads the new page, and waits past its claim
  await new Promise((r) => setImmediate(r));
  fs.at.delete("w/a.md");
  ix.forget("w/a.md");
  mark(app, "w/a.md");
  tick(CLAIM_MS + 1);
  await settle(app); // a newer batch takes the deletion to its end
  open();
  await a; // the stale write lands now, at its older fence
  const after = await settle(app);
  assert.equal(ix.text("w/a.md"), null, "the deleted page stays out");
  assert.equal(after.pending, 0);
});

it("a delete whose claim lapsed never takes out the page a newer batch wrote", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({ "w/a.md": "# A\n\nfirst" });
  fs.at.delete("w/a.md");
  ix.forget("w/a.md");
  mark(app, "w/a.md");
  const open = fs.gate("list:w/a.md");
  const a = app.reindex({}, EDITOR); // finds it gone, and waits past its claim
  await new Promise((r) => setImmediate(r));
  fs.at.set("w/a.md", "# A\n\nagain");
  mark(app, "w/a.md");
  tick(CLAIM_MS + 1);
  const letGo = ix.holdDelete();
  open();
  await new Promise((r) => setImmediate(r)); // its delete is on its way
  await settle(app); // a newer batch writes the page made again
  letGo();
  await a; // the stale delete lands now, at its older fence
  const after = await settle(app);
  assert.equal(ix.text("w/a.md"), "again", "the page made again stays");
  assert.equal(after.pending, 0);
});

// A newer batch that finds the bytes the brain last wrote (an edit
// reverted, a page deleted and made again the same) still writes them
// through its fence, so an older batch's effect lands under it, whether it
// lands before the newer batch's or after.
it("a write whose claim lapsed never lands over a revert, whichever finishes first", async (t) => {
  const tick = clock(t);
  for (const stale of ["before", "after"]) {
    const { app, fs, ix } = await brain({ "w/a.md": "# A\n\nfirst" });
    fs.at.set("w/a.md", "# A\n\nsecond");
    mark(app, "w/a.md");
    const openA = fs.gate("read:w/a.md");
    const a = app.reindex({}, EDITOR); // reads "second", and waits past its claim
    await new Promise((r) => setImmediate(r));
    fs.at.set("w/a.md", "# A\n\nfirst");
    mark(app, "w/a.md");
    tick(CLAIM_MS + 1);
    const openB = fs.gate("read:w/a.md");
    const b = app.reindex({}, EDITOR); // takes the lapsed claim, reads "first" again, and waits
    await new Promise((r) => setImmediate(r));
    const [first, second] = stale === "before" ? [[openA, a], [openB, b]] : [[openB, b], [openA, a]];
    first[0]();
    await first[1];
    second[0]();
    await second[1];
    const after = await settle(app);
    assert.equal(ix.text("w/a.md"), "first", `the stale write landed ${stale} the newer batch`);
    assert.equal(after.pending, 0);
  }
});

it("a delete whose claim lapsed never takes out a page made again the same, whichever finishes first", async (t) => {
  const tick = clock(t);
  for (const stale of ["before", "after"]) {
    const { app, fs, ix } = await brain({ "w/a.md": "# A\n\nfirst" });
    fs.at.delete("w/a.md");
    ix.forget("w/a.md");
    mark(app, "w/a.md");
    const letGo = ix.holdDelete();
    const a = app.reindex({}, EDITOR); // finds it gone, and its delete waits past its claim
    await new Promise((r) => setImmediate(r));
    fs.at.set("w/a.md", "# A\n\nfirst");
    mark(app, "w/a.md");
    tick(CLAIM_MS + 1);
    const openB = fs.gate("read:w/a.md");
    const b = app.reindex({}, EDITOR); // takes the lapsed claim, reads the same bytes, and waits
    await new Promise((r) => setImmediate(r));
    const [first, second] = stale === "before" ? [[letGo, a], [openB, b]] : [[openB, b], [letGo, a]];
    first[0]();
    await first[1];
    second[0]();
    await second[1];
    const after = await settle(app);
    assert.equal(ix.text("w/a.md"), "first", `the stale delete landed ${stale} the newer batch`);
    assert.equal(after.pending, 0);
  }
});

// The search service turns writes away for a while (Tinfoil's rate limit:
// 429 `rate_limited`, `retry_after_ms`): a batch lets go and says how long,
// and a run sleeps that out and finishes, failing nothing.
it("a 429 lets go of the batch's claims and answers its wait; until it is over a batch claims nothing", async (t) => {
  const tick = clock(t);
  const { app, fs, ix, ctx } = await brain({});
  fs.at.set("w/a.md", "# A\n\none");
  fs.at.set("w/b.md", "# B\n\ntwo");
  mark(app, "w/a.md", "w/b.md");
  ix.limited.push({ retry_after_ms: 5000 });
  const r = await app.reindex({}, EDITOR);
  assert.deepEqual([r.wait, r.indexed, r.pending], [5000, 0, 2]);
  assert.ok(claims(ctx).every((c) => c.by === null), "its claims let go");
  const st = await app.index_status();
  const found = await app.search({ q: "one" });
  assert.deepEqual([st.waiting_ms, st.running, found.waiting_ms], [5000, false, 5000]);
  assert.match(found.hint, /waiting for the search service/);
  tick(4000);
  const early = await app.reindex({}, EDITOR);
  assert.deepEqual([early.claimed, early.wait], [0, 1000]);
  tick(1000);
  const after = await app.reindex({}, EDITOR);
  assert.deepEqual([after.indexed, after.pending, after.wait], [2, 0, 0]);
  assert.deepEqual([ix.text("w/a.md"), ix.text("w/b.md"), (await app.index_status()).waiting_ms], ["one", "two", 0]);
});

it("a run sleeps out each wait the search service asks for, a durable step, and finishes", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({});
  fs.at.set("w/a.md", "# A\n\none");
  mark(app, "w/a.md");
  // one names its wait, the next names none (a minute)
  ix.limited.push({ retry_after_ms: 5000 }, {});
  const slept = [];
  const job = {
    run: 1,
    call: (op, input) => app[op](input, EDITOR),
    sleep: async (ms) => {
      slept.push(ms);
      tick(ms);
    },
  };
  const out = await app.changed({}, job);
  assert.deepEqual(slept, [5000, 60_000]);
  assert.deepEqual([out.rated, out.pending, out.next], [2, 0, false]);
  assert.equal(ix.text("w/a.md"), "one");
});

it("a wait the search service asks for is kept within a second and ten minutes", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({});
  fs.at.set("w/a.md", "# A\n\none");
  mark(app, "w/a.md");
  const waits = [];
  for (const retry_after_ms of [50, 3_600_000, -1, "soon"]) {
    ix.limited.push({ retry_after_ms });
    const r = await app.reindex({}, EDITOR);
    waits.push(r.wait);
    tick(r.wait);
  }
  assert.deepEqual(waits, [1000, 600_000, 60_000, 60_000]);
  assert.equal((await settle(app)).pending, 0);
});

it("an editor's full pass asked during a pause is kept, and done after it; a viewer's is not", async (t) => {
  const tick = clock(t);
  for (const role of ["editor", "viewer"]) {
    const { app, fs, ix } = await brain({ "w/a.md": "# A\n\none", "w/b.md": "# B\n\ntwo" });
    // the index lost b (the full pass's own repair), and a's change meets a 429
    ix.sources.delete("w/b.md");
    fs.at.set("w/a.md", "# A\n\nuno");
    mark(app, "w/a.md");
    ix.limited.push({ retry_after_ms: 5000 });
    assert.equal((await app.reindex({}, EDITOR)).wait, 5000);
    const asked = await app.reindex({ full: true }, { role });
    assert.deepEqual([asked.claimed, asked.wait], [0, 5000], "a pause defers the full pass's listing and writes");
    tick(5000);
    const after = await settle(app);
    assert.equal(after.pending, 0);
    assert.equal(ix.text("w/a.md"), "uno");
    assert.equal(ix.text("w/b.md"), role === "editor" ? "two" : null, `a full pass a ${role} asked during the pause`);
  }
});

// Each capability call the app makes, counted (one subrequest each).
function counted(fs, ix) {
  const calls = { n: 0 };
  for (const [o, names] of [[fs, ["list", "readBytes"]], [ix, ["upsert", "delete", "query", "status"]]]) {
    for (const k of names) {
      const real = o[k];
      o[k] = (...args) => {
        calls.n++;
        return real(...args);
      };
    }
  }
  return calls;
}

it("a batch keeps to its calls: at most CALLS_MAX capability calls in one call into the app, a full pass's first included", async () => {
  const pages = {};
  for (let i = 0; i < 30; i++) pages[`w${i % 3}/p${String(i).padStart(2, "0")}.md`] = `# P${i}\n\npage ${i}`;
  const { app, fs, ix } = await brain(pages);
  // a page past the read limit, one gone, one changed, and a full pass asked
  fs.at.set("w0/huge.md", "x".repeat(1024 * 1024 + 1));
  fs.at.delete("w1/p01.md");
  fs.at.set("w2/p02.md", "# P2\n\nchanged");
  const calls = counted(fs, ix);
  let most = 0;
  let r = await (async () => {
    calls.n = 0;
    const first = await app.reindex({ full: true }, EDITOR);
    most = calls.n;
    return first;
  })();
  for (let i = 0; r.pending > 0 && i < 50; i++) {
    calls.n = 0;
    r = await app.reindex({}, EDITOR);
    most = Math.max(most, calls.n);
  }
  assert.equal(r.pending, 0);
  assert.ok(most <= CALLS_MAX, `a batch made ${most} capability calls, past ${CALLS_MAX}`);
  assert.deepEqual([ix.text("w2/p02.md"), ix.text("w1/p01.md"), ix.text("w0/huge.md")], ["changed", null, null]);
});

// The search bench's parity fixtures (bench/search/fixtures/parity): what
// this brain writes to its index for those pages, recorded in upserts.json,
// which the bench's own conversion is held to (bench/search, `across`).
// BENCH_PARITY_WRITE=1 writes the file again after a change to the brain.
it("the search bench's parity fixtures are what the brain writes for them", async () => {
  const root = fileURLToPath(new URL("../../../bench/search/fixtures/parity/", import.meta.url));
  const pages = {};
  for (const entry of readdirSync(root + "corpus", { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const full = `${entry.parentPath}/${entry.name}`;
    pages[full.slice((root + "corpus/").length)] = readFileSync(full, "utf8");
  }
  const fs = files(pages);
  const ix = index();
  const written = [];
  const upsert = ix.upsert;
  ix.upsert = (src) => {
    written.push(src);
    return upsert(src);
  };
  await settle(new App({ storage: storage() }, { FILES: fs, SEARCH: ix }));
  const got = written
    .map(({ source, title, fields, sections }) => ({ source, title, fields: fields ?? {}, sections }))
    .sort((a, b) => (a.source < b.source ? -1 : 1));
  const golden = root + "upserts.json";
  if (process.env.BENCH_PARITY_WRITE) writeFileSync(golden, JSON.stringify(got, null, 1) + "\n");
  assert.deepEqual(got, JSON.parse(readFileSync(golden, "utf8")));
});

// ---- Brain Ingest v1 tests (FIN-1121) ----

// Fake `job` harness over our in-memory `files` + `app`: enforces `expect: null`
// atomically on `writeBatch`, counts commits, records calls, and runs `changed`
// just like the supervisor's file trigger + job.call.
function jobHarness(app, fs, { onBeforeWriteBatch, run = 1 } = {}) {
  let commits = 0;
  const changedCalls = [];
  const job = {
    run,
    async call(op, input) {
      if (op === "changed") {
        changedCalls.push(input);
        if (input?.paths?.length) app.mark({ paths: input.paths, full: false }, EDITOR);
        return { queued: true };
      }
      return app[op](input, EDITOR);
    },
    files: {
      list: (prefix = "") => fs.list(prefix),
      read: async (path) => (fs.at.has(path) ? fs.at.get(path) : null),
      stat: async (path) => (fs.at.has(path) ? { path, size: Buffer.byteLength(fs.at.get(path)), sha: "blob", commit: `c-existing` } : null),
      writeBatch: async (entries) => {
        if (onBeforeWriteBatch) await onBeforeWriteBatch(entries);
        for (const e of entries) {
          if (e.expect === null && fs.at.has(e.path)) {
            throw new Error(`conflict: ${e.path} is blob existing (expected absent)`);
          }
        }
        commits++;
        const commit = `commit-${commits}`;
        for (const e of entries) fs.at.set(e.path, e.content);
        // Mirror the platform's single `files` trigger per git commit.
        app.mark({ paths: entries.map((e) => e.path), full: false }, EDITOR);
        return { commit };
      },
    },
  };
  return { job, get commits() { return commits; }, changedCalls };
}

it("ingest batches up to 16 items into 1 git commit, deduplicates retries, and never overwrites raw/", async () => {
  const { app, fs, ix } = await brain({ "eng/index.md": "# Engineering\n" });
  const h = jobHarness(app, fs);
  const items = Array.from({ length: 16 }, (_, i) => ({
    source: "linear",
    externalId: `FIN-${1000 + i}`,
    wiki: "eng",
    title: `Issue ${i}`,
    url: `https://linear.app/finite/issue/FIN-${1000 + i}`,
    occurredAt: "2026-12-07T10:00:00Z",
    markdown: `# Issue ${i}\n\nBody for issue ${i} with keyword xylophone${i}.`,
    origin: "linear-chute--a1b2",
  }));
  const first = await app.ingest({ items }, h.job);
  assert.equal(h.commits, 1, "all 16 items land in a single git commit");
  assert.equal(first.commit, "commit-1");
  assert.equal(first.created, 16);
  assert.equal(first.skipped_duplicate, 0);
  assert.equal(first.rejected, 0);
  assert.equal(first.items.length, 16);
  for (const r of first.items) {
    assert.equal(r.status, "created");
    assert.equal(r.commit, "commit-1");
    assert.match(r.path, /^eng\/raw\/linear\/2026-12-07-fin-\d+-[0-9a-f]{12}\.md$/);
    assert.ok(fs.at.has(r.path));
  }
  await settle(app);
  assert.ok(ix.text(first.items[0].path).includes("xylophone0"));

  // Exact replay of the same 16 items: 0 new git commits, all skipped_duplicate.
  const replay = await app.ingest({ items }, h.job);
  assert.equal(h.commits, 1, "replayed batch makes no new git commit");
  assert.equal(replay.commit, null);
  assert.equal(replay.created, 0);
  assert.equal(replay.skipped_duplicate, 16);
  assert.equal(replay.rejected, 0);
  assert.deepEqual(
    replay.items.map((r) => [r.status, r.path, r.commit]),
    first.items.map((r) => ["skipped_duplicate", r.path, "commit-1"]),
  );
});

it("ingest enforces strict path safety, existing wikis, and safe frontmatter quoting", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  const h = jobHarness(app, fs);
  const res = await app.ingest(
    {
      items: [
        { source: "linear", externalId: "FIN-1", wiki: "../etc", title: "Bad wiki", markdown: "x" },
        { source: "linear", externalId: "FIN-2", wiki: "site", title: "System wiki", markdown: "x" },
        { source: "linear", externalId: "FIN-3", wiki: "applib", title: "System applib", markdown: "x" },
        { source: "linear", externalId: "FIN-4", wiki: "missing", title: "Missing wiki", markdown: "x" },
        { source: "assets", externalId: "FIN-5", wiki: "eng", title: "Reserved source", markdown: "x" },
        { source: "a/b", externalId: "FIN-6", wiki: "eng", title: "Slash source", markdown: "x" },
        { source: "linear", externalId: "../escape", wiki: "eng", title: "Traversal id", markdown: "x" },
        { source: "linear", externalId: ".hidden", wiki: "eng", title: "Hidden id", markdown: "x" },
        { source: "linear", externalId: "ok-1", wiki: "eng", title: "Bad date", occurredAt: "2026-02-31", markdown: "x" },
        {
          source: "email",
          externalId: "msg:42@example.com",
          wiki: "eng",
          title: 'Hello\n---\nevil: true',
          url: "https://mail.example/42",
          occurredAt: "2026-12-07",
          markdown: "# Valid\n\nSafe content.",
        },
      ],
    },
    h.job,
  );
  assert.equal(res.rejected, 9);
  assert.equal(res.created, 1);
  assert.equal(h.commits, 1);
  for (let i = 0; i < 9; i++) {
    assert.equal(res.items[i].status, "rejected", `item ${i} rejected`);
    assert.ok(res.items[i].reason);
  }
  const okItem = res.items[9];
  assert.equal(okItem.status, "created");
  const raw = fs.at.get(okItem.path);
  // Newlines stripped and JSON-quoted so frontmatter cannot be injected.
  assert.ok(raw.includes('title: "Hello --- evil: true"'), raw);
});

it("mutable source snapshots preserve raw/ immutability and index only the latest snapshot", async () => {
  const { app, fs, ix } = await brain({ "eng/index.md": "# Engineering\n" });
  const h = jobHarness(app, fs);
  const v1 = await app.ingest(
    {
      items: [
        {
          source: "linear",
          externalId: "FIN-1121",
          wiki: "eng",
          title: "Brain Ingest v1",
          occurredAt: "2026-12-06T09:00:00Z",
          markdown: "# Draft\n\nStale token obsidian_v1_only.",
        },
      ],
    },
    h.job,
  );
  await settle(app);
  const p1 = v1.items[0].path;
  assert.ok(ix.text(p1).includes("obsidian_v1_only"));

  // Mutable update arrives: different markdown -> new immutable snapshot file.
  const v2 = await app.ingest(
    {
      items: [
        {
          source: "linear",
          externalId: "FIN-1121",
          wiki: "eng",
          title: "Brain Ingest v1 (Updated)",
          occurredAt: "2026-12-07T09:00:00Z",
          markdown: "# Updated\n\nFresh token emerald_v2_latest.",
        },
      ],
    },
    h.job,
  );
  const p2 = v2.items[0].path;
  assert.notEqual(p1, p2);
  assert.equal(v2.items[0].superseded, p1);
  assert.ok(fs.at.has(p1), "v1 snapshot stays untouched in git raw/");
  assert.ok(fs.at.has(p2), "v2 snapshot written to git raw/");
  await settle(app);
  assert.equal(ix.text(p1), null, "v1 snapshot is removed from search index");
  assert.ok(ix.text(p2).includes("emerald_v2_latest"), "v2 snapshot is indexed");

  // Full rebuild still skips v1 and keeps only v2 in search!
  await app.reindex({ full: true }, EDITOR);
  await settle(app);
  assert.equal(ix.text(p1), null, "full reindex does not re-index superseded v1");
  assert.ok(ix.text(p2).includes("emerald_v2_latest"), "full reindex keeps latest v2");
});

it("ingest handles concurrent deterministic-path conflicts cleanly without overwriting", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  let racedOnce = false;
  const h = jobHarness(app, fs, {
    onBeforeWriteBatch: async (entries) => {
      if (!racedOnce) {
        racedOnce = true;
        // Simulate another concurrent ingest committing entries[0] right before us.
        fs.at.set(entries[0].path, entries[0].content);
      }
    },
  });
  const res = await app.ingest(
    {
      items: [
        { source: "slack", externalId: "C1:100.1", wiki: "eng", title: "Msg 1", occurredAt: "2026-12-07", markdown: "first" },
        { source: "slack", externalId: "C1:100.2", wiki: "eng", title: "Msg 2", occurredAt: "2026-12-07", markdown: "second" },
      ],
    },
    h.job,
  );
  assert.equal(res.items[0].status, "skipped_duplicate");
  assert.equal(res.items[1].status, "created");
  assert.equal(res.created, 1);
  assert.equal(res.skipped_duplicate, 1);
  assert.equal(h.commits, 1);
});

it("pending_captures and ack_captures track Gardener progress including reverse state", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n", "ops/index.md": "# Ops\n" });
  const h = jobHarness(app, fs);
  await app.ingest(
    {
      items: [
        { source: "linear", externalId: "FIN-1", wiki: "eng", title: "One", occurredAt: "2026-12-07", markdown: "one" },
        { source: "email", externalId: "m-2", wiki: "ops", title: "Two", occurredAt: "2026-12-07", markdown: "two" },
        { source: "linear", externalId: "FIN-1", wiki: "eng", title: "One v2", occurredAt: "2026-12-07", markdown: "one updated" },
      ],
    },
    h.job,
  );
  const all = app.pending_captures({});
  assert.equal(all.pending, 3);
  assert.equal(all.captures.length, 3);
  assert.equal(all.captures[0].latest, false);
  assert.equal(all.captures[0].supersededBy, all.captures[2].path);
  assert.equal(all.captures[2].latest, true);

  const engOnly = app.pending_captures({ wiki: "eng", source: "linear" });
  assert.equal(engOnly.pending, 2);
  assert.equal(engOnly.captures.length, 2);

  const ack1 = app.ack_captures({ ids: [all.captures[0].id, all.captures[2].id] });
  assert.equal(ack1.updated, 2);
  assert.equal(ack1.remaining, 1);
  assert.equal(app.pending_captures({}).captures.length, 1);
  assert.equal(app.pending_captures({ includeSynthesized: true }).captures.length, 3);

  // Reverse state: re-queue a capture with synthesized: false.
  const unack = app.ack_captures({ ids: [all.captures[2].id], synthesized: false });
  assert.equal(unack.updated, 1);
  assert.equal(unack.remaining, 2);
});

it("ingest avoids slug-normalization collisions for distinct entities with identical content", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  const h = jobHarness(app, fs);
  const res = await app.ingest(
    {
      items: [
        { source: "linear", externalId: "foo_bar", wiki: "eng", title: "Same", occurredAt: "2026-12-07", markdown: "identical body" },
        { source: "linear", externalId: "foo-bar", wiki: "eng", title: "Same", occurredAt: "2026-12-07", markdown: "identical body" },
      ],
    },
    h.job,
  );
  assert.equal(res.created, 2);
  assert.equal(res.skipped_duplicate, 0);
  assert.equal(res.rejected, 0);
  assert.notEqual(res.items[0].path, res.items[1].path);
  assert.ok(fs.at.has(res.items[0].path));
  assert.ok(fs.at.has(res.items[1].path));
  assert.equal(app.pending_captures({}).pending, 2);
});

it("ingest rejects a pre-existing unrelated file at a derived path instead of treating it as a duplicate", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  // First compute what path an item would derive on a scratch brain.
  const scratch = await brain({ "eng/index.md": "# Engineering\n" });
  const sample = { source: "linear", externalId: "FIN-77", wiki: "eng", title: "Real", occurredAt: "2026-12-07", markdown: "real body" };
  const derivedPath = (await scratch.app.ingest({ items: [sample] }, jobHarness(scratch.app, scratch.fs).job)).items[0].path;

  // Place an unrelated file at that exact path in our target brain.
  fs.at.set(derivedPath, "---\ntype: source\nsource_kind: \"linear\"\nexternal_id: \"OTHER\"\ncontent_hash: \"sha256:0000\"\n---\n\nUnrelated\n");
  const h = jobHarness(app, fs);
  const res = await app.ingest({ items: [sample] }, h.job);
  assert.equal(res.created, 0);
  assert.equal(res.skipped_duplicate, 0);
  assert.equal(res.rejected, 1);
  assert.match(res.items[0].reason, /different content/);
  assert.equal(h.commits, 0);
  assert.equal(app.pending_captures({}).pending, 0);
});

it("delayed duplicate or stale git recovery never rolls back latest_captures from v2 to v1", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({ "eng/index.md": "# Engineering\n" });
  const h1 = jobHarness(app, fs, { run: 1 });
  const v1 = await app.ingest(
    { items: [{ source: "linear", externalId: "FIN-88", wiki: "eng", title: "V1", occurredAt: "2026-12-06", markdown: "stale_v1_token" }] },
    h1.job,
  );
  tick(5000);
  const h2 = jobHarness(app, fs, { run: 2 });
  const v2 = await app.ingest(
    { items: [{ source: "linear", externalId: "FIN-88", wiki: "eng", title: "V2", occurredAt: "2026-12-07", markdown: "fresh_v2_token" }] },
    h2.job,
  );
  await settle(app);
  const p1 = v1.items[0].path;
  const p2 = v2.items[0].path;
  assert.equal(ix.text(p1), null);
  assert.ok(ix.text(p2).includes("fresh_v2_token"));

  // Replay an older ingest_record for already-recorded v1: must NOT roll back latest_captures.
  const rec = app.ingest_record({
    capturedAt: Date.now() - 10_000,
    items: [{
      wiki: "eng",
      source: "linear",
      externalId: "FIN-88",
      contentHash: v1.items[0].contentHash,
      path: p1,
      title: "V1",
      url: null,
      occurredAt: "2026-12-06",
      origin: null,
      commit: v1.items[0].commit,
    }],
  });
  assert.deepEqual(rec.supersededPaths, []);
  await settle(app);
  assert.equal(ix.text(p1), null, "v1 stays evicted");
  assert.ok(ix.text(p2).includes("fresh_v2_token"), "v2 stays indexed as latest");
  const latest = app.pending_captures({ wiki: "eng", source: "linear" }).captures.find((c) => c.latest);
  assert.equal(latest.path, p2);
});

it("a newer snapshot recovered from git after interruption advances latest_captures and evicts v1", async (t) => {
  const tick = clock(t);
  const { app, fs, ix } = await brain({ "eng/index.md": "# Engineering\n" });
  const h1 = jobHarness(app, fs, { run: 1 });
  const v1 = await app.ingest(
    { items: [{ source: "linear", externalId: "FIN-99", wiki: "eng", title: "V1", occurredAt: "2026-12-06", markdown: "older_v1_token" }] },
    h1.job,
  );
  await settle(app);
  const p1 = v1.items[0].path;
  assert.ok(ix.text(p1).includes("older_v1_token"));

  tick(5000);
  const v2Item = { source: "linear", externalId: "FIN-99", wiki: "eng", title: "V2", occurredAt: "2026-12-07", markdown: "newer_v2_token" };
  // Run 2 commits v2 to git, then crashes before ingest_record.
  let crashed = false;
  const h2Attempt1 = jobHarness(app, fs, {
    run: 2,
    onBeforeWriteBatch: async (entries) => {
      if (!crashed) {
        crashed = true;
        fs.at.set(entries[0].path, entries[0].content);
        // Mirror the platform's file trigger firing when the git commit landed.
        app.mark({ paths: [entries[0].path], full: false }, EDITOR);
        throw new Error("simulated crash after git commit before ingest_record");
      }
    },
  });
  await assert.rejects(() => app.ingest({ items: [v2Item] }, h2Attempt1.job), /simulated crash/);

  // Attempt 2 replays run 2, recovers v2 from git, records it, advances latest_captures, and evicts v1!
  const h2Attempt2 = jobHarness(app, fs, { run: 2 });
  const recovered = await app.ingest({ items: [v2Item] }, h2Attempt2.job);
  const p2 = recovered.items[0].path;
  assert.equal(recovered.items[0].status, "skipped_duplicate");
  assert.notEqual(p1, p2);
  await settle(app);
  assert.equal(ix.text(p1), null, "v1 is evicted from search after newer v2 is recovered");
  assert.ok(ix.text(p2).includes("newer_v2_token"), "recovered newer v2 is indexed as latest");
  const latest = app.pending_captures({ wiki: "eng", source: "linear" }).captures.find((c) => c.latest);
  assert.equal(latest.path, p2);
});

it("explicit replay of a partially committed ingest run across UTC midnight keeps its anchored date even after >10000 runs", async (t) => {
  const realNow = Date.now;
  let now = Date.UTC(2026, 11, 7, 23, 59, 59); // 2026-12-07T23:59:59Z
  Date.now = () => now;
  t.after(() => (Date.now = realNow));

  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  const items = [
    { source: "email", externalId: "m-1", wiki: "eng", title: "One", markdown: "body one" },
    { source: "email", externalId: "m-2", wiki: "eng", title: "Two", markdown: "body two" },
  ];

  // Attempt 1 crashes right after writing only the first file to git (before ingest_record).
  let crashed = false;
  const hAttempt1 = jobHarness(app, fs, {
    run: 42,
    onBeforeWriteBatch: async (entries) => {
      if (!crashed) {
        crashed = true;
        fs.at.set(entries[0].path, entries[0].content);
        throw new Error("simulated crash before commit");
      }
    },
  });
  await assert.rejects(() => app.ingest({ items }, hAttempt1.job), /simulated crash/);

  // Clock crosses UTC midnight to 2026-12-08 and >10,000 other runs occur before attempt 2 replays run 42!
  now = Date.UTC(2026, 11, 8, 0, 1, 0);
  app.ingest_plan({ run: 20_000, items: [] });
  const hAttempt2 = jobHarness(app, fs, { run: 42 });
  const res = await app.ingest({ items }, hAttempt2.job);
  assert.equal(res.skipped_duplicate, 1, "already-written file recovered cleanly");
  assert.equal(res.created, 1, "remaining file committed");
  assert.equal(res.rejected, 0);
  assert.match(res.items[0].path, /\/2026-12-07-/, "first item kept anchored UTC date from attempt 1");
  assert.match(res.items[1].path, /\/2026-12-07-/, "second item kept anchored UTC date from attempt 1");
  assert.equal(app.pending_captures({}).pending, 2);
});

it("empty brain defaults Gardener to off and gardener_check is false until enabled with pending captures", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  const initial = app.gardener_status({ brain: "eng-brain--a1b2" });
  assert.equal(initial.cadence, "off");
  assert.equal(initial.cron, null);
  assert.equal(initial.agent, null);
  assert.equal(initial.digestChat, null);
  assert.equal(initial.pending, 0);
  assert.equal(initial.schedule, null);
  assert.equal(app.gardener_check({ agent: "juniper--c3d4" }).due, false);

  // Auto-enable on first chute defaults to daily, quiet (digestChat: null), and still skips when pending == 0.
  const auto = app.gardener_configure(
    { auto: true, brain: "eng-brain--a1b2", agent: "juniper--c3d4", agentIdentity: "npub1juniper", agentOwner: "npub1alice" },
    { principal: "npub1alice", role: "owner" },
  );
  assert.equal(auto.changed, true);
  assert.equal(auto.cadence, "daily");
  assert.equal(auto.cron, "0 9 * * *");
  assert.equal(auto.digestChat, null);
  assert.equal(auto.autoEnabled, true);
  assert.equal(auto.schedule.channel, "tasks");
  assert.equal(auto.schedule.record.chat, undefined, "quiet by default omits chat");
  assert.match(auto.schedule.record.text, /\[SILENT\]/);
  assert.deepEqual(auto.schedule.when, {
    fragment: "eng-brain--a1b2",
    op: "gardener_check",
    input: { agent: "juniper--c3d4", revision: 1 },
    field: "due",
  });
  assert.deepEqual(app.gardener_check({ agent: "juniper--c3d4", revision: 1 }), {
    due: false,
    pending: 0,
    active: true,
    designated: true,
    revision: 1,
    revisionMatches: true,
    cadence: "daily",
    agent: "juniper--c3d4",
  });

  // Calling auto-enable a second time is a no-op and never overwrites existing Gardener config.
  const secondAuto = app.gardener_configure(
    { auto: true, brain: "eng-brain--a1b2", agent: "other--e5f6" },
    { principal: "npub1bob", role: "editor" },
  );
  assert.equal(secondAuto.changed, false);
  assert.equal(secondAuto.agent, "juniper--c3d4");

  // Ingesting a capture makes gardener_check return due=true for the designated Gardener only.
  const h = jobHarness(app, fs);
  await app.ingest(
    { items: [{ source: "email", externalId: "m-1", wiki: "eng", title: "Hello", occurredAt: "2026-12-07", markdown: "body" }] },
    h.job,
  );
  assert.equal(app.gardener_check({ agent: "juniper--c3d4" }).due, true);
  assert.equal(app.gardener_check({ agent: "other--e5f6" }).due, false, "non-designated agent never collides");

  // Acknowledging captures with a summary updates lastGardenedAt, lastSummary, and resets due to false.
  const pending = app.pending_captures({});
  app.ack_captures({ ids: [pending.captures[0].id], summary: "Synthesized 1 email into eng/wiki/hello.md" });
  const afterAck = app.gardener_status({ brain: "eng-brain--a1b2" });
  assert.equal(afterAck.pending, 0);
  assert.ok(typeof afterAck.lastGardenedAt === "number" && afterAck.lastGardenedAt > 0);
  assert.equal(afterAck.lastSummary, "Synthesized 1 email into eng/wiki/hello.md");
  assert.equal(app.gardener_check({ agent: "juniper--c3d4" }).due, false);
});

it("gardener_configure supports cadence changes, digestChat, reassignment, and explicit off that resists auto-enable", async () => {
  const { app } = await brain({ "eng/index.md": "# Engineering\n" });

  // Enabling without an agent is refused.
  assert.throws(() => app.gardener_configure({ cadence: "daily" }, { principal: "npub1alice", role: "owner" }), /designated agent/);

  const set = app.gardener_configure(
    {
      brain: "eng-brain--a1b2",
      cadence: "hourly",
      agent: "juniper--c3d4",
      agentIdentity: "npub1juniper",
      agentOwner: "npub1alice",
      digestChat: "support-chat--9999",
      scheduleId: 12,
    },
    { principal: "npub1alice", role: "owner" },
  );
  assert.equal(set.cadence, "hourly");
  assert.equal(set.cron, "0 * * * *");
  assert.equal(set.digestChat, "support-chat--9999");
  assert.equal(set.scheduleId, 12);
  assert.equal(set.schedule.record.chat, "support-chat--9999");
  assert.match(set.schedule.record.text, /concise digest/);

  // Reassigning clears stale agent metadata and returns previousAgent / previousScheduleId for cleanup.
  const reassigned = app.gardener_configure(
    { brain: "eng-brain--a1b2", cadence: "weekly", agent: "wren--7777", agentOwner: "npub1bob", digestChat: null },
    { principal: "npub1bob", role: "editor" },
  );
  assert.equal(reassigned.previousAgent, "juniper--c3d4");
  assert.equal(reassigned.previousScheduleId, 12);
  assert.equal(reassigned.cadence, "weekly");
  assert.equal(reassigned.cron, "0 9 * * mon");
  assert.equal(reassigned.agent, "wren--7777");
  assert.equal(reassigned.digestChat, null);
  assert.equal(reassigned.scheduleId, null);

  // Turning off explicitly prevents subsequent auto-enable calls from turning it back on.
  const off = app.gardener_configure({ brain: "eng-brain--a1b2", cadence: "off" }, { principal: "npub1alice", role: "owner" });
  assert.equal(off.cadence, "off");
  assert.equal(off.explicitlyDisabled, true);
  assert.equal(off.schedule, null);
  const resisted = app.gardener_configure({ auto: true, brain: "eng-brain--a1b2", agent: "juniper--c3d4" }, { principal: "npub1alice", role: "owner" });
  assert.equal(resisted.changed, false);
  assert.equal(resisted.cadence, "off");
});

it("gardener_configure enforces revision CAS, neutralizes stale revisions, and rolls back failed auto-enable", async () => {
  const { app, fs } = await brain({ "eng/index.md": "# Engineering\n" });
  const h = jobHarness(app, fs);
  await app.ingest(
    { items: [{ source: "email", externalId: "m-rev", wiki: "eng", title: "Rev", occurredAt: "2026-12-07", markdown: "body" }] },
    h.job,
  );

  // Auto-enable followed by failed schedule install rolls back cleanly without setting explicitlyDisabled.
  const a1 = app.gardener_configure(
    { auto: true, brain: "eng-brain--k3x9", agent: "juniper--c3d4", expectedRevision: 0 },
    { principal: "npub1alice", role: "owner" },
  );
  assert.equal(a1.revision, 1);
  assert.equal(a1.scheduleId, null);
  const rolled = app.gardener_configure(
    { brain: "eng-brain--k3x9", resetAuto: true, expectedRevision: 1 },
    { principal: "npub1alice", role: "owner" },
  );
  assert.equal(rolled.changed, true);
  assert.equal(rolled.cadence, "off");
  assert.equal(rolled.explicitlyDisabled, false);
  assert.equal(rolled.revision, 2);

  // Next auto-enable retries cleanly!
  const a2 = app.gardener_configure(
    { auto: true, brain: "eng-brain--k3x9", agent: "juniper--c3d4", expectedRevision: 2 },
    { principal: "npub1alice", role: "owner" },
  );
  assert.equal(a2.changed, true);
  assert.equal(a2.revision, 3);
  // Schedule-only commit preserves revision=3 and rejects stale expectedRevision.
  assert.throws(
    () => app.gardener_configure({ brain: "eng-brain--k3x9", scheduleId: 99, expectedRevision: 2 }, { principal: "npub1alice", role: "owner" }),
    /conflict:/,
  );
  const bound = app.gardener_configure({ brain: "eng-brain--k3x9", scheduleId: 99, expectedRevision: 3 }, { principal: "npub1alice", role: "owner" });
  assert.equal(bound.revision, 3);
  assert.equal(bound.scheduleId, 99);
  assert.equal(app.gardener_check({ agent: "juniper--c3d4", revision: 3 }).due, true);

  // Reassign to wren (rev 4), then back to juniper (rev 5): stale schedule from rev 3 throws (refusing even force: true)!
  const rev4 = app.gardener_configure({ brain: "eng-brain--k3x9", agent: "wren--7777", expectedRevision: 3 }, { principal: "npub1bob", role: "editor" });
  assert.equal(rev4.revision, 4);
  const rev5 = app.gardener_configure({ brain: "eng-brain--k3x9", agent: "juniper--c3d4", expectedRevision: 4 }, { principal: "npub1alice", role: "owner" });
  assert.equal(rev5.revision, 5);
  assert.throws(
    () => app.gardener_check({ agent: "juniper--c3d4", revision: 3 }),
    /stale Gardener schedule revision 3/,
    "old revision schedule throws so even force: true never revives it",
  );
  assert.equal(app.gardener_check({ agent: "juniper--c3d4", revision: 5 }).due, true);
});
