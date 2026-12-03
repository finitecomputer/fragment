// The computer's clock gate (clock.mjs): on real time a wait is one timer,
// firing at its time and not before; on a clock the lever moves, the move
// fires it at once, a move short of it does not, and real time still counts.
// Node's mock timers drive both clocks, so nothing here waits.
import { test } from "node:test";
import assert from "node:assert/strict";
import { REAL_CLOCK, CLOCK_LOOK_MS, after, movedClock } from "./clock.mjs";

test("on real time, a wait fires at its time, once, and not a millisecond before", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  let fired = 0;
  after(10_000, REAL_CLOCK, () => fired++);
  t.mock.timers.tick(9_999);
  assert.equal(fired, 0, "not before its time");
  t.mock.timers.tick(1);
  assert.equal(fired, 1, "at its time");
  t.mock.timers.tick(60_000);
  assert.equal(fired, 1, "once");
});

test("on a moved clock, the lever's move fires a wait at once, and a move short of it does not", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  let offset = 0;
  const clock = movedClock(() => offset);
  let fired = 0;
  after(60_000, clock, () => fired++);
  offset += 59_000;
  t.mock.timers.tick(CLOCK_LOOK_MS);
  assert.equal(fired, 0, "59.1 s on of 60 s: not yet");
  offset += 900;
  t.mock.timers.tick(CLOCK_LOOK_MS);
  assert.equal(fired, 1, "60 s on: fired, a look after the move");
  t.mock.timers.tick(60_000);
  assert.equal(fired, 1, "once");
});

test("on a moved clock nobody moves, a wait fires at its time in real time", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  const clock = movedClock(() => 0);
  let fired = 0;
  after(1_000, clock, () => fired++);
  t.mock.timers.tick(999);
  assert.equal(fired, 0, "not before its time");
  t.mock.timers.tick(1);
  assert.equal(fired, 1, "at its time");
});

test("a wait cancelled never fires, on either clock", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  let offset = 0;
  let fired = 0;
  after(1_000, REAL_CLOCK, () => fired++)();
  const cancel = after(1_000, movedClock(() => offset), () => fired++);
  t.mock.timers.tick(CLOCK_LOOK_MS);
  cancel();
  offset += 5_000;
  t.mock.timers.tick(10_000);
  assert.equal(fired, 0);
});
