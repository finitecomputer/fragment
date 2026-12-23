// Many calls into one Wasm instance at once. Blood is synchronous: a call
// that waits suspends its whole Wasm stack (JSPI). V8 keeps the frames, but
// two things of a stack are in linear memory, and V8 does not know them:
// the shadow stack, and Blood's thread-locals. Each activation has its own
// of both, and `switchTo` puts them in place.
//
// An activation comes back from a wait in a microtask of V8's, and other
// microtasks may run between the wait's promise and that. So Blood says so
// itself: the first thing it does is `Host.resumed(activation)`.

import { arenaBlocks } from "./arena.mjs";
import { Scope } from "./scope.mjs";
import { Stacks } from "./stacks.mjs";

/** Thrown through an activation's frames to end them; Blood has no handler. */
export const DROPPED = new Error("this activation was dropped");

/**
 * An activation's memory and what it holds of others: no way back to the
 * activation, so that the collector can tell when nothing will resume it.
 */
class Resources {
  constructor(id, stack, root, owned) {
    this.id = id;
    this.stack = stack;
    this.root = root;
    this.owned = owned;
    this.locals = null;
    /** An object's, once it serves. */
    this.state = null;
    this.locks = new Set();
    this.over = false;
    this.fail = null;
  }
}

/** One call into Blood, from its start to its end. */
export class Activation {
  constructor(resources, scope, parent) {
    this.r = resources;
    this.scope = scope;
    this.parent = parent;
    this.children = new Set();
    this.sp = 0;
    /** Above 0 while this may not wait: a transaction, a method that answers at once. */
    this.held = 0;
    this.waiting = false;
    this.cancel = null;
    // a result on its way: a wait's code, what was thrown, bytes to take
    this.code = 0;
    this.thrown = undefined;
    this.out = null;
    // what it was asked, and what it answers
    this.event = [];
    this.task = 0n;
    this.answer = undefined;
    this.refusal = null;
  }

  get id() {
    return this.r.id;
  }
}

export class Activations {
  #vm;
  #next = 1;
  #window = null;
  #collected;
  /** Id → activation, only while it is on its way back from a wait. */
  #waking = new Map();
  live = new Set();
  current = null;
  peak = 0;

  constructor(vm) {
    this.#vm = vm;
    this.stacks = new Stacks(vm);
    this.#collected = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((r) => vm.collected(() => this.#letGo(r))) : null;
  }

  /** Once the module is instantiated: its imports are made before. */
  attach() {
    // the linker's stack, for calls no event makes: `blood_alloc`, a drop
    const top = this.#vm.exports.__stack_pointer.value;
    this.system = new Activation(new Resources(0, { base: 0, top }, null, null), new Scope(), null);
    this.system.sp = top;
    this.system.held = 1;
  }

  /** A new activation of `root`; without a scope, of an event of its own. */
  begin(root, scope, parent = null) {
    const own = scope ?? new Scope();
    if (scope && !parent) scope.owned.users += 1;
    const id = this.#next;
    this.#next = id === 0x7fffffff ? 1 : id + 1;
    const r = new Resources(id, this.stacks.take(), root, parent ? null : own.owned);
    const a = new Activation(r, own, parent);
    a.sp = r.stack.top;
    a.held = parent ? parent.held : 0;
    if (parent) parent.children.add(a);
    this.live.add(r);
    this.peak = Math.max(this.peak, this.live.size);
    this.#collected?.register(a, r, r);
    return a;
  }

