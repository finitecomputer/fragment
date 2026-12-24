// Where each side's CPU goes, job by job: perf over workerd, with V8's map of the Wasm.
//   SIDES=rust,blood SECONDS=4 node prof.mjs OUTDIR [job …]
import { spawn, execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { JOBS, PERF, SIDES, ready, some, turn } from "./lab.mjs";
const [out, ...only] = process.argv.slice(2), ms = Number(process.env.SECONDS ?? 4) * 1000;
mkdirSync(out, { recursive: true });
const sides = []; for (const side of SIDES) sides.push(await ready(side));
const wanted = only.length ? only : [...Object.keys(JOBS), "turn"];
for (const k of wanted) for (const s of sides) {
  const go = k === "turn" ? async () => { await turn(s); return 1; } : async () => { await some(s, JOBS[k], 100, 4); return 100; };
  for (let i = 0; i < (k === "turn" ? 10 : 8); i++) await go();
  const file = `${out}/${k}.${s.side}`, p = spawn(PERF, ["record", "-q", "-F", "4000", "-e", "cycles:u", "-g", "-o", `${file}.data`, "-p", String(s.workerd)], { stdio: "inherit" });
  await new Promise((r) => setTimeout(r, 300));
  const t0 = performance.now(); let n = 0; while (performance.now() - t0 < ms) n += await go();
  await new Promise((r) => { p.on("exit", r); p.kill("SIGINT"); });
  const flat = execFileSync(PERF, ["report", "--stdio", "-g", "none", "--no-children", "-F", "overhead,sample,symbol", "--percent-limit", "0.15", "-i", `${file}.data`], { maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "ignore"] }).toString();
  writeFileSync(`${file}.txt`, `# ${n} requests in ${((performance.now() - t0) / 1000).toFixed(1)} s\n` + flat);
  console.log(k, s.side, n, "requests");
}
process.exit(0);
