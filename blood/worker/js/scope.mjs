// What an event has while it is under way: the JavaScript values Blood
// holds a number for, and what Blood made that must be let go after.

export const UNDEFINED = 1;
export const NULL = 2;
export const TRUE = 3;
export const FALSE = 4;
/** An object's own `ctx.storage`, and its `sql`. */
export const STORAGE = 5;
export const SQL = 6;
/** `n + HEADERS_OF` is the `headers` of the value `n`. */
export const HEADERS_OF = 0x40000000;
const FIRST = 16;
const LAST = HEADERS_OF - 1;

/** What `Values.get` answers for a number that names nothing. */
export const GONE = Symbol("gone");
const FIXED = [GONE, undefined, null, true, false];

/**
 * The numbers of an instance's values, given in runs. A number is given once
 * in a thousand million, so one of an event that is over names nothing,
 * instead of another value.
 */
export class Numbers {
  #next = FIRST;

  /** The first of `n` numbers that follow each other. */
  run(n) {
    if (this.#next > LAST - n) this.#next = FIRST;
    const first = this.#next;
    this.#next += n;
    return first;
  }
}

/** How many values an event's first run is for; each next has twice as many, to a most. */
const RUN = 32;
const RUN_MOST = 1024;

/** JavaScript values by the numbers Blood knows them by. */
export class Values {
  #numbers;
  // the run in use: `#held[i]` is the value of `#first + i`
  #first = 0;
  #held = [];
  #room = 0;
  #live = 0;
  /** The full runs before it that still hold something. */
  #before = null;

  constructor(numbers) {
    this.#numbers = numbers;
  }

  add(value) {
    if (value === undefined) return UNDEFINED;
    if (value === null) return NULL;
    if (value === true) return TRUE;
    if (value === false) return FALSE;
    const at = this.#held.length;
    if (at === this.#room) return this.#anew(value);
    this.#held.push(value);
    this.#live += 1;
    return this.#first + at;
  }

  /** `add`, as the first of another run. */
  #anew(value) {
    if (this.#live > 0) (this.#before ??= []).push({ first: this.#first, held: this.#held, live: this.#live });
    this.#room = this.#room === 0 ? RUN : Math.min(this.#room * 2, RUN_MOST);
    this.#first = this.#numbers.run(this.#room);
    this.#held = [value];
    this.#live = 1;
    return this.#first;
  }

  /** The value of `id`, or `GONE`. */
  get(id) {
    const at = id - this.#first;
    if (at >= 0 && at < this.#held.length) return this.#held[at];
    if (id < FIRST) return id < FIXED.length ? FIXED[id] : GONE;
    if (this.#before === null) return GONE;
    const run = this.#run(id);
    return run ? run.held[id - run.first] : GONE;
  }

  #run(id) {
    return this.#before.findLast(({ first, held }) => id >= first && id < first + held.length);
  }

  drop(id) {
    const at = id - this.#first;
    if (at >= 0 && at < this.#held.length) {
      if (this.#held[at] === GONE) return;
      this.#held[at] = GONE;
      this.#live -= 1;
      return;
    }
    const run = this.#before === null ? undefined : this.#run(id);
    if (!run || run.held[id - run.first] === GONE) return;
    run.held[id - run.first] = GONE;
    run.live -= 1;
    if (run.live === 0) this.#before = this.#before.filter((r) => r !== run);
  }
}

/**
 * What must be let go once nobody uses it: plain records, none of which
 * leads back to an activation, so that an event the runtime cancelled can be
 * collected and its `Owned` let go then.
 */
export class Owned {
  users = 1;
  /** Made with the first: most events own nothing. */
  things = null;

  own(thing) {
    thing.owner?.things?.delete(thing);
    thing.owner = this;
    (this.things ??= new Set()).add(thing);
    return thing;
  }

  /** One user less; the last lets everything go. */
  leave() {
    this.users -= 1;
    if (this.users > 0 || this.things === null) return;
    for (const thing of [...this.things]) thing.letGo();
    this.things.clear();
  }
}

/** An event's values and what it owns; `wait_until`'s tasks share it. */
export class Scope {
  owned = new Owned();
  /** The value whose `headers` were asked for last, and they. */
  headersOf = 0;
  headers = null;

  constructor(numbers) {
    this.values = new Values(numbers);
  }
}
