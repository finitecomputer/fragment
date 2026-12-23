// Runs a template's JavaScript app and its Blood port side by side in the
// repo's pinned workerd, behind the cell's own platform.mjs, and compares
// what they answer, publish and store.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";
import { refusal } from "./schema.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
export const repo = process.env.FRAGMENT_REPO ?? path.resolve(here, "../../../..");
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
const text = (p) => readFileSync(p, "utf8");
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const common = () => ({
  "main.js": { js: text(path.join(here, "main.js")) },
  "clock.js": { js: text(path.join(here, "clock.js")) },
  "platform.js": { js: text(path.join(repo, "cell/platform.mjs")) },
  "limits.js": { js: text(path.join(here, "limits.js")) },
});

/** A template's folder, or one named whole. */
const homeOf = (template) => (path.isAbsolute(template) ? template : path.join(repo, "templates", template));

/** The JavaScript app's modules, as the cell loads them. */
export function javascript(template) {
  const dir = homeOf(template);
  const lib = path.join(dir, "applib");
  const libs = existsSync(lib) ? readdirSync(lib).filter((f) => /\.m?js$/.test(f)) : [];
  return { ...common(), "app.js": { js: text(path.join(dir, "app.mjs")) }, ...Object.fromEntries(libs.map((f) => [`applib/${f}`, { js: text(path.join(lib, f)) }])) };
}

/** The Blood app's. */
export function blood(wasm) {
  return { ...common(), "app.js": { js: text(path.resolve(here, "../../js/app.mjs")) }, "app.wasm": { wasm: readFileSync(wasm).toString("base64") } };
}

export async function lab() {
  const logged = [];
  const mf = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1",
    port: 0,
    cf: false,
    handleStructuredLogs: ({ message }) => logged.push(message),
    name: "lab",
    modules: [{ type: "ESModule", path: "worker.mjs", contents: text(path.join(here, "worker.mjs")) }],
    compatibilityDate: "2026-01-01",
    compatibilityFlags: ["nodejs_compat"],
    durableObjects: { ROOM: { className: "Room", useSQLite: true } },
    workerLoaders: { LOADER: {} },
  }));
  const base = String(await mf.ready).replace(/\/$/, "");
  const post = async (where, body) => {
    const r = await fetch(`${base}${where}`, { method: "POST", body: JSON.stringify(body) });
    if (!r.ok) throw new Error(`${where}: ${r.status} ${await r.text()} ${logged.join("\n")}`);
    return r;
  };
  return {
    base,
    logged,
    put: (app, sides) => post("/put", { app, ...sides }),
    raw: async (room, body) => (await post(`/call?room=${encodeURIComponent(room)}`, body)).json(),
    world: (room, w) => post(`/world?room=${encodeURIComponent(room)}`, w),
    worldOf: async (room) => (await fetch(`${base}/worlds?room=${encodeURIComponent(room)}`)).json(),
    stop: () => mf.dispose(),
    wait,
  };
}

const sha = (s) => createHash("sha256").update(s).digest("hex");
/** Half a character: the supervisor's JSON reader refuses it. */
const HALF = /(?<!\\)(?:\\\\)*\\ud[89a-f]/;
const LEDGER_MS = 7 * 24 * 3600 * 1000;

/** `v`, half a character as U+FFFD: what the Blood app has of a character cut in two. */
export const whole = (v) => JSON.parse(JSON.stringify(v), (_, x) => (typeof x === "string" ? x.toWellFormed() : x));

/** One fragment, both its apps, called alike. */
export class Pair {
  #run = 0;
  #n = 0;
  constructor(lab, app, room, manifest) {
    Object.assign(this, { lab, app, room, manifest });
    this.at = 1_790_000_000_000;
    // how long each call takes
    this.tick = 1000;
    this.records = { js: [], blood: [] };
    this.compared = 0;
  }

