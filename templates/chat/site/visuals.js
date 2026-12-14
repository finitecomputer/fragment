// One self-contained JSON object per reply. The chat's ordinary Markdown
// stays in place unless the fence closes, the data validates and the frame
// reports a rendered height. Nothing in a reply is a document or program.
const label = (v) => typeof v === "string" && !!v.trim();
const color = (v) => typeof v === "string" && /^#(?:[0-9a-f]{3}){1,2}$/i.test(v);
const fullColor = (v) => color(v) && v.length === 4 ? "#" + [...v.slice(1)].map((c) => c + c).join("") : v;
const number = (v) => Number.isFinite(v) && Number.isFinite(Math.fround(v));
const positive = (v) => number(v) && Math.fround(v) > 0;
const only = (o, keys) => Object.keys(o).every((k) => keys.includes(k));

function chart(s) {
  if (s.type === "blend") {
    return only(s, ["title", "type", "colors", "mix"]) && Array.isArray(s.colors) && s.colors.length === 2 && s.colors.every(color)
      && Number.isInteger(s.mix) && s.mix >= 0 && s.mix <= 100;
  }
  if (!["bars", "line"].includes(s.type) || !only(s, ["title", "type", "data"]) || !Array.isArray(s.data)
    || s.data.length < (s.type === "line" ? 2 : 1)
    || !s.data.every((row) => Array.isArray(row) && row.length === 2 && label(row[0]) && number(row[1]))) return false;
  const values = s.data.map(([, v]) => v);
  return Number.isFinite(Math.max(0, ...values) - Math.min(0, ...values));
}

// Flat shapes, in paint order. No markup, nested trees, references or CSS.
// Values are checked by attribute as well as by name: even paint can be a URL.
const paint = (v) => color(v) || v === "none" || v === "currentColor";
const opacity = (v) => number(v) && v >= 0 && v <= 1;
const radius = (v) => number(v) && v >= 0;
const decimal = (x) => /^(?:\d+(?:\.\d*)?|\.\d+)$/.test(x) && number(Number(x));
const dashes = (v) => typeof v === "string" && /^[0-9., ]+$/.test(v)
  && v.split(",").every((part) => part.trim().split(/ +/).every(decimal));
const ink = {
  fill: paint, stroke: paint, "stroke-width": positive,
  opacity, "fill-opacity": opacity, "stroke-opacity": opacity,
  "stroke-dasharray": dashes, "stroke-linecap": (v) => ["butt", "round", "square"].includes(v),
};
const points = (v, min) => {
  if (!label(v)) return false;
  const coords = v.trim().split(/[ ,]+/);
  return coords.length >= min * 2 && coords.length % 2 === 0 && coords.every((x) => decimal(x.replace(/^-/, "")));
};
const geometry = {
  rect: { x: number, y: number, width: positive, height: positive },
  circle: { cx: number, cy: number, r: positive },
  ellipse: { cx: number, cy: number, rx: positive, ry: positive },
  line: { x1: number, y1: number, x2: number, y2: number },
  polyline: { points: (v) => points(v, 2) },
  polygon: { points: (v) => points(v, 3) },
  text: { x: number, y: number, text: label },
};
function shape(o) {
  if (!o || typeof o.tag !== "string" || !Object.hasOwn(geometry, o.tag)) return false;
  const required = geometry[o.tag];
  const allowed = { ...required, ...ink };
  if (o.tag === "text") {
    allowed["font-size"] = positive;
    allowed["font-weight"] = (v) => ["normal", "bold", "400", "500", "600", "700", 400, 500, 600, 700].includes(v);
    allowed["text-anchor"] = (v) => ["start", "middle", "end"].includes(v);
  }
  if (o.tag === "rect") allowed.rx = allowed.ry = radius;
  return Object.keys(required).every((k) => Object.hasOwn(o, k))
    && Object.entries(o).every(([k, v]) => k === "tag" || (Object.hasOwn(allowed, k) && allowed[k](v)));
}

// A persisted reply can precede turn.end. Any non-idle end restores
// ordinary Markdown, even if the interrupted text happened to parse.
export function visualReply(message, turn) {
  return !!turn && !message.code && !message.interim && (!turn.end || turn.end.outcome === "idle");
}

