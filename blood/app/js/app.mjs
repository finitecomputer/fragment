// What the platform code (platform.js) finds behind `./app.js` when an app
// is a Blood module: the class `App`, with a method for each operation the
// module names. The module is `./app.wasm`.
//
// Every call has an instance of the module to itself, and starts with the
// memory the module starts with: nothing is kept from call to call but what
// the app stored, so a call that trapped, or a job's body stopped at a step
// it has not taken yet, leaves nothing behind. An instance is used again
// once its call is over (`Instance.begin` writes its first memory back: a
// few KB), and calls that wait side by side have one each.
import { DurableObject } from "cloudflare:workers";
import wasm from "./app.wasm";

// host.blood has the same numbers
const FAILED = -1;
const NONE = -2;
const ASK = { names: 0, start: 1, run: 2 };
const [MUTATION, QUERY, JOB, FETCH] = [0, 1, 2, 3];
const [WHAT_NAME, WHAT_INPUT, WHAT_CALLER] = [0, 1, 2];
// sql.blood has the same numbers
const [TAG_NULL, TAG_NUMBER, TAG_TEXT, TAG_BYTES] = [0, 1, 2, 3];

// Instances kept for the next calls, and the memory one may have grown to:
// a larger one is let go, since Wasm's memory never shrinks.
const SPARE_MAX = 4;
const SPARE_MAX_BYTES = 8 * 1024 * 1024;
// A step a job has taken is answered by a promise already settled, a few
// turns of the microtask queue away; one it has not is never answered
// (platform.js, NEVER). Past these turns it is the second.
const SETTLED_TURNS = 32;

// Blood's traps by their numbers (std.rt.TRAP_…).
const TRAPS = [
  undefined, "integer overflow", "division by zero", "shift out of bounds", "index out of bounds", "a requires was not met", "an ensures was not met",
  "arena out of memory", "step budget exceeded", "an assertion failed", "a cut inside a character", "heap budget exceeded",
];

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

// What a module may name of the platform's: methods of the call or the job
// its operation was given (`it`), and of the app (`app`), each by its name
// in Blood. `now` answers at once, `wait` is waited for.
const now = {
  publish: ({ it }, args) => it.publish(...args),
  push: ({ it }, args) => it.push(...args),
  "files.write": ({ it }, args) => it.files.write(...args),
  "files.remove": ({ it }, args) => it.files.remove(...args),
  uuid: () => crypto.randomUUID(),
  "url.origin": (_, [url]) => new URL(url).origin,
};
const reads = {
  "app.files.read": ({ app }, args) => app.files.read(...args),
  "app.files.bytes": ({ app }, args) => app.files.readBytes(...args),
  "app.files.list": ({ app }, args) => app.files.list(...args),
  "app.files.stat": ({ app }, args) => app.files.stat(...args),
  "app.search.upsert": ({ app }, args) => app.searchIndex.upsert(...args),
  "app.search.delete": ({ app }, args) => app.searchIndex.delete(...args),
  "app.search.query": ({ app }, args) => app.searchIndex.query(...args),
  "app.search.status": ({ app }) => app.searchIndex.status(),
  "request.text": ({ it }) => it.text(),
};
const steps = {
  fetch: async (job, args) => {
    const r = await job.fetch(...args);
    return { status: r.status, headers: Object.fromEntries(r.headers), body: r.body, blob: r.blob };
  },
};
for (const name of ["call", "read", "invoke", "publish", "push", "members", "people", "presence", "sleep"]) {
  steps[name] = (job, args) => job[name](...args);
}
for (const group of ["files", "ai"]) {
  const names = { files: ["read", "list", "stat", "write", "writeBatch", "remove"], ai: ["text", "decide", "image", "video"] }[group];
  for (const name of names) steps[`${group}.${name}`] = (job, args) => job[group][name](...args);
}

/** Thrown through the module to end a call that asked for what it may not. */
class Refused extends Error {}
/** Unwinds a job's body from the step it has not taken yet. */
const STOPPED = new Error("this step is not taken yet");
/** What ends a call from inside the module: a trap, a refusal, a wait where none may be. */
const ended = (e) => e instanceof WebAssembly.RuntimeError || e instanceof Refused || e instanceof WebAssembly.SuspendError;

class Instance {
  #memory;
  #first;
  #stack;
  #held = null;
  #thrown = null;
  #faults = [];
  #attached = [];
  #why = null;
  /** The operations the module named. */
  named = [];

