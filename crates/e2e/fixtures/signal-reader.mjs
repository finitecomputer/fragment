// Entry point only for this lane's staged workerd project. Replace the
// container port, keeping the real DO, egress, storage and Wasm routes.
import Worker, { SignalReader as Reader } from "./entry.mjs";
import { SignalArchive } from "./build/index.js";
import { inboxSignature } from "./door-rules.mjs";
export * from "./entry.mjs";

export default class extends Worker {
  async fetch(request) {
    const env = this.env;
    if (new URL(request.url).pathname !== "/api/test/signal") return super.fetch(request);
    if (!env.FRAGMENT_TEST_SECRET || request.headers.get("x-fragment-test-secret") !== env.FRAGMENT_TEST_SECRET) {
      return new Response(null, { status: 404 });
    }
    const { person, action, input } = await request.json();
    const reader = env.SIGNAL_READER.getByName("signal:" + person);
    return reader.exercise(person, action, input);
  }
}

class Phone {
  running = false;
  async interceptOutboundHttp(host, egress) {
    if (host !== "signal.fragment.internal") throw new Error("wrong intercept");
    this.egress = egress;
  }
  start() { this.running = true; }
  async destroy() { this.running = false; }
  getTcpPort(port) {
    if (!this.running || port !== 8080) throw new Error("reader unavailable");
    return this;
  }
  async fetch(url, init) {
    const path = new URL(url).pathname;
    if (path === "/start") return Response.json({ offer: { state: "qr", qr: { size: 2, dark: "1001" } } });
    if (path === "/allowlist") this.chats = JSON.parse(init.body).chats;
    if (path !== "/allowlist" && path !== "/refresh") throw new Error("unexpected reader request");
    return Response.json({ ok: true });
  }
}

// A phone scan, directory sync and incoming events travel through the
// intercept the reader installed, with its generation and person.
export class SignalReader extends Reader {
  constructor(ctx, env) {
    Object.defineProperty(ctx, "container", { value: new Phone() });
    super(ctx, env);
  }

  async exercise(person, action, input) {
    const { storage, container } = this.ctx;
    if (action === "survey") {
      const saves = await this.env.BLOBS.list({ prefix: "signal/" + person + "/" });
      return Response.json({ saves: saves.objects.length, alarm: await storage.getAlarm(), running: container.running, chats: container.chats });
    }
    if (action === "replay") {
      // Re-sign the original ciphertext inside the object. No key ever
      // leaves it. A new inbox record must fail the archive's epoch check.
      const row = storage.sql.exec("SELECT archive, secret FROM connection").one();
      const body = JSON.stringify({ source: "signal", payload: input });
      const signature = await inboxSignature(row.secret, body);
      const answer = await SignalArchive.call(this.env, person, "inbox", JSON.stringify({
        archive: JSON.parse(row.archive), input: { body, signature },
      }));
      return Response.json({ accepted: !answer.error }, { status: answer.status || 200 });
    }
    return container.egress.fetch("http://signal.fragment.internal/" + action, {
      method: "POST", body: action === "save" ? input : JSON.stringify(input),
    });
  }
}
