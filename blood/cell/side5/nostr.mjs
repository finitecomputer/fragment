// NIP-98, for the tests' own keys (BIP-340 by hand: no package here signs).
import { createHash } from "node:crypto";
import { npub } from "./side.mjs";
const p = 2n ** 256n - 2n ** 32n - 977n, n = 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n;
const G = [0x79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798n, 0x483ada7726a3c4655da4fbfc0e1108a8fd17b448a68554199c47d08ffb10d4b8n];
const mod = (a, m = p) => ((a % m) + m) % m;
const inv = (a, m = p) => { let [x, y, u, v] = [mod(a, m), m, 1n, 0n]; while (x > 1n) { const q = y / x; [x, y] = [y - q * x, x]; [u, v] = [v - q * u, u]; } return mod(u, m); };
const add = (a, b) => { if (!a) return b; if (!b) return a; if (a[0] === b[0] && mod(a[1] + b[1]) === 0n) return null; const s = a[0] === b[0] ? mod(3n * a[0] * a[0] * inv(2n * a[1])) : mod((b[1] - a[1]) * inv(b[0] - a[0])); const x = mod(s * s - a[0] - b[0]); return [x, mod(s * (a[0] - x) - a[1])]; };
const mul = (k, q = G) => { let r = null; for (; k > 0n; k >>= 1n, q = add(q, q)) if (k & 1n) r = add(r, q); return r; };
const h32 = (x) => x.toString(16).padStart(64, "0");
const sha = (...b) => createHash("sha256").update(Buffer.concat(b.map((x) => Buffer.from(x)))).digest();
const tagged = (t, ...b) => { const h = sha(t); return BigInt("0x" + sha(h, h, ...b).toString("hex")); };
export class Key {
  constructor(secret) { this.d = BigInt("0x" + secret); const P = mul(this.d); if (P[1] & 1n) this.d = n - this.d; this.pub = h32(P[0]); this.npub = npub(this.pub); }
  sign(id) { const m = Buffer.from(id, "hex"), px = Buffer.from(this.pub, "hex"); let k = mod(tagged("BIP0340/nonce", Buffer.from(h32(this.d), "hex"), px, m), n); const R = mul(k); if (R[1] & 1n) k = n - k; const r = Buffer.from(h32(R[0]), "hex"); const e = mod(tagged("BIP0340/challenge", r, px, m), n); return h32(R[0]) + h32(mod(k + e * this.d, n)); }
  /// `Authorization` for a request, its body read or its hash named.
  header(method, url, body, atS, hash) {
    const tags = [["u", url], ["method", method.toUpperCase()]];
    const payload = hash ?? (body?.length ? sha(body).toString("hex") : null);
    if (payload) tags.push(["payload", payload]);
    const id = sha(JSON.stringify([0, this.pub, atS, 27235, tags, ""])).toString("hex");
    return "Nostr " + Buffer.from(JSON.stringify({ id, pubkey: this.pub, created_at: atS, kind: 27235, tags, content: "", sig: this.sign(id) })).toString("base64");
  }
}
