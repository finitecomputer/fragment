// Runs the health build in the repo's pinned workerd, through its miniflare,
// on a free port, against the Rust's own schema lock. `test.sh` builds it and
// calls this.
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { after, before, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const built = process.env.WORKER_OUT;
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
const lock = readFileSync(path.join(here, "..", "..", "..", "crates", "core", "migrations", "schema.lock"), "utf8").split("\n");

const text = (file) => readFileSync(file, "utf8");
// the health build's one module, or the whole cell's (into_build.py's), whose
// Registry, Computer and search index are modules of their own
const PARTS = { registry: "RegistryCell", computer: "ComputerCell", "search-index": "SearchIndexCell" };
const modules = () => {
  const of = (dir, as) => readdirSync(dir).filter((f) => /\.(m?js|wasm)$/.test(f)).map((f) => (f.endsWith(".wasm") ? { type: "CompiledWasm", path: `${as}${f}`, contents: readFileSync(path.join(dir, f)) } : { type: "ESModule", path: `${as}${f}`, contents: text(path.join(dir, f)) }));
  if (!existsSync(path.join(built, "registry"))) return of(built, "");
  const index = ['export { default } from "./main/index.js";', 'export * from "./main/index.js";', ...Object.entries(PARTS).map(([at, cell]) => `export { ${cell} } from "./${at}/index.js";`)].join("\n");
  return [{ type: "ESModule", path: "index.js", contents: index }, ...of(built, "main/"), ...Object.keys(PARTS).flatMap((at) => of(path.join(built, at), `${at}/`))];
};
const CLASSES = {
  Registry: ["REGISTRY", "registry"],
  Principal: ["PRINCIPAL", "__probe"],
  Ledger: ["LEDGER", "__probe"],
  Fragment: ["FRAGMENT", "__probe"],
  Computer: ["COMPUTER", "__probe"],
  SearchIndex: ["SEARCH_INDEX", "__probe"],
  Vault: ["VAULT", "__probe"],
  Migrations: ["MIGRATIONS", "migrations"],
};
const kept = mkdtempSync(path.join(tmpdir(), "cell-health-"));
const logged = [];
let mf;
let base;

const start = async (deploy) => {
  mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1",
    port: 0,
    cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    durableObjectsPersist: kept,
    workers: [{
      name: "cell",
      modules: [
        { type: "ESModule", path: "entry.mjs", contents: text(path.join(here, "entry.mjs")) },
        ...modules(),
      ],
      // the cell's (cell/wrangler.jsonc), and what lets a request's end be heard
      compatibilityDate: "2026-01-01",
      compatibilityFlags: ["nodejs_compat"],
      durableObjects: Object.fromEntries(Object.entries(CLASSES).map(([className, [binding]]) => [binding, { className, useSQLite: true }])),
      // the dev stack's (crates/devstack), as far as a health route reads them
      bindings: {
        FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791",
        FRAGMENT_HOST_SUFFIX: "fragment.localhost",
        FRAGMENT_EGRESS_LOCAL: "allow",
        CODESTORAGE_ORG: "dev",
        CODESTORAGE_API_URL: "http://127.0.0.1:9",
        FRAGMENT_DEPLOY_ID: deploy,
      },
    }],
  }));
  base = String(await mf.ready).replace(/\/$/, "");
};

before(() => start("one"));
after(async () => {
  await mf?.dispose();
  rmSync(kept, { recursive: true, force: true });
  if (process.env.SHOW_LOG) console.error(logged.join("\n"));
});

const get = async (url, init) => {
  const resp = await fetch(base + url, init);
  return { status: resp.status, headers: resp.headers, text: await resp.text() };
};
const probe = (cls, headers) => {
  const [binding, name] = CLASSES[cls];
  return get(`/__object?binding=${binding}&name=${name}&path=/__probe`, { headers });
};

const objects = async (release) => {
  const said = await get("/healthz/objects");
  assert.match(said.text, /^\{/);
  const body = JSON.parse(said.text);
  assert.equal(body.release, release);
  // two of the ten are not in this build
  assert.equal(said.status, 503);
  for (const cls of Object.keys(CLASSES)) assert.deepEqual(body.objects[cls], { release }, cls);
  for (const cls of ["SimplexDoor", "FiniteAgent"]) assert.match(body.objects[cls].error, /SIMPLEX_DOOR|FINITE_AGENT/, cls);
  assert.equal(Object.keys(body.objects).length, 10);
};

test("the cell answers its health", async () => {
  const said = await get("/healthz");
  assert.deepEqual([said.status, said.text], [200, "ok"]);
});

test("every object answers a deploy's probe with its schema ready", () => objects("one"));

for (const [cls, [binding, name]] of Object.entries(CLASSES)) {
  test(`${cls} holds what the Rust's schema lock names`, async () => {
    const held = JSON.parse((await get(`/__held?binding=${binding}&name=${name}`)).text);
    assert.deepEqual(
      held.steps.map((s) => `step ${cls} ${s.version} ${s.name} ${s.sha}`),
      lock.filter((l) => l.startsWith(`step ${cls} `)),
    );
    const theirs = lock.filter((l) => new RegExp(`^${cls} (table|index|trigger) `).test(l)).sort();
    // but the runner's own table, SQLite's, and those a search table keeps
    const words = held.objects.filter((o) => o.sql.startsWith("CREATE VIRTUAL")).map((o) => o.name);
    const ours = held.objects
      .filter((o) => !/^(_|sqlite_)/.test(o.name) && !words.some((w) => o.name.startsWith(`${w}_`) && o.sql.startsWith("CREATE TABLE '")))
      .map((o) => `${cls} ${o.type} ${o.name}: ${o.sql.trim().split(/\s+/).join(" ")}`)
      .sort();
    assert.ok(theirs.length > 0);
    assert.deepEqual(ours, theirs);
  });
}

test("an object refuses a call of another release, and says its own", async () => {
  const said = await probe("Fragment", { "x-fragment-release": "two", "x-fragment-probe": "1" });
  assert.equal(said.headers.get("x-fragment-release-refused"), "one", said.text);
  assert.equal(said.status, 503);
  assert.equal(JSON.parse(said.text).error, "deploying");
});

test("an object of this release answers its probe, and a call of no release's", async () => {
  const said = await get("/__object?binding=LEDGER&name=other&path=/__probe", { headers: { "x-fragment-release": "one", "x-fragment-probe": "1" } });
  assert.deepEqual([said.status, JSON.parse(said.text)], [200, { ready: true }]);
});

test("an object that newer code migrated refuses every call, and says why", async () => {
  await get("/__newer?binding=LEDGER&name=newer");
  await new Promise((r) => setTimeout(r, 200));
  const said = await get("/__object?binding=LEDGER&name=newer&path=/__probe", { headers: { "x-fragment-release": "one", "x-fragment-probe": "1" } });
  const known = lock.filter((l) => l.startsWith("step Ledger ")).length;
  const { error, message } = JSON.parse(said.text);
  assert.deepEqual([said.status, error], [500, "schema_refused"]);
  assert.match(message, new RegExp(`: this Ledger holds schema version ${known + 1}, newer than this code's ${known}: newer code migrated it`), said.text);
});

test("the next release starts on what the last one kept", async () => {
  await mf.dispose();
  logged.length = 0;
  await start("two");
  await objects("two");
  const held = JSON.parse((await get("/__held?binding=FRAGMENT&name=__probe")).text);
  assert.ok(held.steps.length > 1);
  // each was current: none made or migrated again
  assert.deepEqual(logged.filter((l) => l.includes('"schema"')), []);
});
