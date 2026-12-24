// The Computer's object of one build in cell_computer/test's made-up world:
// the steps of its scenarios (a pass), or one call of it again and again.
// Unlike the harness it does not dump the object's rows after a step.
import { W, Host, asked, rest, wrote } from "./world.mjs";
import { DurableObject } from "cloudflare:workers";
import * as built from "./index.js";

const first = JSON.stringify({ ...W, events: [] });
const fake = (binding) => class extends DurableObject { fetch(request) { return asked(binding, this.ctx.id.name, request); } };
export class Fragment extends fake("FRAGMENT") {}
export class Principal extends fake("PRINCIPAL") {}
export class Ledger extends fake("LEDGER") {}
export class Vault extends fake("VAULT") {}
export class Migrations extends fake("MIGRATIONS") {}
export class Registry extends fake("REGISTRY") {}
class Fetcher {
  #value;
  constructor(value) { this.#value = value; }
  async get() { return this.#value; }
  fetch(input, init) { return asked("CLEANER", "", new Request(input, init)); }
}
let vars = {}; // the scenario's
const bound = (env) => ({ ...env, ...vars, ...(vars.CLEANS ? { CLEANER: new Fetcher() } : {}), ...Object.fromEntries(Object.entries({ HOST_SECRET: "the-host-secret-of-this-run-alone-0123456789", ...JSON.parse(vars.SECRETS ?? "{}") }).map(([name, value]) => [name, new Fetcher(value)])) });
const woken = new Set();
export class Computer extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    woken.add(ctx.id.name);
    Object.defineProperty(ctx, "computerHost", { value: new Host(ctx.id.name, (life) => this.reads(life), (path, body) => this.asks(path, body)) });
    this.cell = new built.ComputerCell(ctx, bound(env));
  }
  fetch(request) { return this.cell.fetch(request); }
  webSocketMessage(ws, message) { return this.cell.webSocketMessage(ws, message); }
  webSocketClose(ws, code, reason, clean) { return this.cell.webSocketClose(ws, code, reason, clean); }
  webSocketError(ws, error) { return this.cell.webSocketError(ws, error); }
  async reads(life) { wrote("its guest read", await this.asks("guest", JSON.stringify({ simplex: false, epoch: W.guest.disk ? life : null, ...(W.guest.disk ? { disk: { mountMs: 1200, misses: 3, refetches: 0 } } : {}) }))); }
  async asks(path, body) { const resp = await this.cell.fetch(new Request(`https://fragment.internal/computer/${path}`, { method: "POST", headers: { "content-type": "application/json", "x-fragment-computer-internal": "1", "x-fragment-release": "one" }, body })); return `${resp.status} ${await resp.text()}`; }
  alarm(info) { return this.cell.alarm(info); }
  async ring(n = 1) {
    for (; n > 0; n--) {
      const at = await this.ctx.storage.getAlarm();
      if (at === null) return;
      if (at > W.now) W.now = at;
      await this.ctx.storage.deleteAlarm();
      await this.cell.alarm({ isRetry: false, retryCount: 0 }).catch((e) => wrote("alarm failed", String(e)));
    }
  }
  async wiped() { await this.ctx.storage.deleteAlarm(); await this.ctx.storage.deleteAll(); this.ctx.abort("wiped"); }
  again() { this.ctx.waitUntil(this.ctx.storage.sync().then(() => this.ctx.abort("again"))); }
}

