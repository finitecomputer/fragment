// The trial app in JavaScript: what the Blood one (app.blood) is held to.
import { DurableObject } from "cloudflare:workers";

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec("CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, text TEXT, size REAL, raw BLOB); CREATE INDEX IF NOT EXISTS by_text ON notes(text)");
  }

  write({ text, size }, call) {
    const { id } = this.sql.exec("INSERT INTO notes (text, size, raw) VALUES (?, ?, ?) RETURNING id", text, size ?? null, new Uint8Array([1, 2, 255])).one();
    call.publish("activity", { id, text }, "note");
    call.push("*", { title: text });
    call.files.write(`notes/${id}.md`, text);
    call.files.write(`notes/${id}.bin`, new Uint8Array([0, 200, 255]));
    call.files.remove("old.md");
    return { id, size: size ?? null, by: call.principal, agent: call.agent, role: call.role };
  }

  refuse({ how }, call) {
    this.sql.exec("INSERT INTO notes (text) VALUES ('never')");
    if (how === "own") throw new Error("not today");
    if (how === "sql") this.sql.exec("SELECT nothing FROM nowhere");
    if (how === "kind") call.publish("activity", 1, "Not a kind");
    if (how === "path") call.files.write("../up", "x");
    if (how === "caught") {
      try {
        call.publish("nowhere", 1);
      } catch (e) {
        return { caught: e.message };
      }
    }
    if (how === "one") this.sql.exec("SELECT id FROM notes WHERE id < 0").one();
    if (how === "many") this.sql.exec("SELECT 1 AS id UNION SELECT 2").one();
    return {};
  }

  undeclared(_, call) {
    call.publish("nowhere", {});
  }

  count() {
    return { n: this.sql.exec("SELECT count(*) AS n FROM notes").one().n };
  }

  async read({ path }) {
    const text = await this.files.read(path);
    const bytes = await this.files.readBytes(path);
    return { text, size: bytes === null ? null : bytes.byteLength, listed: await this.files.list("a/"), stat: await this.files.stat(path) };
  }

  async find({ q }) {
    try {
      await this.searchIndex.upsert({ source: "s", revision: "1", fence: 2, sections: [{ text: q }] });
      const found = await this.searchIndex.query({ q });
      const status = await this.searchIndex.status();
      return { semantic: found.semantic, chunks: status.chunks, code: null, fence: null, why: null };
    } catch (e) {
      return { semantic: null, chunks: null, code: e.code, fence: e.fence, why: e.message };
    }
  }

  async publish_in_query(_, call) {
    call.publish("activity", {});
  }

  async walk({ n }, job) {
    let sum = 0;
    for (let i = 0; i < n; i++) sum += (await job.call("count", { i })).n;
    await job.sleep(10);
    const { seq } = await job.publish("activity", { sum }, "sum");
    const files = await job.files.list("a/");
    const text = await job.files.read("a/b");
    const stat = await job.files.stat("a/b");
    await job.files.writeBatch([{ path: "x", content: "1", expect: null }, { path: "y", content: "2", expect: "sha" }, { path: "z", content: "3" }]);
    const members = await job.members();
    return { sum, seq, files: files.length, text, sha: stat?.sha ?? null, members: members.length, via: job.via, to: job.door?.to ?? null, relayed: job.door?.relayed ?? null };
  }

  async caught({ hand_on }, job) {
    try {
      await job.call("refuse", { how: "own" });
    } catch (e) {
      if (hand_on) throw e;
      return { said: e.message };
    }
    return {};
  }

  async sends(_, job) {
    const r = await job.fetch("https://example.com/a", { method: "POST", headers: { "x-key": "{{KEY}}" }, body: { a: [1, "é"] } });
    const kept = await job.fetch("https://example.com/b", { keep: true, type: "image/png" });
    await job.fetch("https://example.com/c", { method: "POST", form: { chat: "1", photo: { blob: "abc", name: "p.png", type: "image/png" } } });
    const heard = await job.ai.text({ prompt: "hi", max_tokens: 5 });
    return { ok: r.ok, status: r.status, kind: r.headers.get("content-type"), body: r.body, blob: kept.blob?.sha256 ?? null, heard: heard.text };
  }

  async fetch(request) {
    const { pathname } = new URL(request.url);
    if (pathname === "/none") return new Response(null, { status: 204 });
    if (pathname === "/no") throw new Error("no route");
    const n = this.sql.exec("SELECT count(*) AS n FROM notes").one().n;
    return new Response(`${request.method} ${pathname} ${n} ${request.headers.get("x-a")}`, { status: 201, headers: { "content-type": "text/plain", "x-n": String(n) } });
  }
}
