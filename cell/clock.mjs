// A computer's clock, as its container host (entry.mjs `ContainerHost`)
// reads it: real time, which a local test fleet's lever `clock` moves on
// (cell/src/computer.rs `clock`), so a test drives a deadline rather than
// wait it out. Production's and a preview's are `REAL_CLOCK`, which no
// lever moves: one timer per wait, as before the clock.

// Real time, which nothing moves.
export const REAL_CLOCK = Object.freeze({ now: () => Date.now(), looks: false });

// How often a wait on a clock the lever moves looks at it again
// (computer.rs `CLOCK_LOOK_MS`): a move ends it within this.
export const CLOCK_LOOK_MS = 100;

// A clock `offsetOf()` ms on from real time, which the lever moves: its
// waits look at it again every CLOCK_LOOK_MS.
export function movedClock(offsetOf) {
  return Object.freeze({ now: () => Date.now() + offsetOf(), looks: true });
}

// Calls `fire` once `clock` is `ms` on: one timer, on real time; on a
// clock the lever moves (`looks`), looked at again every CLOCK_LOOK_MS, so
// the lever's move fires it within that. Bounded: a clock never runs
// slower than real time, so it fires by `ms` at the latest. Answers its
// cancel.
export function after(ms, clock, fire) {
  const until = clock.now() + ms;
  let timer;
  const due = () => {
    const left = until - clock.now();
    if (clock.looks && left > 0) {
      timer = setTimeout(due, Math.min(left, CLOCK_LOOK_MS));
      return;
    }
    fire();
  };
  timer = setTimeout(due, clock.looks ? Math.min(ms, CLOCK_LOOK_MS) : ms);
  return () => clearTimeout(timer);
}
