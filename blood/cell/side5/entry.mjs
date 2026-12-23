// Three objects of one build (Rust's or Blood's) among scripted neighbours:
// every call they make goes to the test, which answers it.
import { DurableObject } from "cloudflare:workers";
import * as built from "./index.js";

const real = Date.now.bind(Date);
let fixed = null;
Date.now = () => fixed ?? real();
let drawn = 0, seed = 0;
const fill = (into) => {
  const b = new Uint8Array(into.buffer, into.byteOffset, into.byteLength);
  drawn += 1;
  for (let i = 0; i < b.length; i++) b[i] = (drawn * 7 + i * (13 + (seed % 97)) + 5 + (seed >> (i % 5) * 5)) & 255;
  return into;
};
Object.defineProperty(crypto, "getRandomValues", { value: fill });
Object.defineProperty(crypto, "randomUUID", { value: () => { const b = fill(new Uint8Array(16)); b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128; const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join(""); return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`; } });

const around = (Cell) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      this.it = new Cell(ctx, env);
    }
    fetch(request) { return this.it.fetch(request); }
    async alarm(info) { await this.it.alarm(info); }
    async rang() { await this.ctx.storage.deleteAlarm(); await this.it.alarm({ retryCount: 0, isRetry: false }); }
    async held() {
      const { sql } = this.ctx.storage;
      const out = { alarm: await this.ctx.storage.getAlarm() };
      for (const { name } of sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%' ORDER BY name").toArray()) {
        const hex = (v) => (v instanceof ArrayBuffer ? "x" + [...new Uint8Array(v)].map((x) => x.toString(16).padStart(2, "0")).join("") : v);
        const rows = sql.exec(`SELECT * FROM "${name}"`).toArray().map((r) => Object.fromEntries(Object.entries(r).map(([k, v]) => [k, hex(v)])));
        if (rows.length) out[name] = rows;
      }
      const kv = this.ctx.storage.kv ? [...this.ctx.storage.kv.list()] : [...(await this.ctx.storage.list())];
      if (kv.length) out.__kv = kv.map(([k, v]) => [k, v instanceof ArrayBuffer || ArrayBuffer.isView(v) ? "bytes" : v]);
      return out;
    }
    sql(q) { return this.ctx.storage.sql.exec(q).toArray(); }
    again() { this.ctx.waitUntil(this.ctx.storage.sync().then(() => this.ctx.abort("again"))); }
  };
export class Principal extends around(built.PrincipalCell) {}
export class Vault extends around(built.VaultCell) {}
export class Migrations extends around(built.MigrationsCell) {}

const scripted = (binding) =>
  class extends DurableObject {
    async fetch(request) {
      const url = new URL(request.url);
      const headers = new Headers(request.headers);
      headers.set("x-side-to", `${binding}/${this.ctx.id.name}`);
      const body = request.body ? await request.arrayBuffer() : undefined;
      return this.env.SCRIPT.fetch("http://script" + url.pathname + url.search, { method: request.method, headers, body });
    }
  };
export class Registry extends scripted("REGISTRY") {}
export class Ledger extends scripted("LEDGER") {}
export class Fragment extends scripted("FRAGMENT") {}
export class Computer extends scripted("COMPUTER") {}
export class SearchIndex extends scripted("SEARCH_INDEX") {}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const q = url.searchParams;
    const at = () => env[q.get("binding")].getByName(q.get("name"));
    if (url.pathname === "/__clock") { fixed = Number(q.get("t")); drawn = 0; seed = Math.floor(fixed / 1000) % 1000003; return new Response("ok"); }
    if (url.pathname === "/__held") return Response.json(await at().held());
    if (url.pathname === "/__rang") { await at().rang(); return new Response("ok"); }
    if (url.pathname === "/__again") { await at().again(); return new Response("ok"); }
    if (url.pathname === "/__sql") return Response.json(await at().sql(q.get("q")));
    if (url.pathname === "/__r2") {
      const out = [];
      const list = await env[q.get("bucket")].list({ include: ["customMetadata", "httpMetadata"] });
      for (const o of list.objects) out.push([o.key, o.size, [...new Uint8Array(await crypto.subtle.digest("SHA-256", await (await env[q.get("bucket")].get(o.key)).arrayBuffer()))].slice(0, 8).join("."), o.customMetadata, o.httpMetadata?.contentType ?? null]);
      return Response.json(out);
    }
    if (url.pathname === "/__r2empty") { for (;;) { const l = await env[q.get("bucket")].list(); if (!l.objects.length) return new Response("ok"); await env[q.get("bucket")].delete(l.objects.map((o) => o.key)); } }
    if (url.pathname === "/__r2get") { const o = await env[q.get("bucket")].get(q.get("key")); return o ? new Response(o.body) : new Response("none", { status: 404 }); }
    if (url.pathname === "/__r2put") { await env[q.get("bucket")].put(q.get("key"), await request.arrayBuffer()); return new Response("ok"); }
    if (url.pathname === "/__object") {
      const to = new Request("https://object.internal" + q.get("path"), request);
      if (q.get("heads")) for (const [k, v] of Object.entries(JSON.parse(q.get("heads")))) to.headers.set(k, v);
      return at().fetch(to);
    }
    return new Response("no", { status: 404 });
  },
};
