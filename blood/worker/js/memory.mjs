// Linear memory, as the host reads and writes it: every range that comes
// from Wasm is checked against the memory's size, and copied. Nothing here
// keeps a pointer after its call (host.blood has the convention).

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export const encoded = (text) => encoder.encode(text);

export class Memory {
  #memory;
  #view = new Uint8Array(0);

  constructor(memory) {
    this.#memory = memory;
  }

  get size() {
    return this.#memory.buffer.byteLength;
  }

  /** The bytes themselves, not a copy: for a use that ends at once. */
  range(ptr, len) {
    const from = ptr >>> 0;
    const n = len >>> 0;
    // memory that grew has another buffer
    if (this.#view.buffer !== this.#memory.buffer) this.#view = new Uint8Array(this.#memory.buffer);
    if (from + n > this.#view.length) throw new RangeError(`Blood gave ${n} bytes at ${from}, past its memory's ${this.#view.length}`);
    return this.#view.subarray(from, from + n);
  }

  bytes(ptr, len) {
    return this.range(ptr, len).slice();
  }

  text(ptr, len) {
    return decoder.decode(this.range(ptr, len));
  }

  /** `n` numbers of 32 bits. */
  words(ptr, n) {
    const from = ptr >>> 0;
    const count = n >>> 0;
    if (count === 0) return new Uint32Array(0);
    if (from % 4 !== 0) throw new RangeError(`Blood gave words at ${from}`);
    this.range(from, count * 4);
    return new Uint32Array(this.#memory.buffer, from, count).slice();
  }

  /** One number of 64 bits. */
  word64(ptr) {
    const at = this.range(ptr, 8);
    return new DataView(at.buffer, at.byteOffset, 8).getBigUint64(0, true);
  }

  write(ptr, bytes) {
    this.range(ptr, bytes.length).set(bytes);
  }
}
