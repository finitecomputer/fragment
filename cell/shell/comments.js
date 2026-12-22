// An app window's comments (docs/api.md, Comments; FIN-205), on the page
// itself: the toolbar's Comments turns comment mode on (the button lit, the
// window ringed) and wakes the picker in its page (cell/comments.mjs). In
// it, a click anywhere on the page opens a small box there for the words;
// each thread is a numbered pin on its element, a pin hovered shows a
// glance at its thread, and a pin pressed opens that thread beside it, with its replies, Reply, Resolve (its editors and
// owner) and Delete (an author's own, an editor's any). A chip at the
// window's foot counts the open threads, shows the resolved ones' pins,
// and the ones whose element the page no longer has. Comments off, the
// page is the page: no pins, no picker.
//
// The boxes are the shell's, over the frame, never the page's: what a
// person types and the threads' words stay out of the app's own code.
// What a comment points at (its selector, a start of its HTML, its size)
// is for an agent acting on it: a box names the element in words
// ("Button “Save”") and keeps the rest out of sight.
//
// A frame's messages are taken only from a frame of the window it is for,
// at that fragment's own origin, and sent only there.
import { KIND } from "./frame-messages.js";

const ago = (ms) => {
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
};

// an element as a person reads it: its kind, and the start of its words
const NAMED = { a: "Link", button: "Button", img: "Image", input: "Field", textarea: "Field", select: "Menu", h1: "Heading", h2: "Heading", h3: "Heading", h4: "Heading", p: "Text", li: "List item", ul: "List", ol: "List", table: "Table", nav: "Navigation", header: "Header", footer: "Footer", form: "Form", label: "Label", svg: "Graphic", canvas: "Canvas", video: "Video" };
export function elementWords(target) {
  // an area drawn on the page: where it is
  if (Number.isInteger(target.atW)) return `Area in ${elementWords({ ...target, atW: undefined })}`;
  // an agent's, named by selector alone: the page, or an element of it
  if (!target.tag) return target.selector === "body" ? "The page" : "An element";
  if (target.tag === "html" || target.tag === "body") return "The page";
  const kind = NAMED[target.tag] ?? "Element";
  const words = (target.text || "").slice(0, 40);
  return words ? `${kind} “${words}${target.text.length > 40 ? "…" : ""}”` : kind;
}

// how far a box keeps from the window's edges, and how wide it is (a
// pin's peek, narrower)
const EDGE = 8;
const BOX_WIDTH = 300;
const PEEK_WIDTH = 240;

// whether Send to (agent) is ticked, kept on this device (a storage that
// refuses keeps it ticked)
const SENDS = "finite.comments.send.v1";
const sends = () => { try { return localStorage.getItem(SENDS) !== "0"; } catch { return true; } };
const keepSends = (on) => { try { localStorage.setItem(SENDS, on ? "1" : "0"); } catch {} };

