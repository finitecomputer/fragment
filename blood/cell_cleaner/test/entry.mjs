// The cleaner's Worker, Rust's or Blood's, with its bucket's every call
// written down, and made to fail where a step says so. `PUT /seed/KEY` puts
// an object, `GET /holds?PREFIX` says what is there, `POST /do` is a step.
import built, * as beside from "./index.js";

const hex = (bytes) => [...new Uint8Array(bytes.buffer ?? bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
const said = (options = {}) =>
  Object.fromEntries(Object.entries(options).filter(([, v]) => v !== undefined && v !== null).map(([k, v]) => [k, k === "sha256" ? hex(v) : v instanceof Headers ? Object.fromEntries(v) : v]));

let skew = 0;
const clock = Date.now.bind(Date);
Date.now = () => clock() + skew;

// workers-rs takes a binding for a bucket by its class's name
class R2Bucket {
  #held;
  #calls;
  #faults;
  constructor(held, calls, faults) { this.#held = held; this.#calls = calls; this.#faults = faults.map((f) => ({ ...f })); }
  async #asked(op, what, go) {
    this.#calls.push([op, ...what]);
    const fault = this.#faults.find((f) => f.op === op && (f.nth === undefined || f.nth-- === 0));
    if (fault?.skew) skew += fault.skew;
    if (fault?.does === "throws") throw new Error(`${op}: We encountered an internal error. Please try again. (10001)`);
    if (fault?.does === "none") return null;
    const got = await go();
    return fault?.does ? changed(fault.does, got) : got;
  }
  head(key) { return this.#asked("head", [key], () => this.#held.head(key)); }
  get(key, options) { return this.#asked("get", [key, said(options)], () => this.#held.get(key, options)); }
  put(key, value, options) { return this.#asked("put", [key, value.byteLength ?? value.length, said(options)], () => this.#held.put(key, value, options)); }
  list(options) { return this.#asked("list", [said(options)], () => this.#held.list(options)); }
  delete(keys) { return this.#asked("delete", [keys], () => this.#held.delete(keys)); }
}

// an answer made another: a body with a byte changed, or a listing that
// never ends, that ends early, or that is empty with more after it
async function changed(how, got) {
  if (how === "endless") return { objects: got.objects, truncated: true, cursor: "again", delimitedPrefixes: [] };
  if (how === "empty") return { objects: [], truncated: true, cursor: "again", delimitedPrefixes: [] };
  if (how === "halved") return { objects: got.objects.slice(0, got.objects.length >> 1), truncated: false, delimitedPrefixes: [] };
  const body = new Uint8Array(await got.arrayBuffer());
  if (how === "flipped") body[body.length >> 1] ^= 0x40;
  const kept = how === "short" ? body.slice(0, body.length >> 1) : body;
  const answered = new Response(kept);
  return { key: got.key, size: got.size, uploaded: got.uploaded, range: got.range, checksums: how === "unsummed" ? {} : got.checksums, get body() { return answered.body; }, get bodyUsed() { return answered.bodyUsed; }, arrayBuffer: () => answered.arrayBuffer() };
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname.startsWith("/seed/")) {
      const body = await request.arrayBuffer();
      const sha256 = url.searchParams.has("unsummed") ? undefined : await crypto.subtle.digest("SHA-256", body);
      await env.BLOBS.put(decodeURIComponent(url.pathname.slice(6)), body, { sha256 });
      return new Response();
    }
    if (url.pathname === "/junk") {
      const { prefix, names } = await request.json();
      for (let at = 0; at < names.length; at += 50) await Promise.all(names.slice(at, at + 50).map((n) => env.BLOBS.put(prefix + n, n)));
      return new Response();
    }
    if (url.pathname === "/holds") {
      const holds = {};
      for (let cursor, more = true; more; ) {
        const page = await env.BLOBS.list({ prefix: url.searchParams.get("prefix"), cursor });
        for (const o of page.objects) holds[o.key] = `${o.size} ${o.etag}`;
        ({ truncated: more, cursor } = page);
      }
      return Response.json(holds);
    }
    const { method = "POST", path, body, until, faults = [] } = await request.json();
    skew = 0;
    const calls = [];
    const asked = new Request(`https://cleaner.internal/${path}`, method === "GET" ? { method } : { method, body: typeof body === "string" ? body : JSON.stringify(until === undefined ? body : { ...body, untilMs: Date.now() + until }) });
    const bound = { BLOBS: new R2Bucket(env.BLOBS, calls, faults) };
    const answer = await (typeof built === "function" ? new built(ctx, bound).fetch(asked) : built.fetch(asked, bound, ctx)).then(
      async (r) => ({ status: r.status, headers: Object.fromEntries(r.headers), body: await r.text() }),
      (e) => ({ threw: String(e?.message ?? e) }),
    );
    return Response.json({ ...answer, calls, deepest: beside.stats?.().deepest });
  },
};
