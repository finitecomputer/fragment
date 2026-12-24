// What a module's start costs, from nothing to its first answer, on the Rust,
// the Rust again and Blood. Every sample is a workerd of its own.
//   SIDES=rust,rust2,blood ROUNDS=8 JOB=cold.mjs bash modules.sh OUT.json [cleaner admin …]
// KEEP=file has each round as it ends, marked KEY: such a round is not run again.
//
// Three parts, whose sum is a cold start's:
//   compile    a Worker that only has the module's Wasm, less one that has nothing
//   instance   its JavaScript and an instance of it, less that
//   first call what it is asked first in a new isolate over objects that are
//              there already (their rows as a warm one left them)
// CPU is every thread's, V8's own compilers' too. Of the first two only the
// instructions are told: their time drowns in the start of a whole process.
// The first call's time is its caller's; that of a Blood build which makes its
// instance only then has the making in it, which the instructions count under
// "instance". It has V8's compiling
// of what the call runs, the object made and its schema looked at, and, the same
// on both sides, workerd opening the object's database and the world's
// JavaScript, which is as new there. A real start has the script's fetch besides, and may find compiled
// code kept by Cloudflare; nothing here says how much of it.
import { appendFileSync, chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { PERF, counting, q, sleep } from "./lab.mjs";
import { buildOf, readied, started } from "./modules.mjs";
import { recorded } from "./recorded.mjs";

const { W, NODE_MODULES } = process.env, SIDES = (process.env.SIDES ?? "rust,rust2,blood").split(","), ROUNDS = Number(process.env.ROUNDS ?? 8), KEYS = ["cpu", "ins", "cyc"], { KEEP, KEY = "" } = process.env;
const PLACE = { main: "", registry: "registry", computer: "computer", search_index: "search-index", finite_agent: "finite-agent", admin: "admin", cleaner: "cleaner" };
// what each is asked first
const FIRST = { main: "GET /api/identities/me", registry: "a person's view", computer: "its view, as the shell opens", search_index: "search by words", admin: "GET /admin", cleaner: "a pass that deletes", finite_agent: "a turn, words alone" };
const [out, ...named] = process.argv.slice(2), modules = named.length ? named : Object.keys(PLACE);

const text = (f) => readFileSync(f, "utf8"), of = (p, f) => { try { return text(`/proc/${p}/${f}`); } catch { return ""; } };
const counted = `${W}/counted`, wrapper = `${W}/workerd-counted.sh`;
mkdirSync(W, { recursive: true });
const workerd = (await import("node:module")).createRequire(realpathSync(path.join(NODE_MODULES, "miniflare/package.json")))("workerd").default;
writeFileSync(wrapper, `#!/bin/sh\nexec taskset -c 0-3 ${PERF} stat -x, -o ${counted} -e instructions:u,cycles:u,task-clock -- ${workerd} "$@"\n`); chmodSync(wrapper, 0o755);
const { Miniflare, convertV4MiniflareOptions } = await import(`${NODE_MODULES}/miniflare/dist/src/index.js`);

// a build of Blood whose instance is made at its first call (an older one), not as it is imported, as the Rust's is
const isLate = (dir) => text(path.join(dir, "index.js")).includes("serve.mjs") && !/^\s*let vm = new Instance\(/m.test(text(path.join(dir, "serve.mjs")));
const ENTRIES = {
  nothing: () => 'export default { fetch: () => new Response("ok") };',
  compile: () => 'import wasm from "./m/index_bg.wasm"; export default { fetch: () => new Response(wasm instanceof WebAssembly.Module ? "ok" : "no module") };',
  glue: () => 'import * as built from "./m/index.js"; export default { fetch: () => new Response(built ? "ok" : "") };',
  instance: (glue, late) => {
    // (a build that makes its instance at its first call is made to here)
    const config = /worker\(wasm, (\{.*\})\);/.exec(glue)?.[1];
    if (late && !config) throw new Error("cold.mjs: Blood's index.js no longer says its config as worker(wasm, {…})");
    return `import * as built from "./m/index.js"; ${late ? `import wasm from "./m/index_bg.wasm"; import { Instance } from "./m/instance.mjs"; const vm = new Instance(wasm, ${config}); globalThis.kept = vm;` : ""} export default { fetch: () => new Response(built ? "ok" : "") };`;
  },
};
/** The whole life of a workerd that has this much of a module, up to its first answer. */
const life = async (part, build) => {
  const files = build ? readdirSync(build).filter((f) => /\.(m?js|wasm)$/.test(f) && (part !== "compile" || f.endsWith(".wasm"))) : [];
  rmSync(counted, { force: true }); process.env.MINIFLARE_WORKERD_PATH = wrapper;
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1", port: 0, cf: false, compatibilityDate: "2026-01-01", compatibilityFlags: ["nodejs_compat", "enable_request_signal"], handleStructuredLogs: () => {},
    modules: [{ type: "ESModule", path: "entry.mjs", contents: ENTRIES[part](build ? text(path.join(build, "index.js")) : "", build && isLate(build)) },
      ...files.map((f) => ({ type: f.endsWith(".wasm") ? "CompiledWasm" : "ESModule", path: `m/${f}`, contents: f.endsWith(".wasm") ? readFileSync(path.join(build, f)) : text(path.join(build, f)) }))],
  }));
  const said = await (await fetch(await mf.ready)).text(); delete process.env.MINIFLARE_WORKERD_PATH; // (the worlds count their own)
  if (said !== "ok") throw new Error(`${part} of ${build}: ${said.slice(0, 300)}`);
  // perf says its count once workerd ends, so workerd is ended, not perf
  const pids = readdirSync("/proc").filter((p) => /^\d+$/.test(p)), parent = (p) => of(p, "stat").split(") ")[1]?.split(" ")[1], perfs = pids.filter((p) => parent(p) === String(process.pid) && of(p, "comm").trim() === "perf"), mine = pids.find((p) => perfs.includes(parent(p))); // (one before it may not be reaped yet)
  if (!mine) throw new Error("cold.mjs: no workerd of its own");
  process.kill(Number(mine), "SIGTERM");
  let got = ""; for (let i = 0; i < 200 && !/task-clock/.test(got); i++) { await sleep(20); got = existsSync(counted) ? text(counted) : ""; }
  await mf.dispose().catch(() => {});
  const at = (k) => Number(got.split("\n").find((l) => l.includes(k))?.split(",")[0]);
  return { cpu: at("task-clock"), ins: at("instructions"), cyc: at("cycles") };
};

