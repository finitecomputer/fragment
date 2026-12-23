// The brain in Blood beside templates/brain/app.mjs.   side_by_side.mjs BRAIN.wasm
// The repo's own tests of it (crates/templates/tests/brain_app.test.mjs) run
// on the Blood app as they are: app/test/as_blood.
import assert from "node:assert/strict";
import { Dice, anyCalls, proof, refused } from "../../app/test/lab/proof.mjs";
import { PATHS, page } from "./pages.mjs";

const viewer = { principal: "npub1viewer", role: "viewer" };
const editor = { principal: "npub1editor", role: "editor" };
const owner = { principal: "npub1owner", role: "owner" };

/** The file steps of a job, over `main`; `race(writes)` may commit first. */
function repo(p, main, race = () => {}) {
  let n = 0;
  const size = (t) => Buffer.byteLength(t);
  return async (kind, args) => {
    if (kind === "files.list") return { value: Object.keys(main).filter((f) => f.startsWith(args.prefix)).map((path) => ({ path, size: size(main[path]) })) };
    if (kind === "files.read") return { value: args.path in main ? { text: main[args.path] } : null };
    if (kind === "files.stat") return { value: args.path in main ? { path: args.path, size: size(main[args.path]), sha: "s", commit: main[args.path].startsWith("raced") ? null : `c${size(main[args.path])}` } : null };
    if (kind === "files.write_batch") {
      const failed = race(args.writes, main);
      if (failed) return { error: failed };
      const there = args.writes.find((w) => w.path in main);
      if (there) return { error: `conflict: ${there.path} is blob s (expected absent)` };
      for (const w of args.writes) main[w.path] = w.text;
      await p.worlds({ files: main });
      return { value: { commit: `commit${++n}` } };
    }
    return { value: null };
  };
}

/** A run of `changed`, its sleeps taking their time. */
const changed = (p, input, who = editor) => p.job("changed", input, who, (kind, args) => {
  if (kind === "sleep") p.at += args.ms;
  return { value: null };
});

const GARDEN = {
  "garden/index.md": "# Garden\n\nThe [[solar-panels|panels]] and the beds.",
  "garden/wiki/solar.md": "---\ntitle: Solar panels\ntags: [energy, roof]\n---\nPhotovoltaic cells.\n\n## Inverters\n\nOne inverter a string.\n\n## Batteries\n\nLithium.",
  "garden/wiki/wind.md": "# Wind\n\nA turbine on the ridge.",
  "kitchen/index.md": "# Kitchen\n\nCafé au lait",
  "garden/AGENTS.md": "# no", "fragment.json": "{}",
};

const item = (n, more = {}) => ({ source: "linear", externalId: `FIN-${n}`, wiki: "eng", title: `Issue ${n}`, occurredAt: "2026-12-07T10:00:00Z", markdown: `# Issue ${n}\n\nBody`, ...more });

