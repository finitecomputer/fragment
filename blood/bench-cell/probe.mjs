// Before any module of a side: which Wasm memory each one made. A module is
// known by its bytes' own name, so both sides' ways of starting are seen.
import main from "./main/index_bg.wasm";
import registry from "./registry/index_bg.wasm";
import search from "./search-index/index_bg.wasm";
import agent from "./finite-agent/index_bg.wasm";
const NAMES = new Map([[main, "main"], [registry, "registry"], [search, "search-index"], [agent, "finite-agent"]]);
const made = [];
const Real = WebAssembly.Instance;
WebAssembly.Instance = function Instance(module, imports) {
  const i = new Real(module, imports);
  made.push([NAMES.get(module) ?? "other", i.exports.memory]);
  return i;
};
WebAssembly.Instance.prototype = Real.prototype;
/** Each module's instances: how many, and the bytes of their memories. */
export const memories = () => Object.fromEntries([...NAMES.values()].map((n) => { const all = made.filter(([m]) => m === n).map(([, m]) => m.buffer.byteLength); return [n, { instances: all.length, bytes: all.reduce((a, b) => a + b, 0) }]; }));
