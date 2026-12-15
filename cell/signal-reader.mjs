// One linked device per person. The owner-only picker and the container's
// current offer live here. Only selected conversations reach the archive.
import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
import { settled, startIntercepted } from "./intercepts.mjs";
import * as rs from "./build/index.js";
import { inboxSignature } from "./door-rules.mjs";

const HOST = "signal.fragment.internal";
const RELEASE = "x-fragment-release";
const GENERATION = "x-signal-generation";
const WATCH_MS = 30_000;
const json = (body, status = 200) => Response.json(body, { status, headers: { "cache-control": "no-store" } });
const refusal = (status, message) => json({
  error: ({ 400: "invalid_request", 403: "forbidden", 404: "not_found", 409: "conflict", 500: "host_failed" })[status], message,
}, status);
const saveKey = (row) => `signal/${row.person}/${row.life}.tar.gz`;
const randomKey = () => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32))));
const toBase64 = (bytes) => {
  let out = "";
  for (let i = 0; i < bytes.length; i += 8192) out += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(out);
};

export class SignalEgress extends WorkerEntrypoint {
  async fetch(request) {
    const { person, generation } = this.ctx.props;
    if (!person || !generation) return refusal(409, "Stale reader.");
    return rs.SignalArchive.egress(this.env, person, generation, request);
  }
}

