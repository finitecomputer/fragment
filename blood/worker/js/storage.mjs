// An object's SQLite (sql.blood) and its transactions (storage.blood).

import { encoded } from "./memory.mjs";
import { FAILED, bytesOf, json } from "./values.mjs";

// How values cross, both ways: a tag, then what it holds, little-endian.
// sql.blood has the same numbers.
const TAG_NULL = 0;
const TAG_FALSE = 1;
const TAG_TRUE = 2;
const TAG_INTEGER = 3;
const TAG_FLOAT = 4;
const TAG_TEXT = 5;
const TAG_BLOB = 6;

const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

function* unpacked(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  while (at < bytes.length) {
    const tag = bytes[at];
    at += 1;
    if (tag === TAG_NULL) yield null;
    else if (tag === TAG_FALSE) yield false;
    else if (tag === TAG_TRUE) yield true;
    else if (tag === TAG_INTEGER || tag === TAG_FLOAT) {
      yield view.getFloat64(at, true);
      at += 8;
    } else if (tag === TAG_TEXT || tag === TAG_BLOB) {
      const from = at + 4;
      const to = from + view.getUint32(at, true);
      if (to > bytes.length) throw new RangeError("a bound value past the end of the binds");
      yield tag === TAG_TEXT ? decoder.decode(bytes.subarray(from, to)) : bytes.slice(from, to);
      at = to;
    } else throw new RangeError(`a bound value of tag ${tag}`);
  }
}

/** Bytes that grow as they are written. */
class Packer {
  #bytes = new Uint8Array(1024);
  #at = 0;

  #room(n) {
    if (this.#at + n > this.#bytes.length) {
      const wider = new Uint8Array(Math.max(this.#bytes.length * 2, this.#at + n));
      wider.set(this.#bytes);
      this.#bytes = wider;
    }
    const from = this.#at;
    this.#at += n;
    return new DataView(this.#bytes.buffer, from, n);
  }

  count(n) {
    this.#room(4).setUint32(0, n, true);
  }

  value(v) {
    if (v === null || v === undefined) this.#room(1).setUint8(0, TAG_NULL);
    else if (typeof v === "boolean") this.#room(1).setUint8(0, v ? TAG_TRUE : TAG_FALSE);
    else if (typeof v === "number") {
      const room = this.#room(9);
      room.setUint8(0, Number.isSafeInteger(v) ? TAG_INTEGER : TAG_FLOAT);
      room.setFloat64(1, v, true);
    } else {
      const bytes = typeof v === "string" ? encoded(v) : bytesOf(v);
      if (!bytes) throw new TypeError("Unsupported JavaScript value type");
      const room = this.#room(5 + bytes.length);
      room.setUint8(0, typeof v === "string" ? TAG_TEXT : TAG_BLOB);
      room.setUint32(1, bytes.length, true);
      new Uint8Array(room.buffer, room.byteOffset + 5, bytes.length).set(bytes);
    }
  }

  get packed() {
    return this.#bytes.subarray(0, this.#at);
  }
}

/** Thrown into `transactionSync` to have it undo what the callback wrote. */
const ROLLBACK = new Error("rolled back");

export function storageImports(vm) {
  const { activations } = vm;
  const measured = (make) => {
    try {
      return make();
    } catch (e) {
      activations.current.thrown = e;
      return FAILED;
    }
  };
  return {
    w_sql_exec: (sql, query, queryLen, binds, bindsLen) => {
      try {
        const bound = bindsLen === 0 ? [] : [...unpacked(vm.memory.bytes(binds, bindsLen))];
        return vm.handle(vm.value(sql).exec(vm.text(query, queryLen), ...bound));
      } catch (e) {
        activations.current.thrown = e;
        return 0;
      }
    },
    w_sql_rows: (cursor) => measured(() => vm.holdText(json(vm.value(cursor).toArray()))),
    w_sql_raw: (cursor) => measured(() => {
      const out = new Packer();
      for (const row of vm.value(cursor).raw()) {
        out.count(row.length);
        for (const v of row) out.value(v);
      }
      return vm.hold(out.packed);
    }),
    w_transaction: (storage, run, env) => {
      const a = activations.current;
      a.held += 1;
      let trap = null;
      try {
        vm.value(storage).transactionSync(() => {
          let good;
          try {
            good = vm.function(run)(0, env);
          } catch (e) {
            // Blood trapped: undo, and let it pass through as what it is
            trap = { e };
            throw e;
          }
          if (good === 0) throw ROLLBACK;
        });
        return 0;
      } catch (e) {
        if (trap) throw trap.e;
        if (e === ROLLBACK) return 0;
        a.thrown = e;
        return FAILED;
      } finally {
        a.held -= 1;
      }
    },
  };
}
