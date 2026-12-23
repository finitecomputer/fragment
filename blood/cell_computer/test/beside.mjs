// The Computer's object of Rust and of Blood through the same runs of
// scenario.mjs, each in a workerd of its own:
//   node beside.mjs RUST BLOOD [RUN…]
// RUST is cell/build/computer of the repo's `cargo xtask build`, BLOOD what
// worker/build.py makes of cell_computer. After every step the answers, the
// calls of other objects and of the container, the words logged, the clock,
// the alarm and every stored row are compared; what differs is printed, a
// row once. All eight runs take five minutes. NODE_MODULES names the repo's
// node_modules.
import { run } from "./run.mjs";
import { RUNS } from "./scenario.mjs";

const lines = ({ does, said, events = [], now, held, broke }) => [
  broke === undefined ? `said ${JSON.stringify(said)}` : `broke ${broke}`,
  ...events.map((e) => JSON.stringify(e)),
  `now ${now}`,
  ...(held && typeof held === "object" ? [`alarm ${held.alarm}`, ...Object.entries(held.rows).flatMap(([table, rows]) => rows.map((r) => `${table}: ${JSON.stringify(r)}`))] : [`held ${held}`]),
];

// the lines of one and not of the other, counted
function apart(rust, blood) {
  const left = new Map();
  for (const l of rust) left.set(l, (left.get(l) ?? 0) + 1);
  const more = blood.filter((l) => !(left.get(l) > 0 && left.set(l, left.get(l) - 1)));
  return [[...left].flatMap(([l, n]) => Array(n).fill(l)), more];
}

const [rust, blood, ...named] = process.argv.slice(2);
let differ = 0;
for (const name of named.length ? named : Object.keys(RUNS)) {
  const { steps, vars } = RUNS[name];
  const [of, to] = await Promise.all([rust, blood].map((built) => run(built, steps, vars)));
  const told = new Set();
  let same = 0;
  of.steps.forEach((step, n) => {
    const [a, b] = [lines(step), to.steps[n] ? lines(to.steps[n]) : []];
    // the same lines in another order differ too
    if (a.join("\n") === b.join("\n")) return void (same += 1);
    const [gone, come] = apart(a, b);
    const news = [...gone.map((l) => `- ${l}`), ...come.map((l) => `+ ${l}`)].filter((l) => !told.has(l) && told.add(l));
    console.log(`${name}: ${step.does}${gone.length + come.length ? "" : ": in another order"}`);
    for (const l of news) console.log(`    ${l.slice(0, 700)}`);
  });
  const all = steps.length;
  differ += all - same;
  console.log(`${name}: ${same} of ${all} steps the same${of.steps.length === all && to.steps.length === all ? "" : ` (Rust ran ${of.steps.length}, Blood ${to.steps.length})`}`);
}
process.exit(differ === 0 ? 0 : 1);