// Follow the Markdown renderer's fence boundaries and tab expansion. Skip
// other code blocks whole, so a nested example never becomes a live visual.
export function visualBlock(text, drafting = false) {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  for (let i = 0; i < lines.length; i++) {
    const open = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(lines[i]);
    if (!open) continue;
    const start = i;
    const kind = open[2].trim();
    const visual = open[1][0] === "`" && (kind === "compose" || kind === "draw");
    while (++i < lines.length) {
      const close = /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(lines[i]);
      if (close && close[1].startsWith(open[1])) break;
    }
    if (!visual) continue;
    const before = lines.slice(0, start).join("\n") + (start ? "\n" : "");
    if (i === lines.length) return drafting ? { before } : null;
    const source = lines.slice(start + 1, i).join("\n").replace(/^\t+/gm, (tabs) => "    ".repeat(tabs.length)).trim();
    let spec;
    try { spec = JSON.parse(source); } catch { return null; }
    if (!spec || typeof spec !== "object" || Array.isArray(spec)) return null;
    if (!Object.hasOwn(spec, "title")) spec.title = kind === "draw" ? "Drawing" : spec.type === "blend" ? "Color mixer" : "Chart";
    if (!label(spec.title)) return null;
    if (kind === "compose") {
      if (!chart(spec)) return null;
      if (spec.colors) spec.colors = spec.colors.map(fullColor);
    } else {
      if (!only(spec, ["title", "width", "height", "shapes"]) || !positive(spec.width) || !positive(spec.height)
        || !Array.isArray(spec.shapes) || !spec.shapes.length || !spec.shapes.every(shape)) return null;
      for (const item of spec.shapes) {
        if (item.fill) item.fill = fullColor(item.fill);
        if (item.stroke) item.stroke = fullColor(item.stroke);
      }
    }
    return { before, kind, source, spec };
  }
  return null;
}

// Self-contained trusted code, serialized by the chat. Only the private
// port carries data. The initial transfer must come from the embedding chat.
function bootstrap() {
  function start(event) {
    if (event.source !== parent || !event.ports[0]) return;
    removeEventListener("message", start);
    const port = event.ports[0];
    const root = document.body;
    function add(parent, tag, text) {
      const el = document.createElement(tag);
      if (text !== undefined) el.textContent = text;
      parent.append(el);
      return el;
    }
    function svg(parent, tag, attrs) {
      const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
      for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
      parent.append(el);
      return el;
    }
    function drawing(s) {
      const canvas = svg(root, "svg", { viewBox: `0 0 ${s.width} ${s.height}`, role: "img", "aria-label": s.title });
      for (const { tag, text, ...attrs } of s.shapes) {
        if (tag === "line" || tag === "polyline") {
          attrs.stroke ??= "currentColor";
          attrs.fill ??= "none";
        }
        const el = svg(canvas, tag, attrs);
        if (text !== undefined) el.textContent = text;
      }
    }
    function chart(s) {
      const values = s.data.map(([, v]) => v);
      const low = Math.min(0, ...values), high = Math.max(0, ...values);
      const fraction = (v) => (v - low) / (high - low || 1);
      if (s.type === "line") {
        const plot = svg(root, "svg", { viewBox: "0 0 480 150", "aria-hidden": true });
        const y = (v) => 140 - fraction(v) * 130;
        const coords = values.map((v, i) => [10 + i * 460 / (values.length - 1), y(v)]);
        svg(plot, "line", { x1: 10, x2: 470, y1: y(0), y2: y(0), stroke: "currentColor", opacity: .3 });
        svg(plot, "polyline", { points: coords.join(" "), stroke: "var(--accent)", "stroke-width": 3, fill: "none" });
        for (const [cx, cy] of coords) svg(plot, "circle", { cx, cy, r: 4, fill: "var(--accent)" });
      }
      const rows = add(root, "div");
      rows.className = s.type;
      for (const [name, v] of s.data) {
        add(rows, "span", name);
        if (s.type === "bars") {
          const bar = add(add(rows, "div"), "i");
          bar.style.marginLeft = Math.min(fraction(0), fraction(v)) * 100 + "%";
          bar.style.width = Math.abs(fraction(v) - fraction(0)) * 100 + "%";
        }
        add(rows, "b", v);
      }
    }
    function blend(s) {
      const swatch = add(root, "output");
      const controls = add(root, "div");
      controls.className = "blend";
      function input(type, name, value) {
        const el = add(controls, "input");
        el.type = type;
        el.setAttribute("aria-label", name);
        el.value = value;
        el.oninput = update;
        return el;
      }
      const a = input("color", "First color", s.colors[0]);
      const mix = input("range", "Percent of second color", s.mix);
      const b = input("color", "Second color", s.colors[1]);
      function update() {
        const channel = (el, i) => parseInt(el.value.slice(i, i + 2), 16);
        const percent = mix.valueAsNumber;
        const rgb = [1, 3, 5].map((i) => Math.round((channel(a, i) * (100 - percent) + channel(b, i) * percent) / 100));
        const hex = "#" + rgb.map((v) => v.toString(16).padStart(2, "0")).join("");
        swatch.style.backgroundColor = hex;
        swatch.style.color = rgb[0] * .299 + rgb[1] * .587 + rgb[2] * .114 > 145 ? "#111" : "#fff";
        swatch.textContent = hex.toUpperCase() + " · " + percent + "%";
        port.postMessage({ colors: [a.value, b.value], mix: percent });
      }
      update();
    }
    port.onmessage = ({ data }) => {
      if (data.theme) document.documentElement.dataset.theme = data.theme;
      if (!data.spec) return;
      const s = data.spec;
      root.replaceChildren();
      if (s.shapes) drawing(s);
      else if (s.type === "blend") blend(s);
      else chart(s);
      // A hidden cross-origin frame can defer ResizeObserver until shown.
      reportHeight();
    };
    addEventListener("keydown", (e) => { if (e.key === "Escape") port.postMessage({ escape: true }); });
    function reportHeight() {
      if (root.childElementCount) port.postMessage({ height: Math.ceil(root.getBoundingClientRect().height) });
    }
    new ResizeObserver(reportHeight).observe(root);
  }
  addEventListener("message", start);
}

