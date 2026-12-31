// Where things are in a picture, with no page and no canvas: sizes, the
// box a painted spot is cut out by, and a crop's box as it is dragged.
// Tested in crates/templates/tests/studio_app.test.mjs.

// The longest side the model takes in of a picture; and an upload's here,
// a few megapixels: more is slower to load than it is worth on a screen.
export const SENT_PX = 511;
export const KEPT_PX = 2560;
// A crop's smallest side, in the picture's pixels.
export const CROP_MIN_PX = 32;

const clamp = (n, low, high) => Math.min(high, Math.max(low, n));

// The size that fits `width` × `height` inside `most` each way, never
// larger than it was.
export function fitted(width, height, most) {
  const scale = Math.min(1, most / Math.max(width, height));
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

// The box of a `width` × `height` picture that `strokes` (each {size,
// points}, in its pixels) are cut out by: the spot, with enough around it
// for the model to see what it belongs to, no longer than twice its other
// side, and whole pixels inside the picture. A small spot is given room,
// so its detail is drawn larger than it is shown.
export function boxAround(strokes, width, height) {
  const edge = { left: Infinity, top: Infinity, right: -Infinity, bottom: -Infinity };
  for (const { size, points } of strokes) {
    for (const [x, y] of points) {
      edge.left = Math.min(edge.left, x - size / 2);
      edge.top = Math.min(edge.top, y - size / 2);
      edge.right = Math.max(edge.right, x + size / 2);
      edge.bottom = Math.max(edge.bottom, y + size / 2);
    }
  }
  const spot = { left: clamp(edge.left, 0, width), top: clamp(edge.top, 0, height), right: clamp(edge.right, 0, width), bottom: clamp(edge.bottom, 0, height) };
  const [across, down] = [spot.right - spot.left, spot.bottom - spot.top];
  const around = Math.max(across, down) * 0.7;
  const least = Math.min(width, height) * 0.3;
  const wide = Math.max(across + around, least);
  const tall = Math.max(down + around, least);
  const side = (want, other, most) => Math.min(most, Math.ceil(Math.max(want, other / 2)));
  const box = { width: side(wide, tall, width), height: side(tall, wide, height) };
  const place = (from, to, size, most) => clamp(Math.round((from + to - size) / 2), 0, most - size);
  return { x: place(spot.left, spot.right, box.width, width), y: place(spot.top, spot.bottom, box.height, height), ...box };
}

// The largest box of `ratio` (width over height; null is the picture's
// own) in a `width` × `height` picture, in its middle.
export function cropAt(ratio, width, height) {
  const wide = ratio ? Math.min(width, height * ratio) : width;
  const tall = ratio ? wide / ratio : height;
  return { x: (width - wide) / 2, y: (height - tall) / 2, width: wide, height: tall };
}

// A crop's box moved by (dx, dy), kept inside the picture.
export function moved(box, dx, dy, width, height) {
  return { ...box, x: clamp(box.x + dx, 0, width - box.width), y: clamp(box.y + dy, 0, height - box.height) };
}

// A crop's box with the corner (`right`, `bottom`: which one) dragged to
// (x, y), the opposite one still, at `ratio` when it has one.
export function resized(box, { right, bottom }, x, y, ratio, width, height) {
  const still = { x: right ? box.x : box.x + box.width, y: bottom ? box.y : box.y + box.height };
  const room = { x: right ? width - still.x : still.x, y: bottom ? height - still.y : still.y };
  let wide = clamp(right ? x - still.x : still.x - x, CROP_MIN_PX, room.x);
  let tall = clamp(bottom ? y - still.y : still.y - y, CROP_MIN_PX, room.y);
  if (ratio) {
    wide = Math.min(Math.max(wide, tall * ratio), room.x, room.y * ratio);
    tall = wide / ratio;
  }
  return { x: right ? still.x : still.x - wide, y: bottom ? still.y : still.y - tall, width: wide, height: tall };
}

// A crop's box in whole pixels, inside the picture.
export function whole(box, width, height) {
  const x = clamp(Math.round(box.x), 0, width - 1);
  const y = clamp(Math.round(box.y), 0, height - 1);
  return { x, y, width: clamp(Math.round(box.width), 1, width - x), height: clamp(Math.round(box.height), 1, height - y) };
}
