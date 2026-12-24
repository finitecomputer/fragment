// JavaScript values as Blood handles them (values.blood), the console, the
// clock and randomness.

import { encoded } from "./memory.mjs";

export const FAILED = -1;
export const NONE = -2;

/** What values.blood tells apart by `typeof`; the other kinds are one. */
const KINDS = new Map([["number", 3], ["function", 6]]);
const KIND_OTHER = 0;
const RANDOM_MAX = 65_536;
const LEVELS = ["debug", "log", "warn", "error"];

/** What an error says, as workers-rs shows the one it makes of it. */
export function said(value) {
  if (typeof value === "string") return value;
  if (value instanceof Error || (typeof value === "object" && value !== null && typeof value.message === "string")) {
    const name = typeof value.name === "string" && value.name !== "" ? value.name : "Error";
    const code = typeof value.code === "string" && value.code !== "" ? ` [${value.code}]` : "";
    return `${name}${code}: ${value.message}`;
  }
  return `unrecognized JavaScript value: ${String(value)}`;
}

/** The bytes of a view or a buffer; null for anything else. */
export function bytesOf(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  return null;
}

/** How deep `plain` looks for bytes: deeper, or in a circle, `json` asks of each value. */
const DEEP = 6;

/** Whether nothing in it is bytes, as far as it looked. */
function plain(value, deep = DEEP) {
  if (typeof value !== "object" || value === null) return true;
  if (deep === 0 || bytesOf(value)) return false;
  if (Array.isArray(value)) return value.every((v) => plain(v, deep - 1));
  for (const key in value) if (!plain(value[key], deep - 1)) return false;
  return true;
}

const listed = (_key, value) => {
  const bytes = typeof value === "object" && value !== null ? bytesOf(value) : null;
  return bytes ? Array.from(bytes) : value;
};

/** JSON with bytes as a list of numbers, which is how serde reads them. */
export function json(value) {
  // a function asked of every value is most of the work, and few have bytes
  const text = plain(value) ? JSON.stringify(value) : JSON.stringify(value, listed);
  if (text === undefined) throw new TypeError(`${typeof value} has no JSON`);
  return text;
}

/**
 * `json` of rows as SQLite gives them. A value there is text, a number, null
 * or a buffer, and a buffer is `{}` in JSON: only where that is to be seen,
 * be it in some text, are the rows gone through for bytes.
 */
export function jsonOfRows(rows) {
  const text = JSON.stringify(rows);
  return text.includes(":{}") ? JSON.stringify(rows, listed) : text;
}