await proof("brain", process.argv[2], {
  // crates/e2e/src/lanes/brain.rs
  "a brain indexed, asked and kept up": async (p) => {
    await p.worlds({ files: GARDEN });
    assert.equal((await p.op("index_status", {}, viewer)).result.line, "Indexing: 1 page to go");
    const first = await changed(p, { full: true });
    assert.deepEqual(first.ok.output, { marked: 0, full: true, steps: 2, pending: 0, rated: 0, next: false });
    assert.equal((await p.op("index_status", {}, viewer)).result.line, "4 pages, all searchable");
    await p.worlds({ results: { results: [
      { source: "garden/wiki/solar.md", title: "Solar panels", heading: "Inverters", context: ["Solar panels"], snippet: "One <mark>inverter</mark>", signals: ["words", "semantic"] },
      { source: "top.md", title: "Top", snippet: "x", signals: [] }, { source: "a/b.md", heading: null },
    ], semantic: "on" } });
    for (const input of [{ q: "inverter" }, { q: "é", wiki: "garden", limit: 1 }, { q: "x", wiki: "日\u0007本\r\n".repeat(12), limit: 50 }]) await p.op("search", input, viewer);
    for (const q of ["", "x".repeat(257)]) assert.ok((await p.op("search", { q })).error);
    await p.op("reindex", { full: true }, viewer);
    assert.equal((await p.op("mark", { paths: ["garden/wiki/solar.md"], full: true }, viewer)).result.full, false);
    assert.match((await p.op("search", { q: "inverter" }, viewer)).result.hint, /changed/);
    await changed(p, { paths: Object.keys(GARDEN) }, viewer);
    await changed(p, { paths: ["gone.md", 1, null].slice(0, 1), more: 3 });
    const { "garden/wiki/wind.md": _, ...left } = GARDEN;
    await p.worlds({ files: { ...left, "garden/index.md": "# Garden\n\nnew" } });
    await changed(p, { paths: ["garden/wiki/wind.md", "garden/index.md"] });
    assert.equal((await p.op("index_status")).result.pages, 3);
    await p.op("guide", {}, viewer);
    await p.asked();
  },
  "an index that refuses, empties itself, or asks for a wait": async (p) => {
    await p.worlds({ files: GARDEN, refuse: [{ code: "storage_full", status: 507 }, { code: "conflict", status: 409, fence: 900 }, { code: "conflict", status: 409 }] });
    refused(await p.op("reindex", {}, editor), "Error: conflict");
    await p.worlds({ clear: true });
    await p.op("reindex", {}, editor);
    for (const no of [{ code: "rate_limited", status: 429, retry_after_ms: 5000 }, { code: "rate_limited", status: 429 }, { code: "rate_limited", status: 429, retry_after_ms: 1500.5 }, { code: "rate_limited", status: 429, retry_after_ms: 1 }, { code: "rate_limited", status: 429, retry_after_ms: 1e12 }, { code: "rate_limited", status: 429, retry_after_ms: "soon", cleared: true }, { code: "upstream_failed", status: 502 }]) {
      await p.worlds({ refuse: [no] });
      await p.op("mark", { paths: ["garden/index.md", "kitchen/index.md", "none.md"], full: false }, editor);
      await p.op("reindex", {}, editor);
      await p.op("index_status");
      await p.op("search", { q: "x" });
      await p.op("reindex", { full: true }, editor);
      p.at += 700_000;
    }
    await p.worlds({ refuse: [{ code: "rate_limited", status: 429, retry_after_ms: 2000 }, { code: "rate_limited", status: 429 }] });
    const run = await changed(p, { full: true });
    assert.deepEqual([run.ok.output.rated, run.ok.output.pending], [2, 0]);
    await p.worlds({ refuse: [{ code: "bad_request", status: 400 }] });
    refused({ threw: (await changed(p, { full: true })).ok.failed }, /bad_request/);
    await p.asked();
  },
  "files too large, unnameable, not text, or gone when they are read": async (p) => {
    const files = Object.fromEntries(PATHS.map((path, i) => [path, `# T${i}\n\nbody ${i}`]));
    const bytes = { "w/latin.md": "I0xhdGluCv/+ZQrDKMOp8J+Y", "w/bom.md": "77u/77u/IyBCb20KCng=", "w/none.md": "" };
    await p.worlds({ files: { ...files, "w/big.md": "x".repeat(1024 * 1024), "w/bigger.md": "x".repeat(1024 * 1024 + 1) }, bytes, blobs: { "w/blob.md": 5 } });
    await changed(p, { full: true });
    await p.op("index_status");
    await p.worlds({ ghosts: { "w/ghost.md": 7 } });
    await p.op("mark", { paths: ["w/ghost.md"], full: false }, editor);
    refused(await p.op("reindex", {}, editor), /^TypeError: /);
    await p.worlds({ ghosts: {}, files: {}, bytes: {}, blobs: {} });
    await changed(p, { paths: Object.keys(files) });
    await changed(p, { full: true });
    assert.equal((await p.op("index_status")).result.line, "No pages yet");
    await p.asked();
  },
  "pages of anything": async (p) => {
    const dice = new Dice(71);
    for (let round = 0; round < 60; round++) {
      const files = Object.fromEntries(Array.from({ length: 24 }, (_, i) => [`w${i % 3}/p-${i}.md`, page(dice)]));
      await p.worlds({ files, asked: [] });
      await p.op("mark", { paths: Object.keys(files), full: round === 0 }, editor);
      for (let i = 0; i < 3; i++) assert.equal((await p.op("reindex", {}, editor)).result.skipped, 0);
      const { asked } = await p.asked();
      assert.equal(asked.length, 24);
    }
  },
  // crates/e2e/src/lanes/brain_ingest.rs
  "captures, from a batch to the Gardener's list": async (p) => {
    const main = { "eng/index.md": "# eng\n", "ops/x.md": "o", "site/index.html": "", "lone.md": "" };
    const steps = repo(p, main);
    await p.worlds({ files: main });
    const first = await p.job("ingest", { items: Array.from({ length: 16 }, (_, i) => item(i)) }, editor, steps);
    assert.deepEqual([first.ok.output.created, first.ok.output.commit], [16, "commit1"]);
    const again = await p.job("ingest", { items: Array.from({ length: 16 }, (_, i) => item(i)) }, editor, steps);
    assert.equal(again.ok.output.skipped_duplicate, 16);
    const second = await p.job("ingest", { items: [item(1, { markdown: "newer" }), item(1, { markdown: "newer" }), item(1, { markdown: "newest", occurredAt: null, origin: " o ", url: "https://x/\"y\"" }), item(2, { externalId: "fin_2" })] }, editor, steps);
    assert.deepEqual(second.ok.output.items.map((i) => i.status), ["created", "skipped_duplicate", "created", "created"]);
    await changed(p, { full: true });
    await p.op("index_status");
    const ids = (await p.op("pending_captures", { wiki: "eng", source: "linear", limit: 3 }, viewer)).result.captures.map((c) => c.id);
    await p.op("ack_captures", { ids: [...ids, ids[0], 999], summary: "Swept\nthree" }, editor);
    await p.op("ack_captures", { ids: [ids[1]], synthesized: false }, editor);
    await p.op("ack_captures", { paths: [first.ok.output.items[5].path, "none"] }, editor);
    await p.op("ack_captures", { upToId: 9, wiki: "eng", source: "linear", synthesized: false }, editor);
    await p.op("ack_captures", { upToId: 12 }, editor);
    await p.op("ack_captures", { summary: "only words" }, editor);
    for (const input of [{}, { ids: [] }, { summary: " \n" }, { summary: "x", synthesized: false }]) refused(await p.op("ack_captures", input, editor), "Error: ack_captures requires ids, paths, upToId, or summary");
    for (const input of [{ includeSynthesized: true, limit: 200 }, { after: 3 }, { after: 100 }, { source: "none" }]) await p.op("pending_captures", input, viewer);
    await p.op("gardener_status", { brain: "ingest-solo--ab12" }, viewer);
    await p.asked();
  },
  "batches of anything, others committing beside them": async (p) => {
    const dice = new Dice(33);
    const main = { "eng/index.md": "# eng\n", "ops/index.md": "o", "a_b/x.md": "x", "assets/x": "" };
    await p.worlds({ files: main });
    let mood = 0;
    const steps = repo(p, main, (writes) => {
      if (mood === 1) main[writes[0].path] = writes[0].text;
      else if (mood === 2) main[writes.at(-1).path] = "raced: something else";
      else if (mood === 3) return "conflict: again and again";
      else if (mood === 4) return "upstream is down";
      else if (mood === 5) for (const w of writes) main[w.path] = w.text;
      if (mood < 3 || mood > 4) mood = dice.int(3);
      return null;
    });
    const some = () => {
      const it = item(dice.int(12), { wiki: dice.of(["eng", "eng", "eng", "ops", "a_b"]) });
      const odd = {
        wiki: ["none", "site", "applib", "Eng", "../x", "e\u0007\b\f\n\r\"\\", "a.conflict-1"], source: ["email", "s_1", "assets", "a/b", "-x", "é"], externalId: ["m:1@x.y", "a..b", ".x", "a b", "fin_1", "FIN-1", "---", "x.conflict-1", "日", "Z".repeat(128)],
        title: ["  ", "\u0001", " a\nb ", "日\"\\\u2028", "😀"], markdown: [" \n", "\u0007", "a\r\nb\rc\u0007\n", "body", "x".repeat(100_000), "日".repeat(66_000), "\"\u007f\\</b>"], url: [null, "", " https://a ", "a\nb", "https://é/😀"],
        occurredAt: [null, "", "2026-02-30", "2024-02-29T", "2023-02-29", "0050-01-01", "0100-01-01", "9999-12-31", " 2026-12-01 ", "2026-12-01 10:00", "2026-13-01", "2026-00-10", "20261201", "２０２６-12-01", "2026-12-01T\u0001"], origin: [null, "o", " \u3000", "a\u007fb", "😀".repeat(65), "o".repeat(128)],
      };
      const out = { ...it };
      for (const [k, values] of Object.entries(odd)) if (dice.yes(0.12)) out[k] = dice.of(values);
      if (dice.yes(0.3)) delete out.occurredAt;
      return out;
    };
    const seen = {};
    for (let i = 0; i < 90; i++) {
      mood = dice.int(9);
      p.at += dice.of([0, 1000, 80_000_000, -70_000_000]);
      const items = Array.from({ length: 1 + dice.int(6) }, some);
      if (dice.yes(0.3)) items.push(items[0], { ...items[0], title: "again" });
      const out = await p.job("ingest", { items }, editor, steps);
      const all = out.ok?.output?.items?.map((x) => x.reason?.replace(/".*"/, "…") ?? x.status) ?? [out.ok?.failed ?? out.error];
      for (const x of all) seen[x] = (seen[x] ?? 0) + 1;
      if (dice.yes(0.3)) await changed(p, {});
      if (dice.yes(0.2)) await p.op("ack_captures", { upToId: 1 + dice.int(40) }, editor);
    }
    console.log(seen);
    await p.op("pending_captures", { includeSynthesized: true, limit: 200 });
    await changed(p, { full: true });
    await p.asked();
  },
  "any calls of its ledger and its Gardener": async (p) => {
    const dice = new Dice(12);
    const names = ["juniper--c3d4", "wren--7777", " wren--7777 ", "", "x", "a--b", "a-b--cdef", "-a--cdef", "a---cdef", "A--cdef", `${"a".repeat(63)}--cdef`, `${"a".repeat(64)}--cdef`, `a--${"c".repeat(16)}`, `a--${"c".repeat(17)}`, "a--cd-ef", "é--cdef", "--cdef", null];
    const wikis = () => dice.of(["eng", "ops"]);
    let revision = 0;
    const hints = {
      brain: () => dice.of(names), agent: () => dice.of(names), digestChat: () => dice.of(names), agentIdentity: () => dice.of(["npub1a", " npub1b ", "", "\n", " ", "é".repeat(128), null]), agentOwner: () => dice.of(["npub1o", "", null]),
      revision: () => dice.of([revision, revision, 1, null]), expectedRevision: () => dice.of([revision, revision, 0]), scheduleId: () => dice.of([1, 7, null]),
      wiki: wikis, source: () => dice.of(["linear", "email"]), externalId: () => `x${dice.int(6)}`, contentHash: () => `${dice.int(4)}`.repeat(64), path: () => `eng/raw/${dice.int(60)}.md`, capturedAt: () => 1_789_999_990_000 + dice.int(30) * 1000,
      run: () => 1 + dice.int(5), index: () => dice.int(20), ids: () => [1 + dice.int(30)], upToId: () => 1 + dice.int(30), paths: () => [`eng/raw/${dice.int(60)}.md`],
    };
    const only = ["ingest_plan", "ingest_record", "pending_captures", "ack_captures", "gardener_status", "gardener_configure", "gardener_check", "mark"];
    const op = p.op.bind(p);
    p.op = async (...args) => {
      const said = await op(...args);
      revision = said.result?.revision ?? revision;
      return said;
    };
    console.log(await anyCalls(p, dice, 3500, { hints, only, who: [viewer, editor, owner, { principal: "npub1o", agent: "npub1a", role: "editor" }], weights: { gardener_configure: 6, gardener_check: 2, ingest_record: 2 } }));
  },
});
