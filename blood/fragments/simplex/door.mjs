// The platform's SimpleX door as its connector meets it, for the proof:
// what cell/door.mjs answers each of a job's asks (`#job`), in its words.
import { createHash } from "node:crypto";

export const sha256 = (s) => createHash("sha256").update(s).digest("hex");

export class Door {
  constructor(door) {
    Object.assign(this, { door, begun: false, runner: { phase: "idle", files: true }, asked: 0, files: new Map(), replies: [], kept: [], holding: new Map(), hold: 0 });
  }

  /** The answer to one ask: [status, body, blob]. */
  #ask(method, ask, sha, body, args) {
    if (ask === "connect") {
      if (args.headers["x-door-secret"] !== "{{SIMPLEX_DOOR_SECRET}}") return [400, { error: "invalid", message: "connect gives its inbox's secret (x-door-secret)" }];
      if (this.staged && body.keep === undefined) return [409, { error: "staged", message: "its owner's SimpleX chat with their old agent waits: keep it, or start a new chat" }];
      const started = !this.begun;
      Object.assign(this, { begun: true, name: body.name, staged: false });
      return [200, { door: this.door, started }];
    }
    if (!this.begun) return [409, { error: "not_connected", message: "its connector's connect starts it first" }];
    if (ask === "state") return [200, { door: { door: this.door }, runner: this.looks?.shift() ?? this.runner }];
    if (ask === "file" && method === "PUT") {
      this.files.set(sha, args.headers);
      return [200, { sha256: sha }];
    }
    if (ask === "file") {
      const f = this.files.get(sha);
      return f ? [200, "its bytes", { sha256: sha, size: f.size ?? 9, type: f.type ?? null }] : [404, { error: "no_file", message: `the door holds no file ${sha}` }];
    }
    if (ask === "kept") {
      this.kept.push(body.id);
      return [200, { ok: true }];
    }
    if (ask === "reply") {
      if (body.files?.some((f) => !this.files.has(f.sha256))) return [409, { error: "no_file", message: "the door holds no file: give it first" }];
      if (body.files && !this.runner.files) return [409, { error: "no_files", message: "this door's runner carries no files: its text alone" }];
      if (this.runner.phase !== "linked") return [409, { error: "not_linked", message: "no link" }];
      const asks = (this.holding.get(body.key) ?? 0) + 1;
      this.holding.set(body.key, asks);
      if (asks <= this.hold) return [202, { held: true }];
      this.replies.push(body);
      return [200, { sent: true }];
    }
    if (body.n < this.asked) return [409, { error: "overtaken", message: "a newer link or unlink was asked" }];
    this.asked = body.n;
    this.runner = ask === "unlink" ? { ...this.runner, phase: "idle", link: null } : { ...this.runner, phase: "inviting", link: `simplex:/invitation#${body.n}`, short: `https://smp.example/i#${body.n}`, qr: { size: 21, dark: "10".repeat(221).slice(0, 441) } };
    return [202, { ok: true }];
  }

  /** A job's step, as the lab's `job` takes them. */
  step(kind, args) {
    if (kind !== "fetch") return { value: null };
    const [, ask, sha] = new URL(args.url).pathname.split("/");
    if (args.body !== undefined && args.headers["x-door-sha256"] !== sha256(args.body)) return { value: { status: 422, headers: {}, body: "{}" } };
    const [status, said, blob] = this.#ask(args.method, ask, sha, args.body === undefined ? null : JSON.parse(args.body), args);
    const body = typeof said === "string" ? said : JSON.stringify(said);
    return { value: { status, headers: { "content-type": "application/json", "x-door-sha256": sha256(body) }, body, ...(args.keep && blob ? { blob } : {}) } };
  }
}
