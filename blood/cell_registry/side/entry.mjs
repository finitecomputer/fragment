// One side: the Rust cell's own objects, and a Registry of Rust or of Blood
// (whichever ./registry/index.js is), as cell/entry.mjs wires them.
import { world } from "./shim.mjs";
import { DurableObject } from "cloudflare:workers";
import * as rs from "./cell/index.js";
import * as computer from "./computer/index.js";
import * as registry from "./registry/index.js";

// what a Secrets Store binding is to workers-rs: a Fetcher with `get`
const Fetcher = class Fetcher {
  constructor(value) { this.value = value; }
  async get() { return this.value; }
};
const bound = (env) => {
  const secrets = Object.fromEntries(Object.entries(env.SECRETS ?? {}).map(([k, v]) => [k, new Fetcher(v)]));
  return { ...env, ...secrets };
};
const around = (make) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      this.cell = make(ctx, bound(env));
    }
    fetch(request) { return this.cell.fetch(request); }
    alarm(info) { return this.cell.alarm(info); }
    webSocketMessage(ws, message) { return this.cell.webSocketMessage(ws, message); }
    webSocketClose(ws, code, reason, clean) { return this.cell.webSocketClose(ws, code, reason, clean); }
    webSocketError(ws, error) { return this.cell.webSocketError(ws, error); }
    // what it holds, each table's rows in one order, and when it wakes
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
    // its alarm, as the runtime runs it, now
    async woken() {
      await this.ctx.storage.deleteAlarm();
      await this.cell.alarm({ retryCount: 0, isRetry: false });
    }
    run(q) { return this.ctx.storage.sql.exec(q).toArray(); }
  };

export class Registry extends around((ctx, env) => new registry.RegistryCell(ctx, env)) {}
export class Fragment extends around((ctx, env) => new rs.FragmentCell(ctx, env)) {}
export class Principal extends around((ctx, env) => new rs.PrincipalCell(ctx, env)) {}
export class Ledger extends around((ctx, env) => new rs.LedgerCell(ctx, env)) {}
export class Vault extends around((ctx, env) => new rs.VaultCell(ctx, env)) {}
export class Computer extends around((ctx, env) => new computer.ComputerCell(ctx, env)) {}

export default {
  async fetch(request, env) {
    const { calls } = await request.json();
    const stub = env.REGISTRY.getByName("registry");
    const said = [];
    for (const { path, body, now, seed, wake, held, at } of calls) {
      world.now = now;
      world.seed = seed;
      world.drawn = 0;
      let answer;
      try {
        if (wake) {
          await stub.woken();
          answer = { status: 0, text: "woken" };
        } else {
          const to = at ? env[at[0]].getByName(at[1]) : stub;
          const resp = await to.fetch("https://object.internal" + path, {
            method: "POST",
            headers: { "content-type": "application/json", "x-fragment-release": env.FRAGMENT_DEPLOY_ID },
            body: typeof body === "string" ? body : JSON.stringify(body),
          });
          const headers = [...resp.headers].filter(([k]) => k !== "content-length").map((h) => h.join(": "));
          answer = { status: resp.status, headers, text: await resp.text() };
        }
      } catch (e) {
        answer = { threw: String(e?.message ?? e) };
      }
      answer.drawn = world.drawn;
      if (held) answer.held = await stub.held();
      answer.deepest = registry.stats?.().deepest ?? 0;
      said.push(answer);
    }
    return Response.json(said);
  },
};
