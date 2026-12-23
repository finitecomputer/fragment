// The admin Worker for pages.mjs: the module under test (./admin/index.js,
// Rust's or Blood's), its clock and random bytes the driver's.
import { world } from "./shim.mjs";
import made, * as under from "./admin/index.js";

const Fetcher = class Fetcher {
  constructor(value) { this.value = value; }
  async get() { return this.value; }
};
const bound = (env) => ({ ...env, ...Object.fromEntries(Object.entries(env.SECRETS ?? {}).map(([k, v]) => [k, new Fetcher(v)])) });
export default {
  async fetch(request, env, ctx) {
    if (new URL(request.url).host === "side.invalid") {
      Object.assign(world, await request.json(), { drawn: 0 });
      return new Response(String(under.stats?.().deepest ?? 0)); // the most stack it has used, where it is built with "paint"
    }
    return typeof made === "function" ? new made(ctx, bound(env)).fetch(request) : made.fetch(request, bound(env), ctx);
  },
};
