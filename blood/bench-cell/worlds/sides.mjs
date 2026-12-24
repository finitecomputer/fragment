// The search index of one build, or its ledger, asked a recorded list of
// calls of its object (cell_sides/test's random ones) in one isolate.
import { setClock } from "./clock.mjs";
import { DurableObject } from "cloudflare:workers";
import { LedgerCell, SearchIndexCell } from "./side.mjs";

const woken = new Set();
const around = (binding, Cell) =>
  class extends DurableObject {
    constructor(ctx, env) { super(ctx, env); woken.add(`${binding} ${ctx.id}`); this.cell = new Cell(ctx, env); }
    fetch(request) { return this.cell.fetch(request); }
    alarm(info) { return this.cell.alarm(info); }
    async rung() { await this.cell.alarm({ retryCount: 0, isRetry: false }); }
    async wiped() { await this.ctx.storage.deleteAlarm(); await this.ctx.storage.deleteAll(); this.ctx.abort("wiped"); }
    async again() { await this.ctx.storage.sync(); this.ctx.abort("again"); }
  };
export class Ledger extends around("LEDGER", LedgerCell) {}
export class SearchIndex extends around("SEARCH_INDEX", SearchIndexCell) {}
export class Principal extends DurableObject { fetch() { return Response.json(null); } }

const called = async (s, env) => {
  if (s.now) setClock(s.now);
  const stub = env[s.binding].getByName(s.name);
  try {
    if (s.do === "ring") { await stub.rung(); return { status: 0 }; }
    if (s.do === "again") { await stub.again().catch(() => {}); return { status: 0 }; }
    const body = s.hex !== undefined ? Uint8Array.from(s.hex.match(/../g) ?? [], (h) => parseInt(h, 16)) : s.body, method = s.method ?? "POST";
    const resp = await stub.fetch(new Request(`https://object.internal${s.path}`, { method, headers: s.headers, body: method === "GET" ? undefined : body }));
    return { status: resp.status, text: await resp.text() };
  } catch (e) { return { status: -1, text: String(e?.message ?? e) }; }
};
let list = [], jobs = {}; const turns = new Map();
export default {
  async fetch(request, env) {
    const asked = await request.json();
    if (asked.do === "record") return Response.json(await called(asked.call, env));
    if (asked.do === "take") { ({ list, jobs } = asked); return Response.json(list.length); }
    let bad = 0; const other = [];
    const same = (r, c) => { if (r.status !== c.status) { bad += 1; if (other.length < 5) other.push([c.path, c.status, r.status, (r.text ?? "").slice(0, 200)]); } };
    if (asked.do === "mix") {
      for (let n = 0; n < asked.n; n++) {
        for (const at of woken) { const [binding, id] = at.split(" "); await env[binding].get(env[binding].idFromString(id)).wiped().catch(() => {}); }
        woken.clear();
        for (const c of list) same(await called(c, env), c);
      }
      return Response.json({ bad, other });
    }
    // a job's calls in turn, from wherever the last left off
    const calls = jobs[asked.do];
    for (let n = 0; n < asked.n; n++) { const c = calls[(turns.get(calls) ?? 0) % calls.length]; turns.set(calls, (turns.get(calls) ?? 0) + 1); same(await called(c, env), c); }
    return Response.json({ bad, other });
  },
};
