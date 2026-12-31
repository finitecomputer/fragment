// A picture's pixels in this page: opened, cut, painted out and blended.
// All of it is the browser's canvas; nothing here asks a model.
import { SENT_PX, KEPT_PX, fitted } from "./area.js";

const QUALITY = 0.92;
// The colour a painted spot is filled with for the model, which app.mjs
// names to it ("the flat magenta area"): one no photograph holds flat.
const PAINTED_OUT = "#ff00ff";
// The mask's longest side: small, so that drawn at the part's own size its
// edge is soft by about a hundredth of it, and the seam does not show.
const MASK_PX = 96;
// How far past the paint the blend goes, of the part's longer side: the
// fill's own edge, which the model redraws, is left inside it.
const PAST_PAINT = 0.03;

function sheet(width, height) {
  const canvas = Object.assign(document.createElement("canvas"), { width, height });
  const ctx = canvas.getContext("2d");
  ctx.imageSmoothingQuality = "high";
  return { canvas, ctx };
}

// The picture at `url`, decoded.
export async function opened(url) {
  const img = new Image();
  img.src = url;
  try {
    await img.decode();
  } catch {
    throw new Error("This browser can't open that picture.");
  }
  return img;
}

function jpeg(canvas) {
  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => (blob ? resolve(new File([blob], "picture.jpg", { type: "image/jpeg" })) : reject(new Error("This picture is too large for this browser."))), "image/jpeg", QUALITY);
  });
}

// A file someone chose, as the studio keeps it: a JPEG no larger than
// KEPT_PX, made again from its pixels, so nothing else the file says (where
// it was taken, on what) goes with it.
export async function taken(file) {
  const url = URL.createObjectURL(file);
  try {
    const img = await opened(url);
    return await cut(img, { x: 0, y: 0, width: img.naturalWidth, height: img.naturalHeight }, KEPT_PX);
  } finally {
    URL.revokeObjectURL(url);
  }
}

// The part of `img` inside `box`, at most `most` pixels a side: {file,
// width, height}.
export async function cut(img, box, most = Infinity) {
  const size = fitted(box.width, box.height, most);
  const { canvas, ctx } = sheet(size.width, size.height);
  // what is see-through is white, as a JPEG has no other way to say it
  ctx.fillStyle = "#fff";
  ctx.fillRect(0, 0, size.width, size.height);
  ctx.drawImage(img, box.x, box.y, box.width, box.height, 0, 0, size.width, size.height);
  return { file: await jpeg(canvas), ...size };
}

// `strokes` (in the picture's pixels) drawn on `ctx`, whose sheet shows
// `box` of it at `scale`, each `grown` wider all round.
export function brushed(ctx, strokes, box, scale, colour, grown = 0) {
  ctx.strokeStyle = ctx.fillStyle = colour;
  ctx.lineCap = ctx.lineJoin = "round";
  for (const { size, points } of strokes) {
    const at = points.map(([x, y]) => [(x - box.x) * scale, (y - box.y) * scale]);
    const wide = (size + 2 * grown) * scale;
    ctx.beginPath();
    if (at.length === 1) {
      ctx.arc(at[0][0], at[0][1], wide / 2, 0, 2 * Math.PI);
      ctx.fill();
      continue;
    }
    ctx.lineWidth = wide;
    ctx.moveTo(...at[0]);
    for (const p of at.slice(1)) ctx.lineTo(...p);
    ctx.stroke();
  }
}

// What a model is sent of the spot `strokes` paint: `box` of `img`, small
// enough for it, the paint flat; and the mask its answer is blended by.
export async function paintedOut(img, box, strokes) {
  const size = fitted(box.width, box.height, SENT_PX);
  const { canvas, ctx } = sheet(size.width, size.height);
  ctx.drawImage(img, box.x, box.y, box.width, box.height, 0, 0, size.width, size.height);
  brushed(ctx, strokes, box, size.width / box.width, PAINTED_OUT);
  const small = fitted(box.width, box.height, MASK_PX);
  const mask = sheet(small.width, small.height);
  brushed(mask.ctx, strokes, box, small.width / box.width, "#000", Math.max(box.width, box.height) * PAST_PAINT);
  return { file: await jpeg(canvas), mask: mask.canvas.toDataURL("image/png") };
}

// `img` whole, with `patch` in place of the part it was drawn from, seen
// only where the mask is: {file, width, height}.
export async function blended(img, patch, { x, y, width, height, mask }) {
  if (!mask.startsWith("data:image/png;base64,")) throw new Error("That part has no mask.");
  const piece = sheet(width, height);
  piece.ctx.drawImage(await opened(mask), 0, 0, width, height);
  piece.ctx.globalCompositeOperation = "source-in";
  piece.ctx.drawImage(patch, 0, 0, width, height);
  const { canvas, ctx } = sheet(img.naturalWidth, img.naturalHeight);
  ctx.drawImage(img, 0, 0);
  ctx.drawImage(piece.canvas, x, y);
  return { file: await jpeg(canvas), width: canvas.width, height: canvas.height };
}
