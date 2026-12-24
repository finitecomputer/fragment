// The lists of calls the worlds are asked: the comparison harnesses' random
// ones (cell_registry/side, cell_sides/test) as the Rust answered them once,
// each with its clock, its random bytes and what its vendors answered; the
// Computer's scenarios; the cleaner's disks. Kept in a file a list, so every
// side and every later run is asked the same.
import { existsSync, readFileSync, writeFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { SRC, up } from "./side.mjs";
const SEED = 20261223;
const from = (at) => import(path.join(SRC, at));

// the calls timed alone: the routes asked most
const JOBS = {
  registry: { "/session": "whose a session is", "/check": "whose a key is", "/view": "a person's view", "/resolve": "a key resolved", "/lookup": "someone looked up", "/profiles": "names for a list", "/orgs/mine": "a person's orgs", "/orgs/view": "an org's page", "/invite": "a person invited to a fragment", "/invites/waiting": "the invites waiting", "/oauth/tokens": "an app's tokens", "/connection/account-pref": "a connection's choice" },
  // a page the operators open, and what they do there
  admin: ["GET /admin", "GET /api/admin/health", "GET /api/admin/orgs", "GET /api/admin/orgs/{org}", "GET /api/admin/people", "GET /api/admin/people/{person}", "GET /api/admin/trials", "GET /api/admin/log", "POST /api/admin/seats"],
  main: ["GET /api/identities/me", "GET /api/org", "GET /api/orgs/{org}/ledger", "GET /oauth/authorize", "POST /oauth/token", "POST /api/stripe/webhook", "POST /api/places/sign"],
};

/** What a random run of the Registry's calls, or of the pages', asks. */
const cell = async (which, rust, count) => {
  const { rows } = await from("cell_registry/side/calls.mjs"), { requests } = await from("cell_registry/side/requests.mjs");
  const { START } = await from("cell_registry/side/config.mjs"), { Vendors } = await from("cell_registry/side/vendors.mjs");
  const vendors = new Vendors(), side = await up(which, rust, rust, vendors), world = { now: START }, list = [], good = {};
  const both = [vendors, vendors]; // (the generators set two sides', and here is one)
  const gen = which === "registry" ? rows({ seed: SEED, world, vendors: both }) : requests({ seed: SEED, world, only: which === "admin" ? "admin" : undefined, vendors: both });
  let next = gen.next();
  for (let step = 1; !next.done && step <= count; step++) {
    const { as, once, held, ...call } = next.value, now = world.now, seed = (SEED * 1000003 + step) | 0;
    vendors.now = now;
    const got = await side.ask({ do: "record", call: { ...call, now, seed } });
    // the admin Worker is asked what the main one asked of it; the main one, what no object is asked alone
    const mine = which === "admin" ? got.admin && { ...got.admin, from: undefined, admin: true, now } : which === "main" ? !call.path && { ...call, now, seed, status: got.status, answers: got.answers, asks: got.asks } : { ...call, now, seed, status: got.status, answers: got.answers, asks: got.asks };
    if (mine) {
      const name = as ?? call.path, size = got.text?.length ?? 0;
      list.push(mine);
      if (mine.status === 200 && !(good[name]?.size > size)) good[name] = { call: mine, size };
    }
    next = gen.next(got);
  }
  // each of those routes' good call that said most; the Registry's, asked over what the list leaves, must answer still
  const jobs = {}, wanted = JOBS[which];
  if (which === "registry") {
    const now = list[list.length - 1].now + 1000;
    for (const [path, says] of Object.entries(wanted)) {
      let best = null;
      for (const c of list.filter((x) => x.path === path && x.status === 200).slice(-30)) {
        const again = { ...c, now }, ask = () => side.ask({ do: "record", call: again });
        const a = await ask(), b = await ask();
        if (a.status === 200 && b.status === 200 && !(best?.size > b.text.length)) best = { size: b.text.length, call: { ...again, answers: b.answers, asks: b.asks } };
      }
      if (best) jobs[says] = best.call;
    }
  } else for (const [name, { call }] of Object.entries(good)) if (!wanted || wanted.includes(name)) jobs[name] = call;
  await side.stop();
  return { list, jobs };
};

const sides = async (which, rust, count) => {
  const { dice } = await from("cell_sides/test/run.mjs"), { searchSteps } = await from("cell_sides/test/search.mjs"), { ledgerSteps } = await from("cell_sides/test/ledger.mjs");
  const side = await up(which, rust, rust), list = [];
  const step = async (one) => { const r = await side.ask({ do: "record", call: one }); list.push({ ...one, status: r.status }); return { answer: one.do === "call" ? { status: r.status, headers: {}, text: r.text } : null, held: { tables: {}, alarm: null }, told: [] }; };
  await (which === "ledger" ? ledgerSteps : searchSteps)(step, dice(SEED), count, 0.04);
  await side.stop();
  return { list, jobs: {} };
};

/** An index as the lab's: 40 sources of 25 passages of 60 words, each with its vector. */
const indexed = () => {
  const words = "bread rain river stone paper lamp garden window coffee market island winter signal copper meadow harbor violet engine pocket ladder".split(" ");
  const text = (i, n) => Array.from({ length: n }, (_, k) => words[(i * 7 + k * ((i % 5) + 1)) % words.length]).join(" ");
  let s = 7; const next = () => ((s = (s * 1103515245 + 12345) % 2147483648) / 2147483648) * 2 - 1;
  const D = 1024, space = { model: "@cf/baai/bge-m3", dimensions: D };
  const held = () => { const v = Array.from({ length: D }, next), size = Math.hypot(...v), q = v.map((x) => Math.max(-127, Math.min(127, Math.round((x / size) * 508)))), code = new Uint8Array(D / 8); q.forEach((x, i) => { if (x >= 0) code[i >> 3] |= 1 << (i & 7); }); return Buffer.concat([code, Buffer.from(Int8Array.from(q).buffer)]).toString("base64"); };
  const hash = (i) => i.toString(16).padStart(32, "0");
  const call = (path, body) => ({ do: "call", binding: "SEARCH_INDEX", name: "bench", path: `/index/${path}`, headers: HEADERS, body: JSON.stringify(body), status: 200 });
  const source = (i, r) => call("upsert", { source: `doc${i}.md`, revision: `r${r}`, replaces: null, title: `Document ${i}`, at: null, fields: {}, space, sections: Array.from({ length: 25 }, (_, k) => ({ id: `s${k}`, heading: null, context: [], at: null, location: null, chunks: [{ body: text(i * 25 + k + r, 60), hash: hash(i * 1000 + k + r * 100000), vector: held() }] })) });
  const asked = (i, mode) => call("search", { q: `${words[i % 20]} ${words[(i * 3 + 1) % 20]}`, limit: 8, mode, fields: {}, after: null, before: null, vector: mode === "lexical" ? null : Buffer.from(Float32Array.from({ length: D }, next).buffer).toString("base64"), space: mode === "lexical" ? null : space });
  return {
    before: Array.from({ length: 40 }, (_, i) => source(i, 0)),
    jobs: { "search by words": Array.from({ length: 20 }, (_, i) => asked(i, "lexical")), "search by meaning": Array.from({ length: 20 }, (_, i) => asked(i, "semantic")), "search by both": Array.from({ length: 20 }, (_, i) => asked(i, "hybrid")), "write a source of 25 passages": Array.from({ length: 24 }, (_, i) => source(i % 8, 1 + (i >> 3))), status: [call("status", {})] },
  };
};
let HEADERS;

const computer = async () => {
  const { RUNS } = await from("cell_computer/test/scenario.mjs");
  // (not those that wait more than they work, on a container that fails them, nor the tests' own levers)
  const of = Object.fromEntries(Object.entries(RUNS).filter(([k]) => !["cold", "faults", "levers", "moves"].includes(k)).map(([k, { vars, steps }]) => [k, { vars, steps: steps.map(({ does, ...s }) => JSON.stringify(s)) }]));
  const step = (run, does) => { const s = RUNS[run].steps.find((x) => x.does === does); if (!s) throw new Error(`no step ${does}`); const { does: _, ...more } = s; return more; };
  const C = (does) => step("credentials", does), S = (does) => step("saves", does);
  const { who } = C("made");
  return {
    runs: of,
    ready: { vars: RUNS.credentials.vars, steps: [C("made"), C("an agent assigned"), C("woken"), C("its guest's read"), { call: "tab", body: { open: true, used: true } }].map((s) => JSON.stringify(s)) },
    jobs: Object.fromEntries(Object.entries({
      "a token for its agent's call": C("a connection's token, again"),
      "an owner's own key": C("an owner's own key"),
      "its guest's read": { call: "guest", body: { simplex: false } },
      "its view, as the shell opens": S("read by a new isolate, its container running"),
      "read by its owner": S("read awake"),
      "a request to its port": { port: "http://port.test/page?a=1", method: "GET", headers: { "x-fragment-computer-port": "6080", "x-fragment-computer-signer": who, accept: "text/html" } },
      "a tab still open": { call: "tab", body: { open: true, used: true } },
      "its agent at work": { call: "worked", body: {} },
    }).map(([k, v]) => [k, JSON.stringify(v)])),
  };
};

const cleaner = async (rust, disks) => {
  const { steps } = await from("cell_cleaner/test/steps.mjs");
  const all = steps((disk) => JSON.parse(readFileSync(path.join(disks, disk, "heads.json"), "utf8"))), ids = {}, files = [];
  const id = (disk) => (ids[disk] ??= (Object.keys(ids).length + 1).toString(16).padStart(24, "0"));
  const under = (dir, at = "") => readdirSync(path.join(dir, at), { withFileTypes: true }).flatMap((f) => (f.isDirectory() ? under(dir, path.join(at, f.name)) : [path.join(at, f.name)]));
  const good = all.filter((s) => s.on && (typeof s.on === "string" || (!s.on.junk && !s.on.without && !s.on.unsummed && !s.on.flipped)) && !s.faults?.length && typeof s.body === "object").map((s) => { const disk = s.on.disk ?? s.on; return { does: s.does, path: s.path, disk, body: { computer: `computer:${id(disk)}`, ...s.body } }; });
  for (const disk of Object.keys(ids)) for (const f of under(path.join(disks, disk, "objects"))) files.push([`disks/${ids[disk]}/${f}`, path.join(disks, disk, "objects", f)]);
  return { good, files };
};

/** The list for `which`, made by the Rust's build once and kept in `dir`. */
export const recorded = async (which, rust, dir, disks) => {
  if (which === "cleaner") return cleaner(rust, disks);
  if (which === "computer") return computer();
  const file = path.join(dir, `recorded-${which}.json`);
  if (existsSync(file)) return JSON.parse(readFileSync(file, "utf8"));
  const made = WAYS[which] ? await WAYS[which](rust) : await cell(which, rust, 2000);
  writeFileSync(file, JSON.stringify(made));
  return made;
};
const WAYS = {
  main: (rust) => cell("main", rust, 1500), admin: (rust) => cell("admin", rust, 900), registry: (rust) => cell("registry", rust, 2500),
  ledger: (rust) => sides("ledger", rust, 1500),
  search_index: async (rust) => { const made = await sides("search_index", rust, 1500); HEADERS = made.list.find((s) => s.do === "call").headers; const { before, jobs } = indexed(); return { ...made, before, jobs }; },
};
