// Blood's ledger and search index beside the Rust's own, in the repo's
// pinned workerd. `test.sh` builds Blood's and calls this.
import assert from "node:assert/strict";
import { test } from "node:test";
import { compared, dice, outlandish } from "./run.mjs";
import { ledgerSteps } from "./ledger.mjs";
import { searchSteps } from "./search.mjs";

const STEPS = Number(process.env.STEPS ?? 1500);
const SEEDS = (process.env.SEEDS ?? "1").split(",").map(Number);
const lever = { FRAGMENT_TEST_SECRET: "sides-sides-sides-sides-sides-sides" };

const FLEETS = {
  "a new person is a guest": { ...lever },
  "a new person has a seat, and seats are sold": { ...lever, FRAGMENT_DEFAULT_PLAN: "seat", STRIPE_KEY: "sk_test_sides" },
  "a box's prices, no levers": { FRAGMENT_DEFAULT_PLAN: "seat_always_on", FRAGMENT_PRICES: "list", FRAGMENT_PRICE_BOOK_VERSION: "3" },
};

const report = (said) => {
  if (process.env.SHOW) console.error(JSON.stringify(said.seen, null, 1), "\nlogged by both:", said.logs.map((l) => l.length), said.logs[1].slice(0, 5));
  assert.deepEqual(said.found, [], said.found.slice(0, Number(process.env.FOUND ?? 6)).join("\n"));
  // (the workers crate warns of a bound integer past 2^53; Blood's worker says nothing)
  const [blood, rust] = said.logs.map((l) => l.filter((x) => !x.startsWith("Warning: Converting ")));
  assert.deepEqual(blood, rust);
};

for (const seed of SEEDS)
  for (const [fleet, bindings] of Object.entries(FLEETS))
    for (const [odd, much] of [[1, "much of it wrong"], [0.04, "nearly all of it right"]])
      test(`ledger, seed ${seed}: ${fleet}, ${much}`, async () => report(await compared(bindings, (step) => ledgerSteps(step, dice(seed), STEPS, odd))));

for (const seed of SEEDS)
  test(`search index, seed ${seed}`, async () => report(await compared(lever, (step) => searchSteps(step, dice(seed), STEPS))));

// numbers from outside the types' ranges, one in a third of the calls
for (const seed of SEEDS) {
  const far = (step) => outlandish(step, dice(seed + 7_000), 0.33);
  for (const [fleet, bindings] of Object.entries(FLEETS))
    test(`ledger, seed ${seed}: ${fleet}, far numbers`, async () => report(await compared(bindings, (step) => ledgerSteps(far(step), dice(seed), STEPS, 0.04))));
  test(`search index, seed ${seed}, far numbers`, async () => report(await compared(lever, (step) => searchSteps(far(step), dice(seed), STEPS))));
}
