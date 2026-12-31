// The gallery: every picture, the newest first, in rows of one height. A
// tile is drawn again only when its picture changed, so a gallery that
// grows never flickers.
import { album, lost } from "./album.js";
import { el, said, source, whyNot } from "./dom.js";

const tiles = new Map();

export const shapeOf = (p) => {
  if (p.width && p.height) return p.width / p.height;
  const [w, h] = (p.shape ?? "1:1").split(":").map(Number);
  return w / h;
};

// `acts`: what a tile's buttons do: {open, again, remove}, the last two
// null for someone who only looks.
export function drawGallery(list, acts) {
  const nodes = album.pictures.map((p) => {
    const now = JSON.stringify([p.status, p.v, lost(p)]);
    const kept = tiles.get(p.id);
    if (kept?.now === now) return kept.node;
    const node = tile(p, acts);
    tiles.set(p.id, { now, node });
    return node;
  });
  const shown = new Set(album.pictures.map((p) => p.id));
  for (const id of tiles.keys()) if (!shown.has(id)) tiles.delete(id);
  list.replaceChildren(...nodes);
}

function tile(p, acts) {
  const node = el("li.tile", { "data-id": p.id, "data-status": p.status });
  node.style.setProperty("--r", shapeOf(p));
  if (p.status === "ready") {
    const img = el("img", { src: source(p), alt: said(p), loading: "lazy", decoding: "async", draggable: false });
    node.append(el("button.open", { type: "button", onclick: () => acts.open(p.id) }, img));
    return node;
  }
  if (p.status === "failed" || lost(p)) {
    const buttons = acts.remove
      ? el("span.acts", {}, p.prompt || p.kind === "erase" ? el("button.quiet", { type: "button", onclick: () => acts.again(p) }, "Try again") : null, el("button.quiet", { type: "button", onclick: () => acts.remove(p) }, "Remove"))
      : null;
    node.append(el("div.note", {}, el("b", {}, "Not made"), el("span", {}, whyNot(p)), buttons));
    return node;
  }
  node.append(el("button.open.waiting", { type: "button", onclick: () => acts.open(p.id) }, el("b", {}, p.status === "blending" ? "Finishing" : "Drawing"), p.prompt ? el("span", {}, p.prompt) : null));
  return node;
}
