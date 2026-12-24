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

  /** Whether there is one, or none will come. */
  get ready() {
    return this.#heard.length > 0 || this.#ended;
  }

  /** Once there is one. */
  heard(a) {
    return new Promise((resolve) => {
      this.#waiting = () => resolve(this);
      a.cancel = () => {
        this.#waiting = null;
      };
    });
  }

  next() {
    const event = this.#heard.shift();
    if (!event) return null;
    if (event.type !== "message") this.#ended = true;
    if (event.type === "error") throw event.error;
    return event;
  }
}

export const socketImports = (function (vm) {
  const { activations } = vm;
  const next = (a, events) => {
    const event = events.next();
    return event ? vm.handleOf(a, event) : NONE;
  };
  return {
    w_socket_events: (socket) => {
      try {
        return vm.handle(new Events(vm.value(socket)));
      } catch (e) {
        activations.current.thrown = e;
        return 0;
      }
    },
    w_socket_next: activations.begins("a socket", FAILED, (a, id) => {
      const events = vm.valueOf(a, id);
      return events.ready ? next(a, events) : events.heard(a);
    }, next),
  };
});