  /** The object made by `a` serves: its state stays, and `a` has no stack. */
  settle(a) {
    const { stack } = a.r;
    a.r.state = stack.keep(this.#vm.exports.__stack_pointer.value);
    a.r.stack = null;
    this.stacks.give(stack);
  }

  /** A stack for `a` again, to let its state go. */
  unsettle(a) {
    a.r.stack = this.stacks.take();
    a.sp = a.r.stack.top;
  }

  /** Runs `call` as `a`, until it returns or first waits. */
  enter(a, call) {
    const before = this.current;
    if (before) before.sp = this.#vm.exports.__stack_pointer.value;
    this.#switchTo(a);
    try {
      return call();
    } finally {
      if (before && !before.r.over) this.#switchTo(before);
      else this.current = null;
    }
  }

  #switchTo(a) {
    const { tls } = this.#vm;
    if (this.#window !== a.r) {
      const window = this.#vm.memory.range(tls.at, tls.size);
      const left = this.#window;
      if (left && !left.over) left.locals = window.slice();
      window.set(a.r.locals ?? this.#vm.freshLocals);
      this.#window = a.r;
    }
    this.#vm.exports.__stack_pointer.value = a.sp;
    this.#vm.exports.__set_stack_limits?.(a.r.stack.top, a.r.stack.base);
    this.current = a;
  }

  /**
   * An import that waits: `start` gives a promise of its code. Its result is
   * there for `resumed`; `failed` is the code of a promise that failed.
   */
  waits(name, failed, start) {
    return new WebAssembly.Suspending((...args) => {
      const a = this.current;
      if (a.held > 0) throw new Error(`${name} waits, inside a call that may not: a constructor, a transaction, or a method that answers at once`);
      a.sp = this.#vm.exports.__stack_pointer.value;
      if (a.r.stack) this.stacks.guard(a.r.stack);
      this.current = null;
      a.waiting = true;
      const back = (code, thrown) => {
        a.code = code;
        if (code === failed) a.thrown = thrown;
        a.waiting = false;
        a.cancel = null;
        this.#waking.set(a.id, a);
        return a.id;
      };
      let promise;
      try {
        promise = Promise.resolve(start(a, ...args));
      } catch (e) {
        promise = Promise.reject(e);
      }
      return promise.then((code) => back(code), (e) => back(failed, e));
    });
  }

  /** Blood is back from a wait, and says so before anything else. */
  resumed(id) {
    const a = this.#waking.get(id);
    this.#waking.delete(id);
    if (!a) throw new Error(`Blood resumed activation ${id}, which is not on its way back`);
    if (a.r.over || this.#vm.dead) throw DROPPED;
    this.#switchTo(a);
    return a.code;
  }

  /** It returned: what it had is free. */
  finish(a) {
    if (a.r.over) return;
    if (a.r.stack) this.stacks.guard(a.r.stack);
    a.parent?.children.delete(a);
    this.#letGo(a.r);
  }

  /** It will never run again, wherever it waits, and what it runs neither. */
  drop(a) {
    if (a.r.over) return;
    for (const child of [...a.children]) this.drop(child);
    a.cancel?.();
    a.parent?.children.delete(a);
    this.#letGo(a.r);
  }

  #letGo(r) {
    if (r.over) return;
    r.over = true;
    this.live.delete(r);
    this.#collected?.unregister(r);
    if (this.#vm.dead) return;
    for (const lock of [...r.locks]) lock.release();
    if (this.#window === r) this.#keepArena(r);
    this.#freeArena(r);
    if (r.stack) this.stacks.give(r.stack);
    if (r.state) this.stacks.over(r.state);
    r.owned?.leave();
  }

  /** The window holds the thread-locals of an activation that is over. */
  #keepArena(r) {
    const { tls } = this.#vm;
    r.locals = this.#vm.memory.range(tls.at, tls.size).slice();
    this.#window = null;
  }

  /** An activation dropped inside `provide { std.mem.Arena }` leaves its arena. */
  #freeArena(r) {
    const { tls, memory, exports } = this.#vm;
    if (tls.arena < 0 || !r.locals) return;
    const block = new DataView(r.locals.buffer, r.locals.byteOffset).getUint32(tls.arena, true);
    r.locals = null;
    for (const at of arenaBlocks(memory, block)) this.#vm.system(() => exports.blood_free(at, 0));
  }

  /** The most any stack has held, where stacks are painted (a test's). */
  deepest() {
    return this.stacks.deepest([...this.live].map((r) => r.stack).filter(Boolean));
  }
}
