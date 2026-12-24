// Whether a build of the seven modules answers as the Rust does: every
// side-by-side harness of blood/ on it, and what they found in one table.
//
//   node bench-cell/verify.mjs BUILD [--seed N] [--only registry,pages,…]
//        [--skip source,…] [--jobs CORES] [--out DIR] [--fresh]
//
// BUILD is into_build.py's (the main module, and registry/, computer/, …
// beside it). It wants (the first in the environment, or where a sandbox has it):
//   RUST          cell/build of a Rust release build   ~/bench/rust-cell
//   NODE_MODULES  the repo's                           ~/Projects/fragment/node_modules
//   REPO          the Rust checkout                    ~/Projects/fragment
//   KEPT          a folder for what is built once      ~/bench/vk
//   BLOOD_CC, BLOOD_WASM_LD, WASM_OPT, and blood on the PATH, for `source`:
//                 the tests of the packages in SOURCE (this blood/), not of BUILD
//
// A run outlives whoever started it: OUT/log.txt has every line, results.jsonl
// each harness as it ends, verdict.txt the last line and exit its code, both
// written when all is done. Called again with the same seed (and OUT), it runs
// only what has no result yet for the very same files, of BUILD, the Rust and
// the harnesses; a build made anew under the same name starts from nothing, as --fresh does.
//
// A harness has ended only where it says so itself and took the steps it has
// (steps.json, the fewest: one that is changed to take fewer needs its number
// changed there). One that did not runs once more; short again, it is told as
// INCOMPLETE, and nothing is the SAME then, whatever the others found.
//
// Where a step differs, the harness runs again with the same seed, and once
// with the Rust on both sides. Only a step that differs from the Rust each
// time, not from one Rust to another, and that known.json does not name, is
// new. What would be new is first looked for in four runs more of the Rust
// beside itself: some rows and events are a race. The words of all of them are
// in OUT/found.txt. Exit: 0 the same, 1 something new, 2 incomplete, with or
// without something new.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { cpus, homedir, totalmem } from "node:os";
import { createWriteStream, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync, appendFileSync } from "node:fs";
import path from "node:path";

