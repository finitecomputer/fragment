// Linear memory, as the host reads and writes it: every range that comes
// from Wasm is checked against the memory's size, and copied. Nothing here
// keeps a pointer after its call (host.blood has the convention).

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export const encoded = (text) => encoder.encode(text);

/** Up to so many characters, a loop here beats a call of the runtime's coder. */
const SHORT = 48;
const ASCII = 0x7f;
/** An array of each short length, to make a text of its characters at once. */
const CHARACTERS = Array.from({ length: SHORT + 1 }, (_, n) => new Array(n).fill(0));

/** How many of the program's own texts are remembered at once. */
const LITERALS = 2048;
/** A slot's address before its first text. */
const NOWHERE = -1;

/** The same text, as V8 keeps the names of properties: found by its address. */
const interned = (text) => {
  for (const name in { [text]: 0 }) return name;
  return text;
};

export class Memory {
  #memory;
  // Views of the memory as it is. One that grew has another buffer, and the
  // views of the old one have no length: so a range past their end is looked
  // at again, and only then the memory asked for its buffer.
  #bytes = new Uint8Array(0);
  #words = new Int32Array(0);
  #view = new DataView(new ArrayBuffer(0));
  // The module's constants, which nothing writes to: a text that lies there
  // is the same one each time. The slot of an address is where it was last.
  #from = 0;
  #to = 0;
  #places = new Int32Array(LITERALS).fill(NOWHERE);
  #texts = new Array(LITERALS).fill("");

  constructor(memory) {
    this.#memory = memory;
  }

  /** The module's constants lie from `from` to `to`. */
  constants(from, to) {
    this.#from = from;
    this.#to = to;
  }

  get size() {
    return this.#memory.buffer.byteLength;
  }

  /** `from` to `from + n` is in the memory, and `#bytes` is all of it. */
  #hold(from, n) {
    if (from + n <= this.#bytes.length) return;
    const { buffer } = this.#memory;
    this.#bytes = new Uint8Array(buffer);
    this.#words = new Int32Array(buffer);
    this.#view = new DataView(buffer);
    if (from + n > this.#bytes.length) throw new RangeError(`Blood gave ${n} bytes at ${from}, past its memory's ${this.#bytes.length}`);
  }

  /** The bytes themselves, not a copy: for a use that ends at once. */
  range(ptr, len) {
    const from = ptr >>> 0;
    const n = len >>> 0;
    this.#hold(from, n);
    return this.#bytes.subarray(from, from + n);
  }

  /** All of it as numbers of 32 bits, `n` bytes at `ptr` among them: likewise. */
  numbers(ptr, n) {
    this.#hold(ptr, n);
    return this.#words;
  }

  /** All of it as a `DataView`, likewise. */
  view(ptr, len) {
    this.#hold(ptr >>> 0, len >>> 0);
    return this.#view;
  }

  bytes(ptr, len) {
    return this.range(ptr, len).slice();
  }

  text(ptr, len) {
    const from = ptr >>> 0;
    const n = len >>> 0;
    this.#hold(from, n);
    if (from < this.#from || from + n > this.#to) return this.#decoded(from, n);
    const slot = (from ^ (from >>> 11)) & (LITERALS - 1);
    // of one byte a character: another length is another text at that place
    if (this.#places[slot] === from && this.#texts[slot].length === n) return this.#texts[slot];
    const text = interned(this.#decoded(from, n));
    this.#places[slot] = from;
    this.#texts[slot] = text;
    return text;
  }

  #decoded(from, n) {
    const bytes = this.#bytes;
    if (n <= SHORT) {
      const characters = CHARACTERS[n];
      let i = 0;
      for (; i < n; i += 1) {
        const c = bytes[from + i];
        if (c > ASCII) break;
        characters[i] = c;
      }
      if (i === n) return String.fromCharCode.apply(null, characters);
    }
    return decoder.decode(bytes.subarray(from, from + n));
  }

  /** `n` numbers of 32 bits. */
  words(ptr, n) {
    const from = ptr >>> 0;
    const count = n >>> 0;
    if (count === 0) return [];
    if (from % 4 !== 0) throw new RangeError(`Blood gave words at ${from}`);
    this.#hold(from, count * 4);
    const out = new Array(count);
    for (let i = 0; i < count; i += 1) out[i] = this.#words[from / 4 + i] >>> 0;
    return out;
  }

  /** One number of 64 bits. */
  word64(ptr) {
    return this.view(ptr, 8).getBigUint64(ptr >>> 0, true);
  }

  write(ptr, bytes) {
    this.range(ptr, bytes.length).set(bytes);
  }

  /** `text` as UTF-8 at `ptr`: how many bytes, or -1 where `room` does not hold it. */
  put(text, ptr, room) {
    const at = ptr >>> 0;
    const most = room >>> 0;
    this.#hold(at, most);
    const n = text.length;
    if (n > most) return -1;
    const bytes = this.#bytes;
    if (n <= SHORT) {
      let i = 0;
      for (; i < n; i += 1) {
        const c = text.charCodeAt(i);
        if (c > ASCII) break;
        bytes[at + i] = c;
      }
      if (i === n) return n;
    }
    const { read, written } = encoder.encodeInto(text, bytes.subarray(at, at + most));
    return read === n ? written : -1;
  }
}
