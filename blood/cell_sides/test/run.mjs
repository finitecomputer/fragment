// Two workerds, one with Blood's objects and one with the Rust's, asked the
// same steps in the same order: every answer (its status, headers and body),
// every row each object then holds, its alarm, and what it told others are
// compared. A difference is kept with the step it came from.
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { isDeepStrictEqual } from "node:util";

const here = path.dirname(fileURLToPath(import.meta.url));
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
const text = (...at) => readFileSync(path.join(...at), "utf8");

const wasm = (name, ...at) => ({ type: "CompiledWasm", path: name, contents: readFileSync(path.join(...at)) });
const js = (name, contents) => ({ type: "ESModule", path: name, contents });

// a whole cell's build: the main module, and the search index's in a folder
const whole = (dir) => [
  js("side.mjs", 'export { LedgerCell } from "./main/index.js";\nexport { SearchIndexCell } from "./main/search-index/index.js";'),
  ...["", "search-index"].flatMap((at) => [
    ...readdirSync(path.join(dir, at)).filter((f) => /\.m?js$/.test(f)).map((f) => js(path.join("main", at, f), text(dir, at, f))),
    wasm(path.join("main", at, "index_bg.wasm"), dir, at, "index_bg.wasm"),
  ]),
];

// WORKER_OUT is Blood's build, of cell_sides or of the whole cell
// (into_build.py's); RUST_OUT the Rust's cell/build
const SIDES = {
  blood: () => existsSync(path.join(process.env.WORKER_OUT, "search-index")) ? whole(process.env.WORKER_OUT) : [
    js("side.mjs", 'export { LedgerCell, SearchIndexCell } from "./index.js";'),
    ...readdirSync(process.env.WORKER_OUT).filter((f) => /\.m?js$/.test(f)).map((f) => js(f, text(process.env.WORKER_OUT, f))),
    wasm("index_bg.wasm", process.env.WORKER_OUT, "index_bg.wasm"),
  ],
  rust: () => whole(process.env.RUST_OUT),
};

const started = async (side, bindings) => {
  const logged = [];
  const kept = mkdtempSync(path.join(tmpdir(), `cell-sides-${side}-`));
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1",
    port: 0,
    cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    durableObjectsPersist: kept,
    workers: [{
      name: "cell",
      modules: [js("entry.mjs", text(here, "entry.mjs")), js("clock.mjs", text(here, "clock.mjs")), ...SIDES[side]()],
      compatibilityDate: "2026-01-01",
      compatibilityFlags: ["nodejs_compat"],
      durableObjects: {
        LEDGER: { className: "Ledger", useSQLite: true },
        SEARCH_INDEX: { className: "SearchIndex", useSQLite: true },
        PRINCIPAL: { className: "Principal", useSQLite: true },
      },
      bindings: {
        FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791",
        FRAGMENT_HOST_SUFFIX: "fragment.localhost",
        FRAGMENT_EGRESS_LOCAL: "allow",
        CODESTORAGE_ORG: "dev",
        CODESTORAGE_API_URL: "http://127.0.0.1:9",
        FRAGMENT_DEPLOY_ID: "one",
        ...bindings,
      },
    }],
  }));
  const base = String(await mf.ready);
  return {
    logged,
    async step(step) {
      try {
        const resp = await fetch(base, { method: "POST", body: JSON.stringify(step), signal: AbortSignal.timeout(20_000) });
        const said = await resp.text();
        try { return JSON.parse(said); } catch { return { harness: said.slice(0, 400) }; }
      } catch (e) {
        return { harness: `no answer: ${e.name}` };
      }
    },
    async stop() {
      await mf.dispose();
      rmSync(kept, { recursive: true, force: true });
    },
  };
};

const cut = (v, n = 700) => { const s = JSON.stringify(v) ?? "none"; return s.length > n ? `${s.slice(0, n)}…` : s; };

// What the two sides say differently and nobody reads: the words after a
// body that is not its route's JSON (serde's name the line, the column and
// an enum's variants: base/fields.blood `says`), and the answer of an
// alarm, which the platform drops.
const alike = (one, said) => {
  if (one.do === "ring" && !said.answer?.threw) return { ...said, answer: "rung" };
  if (said.answer?.status !== 400) return said;
  try {
    const { error, message, ...rest } = JSON.parse(said.answer.text);
    // a limit past a u32: the Rust's usize refuses it as it reads the body,
    // Blood's u64 at the range after it
    if (message.startsWith("limit is 1 to ") && /"limit":\d{10,}/.test(one.body)) return { ...said, answer: { ...said.answer, text: `${one.path}: not its JSON` } };
    if (error !== "invalid_request" || Object.keys(rest).length || ![`${one.path}: `, `${one.path.slice(1)}: `].some((p) => message.startsWith(p))) return said;
    return { ...said, answer: { ...said.answer, text: `${one.path}: not its JSON` } };
  } catch { return said; }
};

// Where two values first differ, by their path
const differs = (a, b, at = "") => {
  if (isDeepStrictEqual(a, b)) return [];
  if (a && b && typeof a === "object" && typeof b === "object" && Array.isArray(a) === Array.isArray(b)) {
    return [...new Set([...Object.keys(a), ...Object.keys(b)])].flatMap((k) => differs(a[k], b[k], `${at}/${k}`));
  }
  return [`${at}: blood ${cut(a)}\n      rust  ${cut(b)}`];
};