  async both(body, how = "same") {
    const seed = ++this.#n;
    const [js, blood] = await Promise.all(["js", "blood"].map((side) => this.lab.raw(this.room, { app: this.app, side, at: this.at, seed, ...(typeof body === "function" ? body(side) : body) })));
    this.compared += 1;
    if (how === "same") {
      const what = JSON.stringify(typeof body === "function" ? body("js") : body).slice(0, 600);
      assert.deepEqual(blood, js, what);
      // its names in the same order too: these are the bytes that travel and are kept
      assert.equal(JSON.stringify(blood), JSON.stringify(js), what);
    }
    return { js, blood };
  }

  meta(who, extra) {
    return { principal: "npub1owner", agent: null, role: "owner", channels: Object.keys(this.manifest.channels ?? {}), ...who, ...extra };
  }

  /** A mutation or a query, on both; the answer they share. */
  async op(name, input = {}, who = {}, { id = `t:${this.#n}` } = {}) {
    const decl = this.manifest.operations[name];
    const inputText = JSON.stringify(input);
    // refused by the supervisor, before any app sees it
    const no = HALF.test(inputText) ? "not JSON the platform reads" : refusal(decl.input, JSON.parse(inputText));
    if (no) return { error: no };
    const body = decl.kind === "mutation"
      ? { method: "__mutate", args: [id, name, sha(`${name}\n${inputText}`), inputText, this.meta(who, decl.ephemeral ? { ephemeral: true } : { run: ++this.#run, ledgerMs: LEDGER_MS })] }
      : { method: "__query", args: [name, inputText, this.meta(who)] };
    const { js } = await this.both(body);
    this.at += this.tick;
    if (js.threw) return js;
    return JSON.parse(js.ok);
  }

  /**
   * A job on both, step by step as a Workflow takes it: `steps(kind, args)`
   * answers a step ({value} or {error}); a `call` of this fragment's own
   * operation is run here.
   */
  async job(name, input, who = {}, steps = () => ({ value: null })) {
    const no = refusal(this.manifest.operations[name].input, input);
    if (no) return { error: no };
    const results = [];
    const meta = this.meta(who, { run: ++this.#run, attempt: 1, via: "call", fragment: "it--1234", door: null, inbox: null, ...who });
    for (let i = 0; i < 300; i++) {
      const { js } = await this.both({ method: "__job", args: [name, input, meta, results] });
      if (js.threw || !js.ok.next) return { ...js, steps: results };
      const { kind, args } = js.ok.next;
      let answer;
      if (kind === "call") {
        answer = await this.step(args, `job:${meta.run}:${i}`);
      } else {
        answer = await steps(kind, args, i);
      }
      results.push({ kind, ...answer });
    }
    throw new Error("a job without an end");
  }

  /** A job's call of an operation of its own fragment, as the platform runs it. */
  async step({ op, input }, id) {
    if (this.manifest.operations[op]?.kind === "job") return { value: { run: 1, status: "running" } };
    const out = await this.op(op, input, { principal: "npub1self", role: "owner" }, { id });
    if (out.threw) return { error: out.threw.replace(/^\w*Error: /, "") };
    return out.error ? { error: out.error } : { value: out.result };
  }

  /** Both databases, whole: every table's and index's statement and rows. */
  async rows() {
    const { js, blood } = await this.both({ method: "__rows" }, "either");
    assert.deepEqual(JSON.parse(blood.ok), JSON.parse(js.ok), "the databases");
    assert.equal(blood.ok, js.ok, "the databases' text");
    return JSON.parse(js.ok);
  }

  /** From here on each app goes on with the database the other has kept so far. */
  async swap() {
    await this.lab.raw(this.room, { swap: true });
  }

  async route(url, init) {
    return (await this.both({ method: "fetch", url, init })).js.ok;
  }

  async worlds(world) {
    await Promise.all(["js", "blood"].map((side) => this.lab.world(`${this.room}:${side}`, structuredClone(world))));
  }

  async asked() {
    const [js, blood] = await Promise.all(["js", "blood"].map((side) => this.lab.worldOf(`${this.room}:${side}`)));
    assert.deepEqual(whole(blood), whole(js), "what the capabilities were asked");
    return js;
  }
}

export const manifestOf = (template) => JSON.parse(text(path.join(homeOf(template), "fragment.json")));
