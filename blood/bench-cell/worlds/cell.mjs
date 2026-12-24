// The Registry, the admin Worker or the main Worker of one build, asked a
// recorded list of calls (../recorded.mjs) in one isolate, with the harness's
// clock and random bytes. What the vendors and the other objects answered is
// in the record too: so nothing leaves the isolate, and what is timed is that
// module alone, not the Rust's beside it. (While recording, all are the Rust's.)
import { world } from "./shim.mjs";
import { DurableObject } from "cloudflare:workers";
import * as rs from "./cell/index.js";
import * as computer from "./computer/index.js";
import * as registry from "./registry/index.js";
import main from "./main/index.js";
import admin from "./admin/index.js";

const Fetcher = class Fetcher {
  constructor(value, go) { this.value = value; this.go = go; }
  async get() { return this.value; }
  async fetch(input, init) { return this.go(new Request(input, init)); }
};
const started = (made, request, env, ctx) => (typeof made === "function" ? new made(ctx, env).fetch(request) : made.fetch(request, env, ctx));
const quiet = (waits, ctx) => ({ waitUntil: (p) => waits.push(Promise.resolve(p).catch(() => {})), passThroughOnException() {}, props: {}, exports: ctx?.exports });
const files = new Fetcher(null, (request) => new Response(`the file ${new URL(request.url).pathname}`));
const kept = new Map();
const bound = (env) => {
  if (kept.has(env)) return kept.get(env);
  const secrets = Object.fromEntries(Object.entries(env.SECRETS ?? {}).map(([k, v]) => [k, new Fetcher(v)]));
  const own = { ...env, ...secrets, ASSETS: files };
  for (const [k, v] of Object.entries(env)) if (typeof v?.idFromName === "function") own[k] = new DurableObjectNamespace(k, v);
  own.ADMIN = new Fetcher(null, async (request) => {
    if (!step.record) return answered(take("ADMIN", new URL(request.url).pathname));
    // what the admin Worker was asked, to ask it so again; and what it asked
    world.seed ^= 0x5bd1e995;
    const mine = { url: request.url, method: request.method, headers: Object.fromEntries(request.headers), body: request.method === "GET" ? null : await request.clone().text(), seed: world.seed, from: [step.asks.length, step.answers.length] };
    const resp = await started(admin, request, own, quiet([])), said = [resp.status, [...resp.headers], await resp.text()];
    step.admin = { ...mine, status: resp.status, asks: step.asks.slice(mine.from[0]), answers: step.answers.slice(mine.from[1]) };
    step.asks.push(["ADMIN", new URL(request.url).pathname, ...said]);
    return answered(said);
  });
  kept.set(env, own);
  return own;
};

// what is asked of others: of them while recording, of the record after
let step = null, missed = 0;
const ever = new Map(); // where → an answer it gave
const answered = ([status, headers, text]) => new Response([101, 204, 205, 304].includes(status) ? null : text, { status, headers });
const take = (binding, path) => {
  const { asks } = step, at = asks.findIndex((a, i) => !step.used.has(i) && a[0] === binding && a[1] === path);
  // (work an object does after its answer may fall in the next call's: what was once answered there)
  if (at < 0) { const other = ever.get(`${binding} ${path}`); if (!other) missed += 1; return other ?? [500, [], "{}"]; }
  step.used.add(at);
  return asks[at].slice(2);
};
// workers-rs takes a binding for a namespace by its class's name
class DurableObjectNamespace {
  constructor(binding, real) { this.binding = binding; this.real = real; }
  idFromName(name) { return this.real.idFromName(name); }
  idFromString(id) { return this.real.idFromString(id); }
  newUniqueId(o) { return this.real.newUniqueId(o); }
  get(id) { return this.stub(id, () => this.real.get(id)); }
  getByName(name) { return this.stub(this.real.idFromName(name), () => this.real.getByName(name)); }
  stub(id, real) {
    const { binding } = this;
    return { id, name: id.name, fetch: async (input, init) => {
      const request = new Request(input, init), { pathname } = new URL(request.url);
      if (!step.record) return answered(take(binding, pathname));
      const resp = await real().fetch(request), said = [resp.status, [...resp.headers], await resp.text()];
      step.asks.push([binding, pathname, ...said]);
      return answered(said);
    } };
  }
}
const real = globalThis.fetch.bind(globalThis);
globalThis.fetch = async (input, init) => {
  if (step?.record) {
    const said = await real(input, init), text = await said.text();
    step.answers.push([said.status, said.headers.get("content-type") ?? "", text]);
    return new Response(said.status === 204 ? null : text, { status: said.status, headers: { "content-type": said.headers.get("content-type") ?? "" } });
  }
  const next = step?.answers?.[step.at++];
  if (!next) { missed += 1; return new Response("{}", { status: 500 }); }
  return new Response(next[0] === 204 ? null : next[2], { status: next[0], headers: { "content-type": next[1] } });
};