/** The rows a warm side leaves, and what a new one must be told before it is asked. */
const prepared = async (module, side) => {
  const LEAVE = `${W}/cold-${module}-${side}`; rmSync(LEAVE, { recursive: true, force: true });
  const s = await started(module, side, { LEAVE }), told = [], ask = async (body, at = "/") => { if (at !== "/" ) told.push([body, at]); else if (body.do === "take") { const i = told.findIndex(([b]) => b.do === "take"); if (i >= 0) told.splice(i, 1); told.push([body, at]); } return s.ask(body, at); };
  const { before } = await readied(module, [{ ...s, ask }]); await before?.();
  if (module === "computer") { const list = await recorded(module), { kept, now } = await s.ask({ do: "ready", ...list.ready }); told.push([{ do: "resume", vars: list.ready.vars, kept, now }, "/"]); }
  await s.ask({ do: FIRST[module], n: 1 }); await s.stop();
  return { STATE: LEAVE, told };
};
const first = async (module, side, { STATE, told }) => {
  const s = await started(module, side, { STATE });
  try {
    for (const [body, at] of told) await s.ask(body, at);
    await sleep(100);
    const stop = await counting(s.workerd), c0 = s.cpu(), t = performance.now(), r = await s.ask({ do: FIRST[module], n: 1 }), ms = performance.now() - t;
    await sleep(150); const cpu = s.cpu() - c0, c = await stop();
    return { ms, cpu, ...c, bad: r.bad, other: r.other };
  } finally { await s.stop(); }
};

