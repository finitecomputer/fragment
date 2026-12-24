// The verdict on a build of the seven modules: is each smaller than the
// Rust's, and at most 5 % slower? Every module's jobs and its wide mix
// (modules.mjs) and its cold start (cold.mjs), on the Rust, the Rust again and
// the build, then a line a module.
//   bash modules.sh with JOB=score.mjs:  … OUTDIR
// A run outlives whoever started it, as verify.mjs's does: OUT/log.txt has all
// that is said, verdict.txt the last table, exit its code (0 every module is
// smaller and at most 1.05; 1 not; 2 it did not end), and the same call again
// times only what has no numbers yet for the very same files.
//
// A job is timed again, alone and in new workerds, where two Rusts are over
// 4 % apart on it or it is near 1.05, and a third time where they still are
// and that may hide on which side of 1.05 it is; what counts is the mean of the times the Rusts agreed, or else the time they
// agreed best. A ratio is a miss when it is over 1.05 by more than the two
// Rusts are apart, and "in the noise" when it is over by less: then nobody can
// say. A job that fails is told, and leaves the others standing.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { MODULES, buildOf } from "./modules.mjs";

const here = import.meta.dirname, OUT = path.resolve(process.argv[2]), only = process.argv.slice(3), { RUST, W } = process.env, BUILD = buildOf("blood"), LIMIT = 1.05, APART = 0.04;
const PLACE = { main: "", registry: "registry", computer: "computer", search_index: "search-index", finite_agent: "finite-agent", admin: "admin", cleaner: "cleaner" };
const modules = MODULES.filter((m) => !only.length || only.includes(m)), TIME = ["p50", "cpu", "cyc"];
mkdirSync(OUT, { recursive: true }); for (const f of ["log.txt", "exit", "verdict.txt"]) rmSync(path.join(OUT, f), { force: true });
writeFileSync(path.join(OUT, "pid"), String(process.pid)); process.on("SIGHUP", () => {}); process.stdout.on("error", () => {});
process.on("uncaughtException", (e) => end(2, `DID NOT END: ${e.stack}`));
const say = (line) => { appendFileSync(path.join(OUT, "log.txt"), line + "\n"); console.log(line); };
const end = (code, verdict) => { say(verdict); writeFileSync(path.join(OUT, "verdict.txt"), verdict.trim() + "\n"); writeFileSync(path.join(OUT, "exit"), String(code)); process.exit(code); };

