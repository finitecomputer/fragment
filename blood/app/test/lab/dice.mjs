/** Chance that is the same every run. */
export class Dice {
  #state;
  constructor(seed) {
    this.#state = seed;
  }
  next() {
    this.#state = (Math.imul(this.#state, 1664525) + 1013904223) >>> 0;
    return this.#state / 2 ** 32;
  }
  int(n) {
    return Math.floor(this.next() * n);
  }
  of(xs) {
    return xs[this.int(xs.length)];
  }
  yes(p = 0.5) {
    return this.next() < p;
  }
  /** Text of up to `max` UTF-16 units, of all that trips text code up. */
  text(max = 40) {
    const parts = ["a", "bc", " ", "  ", "\n", "\t", "é", "e\u0301", "ß", "İ", "Σ", "😀", "👩‍👩‍👧", "\u00a0", "\ufeff", "\u0085", "\u2028", "\u0000", "\u0007", "\u001f", "\u007f", "\"", "\\", "/", "<b>", "&amp;", "{{X}}", "$1", "`", "#", "*", "_", "-", "0", "9.5", "日本", "\r\n", "http://a.b/c?d=e#f", "@x", "|", "[", "]", "(", ")", "'"];
    const n = this.int(this.yes(0.1) ? max : Math.min(max, 12));
    let out = "";
    while (out.length < n) {
      const part = this.of(parts);
      if (out.length + part.length > max) break;
      out += part;
    }
    return out;
  }
  /** Any JSON value. */
  json(depth = 2) {
    const kinds = [() => null, () => this.yes(), () => this.int(1000), () => this.int(1000) / 8, () => -this.int(9), () => this.text(12), () => ""];
    if (depth > 0) kinds.push(() => Array.from({ length: this.int(4) }, () => this.json(depth - 1)), () => Object.fromEntries(Array.from({ length: this.int(4) }, () => [this.of(["a", "text", "url", "kind", "id", "é"]), this.json(depth - 1)])));
    return this.of(kinds)();
  }
}
