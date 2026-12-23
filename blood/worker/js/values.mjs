// JavaScript values as Blood handles them (values.blood), the console, the
// clock and randomness.

import { encoded } from "./memory.mjs";

export const FAILED = -1;
export const NONE = -2;

const KINDS = new Map([["undefined", 0], ["boolean", 2], ["number", 3], ["string", 4], ["object", 5], ["function", 6]]);
const KIND_NULL = 1;
const KIND_OBJECT = 5;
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

/** JSON with bytes as a list of numbers, which is how serde reads them. */
export function json(value) {
  const text = JSON.stringify(value, (_key, v) => {
    const bytes = typeof v === "object" && v !== null ? bytesOf(v) : null;
    return bytes ? Array.from(bytes) : v;
  });
  if (text === undefined) throw new TypeError(`${typeof value} has no JSON`);
  return text;
}

export function valueImports(vm) {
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
  const settled = (name, start) => activations.waits(name, 0, async (a, ...args) => vm.handleOf(a, await start(a, ...args)));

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
    w_js_get: (on, ptr, len) => given(() => vm.value(on)[vm.text(ptr, len)]),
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
    w_js_await_wait: settled("a promise", (a, value) => vm.valueOf(a, value)),
    w_js_call_wait: settled("a call", (a, on, ptr, len, args, n) => vm.valueOf(a, on)[vm.text(ptr, len)](...vm.valuesOf(a, args, n))),
    w_js_kind: (value) => {
      const v = vm.value(value);
      return v === null ? KIND_NULL : KINDS.get(typeof v) ?? KIND_OBJECT;
    },
    w_js_is: (value, ptr, len) => {
      const kind = globalThis[vm.text(ptr, len)];
      return typeof kind === "function" && vm.value(value) instanceof kind ? 1 : 0;
    },
    w_js_same: (a, b) => (vm.value(a) === vm.value(b) ? 1 : 0),
    w_js_number_of: (value) => vm.value(value),
    w_js_text_of: (value) => vm.holdText(vm.value(value)),
    w_js_bytes_of: (value) => {
      const bytes = bytesOf(vm.value(value));
      return bytes ? vm.hold(bytes) : NONE;
    },
    w_js_said: (value) => {
      const text = said(vm.value(value));
      activations.current.lastSaid = { text, value: vm.value(value) };
      return vm.holdText(text);
    },
    w_js_parse: (ptr, len) => given(() => JSON.parse(vm.text(ptr, len))),
    w_js_json: (value) => measured(() => vm.holdText(json(vm.value(value)))),
    w_js_list: (iterable) => given(() => [...vm.value(iterable)]),
    w_js_thrown: () => vm.handle(activations.current.thrown),
    w_js_free: (value) => vm.free(value),
    w_js_keep: (value) => activations.current.r.root.scope.values.add(vm.value(value)),
    w_text_at: (on, ptr, len) => measured(() => {
      const v = vm.value(on)[vm.text(ptr, len)];
      return v === undefined || v === null ? NONE : vm.holdText(String(v));
    }),
    w_text_said: (on, method, methodLen, ptr, len) => measured(() => {
      const v = vm.value(on)[vm.text(method, methodLen)](vm.text(ptr, len));
      return v === undefined || v === null ? NONE : vm.holdText(String(v));
    }),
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
}

export { encoded };
