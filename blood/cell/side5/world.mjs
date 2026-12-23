// A person's things as their fragments, computers, registry and ledger
// answer an export of them: scripted, the same for both.
import { createHash } from "node:crypto";
import { answered, npub } from "./side.mjs";
export const T = 2_000_000_000_000;
export const P = npub("11".repeat(32)), A = npub("22".repeat(32)), B = npub("33".repeat(32)), C = npub("44".repeat(32)), D = npub("55".repeat(32));
export const sha = (b) => createHash("sha256").update(b).digest("hex");
export const filled = (n, seed) => { const b = Buffer.alloc(n); for (let i = 0; i < n; i++) b[i] = (i * 31 + seed + (i >> 8) * 7) & 255; return b; };
export const computerOf = (who) => `computer:${createHash("sha256").update(`fragment computer\0${who}`).digest("hex").slice(0, 24)}`;
const big = filled(9 * 1024 * 1024 + 77, 3), small = Buffer.from("small blob"), attached = filled(3000, 9), gone = "f".repeat(64);
export const blobs = new Map([big, small, attached].map((b) => [sha(b), b]));
const records = (n, o) => Array.from({ length: n }, (_, i) => ({ seq: i + 1, kind: "post", at: T - 100_000 + i * 10, principal: [P, A, C][i % 3], ...(i % 4 ? {} : { author: null }), body: { text: `message ${i} "quoted" ünï\n${i}`, zed: 1.50, alpha: [1, { b: 2, a: 1 }], kind: "message" }, ...o?.(i) }));
export const world = {
  fragments: {
    "notes--k3f9": {
      status: { visibility: "link", owner: P, npub: npub("66".repeat(32)), viewToken: "t", inboxToken: "i", pins: { live: "abc", main: "def" }, code: { id: "blessed:notes@123", error: null } },
      members: { members: [{ role: "owner", principal: P, kind: "person", zeta: 1, addedAt: 5 }, { principal: C, kind: "person", role: "editor" }, { principal: B, kind: "agent", owner: C, role: "editor" }, { principal: A, kind: "agent", owner: P, role: "viewer", via: { b: 1, a: 2 } }, { principal: D, kind: "agent", owner: D, role: "viewer" }] },
      invites: { invites: [{ role: "viewer", email: "z@x.test", at: 1 }] },
      secrets: { secrets: [{ name: "KEY_B", set: 1 }, { name: "KEY_A" }, { nope: 1 }] },
      schedules: { schedules: [{ name: "daily", cron: "0 9 * * *", input: { z: 1, a: 2.0 } }] },
      files: { ref: "main", files: [{ path: "a.txt", size: 5 }, { path: "app/b.js", size: 7, release: true }, { path: "big.bin", size: big.length, blob: true, sha256: sha(big) }, { path: "c d&é.md", size: 3 }, { path: "gone.txt", size: 3 }, { path: "no.txt", size: 3 }, { path: "../bad", size: 3 }, { path: "small.bin", size: small.length, blob: true, sha256: sha(small) }, { path: "zero", size: 0 }, { path: `deep/${"long-name-".repeat(18)}end.txt`, size: 4 }] },
      file: { "a.txt": "hello", "c d&é.md": "é\n", "no.txt": 403, zero: "", [`deep/${"long-name-".repeat(18)}end.txt`]: "deep" },
      channels: { channels: [{ name: "notes", seq: 230 }, { seq: 0, name: "empty" }, { name: "Not One", seq: 3 }, { name: "secret", seq: 4 }] },
      records: { notes: records(240, (i) => (i === 7 ? { body: { attachments: [{ sha256: sha(attached), name: "x" }, { sha256: gone }, { sha256: "bad" }, 7] } } : i === 9 ? { body: "text alone" } : i === 11 ? { body: null } : i === 12 ? { body: { attachments: "no list" } } : {})), empty: [], secret: 403 },
      database: { tables: ["things", "empty", "odd \"name\"", "gone"], schema: [{ type: "table", name: "things", sql: "CREATE TABLE things (a, b);;" }, { type: "index", name: "i", sql: "CREATE INDEX i ON things (a)" }, { type: "table", name: "auto", sql: null }] },
      rows: { things: Array.from({ length: 2300 }, (_, i) => `{"b":${i},"a":"r${i}"  ,"n":1.0}`), empty: [], "odd \"name\"": ["[1,2]"], gone: 404 },
    },
    "talk--k3f9": {
      status: { visibility: "members", owner: P, npub: npub("77".repeat(32)), viewToken: "t", inboxToken: null, pins: null, code: null },
      members: { members: [{ principal: P, role: "owner", kind: "person" }, { principal: A, kind: "agent", owner: P, role: "editor" }] },
      invites: 403, secrets: { secrets: [] }, schedules: 404, files: 404,
      channels: { channels: [{ name: "chat", seq: 150 }, { name: "work", seq: 130 }] },
      records: {
        chat: records(150, (i) => ({ kind: "message", body: { kind: ["message", "turn.start", "file"][i % 3], text: `chat ${i} @ada **bold**\n\nsecond line`, name: "f.txt" }, ...(i % 5 ? {} : { author: A }) })),
        work: records(130, (i) => ({ kind: "work", at: T - 100_000 + i * 11, principal: A, body: { kind: ["tool", "thought", "step"][i % 3], text: `work ${i}`, tool: "bash", label: "ran it", title: "a title" } })),
      },
      database: { __status: 404, error: "no_code", message: "no code" }, rows: {},
    },
    "ada--k3f9": {
      status: { visibility: "public", owner: A, npub: A, viewToken: null, pins: {}, code: { id: "own:1", error: "it broke" } },
      members: 403, invites: { invites: "no list" }, secrets: 403, schedules: { schedules: [] }, files: { ref: null, files: [] },
      channels: 403, records: {}, database: 403, rows: {},
    },
    "gone--k3f9": { status: 404 },
    "shared--k3f9": { status: { owner: C } },
  },
  me: () => ({ kind: "person", id: P, email: "ada@x.test", created_at: 1, createdAt: 1, keys: [], agents: [A, B], subjects: [] }),
  registry: null, computer: null, ledger: null, vendor: null,
  computers: {
    [computerOf(P)]: { agents: [A], owner: P, saves: { [sha("s1")]: filled(10 * 1024 * 1024 + 5, 4), s2: Buffer.from("two") } },
    [computerOf(B)]: { agents: [B], owner: P, saves: {} },
  },
};
const refusal = (s, error = { 403: "forbidden", 404: "not_found", 429: "rate_limited", 500: "internal", 503: "unavailable" }[s] ?? "invalid_request") => answered({ error, message: `scripted ${s}` }, s);
const view = (id, c) => ({ owner: c.owner, computer: id, image: "img", phase: "asleep", generation: 3, agents: c.agents.map((a) => ({ name: "ada", fragment: "ada--k3f9", owner: P, identity: a, zed: 1 })), origin: `https://${id}.test`, rollbacks: 0, saves: [], alwaysOn: false, extra: { z: 1, a: 1.0 } });
export const answer = (w) => (c, side) => {
  const over = w.over?.(c, side);
  if (over) return over;
  const [binding, name] = c.to.split(/\/(.*)/s);
  const body = c.body ? JSON.parse(c.body) : null;
  if (binding === "REGISTRY") {
    if (c.path === "/view") return answered(w.me());
    if (c.path === "/agents/of") return answered({ agents: [A, B] });
    if (c.path === "/profiles") return answered({ profiles: Object.fromEntries(body.ids.map((id) => [id, { [P]: { kind: "person", email: "ada@x.test", picture: null }, [C]: { kind: "person", email: "carol@x.test", picture: "/pic" }, [A]: { kind: "agent", picture: null, name: "ada", fragment: "ada--k3f9" }, [D]: { kind: "agent", picture: null, name: "dee", fragment: null } }[id]]).filter(([, p]) => p)) });
  }
  if (binding === "LEDGER") return w.ledger?.(c) ?? answered({ charged: 0, rows_new: body.rows.length, rows_before: 0, refused: [] });
  if (binding === "COMPUTER") {
    const it = w.computers[name];
    if (!it) return refusal(404);
    if (c.path === "/computer/agents") return answered({ agents: it.agents });
    if (c.path === "/computer/view") return answered(view(name, it));
    if (c.path === "/computer/export") return answered(it.export?.(body) ?? { unsaved: null, setAside: Object.keys(it.saves).length ? { records: [{ size: 3, id: "s2", dir: "/data/x y" }], number: 1, id: "old", at: 5, generation: 1, held: false } : null, save: Object.keys(it.saves).length ? { number: 2, id: "new", at: 9, generation: 2, held: true, records: Object.entries(it.saves).map(([id, b], i) => ({ size: b.length, id, dir: i ? "/data/two" : "/data", zz: 1 })) } : null });
    if (c.path === "/computer/export-read") { const b = it.saves[body.record]; return b ? new Response(b.subarray(body.offset, body.offset + body.length)) : refusal(404); }
  }
  if (binding === "FRAGMENT") {
    const f = w.fragments[name];
    if (c.path === "/call/face") return answered({ title: `Title of ${name}`, picture: null });
    if (!f) return refusal(404);
    const url = new URL(c.headers["x-fragment-url"]);
    const said = (v) => (typeof v === "number" ? refusal(v) : v?.__status ? answered({ error: v.error, message: v.message }, v.__status) : answered(v));
    const [, , part, rest] = c.path.split(/\/(api)\/([^/]*)\/?(.*)/s).slice(0) .length > 3 ? ["", "", ...c.path.slice(5).split(/\/(.*)/s)] : [];
    if (part === "blobs") {
      const b = blobs.get(rest);
      if (!b) return refusal(404);
      if (c.method === "HEAD") return new Response(null, { headers: { "content-length": String(b.length) } });
      const m = /bytes=(\d+)-(\d+)/.exec(c.headers.range ?? "");
      return m ? new Response(b.subarray(Number(m[1]), Number(m[2]) + 1), { status: 206, headers: { "content-range": `bytes ${m[1]}-${m[2]}/${b.length}` } }) : new Response(b);
    }
    if (part === "file") { const v = f.file[url.searchParams.get("path")]; return v === undefined ? refusal(404) : typeof v === "number" ? refusal(v) : new Response(v); }
    if (part === "channels" && rest) {
      const all = f.records[rest];
      if (!Array.isArray(all)) return refusal(all ?? 404);
      const [after, limit] = ["after", "limit"].map((k) => Number(url.searchParams.get(k)));
      const page = all.filter((r) => r.seq > after).slice(0, limit);
      return answered({ more: all.some((r) => r.seq > (page.at(-1)?.seq ?? after)), records: page });
    }
    if (part === "database" && url.searchParams.get("table")) {
      const [table, offset] = [url.searchParams.get("table"), Number(url.searchParams.get("offset"))];
      const rows = f.rows[table];
      if (!Array.isArray(rows)) return refusal(rows ?? 404);
      const page = rows.slice(offset, offset + 1000);
      return answered(`{"table":${JSON.stringify(table)},"rows":[${page.join(",")}],"next":${offset + page.length < rows.length ? offset + page.length : null}}`);
    }
    if (f[part] !== undefined) return said(f[part]);
  }
  return null;
};
/// What a tar holds: each entry's path, size and first bytes.
export const entries = (tar) => {
  const out = [];
  let at = 0, long = null;
  while (at + 512 <= tar.length) {
    const h = tar.subarray(at, at + 512);
    if (h.every((b) => b === 0)) break;
    const str = (a, n) => h.subarray(a, a + n).toString("utf8").replace(/\0.*$/s, "");
    const size = h[124] & 128 ? Number(h.readBigUInt64BE(128)) : parseInt(str(124, 12), 8);
    const body = tar.subarray(at + 512, at + 512 + size);
    out.push({ path: long ?? (str(345, 155) ? `${str(345, 155)}/` : "") + str(0, 100), type: str(156, 1), size, sha: sha(body).slice(0, 12), body });
    at += 512 + Math.ceil(size / 512) * 512;
  }
  return out;
};
