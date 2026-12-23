// What a computer's object sees of the world, made up, and everything it
// asks of it written down (`W.events`): its clock and its timers, its random
// bytes, its container host (cell/entry.mjs's `ContainerHost`), the other
// objects it calls, and `fetch`. The same for Rust's Wasm and for Blood's,
// so what each did can be compared line by line (beside.mjs).
//
// Imported before either module: they read these when they call them.
const real = { setTimeout: globalThis.setTimeout.bind(globalThis), clearTimeout: globalThis.clearTimeout.bind(globalThis) };

export const T0 = Date.UTC(2027, 5, 1, 12);
// how much faster than the clock a timer runs: ten seconds are fifty milliseconds
const SPEED = 200;

export const W = {
  now: T0,
  events: [],
  // "BINDING path" → an answer, or a list of them, the last one kept
  answers: {},
  // "METHOD url" → {status, headers, body}
  fetches: {},
  // a host's method → a list of {value} or {throws}, taken one a call
  host: {},
  // a host's method → [[a word of its call, an answer, …]], the last answer
  // kept: what a script answers each time it runs
  says: {},
  // a host's method → [[a word of its call, a path, a body], …]: what is
  // asked of the computer as that call goes ("@G" its container's start,
  // "#G" the same as a number), as its disk's route posts a head
  on: {},
  // whether a started container's guest reads its view, as one that boots
  // does (`{disk: true}`: with its life, as one on a disk; `{unusable}`: its
  // disk will not open, and it says so)
  guest: true,
  // the guests' reads not answered yet, which a step's end waits for
  reading: 0,
  containers: {},
  random: 0,
};

export const wrote = (...event) => W.events.push(event);
export const rest = (ms) => new Promise((r) => real.setTimeout(r, ms));

const RealDate = Date;
globalThis.Date = class Date extends RealDate {
  constructor(...a) {
    if (a.length) super(...a);
    else super(W.now);
  }
  static now() { return W.now; }
};

// a timer that ends moves the clock to its end, and nothing else but a step does
globalThis.setTimeout = (f, ms = 0, ...a) => {
  const due = W.now + (Number(ms) || 0);
  return real.setTimeout(() => {
    if (due > W.now) W.now = due;
    f(...a);
  }, Math.max(0, (Number(ms) || 0) / SPEED));
};
globalThis.clearTimeout = real.clearTimeout;

const bytes = (into) => {
  for (let i = 0; i < into.length; i++) into[i] = (W.random = (W.random * 1103515245 + 12345) % 2147483648) >> 16;
  return into;
};
crypto.getRandomValues = (a) => (bytes(new Uint8Array(a.buffer, a.byteOffset, a.byteLength)), a);
crypto.randomUUID = () => {
  const b = bytes(new Uint8Array(16));
  b[6] = (b[6] & 15) | 64;
  b[8] = (b[8] & 63) | 128;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
};

for (const way of ["log", "error", "warn"]) console[way] = (...a) => wrote("console", way, ...a.map((x) => (typeof x === "string" ? x : String((x && x.message) || x))));

// what an agent's fragment keeps that it may use (`computer/grants`),
// changed as its owner's ask names it
W.grants = {};
const grants = (name, { connections, provider, account, accounts, taken }) => {
  const g = (W.grants[name] ??= { connections: null, accounts: {}, ...taken });
  if (connections !== undefined) g.connections = connections;
  if (provider && account) g.accounts = { ...g.accounts, [provider]: account };
  else if (provider) delete g.accounts[provider];
  if (provider && accounts) g.account_sets = { ...g.account_sets, [provider]: accounts };
  else if (provider && g.account_sets) delete g.account_sets[provider];
  return g;
};

const taken = (kept) => (Array.isArray(kept) ? (kept.length > 1 ? kept.shift() : kept[0]) : kept);

// One of the other objects, asked: `{status, body}` or a body alone; one
// with no answer here fails as an object that broke.
export async function asked(binding, name, request) {
  const path = new URL(request.url).pathname.slice(1);
  const text = await request.text();
  wrote("ask", binding, name, request.method, path, text);
  // an answer that is a list is written {body: […]}: a list alone is one after the other
  let answer = path === "computer/grants" && !W.answers[`${binding} ${path}`] ? grants(name, JSON.parse(text)) : taken(W.answers[`${binding} ${path}`]);
  if (answer === undefined) {
    wrote("unanswered", binding, path);
    answer = { status: 500, body: { error: "host_failed", message: `no answer for ${binding} ${path}` } };
  }
  const { status = 200, body = answer, headers = {} } = answer && typeof answer === "object" && "body" in answer ? answer : {};
  return new Response(typeof body === "string" ? body : JSON.stringify(body), { status, headers: { "content-type": "application/json", ...headers } });
}

globalThis.fetch = async (input, init) => {
  const request = new Request(input, init);
  const text = await request.text();
  wrote("fetch", request.method, request.url, Object.fromEntries([...request.headers].sort()), text);
  const answer = taken(W.fetches[`${request.method} ${request.url}`]);
  if (!answer) throw new Error(`no answer for ${request.method} ${request.url}`);
  return new Response(typeof answer.body === "string" ? answer.body : JSON.stringify(answer.body), { status: answer.status ?? 200, headers: answer.headers });
};

