// The Worker beside.mjs drives, around Rust's Computer or Blood's: the
// class as cell/entry.mjs makes it, the objects it calls made up (world.mjs),
// and one route, a step of the scenario.
import { T0, W, Host, asked, rest, wrote } from "./world.mjs";
import { DurableObject } from "cloudflare:workers";
import * as built from "./index.js";

const fake = (binding) =>
  class extends DurableObject {
    fetch(request) { return asked(binding, this.ctx.id.name, request); }
  };
export class Fragment extends fake("FRAGMENT") {}
export class Principal extends fake("PRINCIPAL") {}
export class Ledger extends fake("LEDGER") {}
export class Vault extends fake("VAULT") {}
export class Migrations extends fake("MIGRATIONS") {}
export class Registry extends fake("REGISTRY") {}

// a Secrets Store binding, as the cell reads one (`cell/src/keys.rs`), and
// a service's, as it asks one
class Fetcher {
  #value;
  constructor(value) { this.#value = value; }
  async get() { return this.#value; }
  fetch(input, init) { return asked("CLEANER", "", new Request(input, init)); }
}
const SECRETS = { HOST_SECRET: "the-host-secret-of-this-run-alone-0123456789" };
const bound = (env) => ({ ...env, ...(env.CLEANS ? { CLEANER: new Fetcher() } : {}), ...Object.fromEntries(Object.entries({ ...SECRETS, ...JSON.parse(env.SECRETS ?? "{}") }).map(([name, value]) => [name, new Fetcher(value)])) });

export class Computer extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    Object.defineProperty(ctx, "computerHost", { value: new Host(ctx.id.name, (life) => this.reads(life), (path, body) => this.asks(path, body)) });
    this.cell = new built.ComputerCell(ctx, bound(env));
  }
  fetch(request) { return this.cell.fetch(request); }
  webSocketMessage(ws, message) { return this.cell.webSocketMessage(ws, message); }
  webSocketClose(ws, code, reason, clean) { return this.cell.webSocketClose(ws, code, reason, clean); }
  webSocketError(ws, error) { return this.cell.webSocketError(ws, error); }
  // its guest's first read of its view
  async reads(life) {
    const body = JSON.stringify({ simplex: false, epoch: W.guest.disk ? life : null, ...(W.guest.disk ? { disk: { mountMs: 1200, misses: 3, refetches: 0 } } : {}) });
    wrote("its guest read", await this.asks("guest", body));
  }
  async asks(path, body) {
    const headers = { "content-type": "application/json", "x-fragment-computer-internal": "1", "x-fragment-release": "one" };
    const resp = await this.cell.fetch(new Request(`https://fragment.internal/computer/${path}`, { method: "POST", headers, body }));
    return `${resp.status} ${await resp.text()}`;
  }
  // a real alarm never rings here: its clock is years on
  alarm(info) { return this.cell.alarm(info); }
  // its alarm, when it asks for one, at its time
  async ring() {
    const at = await this.ctx.storage.getAlarm();
    if (at === null) return wrote("alarm", null);
    if (at > W.now) W.now = at;
    await this.ctx.storage.deleteAlarm();
    wrote("alarm", at - T0);
    try {
      await this.cell.alarm({ isRetry: false, retryCount: 0 });
    } catch (e) {
      wrote("alarm failed", String((e && e.message) || e));
    }
  }
  async held() {
    const { sql } = this.ctx.storage;
    const tables = sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%' ORDER BY name").toArray();
    const rows = Object.fromEntries(tables.map(({ name }) => [name, sql.exec(`SELECT * FROM "${name}"`).toArray().map((r) => JSON.stringify(r)).sort()]));
    delete rows._schema;
    const at = await this.ctx.storage.getAlarm();
    return { rows, alarm: at === null ? null : at - T0 };
  }
  again() { this.ctx.waitUntil(this.ctx.storage.sync().then(() => this.ctx.abort("again"))); }
}

const told = async (resp) => ({ status: resp.status, headers: Object.fromEntries([...resp.headers].sort()), body: await resp.text() });

// Takes the steps: one object for all of them, so a socket a step opened is
// there for the next.
export class Driver extends DurableObject {
  sockets = [];
  kept = {};

