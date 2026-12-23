// NIP-98: a request signed by a key (BIP-340 over secp256k1), for a test's
// caller alone: plain BigInt arithmetic, in no constant time.
import { createHash } from "node:crypto";
const P = 2n ** 256n - 2n ** 32n - 977n;
const N = 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n;
const G = [0x79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798n, 0x483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8n];
const mod = (a, m) => ((a % m) + m) % m;
const pow = (b, e, m) => { let r = 1n; for (b = mod(b, m); e; e >>= 1n, b = (b * b) % m) if (e & 1n) r = (r * b) % m; return r; };
const add = (a, b) => {
  if (!a) return b;
  if (!b) return a;
  if (a[0] === b[0] && a[1] !== b[1]) return null;
  const l = a[0] === b[0] ? mod(3n * a[0] * a[0] * pow(2n * a[1], P - 2n, P), P) : mod((b[1] - a[1]) * pow(b[0] - a[0], P - 2n, P), P);
  const x = mod(l * l - a[0] - b[0], P);
  return [x, mod(l * (a[0] - x) - a[1], P)];
};
const times = (k) => { let r = null; for (let q = G; k; k >>= 1n, q = add(q, q)) if (k & 1n) r = add(r, q); return r; };
const hex = (n) => n.toString(16).padStart(64, "0");
const sha = (...parts) => createHash("sha256").update(Buffer.concat(parts)).digest();
const tagged = (tag, ...parts) => { const t = sha(Buffer.from(tag)); return sha(t, t, ...parts); };
const big = (b) => BigInt("0x" + b.toString("hex"));

export class Signer {
  constructor(secret) {
    const d = BigInt("0x" + secret);
    const at = times(d);
    this.d = at[1] & 1n ? N - d : d;
    this.pubkey = hex(at[0]);
  }
  sign(id) {
    const px = Buffer.from(this.pubkey, "hex");
    const t = Buffer.from(hex(this.d ^ big(tagged("BIP0340/aux", Buffer.alloc(32)))), "hex");
    const k0 = mod(big(tagged("BIP0340/nonce", t, px, id)), N);
    const r = times(k0);
    const k = r[1] & 1n ? N - k0 : k0;
    const rx = Buffer.from(hex(r[0]), "hex");
    const e = mod(big(tagged("BIP0340/challenge", rx, px, id)), N);
    return hex(r[0]) + hex(mod(k + e * this.d, N));
  }
  header(method, url, body, atMs) {
    const created_at = Math.floor(atMs / 1000);
    const tags = [["u", url], ["method", method]];
    if (body) tags.push(["payload", createHash("sha256").update(body).digest("hex")]);
    const id = sha(Buffer.from(JSON.stringify([0, this.pubkey, created_at, 27235, tags, ""])));
    return "Nostr " + Buffer.from(JSON.stringify({ id: id.toString("hex"), pubkey: this.pubkey, created_at, kind: 27235, tags, content: "", sig: this.sign(id) })).toString("base64");
  }
}
