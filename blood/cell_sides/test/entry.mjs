// One side of the comparison: the two objects of slice 3 that stand alone,
// from Blood's build or from the Rust's (side.mjs names which), each around
// its class as cell/entry.mjs has them, and what the test asks of them.
import { setClock } from "./clock.mjs";
import { DurableObject } from "cloudflare:workers";
import { LedgerCell, SearchIndexCell } from "./side.mjs";

const plain = (v) => (v instanceof ArrayBuffer ? "x" + [...new Uint8Array(v)].map((b) => b.toString(16).padStart(2, "0")).join("") : typeof v === "bigint" ? `${v}n` : v);

const around = (Cell) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      this.cell = new Cell(ctx, env);
    }
    fetch(request) { return this.cell.fetch(request); }
    alarm(info) { return this.cell.alarm(info); }
    // the alarm's work, when the test says so
    async rung() {
      try {
        const resp = await this.cell.alarm({ retryCount: 0, isRetry: false });
        return resp instanceof Response ? { status: resp.status, text: await resp.text() } : { answered: String(resp) };
      } catch (e) {
        return { threw: String(e).slice(0, 200) };
      }
    }
    // every row of every table, and the alarm
    async held() {
      const { sql } = this.ctx.storage;
      const tables = {};
      for (const { name } of sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").toArray()) {
        if (/^(sqlite_|_cf_)/.test(name)) continue;
        tables[name] = sql.exec(`SELECT * FROM "${name}"`).toArray()
          .map((row) => JSON.stringify(Object.fromEntries(Object.entries(row).map(([k, v]) => [k, plain(v)]))))
          .sort();
      }
      return { tables, alarm: await this.ctx.storage.getAlarm() };
    }
    async again() {
      await this.ctx.storage.sync();
      this.ctx.abort("again");
    }
  };

export class Ledger extends around(LedgerCell) {}
export class SearchIndex extends around(SearchIndexCell) {}

// What the ledger tells its person's list, kept for the test
const told = [];
export class Principal extends DurableObject {
  async fetch(request) {
    const headers = Object.fromEntries([...request.headers].filter(([k]) => k !== "content-length"));
    told.push([this.ctx.id.name, request.method, new URL(request.url).pathname, headers, await request.text()]);
    return Response.json(null);
  }
}

export default {
  async fetch(request, env) {
    const step = await request.json();
    if (step.now) setClock(step.now);
    const stub = env[step.binding].getByName(step.name);
    let answer = null;
    if (step.do === "call") {
      const body = step.hex !== undefined ? Uint8Array.from(step.hex.match(/../g) ?? [], (h) => parseInt(h, 16)) : step.body;
      const method = step.method ?? "POST";
      const resp = await stub.fetch(new Request(`https://object.internal${step.path}`, { method, headers: step.headers, body: method === "GET" ? undefined : body }));
      answer = { status: resp.status, headers: Object.fromEntries(resp.headers), text: await resp.text() };
    } else if (step.do === "ring") {
      answer = await stub.rung();
    } else if (step.do === "again") {
      try { await stub.again(); } catch (e) { answer = String(e).slice(0, 80); }
    }
    // what it does after its answer (wait_until) runs before the next step
    await scheduler.wait(step.settle ?? 2);
    const held = step.do === "again" ? null : await stub.held();
    return Response.json({ answer, held, told: told.splice(0) });
  },
};
