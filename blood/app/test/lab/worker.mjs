// The lab's Worker: a Durable Object that loads an app through the Worker
// Loader as the cell does (cell/src/js.rs, `worker_code`), the JavaScript
// one and the Blood one each in a facet of its own, and calls them.
import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";

const apps = new Map();
// what the capabilities answer, a room's own: { files: {path: text}, bytes: {path: base64},
// ghosts: {path: size} (listed, and gone when read), blobs: {path: size}, results: … }
const worlds = new Map();
const worldOf = (room) => {
  if (!worlds.has(room)) worlds.set(room, { files: {}, bytes: {}, ghosts: {}, blobs: {}, sources: {}, fences: {}, asked: [], refuse: [], results: null, clear: false });
  return worlds.get(room);
};
const sizeOf = (text) => new TextEncoder().encode(text).length;

export class Files extends WorkerEntrypoint {
  get #world() { return worldOf(this.ctx.props.fragment); }
  get #files() { return this.#world.files; }
  read(path) {
    const { [path]: raw } = this.#world.bytes;
    if (raw !== undefined) return new Uint8Array(bytesOf(raw));
    const text = this.#files[path];
    return text === undefined ? null : new TextEncoder().encode(text);
  }
  list(prefix = "") {
    const { files, bytes, ghosts, blobs } = this.#world;
    const all = [
      ...Object.keys(files).map((path) => ({ path, size: sizeOf(files[path]) })),
      ...Object.keys(bytes).map((path) => ({ path, size: bytesOf(bytes[path]).byteLength })),
      ...Object.keys(ghosts).map((path) => ({ path, size: ghosts[path] })),
      ...Object.keys(blobs).map((path) => ({ path, size: blobs[path], blob: true })),
    ];
    return all.filter(({ path }) => path.startsWith(prefix)).sort((a, b) => (a.path < b.path ? -1 : 1));
  }
  stat(path) {
    const text = this.#files[path];
    return text === undefined ? null : { path, size: sizeOf(text), sha: `sha-${path}-${sizeOf(text)}`, commit: `c${sizeOf(text)}` };
  }
}

// The fragment's index as crates/templates/tests/brain_app.test.mjs has it.
export class Search extends WorkerEntrypoint {
  get #world() { return worldOf(this.ctx.props.fragment); }
  #refused(code, status, extra) {
    return { error: { message: code, code, status, cleared: false, fence: null, retry_after_ms: null, ...extra } };
  }
  upsert(src) {
    const w = this.#world;
    w.asked.push(["upsert", src]);
    const no = w.refuse.shift();
    if (no) return this.#refused(no.code, no.status, no);
    const stored = w.fences[src.source];
    if (src.fence !== undefined && stored !== undefined && src.fence < stored) return this.#refused("conflict", 409, { fence: stored });
    const cleared = w.clear;
    if (cleared) w.sources = {};
    w.clear = false;
    const written = w.sources[src.source]?.revision !== src.revision;
    if (src.fence !== undefined) w.fences[src.source] = Math.max(stored ?? 0, src.fence);
    w.sources[src.source] = { revision: src.revision };
    return { answer: { source: src.source, revision: src.revision, written, chunks: src.sections.length, cleared } };
  }
  delete(d) {
    const { source, fence } = typeof d === "string" ? { source: d } : d;
    const w = this.#world;
    w.asked.push(["delete", { source, fence }]);
    const no = w.refuse.shift();
    if (no) return this.#refused(no.code, no.status, no);
    const stored = w.fences[source];
    if (fence !== undefined && stored !== undefined && fence < stored) return this.#refused("conflict", 409, { fence: stored });
    if (fence !== undefined) w.fences[source] = Math.max(stored ?? 0, fence);
    const deleted = source in w.sources;
    delete w.sources[source];
    return { answer: { source, deleted } };
  }
  query(question) {
    const w = this.#world;
    w.asked.push(["query", question]);
    const no = w.refuse.shift();
    if (no) return this.#refused(no.code, no.status, no);
    return { answer: w.results ?? { results: [], semantic: "off" } };
  }
  status() {
    const w = this.#world;
    const n = Object.keys(w.sources).length;
    return { answer: { chunks: n, chunks_split: 25000, chunks_max: 50000, semantic: "off" } };
  }
}

const bytesOf = (b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)).buffer;

export class Room extends DurableObject {
  // each app going on with the other's database (`/swap`)
  #swapped = false;

  #facet(room, app, side, version = "") {
    const code = this.#swapped ? { js: "blood", blood: "js" }[side] : side;
    const id = `${room}:${app}:${side}:${code}:${version}`;
    return this.ctx.facets.get(`${side}${version}`, () => {
      const worker = this.env.LOADER.get(id, () => {
        const props = { fragment: `${room}:${side}` };
        return {
          compatibilityDate: "2026-01-01",
          mainModule: "main.js",
          modules: apps.get(app)[code],
          env: { FILES: this.ctx.exports.Files({ props }), SEARCH: this.ctx.exports.Search({ props }) },
          globalOutbound: null,
          limits: { cpuMs: 30_000 },
        };
      });
      return { class: worker.getDurableObjectClass("App") };
    });
  }

  async fetch(request) {
    const room = new URL(request.url).searchParams.get("room");
    const { app, side, version, method, args, at, seed, url, init, times = 0, swap } = await request.json();
    if (swap) {
      for (const name of ["js", "blood"]) this.ctx.facets.abort(name, new Error("the other app takes over"));
      this.#swapped = !this.#swapped;
      return Response.json({ ok: this.#swapped });
    }
    const facet = this.#facet(room, app, side, version);
    try {
      // the same call many times over, for a measurement
      for (let i = 0; i < times; i++) await facet[method](...args.map((a) => (a === "(id)" ? `${at}:${i}` : a)));
      if (times > 0) return Response.json({ ok: times });
      if (at !== undefined) await facet.__lab(at, seed ?? 1);
      if (method === "fetch") {
        const r = await facet.fetch(new Request(url, init));
        return Response.json({ ok: { status: r.status, headers: Object.fromEntries(r.headers), body: await r.text() } });
      }
      return Response.json({ ok: (await facet[method](...(args ?? []))) ?? null });
    } catch (e) {
      return Response.json({ threw: `${e?.name}: ${e?.message}` });
    }
  }
}

export default {
  async fetch(request, env) {
    const { pathname, searchParams } = new URL(request.url);
    const room = searchParams.get("room");
    if (pathname === "/put") {
      const { app, ...sides } = await request.json();
      for (const modules of Object.values(sides)) {
        for (const m of Object.values(modules)) if (m.wasm !== undefined) m.wasm = bytesOf(m.wasm);
      }
      apps.set(app, sides);
      return new Response("put");
    }
    if (pathname === "/world") {
      Object.assign(worldOf(room), await request.json());
      return new Response("set");
    }
    if (pathname === "/worlds") {
      return Response.json(worldOf(room));
    }
    return env.ROOM.getByName(room).fetch(request);
  },
};
