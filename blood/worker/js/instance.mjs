// One instance of the Wasm module: its memory, its activations and the
// functions it imports. A trap ends it (`trapped`); serve.mjs then makes
// another.

import { Activations, DROPPED } from "./activations.mjs";
import { cellImports } from "./cells.mjs";
import { Memory, encoded } from "./memory.mjs";
import { Owned, Scope } from "./scope.mjs";
import { socketImports } from "./sockets.mjs";
import { storageImports } from "./storage.mjs";
import { streamImports } from "./streams.mjs";
import { taskImports } from "./tasks.mjs";
import { said, valueImports } from "./values.mjs";

/** Thrown through an object's export once it serves: its frame stays. */
const SERVED = new Error("served");
const ASK_EVENT = 0;
const ASK_END = 1;
const NO_TASK = 0n;
/** What V8 says of the instruction Blood's traps end in. */
const UNREACHABLE = "unreachable";

/** The Worker, or one object: the state its export made, and its values. */
class Root {
  scope = new Scope();
  stack = null;
  entry = 0;
  env = 0;

  constructor(vm, name) {
    this.vm = vm;
    this.name = name;
  }
}

export class Instance {
  /** What ended it; null while it is good. */
  dead = null;
  /** The program's own words for the promise it broke, if it said them. */
  why = null;
  locks = new Map();
  signals = new Map();
  /** What lives as long as the instance: `worker.local`'s cells. */
  isolate = new Owned();
  activations = new Activations(this);
  #promising = new Map();
  #names = 0;
  #ended;

