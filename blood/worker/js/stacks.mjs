// The shadow stacks that activations run on. One that is over leaves its
// stack to the next: Wasm memory never shrinks.

const ALIGN = 16;
/** Written at a stack's low end: it must still be there after. */
const GUARD = 64;
const GUARD_BYTE = 0xb5;
/** A stack that objects' states took more than a quarter of serves no event. */
const LEAST = 3 / 4;

/**
 * A stack for one activation after another. An object's state is where its
 * constructor left it, at the top of the stack that ran it; what is below
 * goes on as a stack, so an object costs its state and no stack.
 */
class Stack {
  /** The states above `top`, the lowest last. */
  #states = [];
  used = false;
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

export class Stacks {
  #vm;
  #spare = [];
  made = 0;

  constructor(vm) {
    this.#vm = vm;
  }

  get spare() {
    return this.#spare.length;
  }

  take() {
    const stack = this.#spare.pop() ?? this.#make();
    stack.spare = false;
    stack.used = true;
    return stack;
  }

  /** Nobody runs on it any more. */
  give(stack) {
    stack.used = false;
    stack.widen();
    if (stack.spare || stack.bytes < this.#vm.stackBytes * LEAST) return;
    stack.spare = true;
    this.#spare.push(stack);
  }

  /** The object is gone, and its state with it. */
  over(state) {
    state.over = true;
    if (!state.on.used) this.give(state.on);
  }

  #make() {
    const size = this.#vm.stackBytes;
    const base = this.#vm.system(() => this.#vm.exports.blood_alloc(size, ALIGN)) >>> 0;
    if (base === 0 || base % ALIGN !== 0) throw new Error(`no memory for an activation's stack of ${size} bytes`);
    const painted = this.#vm.paint ? size : GUARD;
    this.#vm.memory.range(base, painted).fill(GUARD_BYTE);
    this.made += 1;
    return new Stack(base, size);
  }

  /** A stack that ran past its end wrote over what is below: stop there. */
  guard(stack) {
    const low = this.#vm.memory.range(stack.base, GUARD);
    if (low.some((b) => b !== GUARD_BYTE)) throw new WebAssembly.RuntimeError(`stack overflow: an activation used more than its ${stack.bytes} bytes`);
  }

  /** The most that any of `live`, or any spare one, has held, where they are painted. */
  deepest(live) {
    const held = ({ base, bytes }) => {
      const past = this.#vm.memory.range(base + GUARD, bytes - GUARD);
      const first = past.findIndex((b) => b !== GUARD_BYTE);
      return first < 0 ? 0 : past.length - first;
    };
    return Math.max(0, ...this.#spare.map(held), ...live.map(held));
  }
}
