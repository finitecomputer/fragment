// The cleaner Worker of one build over a bucket held in the isolate, so what
// is timed is the cleaner and not the emulator's R2: real disks (made by
// cell_cleaner/test/disks), put back as they were before every pass.
import built from "./index.js";

const under = new Map(); // the disks as they came: key → {bytes, sum}
let held = new Map();
const uploaded = new Date(1.7e12);
const object = (key, o, bytes) => {
  const answered = bytes && new Response(bytes);
  return { key, size: o.bytes.length, uploaded, etag: "e", httpEtag: '"e"', version: "v", range: bytes ? { offset: 0, length: bytes.length } : undefined, checksums: { sha256: o.sum, toJSON: () => ({}) }, httpMetadata: {}, customMetadata: {}, writeHttpMetadata() {}, ...(answered ? { get body() { return answered.body; }, get bodyUsed() { return answered.bodyUsed; }, arrayBuffer: () => answered.arrayBuffer(), text: () => answered.text() } : {}) };
};
// workers-rs takes a binding for a bucket by its class's name
class R2Bucket {
  async head(key) { const o = held.get(key); return o ? object(key, o) : null; }
  async get(key, { range } = {}) {
    const o = held.get(key);
    if (!o) return null;
    const from = range?.suffix !== undefined ? Math.max(0, o.bytes.length - range.suffix) : range?.offset ?? 0;
    return object(key, o, o.bytes.subarray(from, range?.length === undefined ? undefined : from + range.length));
  }
  async put(key, value) {
    const bytes = typeof value === "string" ? new TextEncoder().encode(value) : new Uint8Array(value.buffer ?? value, value.byteOffset ?? 0, value.byteLength).slice();
    const o = { bytes, sum: await crypto.subtle.digest("SHA-256", bytes) };
    held.set(key, o);
    return object(key, o);
  }
  async list({ prefix = "", cursor, limit = 1000, startAfter } = {}) {
    const keys = [...held.keys()].filter((k) => k.startsWith(prefix)).sort(), from = cursor ? Number(cursor) : startAfter ? keys.findIndex((k) => k > startAfter) : 0;
    const page = from < 0 ? [] : keys.slice(from, from + limit), truncated = from >= 0 && from + limit < keys.length;
    return { objects: page.map((k) => object(k, held.get(k))), truncated, ...(truncated ? { cursor: String(from + limit) } : {}), delimitedPrefixes: [] };
  }
  async delete(keys) { for (const k of [].concat(keys)) held.delete(k); }
}

let jobs = {};
export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname.startsWith("/seed/")) {
      const bytes = new Uint8Array(await request.arrayBuffer());
      under.set(decodeURIComponent(url.pathname.slice(6)), { bytes, sum: await crypto.subtle.digest("SHA-256", bytes) });
      return new Response();
    }
    const asked = await request.json();
    if (asked.do === "take") { jobs = asked.jobs; return Response.json([...under.keys()].length); }
    let bad = 0; const other = [], bound = { BLOBS: new R2Bucket() };
    for (let n = 0; n < asked.n; n++) for (const { path, body, status, says } of jobs[asked.do]) {
      held = new Map(under);
      const call = new Request(`https://cleaner.internal/${path}`, { method: "POST", body: JSON.stringify({ ...body, untilMs: Date.now() + 600_000 }) });
      const r = await (typeof built === "function" ? new built(ctx, bound).fetch(call) : built.fetch(call, bound, ctx)).then(async (x) => ({ status: x.status, text: await x.text() }), (e) => ({ status: -1, text: String(e?.message ?? e) }));
      if (r.status !== (status ?? 200) || (says && r.text !== says)) { bad += 1; if (other.length < 5) other.push([path, r.status, r.text.slice(0, 300)]); }
      if (asked.tell) other.push([path, r.status, r.text, held.size - under.size]);
    }
    return Response.json({ bad, other });
  },
};
