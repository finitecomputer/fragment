// How fast one build's modules are beside the Rust's, module by module: each
// in a world of its own (worlds/) where it alone is the build's, asked what
// it does most and a wide mix of all it does, on the Rust, the Rust again and
// Blood in turns. Every number is a ratio to the two Rusts' geometric mean.
// Read the jobs, not their mean: a fast one hides a slow one there.
//   SIDES=rust,rust2,blood ROUNDS=8 node modules.mjs OUT.json [computer admin cleaner registry search_index ledger main]
// ONLY=mix (or a word of a job's name) times those alone, WANT='["…"]' these by
// name. KEEP=file has each job's numbers a line as it ends, marked KEY: a job
// that is there already is not timed again.
import { spawn, execFileSync } from "node:child_process";
import http from "node:http";
import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import path from "node:path";
import { recorded } from "./recorded.mjs";
import { counting, q, sleep } from "./lab.mjs";

// how often each job happens in real use, where the code says it
const often = JSON.parse(readFileSync(path.join(import.meta.dirname, "often.json"), "utf8"));
export const MODULES = ["computer", "admin", "cleaner", "registry", "search_index", "ledger", "main", "finite_agent"];
const { W, RUST, DISKS } = process.env, SIDES = (process.env.SIDES ?? "rust,rust2,blood").split(","), ROUNDS = Number(process.env.ROUNDS ?? 8), { ONLY, KEEP, KEY = "" } = process.env, WANT = process.env.WANT && JSON.parse(process.env.WANT);
export const buildOf = (side) => process.env[`${side}_CELL`] ?? (side.startsWith("rust") ? RUST : `${process.env.HOME}/bench/v/base`);
// the ratio two Rusts may differ by before a job is timed again, and is marked
const NOISE = { ins: 0.01, cyc: 0.03, cpu: 0.04, p50: 0.04 }, KEYS = ["p50", "cpu", "ins", "cyc"];

const of = (p, f) => { try { return readFileSync(`/proc/${p}/${f}`, "utf8"); } catch { return ""; } };
/** One request, on a connection of its own. */
const post = (url, body) => new Promise((ok, no) => {
  const r = http.request(url, { method: "POST", agent: false, timeout: 600_000 }, (resp) => { const parts = []; resp.on("data", (d) => parts.push(d)).on("error", no).on("end", () => ok({ status: resp.statusCode, said: Buffer.concat(parts).toString() })); });
  r.on("error", no).on("timeout", () => r.destroy(new Error("no answer in ten minutes"))).end(body);
});
/** One side of `module`'s world, in a process of its own, its workerd on the first cores. */
export const started = async (module, side, more = {}) => {
  const p = spawn("taskset", ["-c", "4-7", process.execPath, path.join(import.meta.dirname, "side.mjs")], { env: { ...process.env, MODULE: module, BUILD: buildOf(side), RUST, ...more }, stdio: ["pipe", "pipe", "inherit"] });
  const { base, pid } = JSON.parse(await new Promise((ok, no) => { createInterface({ input: p.stdout }).once("line", ok); p.once("exit", (c) => no(new Error(`${module} ${side}: its world ended (${c})`))); }));
  const workerd = readdirSync("/proc").filter((x) => /^\d+$/.test(x)).find((x) => of(x, "comm").trim() === "workerd" && of(x, "stat").split(") ")[1]?.split(" ")[1] === String(pid));
  if (!workerd) throw new Error(`${module} ${side}: no workerd under ${pid}`);
  execFileSync("taskset", ["-acp", "0-3", workerd]);
  const ask = async (body, at = "/") => { const r = await post(base + at, typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body)).catch((e) => { throw new Error(`${module} ${side}: ${e.message}${existsSync(`/proc/${workerd}`) ? "" : "; its workerd is gone"}`); }); if (r.status !== 200) throw new Error(`${module} ${side}: ${r.status} ${r.said.slice(0, 1000)}`); return r.said ? JSON.parse(r.said) : null; };
  // milliseconds of CPU it has had, every thread's
  const cpu = () => readdirSync(`/proc/${workerd}/task`).reduce((t, id) => t + Number(of(workerd, `task/${id}/schedstat`).split(" ")[0] || 0), 0) / 1e6;
  return { side, workerd: Number(workerd), cpu, ask, stop: () => new Promise((ok) => { const late = setTimeout(() => p.kill("SIGKILL"), 20_000); p.once("exit", () => { clearTimeout(late); ok(); }); p.stdin.end(); /* (a signal would have miniflare end it before it has put its rows away) */ }) };
};