export const valueImports = (function (vm) {
  const { activations } = vm;
  /** `make`'s value as a number; 0 where it threw. */
  const given = (make) => {
    try {
      return vm.handle(make());
    } catch (e) {
      activations.current.thrown = e;
      return 0;
    }
  };
  /** A length, `NONE` or a code; `FAILED` where it threw. */
  const measured = (make) => {
    try {
      return make();
    } catch (e) {
      activations.current.thrown = e;
      return FAILED;
    }
  };
  /**
   * What `await` makes of `value`: also what is no promise takes a turn, so
   * work that was begun before gets its own.
   */
  const settling = (value) => Promise.resolve(value);
  const settled = (name, start) => activations.begins(name, 0, start, (a, value) => vm.handleOf(a, value));

  return {
    w_js_text: (ptr, len) => vm.handle(vm.text(ptr, len)),
    w_js_number: (n) => vm.handle(n),
    w_js_bytes: (ptr, len) => vm.handle(vm.memory.bytes(ptr, len)),
    w_js_object: () => vm.handle({}),
    w_js_array: () => vm.handle([]),
    w_js_error: (ptr, len) => vm.handle(new Error(vm.text(ptr, len))),
    w_js_global: (ptr, len) => {
      const name = vm.text(ptr, len);
      return vm.handle(name === "globalThis" ? globalThis : globalThis[name]);
    },
    w_js_get: (on, ptr, len) => {
      try {
        return vm.handle(vm.value(on)[vm.text(ptr, len)]);
      } catch (e) {
        activations.current.thrown = e;
        return 0;
      }
    },
    w_js_at: (on, i) => given(() => vm.value(on)[i >>> 0]),
    w_js_set: (on, ptr, len, value) => measured(() => {
      vm.value(on)[vm.text(ptr, len)] = vm.value(value);
      return 0;
    }),
    w_js_push: (on, value) => measured(() => {
      vm.value(on).push(vm.value(value));
      return 0;
    }),
    w_js_length: (on) => vm.value(on)?.length ?? 0,
    w_js_call: (on, ptr, len, args, n) => given(() => vm.value(on)[vm.text(ptr, len)](...vm.values(args, n))),
    w_js_apply: (f, self, args, n) => given(() => Reflect.apply(vm.value(f), vm.value(self), vm.values(args, n))),
    w_js_new: (ptr, len, args, n) => given(() => Reflect.construct(globalThis[vm.text(ptr, len)], vm.values(args, n))),
    w_js_await: settled("a promise", (a, value) => settling(vm.valueOf(a, value))),
    w_js_call_begin: settled("a call", (a, on, ptr, len, args, n) => settling(vm.valueOf(a, on)[vm.text(ptr, len)](...vm.valuesOf(a, args, n)))),
    w_js_kind: (value) => KINDS.get(typeof vm.value(value)) ?? KIND_OTHER,
    w_js_is: (value, ptr, len) => {
      const kind = globalThis[vm.text(ptr, len)];
      return typeof kind === "function" && vm.value(value) instanceof kind ? 1 : 0;
    },
    w_js_same: (a, b) => (vm.value(a) === vm.value(b) ? 1 : 0),
    w_js_number_of: (value) => {
      const v = vm.value(value);
      return typeof v === "number" ? v : NaN;
    },
    w_js_text_of: (value, out, room) => {
      const v = vm.value(value);
      return typeof v === "string" ? vm.give(v, out, room) : NONE;
    },
    w_js_bytes_of: (value, out, room) => {
      const bytes = bytesOf(vm.value(value));
      return bytes ? vm.give(bytes, out, room) : NONE;
    },
    w_js_said: (value, out, room) => {
      const text = said(vm.value(value));
      activations.current.lastSaid = { text, value: vm.value(value) };
      return vm.give(text, out, room);
    },
    w_js_parse: (ptr, len) => given(() => JSON.parse(vm.text(ptr, len))),
    w_js_json: (value, out, room) => measured(() => vm.give(json(vm.value(value)), out, room)),
    w_js_list: (iterable) => given(() => [...vm.value(iterable)]),
    w_js_thrown: () => vm.handle(activations.current.thrown),
    w_js_free: (value) => vm.free(value),
    w_js_keep: (value) => activations.current.r.root.scope.values.add(vm.value(value)),
    w_text_at: (on, ptr, len, out, room) => {
      try {
        const v = vm.value(on)[vm.text(ptr, len)];
        return v === undefined || v === null ? NONE : vm.give(String(v), out, room);
      } catch (e) {
        activations.current.thrown = e;
        return FAILED;
      }
    },
    w_tell: (on, method, methodLen, a, aLen, b, bLen) => measured(() => {
      vm.value(on)[vm.text(method, methodLen)](vm.text(a, aLen), vm.text(b, bLen));
      return 0;
    }),
    w_console: (level, ptr, len) => console[LEVELS[level]](vm.text(ptr, len)),
    w_broken: (ptr, len) => {
      vm.why = vm.text(ptr, len);
    },
    w_now: () => Date.now(),
    w_random: (ptr, len) => {
      const into = vm.memory.range(ptr, len);
      for (let at = 0; at < into.length; at += RANDOM_MAX) crypto.getRandomValues(into.subarray(at, at + RANDOM_MAX));
    },
    w_taken: (ptr, len) => {
      const a = activations.current;
      const out = a.out;
      a.out = null;
      if (!out || out.length !== len >>> 0) throw new Error(`Blood takes ${len >>> 0} bytes of ${out?.length ?? "none"}`);
      vm.memory.write(ptr, out);
    },
  };
});

export { encoded };