// The container host as the Rust and the Blood call it, a container that
// does what a step says it does (`W.host`), else what a well one does.
export class Host {
  constructor(name, reads, asks) {
    this.reads = reads;
    this.asks = asks;
    this.c = W.containers[name] ??= { runs: false, generation: 0, saves: 0, snapshots: 0 };
  }
  #does(method, args, well) {
    wrote("host", method, JSON.stringify(args, (_, v) => (v instanceof Request ? { request: `${v.method} ${v.url}`, headers: [...v.headers].sort() } : v)));
    const rule = W.says[method]?.find(([word]) => JSON.stringify(args).includes(word));
    const next = W.host[method]?.shift() ?? (rule && (rule.length > 2 ? rule.splice(1, 1)[0] : rule[1]));
    if (!next) return well();
    if (next.runs !== undefined) this.c.runs = next.runs;
    if ("throws" in next) throw new Error(next.throws);
    return next.well ? well() : next.value;
  }
  // the same for a call its host answers once what goes with it was asked
  async #goes(method, args, well) {
    for (const [word, path, body] of W.on[method] ?? []) {
      if (!JSON.stringify(args).includes(word)) continue;
      const told = JSON.stringify(body).replaceAll('"#G"', this.c.generation).replaceAll("@G", this.c.generation);
      wrote("asked as it goes", path, await this.asks(path, told));
    }
    return this.#does(method, args, well);
  }
  clock(ms) { return this.#does("clock", [ms], () => undefined); }
  running() { return this.c.runs; }
  images() { return this.#does("images", [], () => ["stub", "stub-next"]); }
  imageRef(image) { return this.#does("imageRef", [image], () => (W.refs?.[image] ?? `registry.test/${image}@sha256:${"1".repeat(64)}`)); }
  adopt(generation) { return this.#does("adopt", [generation], () => { if (this.c.runs) this.c.generation = generation; return this.c.runs; }); }
  async start(...a) {
    return this.#does("start", a, () => {
      this.c.runs = true;
      this.c.generation = a[0];
      if (W.guest) {
        W.reading += 1;
        setTimeout(async () => {
          const boots = this.c.runs && this.c.generation === a[0];
          if (boots && W.guest.unusable) wrote("its disk is unusable", await this.asks("disk-unusable", JSON.stringify({ epoch: a[0], head: null, ...W.guest.unusable })));
          else if (boots) await this.reads(a[0]).catch((e) => wrote("its guest read", String(e)));
          W.reading -= 1;
        }, 700);
      }
      return true;
    });
  }
  async arm(...a) { return this.#does("arm", a, () => a[0] === this.c.generation); }
  async armSwap(...a) { return this.#does("armSwap", a, () => a[0] === this.c.generation); }
  async execReady(...a) { return this.#goes("execReady", a, () => true); }
  async execUntil(...a) { return this.#goes("execUntil", a, () => ({ ok: true, tries: 1, last: { ms: 3, exitCode: 0 } })); }
  async exec(...a) { return this.#goes("exec", a, () => ({ output: "", exitCode: 0 })); }
  async backup(...a) {
    // its keys as the SDK's come, in no order
    return this.#does("backup", a, () => ({ size: 1000 + ++this.c.saves, id: `record-${this.c.saves}`, dir: a[1], checksum: { sha256: "ab", crc: 1.5e3 }, createdAt: "2027-06-01T12:00:00Z" }));
  }
  async restore(...a) { return this.#does("restore", a, () => null); }
  async forget(...a) { return this.#does("forget", a, () => undefined); }
  damage(times) { return this.#does("damage", [times], () => 0); }
  async damageStored(record) { return this.#does("damageStored", [record], () => undefined); }
  async snapshot(...a) { return this.#does("snapshot", a, () => `snapshot-${++this.c.snapshots}`); }
  signal(...a) { return this.#does("signal", a, () => this.c.runs); }
  async destroy(...a) { return this.#does("destroy", a, () => { this.c.runs = false; return true; }); }
  async idleFor(...a) { return this.#does("idleFor", a, () => this.c.runs); }
  async exited(...a) { return this.#goes("exited", a, () => { this.c.runs = false; return true; }); }
  damagePort(...a) { return this.#does("damagePort", a, () => undefined); }
  failPort(...a) { return this.#does("failPort", a, () => undefined); }
  closeTabs(why) { return this.#does("closeTabs", [why], () => 0); }
  async port(...a) {
    if (a[1] instanceof Request && a[1].body) wrote("its port heard", await a[1].clone().text());
    const next = this.#does("port", a, () => ({ status: 200, body: { from: "its port" } }));
    const text = typeof next.body === "string" ? next.body : JSON.stringify(next.body);
    // its bridge's SimpleX answers name their SHA-256 (`door`: "well", or "damaged")
    const sum = [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)))].map((x) => x.toString(16).padStart(2, "0")).join("");
    const door = next.door ? { "x-door-sha256": next.door === "well" ? sum : "0".repeat(64) } : {};
    return new Response(text, { status: next.status ?? 200, headers: { ...door, ...next.headers } });
  }
}