/** What a module's world is given before it is asked, and the jobs it has. */
export const readied = async (module, sides) => {
  if (module === "finite_agent") { const names = await sides[0].ask({ do: "take" }); for (const s of sides.slice(1)) await s.ask({ do: "take" }); return { names, says: { mix: "12 turns over one memory" } }; }
  const list = await recorded(module, RUST, W, DISKS);
  const all = (body, at) => Promise.all(sides.map((s) => s.ask(body, at)));
  if (module === "cleaner") {
    for (const [key, file] of list.files) await all(readFileSync(file), `/seed/${encodeURIComponent(key)}`);
    // what it is asked most: a pass that plans, one that finds all too young, one that deletes, and compactions
    const one = (does) => list.good.filter((g) => g.does === does);
    const named = { "a pass that plans": one("planned"), "a pass, all too young": one("planned, every object too young"), "a pass that deletes": one("deleted"), "a compaction with nothing to move": one("nothing worth moving"), "a compaction": one("compacted"), "a compaction over many pages": one("compacted over many pages"), "a compaction of many lives": one("a compaction of many lives"), mix: list.good };
    const jobs = Object.fromEntries(Object.entries(named).filter(([, v]) => v.length));
    await all({ do: "take", jobs });
    // what the Rust answers each is what all must
    for (const [k, calls] of Object.entries(jobs)) { const { other } = await sides[0].ask({ do: k, n: 1, tell: true }); const said = other.filter((o) => o.length === 4); calls.forEach((c, i) => { c.status = said[i][1]; c.words = said[i][2].slice(0, 160); }); }
    await all({ do: "take", jobs });
    return { names: Object.keys(jobs), says: Object.fromEntries(Object.entries(jobs).map(([k, v]) => [k, k === "mix" ? `${v.length} passes and compactions` : `${v[0].does}: ${v[0].status} ${v[0].words}`])) };
  }
  if (module === "computer") {
    await all({ do: "take", runs: list.runs, jobs: list.jobs });
    const steps = Object.values(list.runs).reduce((n, r) => n + r.steps.length, 0);
    return { names: ["mix", ...Object.keys(list.jobs), "alarm"], says: { mix: `its ${Object.keys(list.runs).length} scenarios, ${steps} steps`, alarm: "its alarm, as it stays awake" }, before: async () => { for (const s of sides) { const r = await s.ask({ do: "ready", ...list.ready }); if (r.bad) throw new Error(`${s.side}: ${JSON.stringify(r)}`); } } };
  }
  await all({ do: "take", list: list.list, jobs: list.jobs });
  const names = Object.keys(list.jobs);
  return {
    names: ["mix", ...names], says: { mix: `${list.list.length} random calls` },
    // the jobs are over what a pass leaves, or an index of their own
    before: async () => { if (module === "registry") for (const s of sides) await s.ask({ do: "mix", n: 1 }); if (list.before) for (const c of list.before) await all({ do: "take", list: list.list, jobs: { ...list.jobs, put: [c] } }).then(() => all({ do: "put", n: 1 })); if (list.before) await all({ do: "take", list: list.list, jobs: list.jobs }); },
  };
};

const bad = (s, module, job, r) => { if (r.bad) throw new Error(`${module} ${s.side}, ${job}: ${r.bad} answered otherwise: ${JSON.stringify(r.other).slice(0, 900)}`); return r; };
const geo = (xs) => Math.exp(xs.reduce((t, x) => t + Math.log(x), 0) / xs.length);
/** Each side's ratio to the Rusts, and how far two Rusts are apart. */
export const judged = (raw) => {
  const at = Object.fromEntries(SIDES.map((s) => [s, Object.fromEntries(KEYS.map((k) => [k, q(raw[s].map((x) => x[k]), 0.5)]))]));
  const rusts = SIDES.filter((s) => s.startsWith("rust")), base = Object.fromEntries(KEYS.map((k) => [k, geo(rusts.map((s) => at[s][k]))]));
  const ratio = Object.fromEntries(SIDES.map((s) => [s, Object.fromEntries(KEYS.map((k) => [k, at[s][k] / base[k]]))]));
  const noise = Object.fromEntries(KEYS.map((k) => [k, rusts.length > 1 ? Math.abs(Math.log(at[rusts[0]][k] / at[rusts[1]][k])) : 0]));
  return { at, base, ratio, noise, poor: KEYS.filter((k) => noise[k] > NOISE[k]) };
};