const blood = path.dirname(import.meta.dirname), home = homedir();
const opt = (name, or) => { const i = process.argv.indexOf(`--${name}`); return i < 0 ? or : process.argv[i + 1]; };
const list = (name) => opt(name)?.split(",") ?? [];
const BUILD = path.resolve(process.argv[2] ?? "");
const env = { RUST: `${home}/bench/rust-cell`, NODE_MODULES: `${home}/Projects/fragment/node_modules`, REPO: `${home}/Projects/fragment`, KEPT: `${home}/bench/vk`, ...process.env };
const { RUST, KEPT, REPO } = env, SOURCE = env.SOURCE ?? blood;
if (!process.argv[2] || !existsSync(path.join(BUILD, "index_bg.wasm"))) { console.error("verify.mjs BUILD: a folder into_build.py made"); process.exit(2); }
const SEED = Number(opt("seed", 1 + Math.floor(Math.random() * 1e6)));
const OUT = path.resolve(opt("out", `${home}/bench/out/verify-${path.basename(BUILD)}-${SEED}`));
mkdirSync(OUT, { recursive: true }); for (const f of ["log.txt", "exit", "verdict.txt", "found.txt", "result.json"]) rmSync(path.join(OUT, f), { force: true });
writeFileSync(path.join(OUT, "pid"), String(process.pid));
process.stdout.on("error", () => {}); process.on("SIGHUP", () => {});
/** Said, and kept: whoever started this may be gone. */
const say = (line) => { appendFileSync(path.join(OUT, "log.txt"), line + "\n"); console.log(line); };
const end = (code, verdict) => { if (verdict) { say(verdict); writeFileSync(path.join(OUT, "verdict.txt"), verdict.trim() + "\n"); } writeFileSync(path.join(OUT, "exit"), String(code)); process.exit(code); };
process.on("uncaughtException", (e) => end(2, `INCOMPLETE: verify.mjs itself: ${e.stack}`));
/** The files under these folders, as one hash: what a result is a result of. */
const hashOf = (dirs) => {
  const h = createHash("sha256"), under = (d) => { for (const f of readdirSync(d, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) { const p = path.join(d, f.name); if (/^(\.blood|target|node_modules|out|workspace\.blood|__pycache__)$/.test(f.name) || /^\.b2-link|-v8\.log$/.test(f.name)) continue; if (f.isDirectory()) under(p); else if (f.isFile()) h.update(`${f.name}\0`).update(readFileSync(p)); } };
  for (const d of dirs) if (existsSync(d)) under(d);
  return h.digest("hex").slice(0, 16);
};
 mkdirSync(KEPT, { recursive: true });
const known = JSON.parse(readFileSync(path.join(import.meta.dirname, "known.json"), "utf8")).map((k) => ({ ...k, step: new RegExp(k.step), says: k.says && new RegExp(k.says, "s"), pieces: k.pieces && new RegExp(k.pieces), without: k.without && new RegExp(k.without, "g") }));
const STEPS = JSON.parse(readFileSync(path.join(import.meta.dirname, "steps.json"), "utf8"));
const JOBS = Number(opt("jobs", cpus().length)), MEMORY = totalmem() / 2 ** 30;

/** Runs a program to its end; what it said goes to `log`. */
const ran = (log, minutes, cmd, args, more = {}, cwd = blood) => new Promise((ok) => {
  const to = createWriteStream(log, { flags: "a" }), t0 = Date.now(), p = spawn(cmd, args, { cwd, env: { ...env, ...more }, stdio: ["ignore", "pipe", "pipe"], detached: true });
  let said = "", late = false;
  for (const s of [p.stdout, p.stderr]) s.on("data", (d) => { said += d; to.write(d); });
  // its own group: the workerds a harness left are its own children
  const stop = setTimeout(() => { late = true; try { process.kill(-p.pid, "SIGKILL"); } catch {} }, minutes * 60_000);
  p.on("error", (e) => { said += String(e); });
  p.on("close", (code) => { clearTimeout(stop); to.end(); ok({ said, code: late ? "late" : code, s: (Date.now() - t0) / 1000 }); });
});

// how each harness's words are read: how many steps it took, and those that differ
const blocks = (said, head, goes = /^\s/) => { const out = []; let at = null; for (const l of said.split("\n")) { const m = head.exec(l); if (m) out.push((at = { step: m[1], says: l + "\n" })); else if (at && goes.test(l)) at.says += l + "\n"; else at = null; } return out; };
const last = (said, re) => { const all = [...said.matchAll(re)]; return all.length ? all[all.length - 1] : null; };
const read = {
  calls: ({ said }) => { const m = last(said, /^(\d+) (?:calls|requests) of (\d+) routes.*?, (\d+) differences/gm); return { whole: !!m, steps: Number(m?.[1] ?? 0), found: blocks(said, /^#(\d+ .*? differs)$/) }; },
  runs: ({ said }) => { const m = last(said, /^\S+: (\d+) of (\d+) steps the same(.*)$/gm); return { whole: !!m && !m[3], steps: Number(m?.[2] ?? 0), found: blocks(said, /^(\w[\w-]*: (?!\d+ of \d+ steps).*)$/) }; },
  cleaner: ({ said }) => { const m = last(said, /^(\d+) of (\d+) the same/gm); return { whole: !!m, steps: Number(m?.[2] ?? 0), found: blocks(said, /^DIFFERS\s+(.*?): / ) }; },
  tests: ({ said, code }) => { const n = (w) => Number(last(said, new RegExp(`^(?:#|ℹ) ${w} (\\d+)`, "gm"))?.[1] ?? 0); return { whole: n("tests") > 0 && (code === 0 || n("fail") > 0), steps: n("tests"), found: [...said.matchAll(/^(?:not ok \d+ - |✖ )(.*?)(?: \([\d.]+ms\))?$/gm)].filter((m) => !/^failing tests/.test(m[1])).map((m) => ({ step: m[1], says: said.slice(m.index, m.index + 3000) })) }; },
  // (what a scenario threw ended it, and thrown on both sides it differs in nothing)
  scenario: ({ said }, dir) => { const m = last(said, /^\S+: (\d+) steps on the Rust's, (\d+) on Blood's, (\d+) differ/gm), f = path.join(dir, "diffs.jsonl"); return { whole: !!m && !/^(rust|blood) THREW /m.test(said), steps: Math.min(Number(m?.[1] ?? 0), Number(m?.[2] ?? 0)), found: existsSync(f) ? readFileSync(f, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l)).map((d) => ({ step: d.step, says: `- ${d.rust}\n+ ${d.blood}\n`, sides: [d.rust, d.blood] })) : [] }; },
  // but serde's own words for a wrong body, which are known to be others
  routes: ({ said, died }) => { const m = last(said, /^(\d+) compared, (\d+) differ/gm); return { whole: !!m && !died && !/^STOPPED/m.test(said), steps: Number(m?.[1] ?? 0), found: blocks(said, /^DIFFERS (.*?) \(line \d+\)$/, /^[\s\]}]/).map((b) => { const m = /\n  RUST (.*)\n  BLOOD (.*)\n$/s.exec(b.says); return { ...b, sides: m && m[1].length < 6000 && m[2].length < 6000 ? [m[1], m[2]] : undefined }; }).filter((b) => !/at line \d+ column \d+|the JSON ends early/.test(b.says)) }; },
  blood: ({ said, code }) => { const m = last(said, /(\d+) (?:tests? )?passed(?:[^\n]*?(\d+) failed)?/g); return { whole: code === 0 || !!m, steps: Number(m?.[1] ?? 0) + Number(m?.[2] ?? 0), found: code === 0 ? [] : [{ step: "its tests", says: said.slice(-3000) }] }; },
};

const node = (log, minutes, file, args, more) => ran(log, minutes, process.execPath, [path.join(blood, file), ...args], more);
/** A build with every module's folder there, for a harness of one module. */
const part = (build, m) => path.join(build, m);
const tasks = [];
const task = (group, name, cores, go, reads, more = {}) => tasks.push({ group, name, cores, go, reads, gb: 1.5, ...more });

task("registry", "6,000 random calls", 2, (b, d, log) => node(log, 20, "cell_registry/side/side.mjs", ["6000", String(SEED)], { BLOOD: part(b, "registry"), KEEP: "1" }), read.calls);
task("pages", "3,000 requests", 2, (b, d, log) => node(log, 20, "cell_registry/side/pages.mjs", ["3000", String(SEED)], { MAIN: b, ADMIN: part(b, "admin"), REGISTRY: part(b, "registry"), KEEP: "1" }), read.calls);
const { RUNS } = await import(path.join(blood, "cell_computer/test/scenario.mjs"));
for (const r of Object.keys(RUNS)) task("computer", r, 1, (b, d, log) => node(log, 10, "cell_computer/test/beside.mjs", [part(RUST, "computer"), part(b, "computer"), r]), read.runs);
for (const s of ["c1", "c2", "c3", "c4"]) task("computers and /mcp", s, 2, (b, d, log) => ran(log, 10, "bash", ["cell_computer/side/side.sh", s], { W: `${d}/w`, FK_TARGET: `${KEPT}/fk6`, BLOOD: b, BLOOD_COMPUTER: part(b, "computer"), DIFFS: `${d}/diffs.jsonl` }), read.scenario);
const numbered = readdirSync(path.join(blood, "cell/side")).filter((f) => /^s\d+\.mjs$/.test(f)).map((f) => f.slice(0, -4)).sort((a, b) => a.slice(1) - b.slice(1));
for (const s of numbered) task("the whole cell", s, 2, (b, d, log) => ran(log, 10, "bash", ["cell/side/side.sh", s], { W: `${d}/w`, FK_TARGET: `${KEPT}/fk1`, BLOOD: b, DIFFS: `${d}/diffs.jsonl` }), read.scenario);
for (const s of ["f-shell", "f-share", "f-move", "f-rest", "f-site", "f-db"]) task("shell, sharing, moves, sites, tables", s, 1, async (b, d, log) => { const r = await ran(log, 12, "bash", ["cell/side5/run.sh", s], { W: `${d}/w`, FK_TARGET: `${KEPT}/fk5`, BLOOD: b, FULL: "1" }); const f = `${d}/w/${s}.txt`; return { ...r, died: new RegExp(`^${s}: exit`, "m").test(r.said), said: existsSync(f) ? readFileSync(f, "utf8") : r.said }; }, read.routes);
task("cleaner", "passes and compactions", 1, (b, d, log) => node(log, 10, "cell_cleaner/test/beside.mjs", [part(RUST, "cleaner"), part(b, "cleaner"), `${KEPT}/disks`]), read.cleaner);
task("ledger and search index", "random calls", 2, (b, d, log) => ran(log, 15, process.execPath, ["--test", "--test-reporter=tap", "cell_sides/test/sides.test.mjs"], { WORKER_OUT: b, RUST_OUT: RUST, SEEDS: String(SEED) }), read.tests);
task("health", "probes and schemas", 1, (b, d, log) => ran(log, 5, process.execPath, ["--test", "--test-reporter=tap", "cell_health/test/health.test.mjs"], { WORKER_OUT: b }), read.tests, { alone: true });
// of the source, not of the build
const source = { alone: true, gb: 4 };
task("source", "worker/test", 2, (b, d, log) => ran(log, 10, "bash", ["worker/test.sh", "--test-reporter=tap"], {}, SOURCE), read.tests, source);
task("source", "blood test", 4, (b, d, log) => ran(log, 40, "bash", [path.join(import.meta.dirname, "source.sh"), `${KEPT}/src`], { SOURCE }), read.blood, { ...source, gb: 9 });

const only = list("only"), skip = list("skip");
const wanted = tasks.filter((t) => (!only.length || only.some((o) => t.group.startsWith(o) || t.name === o)) && !skip.some((o) => t.group.startsWith(o) || t.name === o));
if (!wanted.length) end(2, `nothing named so; there are ${[...new Set(tasks.map((t) => t.group))].join(", ")}`);

// what every harness needs once: the fakes, the cleaner's disks
const prepared = async () => {
  const cargo = (dir, target, ...more) => ran(`${OUT}/prepare.txt`, 25, "cargo", ["build", "-q", "--manifest-path", path.join(blood, dir, "Cargo.toml"), "--target-dir", path.join(KEPT, target), ...more]);
  for (const [dir, target, ...more] of [["cell/side/fk", "fk1"], ["cell_computer/side/fk", "fk6"], ["cell/side5/fk", "fk5"], ...(existsSync(`${KEPT}/disks`) ? [] : [["cell_cleaner/test/disks", "disks-t", "--release"]])]) {
    const r = await cargo(dir, target, ...more);
    if (r.code !== 0) end(2, `NOT RUN: ${dir} did not build:\n${r.said.slice(-1500)}`);
  }
  if (!existsSync(`${KEPT}/disks`)) await ran(`${OUT}/prepare.txt`, 5, `${KEPT}/disks-t/release/cleaner-disks`, [`${KEPT}/disks`]);
};

const once = async (t, build, n) => {
  const dir = `${OUT}/${`${t.group} ${t.name}`.replace(/[^A-Za-z0-9]+/g, "-")}.${n}`; rmSync(dir, { recursive: true, force: true }); mkdirSync(dir, { recursive: true });
  const r = await t.go(build, dir, `${dir}/said.txt`);
  const got = t.reads(r, dir), has = STEPS[`${t.group}, ${t.name}`];
  return { ...got, whole: got.whole && got.steps >= (has ?? Infinity), has, code: r.code, s: r.s, log: `${dir}/said.txt` };
};
/** Each step that differs, the second of the same words named so. */
const named = (found) => { const seen = {}; return new Map(found.map((f) => { const n = (seen[f.step] = (seen[f.step] ?? 0) + 1); return [n > 1 ? `${f.step} (${n})` : f.step, f.says, f.sides]; }).map(([step, ...rest]) => [step, rest])); };
/** Known: a step of this name whose words are such (`says`), or whose sides are one but for this (`without`), their `pieces` in any order. */
const bare = (k, side) => (k.pieces ? side.split(k.pieces).map((x) => x.replace(k.without, "")).filter(Boolean).sort().join("\n") : side.replace(k.without, ""));
const isKnown = (t, step, says, sides) => known.find((k) => t.group.startsWith(k.group) && k.step.test(step) && (!k.says || k.says.test(says)) && (!k.without || (sides && bare(k, sides[0]) === bare(k, sides[1]))));
const judged = async (t) => {
  let r = await once(t, BUILD, 1), broke = 0;
  while (!r.whole && broke++ < 1) r = await once(t, BUILD, "again");
  const out = { t, steps: r.steps, has: r.has, s: r.s, log: r.log, whole: r.whole, code: r.code, found: r.found.length, known: [], rust: [], passing: [], fresh: [] };
  if (!r.whole) return { ...out, short: [...named(r.found)].map(([step, [says]]) => [step, says]) };
  let left = [];
  for (const [step, [says, sides]] of named(r.found)) { const k = isKnown(t, step, says, sides); if (k) out.known.push({ step, says, why: k.why }); else left.push([step, says]); }
  if (t.alone) { out.fresh = left; return out; }
  for (let n = 2; left.length && n <= 3; n++) {
    const more = await once(t, BUILD, n), rust = await once(t, RUST, `rust${n}`);
    out.s += more.s + rust.s;
    const [again, beside] = [named(more.found), named(rust.found)];
    out.rust.push(...left.filter(([s]) => beside.has(s)));
    left = left.filter(([s]) => !beside.has(s));
    out.passing.push(...left.filter(([s]) => more.whole && !again.has(s)));
    left = left.filter(([s]) => !more.whole || again.has(s));
  }
  // what is left is new, or a race two Rusts lose too but had not yet: they get four tries more
  for (let n = 4; left.length && n <= 7; n++) {
    const rust = await once(t, RUST, `rust${n}`), beside = named(rust.found); out.s += rust.s;
    out.rust.push(...left.filter(([s]) => beside.has(s)));
    left = left.filter(([s]) => !beside.has(s));
  }
  out.fresh = left;
  return out;
};

const short = (r) => (r.has === undefined ? `${r.steps} steps, and no number for it in steps.json` : `ended after ${r.steps} of its ${r.has} steps, twice${r.short?.length ? `, ${r.short.length} of them differ` : ""}`);
const t0 = Date.now(), mins = () => ((Date.now() - t0) / 60_000).toFixed(1);
say(`${BUILD} beside ${RUST}, seed ${SEED}; ${OUT}`);
const key = hashOf([BUILD, RUST, ...["cell/side", "cell/side5", "cell_registry/side", "cell_computer", "cell_cleaner", "cell_sides", "cell_health"].map((d) => path.join(blood, d))]), sourceKey = wanted.some((t) => t.group === "source") ? hashOf([SOURCE]) : "";
const keyOf = (t) => (t.group === "source" ? sourceKey : key), ended = path.join(OUT, "results.jsonl"), results = [];
if (process.argv.includes("--fresh")) rmSync(ended, { force: true });
if (existsSync(ended)) for (const l of readFileSync(ended, "utf8").split("\n").filter(Boolean)) {
  const { group, name, of, ...r } = JSON.parse(l), t = wanted.find((w) => w.group === group && w.name === name);
  if (t && r.whole && of === keyOf(t) && !results.some((x) => x.t === t)) results.push({ t, ...r });
}
if (results.length) say(`picked up: ${results.length} of ${wanted.length} harnesses had ended`);
if (results.length < wanted.length) await prepared();
// the longest first, as many at once as the cores and the memory allow
const LONG = ["blood test", "3,000 requests", "6,000 random calls", "random calls", "f-move", "f-rest", "f-share"];
const waiting = wanted.filter((t) => !results.some((r) => r.t === t)).sort((a, b) => (LONG.indexOf(a.name) + 1 || 99) - (LONG.indexOf(b.name) + 1 || 99));
let [cores, gb] = [0, 0];
await new Promise((done) => {
  const next = () => {
    for (let i = 0; i < waiting.length; i++) {
      const t = waiting[i];
      if (cores && (cores + t.cores > JOBS || gb + t.gb > MEMORY - 1)) continue;
      waiting.splice(i--, 1); cores += t.cores; gb += t.gb;
      judged(t).catch((e) => ({ t, steps: 0, has: STEPS[`${t.group}, ${t.name}`], s: 0, whole: false, code: String(e), found: 0, known: [], rust: [], passing: [], fresh: [] })).then((r) => {
        cores -= t.cores; gb -= t.gb; results.push(r); { const { t: _, ...more } = r; appendFileSync(ended, JSON.stringify({ group: t.group, name: t.name, of: keyOf(t), ...more }) + "\n"); }
        say(`${mins()} min  ${t.group}, ${t.name}: ${r.whole ? `${r.steps} steps, ${r.found} differ${r.fresh.length ? `, ${r.fresh.length} NEW` : ""}` : `${short(r)} (exit ${r.code}; ${r.log})`}`);
        next();
      });
    }
    if (!waiting.length && !cores) done();
  };
  next();
});

const text = (kind, r, rows) => rows.map((x) => { const [step, says] = Array.isArray(x) ? x : [x.step, x.says]; return `== ${kind}: ${r.t.group}, ${step}${x.why ? ` (${x.why})` : ""}\n${says}`; }).join("\n");
for (const r of results) appendFileSync(`${OUT}/found.txt`, [text("NEW", r, r.fresh), text("differs before its early end", r, r.short ?? []), text("known", r, r.known), text("differs between two Rusts too", r, r.rust), text("not again", r, r.passing)].filter(Boolean).join("\n"));
say(`\n${"".padEnd(38)}  steps  differ  known  Rust too  not again  NEW`);
const groups = [...new Set(tasks.map((t) => t.group))].filter((g) => results.some((r) => r.t.group === g));
for (const g of groups) {
  const of = results.filter((r) => r.t.group === g), sum = (f) => of.reduce((n, r) => n + f(r), 0), broke = of.filter((r) => !r.whole);
  say(`${g.padEnd(38)}  ${String(sum((r) => r.steps)).padStart(5)}  ${String(sum((r) => r.found)).padStart(6)}  ${String(sum((r) => r.known.length)).padStart(5)}  ${String(sum((r) => r.rust.length)).padStart(8)}  ${String(sum((r) => r.passing.length)).padStart(9)}  ${String(sum((r) => r.fresh.length)).padStart(3)}${broke.length ? `  INCOMPLETE: ${broke.map((r) => r.t.name).join(", ")}` : ""}`);
}
writeFileSync(`${OUT}/result.json`, JSON.stringify({ build: BUILD, seed: SEED, minutes: Number(mins()), results: results.map(({ t, ...r }) => ({ group: t.group, name: t.name, ...r })) }, null, 1));
const fresh = results.flatMap((r) => r.fresh.map(([step]) => `${r.t.group}: ${step}`)), broke = results.filter((r) => !r.whole).map((r) => `${r.t.group}, ${r.t.name}: ${short(r)}`);
end(broke.length ? 2 : fresh.length ? 1 : 0, `\n${fresh.length || broke.length ? [fresh.length ? `NEW, ${fresh.length}: ${fresh.slice(0, 12).join("; ").slice(0, 1500)}${fresh.length > 12 ? "; …" : ""}` : "", broke.length ? `INCOMPLETE, ${broke.length}: ${broke.join("; ")}` : ""].filter(Boolean).join(". ") : "SAME: nothing new beside the Rust"} (${results.reduce((n, r) => n + r.steps, 0)} steps, seed ${SEED}, ${mins()} min; ${OUT}/found.txt)`);
