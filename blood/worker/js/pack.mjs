// Values as they cross in bytes, many in one call: the binds of a query
// (storage.mjs), the rows of one, and what each of a list has at a name.

import { bytesOf } from "./values.mjs";

const encoder = new TextEncoder();
const ASCII = 0x7f;
/** The most bytes of UTF-8 that one of a text's units needs. */
const UTF8_MOST = 3;
/** Up to so many units, a loop here beats a call of the encoder. */
const SHORT = 48;

// How values cross, both ways: a tag, then what it holds, little-endian.
// sql.blood has the same numbers.
const TAG_NULL = 0;
const TAG_FALSE = 1;
const TAG_TRUE = 2;
const TAG_INTEGER = 3;
const TAG_FLOAT = 4;
const TAG_TEXT = 5;
const TAG_BLOB = 6;

/** The values that `len` bytes of Blood's hold, in order. */
export function unpacked(memory, ptr, len) {
  const out = [];
  let at = ptr >>> 0;
  const end = at + (len >>> 0);
  // nothing here runs Blood, so the memory stays as it is
  const view = memory.view(at, len);
  while (at < end) {
    const tag = view.getUint8(at);
    at += 1;
    if (tag === TAG_NULL) out.push(null);
    else if (tag === TAG_FALSE) out.push(false);
    else if (tag === TAG_TRUE) out.push(true);
    else if (tag === TAG_INTEGER || tag === TAG_FLOAT) {
      if (at + 8 > end) throw new RangeError("a bound number past the end of the binds");
      out.push(view.getFloat64(at, true));
      at += 8;
    } else if (tag === TAG_TEXT || tag === TAG_BLOB) {
      const from = at + 4;
      const size = from <= end ? view.getUint32(at, true) : 0;
      if (from + size > end) throw new RangeError("a bound value past the end of the binds");
      out.push(tag === TAG_TEXT ? memory.text(from, size) : memory.bytes(from, size));
      at = from + size;
    } else throw new RangeError(`a bound value of tag ${tag}`);
  }
  return out;
}

/** Bytes that grow as they are written. */
export class Packer {
  #bytes = new Uint8Array(1024);
  #view = new DataView(this.#bytes.buffer);
  #at = 0;

  /** Where `n` more bytes go. */
  #room(n) {
    const from = this.#at;
    this.#at += n;
    if (this.#at > this.#bytes.length) {
      const wider = new Uint8Array(Math.max(this.#bytes.length * 2, this.#at));
      wider.set(this.#bytes);
      this.#bytes = wider;
      this.#view = new DataView(wider.buffer);
    }
    return from;
  }

  count(n) {
    const at = this.#room(4);
    this.#view.setUint32(at, n, true);
  }

  value(v) {
    if (typeof v === "number") {
      const at = this.#room(9);
      this.#view.setUint8(at, Number.isSafeInteger(v) ? TAG_INTEGER : TAG_FLOAT);
      this.#view.setFloat64(at + 1, v, true);
    } else if (v === null || v === undefined) this.#tag(TAG_NULL);
    else if (typeof v === "boolean") this.#tag(v ? TAG_TRUE : TAG_FALSE);
    else if (typeof v === "string") this.#text(v);
    else {
      const bytes = bytesOf(v);
      if (!bytes) throw new TypeError("Unsupported JavaScript value type");
      const at = this.#room(5 + bytes.length);
      this.#view.setUint8(at, TAG_BLOB);
      this.#view.setUint32(at + 1, bytes.length, true);
      this.#bytes.set(bytes, at + 5);
    }
  }

  #text(text) {
    const at = this.#room(5 + text.length * UTF8_MOST);
    const from = at + 5;
    const { length } = text;
    const short = length <= SHORT ? length : 0;
    let i = 0;
    for (; i < short; i += 1) {
      const c = text.charCodeAt(i);
      if (c > ASCII) break;
      this.#bytes[from + i] = c;
    }
    // long ones, and letters of more than a byte, are the encoder's
    if (i < length) i += encoder.encodeInto(text.slice(i), this.#bytes.subarray(from + i)).written;
    this.#view.setUint8(at, TAG_TEXT);
    this.#view.setUint32(at + 1, i, true);
    this.#at = from + i;
  }

  #tag(tag) {
    const at = this.#room(1);
    this.#view.setUint8(at, tag);
  }

  get packed() {
    return this.#bytes.subarray(0, this.#at);
  }
}

// What each of a list has at a name, all of it in one answer, for Blood to
// read (values.blood). Null where one has something else there: who asks reads
// that one by itself, and hears what it has. The runtime's own functions go
// over the whole: V8 has no fast code yet for a loop in a Worker's first call.

/** Texts: how many, the bytes of each, and then the texts, one after another. */
export function texts(list, name) {
  const head = new Uint32Array(list.length + 1);
  head[0] = list.length;
  let odd = false;
  const all = list.map((one, i) => {
    const text = one[name];
    if (typeof text === "string") head[i + 1] = text.length;
    else odd = true;
    return text;
  });
  if (odd) return null;
  const joined = all.join("");
  const packed = new Uint8Array(head.byteLength + joined.length);
  const { read, written } = encoder.encodeInto(joined, packed.subarray(head.byteLength));
  // where each unit is a byte, the lengths are right as they are
  if (read !== joined.length || written !== read) return eachEncoded(head, all);
  packed.set(new Uint8Array(head.buffer));
  return packed;
}

/** Likewise, of texts with letters of more than a byte. */
function eachEncoded(head, all) {
  const bytes = all.map((text) => encoder.encode(text));
  const packed = new Uint8Array(bytes.reduce((sum, one) => sum + one.length, head.byteLength));
  let at = head.byteLength;
  for (const [i, one] of bytes.entries()) {
    head[i + 1] = one.length;
    packed.set(one, at);
    at += one.length;
  }
  packed.set(new Uint8Array(head.buffer));
  return packed;
}

/** Numbers, and dates as their milliseconds, each of 64 bits. */
export function numbers(list, name) {
  const packed = new Float64Array(list.length);
  let odd = false;
  list.forEach((one, i) => {
    const found = one[name];
    if (typeof found === "number") packed[i] = found;
    else if (found instanceof Date) packed[i] = found.getTime();
    else odd = true;
  });
  return odd ? null : new Uint8Array(packed.buffer);
}
