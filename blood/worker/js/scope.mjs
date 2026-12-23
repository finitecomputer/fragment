// What an event has while it is under way: the JavaScript values Blood
// holds a number for, and what Blood made that must be let go after.

export const UNDEFINED = 1;
export const NULL = 2;
export const TRUE = 3;
export const FALSE = 4;
const FIXED = new Map([[UNDEFINED, undefined], [NULL, null], [TRUE, true], [FALSE, false]]);
const FIRST = 16;
const LAST = 0x7fffffff;

let next = FIRST;

/**
 * JavaScript values by the numbers Blood knows them by. A number is given
 * once in two thousand million, so one of an event that is over names
 * nothing, instead of another value.
 */
export class Values {
  #held = new Map();

  add(value) {
    if (value === undefined) return UNDEFINED;
    if (value === null) return NULL;
    if (value === true) return TRUE;
    if (value === false) return FALSE;
    while (this.#held.has(next)) next = next === LAST ? FIRST : next + 1;
    const id = next;
    next = next === LAST ? FIRST : next + 1;
    this.#held.set(id, value);
    return id;
  }

  has(id) {
    return FIXED.has(id) || this.#held.has(id);
  }

  get(id) {
    return id < FIRST ? FIXED.get(id) : this.#held.get(id);
  }

  drop(id) {
    this.#held.delete(id);
  }

  get size() {
    return this.#held.size;
  }
}

/**
 * What must be let go once nobody uses it: plain records, none of which
 * leads back to an activation, so that an event the runtime cancelled can be
 * collected and its `Owned` let go then.
 */
export class Owned {
  users = 1;
  things = new Set();

  own(thing) {
    thing.owner?.things.delete(thing);
    thing.owner = this;
    this.things.add(thing);
    return thing;
  }

  /** One user less; the last lets everything go. */
  leave() {
    this.users -= 1;
    if (this.users > 0) return;
    for (const thing of [...this.things]) thing.letGo();
    this.things.clear();
  }
}

/** An event's values and what it owns; `wait_until`'s tasks share it. */
export class Scope {
  values = new Values();
  owned = new Owned();
}
