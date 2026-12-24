// Every job on every side: milliseconds a request, CPU, and user instructions.
//   SIDES=rust,rust2,blood ROUNDS=10 node bench.mjs OUT.json [job …]
import { writeFileSync } from "node:fs";
import { JOBS, SIDES, counting, q, ready, some, turn } from "./lab.mjs";
const ROUNDS = Number(process.env.ROUNDS ?? 10), [out, ...only] = process.argv.slice(2);
const sides = []; for (const side of SIDES) { sides.push(await ready(side)); console.log(side, "ready"); }
const turned = (r) => [...sides.slice(r % sides.length), ...sides.slice(0, r % sides.length)];
const shape = async (s) => ({ ...(await s.h.ask("GET", "/__stats")).json, ...s.rss() });
const result = { rounds: ROUNDS, jobs: {}, memory: { start: {}, end: {} } };
const wanted = Object.entries(JOBS).filter(([k]) => !only.length || only.includes(k));
for (const s of sides) result.memory.start[s.side] = await shape(s);
for (const [, job] of wanted) for (const s of sides) await some(s, job, 800 * (job.few ?? 1), 4);
console.log("warm");
const ratios = (at, key) => { const r = SIDES.filter((s) => s.startsWith("rust")); const m = Math.exp(r.reduce((t, s) => t + Math.log(at[s][key]), 0) / r.length); return Object.fromEntries(SIDES.map((s) => [s, at[s][key] / m])); };
for (const [k, job] of wanted) {
  const raw = Object.fromEntries(SIDES.map((s) => [s, { ms: [], cpu: [], rps: [], wideCpu: [], ins: [], cyc: [], bytes: 0 }]));
  for (let r = 0; r < ROUNDS; r++) for (const s of turned(r)) {
    const m = raw[s.side], few = job.few ?? 1, a = await some(s, job, 50 * few, 1), b = await some(s, job, 200 * few, 16);
    m.ms.push(...a.all); m.cpu.push(a.cpu / (50 * few)); m.rps.push(200 * few / b.ms * 1000); m.wideCpu.push(b.cpu / (200 * few)); m.bytes = a.bytes;
    const stop = await counting(s.workerd), n = 150 * few; await some(s, job, n, 4); const c = await stop();
    m.ins.push(c.ins / n / 1e6); m.cyc.push(c.cyc / n / 1e6);
  }
  const at = Object.fromEntries(Object.entries(raw).map(([n, m]) => [n, { n: m.ms.length, p50: q(m.ms, 0.5), p95: q(m.ms, 0.95), p99: q(m.ms, 0.99), cpu: q(m.cpu, 0.5), rps: q(m.rps, 0.5), wideCpu: q(m.wideCpu, 0.5), ins: q(m.ins, 0.5), cyc: q(m.cyc, 0.5), bytes: m.bytes }]));
  result.jobs[k] = { says: job.says, sides: at };
  writeFileSync(out, JSON.stringify(result, null, 1));
  const show = (key) => Object.values(ratios(at, key)).map((x) => x.toFixed(2)).join(" ");
  console.log(k.padEnd(7), SIDES.join("/"), "| p50", show("p50"), "| cpu", show("wideCpu"), "| ins", show("ins"), "| cyc", show("cyc"), "|", SIDES.map((s) => `${at[s].p50.toFixed(2)}ms ${at[s].ins.toFixed(2)}Mi`).join(" "));
}
if (!only.length || only.includes("turn")) {
  for (const s of sides) for (let i = 0; i < 10; i++) await turn(s);
  const raw = Object.fromEntries(SIDES.map((s) => [s, { end: [], start: [], cpu: [], ins: [], cyc: [], outcomes: {} }]));
  for (let r = 0; r < ROUNDS * 3; r++) for (const s of turned(r)) {
    const stop = await counting(s.workerd), m = raw[s.side], k = 5;
    for (let i = 0; i < k; i++) {
      const c = s.cpu(), t = await turn(s);
      m.cpu.push(s.cpu() - c); m.end.push(t.end); m.start.push(t.start); m.outcomes[t.outcome] = (m.outcomes[t.outcome] ?? 0) + 1;
    }
    const c = await stop(); m.ins.push(c.ins / k / 1e6); m.cyc.push(c.cyc / k / 1e6);
  }
  result.turn = Object.fromEntries(Object.entries(raw).map(([n, m]) => [n, { n: m.end.length, start50: q(m.start, 0.5), p50: q(m.end, 0.5), p95: q(m.end, 0.95), cpu: q(m.cpu, 0.5), ins: q(m.ins, 0.5), cyc: q(m.cyc, 0.5), outcomes: m.outcomes }]));
  const show = (key) => Object.values(ratios(result.turn, key)).map((x) => x.toFixed(2)).join(" ");
  console.log("turn   ", "| p50", show("p50"), "| cpu", show("cpu"), "| ins", show("ins"), "| cyc", show("cyc"), JSON.stringify(Object.values(result.turn).map((t) => [t.p50, t.ins, t.outcomes])));
}
for (const s of sides) { result.memory.end[s.side] = await shape(s); result.again = { ...result.again, [s.side]: s.again.n }; }
writeFileSync(out, JSON.stringify(result, null, 1));
process.exit(0);