/** The jobs of `module` that KEEP has under this KEY. */
const already = (module) => (KEEP && existsSync(KEEP) ? readFileSync(KEEP, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)).filter((r) => r.key === KEY && r.module === module) : []);
export const timed = async (module, out) => {
  const kept = new Map(already(module).map((r) => [r.job, r.is]));
  const sides = []; for (const s of SIDES) sides.push(await started(module, s));
  try {
    const { names, says, before } = await readied(module, sides);
    const wanted = names.filter((n) => (!WANT || WANT.includes(n)) && (!ONLY || (ONLY === "mix" ? n === "mix" : n.includes(ONLY))) && !kept.has(n));
    const once = async (s, job, n) => bad(s, module, job, await s.ask({ do: job, n }));
    const batch = async (s, job, n) => {
      const stop = await counting(s.workerd), c0 = s.cpu(), t = performance.now(); await once(s, job, n);
      const p50 = (performance.now() - t) / n, cpu = (s.cpu() - c0) / n, c = await stop();
      return { p50, cpu, ins: c.ins / n, cyc: c.cyc / n };
    };
    const jobs = Object.fromEntries(kept), lost = {};
    // a job that fails is told, and leaves the others standing
    const run = async (job) => { try { await measured(job); } catch (e) { lost[job] = e.message; console.log(`  FAILED ${e.message}`); } };
    const measured = async (job) => {
      // as many as take a third of a second; of a long mix, one pass
      let n = 1;
      for (;;) { const t = performance.now(); await once(sides[0], job, n); const ms = performance.now() - t; if (ms > 60) { n = Math.max(1, Math.ceil(n * 300 / ms)); break; } n *= 4; }
      // until V8 has compiled what is hot: calls enough, and two batches alike
      for (const s of sides) { let last = 0; for (let i = 0; i < (job === "mix" ? 5 : 12); i++) { const { ins } = await batch(s, job, n); if (i >= (job === "mix" ? 2 : 4) && Math.abs(ins / last - 1) < 0.01) break; last = ins; } }
      const raw = Object.fromEntries(SIDES.map((s) => [s, []]));
      const rounds = job === "mix" ? Math.ceil(ROUNDS / 2) : ROUNDS;
      let at;
      for (let turn = 0; ; turn++) {
        for (const s of turn % 2 ? [...sides].reverse() : sides) raw[s.side].push(await batch(s, job, n));
        if (turn + 1 < rounds) continue;
        at = judged(raw);
        // a noisy job gets more rounds, half as many again and again to 2.5 times
        // (the Computer's scenarios wait for timers: how long they take says nothing)
        if (module === "computer" && job === "mix") for (const s of SIDES) { at.ratio[s].p50 = at.ratio[s].cpu; at.noise.p50 = at.noise.cpu; at.poor = KEYS.filter((k) => at.noise[k] > NOISE[k]); }
        if (!at.poor.length || turn + 1 >= rounds * 2.5) break;
        
      }
      jobs[job] = { says: says[job], n, rounds: raw[SIDES[0]].length, ...at };
      if (KEEP) appendFileSync(KEEP, JSON.stringify({ key: KEY, module, job, is: jobs[job] }) + "\n");
      show(job, at, jobs[job]);
    };
    const pct = (x) => `${(x * 100).toFixed(1)}%`;
    const rest = SIDES.filter((s) => !s.startsWith("rust"));
    const us = (ms) => (ms * 1000).toFixed(ms < 0.1 ? 1 : 0).padStart(8);
    const show = (name, at) => console.log(`  ${name.slice(0, 44).padEnd(45)}${rest.map((s) => KEYS.map((k) => at.ratio[s][k].toFixed(2).padStart(6)).join("")).join("  |")}  | ${KEYS.map((k) => pct(at.noise[k]).padStart(6)).join("")}  | ${[at.base, ...rest.map((s) => at.at[s])].map((x) => us(x.p50)).join(" ")} ${(at.base.ins / 1e3).toFixed(0).padStart(8)}k${at.poor.length ? `  ? ${at.poor.join(", ")}` : ""}${often[module]?.[name] ? `\n      ${often[module][name]}` : ""}`);
    console.log(`\n${module}: ${rest.join(", ")} over the Rust\n  ${"".padEnd(45)}${rest.map(() => KEYS.map((k) => k.padStart(6)).join("")).join("   ")}    Rust from Rust            p50, µs: Rust${rest.map((s) => s.padStart(9)).join("")}   the Rust's ins`);
    // (the Computer's mix last: its isolate remembers what its scenarios changed)
    const alone = wanted.filter((n) => n !== "mix"), mix = async () => { if (wanted.includes("mix")) await run("mix"); };
    if (module !== "computer") await mix();
    if (before && alone.length) await before();
    for (const job of alone) await run(job);
    if (module === "computer") await mix();
    if (!Object.keys(jobs).length) throw new Error(Object.values(lost)[0] ?? "no job of that name");
    const every = Object.values(jobs), mean = { ratio: Object.fromEntries(SIDES.map((s) => [s, Object.fromEntries(KEYS.map((k) => [k, geo(every.map((j) => j.ratio[s][k]))]))])) };
    const rusts = SIDES.filter((s) => s.startsWith("rust"));
    mean.noise = Object.fromEntries(KEYS.map((k) => [k, rusts.length > 1 ? Math.abs(Math.log(mean.ratio[rusts[0]][k] / mean.ratio[rusts[1]][k])) : 0]));
    mean.poor = KEYS.filter((k) => mean.noise[k] > 0.02);
    console.log(`  ${"GEOMETRIC MEAN".padEnd(45)}${rest.map((s) => KEYS.map((k) => mean.ratio[s][k].toFixed(3).padStart(6)).join("")).join("  |")}  | ${KEYS.map((k) => pct(mean.noise[k]).padStart(6)).join("")}${mean.poor.length ? `  NOT TO BE TRUSTED: ${mean.poor.join(", ")}` : ""}`);
    const over = rest.map((s) => { const w = Object.entries(jobs).filter(([, j]) => j.ratio[s].cpu > 1.05).sort(([, a], [, b]) => b.ratio[s].cpu - a.ratio[s].cpu); return `${s} takes over 5 % more CPU than the Rust in ${w.length} of ${every.length} jobs${w.length ? `, most in "${w[0][0]}": ${w[0][1].ratio[s].cpu.toFixed(2)}` : ""}`; });
    console.log(`  ${over.join("; ")}`);
    out[module] = { jobs, mean, lost };
  } finally { await Promise.all(sides.map((s) => s.stop())); }
};

