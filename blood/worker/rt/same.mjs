// same.mjs OLD.wasm NEW.wasm [STEPS] [SEED]: same.py's two modules, and a model
// of what a string and a vector are, through the same steps by chance.
import { readFileSync } from "node:fs";

const [, , older, newer, steps = "400000", seed = "1"] = process.argv;
let state = BigInt(seed) * 0x9e3779b97f4a7c15n + 1n;
const random = (below) => {
  state = (state * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn;
  return Number((state >> 33n) % BigInt(below));
};
const pick = (list) => list[random(list.length)];
const fail = (why) => {
  console.error("not the same, after " + step + " steps: " + why);
  console.error("memory: " + both.map((m) => m.bytes(0, 0).buffer.byteLength + (m.stopped ? ", stopped: " + m.stopped : "")).join("; "));
  process.exit(1);
};
let step = 0;

class Trap extends Error {}
function made(path) {
  const module = new WebAssembly.Module(readFileSync(path));
  const imports = {};
  for (const { module: from, name, kind } of WebAssembly.Module.imports(module)) {
    if (kind === "function") (imports[from] ??= {})[name] = () => { throw new Trap(name); };
  }
  const { exports } = new WebAssembly.Instance(module, imports);
  const view = () => new DataView(exports.memory.buffer);
  const bytes = (at, n) => new Uint8Array(exports.memory.buffer, at, n);
  const out = exports.malloc(64);
  return {
    exports, view, bytes, out,
    // calls, and says whether the program stopped
    call(name, ...args) {
      const stack = exports.__stack_pointer.value;
      try {
        exports[name](...args);
        return true;
      } catch (e) {
        if (!(e instanceof Trap || e instanceof WebAssembly.RuntimeError)) throw e;
        this.stopped = e.message;
        exports.__stack_pointer.value = stack;
        return false;
      }
    },
    long: (at) => view().getBigUint64(at, true),
  };
}
const both = [made(older), made(newer)];
const VIEW = 0xb000000000000000n;

// Text to push and slice: the same in both memories, characters of 1 to 4 bytes
const source = new TextEncoder().encode(Array.from({ length: 6000 }, () => pick(["a", "b", " ", "z", "é", "€", "😀", "x", "1", "\n"])).join(""));
for (const m of both) {
  m.source = m.exports.malloc(source.length + 8);
  m.bytes(m.source, source.length).set(source);
}
const begins = (text, at) => at === text.length || (text[at] & 0xc0) !== 0x80;
function piece(text, most) {
  let from = random(text.length + 1), to = Math.min(text.length, from + random(most + 1));
  while (!begins(text, from)) from--;
  while (!begins(text, to)) to--;
  return [from, Math.max(from, to)];
}

// A string in both, and as it should be
const strings = Array.from({ length: 40 }, () => ({ at: both.map((m) => m.exports.malloc(24)), is: new Uint8Array() }));
const short = () => pick([1, 3, 8, 16, 24, 24, 40, 70, 200, 5000]);

function data(m, at) {
  const cap = m.long(at + 16);
  const tag = Number(cap >> 56n);
  if (tag >= 0x80 && tag < 0xa0) return [at, tag & 31, cap];
  return [m.view().getUint32(at, true), Number(m.long(at + 8)), cap];
}
function look(at, is, what) {
  both.forEach((m, i) => {
    const [p, n, cap] = data(m, at[i]);
    const which = what + (i ? " (new)" : " (old)");
    if (p === 0 && n) fail(which + ": no block");
    if (n !== is.length || Buffer.compare(m.bytes(p, n), is)) fail(`${which}: "${Buffer.from(m.bytes(p, n))}" for "${Buffer.from(is)}"`);
    if (p === at[i]) {
      if (n > 23 || !n && i) fail(which + ": a small one of " + n);
      if (m.bytes(p + n, 23 - n).some((b) => b)) fail(which + ": a small one's end is not zeros");
    } else if (BigInt.asIntN(64, cap) > 0n) {
      if (n > Number(cap)) fail(which + ": more than there is room for");
      if (m.long(p + Number(cap)) !== 0n) fail(which + ": no zeros after its room");
    }
  });
}
const letGo = (s) => both.forEach((m, i) => m.call("drop", m.long(s.at[i]), m.long(s.at[i] + 16)) || fail("a string let go"));
const literal = (s, from, to) => {
  letGo(s);
  both.forEach((m, i) => {
    m.view().setBigUint64(s.at[i], BigInt(m.source + from), true);
    m.view().setBigUint64(s.at[i] + 8, BigInt(to - from), true);
    m.view().setBigUint64(s.at[i] + 16, 0n, true);
  });
  s.is = source.slice(from, to);
};
const joined = (a, b) => {
  const out = new Uint8Array(a.length + b.length);
  out.set(a);
  out.set(b, a.length);
  return out;
};
const take = (s, what) => {
  // what `out` has is this string's now
  letGo(s);
  both.forEach((m, i) => m.bytes(s.at[i], 24).set(m.bytes(m.out, 24)));
  look(s.at, s.is, what);
};

const strs = {
  literal() {
    literal(pick(strings), ...piece(source, short()));
  },
  text() {
    const s = pick(strings), [from, to] = piece(source, short());
    for (const m of both) m.call("text", m.out, BigInt(m.source + from), BigInt(to - from)) || fail("text");
    s.is = source.slice(from, to);
    take(s, "text");
  },
  push() {
    const s = pick(strings), [from, to] = piece(source, short());
    if (s.is.length > 40000) return literal(s, 0, 0);
    const kind = random(2);
    both.forEach((m, i) => {
      if (kind) m.call("push", s.at[i], m.source + from, BigInt(to - from)) || fail("push");
      else pushed(m, s.at[i], m.source + from, to - from);
    });
    s.is = joined(s.is, source.slice(from, to));
    look(s.at, s.is, "push");
  },
  // a piece of a string at the end of another, or of itself
  own() {
    const s = pick(strings), t = random(2) ? s : pick(strings), [from, to] = piece(t.is, short());
    if (s.is.length > 40000) return literal(s, 0, 0);
    both.forEach((m, i) => {
      const [p] = data(m, t.at[i]);
      if (step % 2) m.call("push", s.at[i], p + from, BigInt(to - from)) || fail("push of its own");
      else pushed(m, s.at[i], p + from, to - from);
    });
    s.is = joined(s.is, t.is.slice(from, to));
    look(s.at, s.is, "push of its own");
  },
  slice() {
    const s = pick(strings), t = pick(strings), view = random(2);
    let [from, to] = random(4) ? piece(s.is, short()) : [random(s.is.length + 3), random(s.is.length + 3)];
    if (s === t) return;
    const right = from <= to && to <= s.is.length && begins(s.is, from) && begins(s.is, to);
    const went = both.map((m, i) => m.call("slice", m.out, s.at[i], BigInt(from), BigInt(to), view));
    if (went[0] !== right || went[1] !== right) fail(`slice ${from}..${to} of ${s.is.length}: ${went}, for ${right}`);
    if (!right) return;
    const is = s.is.slice(from, to), out = both.map((m) => m.out);
    look(out, is, "slice");
    const caps = both.map((m) => data(m, m.out)[2]);
    if ((caps[0] === VIEW) !== (caps[1] === VIEW) || (caps[0] === 0n) !== (caps[1] === 0n)) fail(`slice: ${caps}`);
    if (!view) {
      t.is = is;
      return take(t, "slice");
    }
    copy(t, out, is);
  },
  clone() {
    const s = pick(strings), t = pick(strings);
    if (s !== t) copy(t, s.at, s.is);
  },
  drop() {
    literal(pick(strings), 0, 0);
  },
};
function pushed(m, at, q, n) {
  m.call("pushed", m.out, BigInt(at), BigInt(q), BigInt(n)) || fail("push of bytes");
  m.bytes(at, 24).set(m.bytes(m.out, 24));
}
function copy(t, at, is) {
  both.forEach((m, i) => m.call("clone", m.out, m.long(at[i]), m.long(at[i] + 8), m.long(at[i] + 16)) || fail("clone"));
  t.is = is.slice();
  take(t, "clone");
}

// A vector: its block, how many items it has and has room for, in both
const SIZES = [0, 1, 1, 2, 3, 4, 8, 8, 12, 16, 24, 24, 32, 40, 64, 80, 1100];
const vectors = Array.from({ length: 30 }, () => ({ item: pick(SIZES), at: [0, 0], cap: [0, 0], len: 0, is: new Uint8Array() }));
function check(v, what) {
  both.forEach((m, i) => {
    const which = what + (i ? " (new)" : " (old)") + ` of ${v.item}`;
    if (v.cap[i] < v.len) fail(`${which}: room for ${v.cap[i]} of ${v.len}`);
    if (Buffer.compare(m.bytes(v.at[i], v.len * v.item), v.is)) fail(which + ": other items");
    if (v.at[i] % 8 || (v.cap[i] && v.at[i] % 16)) fail(which + ": not aligned");
    if (v.cap[i] && v.item && m.long(v.at[i] + v.cap[i] * v.item) !== 0n) fail(which + ": no zeros after its room");
  });
}
const freed = (v) => both.forEach((m, i) => v.cap[i] && (m.call("let_go", BigInt(v.at[i]), BigInt(v.cap[i]), BigInt(v.item)) || fail("a vector let go")));
const now = (v, i, words = 2) => {
  const m = both[i];
  v.at[i] = Number(m.long(m.out));
  v.cap[i] = Number(m.long(m.out + 8 * (words - 1)));
};
const some = (n) => Uint8Array.from({ length: n }, () => random(256));
const vecs = {
  push() {
    const v = pick(vectors), aligned = random(2), one = some(v.item);
    if (v.len * v.item > 60000 || v.len > 3000) return vecs.drop();
    both.forEach((m, i) => {
      if (v.len === v.cap[i]) {
        const args = [m.out, BigInt(v.at[i]), BigInt(v.len), BigInt(v.cap[i]), BigInt(v.item)];
        m.call(aligned ? "grow_aligned" : "grow", ...args) || fail("grow");
        now(v, i);
      }
      m.bytes(v.at[i] + v.len * v.item, v.item).set(one);
    });
    v.is = joined(v.is, one);
    v.len++;
    check(v, "grow");
  },
  many() {
    const before = step;
    for (let i = 0; i < 20; i++) vecs.push();
    step = before;
  },
  // `flag`: bytes, whose length is all there is asked for
  resize() {
    const v = pick(vectors), flag = v.item === 1 && random(2) === 1;
    const target = random(3) ? v.len + random(40) : random(v.len + 2);
    both.forEach((m, i) => {
      m.call("resize", m.out, BigInt(v.at[i]), BigInt(v.len), BigInt(v.cap[i]), BigInt(flag ? v.len : v.item), BigInt(target), flag ? 1 : 0) || fail("resize");
      now(v, i, 3);
      const len = Number(m.long(m.out + 8)), room = v.cap[i];
      if (room < target) fail(`resize: room for ${room} of ${target}`);
      // how much of what there was is left goes by the room, where fewer are asked for
      if (len !== (flag ? target : Math.min(v.len, room))) fail(`resize to ${target}: ${len} of ${v.len}, room for ${room}`);
    });
    v.len = Math.min(v.len, target, ...v.cap);
    v.is = v.is.slice(0, v.len * v.item);
    check(v, "resize");
  },
  copy() {
    const v = pick(vectors), t = pick(vectors);
    if (v === t) return;
    const count = v.len + (random(3) ? 0 : random(9)), len = random(4) ? v.len : random(v.len + 1);
    freed(t);
    t.item = v.item;
    both.forEach((m, i) => {
      m.call("copy", m.out, BigInt(v.at[i]), BigInt(count), BigInt(len), BigInt(v.item)) || fail("copy");
      now(t, i, 3);
      const kept = Number(m.long(m.out + 8));
      if (kept !== (v.at[i] || !v.item ? len : 0)) fail(`copy of ${len}: ${kept}`);
    });
    t.len = len;
    t.is = v.is.slice(0, len * v.item);
    check(t, "copy");
  },
  made() {
    const v = pick(vectors), count = random(60), zeros = random(2);
    freed(v);
    v.item = pick(SIZES);
    both.forEach((m, i) => {
      m.call(zeros ? "zeroed" : "items", m.out, BigInt(count), BigInt(v.item)) || fail("a block");
      v.at[i] = Number(m.long(m.out));
      v.cap[i] = Math.max(count, 1);
    });
    v.len = zeros ? count : 0;
    v.is = new Uint8Array(v.len * v.item);
    check(v, "a block");
  },
  drop() {
    const v = pick(vectors);
    freed(v);
    Object.assign(v, { item: pick(SIZES), at: [0, 0], cap: [0, 0], len: 0, is: new Uint8Array() });
  },
};

const kinds = [...Object.values(strs), strs.push, strs.push, strs.own, ...Object.values(vecs), vecs.push, vecs.many];
for (const s of strings) both.forEach((m, i) => m.bytes(s.at[i], 24).fill(0));
for (const s of strings) literal(s, 0, 0);
for (; step < Number(steps); step++) pick(kinds)();
for (const s of strings) look(s.at, s.is, "in the end");
for (const v of vectors) check(v, "in the end");

// What no memory is enough for stops both
for (const [name, args] of [
  ["items", [0, 1n << 48n, 1n]], ["items", [0, 1n << 32n, 1n]], ["items", [0, 1n << 40n, 1n << 40n]], ["items", [0, 0x7fffffffn, 1n]], ["items", [0, 1n << 20n, 1n << 13n]],
  ["zeroed", [0, 1n << 32n, 8n]], ["zeroed", [0, 1n << 48n, 1n]], ["grow", [0, 8n, 1n << 31n, 1n << 31n, 8n]], ["grow", [0, 8n, 1n << 28n, 1n << 28n, 24n]],
  ["copy", [0, 8n, 1n << 33n, 0n, 1n]], ["resize", [0, 0n, 0n, 0n, 1n, 1n << 32n, 0]], ["let_go", [12n, 1n, 1n]], ["drop", [12n, 1n]],
]) {
  const went = both.map((m) => m.call(name, ...(typeof args[0] === "number" ? [m.out, ...args.slice(1)] : args)));
  if (went[0] || went[1]) fail(`${name}(${args}) went on: ${went}`);
}
console.log(`ok: ${steps} steps, seed ${seed}`);
