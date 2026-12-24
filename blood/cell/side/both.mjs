// node both.mjs SCENARIO…: each scenario on the Rust's cell and on Blood's,
// what each was told compared once what differs from run to run is named.
import { appendFileSync, readFileSync, statSync, writeFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import { hand } from "./drive.mjs";
const W = process.env.W;
const settle = (h) => {
  const seen = new Map(), n = {};
  const name = (kind) => (m) => { if (!seen.has(m)) { n[kind] = (n[kind] ?? 0) + 1; seen.set(m, `<${kind}${n[kind]}>`); } return seen.get(m); };
  const ports = [h.run.port, new URL(h.run.push).port, new URL(h.run.codestorage).port];
  const text = (t) => { for (const [i, p] of ports.entries()) t = t.replace(new RegExp(`(?<!\\d)${p}(?!\\d)`, "g"), `<port${i}>`); // (not the same digits within a time)
    return t.replace(/127\.0\.0\.1:\d{4,5}/g, "127.0.0.1:<port>").replace(/\bB[A-Za-z0-9_-]{86}\b/g, "<p256>").replace(/\bw2\.[0-9a-f]{8}\.[A-Za-z0-9+/=]+/g, "<sealed>").replace(/npub1[a-z0-9]{20,58}/g, name("npub")).replace(/eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/g, "<jwt>").replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, name("uuid"))
      .replace(/\b[0-9a-f]{64}\b/g, name("sha")).replace(/\b[0-9a-f]{40}\b/g, name("git")).replace(/\b[0-9a-f]{32}\b/g, name("key")).replace(/\b[0-9a-f]{24}\b/g, name("tok")).replace(/\b[0-9a-f]{16}\b/g, name("id"))
      .replace(/\b1[789]\d{11}\b/g, "<ms>").replace(/\b1[789]\d{8}\b/g, "<s>").replace(/20\d\d-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?Z?/g, "<time>").replace(/p-[0-9a-f]{12}@e2e/g, name("mail")); };
  // serde's own words for a body that does not fit are known to differ
  const words = (s) => (typeof s[4] === "string" && /"message":"(body|input): /.test(s[4]) && s[2] === 400 && !process.env.RAW ? [s[0], s[1], s[2], { ...s[3], "content-length": "<n>" }, s[4].replace(/(body|input): (unknown (field|variant)|invalid (type|value|length)|not JSON|missing field|duplicate field|expected|key must|trailing|EOF|data did not).*"/, "$1: <why>\"")] : s);
  const out = h.said.map(words).map((s) => text(JSON.stringify(s, (k, v) => v, 1)));
  const short = new Map([...seen].filter(([, n]) => /^<(git|sha|id|uuid)/.test(n)).map(([m, n]) => [m.slice(0, 12), n.replace(">", ":12>")]));
  return out.map((t) => t.replace(/[0-9a-f]{12}/g, (m) => short.get(m) ?? m).replace(process.env.RAW ? /\0\0/ : /(is not JSON: )[^"]*?(\\*")/g, "$1<why>$2").split("\n"));
};
let bad = 0, same = 0;
for (const file of process.argv.slice(2)) {
  const { default: scenario } = await import(path.resolve(file));
  const got = {};
  await Promise.all(["rust", "blood"].map(async (side) => {
    const h = hand(side);
    const log = path.join(W, side, "worker.log"), from = statSync(log).size;
    try { await scenario(h); } catch (e) { console.log(side, "THREW", String(e?.stack ?? e).slice(0, 600)); h.said.push(["THREW", String(e?.stack ?? e).split("\n").slice(0, 4).join("\n")]); }
    await new Promise((r) => setTimeout(r, 300));
    got[side] = { said: settle(h), log: readFileSync(log, "utf8").slice(from) };
    writeFileSync(path.join(W, side, path.basename(file) + ".txt"), got[side].said.map((s) => s.join("\n")).join("\n\n"));
    writeFileSync(path.join(W, side, path.basename(file) + ".log"), got[side].log);
  }));
  const a = got.rust.said, b = got.blood.said, show = Number(process.env.SHOW ?? 12);
  let differ = 0;
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const x = a[i] ?? ["(nothing)"], y = b[i] ?? ["(nothing)"];
    if (x.join("\n") === y.join("\n")) { same++; continue; }
    bad++; differ++;
    if (process.env.DIFFS) appendFileSync(process.env.DIFFS, JSON.stringify({ step: `${path.basename(file, ".mjs")}: ${(x.length > y.length ? x : y).slice(1, 3).map((l) => l.trim()).join(" ").slice(0, 160)}`, rust: x.filter((l) => !y.includes(l)).join("\n").slice(0, 3000), blood: y.filter((l) => !x.includes(l)).join("\n").slice(0, 3000) }) + "\n");
    if (differ > show) continue;
    console.log(`DIFFERS ${file} ${i}: ${(x.length > y.length ? x : y).slice(1, 3).join(" ").slice(0, 200)}`);
    let k = 0; for (let j = 0; j < Math.max(x.length, y.length) && k < 6; j++) if (x[j] !== y[j]) { k++; const at = [...(x[j] ?? "")].findIndex((c, q) => c !== (y[j] ?? "")[q]), f = Math.max(0, at - 60); console.log(`   rust  ${String(x[j]).slice(f, f + 420)}\n   blood ${String(y[j]).slice(f, f + 420)}`); }
  }
  console.log(`${file}: ${a.length} steps on the Rust's, ${b.length} on Blood's, ${differ} differ`);
}
console.log(`${same} the same, ${bad} differ`);
process.exit(bad ? 1 : 0);
