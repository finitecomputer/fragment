// Nothing under a stack is ever written, however a program runs down it, and
// a stack can be used but for the reserve (../stack.py; the module: stack.py).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import path from "node:path";

const module = new WebAssembly.Module(readFileSync(path.join(process.env.WORKER_OUT, "stack.wasm")));
const STACK = 64 * 1024, RESERVE = 8 * 1024;

/** A fresh stack in the middle of fresh memory: what `run` gives on it, and that nothing below it is written. */
function on(run, under = 0) {
  const { memory, __stack_pointer: pointer, __set_stack_limits: limits, ...wasm } = new WebAssembly.Instance(module).exports;
  const end = memory.grow(8) * 65536 + 4 * 65536, below = () => new Uint8Array(memory.buffer, 0, end);
  below().fill(0xaa, end - 4 * 65536);
  const before = below().slice();
  pointer.value = end + STACK - under;
  try {
    limits(end + STACK, end);
    return run(wasm);
  } finally {
    assert.ok(Buffer.from(before).equals(Buffer.from(below())), "written under the stack");
  }
}
const ends = (run, under) => assert.throws(() => on(run, under), WebAssembly.RuntimeError);

test("a function that calls itself", () => {
  const deep = Math.floor((STACK - RESERVE) / 64) - 1;
  assert.equal(on((wasm) => wasm.down(deep)), deep);
  ends((wasm) => wasm.down(STACK / 64 + 1));
  ends((wasm) => wasm.down(1_000_000));
});

test("a function that comes round to itself through the table", () => {
  const deep = Math.floor((STACK - RESERVE) / 64) - 1;
  assert.equal(on((wasm) => wasm.round(deep)), deep);
  ends((wasm) => wasm.round(STACK / 64 + 1));
});

test("a frame on a round address", () => {
  assert.equal(on((wasm) => wasm.aligned(400)), 400);
  ends((wasm) => wasm.aligned(STACK / 64 + 1));
});

test("a row of functions, each with a frame of its own", () => {
  assert.equal(on((wasm) => wasm.row(7)), 7);
  for (let under = STACK - RESERVE; under >= STACK - 42000; under -= 1000) ends((wasm) => wasm.row(7), under);
});

test("a frame larger than the stack", () => {
  ends((wasm) => wasm.broad(7));
});

test("a stack that is as good as used up", () => {
  assert.equal(on(() => 1, STACK - RESERVE), 1);
  ends(() => 1, STACK - RESERVE + 16);
});