  async fetch(request) {
    // `{{name}}` in a step is what an earlier one's `keep` found ("#{{name}}": as a number)
    const text = (await request.text()).replace(/"#\{\{(\w+)\}\}"/g, (_, name) => this.kept[name] ?? "0").replace(/\{\{(\w+)\}\}/g, (_, name) => this.kept[name] ?? "");
    const step = JSON.parse(text);
    const of = step.of ?? "computer:one";
    const it = this.env.COMPUTER.getByName(of);
    W.events = [];
    Object.assign(W.answers, step.answers);
    Object.assign(W.fetches, step.fetches);
    if (step.refs) W.refs = step.refs;
    if (step.hostClear) W.host = {};
    if (step.saysClear) W.says = {};
    for (const [method, rules] of Object.entries(step.says ?? {})) W.says[method] = [...rules, ...(W.says[method] ?? [])];
    if (step.on) W.on = step.on;
    if (step.guest !== undefined) W.guest = step.guest;
    for (const [method, next] of Object.entries(step.host ?? {})) (W.host[method] ??= []).push(...next);
    // "@ID" the object's own id, as its saves' archives are kept under
    for (const [key, value] of Object.entries(step.put ?? {})) await this.env.BLOBS.put(key.replace("@ID", this.env.COMPUTER.idFromName(of)), value);
    if (step.runs !== undefined) W.containers[of].runs = step.runs;
    if (step.advance) W.now += step.advance;
    let said = null;
    try {
      said = await this.does(step, it);
    } catch (e) {
      said = { threw: String((e && e.message) || e) };
    }
    await rest(step.rest ?? 25);
    for (let i = 0; W.reading && i < 200; i++) await rest(10);
    for (const [name, found] of Object.entries(step.keep ?? {})) this.kept[name] = new RegExp(found).exec(said?.body ?? "")?.[1];
    if (built.stats) W.stats = built.stats();
    const held = step.again ? null : await it.held().catch((e) => String(e));
    return Response.json({ said, stats: W.stats, events: W.events, now: W.now - T0, held });
  }

  async does(step, it) {
    const call = (path, init) => it.fetch(new Request(new URL(path, "https://fragment.internal/computer/"), init));
    const body = (b) => (b === undefined ? undefined : typeof b === "string" ? b : JSON.stringify(b));
    const inside = { "content-type": "application/json", "x-fragment-computer-internal": "1", "x-fragment-release": "one", ...step.headers };
    const asks = (path, b) => call(path, { method: "POST", headers: inside, body: body(b ?? {}) }).then(told);
    if (step.call) return asks(step.call, step.body);
    // several at once
    if (step.calls) return Promise.all(step.calls.map(([path, b]) => asks(path, b)));
    if (step.api) {
      const [method, path] = step.api.split(" ");
      return told(await call(path, { method, headers: { "x-fragment-computer": "api", "x-fragment-computer-signer": step.who, "x-fragment-release": "one", ...step.headers }, body: body(step.body) }));
    }
    // a body as it is, its asks headers (`simplex-hand`)
    if (step.hand) return told(await call(step.hand, { method: "POST", headers: { ...inside, ...step.headers }, body: step.body }));
    if (step.port) return told(await call(step.port, { method: step.method, headers: { "x-fragment-computer": "port", "x-fragment-release": "one", ...step.headers }, body: body(step.body) }));
    if (step.socket) {
      const resp = await call("/", { headers: { upgrade: "websocket", "x-fragment-computer": step.socket, "x-fragment-release": "one", ...step.headers } });
      if (!resp.webSocket) return told(resp);
      const n = this.sockets.push(resp.webSocket) - 1;
      resp.webSocket.accept();
      resp.webSocket.addEventListener("message", (e) => wrote("socket", n, e.data));
      resp.webSocket.addEventListener("close", (e) => wrote("socket closed", n, e.code, e.reason));
      return { status: resp.status, socket: n };
    }
    if (step.send) return void this.sockets[step.send[0]].send(step.send[1]);
    if (step.close !== undefined) return void this.sockets[step.close].close(1000, "done");
    if (step.ring) return void (await it.ring());
    if (step.again) return void (await it.again());
    return null;
  }
}

export default {
  async fetch(request, env) {
    if (new URL(request.url).pathname === "/peek") return Response.json({ events: W.events, now: W.now - T0 });
    // a painted build's stack at its deepest (worker/build.py)
    if (new URL(request.url).pathname === "/stats") return Response.json(built.stats?.() ?? {});
    return env.DRIVER.getByName("one").fetch(request);
  },
};
