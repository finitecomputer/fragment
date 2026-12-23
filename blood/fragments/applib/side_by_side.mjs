// The connectors' shared code in Blood beside templates/*/applib: the same
// answers for anything at all.   Run by app/test.sh, in Node, on applib.wasm:
//   BLOOD_APPS=<its folder> node --import app/test/as_blood/register.mjs side_by_side.mjs
import assert from "node:assert/strict";
import { Dice } from "../../app/test/lab/dice.mjs";
import * as blood from "../../app/test/as_blood/applib.mjs";

const from = (f) => import(new URL(`../../../templates/telegram/applib/${f}.mjs`, import.meta.url).href);
const js = Object.assign({}, ...(await Promise.all(["parts", "question", "turn-status", "command", "edited"].map(from))));
const whole = (v) => JSON.parse(JSON.stringify(v ?? null), (_, x) => (typeof x === "string" ? x.toWellFormed() : x));
const d = new Dice(7);
let compared = 0;
const seen = {};

async function same(f, ...args) {
  const say = async (m) => {
    try {
      return { said: whole(await m[f](...args)) };
    } catch (e) {
      return { threw: e.message };
    }
  };
  const [a, b] = [await say(js), await say(blood)];
  compared += 1;
  const how = a.threw ? "refused" : a.said === null ? "null" : Array.isArray(a.said) ? `a list of ${Math.min(a.said.length, 3)}` : (a.said.why ?? a.said.kind ?? typeof a.said);
  seen[`${f}: ${how}`] = (seen[`${f}: ${how}`] ?? 0) + 1;
  assert.deepEqual(b, a, `${f}(${JSON.stringify(args).slice(0, 700)})`);
}

const some = (...xs) => d.of(xs);
const words = () => some("", "stop", "Which one?", d.text(30), d.text(30), " . ", "broke.  ..", 7, null, undefined, true);
const option = () => some(null, 7, "x", { id: some("yes", "no", "has space", "a".repeat(33), "", undefined, 3), label: some("Yes", "No", "", " ", undefined, 7, d.text(10)), words: some(true, false, undefined, "true"), computer: some(undefined, undefined, undefined, true, 1) }, { id: "yes", label: "Yes" }, { words: true });
const list = (f, max = 5) => some(undefined, null, "none", ...Array(9).fill(0).map(() => Array.from({ length: d.int(max) }, f)));
const KINDS = ["turn.prompt", "turn.end", "turn.start", "turn.prompt.closed", "ask", "commands", "message", undefined, 7];
const micros = () => some(undefined, null, "5", 0, 1, 5_000_000, 125_000, 375_000, 5_005_000, 1_005_000, 2_675_000, 10_000_001, -5, -1_500_000, 1.5, d.int(1e9), d.int(1e9), d.int(2 ** 32) * 2 ** 21, 2 ** 53, 1e18);
const body = () => some(null, undefined, "turn.end", 7, [], ...Array(20).fill(0).map(() => ({
  kind: d.of(KINDS), turn: some("t1", "t1", "t1", undefined, 4), text: words(), options: list(option), asks: some("npub1o", "npub1o", "npub1x", undefined), agent: some("npub1a", "npub1a", "npub1x", undefined),
  outcome: some("error", "error", "idle", "stopped", undefined), error: words(), title: words(), fragment: words(), elsewhere: some(true, false, undefined), what: some("accounts", "spend", "delete", "cap", "to come", undefined, 7), micros: micros(),
  commands: list(() => some(null, "x", { name: some("usage", "model", "Bad", "", undefined, "a_b-1", "x".repeat(33)), description: some(undefined, 7, d.text(40), "é".repeat(300), "  a \n b ") }), 8), relays: list(() => some("stop", "command", "prompt_response", "Bad", 7, null, "a.b", d.text(5)), 14),
})));
// a record that is most often one a connector tells
const fitting = () => {
  const kind = some("ask", "ask", "ask", "turn.prompt", "turn.prompt", "turn.prompt", "turn.end", "turn.start", "turn.prompt.closed", "commands");
  const b = { ...body(), kind, turn: "t1", text: words(), options: some(list(option), [option(), option(), { id: "yes", label: "Yes" }]), asks: some("npub1o", "npub1o", "npub1o", "npub1x"), agent: some("npub1a", "npub1a", "npub1a", "npub1x") };
  return { channel: "work", seq: 1 + d.int(1e6), principal: kind === "ask" ? some("npub1self", "npub1self", "npub1self", "npub1a") : some("npub1a", "npub1a", "npub1a", "npub1self"), body: b };
};

const fences = ["```", "```js", "``` js x", "~~~", "~~~~", "   ```", "    ```", "`````", "``", "```a`b", "`".repeat(17), "~".repeat(20), "~~~ a`", `\`\`\`${"long".repeat(20)}`, "``` ", "~~~\u00a0"];
const line = () => some("", "", d.text(60), "word ".repeat(d.int(90)), "x".repeat(d.int(900)), "😀".repeat(d.int(700)), "é ".repeat(d.int(300)), d.of(fences), d.of(fences));
const reply = (n) => Array.from({ length: d.int(n) }, line).join(some("\n", "\n", "\n\n"));

for (let i = 0; i < 4000; i++) {
  const b = body();
  for (const f of ["asked", "buttoned", "ended", "waiting", "relaysOf"]) await same(f, b);
  if (i % 3 === 0) await same("ended", b, "Maple");
  await same("menuOf", b, "npub1a");
  await same("onWork", { channel: "work", seq: i, principal: some("npub1a", "npub1a", "npub1self", "npub1x", undefined, 7), body: b }, { to: "npub1a", relayed: some({ for: "npub1o", agent: "a--1" }, { for: "npub1o" }) }, some("npub1self", "npub1self", undefined), some(undefined, "Maple"));
}
for (let i = 0; i < 3000; i++) await same("onWork", fitting(), { to: "npub1a", relayed: { for: "npub1o", agent: "a--1" } }, "npub1self", some(undefined, "Maple"));
for (let i = 0; i < 900; i++) await same("parts", reply(60), some(1024, 1025, 1500, 4096, 12_000, 1023, 0));
for (let i = 0; i < 500; i++) {
  const [text, up] = [reply(30), (l) => `<${l}>`];
  assert.equal(blood.prose(text.toWellFormed(), up), js.prose(text.toWellFormed(), up));
  compared += 1;
}
const menu = ["usage", "model", "a_b-1"].map((name) => ({ name }));
for (let i = 0; i < 3000; i++) await same("typed", some("", " ", "/") + some("/usage", "/USAGE", "/model", "/a_b-1", "/none", "/", "usage", `/${"x".repeat(33)}`) + some("", "", "@maple_bot", "@Maple_Bot", "@other", "@", "@é", `@${"b".repeat(65)}`) + some("", " ", "\n", "\u00a0", "é") + d.text(20), menu, some("maple_bot", "maple_bot", undefined));
for (let i = 0; i < 300; i++) {
  await same("turnOf", d.text(20).toWellFormed(), d.text(20).toWellFormed(), d.int(1e9));
  await same("continuations", d.text(20).toWellFormed());
  await same("edited", "Telegram", d.text(200));
}
assert.equal(blood.NOT_PICKED_UP, js.NOT_PICKED_UP);
assert.notEqual(blood.parts, js.parts);
if (process.env.SEEN) console.log(seen);
console.log(`applib: ${compared} calls compared`);
