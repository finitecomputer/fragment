// Runs scenario.mjs against one build of the Computer's module in the repo's
// pinned workerd: node run.mjs BUILT OUT.json [RUN]
// (NODE_MODULES names the repo's node_modules; RUN is one of scenario.mjs's).
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const text = (file) => readFileSync(file, "utf8");
const CLASSES = { COMPUTER: "Computer", FRAGMENT: "Fragment", PRINCIPAL: "Principal", LEDGER: "Ledger", VAULT: "Vault", MIGRATIONS: "Migrations", REGISTRY: "Registry", DRIVER: "Driver" };

export async function run(built, steps, vars) {
  const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
  const kept = mkdtempSync(path.join(tmpdir(), "cell-computer-"));
  const logged = [];
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1",
    port: 0,
    cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    durableObjectsPersist: kept,
    workers: [{
      name: "cell",
      modules: [
        ...["entry.mjs", "world.mjs"].map((f) => ({ type: "ESModule", path: f, contents: text(path.join(here, f)) })),
        ...readdirSync(built).filter((f) => /\.m?js$/.test(f)).map((f) => ({ type: "ESModule", path: f, contents: text(path.join(built, f)) })),
        { type: "CompiledWasm", path: "index_bg.wasm", contents: readFileSync(path.join(built, "index_bg.wasm")) },
      ],
      compatibilityDate: "2026-01-01",
      compatibilityFlags: ["nodejs_compat", "enable_request_signal"],
      durableObjects: Object.fromEntries(Object.entries(CLASSES).map(([binding, className]) => [binding, { className, useSQLite: true }])),
      r2Buckets: ["BLOBS"],
      queueProducers: { METERS: "meters", DELIVERIES: "deliveries" },
      bindings: vars,
    }],
  }));
  const out = [];
  try {
    const base = String(await mf.ready);
    for (const { does, ...step } of steps) {
      const said = await fetch(base, { method: "POST", body: JSON.stringify(step), signal: AbortSignal.timeout(20_000) }).then((r) => r.text(), (e) => `no answer: ${e.message}`);
      if (process.env.SHOW_TIMES) console.error(`${Math.round(performance.now())} ${does}`);
      let read;
      try { read = JSON.parse(said); } catch { read = { broke: said.slice(0, 2000) }; }
      out.push({ does, ...read });
      if (read.broke) {
        // what it had done when it stopped answering
        out.push({ does: "(peeked)", ...(await fetch(`${base}peek`, { signal: AbortSignal.timeout(5000) }).then((r) => r.json(), (e) => ({ broke: e.message }))) });
        break;
      }
    }
    if (process.env.SHOW_STACK) console.error(await fetch(`${base}stats`).then((r) => r.text()));
  } finally {
    await mf.dispose();
    rmSync(kept, { recursive: true, force: true });
  }
  return { steps: out, logged };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { RUNS } = await import("./scenario.mjs");
  const { steps: asked, vars } = RUNS[process.argv[4] ?? "saves"];
  const { steps, logged } = await run(process.argv[2], asked, vars);
  writeFileSync(process.argv[3], JSON.stringify(steps, null, 1));
  if (process.env.SHOW_LOG) console.error(logged.join("\n").slice(0, 6000));
}
