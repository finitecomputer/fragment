import { test } from "node:test";
import assert from "node:assert/strict";
import { monthlyCredit } from "../shell/billing.js";

const seat = { kind: "seat_always_on" };
const offer = { ...seat, seatMicros: 200_000_000, includedMicros: 100_000_000 };
const ledger = (included, bought = 0) => ({
  includedGrantedMicros: offer.includedMicros,
  includedMicros: included,
  purchasedMicros: bought,
  balanceMicros: included + bought,
});

test("half the monthly allowance shows $100 used and $100 left on a $200 seat", () => {
  assert.deepEqual(monthlyCredit(ledger(50_000_000), seat, offer), { limit: 200_000_000, used: 100_000_000, balance: 100_000_000 });
});

test("only the included portion scales, including after it runs out", () => {
  assert.equal(monthlyCredit(ledger(30_000_000, 25_000_000), seat, offer).balance, 85_000_000);
  assert.equal(monthlyCredit(ledger(0, 25_000_000), seat, offer).balance, 25_000_000);
  assert.deepEqual(monthlyCredit(ledger(0, -500_000), seat, offer), { limit: 200_000_000, used: 200_000_000, balance: -500_000 });
});

test("no offer, no seat or a different grant keeps ledger amounts", () => {
  const half = ledger(50_000_000);
  assert.equal(monthlyCredit(half, seat, null).balance, 50_000_000);
  assert.equal(monthlyCredit(half, null, offer).balance, 50_000_000);
  assert.equal(monthlyCredit({ ...half, includedGrantedMicros: 50_000_000 }, seat, offer).limit, 50_000_000);
});
