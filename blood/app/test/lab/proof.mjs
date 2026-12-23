// A fragment's proof: its tests, each with a fragment of its own on which
// the JavaScript app and the Blood one answer every call alike, or it fails.
import assert from "node:assert/strict";
import { made } from "./schema.mjs";
export { Dice } from "./dice.mjs";
import { blood, javascript, lab, manifestOf, Pair } from "./lab.mjs";

export async function proof(template, wasm, tests) {
  const l = await lab();
  await l.put(template, { js: javascript(template), blood: blood(wasm) });
  const manifest = manifestOf(template);
  const only = process.env.ONLY;
  let failed = 0;
  let ran = 0;
  let calls = 0;
  for (const [name, body] of Object.entries(tests)) {
    if (only && !name.includes(only)) continue;
    const pair = new Pair(l, template, `${template}-${++ran}`, manifest);
    const start = performance.now();
    try {
      await body(pair);
      await pair.rows();
      console.log(`ok   ${name} (${pair.compared} calls, ${Math.round(performance.now() - start)} ms)`);
    } catch (e) {
      failed += 1;
      console.log(`FAIL ${name}, at its call ${pair.compared}\n${String(e.stack).slice(0, 3000)}`);
    }
    calls += pair.compared;
  }
  await l.stop();
  console.log(`${template}: ${ran - failed} of ${ran}, ${calls} calls compared`);
  process.exit(failed ? 1 : 0);
}

/**
 * `n` calls of any of the operations, their inputs made up from their schemas;
 * half way through, each app goes on with the database of the other.
 */
export async function anyCalls(p, dice, n, { hints = {}, who = [{}], only = null, weights = {} } = {}) {
  const ops = Object.entries(p.manifest.operations).filter(([op, d]) => d.kind !== "job" && (!only || only.includes(op)));
  const bag = ops.flatMap((o) => Array(weights[o[0]] ?? 1).fill(o));
  const seen = {};
  for (let i = 0; i < n; i++) {
    if (i === n >> 1) await p.swap();
    const [op, decl] = dice.of(bag);
    const said = await p.op(op, made(decl.input ?? { type: "object" }, dice, hints), dice.of(who));
    const how = said.threw ? "refused" : "ok";
    seen[`${op} ${how}`] = (seen[`${op} ${how}`] ?? 0) + 1;
  }
  return seen;
}

/** An op refused with exactly these words, by both. */
export function refused(answer, words) {
  assert.ok(answer.threw, `not refused: ${JSON.stringify(answer).slice(0, 300)}`);
  if (words instanceof RegExp) assert.match(answer.threw, words);
  else if (words) assert.equal(answer.threw, words);
}