export function createComments({ api, el, icon, byName, originOf, personId, notice, agentFor, titleOf }) {
  // each window's comments, by its fragment
  const windows = new Map();

  const seg = (s) => encodeURIComponent(s);
  const role = (name) => byName(name)?.role ?? "viewer";
  const mayResolve = (name) => ["owner", "editor"].includes(role(name));
  const firsts = (w) => w.comments.filter((c) => c.replyTo === undefined);
  const numbered = (w) => firsts(w).map((c, i) => ({ c, n: i + 1 }));

  function nameOf(w, id) {
    if (id === personId()) return "You";
    const a = w.authors[id];
    return a?.email || a?.title || `${id.slice(0, 12)}…`;
  }

  async function send(w) {
    if (!w.frame?.contentWindow) return;
    const origin = await originOf(w.name).catch(() => null);
    if (!origin) return;
    const pins = w.on
      ? numbered(w)
          .filter(({ c }) => c.target && (!c.resolvedAt || w.showResolved))
          .map(({ c, n }) => ({ id: c.id, n, path: c.target.path, selector: c.target.selector, atX: c.target.atX, atY: c.target.atY, atW: c.target.atW, atH: c.target.atH, resolved: !!c.resolvedAt }))
      : [];
    const focus = w.focus;
    w.focus = null;
    const puff = w.puff;
    w.puff = null;
    // a new comment's spot, held by an empty pin while its words are typed
    const t = w.box && w.pick;
    const draft = t ? { path: t.path, selector: t.selector, atX: t.atX, atY: t.atY, atW: t.atW, atH: t.atH } : null;
    // a box open, the page still takes presses (picking), quietly: a press
    // there closes the box (`comment-dismiss`) and acts on nothing
    w.frame.contentWindow.postMessage({ fragment: KIND.comments, on: w.on, quiet: !!w.box, pins, ...(draft ? { draft } : {}), ...(Number.isInteger(focus) ? { focus } : {}), ...(Number.isInteger(puff) ? { puff } : {}) }, origin);
  }

  async function load(w) {
    try {
      const got = await api("GET", `/api/f/${seg(w.name)}/comments`);
      w.comments = got.comments ?? [];
      w.authors = got.authors ?? {};
    } catch (e) {
      notice("Comments could not be read", e.message);
    }
    chip(w);
    menu?.w === w && drawMenu();
    send(w);
  }

  // a change, then the comments read again: its answer, or null (said)
  async function act(w, method, path, body, failed) {
    try {
      const answer = await api(method, path, body);
      await load(w);
      return answer ?? {};
    } catch (e) {
      notice(failed, e.message);
      return null;
    }
  }

  // Send to (agent): the comment, said in the agent's own chat as its
  // person's message: what it is on, the app by its name (two may share a
  // title) and the thread by its id, then its words. The agent's guides say
  // such a message is a comment to act on (`fragment comment list`). Once
  // per comment, however often it is tried (its id).
  async function tell(w, agent, comment, words) {
    const root = comment.replyTo ? w.comments.find((c) => c.id === comment.replyTo) : comment;
    const on = root?.target ? elementWords(root.target) : "the page";
    const head = comment.replyTo ? `Reply to the comment on ${on}` : `Comment on ${on}`;
    const text = `**${head}** in ${titleOf(w.name)} (\`${w.name}\`, thread ${comment.replyTo ?? comment.id})\n${words}`;
    try {
      await api("POST", `/api/f/${seg(agent.chat)}/channels/chat`, { id: `comment-${w.name}-${comment.id}`, body: { text } });
    } catch (e) {
      notice(`The comment was saved, but not sent to ${agent.title}`, e.message);
    }
  }

  // A box over the window at `x`, `y` in its page's view, kept inside it.
  function place(w, box, x, y, wide = BOX_WIDTH) {
    const host = w.frame.parentElement;
    const frame = w.frame.getBoundingClientRect();
    const room = host.getBoundingClientRect();
    host.append(box);
    const width = Math.min(wide, room.width - EDGE * 2);
    box.style.width = `${width}px`;
    const left = Math.min(Math.max(frame.left - room.left + x + 12, EDGE), room.width - width - EDGE);
    let top = frame.top - room.top + y + 12;
    const height = box.getBoundingClientRect().height;
    if (top + height > room.height - EDGE) top = Math.max(EDGE, frame.top - room.top + y - height - 12);
    box.style.left = `${left}px`;
    box.style.top = `${top}px`;
  }

  // A pin hovered: a glance at its thread beside it (who, when, the start
  // of its words, how many replies), never pressed; a box open, none.
  function peek(w, id, x, y) {
    w.peek?.remove();
    w.peek = null;
    const found = Number.isInteger(id) && !w.box && numbered(w).find(({ c }) => c.id === id);
    if (!found) return;
    const card = el("div", "comment-box comment-peek");
    card.setAttribute("aria-hidden", "true");
    card.append(line(w, found.c, found.n));
    const replies = w.comments.filter((r) => r.replyTo === id).length;
    if (replies) card.append(el("p", "comment-on", replies === 1 ? "1 reply" : `${replies} replies`));
    w.peek = card;
    place(w, card, x, y, PEEK_WIDTH);
  }

  function closeBox(w) {
    w.box?.remove();
    w.box = null;
    w.pick = null;
    send(w);
  }

  // A deleted comment's box going up in smoke: it shrinks and blurs away
  // under a few soft puffs (at once with reduced motion).
  function vanish(w) {
    const box = w.box;
    w.box = null;
    w.pick = null;
    send(w);
    if (!box || matchMedia("(prefers-reduced-motion: reduce)").matches) return box?.remove();
    const host = box.parentElement;
    const r = box.getBoundingClientRect();
    const room = host.getBoundingClientRect();
    const cloud = el("div", "comment-smoke");
    Object.assign(cloud.style, { left: `${r.left - room.left + r.width / 2}px`, top: `${r.top - room.top + r.height / 2}px` });
    for (let i = 0; i < 10; i++) {
      const s = el("span");
      const a = (i / 10) * Math.PI * 2 + Math.random() * 0.5;
      const d = 40 + Math.random() * 50;
      s.style.setProperty("--dx", `${Math.cos(a) * d}px`);
      s.style.setProperty("--dy", `${Math.sin(a) * d * 0.6 - 18}px`);
      s.style.setProperty("--s", String(2 + Math.random() * 1.6));
      s.style.animationDelay = `${Math.random() * 80}ms`;
      cloud.append(s);
    }
    box.classList.add("vanishing");
    host.append(cloud);
    setTimeout(() => { box.remove(); cloud.remove(); }, 750);
  }

  function boxFor(w, x, y, ...children) {
    closeBox(w);
    peek(w, null);
    const box = el("div", "comment-box");
    box.setAttribute("role", "dialog");
    box.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        closeBox(w);
      }
    });
    box.append(...children);
    w.box = box;
    place(w, box, x, y);
    send(w);
    return box;
  }

  // The box's words, Send to (its agent) and the send button: Enter
  // sends, Shift+Enter is a new line; Escape or a press elsewhere closes it.
  function composer(w, { replyTo, onDone }) {
    const form = el("form", "comment-compose");
    const text = el("textarea");
    text.rows = replyTo ? 2 : 3;
    text.placeholder = replyTo ? "Reply" : "Say what should change";
    text.setAttribute("aria-label", replyTo ? "Reply" : "Comment");
    const post = el("button", "icon-button search-send comment-send");
    post.type = "submit";
    post.setAttribute("aria-label", replyTo ? "Reply" : "Comment");
    post.disabled = true;
    const bead = el("span", "bead");
    bead.append(icon("send"));
    post.append(bead);
    const row = el("div", "comment-compose-actions");
    // Send to: the person's agent that works on this app, when they have one
    const agent = agentFor(w.name);
    let send = null;
    if (agent) {
      const label = el("label", "comment-send-to");
      // the shell's own checkbox (shell.css `input.check`), as Settings' are
      send = el("input", "check");
      send.type = "checkbox";
      send.checked = sends();
      send.onchange = () => keepSends(send.checked);
      label.append(send, el("span", null, `Send to ${agent.title}`));
      row.append(label);
    }
    row.append(post);
    form.append(text, row);
    text.oninput = () => { post.disabled = !text.value.trim(); };
    // Enter posts it, as a chat's composer sends; Shift+Enter is a new line
    text.onkeydown = (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        form.requestSubmit();
      }
    };
    // one post at a time (Enter again while it is on its way posts nothing
    // more); its answer closes only the box it was typed in, never one
    // opened since
    let posting = false;
    form.onsubmit = async (e) => {
      e.preventDefault();
      if (posting) return;
      const words = text.value.trim();
      if (!words) return text.focus();
      const box = form.closest(".comment-box");
      posting = true;
      post.disabled = true;
      const body = replyTo ? { text: words, replyTo } : { text: words, target: w.pick };
      const made = await act(w, "POST", `/api/f/${seg(w.name)}/comments`, body, "The comment was not saved");
      posting = false;
      if (!made) {
        post.disabled = false;
        return;
      }
      if (agent && send?.checked && Number.isInteger(made.id)) tell(w, agent, made, words);
      if (w.box === box) onDone(true);
    };
    requestAnimationFrame(() => text.focus());
    return form;
  }

  // a new comment's box, where the page was clicked
  function compose(w, target, x, y) {
    const label = el("p", "comment-on", elementWords(target));
    boxFor(w, x, y, label, composer(w, { onDone: () => closeBox(w) }));
    w.pick = target;
    send(w);
  }

  function line(w, c, n) {
    const item = el("div", "comment-line");
    const head = el("div", "comment-head");
    if (n) head.append(el("span", "comment-n", String(n)));
    head.append(el("strong", null, nameOf(w, c.author)), el("span", "comment-when", ago(c.createdAt)));
    item.append(head, el("p", "comment-text", c.text));
    return item;
  }

  // a thread's box, beside its pin
  function thread(w, id, x, y) {
    const found = numbered(w).find(({ c }) => c.id === id);
    if (!found) return;
    const { c, n } = found;
    const parts = [line(w, c, n)];
    if (c.target) parts.unshift(el("p", "comment-on", elementWords(c.target)));
    for (const r of w.comments.filter((r) => r.replyTo === c.id)) parts.push(line(w, r));
    const actions = el("div", "comment-actions");
    const button = (label, onClick, cls = "text") => {
      const b = el("button", cls, label);
      b.type = "button";
      b.onclick = onClick;
      actions.append(b);
      return b;
    };
    const again = () => thread(w, id, x, y);
    // while Resolve or Delete is on its way, the box's other actions wait
    // (a Reply begun meanwhile would be closed under its words)
    const busy = (on) => { for (const b of actions.querySelectorAll("button")) b.disabled = on; };
    if (!c.resolvedAt) {
      button("Reply", () => {
        actions.replaceWith(composer(w, { replyTo: c.id, onDone: again }));
        place(w, w.box, x, y);
      });
    }
    if (mayResolve(w.name)) {
      button(c.resolvedAt ? "Reopen" : "Resolve", async () => {
        const box = w.box;
        busy(true);
        if (!(await act(w, "PUT", `/api/f/${seg(w.name)}/comments/${c.id}`, { resolved: !c.resolvedAt }, "The comment was not changed"))) busy(false);
        else if (w.box === box) closeBox(w);
      });
    }
    if (c.author === personId() || mayResolve(w.name)) {
      // one press: gone, in a puff of smoke (the box here, its pin in the page)
      button("Delete", async () => {
        const box = w.box;
        busy(true);
        w.puff = c.id;
        if (!(await act(w, "DELETE", `/api/f/${seg(w.name)}/comments/${c.id}`, undefined, "The comment was not deleted"))) {
          w.puff = null;
          busy(false);
        } else if (w.box === box) vanish(w);
      }, "text away");
    }
    if (actions.children.length) parts.push(actions);
    boxFor(w, x, y, ...parts);
  }

  // The chip at the window's foot, while comment mode is on: how many
  // threads are open, the resolved ones' pins shown or not, and the ones
  // whose element this page does not have now.
  function chip(w) {
    w.chip?.remove();
    w.chip = null;
    if (!w.on) return;
    const all = firsts(w);
    const open = all.filter((c) => !c.resolvedAt).length;
    const done = all.length - open;
    const bar = el("div", "comment-chip");
    bar.append(icon("comment"), el("span", null, open ? `${open} open` : "Click anything to comment"));
    if (w.missing.size) bar.append(el("span", "comment-chip-missing", `· ${w.missing.size} not on this page`));
    if (done) {
      const toggle = el("button", "text", w.showResolved ? `Hide ${done} resolved` : `Show ${done} resolved`);
      toggle.type = "button";
      toggle.onclick = () => { w.showResolved = !w.showResolved; chip(w); send(w); };
      bar.append(toggle);
    }
    const off = el("button", "text", "Done");
    off.type = "button";
    off.onclick = () => turn(w, false);
    bar.append(off);
    w.frame.parentElement.append(bar);
    w.chip = bar;
  }

  function turn(w, on) {
    w.on = on;
    if (menu?.w === w) drawMenu();
    w.button?.setAttribute("aria-pressed", String(on));
    w.button?.classList.toggle("commenting", on);
    if (!on) {
      w.pick = null;
      w.box?.remove();
      w.box = null;
      peek(w, null);
    }
    chip(w);
    send(w);
    if (on) load(w);
  }

  // the window of `frame`, its comments' state kept while it is the same frame
  function windowOf(name, frame, button) {
    let w = windows.get(name);
    if (!w || w.frame !== frame) {
      w = { name, frame, comments: [], authors: {}, missing: new Set(), showResolved: false, on: false, box: null, peek: null, chip: null, pick: null, focus: null };
      windows.set(name, w);
    }
    if (button) w.button = button;
    return w;
  }

  // The toolbar's Comments: comment mode on in `frame`'s window; again, off.
  function toggle(name, frame, button) {
    if (!frame) return;
    const w = windowOf(name, frame, button);
    last = paneOf(frame) ?? last;
    turn(w, !w.on);
  }

  // Its hover menu: whether comment mode is on (a switch, its words On or
  // Off), and the page's
  // comments, each opened where it is by a press. Shown while the pointer
  // is on the button or the menu, or the button has the keyboard's focus.
  let menu = null;
  let leaving = 0;

  function drawMenu() {
    if (!menu) return;
    const { w, box } = menu;
    const head = el("div", "comment-menu-head");
    const label = el("span", "comment-menu-title", "Comments");
    const sw = el("button", "comment-switch");
    sw.type = "button";
    sw.setAttribute("role", "switch");
    sw.setAttribute("aria-checked", String(w.on));
    sw.setAttribute("aria-label", "Comment mode");
    sw.append(el("span", "comment-switch-said", w.on ? "On" : "Off"), el("span", "comment-switch-track"));
    sw.onclick = () => turn(w, !w.on);
    head.append(label, sw);
    const list = el("div", "comment-menu-list");
    const shown = numbered(w).filter(({ c }) => !c.resolvedAt || w.showResolved);
    for (const { c, n } of shown) {
      const row = el("button", "comment-menu-row");
      row.type = "button";
      const top = el("span", "comment-menu-row-top");
      const pin = el("span", "comment-n", String(n));
      if (c.resolvedAt) pin.classList.add("resolved");
      top.append(pin, el("strong", null, nameOf(w, c.author)), el("span", "comment-when", c.resolvedAt ? "resolved" : ago(c.createdAt)));
      row.append(top);
      if (c.target) row.append(el("span", "comment-on", elementWords(c.target)));
      row.append(el("span", "comment-menu-text", c.text));
      if (w.missing.has(c.id)) row.append(el("span", "comment-on", "Not on this page now"));
      row.onclick = () => {
        hideMenu(true);
        if (!c.resolvedAt || w.showResolved) {
          w.focus = c.id;
          if (!w.on) turn(w, true);
          else send(w);
        }
      };
      list.append(row);
    }
    if (!shown.length) list.append(el("p", "comment-menu-empty", firsts(w).length ? "No open comments." : "No comments yet."));
    const done = firsts(w).filter((c) => c.resolvedAt).length;
    const parts = [head, list];
    if (done) {
      const more = el("button", "text comment-menu-more", w.showResolved ? `Hide ${done} resolved` : `Show ${done} resolved`);
      more.type = "button";
      more.onclick = () => { w.showResolved = !w.showResolved; chip(w); send(w); drawMenu(); };
      parts.push(more);
    }
    box.replaceChildren(...parts);
    // under the button, kept on the screen
    const r = menu.button.getBoundingClientRect();
    const width = Math.min(300, innerWidth - 16);
    box.style.width = `${width}px`;
    box.style.left = `${Math.max(8, Math.min(innerWidth - width - 8, r.right - width))}px`;
    box.style.top = `${r.bottom + 6}px`;
    box.style.maxHeight = `${Math.max(160, innerHeight - r.bottom - 20)}px`;
  }

  function showMenu(button, name, frame) {
    clearTimeout(leaving);
    if (!frame) return;
    if (menu?.button === button) return;
    hideMenu(true);
    const w = windowOf(name, frame, button);
    const box = el("div", "comment-menu");
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-label", "Comments");
    box.onpointerenter = () => clearTimeout(leaving);
    box.onpointerleave = () => hideMenu(false);
    document.body.append(box);
    menu = { w, box, button };
    drawMenu();
    load(w);
  }

  function hideMenu(now) {
    clearTimeout(leaving);
    const go = () => { menu?.box.remove(); menu = null; };
    if (now) go();
    else leaving = setTimeout(go, 250);
  }

  // the toolbar's button: its menu on hover or focus, not its tooltip
  function menuOn(button, name, frameOf) {
    button.setAttribute("data-hover-menu", "");
    button.removeAttribute("title");
    button.setAttribute("aria-haspopup", "dialog");
    // on, and moving over it again once the menu closed (a pick from it)
    for (const type of ["pointerenter", "pointermove"]) button.addEventListener(type, (e) => { if (e.pointerType !== "touch" && menu?.button !== button) showMenu(button, name, frameOf()); });
    button.addEventListener("pointerleave", () => hideMenu(false));
    button.addEventListener("focus", () => showMenu(button, name, frameOf()));
    button.addEventListener("blur", (e) => { if (!menu?.box.contains(e.relatedTarget)) hideMenu(false); });
  }

  // An app window with Comments in its toolbar, by an element in it: its
  // fragment, frame and button.
  function paneOf(el) {
    const pane = el?.closest?.(".pane");
    const frame = pane?.querySelector("iframe[data-fragment]");
    const button = pane?.querySelector("button[data-hover-menu]");
    return frame && button ? { name: frame.dataset.fragment, frame, button } : null;
  }
  // the app window last pressed in, or whose page last spoke: C's
  let last = null;
  addEventListener("pointerdown", (e) => { last = paneOf(e.target) ?? last; }, true);

  // the window whose frame sent `source`, at its fragment's own origin
  // (`any`: one whose comments were never opened, made now)
  async function sender(event, any = false) {
    const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
    const name = frame?.dataset.fragment;
    if (!name || !frame.isConnected) return null;
    const origin = await originOf(name).catch(() => null);
    if (event.origin !== origin) return null;
    const w = windows.get(name);
    if (w?.frame === frame) return w;
    const pane = any && paneOf(frame);
    return pane ? windowOf(pane.name, pane.frame, pane.button) : null;
  }

  // C, in the shell: the last app window used, or the only one
  function keyToggle() {
    const panes = [...document.querySelectorAll(".pane button[data-hover-menu]")].map(paneOf).filter(Boolean);
    const pane = (last?.frame.isConnected && last) || (panes.length === 1 ? panes[0] : null);
    if (pane) toggle(pane.name, pane.frame, pane.button);
  }

  const at = (d) => [Number.isFinite(d.x) ? d.x : 40, Number.isFinite(d.y) ? d.y : 40];

  addEventListener("message", async (event) => {
    const d = event.data;
    if (![KIND.commentsAsk, KIND.commentPick, KIND.commentOpen, KIND.commentPeek, KIND.commentCancel, KIND.commentMissing, KIND.commentToggle, KIND.commentDismiss].includes(d?.fragment)) return;
    const w = await sender(event, d.fragment === KIND.commentToggle);
    if (!w) return;
    if (d.fragment === KIND.commentToggle) {
      last = paneOf(w.frame);
      return turn(w, !w.on);
    }
    if (d.fragment === KIND.commentsAsk) return send(w);
    if (!w.on) return;
    if (d.fragment === KIND.commentDismiss) return closeBox(w);
    if (d.fragment === KIND.commentPick && d.target && typeof d.target === "object") compose(w, d.target, ...at(d));
    else if (d.fragment === KIND.commentOpen && Number.isInteger(d.id)) thread(w, d.id, ...at(d));
    else if (d.fragment === KIND.commentPeek) peek(w, d.id, ...at(d));
    else if (d.fragment === KIND.commentCancel) turn(w, false);
    else if (d.fragment === KIND.commentMissing && Array.isArray(d.ids)) {
      w.missing = new Set(d.ids.filter(Number.isInteger));
      chip(w);
    }
  });

  // a press anywhere else in the shell closes a box (its words not sent)
  addEventListener("pointerdown", (e) => {
    for (const w of windows.values()) if (w.box && !w.box.contains(e.target) && !w.button?.contains(e.target)) closeBox(w);
  }, true);

  // C in the shell, not typing and with no modifier: comment mode on or off
  const typing = (el) => !!el?.closest?.("input, textarea, select, [contenteditable]:not([contenteditable=false])");
  addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.repeat || e.isComposing || e.metaKey || e.ctrlKey || e.altKey || (e.key !== "c" && e.key !== "C")) return;
    if (typing(e.target) || typing(document.activeElement)) return;
    e.preventDefault();
    keyToggle();
  });

  // Escape in the shell closes the menu or a box, else leaves comment mode
  addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    if (menu) return hideMenu(true);
    for (const w of windows.values()) {
      if (w.box) return closeBox(w);
      if (w.on) return turn(w, false);
    }
  });

  return { toggle, menuOn, isOn: (name) => !!windows.get(name)?.on };
}