const mid = (xs, k) => q(xs.map((x) => x[k]), 0.5), raw = {}, kept = {}, failed = {};
let now = {}; const put = (at, x) => { (raw[at] ??= []).push(x); (now[at] ??= []).push(x); };
const before = KEEP && existsSync(KEEP) ? text(KEEP).split("\n").filter(Boolean).map((l) => JSON.parse(l)).filter((r) => r.key === KEY) : [];
for (const { got } of before) for (const [at, xs] of Object.entries(got)) (raw[at] ??= []).push(...xs);
if (before.length < ROUNDS) for (const m of modules) for (const s of SIDES) try { kept[`${m} ${s}`] = await prepared(m, s); } catch (e) { failed[m] ??= `${s}, a warm one: ${e.message}`; }
for (let round = before.length; round < ROUNDS; round++) {
  now = {};
  for (let i = 0; i < 2; i++) put("nothing", await life("nothing"));
  for (const m of modules) for (const s of round % 2 ? [...SIDES].reverse() : SIDES) {
    for (const part of ["compile", ...(isLate(buildOf(s)) ? ["glue"] : []), "instance"]) put(`${m} ${s} ${part}`, await life(part, path.join(buildOf(s), PLACE[m])));
    if (kept[`${m} ${s}`] && !failed[m]) try { const r = await first(m, s, kept[`${m} ${s}`]); if (r.bad) throw new Error(`${s} answered otherwise: ${JSON.stringify(r.other).slice(0, 400)}`); put(`${m} ${s} first`, r); } catch (e) { failed[m] = `${s}: ${e.message}`; }
  }
  if (KEEP && !Object.keys(failed).length) appendFileSync(KEEP, JSON.stringify({ key: KEY, got: now }) + "\n");
}
const result = {}, rusts = SIDES.filter((s) => s.startsWith("rust")), blood = SIDES.find((s) => !s.startsWith("rust")), f = (x, n = 1) => x.toFixed(n).padStart(7);
for (const m of modules) {
  const at = {};
  for (const s of SIDES) {
    const life = (part, k) => mid(raw[`${m} ${s} ${part}`], k), asked = raw[`${m} ${s} first`];
    at[s] = { compile: {}, instance: {}, first: {}, all: {} };
    for (const k of KEYS) {
      at[s].compile[k] = life("compile", k) - mid(raw.nothing, k); at[s].instance[k] = life("instance", k) - life("compile", k); at[s].first[k] = !asked ? NaN : mid(asked, k) - (isLate(buildOf(s)) ? life("instance", k) - life("glue", k) : 0); // (it made its instance there)
      at[s].all[k] = at[s].compile[k] + at[s].instance[k] + (asked ? at[s].first[k] : 0);
    }
    at[s].first.ms = asked ? mid(asked, "ms") : NaN;
  }
  result[m] = at;
  const rust = (part, k) => rusts.reduce((t, s) => t + at[s][part][k], 0) / rusts.length, apart = (part, k) => (rusts.length > 1 ? Math.abs(Math.log(at[rusts[0]][part][k] / at[rusts[1]][part][k])) * 100 : 0);
  console.log(`\n${m}${FIRST[m] ? `, first asked "${FIRST[m]}"` : ""}: Rust, Blood, ratio (the two Rusts apart)${failed[m] ? `\n  first call: ${failed[m]}` : ""}`);
  for (const [part, says] of [["compile", "compile"], ["instance", "instance"], ["first", "first call"], ["all", "all of it"]]) {
    if (Number.isNaN(at[blood][part].cpu)) continue;
    console.log(`  ${says.padEnd(11)}${[["ins", "Mins", 1e6], ...(part === "first" ? [["cpu", "ms CPU", 1], ["cyc", "Mcyc", 1e6]] : [])].map(([k, unit, by]) => `${f(rust(part, k) / by)}${f(at[blood][part][k] / by)} ${unit} ${f(at[blood][part][k] / rust(part, k), 2)} (${apart(part, k).toFixed(0)} %)`).join("  |")}${part === "first" && at[blood].first.ms ? `  |${f(rust(part, "ms"))}${f(at[blood][part].ms)} ms to its answer ${f(at[blood][part].ms / rust(part, "ms"), 2)}` : ""}`);
  }
}
if (out) writeFileSync(out, JSON.stringify({ rounds: ROUNDS, failed, result, raw }, null, 1));
process.exit(0);