  constructor() {
    const { exports } = new WebAssembly.Instance(wasm, { env: this.#imports() });
    exports.__wasm_call_ctors?.();
    this.exports = exports;
    this.#memory = exports.memory;
    this.#stack = exports.__stack_pointer.value;
    // the stack is below the data, and the heap above it (build.py)
    this.#first = new Uint8Array(this.#memory.buffer).slice(this.#stack, exports.__heap_base.value);
    this.promising = WebAssembly.promising(exports.app);
  }

  get size() {
    return this.#memory.buffer.byteLength;
  }

  /** A call of its own: `{ ask, name, kind, input, app, it }`. */
  begin(call) {
    new Uint8Array(this.#memory.buffer).set(this.#first, this.#stack);
    this.exports.__stack_pointer.value = this.#stack;
    this.call = call;
    this.#held = null;
    this.#thrown = null;
    this.#faults = [];
    this.#attached = [];
    this.#why = null;
    this.answer = undefined;
    this.refusal = null;
  }

  /** What the call answered, or throws why it did not. */
  end() {
    if (this.refusal === null) return this.call.kind === FETCH ? response(this.answer, this.#attached[0]) : this.answer;
    // an error of the platform's that the app only handed on is thrown as itself
    throw this.#faults.find((e) => messageOf(e) === this.refusal) ?? refused(this.refusal);
  }

  /** What left the module as an exception: a trap, in words if it has any. */
  trapped(e) {
    if (e instanceof Refused) return new Error(e.message);
    if (!(e instanceof WebAssembly.RuntimeError)) return new Error("a mutation is synchronous: it may not wait for files, search or a step");
    const at = this.exports.__blood_last_trap_ptr?.();
    const kind = at ? new DataView(this.#memory.buffer).getUint32(at, true) : 0;
    return new Error(`the app stopped: ${this.#why ?? TRAPS[kind] ?? e.message}`);
  }

  #range(ptr, len) {
    return new Uint8Array(this.#memory.buffer, ptr >>> 0, len >>> 0);
  }

  #text(ptr, len) {
    return decoder.decode(this.#range(ptr, len));
  }

  #hold(value) {
    if (value === undefined || value === null) return NONE;
    const bytes = value instanceof Uint8Array ? value : value instanceof ArrayBuffer ? new Uint8Array(value) : encoder.encode(JSON.stringify(value));
    this.#held = bytes;
    return bytes.length;
  }

  #failed(e) {
    this.#thrown = e;
    this.#faults.push(e);
    return FAILED;
  }

  #args(ptr, len) {
    const attached = this.#attached;
    this.#attached = [];
    const text = this.#text(ptr, len);
    return attached.length === 0 ? JSON.parse(text) : JSON.parse(text, (_, v) => (v !== null && typeof v === "object" && Object.hasOwn(v, "$bytes") ? attached[v.$bytes] : v));
  }

  #binds(ptr, len) {
    const bytes = this.#range(ptr, len);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
    const out = [];
    for (let at = 0; at < bytes.length; ) {
      const tag = bytes[at++];
      if (tag === TAG_NULL) {
        out.push(null);
      } else if (tag === TAG_NUMBER) {
        out.push(view.getFloat64(at, true));
        at += 8;
      } else {
        const n = view.getUint32(at, true);
        at += 4;
        const held = bytes.slice(at, at + n);
        out.push(tag === TAG_TEXT ? decoder.decode(held) : held);
        at += n;
      }
    }
    return out;
  }

  #wait(ptr, len, args, n) {
    const { call } = this;
    const name = this.#text(ptr, len);
    const step = call.kind === JOB ? steps[name] : undefined;
    const read = reads[name];
    if (!step && !read) throw new Refused(`an app has no ${name}${steps[name] ? " but in a job" : ""}`);
    let pending;
    try {
      pending = Promise.resolve(step ? step(call.it, this.#args(args, n)) : read(call, this.#args(args, n)));
    } catch (e) {
      return this.#failed(e);
    }
    const settled = pending.then((v) => this.#hold(v), (e) => this.#failed(e));
    return step ? this.#taken(settled) : settled;
  }

  /** A step's answer; or, where it was not taken yet, the body's end. */
  async #taken(settled) {
    let code;
    settled.then((v) => (code = v));
    for (let turn = 0; turn < SETTLED_TURNS && code === undefined; turn++) await null;
    if (code === undefined) throw STOPPED;
    return code;
  }

  #imports() {
    return {
      a_ask: () => this.call.ask,
      a_asked: (what) => {
        const { name, input, it } = this.call;
        if (what === WHAT_NAME) return this.#hold(encoder.encode(name));
        return this.#hold(what === WHAT_INPUT ? input ?? {} : caller(it));
      },
      a_named: (ptr, len, kind) => {
        const name = this.#text(ptr, len);
        if (this.named.some(([other]) => other === name)) throw new Error(`the app has two operations named ${name}: give one another name`);
        this.named.push([name, kind]);
      },
      a_answer: (ptr, len) => {
        this.answer = JSON.parse(this.#text(ptr, len));
      },
      a_refuse: (ptr, len) => {
        this.refusal = this.#text(ptr, len);
      },
      a_taken: (ptr, len) => {
        const held = this.#held;
        this.#held = null;
        if (held?.length !== len) throw new Error("app.mjs: what the module takes is not what is held for it");
        this.#range(ptr, len).set(held);
      },
      a_thrown: () => this.#hold(encoder.encode(messageOf(this.#thrown))),
      a_fault: () => this.#hold(fault(this.#thrown)),
      a_attach: (ptr, len) => {
        this.#attached.push(this.#range(ptr, len).slice());
      },
      a_call: (ptr, len, args, n) => {
        const name = this.#text(ptr, len);
        if (!now[name]) throw new Refused(`an app has no ${name}`);
        try {
          return this.#hold(now[name](this.call, this.#args(args, n)));
        } catch (e) {
          return this.#failed(e);
        }
      },
      a_wait: new WebAssembly.Suspending((...args) => this.#wait(...args)),
      a_sql: (ptr, len, binds, n) => {
        try {
          return this.#hold(this.call.app.ctx.storage.sql.exec(this.#text(ptr, len), ...this.#binds(binds, n)).toArray());
        } catch (e) {
          return this.#failed(e);
        }
      },
      a_now: () => Date.now(),
      a_random: (ptr, len) => {
        const bytes = new Uint8Array(len);
        crypto.getRandomValues(bytes);
        this.#range(ptr, len).set(bytes);
      },
      a_console: (ptr, len) => {
        console.log(this.#text(ptr, len));
      },
      a_broken: (ptr, len) => {
        this.#why = this.#text(ptr, len);
      },
    };
  }
}

/** An app's refusal; one JavaScript would have thrown itself (text.blood, `type_error`) by its name. */
function refused(says) {
  return says.startsWith("TypeError: ") ? new TypeError(says.slice(11)) : new Error(says);
}

/** What a failure of the platform's was, beyond its words (search.blood, `Fault`): each only as the type it is there. */
function fault(e) {
  const as = (type, v) => (typeof v === type ? v : null);
  return { name: as("string", e?.name), code: as("string", e?.code), status: as("number", e?.status), cleared: e?.cleared ? true : null, fence: as("number", e?.fence), retry_after_ms: as("number", e?.retry_after_ms) };
}

/** A route's answer (route.blood). */
function response({ status, headers }, body) {
  return new Response(body?.length ? body : null, { status, headers });
}

function messageOf(e) {
  return e instanceof Error ? e.message : String(e);
}

/** Who calls, as call.blood and job.blood read it. */
function caller(it) {
  const { principal, agent, role, run, attempt, via, fragment, door, inbox } = it;
  return { principal, agent, role, run, attempt, via, fragment, door, inbox };
}

const spare = [];

function taken(call) {
  const instance = spare.pop() ?? new Instance();
  instance.begin(call);
  return instance;
}

function given(instance) {
  if (spare.length < SPARE_MAX && instance.size <= SPARE_MAX_BYTES) spare.push(instance);
}

/** A call that may not wait. */
function run(call) {
  const instance = taken(call);
  try {
    instance.exports.app();
    return instance.end();
  } catch (e) {
    throw ended(e) ? instance.trapped(e) : e;
  } finally {
    given(instance);
  }
}

/** A call that may wait. */
async function runAsync(call) {
  const instance = taken(call);
  try {
    await instance.promising();
    return instance.end();
  } catch (e) {
    if (e !== STOPPED) throw ended(e) ? instance.trapped(e) : e;
  } finally {
    given(instance);
  }
  // a job's body stops at the step it has not taken: it never answers
  return new Promise(() => {});
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.transactionSync(() => run({ ask: ASK.start, app: this }));
  }
}

const first = new Instance();
first.begin({ ask: ASK.names });
first.exports.app();
for (const [name, kind] of first.named) {
  const method = {
    [MUTATION]: function (input, it) { return run({ ask: ASK.run, name, kind, input, it, app: this }); },
    [QUERY]: function (input, it) { return runAsync({ ask: ASK.run, name, kind, input, it, app: this }); },
    [JOB]: function (input, it) { return runAsync({ ask: ASK.run, name, kind, input, it, app: this }); },
    [FETCH]: function (request) {
      const input = { method: request.method, url: request.url, headers: Object.fromEntries(request.headers) };
      return runAsync({ ask: ASK.run, name, kind, input, it: request, app: this });
    },
  }[kind];
  Object.defineProperty(App.prototype, name, { value: method, writable: true, configurable: true });
}
given(first);
