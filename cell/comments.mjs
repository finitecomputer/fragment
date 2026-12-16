// The comment picker (docs/api.md, Comments; FIN-205): the one script the
// platform adds to an app's pages (core site.rs `inject_comments`), from
// the fragment's own origin. Asleep until the shell, the platform's page
// framing it (`data-platform`, its origin), wakes it over the frame
// messages (cell/shell/frame-messages.js): then it lights the element under
// the pointer, and a click on one sends the shell what it is (its
// selector, tag, text, a start of its HTML, its size, the page's path and
// width) instead of acting on the page. It also draws the app's comments'
// numbered pins on the elements they point at, and says which it could not
// find. It takes messages only from its parent at the platform's origin,
// and sends only to it; outside a frame, or named no platform, it does
// nothing. What it describes is a hint for whoever acts on a comment: the
// page's own code could change it.
//
// Its marks live in a shadow root of their own, over the page, so the
// page's styles never reach them and theirs never reach the page.

// The bounds a target's fields are cut to: fragment_proto's limits
// (`COMMENT_*_MAX_CHARS`), which the cell checks again.
const SELECTOR_MAX = 300;
const TEXT_MAX = 200;
const HTML_MAX = 600;
const PATH_MAX = 300;
// an element's kind, by its tag, as the shell names it (`elementWords`)
const NAMED = { a: "Link", button: "Button", img: "Image", input: "Field", textarea: "Field", select: "Menu", h1: "Heading", h2: "Heading", h3: "Heading", h4: "Heading", p: "Text", li: "List item", ul: "List", ol: "List", table: "Table", nav: "Navigation", header: "Header", footer: "Footer", form: "Form", label: "Label", svg: "Graphic", canvas: "Canvas", video: "Video" };
// how often the pins follow a page that moves under them
const PIN_EVERY_MS = 400;

const tag = document.querySelector("script[data-fragment-comments]");
const platform = tag?.dataset.platform;
if (window.parent !== window && platform) start(platform);