let sockets = [], kept = {};
const told = async (resp) => ({ status: resp.status, body: await resp.text() });
const body = (b) => (b === undefined ? undefined : typeof b === "string" ? b : JSON.stringify(b));
const does = async (step, it) => {
  const call = (path, init) => it.fetch(new Request(new URL(path, "https://fragment.internal/computer/"), init));
  const inside = { "content-type": "application/json", "x-fragment-computer-internal": "1", "x-fragment-release": "one", ...step.headers };
  const asks = (path, b) => call(path, { method: "POST", headers: inside, body: body(b ?? {}) }).then(told);
  if (step.call) return asks(step.call, step.body);
  if (step.calls) return Promise.all(step.calls.map(([path, b]) => asks(path, b)));
  if (step.api) { const [method, path] = step.api.split(" "); return told(await call(path, { method, headers: { "x-fragment-computer": "api", "x-fragment-computer-signer": step.who, "x-fragment-release": "one", ...step.headers }, body: body(step.body) })); }
  if (step.hand) return told(await call(step.hand, { method: "POST", headers: { ...inside, ...step.headers }, body: step.body }));
  if (step.port) return told(await call(step.port, { method: step.method, headers: { "x-fragment-computer": "port", "x-fragment-release": "one", ...step.headers }, body: body(step.body) }));
  if (step.socket) {
    const resp = await call("/", { headers: { upgrade: "websocket", "x-fragment-computer": step.socket, "x-fragment-release": "one", ...step.headers } });
    if (!resp.webSocket) return told(resp);
    sockets.push(resp.webSocket); resp.webSocket.accept();
    return { status: resp.status };
  }
  if (step.send) return void sockets[step.send[0]].send(step.send[1]);
  if (step.close !== undefined) return void sockets[step.close].close(1000, "done");
  if (step.ring) return void (await it.ring());
  if (step.again) return void (await it.again());
  return null;
};
const stepped = async (raw, env) => {
  const step = raw.includes("{{") ? JSON.parse(raw.replace(/"#\{\{(\w+)\}\}"/g, (_, name) => kept[name] ?? "0").replace(/\{\{(\w+)\}\}/g, (_, name) => kept[name] ?? "")) : JSON.parse(raw);
  const of = step.of ?? "computer:one", it = env.COMPUTER.getByName(of);
  W.events = [];
  Object.assign(W.answers, step.answers); Object.assign(W.fetches, step.fetches);
  if (step.refs) W.refs = step.refs;
  if (step.hostClear) W.host = {};
  if (step.saysClear) W.says = {};
  for (const [method, rules] of Object.entries(step.says ?? {})) W.says[method] = [...rules, ...(W.says[method] ?? [])];
  if (step.on) W.on = step.on;
  if (step.guest !== undefined) W.guest = step.guest;
  for (const [method, next] of Object.entries(step.host ?? {})) (W.host[method] ??= []).push(...next);
  for (const [key, value] of Object.entries(step.put ?? {})) await env.BLOBS.put(key.replace("@ID", env.COMPUTER.idFromName(of)), value);
  if (step.runs !== undefined) W.containers[of].runs = step.runs;
  if (step.advance) W.now += step.advance;
  let said;
  try { said = await does(step, it); } catch (e) { said = { status: -1, body: String(e?.message ?? e) }; }
  await rest(step.rest ?? 1);
  for (let i = 0; W.reading && i < 10; i++) await rest(1);
  for (const [name, found] of Object.entries(step.keep ?? {})) kept[name] = new RegExp(found).exec(said?.body ?? "")?.[1];
  return said;
};
const wipe = async (env) => {
  for (const name of woken) await env.COMPUTER.getByName(name).wiped().catch(() => {});
  woken.clear(); sockets = []; kept = {};
  // two days on, not back at the start: what the isolate itself remembers must have gone by
  const now = W.now + 2 * 86_400_000;
  for (const k of Object.keys(W)) delete W[k];
  Object.assign(W, JSON.parse(first), { now });
};
let runs = {}, jobs = {};
export default {
  async fetch(request, env) {
    const wanted = await request.json();
    if (wanted.do === "take") { ({ runs, jobs } = wanted); return Response.json(Object.keys(runs)); }
    // each scenario from its start: its answers' statuses, in one line, are the pass's
    if (wanted.do === "mix") {
      let said = "";
      for (let n = 0; n < wanted.n; n++) { said = ""; for (const { vars: its, steps } of Object.values(runs)) { await wipe(env); vars = its; for (const s of steps) said += `${(await stepped(s, env))?.status ?? "."} `; } }
      return Response.json({ bad: 0, said });
    }
    if (wanted.do === "ready") { await wipe(env); vars = wanted.vars; for (const s of wanted.steps) { const r = await stepped(s, env); if (r?.status >= 400 || r?.status < 0) return Response.json({ bad: 1, other: [s.slice(0, 200), r] }); } return Response.json({ bad: 0, kept, now: W.now }); }
    // a new isolate over rows another left: what that one knew
    if (wanted.do === "resume") { vars = wanted.vars; Object.assign(kept, wanted.kept); W.now = wanted.now; return Response.json({ bad: 0 }); }
    const it = env.COMPUTER.getByName("computer:one");
    if (wanted.do === "alarm") { W.events = []; await it.ring(wanted.n); return Response.json({ bad: 0 }); }
    const step = JSON.parse(jobs[wanted.do].replace(/\{\{(\w+)\}\}/g, (_, name) => kept[name] ?? ""));
    let bad = 0, other = null;
    for (let n = 0; n < wanted.n; n++) { W.events = []; W.now += 50; const r = await does(step, it); if (!(r.status < 300)) { bad += 1; other ??= r; } }
    return Response.json({ bad, other, said: wanted.tell ? await does(step, it) : undefined });
  },
};
