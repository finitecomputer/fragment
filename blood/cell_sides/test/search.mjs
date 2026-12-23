// What a search index is asked, at random from a seed: sources written,
// written again, moved to another space, removed and fenced, and questions
// of every mode over what it then holds; its codes held in the isolate and
// read again, its words folded by its alarm, its life ended.
import { createHash } from "node:crypto";

const HOUR = 3_600_000;
const hash = (s) => createHash("sha256").update(s).digest("hex").slice(0, 32);
const WORDS = "harbor lantern ledger 雨の日 river café Straße quiet invoice 42 blue-green e2e naïve maple orbit the of and fragment".split(" ");
const SPACES = [
  { model: "@cf/baai/bge-m3", dimensions: 16 },
  { model: "@cf/baai/bge-m3", dimensions: 16, version: "2" },
  { model: "small", dimensions: 24, query_prefix: "query: ", document_prefix: "doc: " },
];

export const searchSteps = async (step, rng, count) => {
  const { below, of, chance, next } = rng;
  let now = 1_900_000_000_000;
  let made = 0;
  let lives = ["life-a", "life-b"];
  const spaceOf = new Map();
  const seen = [];
  const words = (n) => Array.from({ length: n }, () => of(WORDS)).join(of([" ", " ", ", ", "\n"]));
  const unit = (dims) => Array.from({ length: dims }, () => next() * 2 - 1);
  // a chunk's held vector: its sign code, then its int8s
  const held = (dims) => {
    const v = unit(dims);
    const size = Math.hypot(...v);
    const q = v.map((x) => Math.max(-127, Math.min(127, Math.round((x / size) * 508))));
    const code = new Uint8Array(Math.ceil(dims / 8));
    q.forEach((x, i) => { if (x >= 0) code[i >> 3] |= 1 << (i & 7); });
    return Buffer.concat([code, Buffer.from(Int8Array.from(q).buffer)]).toString("base64");
  };
  const question = (dims) => {
    if (chance(0.04)) return of(["", "AAAA", "%%%", Buffer.alloc(dims * 4).toString("base64"), Buffer.from(new Float32Array(dims).fill(NaN).buffer).toString("base64")]);
    return Buffer.from(Float32Array.from(unit(dims)).buffer).toString("base64");
  };
  const when = () => new Date(now - below(400) * HOUR).toISOString();
  const maybe = (p, make) => (chance(p) ? make() : null);
  const source = () => (seen.length && chance(0.6) ? of(seen) : `pages/${(made += 1)}`);

  const ops = {
    upsert: (space) => {
      const name = source();
      if (!seen.includes(name)) seen.push(name);
      const chunk = () => {
        const body = words(3 + below(30));
        return { body, hash: hash(chance(0.15) ? "the same" : body), vector: space && !chance(0.12) ? (chance(0.01) ? of(["AAAA", "?"]) : held(space.dimensions)) : null };
      };
      const w = {
        source: name,
        revision: `r${below(6)}`,
        replaces: maybe(0.2, () => of(["", "r1", "r2", "r3"])),
        title: words(1 + below(4)),
        at: maybe(0.6, when),
        fields: Object.fromEntries(["kind", "owner"].filter(() => chance(0.6)).map((k) => [k, of(["note", "mail", "it's"])])),
        space,
        sections: Array.from({ length: below(4) }, (_, i) => ({
          id: `s${i}`,
          heading: maybe(0.5, () => words(2)),
          context: Array.from({ length: below(3) }, () => words(2)),
          at: maybe(0.3, when),
          location: maybe(0.4, () => ({ from: below(100), to: 100 + below(1000) })),
          chunks: Array.from({ length: below(4) }, chunk),
        })),
      };
      if (chance(0.3)) w.fence = of([0, 1, 2, 5, 9, now, 2 ** 53 - 1]);
      if (chance(0.02)) w.more = 1;
      if (chance(0.02)) delete w[of(["revision", "sections", "at"])];
      return w;
    },
    delete: () => ({ ...(chance(0.97) ? { source: source() } : {}), ...(chance(0.3) ? { fence: of([0, 3, 9, 2 ** 53 - 1, 2 ** 53, -1, "x"]) } : {}) }),
    known: (space) => ({ space, hashes: Array.from({ length: below(chance(0.1) ? 150 : 5) }, () => hash(chance(0.4) ? "the same" : words(4))) }),
    sources: () => ({ after: chance(0.6) ? "" : source(), limit: of([1, 2, 5, 100, 0, 100_000]) }),
    status: () => ({}),
    search: (space) => {
      const asked = chance(0.9) ? space : of([...SPACES, null]);
      const a = {
        q: chance(0.05) ? of(["", "\"", "AND OR", "*", "a".repeat(500), "x".repeat(3).concat(" ").repeat(60)]) : words(1 + below(5)),
        limit: chance(0.05) ? of([0, 51, 1_000]) : of([1, 3, 10, 50]),
        mode: chance(0.02) ? "both" : of(["hybrid", "hybrid", "lexical", "semantic"]),
        fields: Object.fromEntries(["kind", "owner"].filter(() => chance(0.2)).map((k) => [k, of(["note", "mail", "it's"])])),
        after: maybe(0.15, when),
        before: maybe(0.15, when),
        vector: asked && chance(0.85) ? question(asked.dimensions) : null,
        space: asked,
      };
      if (chance(0.5)) a.words = true;
      return a;
    },
    test: () => of([{}, { chunks_max: of([1, 6, 30, 50_000, 50_001, 0, "x"]) }, { chunks_max: 50_000 }, { hold: false }]),
    nowhere: () => ({}),
  };
  const often = ["upsert", "upsert", "upsert", "search", "search", "search", "search", "delete"];

  for (let i = 0; i < count; i += 1) {
    now += of([0, 1_000, 60_000, HOUR, chance(0.1) ? 40 * HOUR : 0]);
    const name = of(lives);
    if (!spaceOf.has(name) || chance(0.02)) spaceOf.set(name, of([...SPACES, null]));
    const at = { binding: "SEARCH_INDEX", name, now };
    if (chance(0.03)) { await step({ ...at, do: "ring" }); continue; }
    if (chance(0.03)) { await step({ ...at, do: "again" }); continue; }
    if (chance(0.004)) {
      await step({ ...at, do: "call", path: "/index/end", headers: { "x-fragment-release": "one" }, body: "{}" });
      lives = lives.map((l) => (l === name && chance(0.7) ? `life-${(made += 1)}` : l));
      continue;
    }
    const op = chance(0.8) ? of(often) : of(Object.keys(ops));
    let body = JSON.stringify(ops[op](spaceOf.get(name)));
    if (chance(0.01)) body = of(["", "{", "null", body.slice(0, -2)]);
    const headers = { "x-fragment-release": chance(0.99) ? "one" : "two" };
    await step({ ...at, do: "call", path: chance(0.995) ? `/index/${op}` : `/${op}`, headers, body });
  }
};