  /**
   * `stack` is each activation's bytes; `tls` says where the linker put the
   * thread-locals (build.py); `paint` marks new stacks, to measure them.
   */
  constructor(module, { stack, tls, paint = false }) {
    this.stackBytes = stack;
    this.tls = tls;
    this.paint = paint;
    const { exports } = new WebAssembly.Instance(module, { env: this.#imports(module) });
    this.exports = exports;
    this.memory = new Memory(exports.memory);
    // as the module has them, before anything ran
    this.freshLocals = this.memory.bytes(tls.image, tls.size);
    this.activations.attach();
    if (exports.__wasm_call_ctors) this.system(() => exports.__wasm_call_ctors());
    this.#ended = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((root) => this.end(root)) : null;
  }

  #imports(module) {
    const all = {
      w_resumed: (id) => this.activations.resumed(id),
      w_serve: (cb, env) => {
        const a = this.activations.current;
        const { root } = a.r;
        root.entry = cb;
        root.env = env;
        this.activations.settle(a);
        throw SERVED;
      },
      w_event_count: () => this.activations.current.event.length,
      w_event: (i) => this.handle(this.activations.current.event[i]),
      w_event_task: () => this.activations.current.task,
      w_answer: (value) => {
        this.activations.current.answer = this.value(value);
      },
      w_refuse: (ptr, len) => {
        const a = this.activations.current;
        const says = this.text(ptr, len);
        // an error of JavaScript's that Blood only passed on goes on as itself
        a.refusal = { says, error: a.lastSaid?.text === says ? a.lastSaid.value : new Error(says) };
      },
      w_task: (holder, raw) => this.#task(this.value(holder), raw),
      w_callback: (ptr, len) => {
        const name = this.text(ptr, len);
        const { root } = this.activations.current.r;
        return this.handle((...args) => this.ask(root, [name, ...args]));
      },
      ...taskImports(this),
      ...cellImports(this),
      ...valueImports(this),
      ...streamImports(this),
      ...storageImports(this),
      ...socketImports(this),
    };
    const wanted = WebAssembly.Module.imports(module).map((i) => i.name);
    const missing = wanted.filter((name) => !all[name]);
    if (missing.length > 0) throw new Error(`the Worker's host has no ${missing.join(", ")}`);
    return Object.fromEntries(wanted.map((name) => [name, all[name]]));
  }

  // Memory, values and functions, as the imports use them

  text(ptr, len) {
    return this.memory.text(ptr, len);
  }

  /** A number for `value`, for as long as the current event lasts. */
  handle(value) {
    return this.handleOf(this.activations.current, value);
  }

  handleOf(a, value) {
    return a.scope.values.add(value);
  }

  value(id) {
    return this.valueOf(this.activations.current, id);
  }

  valueOf(a, id) {
    const { values } = a.scope;
    if (values.has(id)) return values.get(id);
    const kept = a.r.root?.scope.values;
    if (kept?.has(id)) return kept.get(id);
    throw new Error("a JavaScript value of an event that is over: `keep` one that outlives its event");
  }

  values(ptr, n) {
    return this.valuesOf(this.activations.current, ptr, n);
  }

  valuesOf(a, ptr, n) {
    return Array.from(this.memory.words(ptr, n), (id) => this.valueOf(a, id));
  }

  free(id) {
    const a = this.activations.current;
    a.scope.values.drop(id);
    a.r.root?.scope.values.drop(id);
  }

  /** Bytes for Blood to take next; their length. */
  hold(bytes) {
    return this.holdFor(this.activations.current, bytes);
  }

  holdText(text) {
    return this.hold(encoded(text));
  }

  holdFor(a, bytes) {
    a.out = bytes;
    return bytes.length;
  }

  function(index) {
    return this.exports.__indirect_function_table.get(index);
  }

  promising(index) {
    const had = this.#promising.get(index);
    if (had) return had;
    const made = WebAssembly.promising(this.function(index));
    this.#promising.set(index, made);
    return made;
  }

  /** A name nothing else of this instance has. */
  named() {
    this.#names += 1;
    return this.#names;
  }

  owned() {
    return this.activations.current.scope.owned;
  }

  /** Has `thing` live as long as the current object does. */
  keep(thing) {
    this.activations.current.r.root.scope.owned.own(thing);
  }

  /** A call no event makes, on the linker's own stack. */
  system(call) {
    const { system } = this.activations;
    const { sp } = system;
    try {
      return this.activations.enter(system, call);
    } finally {
      system.sp = sp;
    }
  }

  // Objects and their events

  /**
   * Runs an object's export until it serves. Its state stays where it is, on
   * the stack that ran it. `holder` is what the state is let go with, once it
   * is garbage.
   */
  begin(name, args, holder) {
    const root = new Root(this, name);
    const a = this.activations.begin(root, root.scope, null);
    a.held = 1;
    try {
      this.activations.enter(a, () => this.exports[name](...args.map((v) => this.handleOf(a, v))));
    } catch (e) {
      if (e !== SERVED) {
        this.trapped(e);
        throw e;
      }
      root.stack = a;
      if (holder) this.#ended?.register(holder, root);
      return root;
    }
    throw new Error(`${name} returned without serving`);
  }

  /** The object is gone: drops its state, and what it kept. */
  end(root) {
    if (this.dead || !root.stack) return;
    const a = root.stack;
    root.stack = null;
    this.collected(() => {
      this.activations.unsettle(a);
      this.activations.enter(a, () => this.function(root.entry)(ASK_END, root.env));
      a.r.owned?.leave();
      this.activations.finish(a);
    });
  }

  /** Lets go of what V8 collected. Nobody asked, so nobody hears of a trap in it but the log. */
  collected(letGo) {
    try {
      letGo();
    } catch (e) {
      this.trapped(e);
    }
  }

  /**
   * Brings `event` to an object; its answer, once there is one. An abort of
   * `signal` ends it at once, unless work goes on after it.
   */
  ask(root, event, { task = NO_TASK, scope = null, signal = null } = {}) {
    if (this.dead) return Promise.reject(this.dead);
    const a = this.activations.begin(root, scope);
    a.event = event;
    a.task = task;
    return new Promise((resolve, reject) => {
      a.r.fail = reject;
      if (signal) this.#heed(signal, new WeakRef(a));
      this.#run(a, root).then(
        () => {
          const { answer, refusal } = a;
          this.activations.finish(a);
          if (refusal) reject(refusal.error);
          else resolve(answer);
        },
        (e) => {
          if (e !== DROPPED) this.trapped(e);
          reject(e);
        },
      );
    });
  }

