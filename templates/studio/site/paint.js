// The paint: a brush over the picture that says where to change it. What
// is painted is kept as strokes in the picture's own pixels, so it holds
// its place when the page is resized.
import { boxAround } from "./area.js";
import { brushed, paintedOut } from "./pixels.js";

// The brush, of the picture's longer side, at the slider's ends.
const BRUSH = { least: 0.015, most: 0.2 };
// Two points of a stroke nearer than this, on the screen, are one.
const NEAR_PX = 3;

export class Paint {
  #canvas;
  #img;
  #strokes = [];
  #size = 0.4;
  #drawing = null;
  #changed;

  // `canvas` lies over `img`, exactly; `changed()` is told of each stroke.
  constructor(canvas, img, changed) {
    this.#canvas = canvas;
    this.#img = img;
    this.#changed = changed;
    canvas.onpointerdown = (e) => this.#begin(e);
    canvas.onpointermove = (e) => this.#go(e);
    canvas.onpointerup = canvas.onpointercancel = () => this.#end();
    this.draw();
  }

  get empty() {
    return this.#strokes.length === 0;
  }

  // 0 to 1, the slider's place
  set brush(place) {
    this.#size = place;
  }

  undo() {
    this.#strokes = this.#strokes.slice(0, -1);
    this.draw();
    this.#changed();
  }

  // What the model needs to change the painted spot, or to erase it.
  async part() {
    const { naturalWidth: width, naturalHeight: height } = this.#img;
    const box = boxAround(this.#strokes, width, height);
    return { box, ...(await paintedOut(this.#img, box, this.#strokes)) };
  }

  draw() {
    const { width, height } = this.#canvas.getBoundingClientRect();
    if (!width || !height) return;
    const dense = Math.min(2, window.devicePixelRatio || 1);
    Object.assign(this.#canvas, { width: Math.round(width * dense), height: Math.round(height * dense) });
    const colour = getComputedStyle(this.#canvas).color;
    brushed(this.#canvas.getContext("2d"), this.#strokes, { x: 0, y: 0 }, this.#canvas.width / this.#img.naturalWidth, colour);
  }

  #at(e) {
    const seen = this.#canvas.getBoundingClientRect();
    const scale = this.#img.naturalWidth / seen.width;
    return [(e.clientX - seen.left) * scale, (e.clientY - seen.top) * scale];
  }

  #begin(e) {
    if (e.button !== 0) return;
    e.preventDefault();
    this.#canvas.setPointerCapture(e.pointerId);
    const long = Math.max(this.#img.naturalWidth, this.#img.naturalHeight);
    const size = long * (BRUSH.least + (BRUSH.most - BRUSH.least) * this.#size ** 2);
    this.#drawing = e.pointerId;
    this.#strokes = [...this.#strokes, { size, points: [this.#at(e)] }];
    this.draw();
  }

  #go(e) {
    if (this.#drawing !== e.pointerId) return;
    const stroke = this.#strokes.at(-1);
    const [x, y] = this.#at(e);
    const [px, py] = stroke.points.at(-1);
    const near = (NEAR_PX * this.#img.naturalWidth) / this.#canvas.getBoundingClientRect().width;
    if (Math.hypot(x - px, y - py) < near) return;
    this.#strokes = [...this.#strokes.slice(0, -1), { ...stroke, points: [...stroke.points, [x, y]] }];
    this.draw();
  }

  #end() {
    if (this.#drawing === null) return;
    this.#drawing = null;
    this.#changed();
  }
}

