// The repo's own tests of its templates' apps, run on the Blood ports as
// they are, not a word changed:
//
//   BLOOD_APPS=<folder of NAME.wasm> node --import <this file> --test crates/templates/tests/board_app.test.mjs
//
// Where a test imports templates/NAME/app.mjs and there is a NAME.wasm, it
// gets the Blood app behind the platform's own `js/app.mjs`; whatever else
// that module exports (limits, helpers) stays its own. Needs a Node with
// WebAssembly's JSPI (24 and `--experimental-wasm-jspi`, or later).
import { register } from "node:module";

if (typeof WebAssembly.promising !== "function") throw new Error("this Node has no JSPI: use 24 with --experimental-wasm-jspi, or a later one");
register(new URL("./hooks.mjs", import.meta.url).href);