  /**
   * The runtime may hold the signal, and so this listener, for longer than
   * the request: `it` is weak, and here, where no closure has `a` itself.
   */
  #heed(signal, it) {
    signal.addEventListener("abort", () => this.#cancel(it.deref(), signal.reason));
  }

  /**
   * The runtime lets go of a request whose client went away, and never
   * resumes it; but it does not say so to a promise. Without this its memory
   * comes back too, once V8 collects it, which may be a thousand requests on.
   */
  #cancel(a, reason) {
    // with a task the runtime still runs the request, to the task's end
    if (this.dead || !a || a.r.over || a.scope.owned.users > 1) return;
    const { fail } = a.r;
    this.activations.drop(a);
    fail(reason);
  }

  #run(a, root) {
    try {
      return this.activations.enter(a, () => this.promising(root.entry)(ASK_EVENT, root.env));
    } catch (e) {
      return Promise.reject(e);
    }
  }

  /** `ask`, for a method that answers at once: Blood may not wait in it. */
  askNow(root, event) {
    const a = this.activations.begin(root, null);
    a.event = event;
    a.held = 1;
    try {
      this.activations.enter(a, () => this.function(root.entry)(ASK_EVENT, root.env));
    } catch (e) {
      this.trapped(e);
      throw e;
    }
    const { answer, refusal } = a;
    this.activations.finish(a);
    if (refusal) throw refusal.error;
    return answer;
  }

  /** Work that goes on after its event: `wait_until`, `spawn`. */
  #task(holder, raw) {
    const { r, scope } = this.activations.current;
    // the event is not over before the task is
    scope.owned.users += 1;
    const done = Promise.resolve()
      .then(() => this.ask(r.root, [], { task: raw, scope }))
      .catch((e) => {
        if (this.dead) return;
        console.error(said(e));
      })
      .finally(() => {
        if (!this.dead) scope.owned.leave();
      });
    holder?.waitUntil(done);
  }

  /**
   * An exception left Blood: a trap, or a broken promise of this runtime's.
   * What the instance's memory holds cannot be trusted after, so all that is
   * under way in it fails, and it is not used again (workers-rs does so).
   */
  trapped(e) {
    if (this.dead) return;
    this.dead = e;
    const why = this.why ?? this.#trapSaid(e);
    // the stack begins with the message
    const says = e?.stack ?? said(e);
    console.error("Critical", why ? `${why}: ${says}` : says);
    const live = [...this.activations.live];
    this.activations.live.clear();
    for (const r of live) r.fail?.(e);
  }

  /** Blood's own words for a trap it made itself, where the module has them. */
  #trapSaid(e) {
    if (e?.message !== UNREACHABLE) return null;
    const at = this.exports.__blood_last_trap_ptr?.();
    if (!at) return null;
    const [code, , ptr, len] = this.memory.words(at, 4);
    if (code === 0 || len === 0) return code === 0 ? null : `trap ${code}`;
    return this.text(ptr, len);
  }

  stats() {
    const { live, stacks, peak } = this.activations;
    const objects = [...live].filter((r) => r.root?.stack?.r === r).length;
    return {
      memory: this.memory.size,
      objects,
      live: live.size - objects,
      peak,
      stacks: stacks.made,
      spare: stacks.spare,
      stackBytes: this.stackBytes,
      localBytes: this.tls.size,
      deepest: this.paint ? this.activations.deepest() : null,
      locks: this.locks.size,
      signals: this.signals.size,
    };
  }
}
