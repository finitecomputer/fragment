// Several activations of one event at once, and the turns they take.

import { DROPPED } from "./activations.mjs";

/** The longest a timer of JavaScript's waits; past it, it would not wait. */
const TIMER_MAX_MS = 0x7fffffff;

/** Starts branch `i` of `a`'s: a child that shares its event. */
function branch(vm, a, cb, env, i) {
  const child = vm.activations.begin(a.r.root, a.scope, a);
  const run = vm.promising(cb);
  let done;
  try {
    done = vm.activations.enter(child, () => run(i, env));
  } catch (e) {
    done = Promise.reject(e);
  }
  const ended = done.then(
    () => vm.activations.finish(child),
    (e) => {
      // a branch that trapped ends the instance, its parent with it
      if (e !== DROPPED) vm.trapped(e);
      throw e;
    },
  );
  return { child, ended };
}

/** A lock's holder is an activation's `Resources`: it may be let go of. */
class Lock {
  #waiting = [];
  #holder = null;
  owner = null;

  constructor(vm, id) {
    this.vm = vm;
    this.id = id;
  }

  get taken() {
    return this.#holder !== null;
  }

  take(r) {
    this.#holder = r;
    r.locks.add(this);
  }

  /** Its turn, once it comes. */
  wait(a) {
    if (!this.taken) {
      this.take(a.r);
      return Promise.resolve(0);
    }
    return new Promise((resolve) => {
      const turn = { r: a.r, resolve };
      this.#waiting.push(turn);
      a.cancel = () => {
        this.#waiting = this.#waiting.filter((t) => t !== turn);
      };
    });
  }

  release() {
    this.#holder?.locks.delete(this);
    this.#holder = null;
    let turn = this.#waiting.shift();
    while (turn?.r.over) turn = this.#waiting.shift();
    if (!turn) return;
    this.take(turn.r);
    turn.resolve(0);
  }

  letGo() {
    this.vm.locks.delete(this.id);
  }

  /** Let go before its owner is. */
  forget() {
    if (this.taken || this.#waiting.length > 0) throw new Error("a lock is forgotten while somebody holds it or waits for it");
    this.owner?.things.delete(this);
    this.letGo();
  }
}

/** Raised once, heard once: by all who wait, or by the next who will. */
class Signal {
  #raised = false;
  #waiting = [];
  owner = null;

  constructor(vm, id) {
    this.vm = vm;
    this.id = id;
  }

  raise() {
    const waiting = this.#waiting;
    this.#waiting = [];
    this.#raised = waiting.length === 0;
    for (const resolve of waiting) resolve(0);
  }

  wait(a) {
    if (this.#raised) {
      this.#raised = false;
      return Promise.resolve(0);
    }
    return new Promise((resolve) => {
      this.#waiting.push(resolve);
      a.cancel = () => {
        this.#waiting = this.#waiting.filter((r) => r !== resolve);
      };
    });
  }

  letGo() {
    this.vm.signals.delete(this.id);
  }
}

function made(vm, all, Kind) {
  const id = vm.named();
  const one = new Kind(vm, id);
  all.set(id, one);
  vm.owned().own(one);
  return id;
}

function known(all, id, what) {
  const one = all.get(id);
  if (!one) throw new Error(`a ${what} of an event that is over, or forgotten: \`keep\` one that outlives its event`);
  return one;
}

export function taskImports(vm) {
  const { activations } = vm;
  return {
    w_join_wait: activations.waits("join", 0, async (a, n, cb, env) => {
      const ends = [];
      for (let i = 0; i < n; i += 1) ends.push(branch(vm, a, cb, env, i).ended);
      await Promise.all(ends);
      return 0;
    }),
    w_race_wait: activations.waits("select", 0, (a, n, cb, env) => new Promise((resolve, reject) => {
      const children = [];
      let won = false;
      const win = (i) => {
        if (won) return;
        won = true;
        for (const [k, child] of children.entries()) if (k !== i) activations.drop(child);
        resolve(i);
      };
      for (let i = 0; i < n && !won; i += 1) {
        const { child, ended } = branch(vm, a, cb, env, i);
        children.push(child);
        ended.then(() => win(i), (e) => { if (!won) reject(e); });
        // one that was done at once wins at once: the next never starts
        if (!child.waiting) win(i);
      }
    })),
    w_sleep_wait: activations.waits("sleep", 0, (a, ms) => new Promise((resolve) => {
      const timer = setTimeout(resolve, Math.min(Math.max(ms, 0), TIMER_MAX_MS), 0);
      a.cancel = () => clearTimeout(timer);
    })),
    w_lock_new: () => made(vm, vm.locks, Lock),
    w_lock_wait: activations.waits("a lock", 0, (a, id) => known(vm.locks, id, "lock").wait(a)),
    w_lock_try: (id) => {
      const lock = known(vm.locks, id, "lock");
      if (lock.taken) return 0;
      lock.take(activations.current.r);
      return 1;
    },
    w_lock_free: (id) => known(vm.locks, id, "lock").release(),
    w_lock_keep: (id) => vm.keep(known(vm.locks, id, "lock")),
    w_lock_forget: (id) => known(vm.locks, id, "lock").forget(),
    w_signal_new: () => made(vm, vm.signals, Signal),
    w_signal_raise: (id) => known(vm.signals, id, "channel").raise(),
    w_signal_wait: activations.waits("a channel", 0, (a, id) => known(vm.signals, id, "channel").wait(a)),
    w_signal_keep: (id) => vm.keep(known(vm.signals, id, "channel")),
  };
}
