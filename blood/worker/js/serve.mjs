// The module workerd runs: what `index.js` (build.py makes it) exports.

import { Instance } from "./instance.mjs";
import { said } from "./values.mjs";

/** Nobody reads it: what a cancelled request's promise settles as. */
const CLIENT_GONE = 499;
const FETCH_FAILED = "INTERNAL SERVER ERROR";

/** Events of the Worker's own that its `default` export may have. */
const HANDLERS = ["fetch", "queue", "scheduled"];
/** The methods the runtime calls on an object. */
const METHODS = ["fetch", "alarm", "webSocketMessage", "webSocketClose", "webSocketError"];

export function worker(module, config) {
  let vm = null;
  let instances = 0;
  let main = null;

  /** The instance, or, after a trap, the next. */
  const live = () => {
    if (vm && !vm.dead) return vm;
    if (vm) console.log("Reinitializing Wasm application");
    vm = new Instance(module, config);
    instances += 1;
    main = null;
    return vm;
  };

  const mainRoot = () => {
    const now = live();
    main ??= now.begin(config.worker, [], null);
    return main;
  };

  const ask = async (event, how) => {
    const root = mainRoot();
    return root.vm.ask(root, event, how);
  };

  const answered = async (request, env, ctx) => {
    try {
      return await ask(["fetch", request, env, ctx], { signal: request.signal });
    } catch (e) {
      if (request.signal?.aborted && !vm.dead) return new Response(null, { status: CLIENT_GONE });
      // a trap is the runtime's to answer; a failure Blood said is a 500
      if (vm?.dead === e) throw e;
      console.error(e?.constructor === Error ? e.message : said(e));
      return new Response(FETCH_FAILED, { status: 500 });
    }
  };

  const handlers = {
    /**
     * The runtime stops a request whose client went away, where it waits:
     * what it held on Blood's heap would never come back. As a task of its
     * own it goes on to its end instead.
     */
    fetch(request, env, ctx) {
      const answer = answered(request, env, ctx);
      ctx.waitUntil(answer.then(() => {}, () => {}));
      return answer;
    },
    queue: (batch, env, ctx) => ask(["queue", batch, env, ctx]),
    scheduled: (controller, env, ctx) => ask(["scheduled", controller, env, ctx]),
  };

  /**
   * A class of the module's, as workers-rs makes one: plain, with the
   * runtime's methods, for a `DurableObject` of the entry's to hold.
   */
  const object = (name) => class {
    #ctx;
    #env;
    #root;

    constructor(ctx, env) {
      this.#ctx = ctx;
      this.#env = env;
      this.#root = live().begin(name, [ctx, env], this);
    }

    /** Its state; made again where a trap ended the instance it was in. */
    #here() {
      if (this.#root.vm.dead) this.#root = live().begin(name, [this.#ctx, this.#env], this);
      return this.#root;
    }

    async #ask(event) {
      const root = this.#here();
      return root.vm.ask(root, event);
    }

    static {
      for (const method of METHODS) {
        this.prototype[method] = method === "fetch"
          ? function fetch(request) { return this.#ask([method, request, this.#env, this.#ctx]); }
          : function heard(...args) { return this.#ask([method, ...args]); };
      }
    }
  };

  /** `{ "Greeter.greet": "now" }` as `{ Greeter: { greet } }`. */
  const calls = {};
  for (const [name, how] of Object.entries(config.calls ?? {})) {
    const [group, method] = name.split(".");
    const call = how === "now"
      ? (...args) => {
        const root = mainRoot();
        return root.vm.askNow(root, [name, ...args]);
      }
      : (...args) => ask([name, ...args]);
    calls[group] = { ...calls[group], [method]: call };
  }

  return {
    default: Object.fromEntries(HANDLERS.filter((h) => (config.events ?? []).includes(h)).map((h) => [h, handlers[h]])),
    objects: Object.fromEntries(Object.entries(config.objects ?? {}).map(([name, export_]) => [name, object(export_)])),
    calls,
    stats: () => ({ instances, ...vm?.stats() }),
  };
}
