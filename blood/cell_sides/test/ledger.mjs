// What a ledger is asked, at random from a seed: every route with bodies
// that are right, wrong and sent again, its clock moved by minutes, months
// and backwards, its alarm rung, its activation ended, its person wiped.
import { createHash } from "node:crypto";

const DAY = 86_400_000;
const USD = 1_000_000;
const sha = (s) => createHash("sha256").update(s).digest();

// an npub (BIP-173 over a key's 32 bytes)
const LETTERS = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const npub = (key) => {
  const five = [];
  let held = 0, bits = 0;
  for (const b of key) { held = (held << 8) | b; bits += 8; while (bits >= 5) { bits -= 5; five.push((held >> bits) & 31); held &= (1 << bits) - 1; } }
  if (bits) five.push((held << (5 - bits)) & 31);
  const poly = (vs) => vs.reduce((c, v) => { const top = c >>> 25; c = (((c & 0x1ffffff) << 5) ^ v) >>> 0; [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3].forEach((g, i) => { if ((top >> i) & 1) c = (c ^ g) >>> 0; }); return c; }, 1);
  const hrp = [..."npub"].map((c) => c.charCodeAt(0));
  const sum = poly([...hrp.map((c) => c >> 5), 0, ...hrp.map((c) => c & 31), ...five, 0, 0, 0, 0, 0, 0]) ^ 1;
  return "npub1" + [...five, ...[0, 1, 2, 3, 4, 5].map((i) => (sum >>> (5 * (5 - i))) & 31)].map((v) => LETTERS[v]).join("");
};
const computerOf = (owner) => `computer:${sha(`fragment computer\0${owner}`).toString("hex").slice(0, 24)}`;

const person = (i) => npub(sha(`person ${i}`));
const org = (i) => `org:org-${sha(`org ${i}`).toString("hex").slice(0, 16)}`;
const ORGS_ONLY = ["/org-budget", "/org-status"];
const FRAGMENTS = ["notes--ab12", "todo--cd34", "shop--ef56"];
const MODELS = ["@cf/zai-org/glm-5.3-flash", "@cf/zai-org/glm-5.3", "@cf/deepseek-ai/deepseek-v4-flash-0731", "anthropic/claude-sonnet-5.5", "nobody/knows"];