if (process.argv[1] === import.meta.filename) {
  const [file, ...named] = process.argv.slice(2), out = {};
  mkdirSync(path.dirname(path.resolve(file)), { recursive: true });
  console.log(`${SIDES.map((s) => `${s} = ${buildOf(s)}`).join(", ")}; ${ROUNDS} rounds. "?" marks what two Rusts disagree on by more than ${Object.entries(NOISE).map(([k, v]) => `${v * 100} % (${k})`).join(", ")}: not to be trusted.`);
  for (const module of named.length ? named : MODULES) {
    try { await timed(module, out); } catch (e) { console.log(`${module}: ${e.message}`); out[module] = { failed: e.message }; }
    writeFileSync(file, JSON.stringify(out, null, 1));
  }
  const last = SIDES.filter((s) => !s.startsWith("rust"));
  console.log(`\n${"module".padEnd(14)}${last.map((s) => `${s}: ${KEYS.map((k) => k.padStart(6)).join("")}`).join("   ")}`);
  for (const [m, r] of Object.entries(out)) console.log(m.padEnd(14) + (r.failed ? "failed" : last.map((s) => `${"".padEnd(s.length + 2)}${KEYS.map((k) => r.mean.ratio[s][k].toFixed(3).padStart(6)).join("")}`).join("   ") + (Object.keys(r.lost).length ? `  without what failed: ${Object.keys(r.lost).join("; ")}` : "")));
  process.exit(Object.values(out).some((r) => r.failed || Object.keys(r.lost).length) ? 1 : 0);
}
