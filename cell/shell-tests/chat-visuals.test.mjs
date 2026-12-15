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

test("a dashed orbit, labels, rounded corners and shorthand colors need no title", () => {
  const shapes = [
    { tag: "circle", cx: 40, cy: 40, r: 30, fill: "none", stroke: "#AbF", "stroke-dasharray": "0, 3.5 2 .5", "stroke-linecap": "round", "stroke-opacity": 1 },
    { tag: "rect", x: 0, y: 0, width: 30, height: 40, rx: 0, ry: 5, fill: "#000", opacity: 0, "fill-opacity": 0.5 },
    { tag: "text", x: 10, y: 30, text: "Sun", "font-weight": 700 },
  ];
  const block = visualBlock(fence("draw", { width: 80, height: 80, shapes }));
  assert.equal(block.spec.title, "Drawing");
  assert.equal(block.spec.shapes[0].stroke, "#AAbbFF");
  assert.equal(block.spec.shapes[1].fill, "#000000");
  assert.ok(block.source.includes("#AbF"), "Source keeps the original JSON");
  for (const weight of ["normal", "bold", "400", "500", 600, "700"]) assert.ok(draw({ ...shapes[2], "font-weight": weight }));
  const mixer = compose({ type: "blend", colors: ["#f00", "#00F"], mix: 50 });
  assert.deepEqual(mixer.spec.colors, ["#ff0000", "#0000FF"]);
  assert.equal(mixer.spec.title, "Color mixer");
  for (const title of ["", null, false, 1, {}]) assert.equal(compose({ ...blend, title }), null);
});

test("each presentation attribute rejects anything outside its own grammar", () => {
  const rect = { tag: "rect", x: 0, y: 0, width: 10, height: 10 };
  for (const key of ["opacity", "fill-opacity", "stroke-opacity"]) {
    for (const value of [-0.1, 1.1, null, true, "0.5", "url(#id)"]) assert.equal(draw({ ...rect, [key]: value }), null);
  }
  for (const value of ["", " ", "1,", ",1", "1,,2", "-1 2", "1\n2", "1\t2", "1px", "1;stroke:red", "url(https://x)", "1 2<script>", "9".repeat(400), [1, 2], 3]) {
    assert.equal(draw({ ...rect, "stroke-dasharray": value }), null);
  }
  assert.equal(draw({ ...rect, "stroke-dasharray": "9".repeat(32768) + ".." }), null);
  assert.ok(draw({ tag: "polyline", points: "-1,-.5 3,4" }));
  assert.equal(draw({ tag: "polyline", points: "--1,0 3,4" }), null);
  for (const attrs of [{ rx: -1 }, { ry: "0" }, { "font-weight": "bold" }, { "stroke-linecap": "url(#id)" }, { stroke: "#ggg" }, { fill: "#abcd" }]) assert.equal(draw({ ...rect, ...attrs }), null);
  for (const value of [true, [400], "bolder", 900, "url(#id)"]) assert.equal(draw({ tag: "text", x: 1, y: 1, text: "Sun", "font-weight": value }), null);
  assert.equal(draw({ tag: "ellipse", cx: 0, cy: 0, rx: 0, ry: 1 }), null);
});

test("one visual after prose or other code matches Markdown whitespace, never an example inside a fence", () => {
  const prefix = "Words\n```text\nother code\n```\n";
  const source = JSON.stringify(blend, null, "\t");
  const text = prefix + "  ``` compose  \n\n" + source + "\n\n  ````  \nMore";
  const block = visualBlock(text.replaceAll("\n", "\r\n"));
  assert.deepEqual(block.spec, blend);
  assert.equal(block.source, JSON.stringify(blend, null, 4));
  assert.equal(block.before, prefix);
  assert.deepEqual(visualBlock(text.split("\n  ````")[0], true), { before: prefix });
  for (const outer of ["````", "~~~"]) assert.equal(visualBlock(outer + "markdown\n" + text + "\n" + outer), null);
  assert.equal(visualBlock(fence("compose", blend) + "\n" + fence("compose", { ...blend, mix: 80 })).spec.mix, 50);
});
