// The heap by itself, beside a simple model: random `malloc`, `free`,
// `realloc`, `calloc` and `posix_memalign`, each block with a pattern of its
// own that must still be there when it goes.
//   node alloc_test.mjs ALLOC.wasm [STEPS] [SEED]
import { readFileSync } from "node:fs";

const [wasm, steps = "2000000", seed = "1"] = process.argv.slice(2);
const module = new WebAssembly.Module(readFileSync(wasm));
let state = Number(seed) * 2654435761 >>> 0 || 1;
const random = (n) => {
  state ^= state << 13; state >>>= 0; state ^= state >>> 17; state ^= state << 5; state >>>= 0;
  return state % n;
};
const fail = (why) => { throw new Error(why); };

const made = () => new WebAssembly.Instance(module, { env: { __blood_trap_double_free: () => fail("misused") } }).exports;

// Sizes as a cell asks for them: mostly small, now and then a page, seldom much more.
const size = () => {
  const kind = random(100);
  if (kind < 70) return random(200);
  if (kind < 92) return random(2000);
  if (kind < 99) return random(40000);
  return random(900000);
};

function run(count, most) {
  const heap = made();
  const blocks = [];
  let bytes = 0, peak = 0;
  // who has each 8 bytes
  let owner = new Int32Array(0);
  const view = () => new Uint8Array(heap.memory.buffer);
  const took = (at, n, id) => {
    if (owner.length < heap.memory.buffer.byteLength >> 3) {
      const wider = new Int32Array(heap.memory.buffer.byteLength >> 3);
      wider.set(owner);
      owner = wider;
    }
    if (at % 16) fail(`${at} is not aligned`);
    if (at + n > heap.memory.buffer.byteLength) fail(`${at} + ${n} is past the memory`);
    for (let i = at >> 3; i < at + n + 7 >> 3; i++) {
      if (owner[i]) fail(`${at} + ${n} is block ${owner[i]}'s`);
      owner[i] = id;
    }
  };
  const gone = (b) => owner.fill(0, b.at >> 3, b.at + b.n + 7 >> 3);
  // its first bytes, some between and its last ones
  const each = (b, n, whole, does) => {
    const m = view().subarray(b.at, b.at + b.n);
    for (let i = 0; i < n; i += i < 256 ? 1 : 64) does(m, i);
    if (whole) for (let i = Math.max(0, n - 16); i < n; i++) does(m, i);
  };
  const holds = (b, n, whole) => each(b, n, whole, (m, i) => { if (m[i] !== (b.id + i & 255)) fail(`block ${b.id} of ${b.n} lost byte ${i}`); });
  const write = (b) => each(b, b.n, true, (m, i) => { m[i] = b.id + i; });
  const out = heap.malloc(4);
  took(out, 4, -1);
  for (let step = 1; step <= count; step++) {
    const kind = random(100);
    if (blocks.length && (kind < 45 || bytes > most)) {
      // the young go first, as a request's do
      const i = random(3) ? Math.max(0, blocks.length - 1 - random(40)) : random(blocks.length);
      const b = blocks[i];
      holds(b, b.n, true);
      gone(b);
      heap.free(b.at);
      bytes -= b.n;
      blocks[i] = blocks[blocks.length - 1];
      blocks.pop();
    } else if (blocks.length && kind < 60) {
      const b = blocks[Math.max(0, blocks.length - 1 - random(10))], old = b.n, n = random(2) ? old * 2 % 3000000 : size();
      gone(b);
      b.at = heap.realloc(b.at, n) || fail("no memory");
      b.n = n;
      holds(b, Math.min(n, old), n >= old);
      bytes += n - old;
      took(b.at, n, b.id);
      write(b);
    } else {
      const n = size(), id = step;
      let at;
      if (kind < 64) {
        at = heap.calloc(n, 1);
        if (view().subarray(at, at + n).some((x) => x)) fail("calloc's is not zeros");
      } else if (kind < 68) {
        const align = 32 << random(8);
        if (heap.posix_memalign(out, align, n)) fail("posix_memalign");
        at = new DataView(heap.memory.buffer).getUint32(out, true);
        if (at % align) fail(`${at} is not aligned to ${align}`);
      } else at = heap.malloc(n);
      const b = { at: at || fail("no memory"), n, id };
      took(at, n, id);
      write(b);
      blocks.push(b);
      bytes += n;
      peak = Math.max(peak, bytes);
    }
  }
  for (const b of blocks) { holds(b, b.n, true); heap.free(b.at); }
  heap.free(out);
  // all of it is one again: as much as was ever held fits where it was
  const before = heap.memory.buffer.byteLength;
  if (!heap.malloc(before - 200000 - heap.__heap_base)) fail("no memory");
  if (heap.memory.buffer.byteLength !== before) fail("the free chunks did not join up");
  return `held ${peak}, memory ${before}`;
}

const misuse = (name, does) => {
  let said = "";
  try { does(made()); } catch (e) { said = e.message; }
  if (said !== "misused") fail(`${name}: ${said || "let through"}`);
};
misuse("a small block twice", (h) => { const p = h.malloc(40); h.free(p); h.free(p); });
misuse("a large block twice", (h) => { const p = h.malloc(40000); h.malloc(8); h.free(p); h.free(p); });
misuse("the last block twice", (h) => { const p = h.malloc(40000); h.free(p); h.free(p); });
misuse("a joined block twice", (h) => { const a = h.malloc(4000), b = h.malloc(4000); h.malloc(8); h.free(a); h.free(b); h.free(b); });
misuse("twice, after others were joined up", (h) => { const p = h.malloc(40); h.malloc(8); h.free(p); h.malloc(5000000); h.free(p); });
misuse("inside a block", (h) => h.free(h.malloc(400) + 16));
misuse("beside a block", (h) => h.free(h.malloc(400) + 4));
misuse("not of the heap", (h) => { h.malloc(8); h.free(1024); });
misuse("realloc of what is gone", (h) => { const p = h.malloc(40); h.free(p); h.realloc(p, 80); });

for (const most of [200000, 4000000, 30000000]) console.log(run(Number(steps), most));
console.log("ok");
