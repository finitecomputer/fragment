// Chat only: a whole, known fence may replace its Markdown. Every other
// source remains code, including an interrupted turn and a malformed shape.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createVisual, visualBlock, visualReply, refinement } from "../../templates/chat/site/visuals.js";

const fence = (kind, value) => "Before\n```" + kind + "\n" + JSON.stringify(value) + "\n```\nAfter";
const compose = (spec) => visualBlock(fence("compose", spec));
const draw = (...shapes) => visualBlock(fence("draw", { title: "Orbit", width: 400, height: 200, shapes }));
const blend = { type: "blend", title: "Paint", colors: ["#FF0000", "#0000ff"], mix: 50 };

test("bars and lines keep real numbers and labels, including zero and negative values", () => {
  for (const type of ["bars", "line"]) {
    const spec = { type, title: "Changes", data: [["Mon", 0], ["Tue", -3]] };
    assert.deepEqual(compose(spec).spec, spec);
    for (const data of [[], [["one", "1"]], [["", 2]], [[null, 3]], [1, 2]]) assert.equal(compose({ ...spec, data }), null);
  }
  assert.equal(compose({ type: "line", title: "One", data: [["one", 2]] }), null);
});

test("a mixer is complete, refinement includes only changed values", () => {
  assert.deepEqual(compose(blend).spec, blend);
  for (const mix of [null, -1, 101, 0.4, "50"]) assert.equal(compose({ ...blend, mix }), null);
  assert.equal(compose({ ...blend, colors: ["red", "#0000ff"] }), null);
  assert.equal(compose({ ...blend, patch: {} }), null);
  assert.equal(refinement(blend, null), "Update this visual to ");
  assert.equal(refinement(blend, { colors: ["#ff0000", "#abcdef"], mix: 20 }), "Using color 2 = #abcdef, mix = 20%, update this visual to ");
});

test("flat SVG allows only geometry, plain labels and local paints", () => {
  const rect = { tag: "rect", x: 0, y: 0, width: 80, height: 30, rx: 5, fill: "#cceeff" };
  assert.ok(draw(rect, { tag: "circle", cx: 70, cy: 40, r: 10 }, { tag: "ellipse", cx: 50, cy: 40, rx: 20, ry: 15 },
    { tag: "line", x1: 20, y1: 20, x2: 60, y2: 40, stroke: "currentColor" },
    { tag: "polyline", points: "10,10 20,20" }, { tag: "polygon", points: "0,0 10,10 0,20" },
    { tag: "text", x: 50, y: 25, text: "Earth", "text-anchor": "middle", "font-size": 15 }));
  for (const tag of ["script", "image", "use", "a", "foreignObject", "style", "animate", "__proto__", "constructor"]) assert.equal(draw({ tag }), null);
  for (const key of ["onload", "onClick", "href", "xlink:href", "style", "filter", "constructor", "text"]) assert.equal(draw(rect, { ...rect, [key]: "x" }), null);
  for (const fill of ["url(#a)", "URL(https://example.invalid)", "javascript:alert(1)", ["#ffeecc"], "var(--color)"]) assert.equal(draw({ ...rect, fill }), null);
  assert.equal(draw({ ...rect, width: -1 }), null);
  assert.equal(draw({ tag: "polygon", points: "1,2 3,4" }), null);
  assert.equal(draw(), null);
});

test("drafts show progress, invalid or unfinished final replies stay Markdown", () => {
  const text = fence("compose", blend);
  assert.equal(visualBlock(text).before, "Before\n");
  const partial = text.split("\n```\n")[0];
  assert.deepEqual(visualBlock(partial, true), { before: "Before\n" });
  for (const bad of [partial, text.replace("50", "NaN"), fence("html", blend), fence("compose", null), "```markdown\n" + text, "normal words"]) assert.equal(visualBlock(bad), null);
});

test("only persisted replies can activate controls and a non-idle end restores Markdown", () => {
  assert.equal(visualReply({}, null), false);
  assert.equal(visualReply({ code: true }, {}), false);
  assert.equal(visualReply({ interim: true }, {}), false);
  assert.equal(visualReply({}, {}), true);
  assert.equal(visualReply({}, { end: { outcome: "idle" } }), true);
  for (const outcome of ["stopped", "error", "interrupted"]) assert.equal(visualReply({}, { end: { outcome } }), false);
});

test("the sandbox gets data and live themes only over its port, disposal restores the source", async (t) => {
  const { once } = await import("node:events");
  let channel;
  const node = (tag) => ({
    tag, children: [], setAttribute(k, v) { this[k] = v; },
    append(...children) { this.children.push(...children); },
    classList: { add() {} }, remove() { this.removed = true; },
    contentWindow: { postMessage(data, origin, [port]) { assert.equal(data, null); channel = port; } },
  });
  globalThis.document = { createElement: node, documentElement: { dataset: { theme: "light" } } };
  t.after(() => { channel?.close(); delete globalThis.document; });
  const fallback = node("pre");
  const view = createVisual(compose(blend), fallback, null);
  const frame = view.panel.children.find((el) => el.tag === "iframe");
  assert.equal(frame.sandbox, "allow-scripts");
  assert.equal(frame.referrerPolicy, "no-referrer");
  frame.onload();
  assert.deepEqual(await once(channel, "message"), [{ spec: blend, theme: "light" }]);
  view.theme("dark");
  assert.deepEqual(await once(channel, "message"), [{ theme: "dark" }]);
  const ready = new Promise((resolve) => { view.panel.classList.add = resolve; });
  channel.postMessage({ height: 170 });
  assert.equal(await ready, "ready");
  assert.equal(frame.height, "170");
  assert.equal(fallback.hidden, true);
  view.dispose();
  assert.equal(frame.onload, null);
  assert.equal(view.panel.removed, true);
  assert.equal(fallback.hidden, false);
});
