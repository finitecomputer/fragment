// Blood's thread-locals. Its code finds them at one address, the window, so
// each activation's are put there while it runs, and kept here while it
// waits. build.py says where they are, by the linker's map.

const WORD = 4;

export class Locals {
  #memory;
  /** The window's first word, and how many it has. */
  #at;
  #count;
  #arena;
  /** The window itself: a view, which a memory that grew leaves empty. */
  #view = new Int32Array(0);
  /** Kept ones that nobody has any more, for the next. */
  #spare = [];

  constructor(memory, { image, size, at, arena }) {
    if (at % WORD !== 0 || size % WORD !== 0) throw new Error(`thread-locals of ${size} bytes at ${at}`);
    this.#memory = memory;
    this.#at = at / WORD;
    this.#count = size / WORD;
    this.#arena = arena < 0 ? -1 : arena / WORD;
    /** As the module has them, before anything ran. */
    this.fresh = new Int32Array(memory.bytes(image, size).buffer);
  }

  #window() {
    if (this.#view.length === 0 && this.#count > 0) {
      const words = this.#memory.numbers(this.#at * WORD, this.#count * WORD);
      this.#view = words.subarray(this.#at, this.#at + this.#count);
    }
    return this.#view;
  }

  /** What the window holds now, kept. */
  kept() {
    const kept = this.#spare.pop() ?? new Int32Array(this.#count);
    kept.set(this.#window());
    return kept;
  }

  /** Puts these in the window. */
  put(kept) {
    this.#window().set(kept);
  }

  /** Nobody needs these any more. */
  done(kept) {
    this.#spare.push(kept);
  }

  /** The arena that these are in, or without them the window; 0 for none. */
  arena(kept) {
    if (this.#arena < 0) return 0;
    return (kept ?? this.#window())[this.#arena] >>> 0;
  }
}
