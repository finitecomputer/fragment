// The cell's Workers of Rust and of Blood, side by side in the pinned
// workerd, over the same Rust objects: the same HTTP requests to both, signed
// and signed in, and after each their answers (status, headers, body), every
// row of the Registry and what they asked of the vendors must be the same.
//
//   RUST=<cell/build of a Rust build> [ADMIN=<OUT of cell_admin>]
//   [MAIN=<OUT of cell_main>] [REGISTRY=<OUT of cell_registry>] \
//   NODE_MODULES=<the repo's> node cell_registry/side/pages.mjs [requests] [seed]
//
// A module not named stays Rust's on both sides. ONLY, KEEP, COUNTS and
// SAMPLES are side.mjs's.
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { requests } from "./requests.mjs";
import { START, bindings, module, text } from "./config.mjs";
import { Vendors } from "./vendors.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
const COUNT = Number(process.argv[2] ?? 1000);
const SEED = Number(process.argv[3] ?? 1);
const { RUST } = process.env;
const CLASSES = ["Registry", "Fragment", "Principal", "Ledger", "Vault", "Migrations", "Computer"];
const NAMES = Object.fromEntries(CLASSES.map((c) => [c.toUpperCase(), c]));
const entry = (file) => [{ type: "ESModule", path: "entry.mjs", contents: text(path.join(here, file)) }, { type: "ESModule", path: "shim.mjs", contents: text(path.join(here, "shim.mjs")) }];
const shared = { compatibilityDate: "2026-01-01", compatibilityFlags: ["nodejs_compat", "enable_request_signal"] };

const side = async (name, { main, admin, registry }) => {
  const vendors = new Vendors();
  const logged = [];
  const outboundService = (request) => vendors.answer(request);
  // the release's files: each answers its own name (a page names its files by their hashes)
  const ASSETS = (request) => new Response(`the file ${new URL(request.url).pathname}`);
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1", port: 0, cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    workers: [
      {
        name: "cell", ...shared, outboundService, bindings,
        modules: [...entry("pages_entry.mjs"), ...module(RUST, "cell"), ...module(path.join(RUST, "computer"), "computer"), ...module(registry, "registry"), ...module(main, "main")],
        durableObjects: Object.fromEntries(Object.entries(NAMES).map(([k, className]) => [k, { className, useSQLite: true }])),
        serviceBindings: { ADMIN: "admin", ASSETS },
        r2Buckets: ["BLOBS", "STAGE"],
      },
      {
        name: "admin", ...shared, outboundService, bindings,
        modules: [...entry("admin_entry.mjs"), ...module(admin, "admin")],
        durableObjects: Object.fromEntries(Object.entries(NAMES).map(([k, className]) => [k, { className, scriptName: "cell", useSQLite: true }])),
        serviceBindings: { ASSETS },
        r2Buckets: ["BLOBS", "STAGE"],
      },
    ],
  }));
  const base = String(await mf.ready).replace(/\/$/, "");
  const call = async (c) => {
    const resp = await fetch(base + "/", { method: "POST", body: JSON.stringify({ calls: [c] }) });
    const said = await resp.text();
    if (!said.startsWith("[")) throw new Error(`${name}: ${said.slice(0, 2000)}\n${logged.slice(-5).join("\n")}`);
    return JSON.parse(said)[0];
  };
  return { mf, call, vendors, logged };
};

