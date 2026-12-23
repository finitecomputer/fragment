// cell/side/entry.mjs's cell with a Computer in it: the object of the
// module beside, on a container that starts, runs a command and stops, and
// is none.
import { DurableObject } from "cloudflare:workers";
import * as pc from "./computer/index.js";
export * from "./base.mjs";
export { default } from "./base.mjs";

class Fetcher { #v; constructor(v) { this.#v = v; } async get() { return this.#v; } }
const kept = new Map();
const keyed = (env) => {
  if (kept.has(env)) return kept.get(env);
  const out = {};
  for (const k of Object.keys(env)) out[k] = env[k];
  for (const [k, v] of Object.entries(env.__SECRETS)) out[k] = new Fetcher(v);
  delete out.__SECRETS;
  kept.set(env, out);
  return out;
};
class Host {
  runs = false; generation = 0; saves = 0;
  clock() {}
  running() { return this.runs; }
  images() { return ["stub", "stub-next"]; }
  imageRef(image) { return `registry.test/${image}@sha256:${"1".repeat(64)}`; }
  adopt(g) { if (this.runs) this.generation = g; return this.runs; }
  async start(g) { this.runs = true; this.generation = g; return true; }
  async arm(g) { return g === this.generation; }
  async armSwap(g) { return g === this.generation; }
  async execReady() { return true; }
  async execUntil() { return { ok: true, tries: 1, last: { ms: 3, exitCode: 0 } }; }
  async exec() { return { output: "", exitCode: 0 }; }
  async backup(_, dir) { return { id: `record-${++this.saves}`, dir, size: 1000 + this.saves, checksum: { sha256: "ab" } }; }
  async restore() { return null; }
  async forget() {}
  damage() { return 0; }
  async damageStored() {}
  async snapshot() { return "snapshot"; }
  signal() { return this.runs; }
  async destroy() { this.runs = false; return true; }
  async idleFor() { return this.runs; }
  async exited() { this.runs = false; return true; }
  damagePort() {}
  failPort() {}
  closeTabs() { return 0; }
  async port(_, request) {
    return Response.json({ port: new URL(request.url).pathname, method: request.method, sent: [...request.headers].filter(([k]) => /^x-|cookie|authorization|content-type/.test(k)).map(([k]) => k), body: await request.text() });
  }
}
export class Computer extends DurableObject {
  constructor(ctx, env) {
    super(ctx, keyed(env));
    Object.defineProperty(ctx, "computerHost", { value: new Host() });
    this.cell = new pc.ComputerCell(ctx, keyed(env));
  }
  fetch(request) {
    if (new URL(request.url).pathname === "/__sql") return request.json().then(({ sql, binds }) => Response.json(this.ctx.storage.sql.exec(sql, ...(binds ?? [])).toArray()));
    return this.cell.fetch(request);
  }
  alarm(info) { return this.cell.alarm(info); }
  webSocketMessage(ws, message) { return this.cell.webSocketMessage(ws, message); }
  webSocketClose(ws, code, reason, clean) { return this.cell.webSocketClose(ws, code, reason, clean); }
  webSocketError(ws, error) { return this.cell.webSocketError(ws, error); }
}
