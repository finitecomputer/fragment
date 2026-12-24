// Requests, responses, their headers, and the bindings of `env`: each made
// or read in one call (request.blood, response.blood, headers.blood,
// env.blood). `values.mjs` can do all of it one property at a time.

import { FAILED, NONE } from "./values.mjs";

/** Each at the number request.blood has it at. */
const METHODS = new Map(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "CONNECT", "TRACE", "REPORT"].map((name, i) => [name, i]));
const GET = 0;
const REDIRECTS = ["error", "follow", "manual"];
/** A part that is not there, in the place of its handle. */
const NOT_GIVEN = 0;

// what `header_change` does, as headers.blood numbers it
const SET = 0;
const APPEND = 1;
const DELETE = 2;

/** The binding, if it is one of `kind` (its class's name); workers-rs's words where it is none. */
function binding(env, name, kind) {
  let found;
  try {
    found = env[name];
  } catch {
    throw `Env does not contain binding \`${name}\``;
  }
  if (found === undefined) throw `Binding \`${name}\` is undefined.`;
  const is = found.constructor.name;
  const its = typeof is === "string" ? is : "Object";
  if (its !== kind) throw `Binding cannot be cast to the type ${kind} from ${its}`;
  return found;
}

export const requestImports = (function (vm) {
  const { activations } = vm;
  const threw = (e, code) => {
    activations.current.thrown = e;
    return code;
  };
  /** `init[name]`, where Blood gave one. */
  const part = (init, name, id) => {
    if (id !== NOT_GIVEN) init[name] = vm.value(id);
  };

  return {
    w_binding: (env, name, nameLen, kind, kindLen) => {
      try {
        return vm.handle(binding(vm.value(env), vm.text(name, nameLen), vm.text(kind, kindLen)));
      } catch (e) {
        return threw(e, 0);
      }
    },
    w_binding_text: (env, name, nameLen, out, room) => {
      try {
        return vm.give(binding(vm.value(env), vm.text(name, nameLen), "String"), out, room);
      } catch (e) {
        return threw(e, FAILED);
      }
    },
    w_headers: (type, typeLen) => {
      try {
        const headers = new Headers();
        if (typeLen !== 0) headers.set("content-type", vm.text(type, typeLen));
        return vm.handle(headers);
      } catch (e) {
        return threw(e, 0);
      }
    },
    w_header: (headers, name, nameLen, out, room) => {
      try {
        const value = vm.value(headers).get(vm.text(name, nameLen));
        return value === null ? NONE : vm.give(value, out, room);
      } catch (e) {
        return threw(e, FAILED);
      }
    },
    w_header_change: (on, how, name, nameLen, value, valueLen) => {
      try {
        const headers = vm.value(on);
        const field = vm.text(name, nameLen);
        if (how === SET) headers.set(field, vm.text(value, valueLen));
        else if (how === APPEND) headers.append(field, vm.text(value, valueLen));
        else if (how === DELETE) headers.delete(field);
        else return headers.has(field) ? 1 : 0;
        return 1;
      } catch (e) {
        return threw(e, FAILED);
      }
    },
    w_method: (request) => {
      const { method } = vm.value(request);
      return METHODS.get(method) ?? METHODS.get(method.toUpperCase()) ?? GET;
    },
    w_request_init: (method, methodLen, redirect, headers, body, signal, cf) => {
      const init = { method: vm.text(method, methodLen), redirect: REDIRECTS[redirect] };
      part(init, "headers", headers);
      part(init, "body", body);
      part(init, "signal", signal);
      part(init, "cf", cf);
      return vm.handle(init);
    },
    w_request: (url, urlLen, init) => {
      try {
        return vm.handle(new Request(vm.text(url, urlLen), vm.value(init)));
      } catch (e) {
        return threw(e, 0);
      }
    },
    w_response: (status, headers, body, bytes, bytesLen, webSocket, cf, encoded) => {
      try {
        const init = { status, headers: vm.value(headers) };
        part(init, "webSocket", webSocket);
        part(init, "cf", cf);
        if (encoded === 1) init.encodeBody = "manual";
        return vm.handle(new Response(body === NOT_GIVEN ? vm.memory.bytes(bytes, bytesLen) : vm.value(body), init));
      } catch (e) {
        return threw(e, 0);
      }
    },
    w_response_read: (on, words) => {
      const response = vm.value(on);
      const body = vm.handle(response.body);
      const webSocket = vm.handle(response.webSocket);
      const cf = vm.handle(response.cf);
      const to = vm.memory.view(words, 16);
      const at = words >>> 0;
      to.setUint32(at, response.status, true);
      to.setUint32(at + 4, body, true);
      to.setUint32(at + 8, webSocket, true);
      to.setUint32(at + 12, cf, true);
    },
  };
});
