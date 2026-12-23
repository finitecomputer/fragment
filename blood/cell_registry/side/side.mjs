// The Registry of Rust and the Registry of Blood, side by side in the repo's
// pinned workerd: the same calls to both, chosen at random from every route,
// with one clock and one stream of random bytes (shim.mjs). After each call
// their answers (status, headers, bytes), every row they keep, when they
// wake, how many random bytes they drew and what they asked of Stripe and
// WorkOS must be the same.
//
//   RUST=<cell/build of a Rust build> BLOOD=<build.py's OUT of cell_registry> \
//   NODE_MODULES=<the repo's> node cell_registry/side/side.mjs [calls] [seed]
//
// `cargo xtask build --dev` makes the first (on Boat). ONLY=/orgs limits the
// random part to routes under a prefix; KEEP=1 goes on after a difference.
import { existsSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { rows } from "./calls.mjs";
import { START, bindings, module, text } from "./config.mjs";
import { Vendors } from "./vendors.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
const COUNT = Number(process.argv[2] ?? 2000);
const SEED = Number(process.argv[3] ?? 1);

const side = async (name, registry) => {
  const vendors = new Vendors();
  const logged = [];
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1", port: 0, cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    workers: [{
      name: "cell",
      modules: [
        { type: "ESModule", path: "entry.mjs", contents: text(path.join(here, "entry.mjs")) },
        { type: "ESModule", path: "shim.mjs", contents: text(path.join(here, "shim.mjs")) },
        ...module(process.env.RUST, "cell"),
        ...module(path.join(process.env.RUST, "computer"), "computer"),
        ...module(registry, "registry"),
      ],
      compatibilityDate: "2026-01-01",
      compatibilityFlags: ["nodejs_compat", "enable_request_signal"],
      durableObjects: Object.fromEntries(["Registry", "Fragment", "Principal", "Ledger", "Vault", "Computer"].map((c) => [c.toUpperCase(), { className: c, useSQLite: true }])),
      outboundService: (request) => vendors.answer(request),
      bindings,
    }],
  }));
  const base = String(await mf.ready).replace(/\/$/, "");
  const call = async (c) => {
    const resp = await fetch(base + "/", { method: "POST", body: JSON.stringify({ calls: [c] }) });
    const said = await resp.text();
    if (!said.startsWith("[")) throw new Error(`${name}: ${said.slice(0, 2000)}\n${logged.slice(-5).join("\n")}`);
    return JSON.parse(said)[0];
  };
  return { name, mf, call, vendors, logged };
};

if (!existsSync(process.env.BLOOD)) throw new Error("BLOOD: build cell_registry first");
const rust = await side("rust", path.join(process.env.RUST, "registry"));
const blood = await side("blood", process.env.BLOOD);

const world = { now: START };
// a body that does not decode is refused in serde's words, or in std.json's
const undecoded = (r) => r.status === 400 && r.text.startsWith('{"error":"invalid_request","message":"body: ');
const differs = (a, b) => {
  if (undecoded(a) && undecoded(b)) b = { ...b, text: a.text };
  for (const k of ["threw", "status", "headers", "text", "drawn"]) if (JSON.stringify(a[k]) !== JSON.stringify(b[k])) return k;
  if (a.held) {
    if (a.held.alarm !== b.held.alarm) return "alarm";
    const names = new Set([...Object.keys(a.held.tables), ...Object.keys(b.held.tables)]);
    for (const n of names) if (JSON.stringify(a.held.tables[n]) !== JSON.stringify(b.held.tables[n])) return `table ${n}`;
  }
  return null;
};
const shown = (v) => String(typeof v === "string" ? v : JSON.stringify(v)).slice(0, 1500);
const counts = new Map();
let bad = 0;
let deepest = 0;
const done = async (c, step) => {
  const sent = { ...c, now: world.now, seed: (SEED * 1000003 + step) | 0, held: true };
  rust.vendors.now = blood.vendors.now = world.now;
  const from = [rust.vendors.asked.length, blood.vendors.asked.length, rust.logged.length, blood.logged.length];
  const [a, b] = await Promise.all([rust.call(sent), blood.call(sent)]);
  if (b.deepest > deepest) {
    deepest = b.deepest;
    if (process.env.COUNTS) console.log(`stack ${deepest} bytes at ${c.path ?? "alarm"}`);
  }
  const asked = [rust.vendors.asked.slice(from[0]), blood.vendors.asked.slice(from[1])];
  let why = differs(a, b);
  if (!why && JSON.stringify(asked[0]) !== JSON.stringify(asked[1])) why = "what it asked of vendors";
  const key = `${c.path ?? "alarm"} ${a.threw ? "threw" : a.status}`;
  counts.set(key, (counts.get(key) ?? 0) + 1);
  if (process.env.SAMPLES && (counts.get(key) <= Number(process.env.SAMPLES))) console.log(`= ${key}\n    ${shown(c.body).slice(0, 400)}\n    ${shown(a.text ?? a.threw).slice(0, 500)}`);
  if (why && !c.once) {
    bad += 1;
    console.log(`\n#${step} ${c.path ?? "alarm"}: ${why} differs\n  body ${shown(c.body)}`);
    if (why.startsWith("table")) {
      const n = why.slice(6);
      const [x, y] = [a.held.tables[n] ?? [], b.held.tables[n] ?? []];
      console.log(`  rust  ${shown(x.filter((r) => !y.includes(r)))}\n  blood ${shown(y.filter((r) => !x.includes(r)))}`);
    } else if (why.startsWith("what")) console.log(`  rust  ${shown(asked[0])}\n  blood ${shown(asked[1])}`);
    else if (why === "alarm") console.log(`  rust  ${a.held.alarm} blood ${b.held.alarm} now ${world.now}`);
    else console.log(`  rust  ${a.status} ${shown(a[why] ?? a.text)}\n  blood ${b.status} ${shown(b[why] ?? b.text)}`);
    const [ra, ba] = [rust.logged.slice(from[2]), blood.logged.slice(from[3])];
    if (b.threw || b.status >= 500 || a.status >= 500) console.log(`  rust said  ${shown(ra)}\n  blood said ${shown(ba)}`);
    if (!process.env.KEEP) throw new Error("a difference");
  }
  return a;
};

const t0 = Date.now();
let step = 0;
try {
  const gen = rows({ seed: SEED, world, only: process.env.ONLY, vendors: [rust.vendors, blood.vendors] });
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
  const ok = by.filter(([k]) => k.endsWith(" 200") || k.startsWith("alarm")).length;
  console.log(`${step} calls of ${new Set(by.map(([k]) => k.split(" ")[0])).size} routes (${ok} of them answered 200 at least once), ${bad} differences${deepest ? `, stack ${deepest} bytes` : ""}, ${((Date.now() - t0) / 1000).toFixed(1)} s, seed ${SEED}`);
  await Promise.all([rust.mf.dispose(), blood.mf.dispose()]);
  process.exit();
}
