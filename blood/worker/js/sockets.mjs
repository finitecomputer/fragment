// A socket taken here without hibernation: what it says, in order
// (sockets.blood, `WebSocket.events`).

import { FAILED, NONE } from "./values.mjs";

class Events {
  #heard = [];
  #waiting = null;
  #ended = false;

  constructor(socket) {
    // bytes as they are, not as a Blob, whatever the compatibility date says
    socket.binaryType = "arraybuffer";
    socket.addEventListener("message", (e) => this.#hear({ type: "message", data: e.data }));
    socket.addEventListener("close", (e) => this.#hear({ type: "close", code: e.code, reason: e.reason, wasClean: e.wasClean }));
    socket.addEventListener("error", (e) => this.#hear({ type: "error", error: e.error ?? new Error(e.message || "the socket broke") }));
  }

  #hear(event) {
    this.#heard.push(event);
    this.#waiting?.();
    this.#waiting = null;
  }

  async next(a) {
    if (this.#heard.length === 0 && !this.#ended) {
      await new Promise((resolve) => {
        this.#waiting = resolve;
        a.cancel = () => {
          this.#waiting = null;
        };
      });
    }
    const event = this.#heard.shift();
    if (!event) return null;
    if (event.type !== "message") this.#ended = true;
    if (event.type === "error") throw event.error;
    return event;
  }
}

export function socketImports(vm) {
  const { activations } = vm;
  return {
    w_socket_events: (socket) => {
      try {
        return vm.handle(new Events(vm.value(socket)));
      } catch (e) {
        activations.current.thrown = e;
        return 0;
      }
    },
    w_socket_next_wait: activations.waits("a socket", FAILED, async (a, events) => {
      const event = await vm.valueOf(a, events).next(a);
      return event ? vm.handleOf(a, event) : NONE;
    }),
  };
}
