// An operation's input against its schema in fragment.json, as the cell
// checks it before the app sees it (crates/core/src/schema.rs): the refusal,
// or null. And inputs made up from a schema, for a proof's random calls.
const typeOf = (v) => (v === null ? "null" : Array.isArray(v) ? "array" : typeof v === "number" ? (Number.isInteger(v) ? "integer" : "number") : typeof v);
const wanted = (want, v) => want === typeOf(v) || (want === "number" && typeof v === "number");
const list = (x) => (Array.isArray(x) ? x : [x]);
const many = (n, noun) => (n === 1 ? `1 ${noun}` : `${n} ${noun}s`);
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

export function refusal(s, v, at = "") {
  if (s === true || s === undefined) return null;
  const here = at || "the input";
  if (s === false) return `${here}: no value is allowed here`;
  if (s.type !== undefined && !list(s.type).some((t) => wanted(t, v))) return `${here}: must be ${list(s.type).join(" or ")}, not ${typeOf(v)}`;
  if (s.enum && !s.enum.some((e) => same(e, v))) return `${here}: must be one of ${JSON.stringify(s.enum)}`;
  if (s.const !== undefined && !same(s.const, v)) return `${here}: must be ${JSON.stringify(s.const)}`;
  if (typeof v === "string") {
    const n = [...v].length;
    if (n < s.minLength) return `${here}: must be at least ${many(s.minLength, "character")}`;
    if (n > s.maxLength) return `${here}: must be at most ${many(s.maxLength, "character")}`;
  } else if (typeof v === "number") {
    if (v < s.minimum) return `${here}: must be at least ${s.minimum}`;
    if (v > s.maximum) return `${here}: must be at most ${s.maximum}`;
  } else if (Array.isArray(v)) {
    if (v.length < s.minItems) return `${here}: must have at least ${many(s.minItems, "item")}`;
    if (v.length > s.maxItems) return `${here}: must have at most ${many(s.maxItems, "item")}`;
    if (s.uniqueItems && new Set(v.map((x) => JSON.stringify(x))).size < v.length) return `${here}: an item repeats an earlier item`;
    for (const [i, item] of v.entries()) {
      const no = refusal(s.items, item, `${at}/${i}`);
      if (no) return no;
    }
  } else if (v !== null && typeof v === "object") {
    for (const name of s.required ?? []) if (!Object.hasOwn(v, name)) return `${at}/${name}: is required`;
    for (const [name, value] of Object.entries(v)) {
      const own = s.properties && Object.hasOwn(s.properties, name);
      if (!own && s.additionalProperties === false) return `${at}/${name}: is not an allowed property`;
      const no = refusal(own ? s.properties[name] : s.additionalProperties, value, `${at}/${name}`);
      if (no) return no;
    }
  }
  return null;
}

/** A value `s` allows; `hints[name]()` makes a property's, where it is given. */
export function made(s, dice, hints = {}, name = "") {
  if (hints[name] && dice.yes(0.8)) return hints[name]();
  if (s === true || s === undefined || (!s.type && !s.enum)) return dice.json(2);
  if (s.enum) return dice.of(s.enum);
  switch (dice.of(list(s.type))) {
    case "null": return null;
    case "boolean": return dice.yes();
    case "integer": return Math.min(s.maximum ?? 2 ** 53, (s.minimum ?? 0) + dice.of([0, 1, 2, dice.int(12), dice.int(1000), dice.int(2 ** 31)]));
    case "number": return Math.min(s.maximum ?? 1e9, (s.minimum ?? 0) + dice.int(1e6) / dice.of([1, 8, 7]));
    case "array": return Array.from({ length: Math.min(s.maxItems ?? 6, (s.minItems ?? 0) + dice.int(4)) }, () => made(s.items, dice, hints, `${name}[]`));
    case "string": {
      const max = Math.min(s.maxLength ?? 400, 4000);
      const text = [...dice.text(max)].slice(0, max).join("");
      return [...text].length < (s.minLength ?? 0) ? "x".repeat(s.minLength) : text;
    }
    default: {
      const out = {};
      for (const [key, of] of Object.entries(s.properties ?? {})) {
        if ((s.required ?? []).includes(key) || dice.yes(0.5)) out[key] = made(of, dice, hints, key);
      }
      return out;
    }
  }
}
