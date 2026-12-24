// The whole cell's scenarios (cell/side's s1, s2, …) as a wide mix: whole
// passes over cells that stay up, each with people and names of its own, its
// cost what the workerd ran. They wait more than they work, so there is no
// time to compare but the CPU's.
//   SIDES=rust,rust2,blood ROUNDS=4 JOB=scenarios.mjs bash cell.sh OUT.json [s2 s3 …]
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { hand } from "./drive.mjs";
import { SRC } from "./side.mjs";
import { SIDES, counting, q } from "./lab.mjs";
const [out, ...named] = process.argv.slice(2), ROUNDS = Number(process.env.ROUNDS ?? 4), W = process.env.W;
// those that can be run again in the same cell and answer the same (CHECK=1 says which do)
export const AGAIN = ["s2", "s3", "s5", "s6", "s7", "s10", "s11", "s12", "s13"];
const list = named.length ? named : AGAIN, from = path.join(SRC, "cell/side");

/** The scenario with the pass's own people and names: a module written beside the others. */
const its = async (s, side, pass) => {
  const n = pass.toString(36).padStart(2, "0"), text = readFileSync(path.join(from, `${s}.mjs`), "utf8")
    .replaceAll('from "./', `from "${pathToFileURL(from)}/`).replace(/([a-z0-9]+)@e2e\.test/g, `$1.${n}@e2e.test`).replace(/--([a-z0-9]{2})[a-z0-9]{2}(?![a-z0-9-])/g, `--$1${n}`);
  const file = path.join(W, side, `${s}.${n}.mjs`); writeFileSync(file, text);
  return (await import(pathToFileURL(file))).default;
};
const of = (p, f) => { try { return readFileSync(`/proc/${p}/${f}`, "utf8"); } catch { return ""; } };
const sides = SIDES.map((side) => {
  const { pid } = hand(side).run, workerd = readdirSync("/proc").filter((p) => /^\d+$/.test(p)).find((p) => of(p, "comm").trim() === "workerd" && of(p, "stat").split(") ")[1]?.split(" ")[1] === String(pid));
  execFileSync("taskset", ["-acp", "0-3", workerd]);
  const cpu = () => readdirSync(`/proc/${workerd}/task`).reduce((t, id) => t + Number(of(workerd, `task/${id}/schedstat`).split(" ")[0] || 0), 0) / 1e6;
  return { side, workerd: Number(workerd), cpu };
});
let passes = 0;
/** One scenario on one side: its steps' statuses, and what it cost. */
const once = async (s, side) => {
  const h = hand(side.side), scenario = await its(s, side.side, passes++ % 1296), stop = await counting(side.workerd), c0 = side.cpu();
  let threw = null; try { await scenario(h); } catch (e) { threw = String(e?.message ?? e).slice(0, 200); }
  const cpu = side.cpu() - c0, c = await stop();
  return { cpu, ...c, threw, said: h.said.map((x) => (typeof x[2] === "number" ? x[2] : x[0] === "GAVE UP" ? "gave up" : "")).join(" ") };
};
if (process.env.CHECK) {
  for (const s of list) { const said = []; for (let i = 0; i < 3; i++) { const t = Date.now(), r = await once(s, sides[0]); said.push(r); console.log(s, i, `${((Date.now() - t) / 1000).toFixed(1)} s`, `${(r.ins / 1e6).toFixed(0)}Mi`, r.threw ?? "", said[1] && r.said !== said[0].said ? "OTHERWISE" : ""); } }
  process.exit(0);
}
const raw = Object.fromEntries(SIDES.map((s) => [s, []])), KEYS = ["cpu", "ins", "cyc"];
let first = null, other = 0;
for (let r = -2; r < ROUNDS; r++) for (const side of r % 2 ? sides : [...sides].reverse()) {
  const sum = { cpu: 0, ins: 0, cyc: 0 };
  for (const s of list) { const x = await once(s, side); for (const k of KEYS) sum[k] += x[k]; (first ??= {})[s] ??= x.said; if (x.said !== first[s] || x.threw) other += 1; }
  if (r >= 0) raw[side.side].push(sum);
}
const at = Object.fromEntries(SIDES.map((s) => [s, Object.fromEntries(KEYS.map((k) => [k, q(raw[s].map((x) => x[k]), 0.5)]))])), rusts = SIDES.filter((s) => s.startsWith("rust"));
const ratio = (s, k) => at[s][k] / Math.exp(rusts.reduce((t, x) => t + Math.log(at[x][k]), 0) / rusts.length), noise = (k) => (rusts.length > 1 ? Math.abs(Math.log(at[rusts[0]][k] / at[rusts[1]][k])) : 0);
console.log(`scenarios ${list.join(" ")}: ${KEYS.map((k) => `${k} ${SIDES.map((s) => ratio(s, k).toFixed(2)).join(" ")}${noise(k) > 0.03 ? " ?" : ""}`).join(" | ")} | the Rust ${(at[rusts[0]].ins / 1e6).toFixed(0)}Mi a pass${other ? `; ${other} runs answered otherwise than the first` : ""}`);
writeFileSync(out, JSON.stringify({ list, at, noise: Object.fromEntries(KEYS.map((k) => [k, noise(k)])), raw }, null, 1));
process.exit(0);