const rusts = { main: RUST, admin: path.join(RUST, "admin"), registry: path.join(RUST, "registry") };
const [rust, blood] = [await side("rust", rusts), await side("blood", { main: process.env.MAIN ?? rusts.main, admin: process.env.ADMIN ?? rusts.admin, registry: process.env.REGISTRY ?? rusts.registry })];
const world = { now: START };
const undecoded = (r) => r.status === 400 && /^\{"error":"(invalid_request","message":"(body|an event|a subscription|a session)|invalid_client_metadata","error_description":"a registration is a JSON object): /.test(r.text ?? "");
const differs = (a, b) => {
  if (undecoded(a) && undecoded(b)) b = { ...b, text: a.text };
  for (const k of ["threw", "status", "headers", "text"]) if (JSON.stringify(a[k]) !== JSON.stringify(b[k])) return k;
  if (a.held.alarm !== b.held.alarm) return "alarm";
  const names = new Set([...Object.keys(a.held.tables), ...Object.keys(b.held.tables)]);
  for (const n of names) if (JSON.stringify(a.held.tables[n]) !== JSON.stringify(b.held.tables[n])) return `table ${n}`;
  return null;
};
const shown = (v, n = 1500) => String(typeof v === "string" ? v : JSON.stringify(v)).slice(0, n);
const counts = new Map();
let bad = 0;
let deepest = 0;
const done = async (c, step) => {
  const sent = { ...c, now: world.now, seed: (SEED * 1000003 + step) | 0 };
  rust.vendors.now = blood.vendors.now = world.now;
  const from = [rust.vendors.asked.length, blood.vendors.asked.length, rust.logged.length, blood.logged.length];
  const [a, b] = await Promise.all([rust.call(sent), blood.call(sent)]);
  if (b.deepest > deepest) {
    deepest = b.deepest;
    if (process.env.COUNTS) console.log(`stack ${deepest} bytes at or before ${c.as ?? c.path}`);
  }
  const asked = [rust.vendors.asked.slice(from[0]), blood.vendors.asked.slice(from[1])];
  let why = differs(a, b);
  if (!why && JSON.stringify(asked[0]) !== JSON.stringify(asked[1])) why = "what it asked of vendors";
  const key = `${c.as ?? c.path} ${a.threw ? "threw" : a.status}`;
  counts.set(key, (counts.get(key) ?? 0) + 1);
  if (process.env.SAMPLES && counts.get(key) <= Number(process.env.SAMPLES)) console.log(`= ${key}\n    ${c.method ?? ""} ${c.url ?? ""} ${shown(c.body ?? "", 300)}\n    ${shown(a.text ?? a.threw, 400)}`);
  if (why) {
    bad += 1;
    console.log(`\n#${step} ${c.as ?? c.path}: ${why} differs\n  ${c.method ?? ""} ${c.url ?? ""} ${shown(c.body ?? "")}`);
    if (why.startsWith("table")) {
      const n = why.slice(6);
      const [x, y] = [a.held.tables[n] ?? [], b.held.tables[n] ?? []];
      console.log(`  rust  ${shown(x.filter((r) => !y.includes(r)))}\n  blood ${shown(y.filter((r) => !x.includes(r)))}`);
    } else if (why.startsWith("what")) console.log(`  rust  ${shown(asked[0])}\n  blood ${shown(asked[1])}`);
    else console.log(`  rust  ${a.status} ${shown(a[why] ?? a.text)}\n  blood ${b.status} ${shown(b[why] ?? b.text)}`);
    if (b.threw || b.status >= 500 || a.status >= 500) console.log(`  rust said  ${shown(rust.logged.slice(from[2]))}\n  blood said ${shown(blood.logged.slice(from[3]))}`);
    if (!process.env.KEEP) throw new Error("a difference");
  }
  return a;
};

const t0 = Date.now();
let step = 0;
try {
  const gen = requests({ seed: SEED, world, only: process.env.ONLY, vendors: [rust.vendors, blood.vendors] });
  let next = gen.next();
  while (!next.done && step < COUNT) {
    step += 1;
    next = gen.next(await done(next.value, step));
  }
} catch (e) {
  console.log(String(e.stack ?? e).split("\n").slice(0, 6).join("\n"));
  process.exitCode = 1;
} finally {
  const by = [...counts].sort();
  if (process.env.COUNTS) console.log(by.map(([k, n]) => `${String(n).padStart(6)} ${k}`).join("\n"));
  const ok = new Set(by.filter(([k]) => / [23]..$/.test(k)).map(([k]) => k.replace(/ \S+$/, ""))).size;
  console.log(`${step} requests of ${new Set(by.map(([k]) => k.replace(/ \S+$/, ""))).size} routes (${ok} of them answered 2xx or 3xx at least once), ${bad} differences${deepest ? `, stack ${deepest} bytes` : ""}, ${((Date.now() - t0) / 1000).toFixed(1)} s, seed ${SEED}`);
  await Promise.all([rust.mf.dispose(), blood.mf.dispose()]);
  process.exit();
}