export class SignalReader extends DurableObject {
  #busy;
  #wiping = false;
  #uploads = new Set();
  #starting;
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`CREATE TABLE IF NOT EXISTS connection (
      id INTEGER PRIMARY KEY CHECK (id = 1), person TEXT NOT NULL, life TEXT NOT NULL,
      generation TEXT, offer TEXT, archive TEXT, secret TEXT, account TEXT, touched INTEGER NOT NULL
    )`);
    this.sql.exec(`CREATE TABLE IF NOT EXISTS directory (
      id TEXT PRIMARY KEY, details TEXT NOT NULL, epoch INTEGER, key TEXT
    )`);
  }

  #row() { return this.sql.exec("SELECT * FROM connection").toArray()[0]; }

  #allowed() {
    return this.sql.exec("SELECT id AS chatId, epoch FROM directory WHERE key IS NOT NULL").toArray();
  }

  #state(confirm = false, warning) {
    const row = this.#row();
    const offer = JSON.parse(row?.offer || "null");
    const chats = this.sql.exec("SELECT details, epoch, key IS NOT NULL AS shared FROM directory").toArray()
      .map(c => ({ ...JSON.parse(c.details), optedIn: !!c.shared, epoch: c.epoch }));
    return json({ offer, accountHint: offer?.accountHint || null, chats,
      fragment: JSON.parse(row?.archive || "null")?.fragment || null, confirm, warning });
  }

  async #op(action, input) {
    const row = this.#row();
    const answer = await rs.SignalArchive.call(this.env, row.person, action, JSON.stringify({ archive: JSON.parse(row.archive), input }));
    if (answer.error) throw json({ error: answer.error, message: answer.message }, answer.status);
    return answer.result;
  }

  async #chat(input) {
    const c = this.sql.exec("SELECT * FROM directory WHERE id = ?", input.chatId).toArray()[0];
    if (!c || typeof input.optedIn !== "boolean") return refusal(400, "Choose a conversation.");
    if (!input.optedIn && !c.key) return this.#state();
    if (!this.#row().archive) {
      const archive = await this.#op("create");
      this.sql.exec("UPDATE connection SET archive = ?", JSON.stringify(archive));
    }
    if (!this.#row().secret) {
      const value = randomKey();
      await this.#op("secret", value);
      this.sql.exec("UPDATE connection SET secret = ?", value);
    }
    const key = input.optedIn ? c.key || randomKey() : null;
    const result = await this.#op("share_chat", {
      chat: JSON.parse(c.details), key, sendToBrain: !!input.sendToBrain, confirm: input.confirm === true,
    });
    if (result.confirm) return this.#state(true);
    this.sql.exec("UPDATE directory SET epoch = ?, key = ? WHERE id = ?", result.epoch, key, c.id);
    // Every delivery checks the live epoch here too, including when a
    // container was down or missed the allowlist notification.
    if (!this.ctx.container.running) {
      if (!this.#starting) this.#start(true); // Boot reads the current allowlist.
    } else await this.#call("/allowlist", { chats: this.#allowed() }).catch(() => {
      // Retry promptly rather than waiting 3 minutes for the daemon's periodic pull.
      const generation = this.#row()?.generation;
      this.ctx.waitUntil((async () => {
        for (const delay of [2_000, 6_000]) {
          await new Promise(resolve => setTimeout(resolve, delay));
          if (!this.ctx.container.running || this.#row()?.generation !== generation) return;
          try { await this.#call("/allowlist", { chats: this.#allowed() }); return; } catch { /* retry next delay */ }
        }
      })());
    });
    return this.#state();
  }

  // Inbox records outlive the archive's rows. Seal each event under the
  // chat's current key so purging it also retires every queued copy.
  async #deliver(event, generation) {
    if (this.#row()?.generation !== generation) return;
    const c = this.sql.exec("SELECT key FROM directory WHERE id = ? AND epoch = ?", event.chatId, event.epoch).toArray()[0];
    if (!c?.key) return;
    const { secret } = this.#row();
    const key = await crypto.subtle.importKey("raw", Uint8Array.from(atob(c.key), x => x.charCodeAt(0)), "AES-GCM", false, ["encrypt"]);
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const bytes = new TextEncoder().encode(JSON.stringify(event));
    const sealed = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, bytes));
    const body = JSON.stringify({ source: "signal", payload: {
      chatId: event.chatId, epoch: event.epoch, iv: [...iv], data: toBase64(sealed),
    } });
    const signature = await inboxSignature(secret, body);
    if (this.#row()?.generation !== generation) return;
    await this.#op("inbox", { signature, body });
  }

  async #call(path, body) {
    const init = { signal: AbortSignal.timeout(5_000) };
    if (body !== undefined) {
      init.method = "POST";
      init.headers = { "content-type": "application/json" };
      init.body = JSON.stringify(body);
    }
    const r = await this.ctx.container.getTcpPort(8080).fetch("http://signal" + path, init);
    if (!r.ok) throw new Error("Signal reader unavailable.");
    return r.json();
  }

  async #boot(link) {
    const c = this.ctx.container;
    const row = this.#row();
    const generation = row.generation;
    const stale = () => this.#row()?.generation !== generation;
    if (this.#wiping || !generation) return;
    if (!c.running) {
      // A replacement guest must restore the previous guest's final save
      // before it can write another one to the same key.
      await Promise.allSettled(this.#uploads);
      if (stale()) return;
      const opts = {
        env: { SIGNAL_INTERNAL_PIN: this.env.FRAGMENT_COMPUTER_PIN || "", SIGNAL_ACCOUNT: row.account || "" },
        enableInternet: true, instance: "basic",
      };
      if (c.images?.signal) opts.image = c.images.signal;
      const egress = this.ctx.exports.SignalEgress({ props: { person: row.person, generation } });
      if (!await startIntercepted(c, opts, () => settled(() => c.interceptOutboundHttp(HOST, egress)), stale)) return;
    }
    if (!link) return;
    // The HTTP port comes up before the JVM is ready.
    const until = Date.now() + 30_000;
    while (!stale()) {
      try {
        const answer = await this.#call("/start", {});
        if (!stale() && answer.offer?.state === "qr" && !JSON.parse(this.#row().offer)) this.#offer(answer.offer);
        return;
      } catch {
        if (Date.now() >= until) throw new Error("Signal reader did not start.");
        await new Promise(resolve => setTimeout(resolve, 250));
      }
    }
  }

  #start(link) {
    if (this.#wiping) return;
    if (this.#starting && !link) return;
    if (!this.ctx.container.running && !this.#starting) {
      const cur = JSON.parse(this.#row()?.offer || "null");
      if (cur?.state === "linked") this.sql.exec("UPDATE connection SET generation = ?", crypto.randomUUID());
      else this.sql.exec("UPDATE connection SET generation = ?, offer = NULL", crypto.randomUUID());
    }
    const generation = this.#row().generation;
    const task = Promise.resolve(this.#starting).then(() => {
      if (generation === this.#row()?.generation) return this.#boot(link);
    }).catch(() => {
      if (generation === this.#row()?.generation) this.#offer({ state: "error", message: "Couldn’t start Signal. Try again." });
    }).finally(() => { if (this.#starting === task) this.#starting = null; });
    this.#starting = task;
    this.ctx.waitUntil(task);
  }

  #offer(offer) {
    const { account, ...visible } = offer || {};
    this.sql.exec("UPDATE connection SET account = COALESCE(?, account), offer = ?, touched = ?",
      account || null, offer ? JSON.stringify(visible) : null, Date.now());
  }

  async #unlink(person, reconnect) {
    const row = this.#row();
    if (!row) return this.#state();
    if (reconnect && JSON.parse(row.offer)?.state !== "revoked") return refusal(409, "Signal has not been unlinked.");
    this.sql.exec("UPDATE connection SET generation = NULL, offer = ?", JSON.stringify({ state: "revoked" }));
    if (this.ctx.container?.running) await this.ctx.container.destroy();
    await this.ctx.storage.deleteAlarm();
    await this.env.BLOBS.delete(saveKey(row));
    if (reconnect) {
      this.sql.exec("UPDATE connection SET life = ?, offer = NULL", crypto.randomUUID());
      return this.#owner(person, "start", {});
    }
    let warning;
    if (row.archive) {
      try {
        await this.#op("disconnect_wipe", {});
      } catch (error) {
        // Missing archives need no wipe. A changed life, code or sharing
        // must never run a replacement app or prevent a fresh pairing.
        if (error.status === 409) {
          warning = `Signal disconnected, but archive ${JSON.parse(row.archive).fragment} was modified and its contents were left untouched.`;
        } else if (error.status !== 404) throw error;
      }
    }
    this.sql.exec("DELETE FROM directory");
    this.sql.exec("DELETE FROM connection");
    return this.#state(false, warning);
  }

  async #owner(person, action, input) {
    if (action === "unlink" || action === "reconnect") return this.#unlink(person, action === "reconnect");
    if (action === "warm" || action === "start") {
      this.sql.exec(`INSERT INTO connection (id, person, life, touched) VALUES (1, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET touched = excluded.touched`, person, crypto.randomUUID(), Date.now());
      const offer = JSON.parse(this.#row().offer);
      if (offer?.state === "revoked") return this.#state();
      const interrupted = offer?.state === "linking" && !this.ctx.container?.running && !this.#starting;
      if (action === "start" && (interrupted || ["expired", "error"].includes(offer?.state))) this.#offer(null);
      this.#start(action === "start");
      await this.ctx.storage.setAlarm(Date.now() + WATCH_MS);
      return this.#state();
    }
    if (JSON.parse(this.#row()?.offer || "null")?.state !== "linked") return refusal(409, "Reconnect Signal first.");
    if (action === "refresh") {
      // The daemon syncs as soon as it restores the account. Never wait for
      // a cold container here or race its HTTP port coming up.
      if (!this.#starting) {
        if (!this.ctx.container.running) this.#start(true);
        else await this.#call("/refresh", {});
      }
      return this.#state();
    }
    if (action === "chat") return this.#chat(input);
    return refusal(404, "Unknown action.");
  }

  async #egress(request, path) {
    const row = this.#row();
    if (this.#wiping || !row?.generation || request.headers.get(GENERATION) !== row.generation) return refusal(409, "Stale reader.");
    if (path === "save" && request.method === "GET") {
      const obj = await this.env.BLOBS.get(saveKey(row));
      if (this.#row()?.generation !== row.generation) return refusal(409, "Stale reader.");
      return obj ? new Response(obj.body) : new Response(null, { status: 404 });
    }
    if (path === "allowlist") return json({ chats: this.#allowed() });
    const payload = path === "save" ? await request.arrayBuffer() : await request.json();
    if (this.#row()?.generation !== row.generation) return refusal(409, "Stale reader.");
    if (path === "save") {
      const upload = this.env.BLOBS.put(saveKey(row), payload);
      this.#uploads.add(upload);
      try { await upload; } finally { this.#uploads.delete(upload); }
      const now = this.#row();
      if (now?.life !== row.life || !now.generation) {
        await this.env.BLOBS.delete(saveKey(row));
        return refusal(409, "Stale reader.");
      }
      if (now.generation !== row.generation) return refusal(409, "Stale reader.");
    } else if (path === "link-offer") {
      if (payload.state === "linked" && row.account && row.account !== payload.account) {
        this.#offer({ state: "revoked", message: "Reconnect with the same Signal account." });
        return refusal(409, "Different account.");
      }
      this.#offer(payload);
    } else if (path === "directory") {
      if (JSON.parse(row.offer)?.state !== "linked") return refusal(409, "Link Signal first.");
      for (const { chatId, kind, name, memberCount } of payload.chats) {
        this.sql.exec(`INSERT INTO directory (id, details) VALUES (?, ?)
          ON CONFLICT(id) DO UPDATE SET details = excluded.details`, chatId, JSON.stringify({ chatId, kind, name, memberCount }));
      }
    } else if (path === "events") {
      if (JSON.parse(row.offer)?.state !== "linked") return refusal(409, "Link Signal first.");
      for (const event of payload.events) await this.#deliver(event, row.generation);
    } else return refusal(404, "Unknown reader call.");
    return json({ ok: true });
  }

  // Every life uses a fresh save key. A crash between rotating it and
  // deletion must not leave a previous device outside account erasure.
  async #wipe(person, end) {
    const prefix = `signal/${person}/`;
    const records = () => this.sql.exec("SELECT (SELECT count(*) FROM connection) + (SELECT count(*) FROM directory) AS n").toArray()[0].n;
    if (!end) {
      const page = await this.env.BLOBS.list({ prefix, limit: 1 });
      return json({ held: !!records() || !!page.objects.length, deleted: 0 });
    }
    this.#wiping = true;
    try {
      this.sql.exec("UPDATE connection SET generation = NULL");
      await this.#busy?.catch(() => {});
      const deleted = records();
      this.sql.exec("DELETE FROM directory");
      this.sql.exec("DELETE FROM connection");
      await this.ctx.storage.deleteAlarm();
      if (this.ctx.container?.running) await this.ctx.container.destroy();
      await Promise.allSettled(this.#uploads);
      let cursor, saves = 0;
      // One page per R2 cursor, including abandoned lives.
      do {
        const page = await this.env.BLOBS.list({ prefix, cursor });
        const keys = page.objects.map(o => o.key);
        if (keys.length) await this.env.BLOBS.delete(keys);
        saves += keys.length;
        cursor = page.truncated ? page.cursor : undefined;
      } while (cursor);
      return json({ held: false, deleted: deleted + saves });
    } finally { this.#wiping = false; }
  }

  async fetch(request) {
    const release = this.env.FRAGMENT_DEPLOY_ID || "dev";
    if (request.headers.get(RELEASE) !== release) {
      const response = json({ error: "deploying", message: "Reader release mismatch." }, 503);
      response.headers.set("x-fragment-release-refused", release);
      return response;
    }
    const path = new URL(request.url).pathname;
    if (path === "/__probe" && request.headers.has("x-fragment-probe")) return json({ ready: true });
    try {
      if (path.startsWith("/signal/egress/")) return await this.#egress(request, path.slice("/signal/egress/".length));
      const { person, input } = await request.json();
      if (!person || (this.#row() && person !== this.#row().person)) return refusal(403, "Wrong reader.");
      if (this.#wiping) return refusal(409, "Reader is being erased.");
      if ((path === "/wipe/view" || path === "/wipe/end") && request.headers.get("x-fragment-wipe") === "1") {
        return await this.#wipe(person, path === "/wipe/end");
      }
      if (!path.startsWith("/signal/") || !this.ctx.container) return refusal(404, "This deployment has no Signal reader.");
      const action = path.slice("/signal/".length);
      if (action === "state") return this.#state();
      if (action === "refresh") return await this.#owner(person, action, input);
      if (this.#busy) return refusal(409, "Another Signal change is saving. Try again.");
      this.#busy = this.#owner(person, action, input);
      try { return await this.#busy; } finally { this.#busy = null; }
    } catch (err) {
      return err instanceof Response ? err : refusal(500, "Signal reader unavailable.");
    }
  }

  async alarm() {
    const row = this.#row();
    if (this.#wiping || !row?.generation || !this.ctx.container) return;
    const state = JSON.parse(row.offer)?.state;
    // The CLI waits 120s for a scan. After one watch interval of grace,
    // release a hover-only or abandoned guest, never a linked one.
    const expired = Date.now() - row.touched > 120_000 + WATCH_MS;
    const interrupted = state === "linking" && !this.ctx.container.running;
    if (state !== "linked" && !this.#starting && (expired || interrupted)) {
      const offer = ["revoked", "error"].includes(state) ? row.offer : JSON.stringify({
        state: expired ? "expired" : "error",
        message: state === "linking" ? "Linking was interrupted. Try again." : undefined,
      });
      this.sql.exec("UPDATE connection SET generation = NULL, offer = ?", offer);
      if (this.ctx.container?.running) await this.ctx.container.destroy();
      return;
    }
    if (state === "linked" && !this.ctx.container.running) this.#start(true);
    // A callback that cannot get through must not leave a spinner forever.
    if (!state && this.ctx.container.running && !this.#starting) {
      const health = await this.#call("/health").catch(() => null);
      if (this.#row()?.generation !== row.generation) return;
      if (!this.#row().offer && health?.offer?.state === "error") this.#offer(health.offer);
    }
    // A cold start above rotates the generation but keeps the watch.
    if (!this.#wiping && this.#row()?.generation) await this.ctx.storage.setAlarm(Date.now() + WATCH_MS);
  }
}