// (what a module's numbers depend on: both builds, the harness, that module's world)
const WORLD = { computer: "computer", cleaner: "cleaner", finite_agent: "finite", search_index: "sides", ledger: "sides" }, hash = createHash("sha256"), under = (d) => { for (const f of readdirSync(d, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) { const p = path.join(d, f.name); if (f.isDirectory()) { if (f.name !== "assets" && f.name !== "worlds") under(p); } else if (/\.(wasm|m?js|json|sh)$/.test(f.name) && f.name !== "score.mjs" && f.name !== "often.json") hash.update(f.name).update(readFileSync(p)); } };
for (const d of [BUILD, RUST, here]) under(d);
const KEY = hash.digest("hex").slice(0, 16), worldOf = (m) => createHash("sha256").update(readdirSync(path.join(here, "worlds")).filter((f) => f.startsWith(WORLD[m] ?? "cell")).sort().map((f) => readFileSync(path.join(here, "worlds", f))).join("")).digest("hex").slice(0, 8), keyOf = (m) => `${KEY}.${worldOf(m)}`, JOBS = path.join(OUT, "jobs.jsonl"), t0 = Date.now(), mins = () => ((Date.now() - t0) / 60_000).toFixed(0);
const ran = (file, args, env) => new Promise((ok) => {
  const p = spawn(process.execPath, [path.join(here, file), ...args], { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  let half = ""; const line = (d) => { const all = (half + d).split("\n"); half = all.pop(); for (const l of all) if (l.trim()) say(l); };
  p.stdout.on("data", line); p.stderr.on("data", line); p.on("close", (code) => { if (half.trim()) say(half); ok(code); });
});
const apart = (is) => Math.max(...TIME.map((k) => is.noise[k]));
/** Can what the Rusts are apart hide the answer? */
const unsure = (is) => ["p50", "cpu"].some((k) => is.noise[k] > APART && Math.abs(Math.log(is.ratio.blood[k] / LIMIT)) < 2 * is.noise[k]);
const near = (is) => is.ratio.blood.cpu > 1.02 && is.ratio.blood.cpu < 1.1;
/** Every job's numbers: of all its times, those its two Rusts agreed on, or the best. */
const together = (all) => {
  const quiet = all.filter((is) => apart(is) <= APART), some = quiet.length ? quiet : [all.reduce((a, b) => (apart(b) < apart(a) ? b : a))];
  const over = (of) => { const x = some.map(of); return Object.fromEntries(Object.keys(x[0]).map((k) => [k, x.reduce((t, y) => t * y[k], 1) ** (1 / x.length)])); }, sides = Object.keys(some[0].at);
  return { ...some[0], times: all.length, used: some.length, at: Object.fromEntries(sides.map((s) => [s, over((is) => is.at[s])])), base: over((is) => is.base), ratio: Object.fromEntries(sides.map((s) => [s, over((is) => is.ratio[s])])), noise: Object.fromEntries(Object.keys(some[0].noise).map((k) => [k, Math.max(...some.map((is) => is.noise[k]))])) };
};
const jobsOf = () => {
  const all = {};
  if (existsSync(JOBS)) for (const l of readFileSync(JOBS, "utf8").split("\n").filter(Boolean)) { const { key, module, job, is } = JSON.parse(l); if (!key.startsWith(keyOf(module))) continue; ((all[module] ??= {})[job] ??= []).push(is); }
  return Object.fromEntries(Object.entries(all).map(([m, jobs]) => [m, Object.fromEntries(Object.entries(jobs).map(([job, times]) => [job, together(times)]))]));
};

say(`${BUILD} beside ${RUST}; ${OUT}`);
const failed = [], starts = {};
for (const m of modules) {
  // each time again is a run of its own, in workerds of its own
  for (let time = 1; time <= 3; time++) {
    const at = jobsOf()[m] ?? {}, again = Object.entries(at).filter(([, is]) => is.times < time && (time === 2 ? apart(is) > APART || near(is) : unsure(is))).map(([job]) => job);
    if (time > 1 && !again.length) break;
    if (time > 1) say(`again, ${m}: ${again.join("; ")}`);
    const file = path.join(OUT, `${m}.${time}.json`); rmSync(file, { force: true });
    await ran("modules.mjs", [file, m], { KEEP: JOBS, KEY: time > 1 ? `${keyOf(m)}.${time}` : keyOf(m), ROUNDS: process.env.ROUNDS ?? "5", ...(time > 1 ? { WANT: JSON.stringify(again) } : {}) });
    const got = existsSync(file) ? JSON.parse(readFileSync(file, "utf8"))[m] : null;
    if (time === 1) failed.push(...(!got || got.failed ? [`${m}: ${got?.failed ?? "it did not end"}`] : Object.values(got.lost)));
  }
  if (m in PLACE) {
    const file = path.join(OUT, `${m}.cold.json`); rmSync(file, { force: true });
    await ran("cold.mjs", [file, m], { KEEP: path.join(OUT, "cold.jsonl"), KEY: keyOf(m) + ".cold." + m, ROUNDS: process.env.COLD_ROUNDS ?? "6" });
    const got = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : null;
    if (!got || got.failed[m]) failed.push(`${m}, its cold start: ${got?.failed[m] ?? "it did not end"}`); else starts[m] = got.result[m];
  }
  say(`${mins()} min`);
}

const geo = (xs) => Math.exp(xs.reduce((t, x) => t + Math.log(x), 0) / xs.length), size = (dir, m) => statSync(path.join(dir, PLACE[m], "index_bg.wasm")).size, two = (x) => (Number.isFinite(x) ? x.toFixed(2) : "?");
const judge = (ratio, noise) => (ratio <= LIMIT ? "yes" : ratio <= LIMIT * Math.exp(noise) ? "in the noise" : "NO");
const rows = [], slow = [], verdicts = {}, all = jobsOf();
for (const m of modules) {
  const jobs = Object.entries(all[m] ?? {}); if (!jobs.length) { rows.push([m, "no numbers"]); continue; }
  const mean = Object.fromEntries(["p50", "cpu", "ins", "cyc"].map((k) => [k, geo(jobs.map(([, is]) => is.ratio.blood[k]))])), off = Object.fromEntries(TIME.map((k) => [k, Math.abs(Math.log(geo(jobs.map(([, is]) => is.ratio.rust[k])) / geo(jobs.map(([, is]) => is.ratio.rust2[k]))))]));
  // a job is as slow as its CPU: its time at the caller, and its cycles, follow it
  const each = jobs.map(([job, is]) => ({ job, cpu: is.ratio.blood.cpu, says: judge(is.ratio.blood.cpu, is.noise.cpu), from: is.base.p50, to: is.at.blood.p50 })), worst = each.reduce((a, b) => (b.cpu > a.cpu ? b : a));
  for (const e of each) if (e.says !== "yes") slow.push([`${m}: ${e.job}`, `${two(e.cpu)} CPU`, `${e.from < 1 ? `${(e.from * 1000).toFixed(0)}->${(e.to * 1000).toFixed(0)} us` : `${e.from.toFixed(1)}->${e.to.toFixed(1)} ms`}`, e.says === "NO" ? "" : "in the noise"]);
  const start = starts[m], rust = (part, k) => (start.rust[part][k] + start.rust2[part][k]) / 2, over = each.filter((e) => e.says === "NO").length, maybe = each.filter((e) => e.says === "in the noise").length;
  const means = ["p50", "cpu", "cyc"].map((k) => judge(mean[k], off[k])), meanSays = means.includes("NO") ? "NO" : means.includes("in the noise") ? "in the noise" : "yes";
  const small = m in PLACE ? [size(BUILD, m), size(RUST, m)] : null;
  verdicts[m] = { size: small, mean, meanSays, worst, over, maybe, jobs: jobs.length, cold: start ? { ms: start.blood.first.ms / rust("first", "ms"), ins: start.blood.all.ins / rust("all", "ins"), from: rust("first", "ms"), to: start.blood.first.ms } : null };
  rows.push([m, small ? two(small[0] / small[1]) : "in main", ...["p50", "cpu", "ins", "cyc"].map((k) => two(mean[k])), `${two(worst.cpu)} ${worst.job}`.slice(0, 40), start ? `${two(verdicts[m].cold.ms)} (${verdicts[m].cold.from.toFixed(0)}->${verdicts[m].cold.to.toFixed(0)} ms)` : "-",
    small ? (small[0] < small[1] ? "yes" : "NO") : "-", meanSays, `${over} of ${jobs.length}${maybe ? `, ${maybe} in the noise` : ""}`]);
}
writeFileSync(path.join(OUT, "score.json"), JSON.stringify({ build: BUILD, key: KEY, verdicts, jobs: all, failed, cold: starts }, null, 1));
const head = ["module", "size", "p50", "cpu", "ins", "cyc", "worst job, by CPU", "first call, cold", "smaller", "mean <= 1.05", "jobs over 1.05"], wide = head.map((h, i) => Math.max(h.length, ...rows.map((r) => (r[i] ?? "").length)));
const good = !failed.length && modules.every((m) => verdicts[m] && verdicts[m].meanSays === "yes" && !verdicts[m].over && (!verdicts[m].size || verdicts[m].size[0] < verdicts[m].size[1]));
end(failed.length ? 2 : good ? 0 : 1, `\n${[head, ...rows].map((r) => r.map((c, i) => c.padEnd(wide[i])).join("  ").trimEnd()).join("\n")}${slow.length ? `\n\nover 1.05, each job (time at the caller, the Rust's and the build's):\n${slow.map((s) => `  ${s[0].slice(0, 60).padEnd(62)}${s[1].padEnd(12)}${s[2].padEnd(18)}${s[3]}`.trimEnd()).join("\n")}` : ""}\n(every number is the build's over the mean of two runs of the Rust; ${mins()} min; ${OUT}/score.json)${failed.length ? `\nFAILED, and so not judged:\n  ${failed.map((x) => x.slice(0, 300)).join("\n  ")}` : ""}`);
