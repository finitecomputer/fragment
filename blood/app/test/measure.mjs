// What a Blood app costs against the JavaScript one, in the pinned workerd:
// its bytes, a cold start (a loader id never seen: its module compiled, its
// facet made), a warm call, and memory for each loaded app.
//
//   node measure.mjs TEMPLATE WASM MUTATION INPUT-JSON QUERY INPUT-JSON
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { blood, javascript, lab, manifestOf } from "./lab/lab.mjs";

const [template, wasm, mutation, mutationInput, query, queryInput] = process.argv.slice(2);
const l = await lab();
const sides = { js: javascript(template), blood: blood(wasm) };
const app = template.split("/").pop();
await l.put(app, sides);
const channels = Object.keys(manifestOf(template).channels ?? {});
const meta = { principal: "npub1owner", agent: null, role: "owner", channels };
const MUTATE = (id) => ({ method: "__mutate", args: [id, mutation, "sha", mutationInput, { ...meta, run: 1, ledgerMs: 7 * 24 * 3600 * 1000 }] });
const QUERY = { method: "__query", args: [query, queryInput, meta] };
const rss = () => {
  const pid = execFileSync("pgrep", ["-P", String(process.pid), "workerd"]).toString().trim().split("\n")[0];
  return Number(execFileSync("ps", ["-o", "rss=", "-p", pid]).toString()) / 1024;
};
const median = (xs) => xs.sort((a, b) => a - b)[Math.floor(xs.length / 2)];
const timed = async (f) => {
  const t = performance.now();
  await f();
  return performance.now() - t;
};
const ok = (r) => {
  if (r.threw) throw new Error(r.threw);
  return r;
};

const size = (m) => {
  const whole = Object.entries(m).filter(([p]) => p.startsWith("app"));
  const bytes = whole.map(([, x]) => (x.wasm ? Buffer.from(x.wasm, "base64") : Buffer.from(x.js)));
  return `${bytes.reduce((n, b) => n + b.length, 0)} bytes, ${bytes.reduce((n, b) => n + gzipSync(b, { level: 9 }).length, 0)} gzip`;
};
for (const side of ["js", "blood"]) console.log(`${side}: its own modules ${size(sides[side])}`);

for (const side of ["js", "blood", "js", "blood"]) {
  const colds = [];
  const warm = [];
  const before = rss();
  for (let i = 0; i < 60; i++) {
    const room = `cold:${side}:${i}:${Math.random()}`;
    const version = `${room}`;
    // the object itself made first, so that only the app's start is timed
    await l.raw(room, { app, side: "js", version: "warm-object", times: 0, method: "__query", args: ["none", "{}", meta] });
    colds.push(await timed(async () => ok(await l.raw(room, { app, side, version, ...QUERY }))));
    warm.push(await timed(async () => ok(await l.raw(room, { app, side, version, ...QUERY }))));
  }
  const after = rss();
  console.log(`${side}: cold start ${(median(colds) - median(warm)).toFixed(2)} ms over a warm call (median of 60); workerd +${((after - before) / 60).toFixed(2)} MiB each`);
}

for (const side of ["js", "blood", "js", "blood"]) {
  const room = `warm:${side}:${Math.random()}`;
  const N = 1000;
  const m = await timed(async () => ok(await l.raw(room, { app, side, ...MUTATE("(id)"), at: Date.now(), times: N })));
  const q = await timed(async () => ok(await l.raw(room, { app, side, ...QUERY, times: N })));
  const nothing = await timed(async () => ok(await l.raw(room, { app, side, method: "__ledger", args: ["none"], times: N })));
  console.log(`${side}: ${mutation} ${((m / N) * 1000).toFixed(0)} us, ${query} (of ${N} rows made) ${((q / N) * 1000).toFixed(0)} us, a call that reads one ledger row ${((nothing / N) * 1000).toFixed(0)} us`);
}
await l.stop();
