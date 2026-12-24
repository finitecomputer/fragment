// js/stacks.mjs by itself, over a memory of its own: who has which stack, and
// that each finds its words where it left them, whatever became of the others.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Memory } from "../js/memory.mjs";
import { Stacks } from "../js/stacks.mjs";

const BYTES = 1024;
/** So many stacks before one serves several (`MANY`). */
const MANY = 16;

/** A module's memory, whose `blood_alloc` gives the next bytes of it. */
const made = (shares = true) => {
  const wasm = new WebAssembly.Memory({ initial: 16 });
  let next = 65536;
  const vm = {
    shares,
    stackBytes: BYTES,
    paint: false,
    memory: new Memory(wasm),
    system: (call) => call(),
    exports: {
      blood_alloc: (size) => {
        next += size;
        return next - size;
      },
    },
  };
  return { vm, stacks: new Stacks(vm) };
};

/** `place` runs, has `bytes` of its own there, all `mark`, and waits. */
const waitsWith = ({ vm, stacks }, place, mark, bytes = 100) => {
  stacks.bring(place);
  place.sp = place.top - bytes;
  vm.memory.range(place.sp, bytes).fill(mark);
  place.waits = true;
};
const has = ({ vm }, place) => [...new Set(vm.memory.range(place.sp, place.top - place.sp))];
/** It is back from its wait. */
const back = (it, place) => {
  place.waits = false;
  it.stacks.bring(place);
};
/** `n` that wait, each with a mark of its own. */
const crowd = (it, n) => Array.from({ length: n }, (_, i) => {
  const place = it.stacks.take();
  waitsWith(it, place, i + 1);
  return place;
});

test("each has a stack until there are many, then those that wait share them", () => {
  const it = made();
  const all = crowd(it, 5 * MANY);
  assert.equal(it.stacks.made, MANY);
  for (const [i, place] of [...all.entries()].reverse()) {
    back(it, place);
    assert.deepEqual(has(it, place), [i + 1]);
    place.waits = true;
  }
});

test("where it is not shown that they may, each has its own", () => {
  const it = made(false);
  const all = crowd(it, 5 * MANY);
  assert.equal(it.stacks.made, 5 * MANY);
  assert.equal(new Set(all.map((place) => place.stack)).size, 5 * MANY);
});

test("one that runs is never made to leave", () => {
  const it = made();
  const all = Array.from({ length: 2 * MANY }, () => it.stacks.take());
  assert.equal(it.stacks.made, 2 * MANY);
  assert.ok(all.every((place) => place.here));
});

test("one that is dropped while another has its stack leaves that one be", () => {
  const it = made();
  const all = crowd(it, 2 * MANY);
  const gone = all.filter((place) => !place.here);
  assert.equal(gone.length, MANY);
  for (const place of gone) it.stacks.give(place);
  assert.equal(it.stacks.spare, 0);
  for (const [i, place] of all.entries()) if (!gone.includes(place)) assert.deepEqual(has(it, place), [i + 1]);
});

test("one that is dropped where it is leaves the stack to those whose words are kept", () => {
  const it = made();
  const all = crowd(it, 2 * MANY);
  const gone = all.filter((place) => place.here);
  for (const place of gone) it.stacks.give(place);
  assert.equal(it.stacks.spare, MANY);
  for (const [i, place] of all.entries()) {
    if (gone.includes(place)) continue;
    back(it, place);
    assert.deepEqual(has(it, place), [i + 1]);
  }
  assert.equal(it.stacks.spare, 0);
  assert.equal(it.stacks.made, MANY);
});

test("a branch finds what is around it, and never has its stack", () => {
  const it = made();
  const parents = crowd(it, MANY);
  const branches = parents.flatMap((parent, i) => [1, 2, 3].map((n) => {
    const place = it.stacks.take(parent);
    waitsWith(it, place, 100 + i);
    const below = it.stacks.take(place);
    waitsWith(it, below, 200 + n);
    return { parent, place, below, i, n };
  }));
  assert.ok(it.stacks.made <= MANY + 2, `${it.stacks.made} stacks`);
  for (const { parent, place, below, i, n } of branches) {
    assert.equal(new Set([parent.stack, place.stack, below.stack]).size, 3);
    back(it, below);
    assert.deepEqual([below, place, parent].map((one) => has(it, one)), [[200 + n], [100 + i], [i + 1]]);
    below.waits = true;
  }
});

test("a state stays where its object left it, whoever comes after", () => {
  const it = made();
  const all = crowd(it, 3 * MANY);
  // one is free, but for those whose words are kept
  it.stacks.give(all.splice(all.findIndex((place) => place.here), 1)[0]);
  assert.equal(it.stacks.spare, 1);
  const alone = it.stacks.takeAlone();
  assert.ok(all.every((place) => place.stack !== alone.stack), "a stack others have a place in");
  const at = alone.top - 64;
  it.vm.memory.range(at, 64).fill(0xee);
  const state = it.stacks.settle(alone, at);
  const later = crowd(it, 3 * MANY);
  assert.ok(later.some((place) => place.stack === alone.stack && place.top === at), "nobody runs below it");
  for (const place of [...all, ...later]) {
    back(it, place);
    place.waits = true;
  }
  assert.deepEqual([...new Set(it.vm.memory.range(at, 64))], [0xee]);
  // gone, its room is for whoever comes once nobody's words are there
  it.stacks.over(state);
  for (const [i, place] of later.entries()) {
    back(it, place);
    assert.deepEqual(has(it, place), [i + 1]);
    it.stacks.give(place);
  }
  assert.equal(alone.stack.top, at + 64);
});

test("a stack that is mostly states serves nobody, until they are over", () => {
  const it = made();
  const alone = it.stacks.takeAlone();
  const state = it.stacks.settle(alone, alone.top - BYTES / 2);
  assert.equal(it.stacks.spare, 0);
  assert.notEqual(it.stacks.take().stack, alone.stack);
  it.stacks.over(state);
  const next = it.stacks.take();
  assert.deepEqual([next.stack, next.top], [alone.stack, alone.stack.base + BYTES]);
});

test("one that ran past its stack's end is found as it waits", () => {
  const it = made();
  const place = it.stacks.take();
  it.stacks.guard(place);
  it.vm.memory.range(place.stack.base, 1).fill(0);
  assert.throws(() => it.stacks.guard(place), /stack overflow/);
});