function start(platform) {
  let picking = false;
  // a box of the shell's is open over the page: presses close it alone
  let quiet = false;
  let pins = [];
  // a new comment's spot while the shell's box for it is open
  let draft = null;
  let host = null;
  let root = null;
  let lit = null;
  let named = null;
  let litFor = null;
  let missing = "";
  // the pin under the pointer, said to the shell for its peek
  let peeked = null;
  const tell = (message) => window.parent.postMessage(message, platform);

  function marks() {
    if (host) return root;
    host = document.createElement("fragment-comments");
    host.style.cssText = "position:fixed;inset:0;z-index:2147483647;pointer-events:none;display:block";
    root = host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = `
      /* the element under the pointer, or the area being drawn: an inner
         glow over the whole of it that pulses, moved at once, no easing */
      .lit, .area { position: fixed; box-sizing: border-box; overflow: hidden; border-radius: 6px; pointer-events: none;
        background: rgba(245, 158, 11, .06); box-shadow: inset 0 0 0 1px rgba(245, 158, 11, .55), inset 0 0 14px 2px rgba(245, 158, 11, .4);
        animation: pulse 1.8s ease-in-out infinite; }
      .area { border: 2px dashed rgba(245, 158, 11, .95); border-radius: 4px; }
      /* what the lit element is, by the pointer, over the pins */
      .name { position: fixed; z-index: 1; max-width: 260px; overflow: hidden; padding: 2px 8px; border-radius: 999px; pointer-events: none;
        background: #1a1a1a; color: #fff; box-shadow: 0 2px 6px rgba(0,0,0,.25); font: 500 11px/16px ui-sans-serif, system-ui, sans-serif;
        text-overflow: ellipsis; white-space: nowrap; }
      @keyframes pulse {
        0%, 100% { box-shadow: inset 0 0 0 1px rgba(245, 158, 11, .5), inset 0 0 10px 1px rgba(245, 158, 11, .3); }
        50% { box-shadow: inset 0 0 0 1px rgba(245, 158, 11, .8), inset 0 0 24px 6px rgba(251, 191, 36, .55); }
      }
      /* a deleted comment's pin going up in smoke (\`puff\`) */
      .smoke { position: fixed; width: 0; height: 0; pointer-events: none; }
      .smoke span { position: absolute; left: -9px; top: -9px; width: 18px; height: 18px; border-radius: 50%;
        background: radial-gradient(circle, rgba(170, 165, 155, .75), rgba(170, 165, 155, 0) 70%); animation: smoke 650ms ease-out forwards; }
      @keyframes smoke { from { transform: translate(0, 0) scale(.4); opacity: .95; } to { transform: translate(var(--dx), var(--dy)) scale(var(--s)); opacity: 0; } }
      .pin.gone { animation: gone 260ms ease-in forwards; }
      @keyframes gone { to { transform: scale(.3); opacity: 0; filter: blur(3px); } }
      /* an area comment's, while comment mode is on: drawn faintly where it is */
      .kept { position: fixed; box-sizing: border-box; border: 1.5px dashed rgba(245, 158, 11, .8); border-radius: 4px; background: rgba(245, 158, 11, .06); pointer-events: none; }
      .kept.resolved { border-color: rgba(120, 120, 120, .5); background: none; }
      @media (prefers-reduced-motion: reduce) { .lit, .area, .smoke span { animation: none; } .smoke { display: none; } .pin.gone { animation: none; opacity: 0; } }
      /* a map's pin: a round head, its point at the spot (its box's 12, 29:
         the head's centre, and the half diagonal, 17, below it) */
      .pin { position: fixed; width: 24px; height: 24px; margin: -29px 0 0 -12px; padding: 0; border: 0; background: none; cursor: pointer; pointer-events: auto;
        transform-origin: 12px 29px; transition: transform 120ms ease-out; filter: drop-shadow(0 2px 3px rgba(0,0,0,.35)); }
      .pin .head { position: absolute; inset: 0; box-sizing: border-box; display: grid; place-items: center; border: 2px solid #fff; border-radius: 50% 50% 50% 0;
        background: #f59e0b; transform: rotate(-45deg); }
      .pin .n { transform: rotate(45deg); color: #1a1a1a; font: 600 12px/1 ui-sans-serif, system-ui, sans-serif; }
      .pin:hover { transform: scale(1.12); }
      .pin.resolved .head { background: #d6d3cb; }
      .pin.draft { pointer-events: none; }
      .pin.resolved .n { color: #555; }
      .pin:focus-visible { outline: none; }
      .pin:focus-visible .head { outline: 2px solid #2563eb; outline-offset: 2px; }
      @media (prefers-reduced-motion: reduce) { .pin { transition: none; } }
    `;
    root.append(style);
    document.documentElement.append(host);
    return root;
  }

  const ours = (el) => el === host || host?.contains(el);

  // An element's box on screen: the page itself (html) as large as the
  // page is and the window shows, though its content ends sooner
  function boxOf(el) {
    const r = el.getBoundingClientRect();
    if (el !== document.documentElement) return r;
    const width = Math.max(r.width, window.innerWidth);
    const height = Math.max(r.height, document.documentElement.scrollHeight, window.innerHeight);
    return { left: r.left, top: r.top, width, height, right: r.left + width, bottom: r.top + height };
  }

  // A selector that finds `el`: its id when that is the page's only one,
  // else the path down from the nearest such id (or the body) by each
  // step's tag and place among its kind.
  function selectorOf(el) {
    if (el === document.documentElement) return "html";
    const parts = [];
    for (let cur = el; cur && cur.nodeType === 1 && cur !== document.documentElement; cur = cur.parentElement) {
      if (cur.id && document.querySelectorAll(`#${CSS.escape(cur.id)}`).length === 1) {
        parts.unshift(`#${CSS.escape(cur.id)}`);
        break;
      }
      let part = cur.localName;
      const parent = cur.parentElement;
      if (parent) {
        const same = [...parent.children].filter((c) => c.localName === cur.localName);
        if (same.length > 1) part += `:nth-of-type(${same.indexOf(cur) + 1})`;
      }
      parts.unshift(part);
      if (cur === document.body) break;
    }
    const whole = parts.join(" > ");
    // a path too long keeps its end, which names the element
    return whole.length <= SELECTOR_MAX ? whole : parts.slice(-6).join(" > ").slice(-SELECTOR_MAX);
  }

  const cut = (s, max) => (s.length <= max ? s : `${s.slice(0, max - 1)}…`);

  // what it says: its own words, else what names it (a field's label or
  // placeholder, an image's alt)
  function wordsOf(el) {
    const own = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    if (own) return own;
    const named = el.getAttribute("aria-label") || el.getAttribute("placeholder") || el.getAttribute("alt") || el.getAttribute("title") || (el.labels?.[0]?.innerText ?? "") || (typeof el.value === "string" && el.type !== "password" ? el.value : "");
    return named.replace(/\s+/g, " ").trim();
  }

  // an element as a person reads it, as the shell's box names it
  // (cell/shell/comments.js `elementWords`): its kind, its first words
  function nameOf(el) {
    if (el === document.body) return "The page";
    const kind = NAMED[el.localName] ?? "Element";
    const words = wordsOf(el);
    return words ? `${kind} “${words.slice(0, 40)}${words.length > 40 ? "…" : ""}”` : kind;
  }

  // where in `r` the point `x`, `y` is, in thousandths of its size
  const within = (v, start, size) => (size > 0 ? Math.min(1000, Math.max(0, Math.round(((v - start) / size) * 1000))) : 0);

  // the start of its markup, as text: its tag, its attributes, then the
  // start of its words (read from the DOM: no markup is made of it)
  function startOf(el) {
    const attrs = [...el.attributes].map((a) => ` ${a.name}="${a.value.replace(/"/g, "&quot;")}"`).join("");
    const words = (el.textContent || "").replace(/\s+/g, " ").trim();
    return `<${el.localName}${attrs}>${words}`.replace(/\s+/g, " ");
  }

  function targetOf(el, x, y) {
    const r = boxOf(el);
    return {
      atX: within(x, r.left, r.width),
      atY: within(y, r.top, r.height),
      path: cut(location.pathname || "/", PATH_MAX),
      selector: selectorOf(el),
      tag: el.localName,
      text: cut(wordsOf(el), TEXT_MAX),
      html: cut(startOf(el), HTML_MAX),
      width: Math.round(r.width),
      height: Math.round(r.height),
      viewport: Math.max(1, Math.round(window.innerWidth)),
    };
  }

  function light(el, x, y) {
    const box = lit ?? Object.assign(document.createElement("div"), { className: "lit" });
    lit = box;
    if (!box.isConnected) marks().append(box);
    const r = el.getBoundingClientRect();
    Object.assign(box.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` });
    // its name just below and right of the pointer's point, kept on screen
    // (flipped above or left at the edges)
    named ??= Object.assign(document.createElement("div"), { className: "name" });
    if (!named.isConnected) marks().append(named);
    if (litFor !== el) named.textContent = nameOf(el);
    litFor = el;
    const at = named.getBoundingClientRect();
    const left = x + 12 + at.width <= window.innerWidth - 4 ? x + 12 : Math.max(4, x - 12 - at.width);
    const top = y + 14 + at.height <= window.innerHeight - 4 ? y + 14 : Math.max(4, y - 14 - at.height);
    Object.assign(named.style, { left: `${left}px`, top: `${top}px` });
  }

  function unlight() {
    lit?.remove();
    named?.remove();
    litFor = null;
  }

  // An area drawn by a drag: from its press to the pointer, the press's
  // own click then taken by it (`drew`).
  const DRAG_MIN = 6;
  let press = null;
  let drawn = null;
  let drew = false;
  const rectOf = (a, b) => ({ left: Math.min(a.x, b.x), top: Math.min(a.y, b.y), right: Math.max(a.x, b.x), bottom: Math.max(a.y, b.y) });

  function drawArea(r) {
    drawn ??= Object.assign(document.createElement("div"), { className: "area" });
    if (!drawn.isConnected) marks().append(drawn);
    Object.assign(drawn.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.right - r.left}px`, height: `${r.bottom - r.top}px` });
  }

  // the deepest element whose box holds all of `r`: the area's own; the
  // page itself when nothing smaller does (an area past its content)
  function holder(r) {
    let el = document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    while (el && el !== document.documentElement) {
      const b = el.getBoundingClientRect();
      if (!ours(el) && b.left <= r.left + 2 && b.top <= r.top + 2 && b.right >= r.right - 2 && b.bottom >= r.bottom - 2) return el;
      el = el.parentElement;
    }
    return document.documentElement;
  }

  // an area as a target: its element's, with where in it the area is
  function areaTarget(r) {
    const el = holder(r);
    const b = boxOf(el);
    const target = targetOf(el, r.left, r.top);
    target.atW = Math.max(1, within(r.right, b.left, b.width) - target.atX);
    target.atH = Math.max(1, within(r.bottom, b.top, b.height) - target.atY);
    return target;
  }

  const under = (e) => {
    const el = document.elementFromPoint(e.clientX, e.clientY);
    return el && !ours(el) && el !== document.documentElement ? el : null;
  };

  function onMove(e) {
    // a press held and moved draws an area
    if (press && (drawn?.isConnected || Math.hypot(e.clientX - press.x, e.clientY - press.y) >= DRAG_MIN)) {
      unlight();
      drawArea(rectOf(press, { x: e.clientX, y: e.clientY }));
      return;
    }
    // a box open: no light, a press only closes it
    if (quiet) return unlight();
    const el = under(e);
    // over a pin, the pin's peek rather than the page's light
    if (el && !pinAt(e)) light(el, e.clientX, e.clientY);
    else unlight();
  }

  // a press while picking picks: the page's own handlers never see it; a
  // press dragged draws an area, which its release picks
  function onPress(e) {
    if (ours(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    if (quiet) {
      if (e.type === "pointerdown") tell({ fragment: "comment-dismiss" });
      return;
    }
    if (e.type === "pointerdown" && e.button === 0) {
      press = { x: e.clientX, y: e.clientY };
      return;
    }
    if (e.type === "pointerup") {
      const from = press;
      press = null;
      if (from && drawn?.isConnected) {
        const r = rectOf(from, { x: e.clientX, y: e.clientY });
        drawn.remove();
        drew = true;
        tell({ fragment: "comment-pick", target: areaTarget(r), x: Math.round(r.right), y: Math.round(r.top) });
      }
      return;
    }
    if (e.type !== "click") return;
    if (drew) {
      drew = false;
      return;
    }
    const el = under(e) ?? (e.target.nodeType === 1 ? e.target : null);
    // where it was clicked, in the page's view: the shell opens its box there
    if (el) tell({ fragment: "comment-pick", target: targetOf(el, e.clientX, e.clientY), x: Math.round(e.clientX), y: Math.round(e.clientY) });
  }

  function onKey(e) {
    if (e.key === "Escape") {
      e.preventDefault();
      tell({ fragment: "comment-cancel" });
    }
  }

  // The pointer while picking is the pins' own shape, empty: a 24px square,
  // three corners round, turned -45deg about its centre so the sharp corner
  // points down 17px from it, white rim inside amber; hotspot that point.
  const PIN = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="-4 -2 32 32"><filter id="s"><feDropShadow dx="0" dy="1" stdDeviation="1" flood-opacity=".35"/></filter><g filter="url(#s)"><g transform="rotate(-45 12 12)"><path d="M0 12A12 12 0 1 1 12 24H0z" fill="#fff"/><path d="M2 12A10 10 0 1 1 12 22H2z" fill="#f59e0b"/></g></g></svg>`;
  const POINTER = new CSSStyleSheet();
  POINTER.replaceSync(`*, *::before, *::after { cursor: url("data:image/svg+xml,${encodeURIComponent(PIN)}") 16 31, crosshair !important; }`);

  const PRESSES = ["click", "pointerdown", "pointerup", "mousedown", "mouseup", "touchstart", "touchend"];
  function pick(on) {
    if (on === picking) return;
    picking = on;
    for (const type of PRESSES) (on ? addEventListener : removeEventListener)(type, onPress, true);
    (on ? addEventListener : removeEventListener)("pointermove", onMove, true);
    (on ? addEventListener : removeEventListener)("keydown", onKey, true);
    // the pointer a pin, its point the spot, over the page's own cursors
    // (a sheet adopted while picking, none of the page's markup touched)
    const sheets = document.adoptedStyleSheets;
    document.adoptedStyleSheets = on ? [...sheets.filter((s) => s !== POINTER), POINTER] : sheets.filter((s) => s !== POINTER);
    // a finger draws an area rather than scrolling, while picking
    document.documentElement.style.touchAction = on ? "none" : "";
    if (!on) {
      press = null;
      drawn?.remove();
    }
    if (!on) unlight();
  }

  // The pins of this page's comments, each on its element as it is now;
  // the ones whose element is not on the page, said to the shell.
  let pinned = [];
  function drawPins() {
    for (const p of pinned) p.remove();
    pinned = [];
    if (!pins.length && !draft) return;
    const gone = [];
    for (const p of draft ? [...pins, { ...draft, draft: true }] : pins) {
      if (p.path !== (location.pathname || "/")) continue;
      let el = null;
      try {
        el = document.querySelector(p.selector);
      } catch {
        el = null;
      }
      const r = el && boxOf(el);
      if (!el || !r || (r.width === 0 && r.height === 0)) {
        if (!p.draft) gone.push(p.id);
        continue;
      }
      const pin = document.createElement("button");
      pin.className = "pin";
      pin.dataset.id = String(p.id);
      pin.type = "button";
      const head = document.createElement("span");
      head.className = "head";
      pin.append(head);
      if (p.draft) pin.classList.add("draft");
      else {
        const num = document.createElement("span");
        num.className = "n";
        num.textContent = String(p.n);
        head.append(num);
      }
      if (p.resolved) pin.classList.add("resolved");
      if (p.draft) pin.setAttribute("aria-hidden", "true");
      else pin.setAttribute("aria-label", `Comment ${p.n}`);
      // its point where it was clicked (an older comment's, its element's
      // top left), kept on the screen
      const x = r.left + (Number.isInteger(p.atX) ? (r.width * p.atX) / 1000 : 0);
      const y = r.top + (Number.isInteger(p.atY) ? (r.height * p.atY) / 1000 : 0);
      // an area's comment: its area drawn faintly, the pin on its top left
      if (Number.isInteger(p.atW) && Number.isInteger(p.atH)) {
        const area = document.createElement("div");
        area.className = p.draft ? "area" : p.resolved ? "kept resolved" : "kept";
        Object.assign(area.style, { left: `${x}px`, top: `${y}px`, width: `${(r.width * p.atW) / 1000}px`, height: `${(r.height * p.atH) / 1000}px` });
        marks().append(area);
        pinned.push(area);
      }
      Object.assign(pin.style, { left: `${Math.min(Math.max(x, 14), window.innerWidth - 14)}px`, top: `${Math.min(Math.max(y, 31), window.innerHeight - 2)}px` });
      if (!p.draft) pin.onclick = (e) => {
        e.preventDefault();
        e.stopPropagation();
        const at = pin.getBoundingClientRect();
        tell({ fragment: "comment-open", id: p.id, x: Math.round(at.right), y: Math.round(at.top + at.height / 2) });
      };
      marks().append(pin);
      pinned.push(pin);
    }
    const said = gone.join(",");
    if (said !== missing) {
      missing = said;
      tell({ fragment: "comment-missing", ids: gone });
    }
  }

  // A pin hovered: the shell shows a peek of its thread beside it (its
  // words stay the shell's); off it, the peek goes. Read from where the
  // pointer is, as pins are drawn anew while the page moves.
  const pinAt = (e) => root?.elementFromPoint(e.clientX, e.clientY)?.closest(".pin") ?? null;
  function peek(e) {
    const pin = pins.length ? pinAt(e) : null;
    const id = pin ? Number(pin.dataset.id) : null;
    if (id === peeked) return;
    peeked = id;
    if (!pin) return tell({ fragment: "comment-peek" });
    const at = pin.getBoundingClientRect();
    tell({ fragment: "comment-peek", id, x: Math.round(at.right), y: Math.round(at.top + at.height / 2) });
  }
  addEventListener("pointermove", (e) => (pins.length || peeked !== null) && peek(e), { passive: true, capture: true });

  // A thread asked for (the shell's menu): beside its element on this page;
  // one on another page, or whose element this page has not now, opens at
  // the window's top left, never beside another page's element its selector
  // happens to name here.
  function show(id) {
    const p = pins.find((p) => p.id === id);
    if (!p) return;
    let el = null;
    try {
      el = p.path === (location.pathname || "/") ? document.querySelector(p.selector) : null;
    } catch {
      el = null;
    }
    if (!el) return tell({ fragment: "comment-open", id, x: 16, y: 16 });
    if (el !== document.documentElement) el.scrollIntoView({ block: "center", behavior: "instant" });
    drawPins();
    const r = boxOf(el);
    const x = r.left + (Number.isInteger(p.atX) ? (r.width * p.atX) / 1000 : 0);
    const y = r.top + (Number.isInteger(p.atY) ? (r.height * p.atY) / 1000 : 0);
    tell({ fragment: "comment-open", id, x: Math.round(x + 12), y: Math.round(y) });
  }

  // A pin going up in smoke where it stood: a few soft puffs drifting out
  // and fading, the pin shrinking away under them.
  function puff(id) {
    const pin = pinned.find((p) => p.dataset?.id === String(id));
    if (!pin) return;
    const at = pin.getBoundingClientRect();
    const cloud = document.createElement("div");
    cloud.className = "smoke";
    Object.assign(cloud.style, { left: `${at.left + at.width / 2}px`, top: `${at.top + at.height / 2}px` });
    for (let i = 0; i < 7; i++) {
      const s = document.createElement("span");
      const a = (i / 7) * Math.PI * 2 + Math.random() * 0.6;
      const r = 16 + Math.random() * 14;
      s.style.setProperty("--dx", `${Math.cos(a) * r}px`);
      s.style.setProperty("--dy", `${Math.sin(a) * r - 10}px`);
      s.style.setProperty("--s", String(1.4 + Math.random() * 0.9));
      s.style.animationDelay = `${Math.random() * 60}ms`;
      cloud.append(s);
    }
    const ghost = pin.cloneNode(true);
    ghost.classList.add("gone");
    marks().append(ghost, cloud);
    setTimeout(() => { ghost.remove(); cloud.remove(); }, 800);
  }

  let following = 0;
  function follow(on) {
    clearInterval(following);
    following = on ? setInterval(drawPins, PIN_EVERY_MS) : 0;
  }
  addEventListener("scroll", () => pins.length && drawPins(), { passive: true, capture: true });
  addEventListener("resize", () => pins.length && drawPins());

  addEventListener("message", (e) => {
    if (e.source !== window.parent || e.origin !== platform) return;
    const d = e.data;
    if (d?.fragment !== "comments") return;
    pins = Array.isArray(d.pins) ? d.pins.filter((p) => p && Number.isInteger(p.id) && typeof p.selector === "string" && typeof p.path === "string") : [];
    draft = d.draft && typeof d.draft.selector === "string" && typeof d.draft.path === "string" ? d.draft : null;
    // a pin deleted: smoke where it stood, before the pins are drawn anew
    if (Number.isInteger(d.puff)) puff(d.puff);
    quiet = d.quiet === true;
    if (quiet) unlight();
    // the shell's state anew (a box opened or closed): a pin still under
    // the pointer is said again when it next moves
    peeked = null;
    pick(d.on === true);
    drawPins();
    follow(pins.length > 0 || !!draft);
    // a thread asked for from the window's list: its element brought into
    // view, then its pin's place said as a press of it would
    if (Number.isInteger(d.focus)) show(d.focus);
  });
  // C turns its window's comment mode on or off, from the page as from the
  // shell: never while typing, with a modifier, or once the page's own
  // code took the key (a game's C stays the game's)
  const typing = (el) => !!el?.closest?.("input, textarea, select, [contenteditable]:not([contenteditable=false])");
  addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.repeat || e.isComposing || e.metaKey || e.ctrlKey || e.altKey || (e.key !== "c" && e.key !== "C")) return;
    if (typing(e.target) || typing(document.activeElement)) return;
    e.preventDefault();
    tell({ fragment: "comment-toggle" });
  });

  // a page loaded in the frame asks for its comments' state
  tell({ fragment: "comments?" });
}
