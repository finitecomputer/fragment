// Where each side's cycles go in a module's own world (modules.mjs): perf
// over its workerd, with V8's map of the Wasm. A build with names says whose:
//   MINIFLARE_WORKERD_V8_FLAGS=--perf-basic-prof SIDES=rust,blood rust_CELL=… blood_CELL=… \
//   JOB=prof-modules.mjs SECONDS=5 bash modules.sh OUTDIR [module …]     then: python3 cats.py OUTDIR [job]
// A file is MODULE-JOB.SIDE.txt; ONLY=mix takes the mixes alone.
import { spawn, execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { MODULES, readied, started } from "./modules.mjs";
import { PERF, counting } from "./lab.mjs";
const [out, ...named] = process.argv.slice(2), ms = Number(process.env.SECONDS ?? 5) * 1000, SIDES = (process.env.SIDES ?? "rust,blood").split(","), { ONLY } = process.env;
mkdirSync(out, { recursive: true });
for (const module of named.length ? named : MODULES) {
  const sides = []; for (const s of SIDES) sides.push(await started(module, s));
  const { names, before } = await readied(module, sides);
  const wanted = names.filter((n) => !ONLY || (ONLY === "mix" ? n === "mix" : n.includes(ONLY)));
  const order = module === "computer" ? [...wanted.filter((n) => n !== "mix"), ...wanted.filter((n) => n === "mix")] : [...wanted.filter((n) => n === "mix"), ...wanted.filter((n) => n !== "mix")];
  let ready = !before;
  for (const job of order) {
    if (!ready && job !== "mix") { await before(); ready = true; }
    for (const s of sides) {
      let n = 1; // calls that take a quarter of a second or so
      if (job !== "mix") for (;;) { const t = performance.now(); await s.ask({ do: job, n }); const took = performance.now() - t; if (took > 60) { n = Math.max(1, Math.ceil(n * 250 / took)); break; } n *= 4; }
      const warm = performance.now(); let w = 0; while (performance.now() - warm < 2500 || w < 2) { await s.ask({ do: job, n }); w += 1; }
      const file = `${out}/${module}-${job.replace(/[^A-Za-z0-9]+/g, "_")}.${s.side}`, p = spawn(PERF, ["record", "-q", "-F", "4000", "-e", "cycles:u", "-g", "-o", `${file}.data`, "-p", String(s.workerd)], { stdio: "inherit" });
      await new Promise((r) => setTimeout(r, 300));
      const stop = await counting(s.workerd), t0 = performance.now(); let done = 0; while (performance.now() - t0 < ms) { await s.ask({ do: job, n }); done += n; }
      const took = (performance.now() - t0) / 1000, { cyc } = await stop();
      await new Promise((r) => { p.on("exit", r); p.kill("SIGINT"); });
      const flat = execFileSync(PERF, ["report", "--stdio", "-g", "none", "--no-children", "-F", "overhead,sample,symbol", "--percent-limit", "0.02", "-i", `${file}.data`], { maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "ignore"] }).toString();
      writeFileSync(`${file}.txt`, `# ${done} requests in ${took.toFixed(1)} s, ${cyc} cycles\n` + flat);
      console.log(module, job, s.side, done);
    }
  }
  await Promise.all(sides.map((s) => s.stop()));
}
process.exit(0);