// every object this pass has woken, to wipe at its end
const woken = new Set();
const around = (binding, make) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      woken.add(`${binding} ${ctx.id}`);
      this.cell = make(ctx, bound(env));
    }
    fetch(request) { return this.cell.fetch(request); }
    // the recorded clock is years on, so none rings of itself
    alarm(info) { return this.cell.alarm(info); }
    async rung() { await this.ctx.storage.deleteAlarm(); await this.cell.alarm({ retryCount: 0, isRetry: false }); }
    async held() {
      const { sql } = this.ctx.storage, tables = {};
      for (const { name } of sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '\\_cf%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name").toArray()) {
        const rows = sql.exec(`SELECT * FROM "${name}"`).toArray().map((r) => JSON.stringify(r, (_, v) => (v instanceof ArrayBuffer ? [...new Uint8Array(v)] : v)));
        if (rows.length) tables[name] = rows.sort();
      }
      return { tables, alarm: await this.ctx.storage.getAlarm() };
    }
    // a person's invites are counted a day, 50 at most, and a job's day is one
    async newDay() { this.ctx.storage.sql.exec("DELETE FROM invite_mails"); }
    async wiped() { await this.ctx.storage.deleteAlarm(); await this.ctx.storage.deleteAll(); this.ctx.abort("wiped"); }
  };
export class Registry extends around("REGISTRY", (ctx, env) => new registry.RegistryCell(ctx, env)) {}
export class Fragment extends around("FRAGMENT", (ctx, env) => new rs.FragmentCell(ctx, env)) {}
export class Principal extends around("PRINCIPAL", (ctx, env) => new rs.PrincipalCell(ctx, env)) {}
export class Ledger extends around("LEDGER", (ctx, env) => new rs.LedgerCell(ctx, env)) {}
export class Vault extends around("VAULT", (ctx, env) => new rs.VaultCell(ctx, env)) {}
export class Migrations extends around("MIGRATIONS", (ctx, env) => new rs.MigrationsCell(ctx, env)) {}
export class Computer extends around("COMPUTER", (ctx, env) => new computer.ComputerCell(ctx, env)) {}

const wipe = async (env) => {
  for (const at of woken) { const [binding, id] = at.split(" "); await env[binding].get(env[binding].idFromString(id)).wiped().catch(() => {}); }
  woken.clear();
};
const JSONS = { "content-type": "application/json" };
/** One call, its answer read to its end and its background work done. */
const called = async (c, env, ctx) => {
  Object.assign(world, { now: c.now, drawn: 0 });
  if (c.seed !== undefined) world.seed = c.seed;
  step = { answers: c.answers ?? [], at: 0, asks: c.asks ?? [], used: new Set(), record: c.record };
  const registry = env.REGISTRY.getByName("registry"), waits = [];
  try {
    if (c.wake) { await registry.rung(); return { status: 0, text: "" }; }
    const resp = c.path
      ? await (c.at ? env[c.at[0]].getByName(c.at[1]) : registry).fetch("https://object.internal" + c.path, { method: "POST", headers: { ...JSONS, "x-fragment-release": env.FRAGMENT_DEPLOY_ID }, body: typeof c.body === "string" ? c.body : JSON.stringify(c.body) })
      : await started(c.admin ? admin : main, new Request(c.url, { method: c.method, headers: c.headers, body: c.body ?? undefined, redirect: "manual" }), bound(env), quiet(waits, ctx));
    const text = await resp.text();
    await Promise.all(waits);
    return { status: resp.status, headers: c.record ? [...resp.headers].map((h) => h.join(": ")) : undefined, text };
  } catch (e) {
    return { status: -1, threw: String(e?.message ?? e) };
  }
};

let list = [], jobs = {};
export default {
  async fetch(request, env, ctx) {
    const asked = await request.json();
    if (asked.do === "record") {
      const answer = await called({ ...asked.call, record: true, answers: [], asks: [] }, env, ctx);
      return Response.json({ ...answer, answers: step.answers, asks: step.asks, admin: step.admin, drawn: world.drawn, registry: String(env.REGISTRY.idFromName("registry")), held: await env.REGISTRY.getByName("registry").held() });
    }
    if (asked.do === "take") { ({ list, jobs } = asked); for (const c of list) for (const [binding, path, ...said] of c.asks ?? []) if (!ever.has(`${binding} ${path}`)) ever.set(`${binding} ${path}`, said); return Response.json(list.length); }
    // a pass: every call of the list, over objects made anew
    if (asked.do === "mix") {
      let bad = 0; missed = 0;
      const other = [];
      for (let n = 0; n < asked.n; n++) {
        await wipe(env);
        for (const c of list) { const r = await called(c, env, ctx); if (r.status !== c.status) { bad += 1; if (other.length < 5) other.push([c.path ?? c.url, c.status, r.status, (r.text ?? r.threw).slice(0, 200)]); } }
      }
      return Response.json({ bad, missed, other });
    }
    // one call again and again, over what the last pass left
    const c = jobs[asked.do];
    let bad = 0, said = null;
    for (let n = 0; n < asked.n; n++) {
      if (n % 40 === 0 && c.path === "/invite") await env.REGISTRY.getByName("registry").newDay();
      const r = await called({ ...c, seed: undefined }, env, ctx); if (r.status !== c.status) { bad += 1; said ??= [r.status, (r.text ?? r.threw).slice(0, 300)]; }
    }
    return Response.json({ bad, other: said });
  },
};
