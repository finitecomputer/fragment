// The cell's Worker for pages.mjs: the Rust cell's own objects and Registry,
// behind the main module under test (./main/index.js, Rust's or Blood's).
// Its fetch takes the driver's calls and makes each a request of the main
// module's, or of the Registry itself (`path`, to set things up).
import { world } from "./shim.mjs";
import { DurableObject } from "cloudflare:workers";
import * as rs from "./cell/index.js";
import * as computer from "./computer/index.js";
import * as registry from "./registry/index.js";
import main, * as under from "./main/index.js";

const Fetcher = class Fetcher {
  constructor(value) { this.value = value; }
  async get() { return this.value; }
};
const bound = (env) => ({ ...env, ...Object.fromEntries(Object.entries(env.SECRETS ?? {}).map(([k, v]) => [k, new Fetcher(v)])) });
const around = (make) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      this.cell = make(ctx, bound(env));
    }
    fetch(request) { return this.cell.fetch(request); }
    alarm(info) { return this.cell.alarm(info); }
    async held() {
      const { sql } = this.ctx.storage;
      const names = sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '\\_cf%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name").toArray().map((r) => r.name);
      const tables = {};
      for (const name of names) {
        const rows = sql.exec(`SELECT * FROM "${name}"`).toArray().map((r) => JSON.stringify(r, (_, v) => (v instanceof ArrayBuffer ? [...new Uint8Array(v)] : v)));
        if (rows.length) tables[name] = rows.sort();
      }
      return { tables, alarm: await this.ctx.storage.getAlarm() };
    }
  };
export class Registry extends around((ctx, env) => new registry.RegistryCell(ctx, env)) {}
export class Fragment extends around((ctx, env) => new rs.FragmentCell(ctx, env)) {}
export class Principal extends around((ctx, env) => new rs.PrincipalCell(ctx, env)) {}
export class Ledger extends around((ctx, env) => new rs.LedgerCell(ctx, env)) {}
export class Vault extends around((ctx, env) => new rs.VaultCell(ctx, env)) {}
export class Migrations extends around((ctx, env) => new rs.MigrationsCell(ctx, env)) {}
export class Computer extends around((ctx, env) => new computer.ComputerCell(ctx, env)) {}

// a Worker's default export, however its module gives it
const asked = (made, request, env, ctx) => (typeof made === "function" ? new made(ctx, env).fetch(request) : made.fetch(request, env, ctx));

let warm = false;
export default {
  async fetch(request, env, ctx) {
    const { calls } = await request.json();
    const said = [];
    if (!warm) { // a Blood module draws bytes for its maps as it starts: before the first seed
      warm = true;
      const during = { waitUntil() {}, passThroughOnException() {}, props: {}, exports: ctx.exports };
      await env.REGISTRY.getByName("registry").fetch("https://object.internal/none", { method: "POST", headers: { "x-fragment-release": env.FRAGMENT_DEPLOY_ID }, body: "{}" });
      await (await asked(main, new Request("https://finite.test/healthz"), bound(env), during)).text();
    }
    for (const { path, body, url, method, headers, now, seed } of calls) {
      Object.assign(world, { now, seed, drawn: 0 });
      const deep = await env.ADMIN.fetch("https://side.invalid/world", { method: "POST", body: JSON.stringify({ now, seed: seed ^ 0x5bd1e995 }) });
      const waits = [];
      const during = { waitUntil: (p) => waits.push(Promise.resolve(p).catch(() => {})), passThroughOnException() {}, props: {}, exports: ctx.exports };
      let answer;
      try {
        const resp = path
          ? await env.REGISTRY.getByName("registry").fetch("https://object.internal" + path, { method: "POST", headers: { "content-type": "application/json", "x-fragment-release": env.FRAGMENT_DEPLOY_ID }, body: JSON.stringify(body) })
          : await asked(main, new Request(url, { method, headers, body: body ?? undefined, redirect: "manual" }), bound(env), during);
        answer = { status: resp.status, headers: [...resp.headers].map((h) => h.join(": ")), text: await resp.text() };
      } catch (e) {
        answer = { threw: String(e?.message ?? e) };
      }
      await Promise.all(waits);
      answer.drawn = world.drawn;
      answer.deepest = Math.max(Number(await deep.text()), under.stats?.().deepest ?? 0, registry.stats?.().deepest ?? 0);
      answer.registry = String(env.REGISTRY.idFromName("registry"));
      answer.held = await env.REGISTRY.getByName("registry").held();
      said.push(answer);
    }
    return Response.json(said);
  },
};
