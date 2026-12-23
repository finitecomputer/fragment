// A front with code.storage behind it, people signed in, and keys of theirs.
import { Front, workos, answered, PLATFORM, stores, passed, vars, secrets } from "./front-side.mjs";
import { Key } from "./nostr.mjs";
export const T = 2_000_000_000_000;
export { PLATFORM, answered };
export const shell = { "x-fragment-shell": "1", origin: PLATFORM, "content-type": "application/json", "sec-fetch-site": "same-origin" };
export class Town extends Front {
  static async made(rust, blood, more = {}, also = {}) {
    const store = await stores();
    const t = new Town(rust, blood, { ...vars, FRAGMENT_DEFAULT_PLAN: "seat", ...more }, { ...secrets, CODESTORAGE_KEY: store.key, ...also });
    t.store = store;
    t.now = T;
    t.norm = (s) => s.replaceAll(store.urls.rust, "http://code.test").replaceAll(store.urls.blood, "http://code.test").replace(/(\\?"etag\\?":\\?")[\w-]{100,}/g, "$1ETAG");
    t.who = {};
    t.objects = () => null;
    t.vendors = () => null;
    t.script((c, side) => t.objects(c, side), (c, side) => {
      const said = t.vendors(c, side);
      if (said) return said;
      if (c.to === "http://workos.test") return workos(c, t.now);
      if (c.to === "http://code.test" || c.to === store.urls[side]) return passed(c, store.urls[side]);
      if (c.to === "http://mail.test") return answered({ messageId: "fake-1" });
      return null;
    });
    await t.start();
    await t.clock(t.now);
    return t;
  }
  async at(ms) { this.now = ms; await this.clock(ms); }
  /// Signs a person in, and gives them a key of their own.
  async person(name, secret) {
    await this.signin(name, `${name}@x.test`);
    const me = JSON.parse((await this.go(`${name} is`, "GET", "/api/identities/me", { as: name, headers: shell })).body);
    const key = new Key(secret);
    await this.sql("REGISTRY", "registry", `INSERT INTO keys (key, identity, added_at, added_by) VALUES ('${key.pub}', '${me.id}', ${T}, '${key.pub}')`);
    return (this.who[name] = { id: me.id, key, name });
  }
  async agent(name, owner, secret) {
    const key = new Key(secret);
    await this.sql("REGISTRY", "registry", `INSERT INTO identities (id, kind, owner, created_at) VALUES ('${key.npub}', 'agent', '${this.who[owner].id}', ${T})`);
    await this.sql("REGISTRY", "registry", `INSERT INTO keys (key, identity, added_at, added_by) VALUES ('${key.pub}', '${key.npub}', ${T}, '${key.pub}')`);
    return (this.who[name] = { id: key.npub, key, name });
  }
  /// The platform's API as the shell calls it.
  api(what, as, method, p, body, o = {}) { return this.go(what, method, p, { as, headers: { ...shell, ...(o.headers ?? {}) }, body, ...{ ...o, headers: { ...shell, ...(o.headers ?? {}) } } }); }
  /// A request signed by someone's key.
  signed(what, who, method, p, body, o = {}) {
    const url = p.startsWith("http") ? p : PLATFORM + p;
    const b = body === undefined ? undefined : Buffer.isBuffer(body) || typeof body === "string" ? Buffer.from(body) : Buffer.from(JSON.stringify(body));
    return this.go(what, method, url, { ...o, body: b, headers: { authorization: this.who[who].key.header(method, url, b, Math.floor(this.now / 1000), o.hash), ...(o.headers ?? {}) } });
  }
  async create(as, label, more = {}) { const r = await this.api(`${as} makes ${label}`, as, "POST", "/api/fragments", { label, ...more }, { quiet: 250 }); try { return JSON.parse(r.body); } catch { return r; } }
  async done() { await this.stop(); this.store.stop(); console.log(`${this.steps} compared, ${this.off} differ`); }
}
