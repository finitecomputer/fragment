// The crop: a box over the picture, dragged by its middle or a corner, or
// moved with the arrow keys (and sized with Shift).
import { cropAt, moved, resized, whole } from "./area.js";
import { el } from "./dom.js";

const KEY_STEP = 0.02;
const ARROWS = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
const CORNERS = [[false, false], [true, false], [false, true], [true, true]];

export class Crop {
  #img;
  #box;
  #ratio = null;
  #frame;

  // The box's element, `frame`, is laid over `img` by its caller.
  constructor(img) {
    this.#img = img;
    this.#box = cropAt(null, img.naturalWidth, img.naturalHeight);
    this.#frame = el("div.crop", { tabIndex: 0, role: "group", "aria-label": "Crop box: arrow keys move it, Shift and an arrow key resizes it", onkeydown: (e) => this.#key(e) });
    this.#dragged(this.#frame, (from, dx, dy) => moved(from, dx, dy, ...this.#whole));
    this.#frame.append(
      ...CORNERS.map(([right, bottom]) => {
        const corner = el("span.corner", { "data-right": right, "data-bottom": bottom });
        this.#dragged(corner, (from, dx, dy) => {
          const [x, y] = [from.x + (right ? from.width : 0) + dx, from.y + (bottom ? from.height : 0) + dy];
          return resized(from, { right, bottom }, x, y, this.#ratio, ...this.#whole);
        });
        return corner;
      }),
    );
    this.#place();
  }

  get frame() {
    return this.#frame;
  }

  get box() {
    return whole(this.#box, ...this.#whole);
  }

  // width over height, or null for any
  set ratio(ratio) {
    this.#ratio = ratio;
    this.#set(cropAt(ratio, ...this.#whole));
  }

  get #whole() {
    return [this.#img.naturalWidth, this.#img.naturalHeight];
  }

  #set(box) {
    this.#box = box;
    this.#place();
  }

  // in hundredths of the picture, so a resized page needs nothing
  #place() {
    const [width, height] = this.#whole;
    const of = (n, all) => `${(100 * n) / all}%`;
    Object.assign(this.#frame.style, { left: of(this.#box.x, width), top: of(this.#box.y, height), width: of(this.#box.width, width), height: of(this.#box.height, height) });
  }

  #dragged(node, next) {
    let from = null;
    node.onpointerdown = (e) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      node.setPointerCapture(e.pointerId);
      from = { box: this.#box, x: e.clientX, y: e.clientY };
    };
    node.onpointermove = (e) => {
      if (!from) return;
      const scale = this.#img.naturalWidth / this.#img.getBoundingClientRect().width;
      this.#set(next(from.box, (e.clientX - from.x) * scale, (e.clientY - from.y) * scale));
    };
    node.onpointerup = node.onpointercancel = () => (from = null);
  }

  #key(e) {
    const arrow = ARROWS[e.key];
    if (!arrow) return;
    e.preventDefault();
    const [width, height] = this.#whole;
    const [dx, dy] = [arrow[0] * width * KEY_STEP, arrow[1] * height * KEY_STEP];
    const b = this.#box;
    this.#set(e.shiftKey ? resized(b, { right: true, bottom: true }, b.x + b.width + dx, b.y + b.height + dy, this.#ratio, width, height) : moved(b, dx, dy, width, height));
  }
}
