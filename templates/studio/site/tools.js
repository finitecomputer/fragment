// The three ways to change a picture, each a small panel: `open(img, ask,
// words)` answers {node, over?, fit?}, `over` laid over the picture and
// `fit` run when it is resized; `words` are there to begin with. `ask(made)`
// sends the change: `made(id)` answers its {op, input}, given the
// picture's id.
import * as fragment from "./__fragment.js";
import { SHAPES, el, icon, outline } from "./dom.js";
import { Crop } from "./crop.js";
import { Paint } from "./paint.js";
import { cut } from "./pixels.js";

// A line of words with its button; `go(words)` on Enter or a click.
function asked(label, placeholder, verb, go, before = "") {
  const words = el("textarea", { rows: 2, maxLength: 1000, placeholder, "aria-label": label }, before);
  const button = el("button", {}, verb);
  const form = el("form.words", {}, words, button);
  form.onsubmit = (e) => {
    e.preventDefault();
    const said = words.value.trim();
    if (said) go(said);
    else words.focus();
  };
  words.onkeydown = (e) => {
    if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
    e.preventDefault();
    if (!button.disabled) form.requestSubmit();
  };
  return { form, button };
}

function change(img, ask) {
  const { form } = asked("What to change", "Make it dusk, with the lamps lit", "Change it", (prompt) => ask((id) => ({ op: "edit", input: { id, prompt } })));
  return { node: el("div", {}, el("p.hint", {}, "Say what to change. The whole picture is drawn again."), form) };
}

function paint(img, ask, words) {
  const over = el("canvas.paint", { "aria-label": "Paint over what to change" });
  // the canvas is drawn by hand, so its words go with the paint, not a key
  const send = (prompt) =>
    ask(async (id) => {
      const { box, file, mask } = await brush.part();
      const { sha256 } = await fragment.blob(file);
      return { op: "edit", input: { id, part: { sha256, ...box, mask }, ...(prompt ? { prompt } : {}) } };
    });
  const { form, button } = asked("What should be here", "What should be here?", "Change it", send, words);
  const erase = el("button.quiet", { type: "button", onclick: () => send(null) }, "Erase it");
  const undo = el("button.quiet.round", { type: "button", "aria-label": "Undo the last stroke", onclick: () => brush.undo() }, icon("undo"));
  const size = el("input", { type: "range", min: 0, max: 100, value: 40, "aria-label": "Brush size", oninput: () => (brush.brush = size.value / 100) });
  const changed = () => {
    for (const waits of [button, erase, undo]) waits.disabled = brush.empty;
  };
  const brush = new Paint(over, img, changed);
  changed();
  form.append(erase);
  const node = el("div", {}, el("p.hint", {}, "Paint over a spot. Only that spot changes."), el("div.brush", {}, el("span.dot.small"), size, el("span.dot"), undo), form);
  return { node, over, fit: () => brush.draw() };
}

function crop(img, ask) {
  const box = new Crop(img);
  const ratios = { Free: null, ...Object.fromEntries(Object.keys(SHAPES).map((s) => [s, s])) };
  const chips = Object.entries(ratios).map(([name, shape]) =>
    el("button.chip", { type: "button", role: "radio", "aria-checked": shape === null, "aria-label": shape ? `${SHAPES[shape]}, ${shape}` : "Any shape", title: shape ? SHAPES[shape] : "Any shape", onclick: (e) => {
      const [w, h] = (shape ?? "0:1").split(":").map(Number);
      box.ratio = w ? w / h : null;
      for (const chip of chips) chip.setAttribute("aria-checked", chip === e.currentTarget);
    } }, shape ? outline(shape) : name),
  );
  const keep = el("button", { type: "button", onclick: () => ask(async (id) => {
    const { file, width, height } = await cut(img, box.box);
    const { sha256 } = await fragment.blob(file);
    return { op: "add", input: { sha256, width, height, parent: id } };
  }) }, "Keep this crop");
  return { node: el("div", {}, el("div.chips", { role: "radiogroup", "aria-label": "Crop shape" }, ...chips), keep), over: box.frame };
}

export const TOOLS = {
  change: { title: "Change", open: change },
  paint: { title: "Paint", open: paint },
  crop: { title: "Crop", open: crop },
};
