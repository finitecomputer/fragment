// One module's world (worlds/) with one side's build of it, up until killed:
//   MODULE=registry BUILD=… RUST=… node side.mjs   prints {port, pid} once ready
import path from "node:path";
import { cpSync, existsSync, readFileSync, readdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
export const HOME = import.meta.dirname;
/** The repo's blood/: this folder's parent there, a sibling where it was copied out. */
export const SRC = process.env.SRC ?? [path.join(HOME, ".."), path.join(HOME, "../blood")].find((p) => existsSync(path.join(p, "cell_registry")));
const text = (...at) => readFileSync(path.join(...at), "utf8");
const js = (as, ...at) => ({ type: "ESModule", path: as, contents: text(...at) });
const built = (as, dir) => readdirSync(dir).filter((f) => /\.(m?js|wasm)$/.test(f)).map((f) => (f.endsWith(".wasm") ? { type: "CompiledWasm", path: as + f, contents: readFileSync(path.join(dir, f)) } : js(as + f, dir, f)));
const objects = (names) => Object.fromEntries(Object.entries(names).map(([binding, className]) => [binding, { className, useSQLite: true }]));
const CELL = { REGISTRY: "Registry", FRAGMENT: "Fragment", PRINCIPAL: "Principal", LEDGER: "Ledger", VAULT: "Vault", MIGRATIONS: "Migrations", COMPUTER: "Computer" };

// each world: its modules (the one under test `mine`, the rest the Rust's), its objects and bindings
// the Computer's made-up world, its timers a hundred times faster still
const hurried = () => { const m = js("world.mjs", SRC, "cell_computer/test/world.mjs"), said = m.contents.replace("const SPEED = 200;", "const SPEED = 20000;"); if (said === m.contents) throw new Error("world.mjs: no SPEED"); return { ...m, contents: said }; };
export const WORLDS = {
  cell: async (which, mine, rust, vendors) => {
    const { bindings } = await import(path.join(SRC, "cell_registry/side/config.mjs"));
    return {
      modules: [js("entry.mjs", HOME, "worlds/cell.mjs"), js("shim.mjs", SRC, "cell_registry/side/shim.mjs"), ...built("cell/", rust), ...built("computer/", path.join(rust, "computer")),
        ...built("registry/", path.join(which === "registry" ? mine : rust, "registry")), ...built("main/", which === "main" ? mine : rust), ...built("admin/", path.join(which === "admin" ? mine : rust, "admin"))],
      compatibilityFlags: ["nodejs_compat", "enable_request_signal"], durableObjects: objects(CELL), r2Buckets: ["BLOBS", "STAGE"], bindings,
      outboundService: (request) => vendors ? vendors.answer(request) : new Response("nobody is there", { status: 500 }),
    };
  },
  sides: async (which, mine) => ({
    modules: [js("entry.mjs", HOME, "worlds/sides.mjs"), js("clock.mjs", SRC, "cell_sides/test/clock.mjs"),
      { type: "ESModule", path: "side.mjs", contents: 'export { LedgerCell } from "./main/index.js";\nexport { SearchIndexCell } from "./search-index/index.js";' }, ...built("main/", mine), ...built("search-index/", path.join(mine, "search-index"))],
    compatibilityFlags: ["nodejs_compat"], durableObjects: objects({ LEDGER: "Ledger", SEARCH_INDEX: "SearchIndex", PRINCIPAL: "Principal" }),
    bindings: { FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791", FRAGMENT_HOST_SUFFIX: "fragment.localhost", FRAGMENT_EGRESS_LOCAL: "allow", CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://127.0.0.1:9", FRAGMENT_DEPLOY_ID: "one", FRAGMENT_TEST_SECRET: "sides-sides-sides-sides-sides-sides", FRAGMENT_DEFAULT_PLAN: "seat", STRIPE_KEY: "sk_test_sides" },
  }),
  cleaner: async (which, mine) => ({ modules: [js("entry.mjs", HOME, "worlds/cleaner.mjs"), ...built("", path.join(mine, "cleaner"))], compatibilityFlags: ["nodejs_compat"] }),
  finite: async (which, mine) => ({
    modules: [js("entry.mjs", HOME, "worlds/finite.mjs"), { type: "ESModule", path: "finite-turns.json", contents: `export default ${text(HOME, "worlds/finite-turns.json")};` }, ...built("finite-agent/", path.join(mine, "finite-agent"))],
    compatibilityFlags: ["nodejs_compat", "enable_request_signal"], durableObjects: objects({ AGENT: "FiniteAgent" }), bindings: { ...(await import(path.join(SRC, "cell_registry/side/config.mjs"))).bindings, FRAGMENT_PLATFORM_AGENTS: "on" },
  }),
  computer: async (which, mine) => ({
    modules: [js("entry.mjs", HOME, "worlds/computer.mjs"), hurried(), ...built("", path.join(mine, "computer"))],
    compatibilityFlags: ["nodejs_compat", "enable_request_signal"], durableObjects: objects({ ...CELL, }), r2Buckets: ["BLOBS"], queueProducers: { METERS: "meters", DELIVERIES: "deliveries" },
  }),
};
export const WORLD = { registry: "cell", admin: "cell", main: "cell", search_index: "sides", ledger: "sides", cleaner: "cleaner", computer: "computer", finite_agent: "finite" };

/** Brings one up; `vendors` answers what a recording asks of the outside. */
export const up = async (which, build, rust, vendors) => {
  const { Miniflare, convertV4MiniflareOptions } = await import(`${process.env.NODE_MODULES}/miniflare/dist/src/index.js`);
  const kept = mkdtempSync(path.join(existsSync("/dev/shm") ? "/dev/shm" : tmpdir(), "bench-cell-")) /* no disk to wait for */, logged = [], { STATE, LEAVE } = process.env;
  if (STATE) cpSync(STATE, kept, { recursive: true }); // what another left (LEAVE): its objects are there already
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1", port: 0, cf: false, handleStructuredLogs: ({ message }) => { logged.push(message); if (logged.length > 200) logged.shift(); },
    resourcePersistencePath: kept, workers: [{ name: "cell", compatibilityDate: "2026-01-01", ...(await WORLDS[WORLD[which]](which, build, rust, vendors)) }],
  }));
  const base = String(await mf.ready).replace(/\/$/, "");
  const ask = async (body, at = "/") => { const r = await fetch(base + at, { method: "POST", body: typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body) }); const said = await r.text(); if (!r.ok) throw new Error(`${which}: ${r.status} ${said.slice(0, 1500)}\n${logged.slice(-5).join("\n")}`); return said ? JSON.parse(said) : null; };
  return { ask, base, logged, stop: async () => { await mf.dispose(); if (LEAVE) cpSync(kept, LEAVE, { recursive: true }); rmSync(kept, { recursive: true, force: true }); } };
};

if (process.argv[1] === import.meta.filename) {
  const side = await up(process.env.MODULE, process.env.BUILD, process.env.RUST);
  process.stdout.write(JSON.stringify({ base: side.base, pid: process.pid }) + "\n");
  let ending; const end = async () => { await (ending ??= side.stop()); process.exit(0); };
  process.on("SIGTERM", end); process.on("SIGINT", end); process.stdin.on("end", end).resume();
}
