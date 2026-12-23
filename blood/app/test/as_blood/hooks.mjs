import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const GLUE = new URL("../../js/app.mjs", import.meta.url);
const wasmOf = (name) => path.join(path.resolve(process.env.BLOOD_APPS), `${name}.wasm`);
const APP = /\/templates\/([a-z]+)\/app\.mjs$/;
// a module the connectors share, asked for by a test itself
const SHARED = /\/templates\/[a-z]+\/applib\/(parts|question|turn-status|command|edited)\.mjs$/;
const TEST = /\.test\.mjs$/;

// what `cloudflare:workers` is to an app, as the tests that load one have it
const WORKERS = `data:text/javascript,${encodeURIComponent("export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }")}`;

export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: WORKERS, shortCircuit: true };
  const from = context.parentURL ?? "";
  if (specifier === "./app.wasm" && from.startsWith(GLUE.href)) return { url: `${GLUE.href}?wasm=${new URL(from).searchParams.get("name")}`, shortCircuit: true, format: "module" };
  const found = await next(specifier, context);
  if (SHARED.test(found.url) && TEST.test(from) && existsSync(wasmOf("applib"))) return { url: new URL("./applib.mjs", import.meta.url).href, shortCircuit: true, format: "module" };
  const name = APP.exec(found.url)?.[1];
  if (!name || !existsSync(wasmOf(name))) return found;
  return { url: `${found.url}?blood=${name}`, shortCircuit: true, format: "module" };
}

export async function load(url, context, next) {
  const at = new URL(url);
  const blood = at.searchParams.get("blood");
  if (blood) return { format: "module", shortCircuit: true, source: wrapped(url.slice(0, url.indexOf("?")), blood) };
  if (!url.startsWith(`${GLUE.href}?`)) return next(url, context);
  const wasm = at.searchParams.get("wasm");
  if (wasm) return { format: "module", shortCircuit: true, source: `import { readFileSync } from "node:fs"; export default new WebAssembly.Module(readFileSync(${JSON.stringify(wasmOf(wasm))}));` };
  return { format: "module", shortCircuit: true, source: loosened(readFileSync(fileURLToPath(GLUE), "utf8")) };
}

/** What the test's `app.mjs` is: the module's own exports, its App in Blood. */
function wrapped(original, name) {
  return `
    export * from ${JSON.stringify(`${original}?js`)};
    import { App as Written } from ${JSON.stringify(`${original}?js`)};
    import { App as Blood, plainly } from ${JSON.stringify(`${GLUE.href}?name=${name}`)};
    // a query its JavaScript answers at once is asked at once here too
    for (const op of Object.getOwnPropertyNames(Written.prototype)) if (Written.prototype[op].constructor.name === "Function") plainly.add(op);
    export class App extends Blood {
      constructor(ctx, env) {
        if (!ctx.storage.transactionSync) ctx.storage.transactionSync = (f) => f();
        super(ctx, env);
      }
    }
    // what is no operation of the app's, but a test uses to set it up
    for (const name of Object.getOwnPropertyNames(Written.prototype)) if (!(name in App.prototype)) App.prototype[name] = Written.prototype[name];`;
}

/** The glue, for a test's own job: its steps may take their time, and are always taken. */
function loosened(source) {
  const swap = (text, a, b) => {
    if (!text.includes(a)) throw new Error(`js/app.mjs has no ${a}`);
    return text.replace(a, b);
  };
  let out = swap(source, "return step ? this.#taken(settled) : settled;", "return settled;");
  out = swap(out, "[QUERY]: function (input, it) { return runAsync(", "[QUERY]: function (input, it) { return (plainly.has(name) ? run : runAsync)(");
  // a test calls with as much of a caller as its app reads
  out = swap(out, "function caller(it) {", "const NOBODY = { principal: '', role: '', run: 1, attempt: 1, via: '', fragment: '' };\nfunction caller(some) {\n  const it = Object.fromEntries(['principal', 'agent', 'role', 'run', 'attempt', 'via', 'fragment', 'door', 'inbox'].map((k) => [k, some?.[k] ?? NOBODY[k]]));");
  // a test's answer to a fetch is as much of one as its app reads
  out = swap(out, "headers: Object.fromEntries(r.headers), body: r.body,", "headers: Object.fromEntries(r.headers ?? []), body: r.body ?? words(r),");
  out += `\nfunction words(r) { try { return JSON.stringify(r.json()); } catch { return ""; } }`;
  return `${out}\nexport const plainly = new Set();`;
}
