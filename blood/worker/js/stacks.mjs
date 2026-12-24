// The shadow stacks that activations run on. One that is over leaves its
// stack to the next: Wasm memory never shrinks.
//
// Most activations wait, most of the time, and use a small part of their
// stack. So past `MANY` stacks one that waits gives its stack to another:
// what it has there is kept here, and is put back, to the same addresses,
// before anything runs that may look at it. Below that, nothing is moved.
// What is back from a wait looks at its stack only once `w_resumed` has
// returned, or this could not be: build.py says of a module whether that is
// so (`shares`, by waits.py), and one where it is not has a stack for each.

const ALIGN = 16;
/** Written at a stack's low end: it must still be there after. */
const GUARD = 64;
const GUARD_BYTE = 0xb5;
/** Four of them, as a number of 32 bits. */
const GUARD_WORD = 0xb5b5b5b5 | 0;
/** A stack that objects' states took more than a quarter of serves no event. */
const LEAST = 3 / 4;
/** So many stacks before one serves several at once, where they may. */
const MANY = 16;

/**
 * A stack for one activation after another. An object's state is where its
 * constructor left it, at the top of the stack that ran it; what is below
 * goes on as a stack, so an object costs its state and no stack.
 */
class Stack {
  /** The states above `top`, the lowest last. */
  #states = [];
  /** Whose words are in it now; null where nobody's are. */
  on = null;
  /** How many have their place in it, there now or kept apart. */
  users = 0;
  /** Whether it is among `Stacks`' own `all`, and `spare`. */
  serves = false;
  spare = false;

  constructor(base, bytes) {
    this.base = base;
    this.top = base + bytes;
  }

  get bytes() {
    return this.top - this.base;
  }

  /** What is above `at` is a state from now on. */
  keep(at) {
    const state = { on: this, top: this.top, over: false };
    this.#states.push(state);
    this.top = at;
    return state;
  }

  /** Nobody runs here: the room of states that are over comes back. */
  widen() {
    while (this.#states.at(-1)?.over) this.top = this.#states.pop().top;
  }
}

/** One activation's place in a stack: what is from `sp` to `top` is its own. */
export class Place {
  /** Its words, while another's are in the stack. */
  #apart = null;
  /** Whether nothing of it runs, so that its words may be moved. */
  waits = false;

  /** `under` is the place of what waits for this one, and which this one may look into. */
  constructor(stack, under) {
    this.stack = stack;
    this.under = under;
    this.top = stack.top;
    this.sp = stack.top;
  }

  get here() {
    return this.stack.on === this;
  }

  /** Out of the stack, for another. */
  leave(memory) {
    this.#apart = memory.bytes(this.sp, this.top - this.sp);
    this.stack.on = null;
  }

  back(memory) {
    if (this.stack.on) this.stack.on.leave(memory);
    memory.write(this.sp, this.#apart);
    this.#apart = null;
    this.stack.on = this;
  }

  /** Whether `stack` is that of this one, or of one under it. */
  stands(stack) {
    return this.stack === stack || (this.under !== null && this.under.stands(stack));
  }
}

export class Stacks {
  #vm;
  /** Those that serve events, and of them those with nobody's words. */
  #all = [];
  #spare = [];
  /** Where in `all` the last one was found that somebody left. */
  #turn = 0;
  made = 0;

  constructor(vm) {
    this.#vm = vm;
  }

  get spare() {
    return this.#spare.length;
  }

  /** A place for an activation that `under` waits for, if any does. */
  take(under = null) {
    const stack = this.#spare.pop() ?? this.#left(under) ?? this.#make();
    return this.#placed(stack, under);
  }

  /** A place in a stack that is nobody else's: a state may stay there. */
  takeAlone() {
    const i = this.#spare.findLastIndex((stack) => stack.users === 0);
    return this.#placed(i < 0 ? this.#make() : this.#spare.splice(i, 1)[0], null);
  }

  #placed(stack, under) {
    const place = new Place(stack, under);
    stack.spare = false;
    stack.on = place;
    stack.users += 1;
    return place;
  }

  /** One that somebody who waits left, once there are many. */
  #left(under) {
    const all = this.#all;
    if (!this.#vm.shares || all.length < MANY) return null;
    for (let tries = 0; tries < all.length; tries += 1) {
      this.#turn = (this.#turn + 1) % all.length;
      const stack = all[this.#turn];
      if (!stack.on?.waits || under?.stands(stack)) continue;
      stack.on.leave(this.#vm.memory);
      return stack;
    }
    return null;
  }

  /** Before `place`'s code runs, or is written to: its words are there, and those of all under it. */
  bring(place) {
    for (let it = place; it !== null; it = it.under) {
      if (it.here) continue;
      if (it.stack.spare) {
        it.stack.spare = false;
        this.#spare.splice(this.#spare.indexOf(it.stack), 1);
      }
      it.back(this.#vm.memory);
    }
  }

  /** What is in `place` is over. */
  give(place) {
    const { stack } = place;
    stack.users -= 1;
    if (!place.here) return;
    stack.on = null;
    this.#free(stack);
  }

  /** All of `place` above `at` is a state, and nobody runs there any more. */
  settle(place, at) {
    const state = place.stack.keep(at);
    this.give(place);
    return state;
  }

  /** The object is gone, and its state with it. */
  over(state) {
    state.over = true;
    if (!state.on.on) this.#free(state.on);
  }

  /** `stack` has nobody's words: it is for the next, unless too much of it is states. */
  #free(stack) {
    stack.widen();
    if (stack.bytes < this.#vm.stackBytes * LEAST) {
      if (stack.serves) this.#all.splice(this.#all.indexOf(stack), 1);
      stack.serves = false;
      return;
    }
    if (!stack.serves) this.#all.push(stack);
    stack.serves = true;
    if (!stack.spare) this.#spare.push(stack);
    stack.spare = true;
  }

  #make() {
    const size = this.#vm.stackBytes;
    const base = this.#vm.system(() => this.#vm.exports.blood_alloc(size, ALIGN)) >>> 0;
    if (base === 0 || base % ALIGN !== 0) throw new Error(`no memory for an activation's stack of ${size} bytes`);
    const painted = this.#vm.paint ? size : GUARD;
    this.#vm.memory.range(base, painted).fill(GUARD_BYTE);
    this.made += 1;
    const stack = new Stack(base, size);
    stack.serves = true;
    this.#all.push(stack);
    return stack;
  }

  /** A stack that ran past its end wrote over what is below: stop there. */
  guard({ stack }) {
    const words = this.#vm.memory.numbers(stack.base, GUARD);
    const from = stack.base / 4;
    let other = 0;
    for (let i = 0; i < GUARD / 4; i += 1) other |= words[from + i] ^ GUARD_WORD;
    if (other !== 0) throw new WebAssembly.RuntimeError(`stack overflow: an activation used more than its ${stack.bytes} bytes`);
  }

  /** The most that any of `live`, or any spare one, has held, where they are painted. */
  deepest(live) {
    const held = ({ base, bytes }) => {
      const past = this.#vm.memory.range(base + GUARD, bytes - GUARD);
      const first = past.findIndex((b) => b !== GUARD_BYTE);
      return first < 0 ? 0 : past.length - first;
    };
    return Math.max(0, ...[...this.#spare, ...live].map(held));
  }
}
