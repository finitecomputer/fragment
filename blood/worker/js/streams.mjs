// Bodies that come and go piece by piece (streams.blood).

import { encoded } from "./memory.mjs";
import { FAILED, NONE, bytesOf, said } from "./values.mjs";

const UNKNOWN_LENGTH = -1;
const SENT = 0;
/** What `body` says of a body that something reads, or did (host.blood). */
const USED = -3;
// how it reads one, as request.blood numbers it
const AS_TEXT = 1;
const UNREAD = 2;
/** What a stream says when its sender went away; workers-rs reads it as the end. */
const ABORTED = "Error: aborted";

const asBytes = (piece) => {
  const bytes = typeof piece === "string" ? encoded(piece) : bytesOf(piece);
  if (!bytes) throw new TypeError("a stream's piece is neither bytes nor text");
  return bytes;
};

/**
 * A body Blood writes while something else reads it. It holds what was sent
 * and not read yet. `readable` is a stream of the runtime's own, which
 * `source` is piped into: only so does the writer hear that a client went
 * away. Of a known length, it gives exactly that many bytes, or an error.
 */
class Pipe {
  #controller;
  #asked = false;
  #waiting = [];
  gone = false;

  constructor(length) {
    const source = new ReadableStream({
      start: (controller) => {
        this.#controller = controller;
      },
      pull: () => {
        this.#asked = true;
        this.#wake();
      },
      cancel: () => {
        this.gone = true;
        this.#wake();
      },
    }, { highWaterMark: 0 });
    const { readable, writable } = length === UNKNOWN_LENGTH ? new IdentityTransformStream() : new FixedLengthStream(length);
    this.readable = readable;
    // a pipe that breaks cancels its source, and breaks its reader's end
    source.pipeTo(writable).catch(() => {});
  }

  #wake() {
    const waiting = this.#waiting;
    this.#waiting = [];
    for (const resolve of waiting) resolve(this.gone ? 0 : 1);
  }

  send(bytes) {
    if (this.gone) return NONE;
    this.#asked = false;
    this.#controller.enqueue(bytes);
    return SENT;
  }

  ready(a) {
    if (this.gone || this.#asked) return this.gone ? 0 : 1;
    return new Promise((resolve) => {
      this.#waiting.push(resolve);
      a.cancel = () => {
        this.#waiting = this.#waiting.filter((r) => r !== resolve);
      };
    });
  }

  end(fault) {
    if (this.gone) return;
    this.gone = true;
    if (fault === null) this.#controller.close();
    else this.#controller.error(new Error(fault));
  }
}

/** All of a stream; what there is of one whose sender went away. */
async function gathered(stream) {
  const reader = stream.getReader();
  const pieces = [];
  let length = 0;
  try {
    for (let { done, value } = await reader.read(); !done; { done, value } = await reader.read()) {
      const piece = asBytes(value);
      pieces.push(piece);
      length += piece.length;
    }
  } catch (e) {
    if (said(e) !== ABORTED) throw e;
  }
  if (pieces.length === 1) return pieces[0];
  const all = new Uint8Array(length);
  let at = 0;
  for (const piece of pieces) {
    all.set(piece, at);
    at += piece.length;
  }
  return all;
}

/** These one after the other through a stream of exactly `length` bytes. */
function joined(parts, length) {
  const { readable, writable } = new FixedLengthStream(length);
  const pump = async () => {
    for (const part of parts) {
      if (part instanceof ReadableStream) {
        await part.pipeTo(writable, { preventClose: true });
        continue;
      }
      const writer = writable.getWriter();
      await writer.write(part);
      writer.releaseLock();
    }
    await writable.close();
  };
  // who reads it hears that it broke: its own read fails
  pump().catch((e) => writable.abort(e).catch(() => {}));
  return readable;
}

export const streamImports = (function (vm) {
  const { activations } = vm;
  const given = (make) => {
    try {
      return vm.handle(make());
    } catch (e) {
      activations.current.thrown = e;
      return 0;
    }
  };
  return {
    w_body: activations.begins("a body", FAILED, (a, on, how) => {
      const body = vm.valueOf(a, on);
      if (how >= UNREAD && (body.bodyUsed || body.body?.locked)) return USED;
      return how % UNREAD === AS_TEXT ? body.text() : body.arrayBuffer();
    }, (a, body, out, room) => vm.giveTo(a, typeof body === "string" ? body : new Uint8Array(body), out, room)),
    w_gather: activations.begins("a stream", FAILED, (a, on) => gathered(vm.valueOf(a, on)), (a, bytes, out, room) => vm.giveTo(a, bytes, out, room)),
    w_reader: (stream) => given(() => vm.value(stream).getReader()),
    w_read: activations.begins("a stream", FAILED, (a, id) => vm.valueOf(a, id).read(),
      (a, { done, value }, out, room) => (done ? NONE : vm.giveTo(a, asBytes(value), out, room)),
      (thrown) => (said(thrown) === ABORTED ? NONE : null)),
    w_pipe: (length) => given(() => new Pipe(length)),
    w_joined: (parts, length) => given(() => joined(vm.value(parts), length)),
    w_pipe_send: (pipe, ptr, len) => vm.value(pipe).send(vm.memory.bytes(ptr, len)),
    w_pipe_ready: activations.begins("a pipe", 0, (a, pipe) => vm.valueOf(a, pipe).ready(a)),
    w_pipe_end: (pipe, ptr, len, failed) => {
      vm.value(pipe).end(failed === 1 ? vm.text(ptr, len) : null);
      return SENT;
    },
  };
});
