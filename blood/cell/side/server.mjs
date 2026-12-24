// Starts the fakes and the cell, and answers a control port: see drive.mjs.
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync, appendFileSync } from "node:fs";
import { randomBytes } from "node:crypto";
import net from "node:net";
import path from "node:path";
const { W, RUST, BLOOD, NODE_MODULES, SIDE: side } = process.env, home = import.meta.dirname, here = path.join(W, side);
mkdirSync(here, { recursive: true });
const main = side === "rust" ? RUST : BLOOD;
// a module this side's build has not is the Rust's
const its = (m) => module(existsSync(path.join(main, m, "index.js")) ? path.join(main, m) : path.join(RUST, m), m);
const { Miniflare, convertV4MiniflareOptions } = await import(`${NODE_MODULES}/miniflare/dist/src/index.js`);
const free = () => new Promise((ok) => { const s = net.createServer(); s.listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => ok(port)); }); });
let port = await free(); while (port === 8790) port = await free();
const log = path.join(here, "worker.log"); writeFileSync(log, "");
mkdirSync(path.join(here, "assets"), { recursive: true });
const fakes = spawn(path.join(W, "fk/debug/fk"), [path.join(here, "assets")], { stdio: ["pipe", "pipe", "inherit"] });
const waiting = [];
createInterface({ input: fakes.stdout }).on("line", (l) => waiting.shift()?.(JSON.parse(l)));
const said = await new Promise((ok) => waiting.push(ok));
const ask = (c) => new Promise((ok) => { waiting.push(ok); fakes.stdin.write(JSON.stringify(c) + "\n"); });
const op = await ask({ do: "key" }); const MODELS = process.env.MODELS ?? "plain";
const kept = path.join(here, "state"); rmSync(kept, { recursive: true, force: true });
const secrets = { HOST_SECRET: "5e".repeat(32), CODESTORAGE_KEY: said.orgKey, WORKOS_CLIENT: "client_fragment_e2e", WORKOS_KEY: "sk_test_fragment_e2e", ...Object.fromEntries(Object.entries({ CHEAP: "openrouter", MEDIUM: "openrouter", FALLBACK: "tinfoil", VISION: "openrouter", PRIVATE_DEEP: "tinfoil", STANDARD_DEEP: "openrouter", TRANSCRIPTION: "ears" }).map(([k, v]) => [`MODEL_KEY_${k}`, `sk_${v}_e2e`])) };
const levers = "1e".repeat(24);
const module = (dir, as) => readdirSync(dir).filter((f) => /\.(m?js|wasm)$/.test(f) && statSync(path.join(dir, f)).isFile()).map((f) => f.endsWith(".wasm") ? { type: "CompiledWasm", path: `${as}/${f}`, contents: readFileSync(path.join(dir, f)) } : { type: "ESModule", path: `${as}/${f}`, contents: readFileSync(path.join(dir, f), "utf8") });
const CLASSES = { COMPUTER: "Computer", FRAGMENT: "Fragment", PRINCIPAL: "Principal", REGISTRY: "Registry", LEDGER: "Ledger", SEARCH_INDEX: "SearchIndex", VAULT: "Vault", MIGRATIONS: "Migrations", SIMPLEX_DOOR: "SimplexDoor", FINITE_AGENT: "FiniteAgent" };
const absent = async () => new Response(JSON.stringify({ error: "host_failed", message: "not in this build" }), { status: 503 });
const start = async () => {
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1", port, cf: false,
    handleStructuredLogs: ({ level, message }) => appendFileSync(log, `[${level}] ${message}\n`),
    durableObjectsPersist: path.join(kept, "do"), r2Persist: path.join(kept, "r2"), workflowsPersist: path.join(kept, "wf"),
    workers: [{
      name: "cell",
      modules: [{ type: "ESModule", path: "entry.mjs", contents: readFileSync(path.join(home, "entry.mjs"), "utf8") }, ...module(main, "main"), ...its("registry"), ...its("search-index"), ...its("finite-agent")],
      compatibilityDate: "2026-01-01",
      compatibilityFlags: ["nodejs_compat", "enable_request_signal"],
      durableObjects: Object.fromEntries(Object.entries(CLASSES).map(([b, className]) => [b, { className, useSQLite: true }])),
      workerLoaders: { LOADER: {} },
      workflows: { JOBS: { name: "fragment-jobs", className: "Job" } },
      r2Buckets: { BLOBS: "fragment-blobs", STAGE: "fragment-stage" },
      queueProducers: { DELIVERIES: { queueName: "fragment-deliveries" }, METERS: { queueName: "fragment-ledger" } },
      queueConsumers: { "fragment-deliveries": { maxBatchSize: 20, maxBatchTimeout: 0, maxRetries: 5, deadLetterQueue: "fragment-deliveries-dead" }, "fragment-deliveries-dead": { maxBatchTimeout: 1 }, "fragment-ledger": { maxBatchSize: 20, maxBatchTimeout: 1, maxRetries: 100 } },
      serviceBindings: {
        ADMIN: absent, CLEANER: absent,
        ASSETS: async (req) => { const f = path.join(here, "assets", path.basename(new URL(req.url).pathname)); return existsSync(f) ? new Response(readFileSync(f)) : new Response("none", { status: 404 }); },
      },
      bindings: {
        __SECRETS: secrets,
        CODESTORAGE_ORG: "fragment-e2e", CODESTORAGE_API_URL: said.codestorage, FRAGMENT_PLATFORM_URL: `http://127.0.0.1:${port}`, FRAGMENT_HOST_SUFFIX: "fragment.localhost",
        FRAGMENT_POLL_INTERVAL_S: "5", FRAGMENT_JOB_RETRY_DELAY_S: "1", FRAGMENT_DEPLOYED_AT: String(Math.floor(Date.now() / 1000)), FRAGMENT_DEPLOY_ID: "hand-1",
        FRAGMENT_EGRESS_LOCAL: "allow", FRAGMENT_DEFAULT_PLAN: "seat", FRAGMENT_AI_URL: said.ai, WORKOS_API_URL: said.workos, FRAGMENT_TEST_SECRET: levers, FRAGMENT_DELIVERY_RETRY_S: "1", FRAGMENT_DOORS: "off", ...(process.env.AGENTS ? { FRAGMENT_PLATFORM_AGENTS: "on" } : {}), FRAGMENT_COMPUTER_SNAPSHOTS: "off", FRAGMENT_COMPUTER_IMAGE: "stub", FRAGMENT_OPERATORS: op.pubkey, FRAGMENT_MODELS: JSON.stringify(said[MODELS + "Models"]),
      },
    }],
  }));
  await mf.ready;
  return mf;
};
let mf = await start();
const ctl = createServer(async (req, res) => {
  let body = ""; for await (const c of req) body += c;
  const c = JSON.parse(body);
  let answer = null;
  try {
    if (c.do === "restart") { await mf.dispose(); mf = await start(); answer = "restarted"; } else answer = await ask(c);
    res.end(JSON.stringify(answer));
  } catch (e) { res.statusCode = 500; res.end(JSON.stringify(String(e))); }
});
ctl.listen(0, "127.0.0.1", () => writeFileSync(path.join(here, "run.json"), JSON.stringify({ pid: process.pid, base: `http://127.0.0.1:${port}`, port, ctl: `http://127.0.0.1:${ctl.address().port}`, levers, op, models: MODELS, ai: said.ai, push: said.push, codestorage: said.codestorage })));
const end = async () => { rmSync(path.join(here, "run.json"), { force: true }); fakes.kill(); await mf.dispose(); process.exit(0); };
process.on("SIGTERM", end); process.on("SIGINT", end);