const css = `
  :root { color-scheme:light; color:#222; --accent:#315fbd; }
  :root[data-theme=dark] { color-scheme:dark; color:#ececec; --accent:#8ab4ff; }
  body { margin:0; padding:12px 16px; font:14px/1.5 system-ui; overflow-wrap:anywhere; font-variant-numeric:tabular-nums; }
  svg { display:block; width:100%; fill:currentColor; }
  .bars, .line { display:grid; grid-template-columns: minmax(0,1fr) minmax(0,auto); align-items:center; gap:10px 14px; }
  .bars { grid-template-columns: minmax(0,1fr) 52% minmax(0,auto); }
  b { text-align:right; }
  .bars div { background:color-mix(in srgb,currentColor 7%,transparent); border-radius:4px; }
  i { display:block; height:14px; border-radius:4px; background:var(--accent); }
  output { display:grid; place-items:center; height:clamp(108px,26vw,200px); border-radius:10px; font:bold 18px system-ui; }
  .blend { display:flex; gap:14px; margin-top:12px; align-items:center; }
  input { cursor:pointer; margin:0; height:40px; accent-color:var(--accent); }
  input[type=range] { flex:1; min-width:0; }
  input[type=color] { border:none; background:none; padding:0; width:44px; }
`;

export function refinement(spec, changed) {
  if (spec.type !== "blend" || !changed) return "Update this visual to ";
  const fields = [];
  changed.colors.forEach((v, i) => {
    if (v !== spec.colors[i].toLowerCase()) fields.push(`color ${i + 1} = ${v}`);
  });
  if (changed.mix !== spec.mix) fields.push(`mix = ${changed.mix}%`);
  return fields.length ? `Using ${fields.join(", ")}, update this visual to ` : "Update this visual to ";
}

export function createVisual({ spec, source }, fallback, refine) {
  const panel = document.createElement("dialog");
  panel.className = "visual";
  panel.setAttribute("aria-label", spec.title);
  const title = document.createElement("strong");
  title.textContent = spec.title;
  const frame = document.createElement("iframe");
  frame.title = spec.title;
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  const nonce = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16))));
  const policy = `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'nonce-${nonce}'; connect-src 'none'; img-src 'none'; font-src 'none'; form-action 'none'; base-uri 'none'; frame-src 'none'`;
  frame.srcdoc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}"><style nonce="${nonce}">${css}</style><body><script nonce="${nonce}">(${bootstrap})();</script>`;
  const code = document.createElement("pre");
  code.textContent = source;
  code.hidden = true;
  const tools = document.createElement("div");
  panel.append(title, frame, code, tools);
  let port, changed;
  function button(text, click) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = text;
    b.onclick = click;
    tools.append(b);
    return b;
  }
  const toggle = button("Source", () => {
    frame.hidden = !frame.hidden;
    code.hidden = !frame.hidden;
    toggle.textContent = frame.hidden ? "Preview" : "Source";
  });
  const expand = button("Expand", () => {
    if (panel.open) collapse();
    else {
      panel.showModal();
      expand.textContent = "Collapse";
    }
  });
  function collapse() {
    if (panel.open) panel.close();
    expand.textContent = "Expand";
  }
  panel.oncancel = collapse;
  if (spec.type === "blend") button("Reset", () => {
    changed = null;
    port?.postMessage({ spec });
  });
  if (refine) button("Refine", () => {
    collapse();
    refine(refinement(spec, changed));
  });

  // A timeline insert can move (and thus reload) this frame. Reconnect
  // on load and restore its controls, without ever writing them to chat.
  frame.onload = () => {
    if (!frame.contentWindow) return;
    port?.close();
    const channel = new MessageChannel();
    port = channel.port1;
    port.onmessage = ({ data }) => {
      if (data.escape) collapse();
      if (data.colors) changed = data;
      if (Number.isFinite(data.height) && data.height > 0) {
        frame.height = String(data.height);
        fallback.hidden = true;
        panel.classList.add("ready");
      }
    };
    const mode = document.documentElement.dataset.theme || (typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    frame.contentWindow.postMessage(null, "*", [channel.port2]);
    port.postMessage({ spec: changed ? { ...spec, colors: changed.colors, mix: changed.mix } : spec, theme: mode });
  };
  return {
    panel,
    theme(mode) { port?.postMessage({ theme: mode }); },
    dispose() {
      frame.onload = null;
      port?.close();
      panel.remove();
      fallback.hidden = false;
    },
  };
}
