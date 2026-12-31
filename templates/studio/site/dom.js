// Small things the page's parts share: elements, line icons, and how a
// picture, its time and its maker are said.

const SVG = "http://www.w3.org/2000/svg";
const ICONS = {
  change: "M4 20h4L19 9l-4-4L4 16v4M13.5 6.5l4 4",
  paint: "M20 4c-5 2-9 6-11 9l2 2c3-2 7-6 9-11M8 14c-3 0-3 3-5 5 3 1 7 0 7-3",
  crop: "M7 3v14h14M3 7h14v14",
  back: "M15 5l-7 7 7 7",
  undo: "M9 7L5 11l4 4M5 11h9a5 5 0 0 1 0 10h-3",
  download: "M12 4v11M7.5 11L12 15.5 16.5 11M5 20h14",
  words: "M5 7h14M5 12h14M5 17h8",
  remove: "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13",
  close: "M6 6l12 12M18 6L6 18",
  upload: "M12 16V5M7.5 9L12 4.5 16.5 9M5 20h14",
};

// `el("button.quiet", {title, onclick}, child, "text", …)`: a null child is
// left out.
export function el(what, facts = {}, ...children) {
  const [tag, ...classes] = what.split(".");
  const node = document.createElement(tag);
  if (classes.length) node.className = classes.join(" ");
  for (const [name, value] of Object.entries(facts)) {
    if (value === undefined || value === null) continue;
    if (name.includes("-") || name === "role") node.setAttribute(name, value);
    else node[name] = value;
  }
  node.append(...children.filter((c) => c !== null && c !== undefined));
  return node;
}

function svg(viewBox, tag, facts) {
  const root = document.createElementNS(SVG, "svg");
  root.setAttribute("viewBox", viewBox);
  root.setAttribute("aria-hidden", "true");
  const mark = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(facts)) mark.setAttribute(name, value);
  root.append(mark);
  return root;
}

export const icon = (name) => svg("0 0 24 24", "path", { d: ICONS[name] });

// A shape's own outline, as its button shows it.
export function outline(shape) {
  const [w, h] = shape.split(":").map(Number);
  const [wide, tall] = [(16 * w) / Math.max(w, h), (16 * h) / Math.max(w, h)];
  return svg("0 0 20 20", "rect", { x: (20 - wide) / 2, y: (20 - tall) / 2, width: wide, height: tall, rx: 2 });
}

export const SHAPES = { "1:1": "Square", "4:3": "Landscape", "3:4": "Portrait", "16:9": "Wide", "9:16": "Tall" };

// Where a picture's file is, at its own version: the same bytes forever.
export const source = (p) => `./__file?path=${encodeURIComponent(p.path)}&v=${p.v}`;

// A picture in words, for its alt text and its panel.
const KINDS = { create: "Drawn", edit: "Changed", part: "Part changed", erase: "Part erased", crop: "Cropped", upload: "Uploaded" };
export function said(p) {
  return p.prompt ? `${KINDS[p.kind]}: ${p.prompt}` : KINDS[p.kind];
}

// Why a picture was not made, in words for a person: the platform's own
// (no credit, a cap), never a model's raw answer.
export function whyNot(p) {
  if (p.why?.startsWith("the model answered ")) return "The model couldn't draw this. Try again, or in other words.";
  return p.why ?? "It never finished.";
}

const times = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
export function ago(at, now = Date.now()) {
  const minutes = Math.round((at - now) / 60_000);
  if (minutes > -1) return "just now";
  if (minutes > -60) return times.format(minutes, "minute");
  if (minutes > -60 * 24) return times.format(Math.round(minutes / 60), "hour");
  return times.format(Math.round(minutes / 60 / 24), "day");
}

// Who made a picture, by the name the platform shows this viewer; asked
// once an identity.
const names = new Map();
export function named(principal) {
  if (!names.has(principal)) {
    const asked = fetch(`./__people?id=${encodeURIComponent(principal)}`, { credentials: "same-origin" })
      .then((r) => (r.ok ? r.json() : {}))
      .then(({ profiles }) => profiles?.[principal]?.title ?? profiles?.[principal]?.name ?? profiles?.[principal]?.email ?? null)
      .catch(() => null);
    names.set(principal, asked);
  }
  return names.get(principal);
}