// `odd` is how often a thing is wrong, of how often it may be: at 1 most
// calls are refused somewhere, near 0 most are taken and the money moves
export const ledgerSteps = async (step, rng, count, odd = 1) => {
  const { below, of, chance } = rng;
  const wrong = (p) => chance(p * odd);
  let now = 1_900_000_000_000 + below(40) * DAY;
  let made = 0;
  const people = [0, 1, 2, 3].map(person);
  const orgs = [0, 1].map(org);
  let next = 4;
  const sent = [];
  const alarms = new Map();
  const wiped = [];
  const id = () => `cmd-${(made += 1)}`;
  const money = () => of([1, 7, 999, 10_000, 250_000, USD, 3 * USD, 20 * USD, 75 * USD, 400 * USD]);
  const amount = () => (wrong(0.15) ? of([0, -1, 10_000 * USD, 10_000 * USD + 1, 1_000 * USD, 1_000 * USD + 1, 9_007_199_254_740_991, 1.5, "7", null]) : money());
  const count_ = () => (wrong(0.05) ? of([0, 1e15, 1e15 + 1, -1, 2.5]) : of([1, 12, 3_456, 78_000, 1_250_000, 9_999_999, 40_000_000]));
  const fragment = () => (wrong(0.05) ? of(["", "a b", "x".repeat(257), "é"]) : of(FRAGMENTS));
  const agent = () => (wrong(0.05) ? of(["", "\n"]) : of(["agent-one", "agent-two", people[3]]));

  const usage = () => {
    const kind = of(["tokens", "tokens", "tokens", "neurons", "awake", "awake", "storage", "requests", "dynamic_workers", "browser", "images", "key"]);
    const u = {
      tokens: () => ({ model: wrong(0.2) ? MODELS.at(-1) : of(MODELS.slice(0, -1)), input: count_(), cached_input: count_(), cache_write: count_(), output: count_() }),
      neurons: () => ({ milli: count_() }),
      awake: () => ({ instance: wrong(0.1) ? "9vcpu" : "2vcpu-6gib", ms: count_() }),
      storage: () => ({ class: of(["r2", "sqlite", "git", ...(wrong(0.05) ? ["tape"] : [])]), byte_hours: count_() }),
      requests: () => ({ count: count_() }),
      dynamic_workers: () => ({ count: count_() }),
      browser: () => ({ ms: count_() }),
      images: () => ({ count: count_() }),
      key: () => ({ key: wrong(0.4) ? of(["nokey", ""]) : of(["exa", "places", "stt"]), units: count_() }),
    }[kind]();
    const all = { kind, ...u };
    if (wrong(0.03)) all.extra = 1;
    if (wrong(0.03)) delete all[Object.keys(all).at(-1)];
    if (wrong(0.02)) all.kind = of(["tokenz", null, { tokens: null }]);
    return all;
  };
  const row = (who) => {
    const r = {
      ref: wrong(0.04) ? of(["", "a b", "r".repeat(300)]) : `${of(["aig", "key", "step", "awake", "storage", "req"])}:${chance(0.75) ? (made += 1) : 1 + below(made + 1)}`,
      usage: usage(),
      fragment: chance(0.7) ? fragment() : null,
      agent: chance(0.5) ? agent() : null,
      computer: chance(0.5) ? of([computerOf(who), computerOf("agent-one"), "computer:none"]) : null,
      at_ms: now - (wrong(0.4) ? of([91 * DAY, -5 * 60_000 - 1, -DAY]) : of([0, 0, 1_000, 3_600_000, DAY, 31 * DAY, 89 * DAY, -60_000])),
    };
    if (wrong(0.03)) delete r[of(["fragment", "at_ms", "usage", "ref"])];
    if (wrong(0.03)) r.more = true;
    if (wrong(0.02)) r.at_ms = of([-1, 0, 8.64e15 + 1, "now"]);
    return r;
  };

  const routes = {
    "/meter": (who) => ({ batch: wrong(0.05) ? of(["", "b b"]) : `batch-${chance(0.85) ? (made += 1) : 1 + below(made + 1)}`, rows: wrong(0.02) ? [] : Array.from({ length: 1 + below(chance(0.1) ? 40 : 4) }, () => row(who)) }),
    "/may-spend": () => ({ spend: wrong(0.03) ? "steal" : of(["agent_turn", "ai_step", "wake", "write", "create"]), fragment: chance(0.7) ? fragment() : null, byOwner: chance(0.5) }),
    "/fragment-open": () => ({ fragment: fragment() }),
    "/grant": () => ({ id: id(), micros: amount(), by: wrong(0.05) ? "" : of([people[0], "stripe"]), why: wrong(0.05) ? "w".repeat(513) : of(["a test", "thanks “you”", ""]) }),
    "/plan": () => ({ id: id(), plan: wrong(0.05) ? "royal" : wrong(0.25) ? "guest" : of(["seat", "seat", "seat_always_on"]) }),
    "/seat": () => ({ id: id(), seat: wrong(0.05) ? "sold" : wrong(0.5) ? of(["past_due", "canceled"]) : chance(0.1) ? "past_due" : "active", seq: chance(0.8) ? (made += 1) : below(made + 1) }),
    "/overdraft": () => ({ id: id(), micros: amount() }),
    "/cap": () => ({ id: id(), fragment: fragment(), micros: chance(0.2) ? null : amount() }),
    "/org-budget": () => ({ id: id(), micros: amount() }),
    "/notices": () => ({}),
    "/status": () => ({}),
    "/org-status": () => ({}),
    "/used": () => ({ agent: agent(), atMs: now - of([0, 1_000, 300_000, 3_600_000, 2 * DAY, 40 * DAY, -DAY]), uses: Array.from({ length: below(5) }, () => ({ provider: of(["linear", "google", "exa", "Bad Name", ""]), micros: wrong(0.05) ? -5 : of([0, 3, 8_000, 500_000, 5 * USD, 30 * USD]) })) }),
    "/take-uses": () => ({ id: `${computerOf(people[below(4)])}:${1 + below(3)}`, month: month(now - below(3) * 30 * DAY), rows: Array.from({ length: below(4) }, () => ({ agent: agent(), provider: of(["linear", "google", "exa"]), calls: count_(), micros: amount() })) }),
    "/uses": () => ({ month: chance(0.5) ? null : month(now - below(15) * 30 * DAY) }),
    "/test": () => of([
      { op: "clock", offsetMs: of([0, 0, DAY, 33 * DAY, -DAY]) },
      { op: "sweep" }, { op: "sweep" },
      { op: "entries", prefix: of(["", "aig:", "key:1", "%", "zz"]) },
      { op: "book" }, { op: "totals" }, { op: "schema" },
      { op: "paid-calls", max: of([undefined, 0, 1_000, 3, null]) },
      { op: "legacy-seat", seat: of(["active", "canceled"]), seq: below(made + 5) },
      { op: "slow", ms: of([0, 1, 40]) },
      { op: "forget-gate" }, { op: "gate-heard" },
      { op: "fail-grants", times: of([0, 1, 100_000]) },
      { op: "writes" }, { op: "lose-alarm" },
      { op: "dance" }, {}, { op: "clock" }, { op: "clock", offset_ms: 3 },
    ]),
    "/nowhere": () => ({}),
    "/wipe/view": () => ({}),
  };
  const often = ["/meter", "/meter", "/meter", "/meter", "/may-spend", "/may-spend", "/status", "/grant", "/used", "/uses"];

  for (let i = 0; i < count; i += 1) {
    now += of([0, 0, 0, 1_000, 60_000, 60_000, 20 * 60_000, 3 * 3_600_000, ...(chance(0.3) ? [DAY, 12 * DAY, 45 * DAY, -120_000] : [])]);
    const name = chance(0.8) ? of(people) : of(orgs);
    const at = { binding: "LEDGER", name, now };
    const said = await (async () => {
      const due = alarms.get(name);
      if (due && chance(now >= due ? 0.35 : 0.02)) return step({ ...at, do: "ring" });
      if (chance(0.02)) return step({ ...at, do: "again" });
      if (sent.length && chance(0.12)) {
        // the same call again, or the same id with another body
        const one = of(sent);
        const body = JSON.parse(one.body);
        if (chance(0.3) && typeof body?.micros === "number") body.micros += 1;
        return step({ ...one, now, body: JSON.stringify(body) });
      }
      if (wrong(0.006)) {
        // a wiped one is asked a little longer, then another comes
        const [all, make] = name.startsWith("org:") ? [orgs, org] : [people, person];
        wiped.push([all, name, make]);
        return step({ ...at, do: "call", path: "/wipe/end", headers: { "x-fragment-release": "one", "x-fragment-wipe": "1", "x-fragment-payer": name }, body: "{}" });
      }
      const path = chance(0.45) ? of(often) : of(Object.keys(routes));
      if (ORGS_ONLY.includes(path) !== name.startsWith("org:") && !wrong(1)) return { statuses: "passed over" };
      const body = routes[path](name);
      if (wrong(0.02)) body[of(["more", "id"])] = "x";
      // (not an array: serde reads one as a struct's fields in their order,
      // Blood's std.Json never does, and nobody sends one)
      let text = JSON.stringify(body);
      if (wrong(0.02)) text = of(["", "{", "null", "\"a\"", `${text} x`, text.slice(0, -3), text.replace(":", ":\u0001")]);
      const headers = { "x-fragment-release": "one", "x-fragment-payer": wrong(0.01) ? of(["", "npub1nobody", people[0], orgs[0], "org:org-1"]) : name };
      if (path === "/wipe/view" && chance(0.8)) headers["x-fragment-wipe"] = "1";
      if (wrong(0.01)) headers["x-fragment-release"] = "two";
      if (wrong(0.01)) delete headers["x-fragment-release"];
      const one = { ...at, do: "call", path, headers, body: text, method: wrong(0.01) ? of(["GET", "PUT"]) : "POST" };
      if (["/meter", "/grant", "/plan", "/seat", "/overdraft", "/cap", "/org-budget", "/used", "/take-uses"].includes(path) && one.method === "POST") {
        try { JSON.parse(text); sent.push(one); if (sent.length > 60) sent.shift(); } catch { /* not sent again */ }
      }
      return step(one);
    })();
    if (wiped.length && chance(0.1)) {
      const [all, gone, make] = wiped.shift();
      if (all.includes(gone)) all[all.indexOf(gone)] = make(next += 1);
    }
    if (said.held) alarms.set(name, said.held.alarm);
  }
};

// a month as the ledger counts it is read from what the Rust answers: the
// months since 1970
const month = (ms) => { const d = new Date(ms); return (d.getUTCFullYear() - 1970) * 12 + d.getUTCMonth(); };