export const compared = async (bindings, run) => {
  const [blood, rust] = await Promise.all([started("blood", bindings), started("rust", bindings)]);
  const found = [];
  const seen = { steps: 0, statuses: {}, kinds: {} };
  let last;
  const step = async (one) => {
    const [b, r] = await Promise.all([blood.step(one), rust.step(one)]);
    seen.steps += 1;
    const key = `${one.do === "call" ? one.path : one.do} ${r.answer?.status ?? "-"}`;
    seen.statuses[key] = (seen.statuses[key] ?? 0) + 1;
    // which refusal, or which kind of answer, so a run shows what it reached
    if (one.do === "call") {
      let kind = "";
      try {
        const said = JSON.parse(r.answer.text);
        if (said.refused) kind = `refused ${said.refused.refused}${said.refused.why ? ` ${said.refused.why}` : ""}${said.refused.what ? ` ${JSON.stringify(said.refused.what)}` : ""}`;
        else if (one.path === "/meter") for (const x of said.refused ?? []) kind = `row ${x.why.refused}`;
        else if (one.path === "/index/upsert") kind = JSON.stringify(said).replace(/\d+|"[^"]*r\d"/g, "#");
        else if (one.path === "/index/search" && said.results) kind = `hits ${[...new Set(said.results.flatMap((h) => h.signals))].join("+") || "none"}${said.words ? ", words" : ""}`;
        else if (one.path === "/status") kind = JSON.stringify(said.standing);
        if (one.path === "/meter" && Array.isArray(said.refused)) kind = said.refused.map((x) => x.why.refused).sort().filter((x, i, all) => all.indexOf(x) === i).join(",") || (said.rows_before ? "some seen before" : "all new");
      } catch { /* not JSON */ }
      if (kind) seen.kinds[`${one.path}: ${kind}`] = (seen.kinds[`${one.path}: ${kind}`] ?? 0) + 1;
    }
    const where = differs(alike(one, b), alike(one, r));
    if (where.length && found.length < 40) found.push(`step ${seen.steps} ${cut(one, 900)}\n    ${where.slice(0, 6).join("\n    ")}`);
    last = r;
    // what never answers says nothing more
    const silent = [["blood", b, blood], ["rust", r, rust]].filter(([, said]) => said.harness?.startsWith("no answer"));
    if (silent.length) throw new Error(`${silent.map(([side]) => side).join(" and ")} did not answer step ${seen.steps}: ${cut(one, 2000)}\nlogged last:\n${silent[0][2].logged.slice(-6).join("\n")}`);
    return r;
  };
  try {
    await run(step);
    const logs = [blood.logged, rust.logged];
    return { found, seen, logs, last };
  } finally {
    await Promise.all([blood.stop(), rust.stop()]);
  }
};

// A small seeded generator (mulberry32), so a run can be had again
export const dice = (seed) => {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const below = (n) => Math.floor(next() * n);
  return { next, below, of: (xs) => xs[below(xs.length)], chance: (p) => next() < p };
};

// Numbers from outside that a u32, a usize (32 bits in the Wasm), an i64, a
// u64 or a double does not hold, or only just does: where Rust's release
// arithmetic wraps, Blood's stops the object. Not "-0": serde reads it as a
// double and refuses it for a whole number, Blood's JSON takes it for 0, and
// nobody writes one (JSON.stringify(-0) is 0).
const FAR = ["0", "-1", "1.0", "1.5", "1e2", "2147483647", "2147483648", "4294967295", "4294967296", "9007199254740993", "9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809", "18446744073709551615", "18446744073709551616", "1e300", "-1e300"];

// `step`, but with one number of some calls' bodies swapped for one of FAR,
// as text (a double would round it). The levers keep theirs: the clock's.
// Some get none past what the cell itself ever sends, for past it the Rust's
// own code gives way: it stops at a fence past 2^53 (its assert), reads no
// INTEGER past 2^53 back as an i64 (the workers crate gives a double: 500 to
// a batch sent again and to `/uses`, where Blood reads the row), and wraps a
// vector's width past a u32.
const MOST = { at_ms: 2 ** 53, fence: 2 ** 53, dimensions: 2 ** 32 - 1 };
export const outlandish = (step, rng, often) => (one) => {
  if (one.do !== "call" || one.path === "/test" || !rng.chance(often)) return step(one);
  const at = [...one.body.matchAll(/(?<=[:[,])-?\d+(?:\.\d+)?(?:e\+?\d+)?(?=[,\]}])/g)];
  if (!at.length) return step(one);
  const n = rng.of(at), most = one.path === "/take-uses" ? 2 ** 53 : MOST[/"(\w+)":$/.exec(one.body.slice(0, n.index))?.[1]] ?? Infinity;
  const far = rng.of(FAR.filter((v) => Math.abs(Number(v)) < most));
  return step({ ...one, body: one.body.slice(0, n.index) + far + one.body.slice(n.index + n[0].length) });
};
