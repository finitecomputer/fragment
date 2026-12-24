// The high half of a product beside BigInt's:  node mul_test.mjs MUL.wasm
import { readFileSync } from "node:fs";

const { __blood_wasm_mul_high: high } = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(process.argv[2]))).exports;
const word = () => BigInt(Math.floor(Math.random() * 2 ** 32));
const edges = [0n, 1n, 2n, 0xFFFFFFFFn, 0x100000000n, 0x100000001n, 0xFFFFFFFF00000000n, 0x8000000000000000n, 0xFFFFFFFFFFFFFFFFn, 0x1000003D1n];
const check = (a, b) => {
  if (BigInt.asUintN(64, high(a, b)) !== (a * b) >> 64n) throw new Error(`${a} * ${b}`);
};
for (const a of edges) for (const b of edges) check(a, b);
for (let i = 0; i < 2000000; i++) {
  const a = word() << 32n | word(), b = word() << 32n | word();
  check(a, b);
  check(a, edges[i % edges.length]);
}
console.log("ok");
