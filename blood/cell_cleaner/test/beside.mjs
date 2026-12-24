// The cleaner Worker of Rust and of Blood through the same passes and
// compactions, in the repo's pinned workerd, each with a bucket of its own:
//   node beside.mjs RUST BLOOD DISKS [WORD]
// RUST and BLOOD are built modules (index.js and index_bg.wasm), DISKS what
// test/disks makes, WORD of the steps' names runs those alone. Every answer,
// every call of the bucket in its order, every word logged and all the
// bucket then holds are compared. NODE_MODULES names the repo's
// node_modules.
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { steps } from "./steps.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const text = (file) => readFileSync(file, "utf8");
const under = (dir, at = "") => readdirSync(path.join(dir, at), { withFileTypes: true }).flatMap((f) => (f.isDirectory() ? under(dir, path.join(at, f.name)) : [path.join(at, f.name)]));
const modules = (dir) => under(dir).filter((f) => /\.m?js$/.test(f)).map((f) => ({ type: "ESModule", path: f, contents: text(path.join(dir, f)) }));

async function started(built) {
  const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
  const kept = mkdtempSync(path.join(tmpdir(), "cell-cleaner-"));
  const logged = [];
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1",
    port: 0,
    cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    r2Persist: kept,
    workers: [{
      name: "cleaner",
      modules: [{ type: "ESModule", path: "entry.mjs", contents: text(path.join(here, "entry.mjs")) }, ...modules(built), { type: "CompiledWasm", path: "index_bg.wasm", contents: readFileSync(path.join(built, "index_bg.wasm")) }],
      compatibilityDate: "2026-01-01",
      compatibilityFlags: ["nodejs_compat"],
      r2Buckets: ["BLOBS"],
    }],
  }));
  const base = String(await mf.ready);
  // a connection a request: one kept open is dropped by workerd now and then
  const ask = (at, { method = "GET", body } = {}) => new Promise((ok, no) => {
    const r = http.request(base + at, { method, agent: false, timeout: 60_000 }, (resp) => {
      const parts = [];
      resp.on("data", (d) => parts.push(d)).on("error", no).on("end", () => {
        const said = Buffer.concat(parts).toString();
        if (resp.statusCode >= 200 && resp.statusCode < 300) ok(said); else no(new Error(`${at}: ${resp.statusCode} ${said.slice(0, 500)}`));
      });
    });
    r.on("error", no).on("timeout", () => r.destroy(new Error(`${at}: no answer in 60 s`))).end(body);
  });
  return { ask, logged, stop: async () => { await mf.dispose(); rmSync(kept, { recursive: true, force: true }); } };
}

const [rust, blood, disks, word = ""] = process.argv.slice(2);
const sides = await Promise.all([started(rust), started(blood)]);
const headsOf = (disk) => JSON.parse(text(path.join(disks, disk, "heads.json")));
let [same, ran, computer, deepest] = [0, 0, 0, 0];
const prefixes = {};

// a disk put whole under a computer's id of its own: said again, the same
// one, unless it is asked for afresh
async function seeded({ disk, name = disk, unsummed = [], without = [], junk = [], flipped = [] }) {
  if (prefixes[name]) return prefixes[name];
  const id = (++computer).toString(16).padStart(24, "0");
  const files = disk ? under(path.join(disks, disk, "objects")).filter((f) => !without.includes(f)) : [];
  for (const { ask } of sides) {
    for (let at = 0; at < files.length; at += 4) {
      await Promise.all(files.slice(at, at + 4).map((f) => {
        const body = readFileSync(path.join(disks, disk, "objects", f));
        if (flipped.includes(f)) body[body.length >> 1] ^= 0x40;
        return ask(`seed/${encodeURIComponent(`disks/${id}/${f}`)}${unsummed.includes(f) ? "?unsummed" : ""}`, { method: "PUT", body });
      }));
    }
    if (junk.length) await ask("junk", { method: "POST", body: JSON.stringify({ prefix: `disks/${id}/`, names: junk }) });
  }
  return (prefixes[name] = id);
}

try {
  for (const { does, on, ...step } of steps(headsOf).filter((s) => s.does.includes(word))) {
    const id = on && (await seeded(on));
    const body = typeof step.body === "object" && id ? { computer: `computer:${id}`, ...step.body } : step.body;
    const read = await Promise.all(sides.map(async ({ ask, logged }) => {
      logged.length = 0;
      const { deepest: deep, ...said } = await ask("do", { method: "POST", body: JSON.stringify({ ...step, body }) }).then(JSON.parse, (e) => ({ broke: `${e.message}: ${e.cause?.message ?? ""}` }));
      deepest = Math.max(deepest, deep ?? 0);
      const holds = id ? JSON.parse(await ask(`holds?prefix=${encodeURIComponent(`disks/${id}/`)}`)) : {};
      return { ...said, logged: [...logged], holds };
    }));
    const [r, b] = read.map((x) => JSON.stringify(x));
    ran += 1;
    same += r === b;
    console.log(`${r === b ? "same" : "DIFFERS"}  ${does}: ${read[0].status ?? read[0].threw ?? read[0].broke} ${(read[0].body ?? "").slice(0, 230)}  (${(read[0].calls ?? []).length} calls)`);
    if (r !== b) {
      for (const part of Object.keys({ ...read[0], ...read[1] })) {
        const [of, to] = read.map((x) => JSON.stringify(x[part]) ?? "none");
        let at = 0;
        while (at < of.length && of[at] === to[at]) at += 1;
        if (of !== to) console.log(`    ${part}, from ${at}\n      Rust  ${of.slice(Math.max(0, at - 80), at + 220)}\n      Blood ${to.slice(Math.max(0, at - 80), at + 220)}`);
      }
    }
  }
} finally {
  await Promise.all(sides.map((s) => s.stop()));
}
console.log(`${same} of ${ran} the same${deepest ? `; its stack at its deepest ${deepest} bytes` : ""}`);
process.exit(same === ran && ran > 0 ? 0 : 1);
