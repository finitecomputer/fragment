// Many calls into one Wasm instance at once. Blood is synchronous: a call
// that waits suspends its whole Wasm stack (JSPI). V8 keeps the frames, but
// two things of a stack are in linear memory, and V8 does not know them:
// the shadow stack, and Blood's thread-locals. Each activation has its own
// of both, and `switchTo` puts them in place (stacks.mjs, locals.mjs).
//
// An activation comes back from a wait in a microtask of V8's, and other
// microtasks may run between the wait's promise and that. So Blood says so
// itself: the first thing it does is `Host.resumed(activation)`.

import { arenaBlocks } from "./arena.mjs";
import { Locals } from "./locals.mjs";
import { Numbers, Scope } from "./scope.mjs";
import { Place, Stacks } from "./stacks.mjs";

/** Thrown through an activation's frames to end them; Blood has no handler. */
export const DROPPED = Symbol("this activation was dropped");

const LAST_ID = 0x7fffffff;

/**
 * An activation's memory and what it holds of others: no way back to the
 * activation, so that the collector can tell when nothing will resume it.
 */
class Resources {
  constructor(id, place, root, owned) {
    this.id = id;
    /** Its part of a stack; an object's that serves has none. */
    this.place = place;
    this.root = root;
    this.owned = owned;
    this.locals = null;
    /** An object's, once it serves. */
    this.state = null;
    /** Made with the first it takes. */
    this.locks = null;
    this.over = false;
    this.fail = null;
    /** Its place in `live`. */
    this.at = 0;
  }
}

/** One call into Blood, from its start to its end. */
export class Activation {
  constructor(resources, scope, parent) {
    this.r = resources;
    this.scope = scope;
    this.parent = parent;
    /** Made with its first branch. */
    this.children = null;
    /** Above 0 while this may not wait: a transaction, a method that answers at once. */
    this.held = 0;
    this.waiting = false;
    this.cancel = null;
    /** Ends the wait of a branch, and whether it was dropped there. */
    this.leave = null;
    this.left = false;
    /** What it began and is to wait for, and what comes after. */
    this.begun = null;
    this.after = null;
    // a result on its way: a wait's code, what was thrown, bytes to take
    this.code = 0;
    this.thrown = undefined;
    this.out = null;
    this.lastSaid = null;
    // what it was asked, and what it answers
    this.event = NOTHING;
    this.task = 0n;
    this.answer = undefined;
    this.refusal = null;
  }

  get id() {
    return this.r.id;
  }
}

const NOTHING = [];

/** What an import that may wait answers when it does (host.blood). */
const WAITS = -4;

const failure = (a, { failed, fault }, thrown) => {
  a.thrown = thrown;
  return fault?.(thrown) ?? failed;
};

/** `go` with as many parameters as the import has: V8 calls that one directly. */
const TAKING = [
  (go) => () => go(),
  (go) => (a) => go(a),
  (go) => (a, b) => go(a, b),
  (go) => (a, b, c) => go(a, b, c),
  (go) => (a, b, c, d) => go(a, b, c, d),
  (go) => (a, b, c, d, e) => go(a, b, c, d, e),
];

export class Activations {
  #vm;
  #next = 1;
  /** Whose thread-locals the window holds. */
  #window = null;
  #locals = null;
  #sp = null;
  #limits = null;
  #collected;
  // Those on their way back from a wait, by id: nearly always one.
  #woken = null;
  #waking = new Map();
  /** Every `Resources` that is not over. */
  #live = [];
  numbers = new Numbers();
  current = null;
  peak = 0;

  constructor(vm) {
    this.#vm = vm;
    this.stacks = new Stacks(vm);
    this.#collected = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((r) => vm.collected(() => this.#letGo(r))) : null;
  }

