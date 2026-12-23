// The isolate's clock: the test sets it, and it stands still between. Every
// reading of the time in either side's Wasm goes through this Date.
const Real = globalThis.Date;
let now = 1_900_000_000_000;
globalThis.Date = class Date extends Real {
  constructor(...a) { if (a.length) super(...a); else super(now); }
  static now() { return now; }
};
export const setClock = (ms) => { now = ms; };