  /** Once the module is instantiated: its imports are made before. */
  attach() {
    const { exports, memory, tls } = this.#vm;
    this.#sp = exports.__stack_pointer;
    this.#limits = exports.__set_stack_limits ?? null;
    this.#locals = new Locals(memory, tls);
    // the linker's stack, for calls no event makes: `blood_alloc`, a drop
    const top = this.#sp.value;
    const stack = { base: 0, top, on: null };
    stack.on = new Place(stack, null);
    this.system = new Activation(new Resources(0, stack.on, null, null), new Scope(this.numbers), null);
    this.system.held = 1;
  }

  get live() {
    return this.#live;
  }

  /**
   * A new activation of `root`; without a scope, of an event of its own.
   * One that `settles` leaves an object's state on its stack.
   */
  begin(root, scope, parent = null, settles = false) {
    const own = scope ?? new Scope(this.numbers);
    if (scope && !parent) scope.owned.users += 1;
    const id = this.#next;
    this.#next = id === LAST_ID ? 1 : id + 1;
    const place = settles ? this.stacks.takeAlone() : this.stacks.take(parent?.r.place);
    const r = new Resources(id, place, root, parent ? null : own.owned);
    const a = new Activation(r, own, parent);
    if (parent) {
      a.held = parent.held;
      (parent.children ??= new Set()).add(a);
    }
    r.at = this.#live.length;
    this.#live.push(r);
    if (this.#live.length > this.peak) this.peak = this.#live.length;
    this.#collected?.register(a, r, r);
    return a;
  }

  /** The object made by `a` serves: its state stays, and `a` has no stack. */
  settle(a) {
    a.r.state = this.stacks.settle(a.r.place, this.#sp.value);
    a.r.place = null;
  }

  /** A stack for `a` again, to let its state go. */
  unsettle(a) {
    a.r.place = this.stacks.take();
  }

  /** Runs `call` as `a`, until it returns or first waits. */
  enter(a, call) {
    const before = this.current;
    if (before) before.r.place.sp = this.#sp.value;
    this.#switchTo(a);
    try {
      return call();
    } finally {
      if (before && !before.r.over) this.#switchTo(before);
      else this.current = null;
    }
  }

  #switchTo(a) {
    const { r } = a;
    const left = this.#window;
    if (left !== r) {
      if (left && !left.over) left.locals = this.#locals.kept();
      const { locals } = r;
      this.#locals.put(locals ?? this.#locals.fresh);
      if (locals) {
        r.locals = null;
        this.#locals.done(locals);
      }
      this.#window = r;
    }
    const { place } = r;
    this.stacks.bring(place);
    this.#sp.value = place.sp;
    if (this.#limits) this.#limits(place.stack.top, place.stack.base);
    this.current = a;
  }

  /**
   * An import that may wait. `start` gives its code, or a promise of it, or
   * of what `read` makes the code of. Then the import answers `WAITS`, and
   * Blood calls `wait` at once. `failed` is the code of one that failed, but
   * where `fault` has another for what was thrown.
   */
  begins(name, failed, start, read = null, fault = null) {
    const after = { failed, read, fault };
    const go = (b, c, d, e, f) => {
      const a = this.current;
      if (a.held > 0) throw new Error(`${name} waits, inside a call that may not: a constructor, a transaction, or a method that answers at once`);
      let given;
      try {
        given = start(a, b, c, d, e, f);
      } catch (thrown) {
        return failure(a, after, thrown);
      }
      if (!(given instanceof Promise)) return given;
      a.begun = given;
      a.after = after;
      return WAITS;
    };
    return TAKING[start.length - 1](go);
  }

  /**
   * The one import that waits, for what `a` began last: V8 suspends `a`
   * until the promise is settled. What there is to write goes to `out`, once
   * its stack is its own again. The code is there for `resumed`.
   */
  wait(out, room) {
    const a = this.current;
    const { begun, after } = a;
    const { place } = a.r;
    a.begun = null;
    place.sp = this.#sp.value;
    this.stacks.guard(place);
    this.current = null;
    a.waiting = true;
    place.waits = true;
    const back = begun.then((value) => {
      // it has left, or what it was to be written to is another's by now
      if (a.left) return 0;
      if (a.r.over) return this.#back(a, after.failed);
      if (after.read === null) return this.#back(a, value);
      try {
        this.stacks.bring(place);
        return this.#back(a, after.read(a, value, out, room));
      } catch (thrown) {
        return this.#back(a, failure(a, after, thrown));
      }
    }, (thrown) => (a.left ? 0 : this.#back(a, failure(a, after, thrown))));
    if (a.parent === null) return back;
    return new Promise((resolve) => {
      a.leave = resolve;
      back.then(resolve);
    });
  }

  #back(a, code) {
    a.code = code;
    a.waiting = false;
    a.r.place.waits = false;
    a.cancel = null;
    a.leave = null;
    if (this.#woken === null) this.#woken = a;
    else this.#waking.set(a.r.id, a);
    return a.r.id;
  }

  #wakes(id) {
    const a = this.#woken;
    if (a !== null && a.r.id === id) {
      this.#woken = null;
      return a;
    }
    const other = this.#waking.get(id);
    if (!other) throw new Error(`Blood resumed activation ${id}, which is not on its way back`);
    this.#waking.delete(id);
    return other;
  }

  /** Blood is back from a wait, and says so before anything else (waits.py). */
  resumed(id) {
    const a = this.#wakes(id);
    if (a.r.over || this.#vm.dead) throw DROPPED;
    this.#switchTo(a);
    return a.code;
  }

  /** It returned: what it had is free. */
  finish(a) {
    if (a.r.over) return;
    if (a.r.place) this.stacks.guard(a.r.place);
    a.parent?.children.delete(a);
    this.#letGo(a.r);
  }

  /**
   * It will never run again, wherever it waits, and what it runs neither.
   * Where its request goes on (`leaves`), as when it lost a `select`, it is
   * resumed at once, only to be thrown out by `resumed`: V8 has its Wasm stack
   * back then. Left where it waits it keeps that until it is collected, and
   * each new one is mapped anew.
   */
  drop(a, leaves = false) {
    if (a.r.over) return;
    if (a.children) for (const child of [...a.children]) this.drop(child, leaves);
    a.cancel?.();
    a.parent?.children.delete(a);
    this.#letGo(a.r);
    const { leave } = a;
    if (!leaves || leave === null || this.#vm.dead) return;
    a.left = true;
    leave(this.#back(a, 0));
  }

  #letGo(r) {
    if (r.over) return;
    r.over = true;
    this.#leaves(r);
    this.#collected?.unregister(r);
    if (this.#vm.dead) return;
    if (r.locks) for (const lock of [...r.locks]) lock.release();
    this.#freeArena(r);
    if (r.place) this.stacks.give(r.place);
    if (r.state) this.stacks.over(r.state);
    r.owned?.leave();
  }

  /** The last of `live` takes its place there. */
  #leaves(r) {
    const last = this.#live.pop();
    if (last === undefined || last === r) return;
    this.#live[r.at] = last;
    last.at = r.at;
  }

  /** An activation dropped inside `provide { std.mem.Arena }` leaves its arena. */
  #freeArena(r) {
    const { memory, exports } = this.#vm;
    const { locals } = r;
    let block = 0;
    if (this.#window === r) {
      block = this.#locals.arena(null);
      this.#window = null;
    } else if (locals) {
      block = this.#locals.arena(locals);
      r.locals = null;
      this.#locals.done(locals);
    }
    for (const at of arenaBlocks(memory, block)) this.#vm.system(() => exports.blood_free(at, 0));
  }

  /** The instance ended: what fails everything under way in it. */
  abandon() {
    const live = this.#live;
    this.#live = [];
    return live;
  }

  /** The most any stack has held, where stacks are painted (a test's). */
  deepest() {
    return this.stacks.deepest(this.#live.filter((r) => r.place).map((r) => r.place.stack));
  }
}
