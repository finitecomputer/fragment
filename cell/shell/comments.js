// An app window's comments (docs/api.md, Comments; FIN-205): its toolbar's
// Comments opens a panel over the window's right side, listing its
// threads, and wakes the picker in its page (cell/comments.mjs), which
// lights the element under the pointer; a click there sends what it is,
// and the panel asks for the comment's words. The page draws the open
// threads' numbered pins on their elements; a pin pressed opens its thread
// here. Replies, Resolve (its editors and owner) and Delete (an author's
// own, an editor's any) are here; resolved threads fold away below.
//
// What a comment points at (its selector, a start of its HTML, its size)
// is for an agent acting on it: the panel names the element in words
// ("Button “Save”") and keeps the rest out of sight.
//
// A frame's messages are taken only from a frame of the window shown, at
// that fragment's own origin, and sent only there.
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
  const kind = NAMED[target.tag] ?? "Element";
  const words = (target.text || "").slice(0, 40);
  return words ? `${kind} “${words}${target.text.length > 40 ? "…" : ""}”` : kind;
}

export function createComments({ api, el, icon, byName, originOf, personId, notice }) {
  // each window's comments, by its fragment: its frame, its panel and
  // what it shows
  const open = new Map();

  const seg = (s) => encodeURIComponent(s);
  const role = (name) => byName(name)?.role ?? "viewer";
  const mayResolve = (name) => ["owner", "editor"].includes(role(name));
  const firsts = (s) => s.comments.filter((c) => c.replyTo === undefined);

  function nameOf(s, id) {
    const a = s.authors[id];
    if (id === personId()) return "You";
    return a?.email || a?.title || `${id.slice(0, 12)}…`;
  }

  async function send(s) {
    const frame = s.frame;
    if (!frame?.contentWindow) return;
    let origin;
    try {
      origin = await originOf(s.name);
    } catch {
      return;
    }
    const numbered = firsts(s).map((c, i) => ({ c, n: i + 1 }));
    const pins = s.panel?.isConnected ? numbered.filter(({ c }) => c.target && !c.resolvedAt).map(({ c, n }) => ({ id: c.id, n, path: c.target.path, selector: c.target.selector })) : [];
    frame.contentWindow.postMessage({ fragment: KIND.comments, on: !!s.panel?.isConnected && s.picking && !s.pick, pins }, origin);
  }

  async function load(s) {
    try {
      const got = await api("GET", `/api/f/${seg(s.name)}/comments`);
      s.comments = got.comments ?? [];
      s.authors = got.authors ?? {};
      s.error = "";
    } catch (e) {
      s.error = e.message || "Comments could not be read";
    }
    draw(s);
    send(s);
  }

  async function act(s, method, path, body, failed) {
    try {
      await api(method, path, body);
      await load(s);
      return true;
    } catch (e) {
      notice(failed, e.message);
      return false;
    }
  }

  function composer(s, { replyTo, label, onDone }) {
    const form = el("form", "comments-compose");
    if (label) form.append(el("p", "comments-on", label));
    const text = el("textarea");
    text.rows = 3;
    text.placeholder = replyTo ? "Reply" : "Add a comment for this app's people and agents";
    text.setAttribute("aria-label", replyTo ? "Reply" : "Comment");
    const cancel = el("button", "quiet", "Cancel");
    cancel.type = "button";
    cancel.onclick = () => onDone(false);
    const post = el("button", "primary", replyTo ? "Reply" : "Comment");
    post.type = "submit";
    const row = el("div", "comments-compose-actions");
    row.append(cancel, post);
    form.append(text, row);
    text.onkeydown = (e) => {
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) form.requestSubmit();
      if (e.key === "Escape") onDone(false);
    };
    form.onsubmit = async (e) => {
      e.preventDefault();
      if (!text.value.trim()) return text.focus();
      post.disabled = true;
      const body = replyTo ? { text: text.value, replyTo } : { text: text.value, target: s.pick };
      const ok = await act(s, "POST", `/api/f/${seg(s.name)}/comments`, body, "The comment was not saved");
      post.disabled = false;
      if (ok) onDone(true);
    };
    requestAnimationFrame(() => text.focus());
    return form;
  }

  function comment(s, c, n) {
    const item = el("div", "comments-item");
    const head = el("div", "comments-head");
    if (n) head.append(el("span", "comments-n", String(n)));
    head.append(el("strong", null, nameOf(s, c.author)), el("span", "comments-when", ago(c.createdAt)));
    item.append(head);
    if (c.target) item.append(el("p", "comments-on", elementWords(c.target)));
    item.append(el("p", "comments-text", c.text));
    return item;
  }

  function thread(s, c, n) {
    const box = el("article", "comments-thread");
    box.dataset.id = String(c.id);
    if (s.lit === c.id) box.classList.add("lit");
    if (s.missing.has(c.id)) box.classList.add("missing");
    box.append(comment(s, c, n));
    if (s.missing.has(c.id)) box.append(el("p", "comments-missing", "Not found on this page now"));
    for (const r of s.comments.filter((r) => r.replyTo === c.id)) box.append(comment(s, r));
    const actions = el("div", "comments-actions");
    const button = (label, onClick, cls = "text") => {
      const b = el("button", cls, label);
      b.type = "button";
      b.onclick = onClick;
      actions.append(b);
      return b;
    };
    if (s.replying === c.id) {
      box.append(composer(s, { replyTo: c.id, onDone: () => { s.replying = null; draw(s); } }));
    } else if (!c.resolvedAt) {
      button("Reply", () => { s.replying = c.id; draw(s); });
    }
    if (mayResolve(s.name)) {
      button(c.resolvedAt ? "Reopen" : "Resolve", () => act(s, "PUT", `/api/f/${seg(s.name)}/comments/${c.id}`, { resolved: !c.resolvedAt }, "The comment was not changed"));
    }
    if (c.author === personId() || mayResolve(s.name)) {
      const del = button("Delete", () => {
        if (del.dataset.sure) return act(s, "DELETE", `/api/f/${seg(s.name)}/comments/${c.id}`, undefined, "The comment was not deleted");
        del.dataset.sure = "1";
        del.textContent = "Delete?";
        setTimeout(() => { delete del.dataset.sure; del.textContent = "Delete"; }, 4000);
      }, "text away");
    }
    if (actions.children.length) box.append(actions);
    return box;
  }

  function draw(s) {
    const p = s.panel;
    if (!p) return;
    const head = el("header", "comments-top");
    head.append(el("h2", null, "Comments"));
    const close = el("button", "icon-button");
    close.type = "button";
    close.setAttribute("aria-label", "Close comments");
    close.title = "Close comments";
    close.replaceChildren(icon("x"));
    close.onclick = () => shut(s.name);
    head.append(close);
    const body = el("div", "comments-body");
    if (s.pick) {
      body.append(composer(s, { label: elementWords(s.pick), onDone: () => { s.pick = null; s.picking = true; draw(s); send(s); } }));
    } else {
      const pick = el("button", s.picking ? "comments-picking" : "quiet", s.picking ? "Click anything on the page to comment on it" : "Comment on something");
      pick.type = "button";
      pick.setAttribute("aria-pressed", String(s.picking));
      pick.prepend(icon("comment"));
      pick.onclick = () => { s.picking = !s.picking; draw(s); send(s); };
      body.append(pick);
    }
    if (s.error) body.append(el("p", "form-error", s.error));
    const all = firsts(s);
    const shown = all.map((c, i) => ({ c, n: i + 1 }));
    const live = shown.filter(({ c }) => !c.resolvedAt);
    const done = shown.filter(({ c }) => c.resolvedAt);
    if (!all.length && !s.error) body.append(el("p", "comments-empty", "No comments yet. Point at part of the page and say what should change; an agent you ask can read them."));
    for (const { c, n } of live) body.append(thread(s, c, n));
    if (done.length) {
      const fold = el("details", "comments-resolved");
      fold.open = s.showResolved;
      fold.ontoggle = () => { s.showResolved = fold.open; };
      fold.append(el("summary", null, `Resolved (${done.length})`), ...done.map(({ c, n }) => thread(s, c, n)));
      body.append(fold);
    }
    p.replaceChildren(head, body);
    if (s.lit) p.querySelector(`[data-id="${s.lit}"]`)?.scrollIntoView({ block: "nearest" });
  }

  function shut(name) {
    const s = open.get(name);
    if (!s) return;
    s.panel?.remove();
    s.panel = null;
    s.pick = null;
    s.toggle?.setAttribute("aria-pressed", "false");
    send(s);
  }

  // The toolbar's Comments: the panel opened over `frame`'s window, picking
  // at once; again, closed.
  function toggle(name, frame, button) {
    let s = open.get(name);
    if (s?.panel?.isConnected) return shut(name);
    if (!frame) return;
    s ??= { name, comments: [], authors: {}, missing: new Set(), showResolved: false, error: "" };
    Object.assign(s, { frame, toggle: button, picking: true, pick: null, replying: null, lit: null });
    open.set(name, s);
    s.panel = el("aside", "comments-panel");
    s.panel.setAttribute("aria-label", "Comments");
    frame.parentElement.append(s.panel);
    button?.setAttribute("aria-pressed", "true");
    draw(s);
    load(s);
  }

  // the window whose frame sent `source`, at its fragment's own origin
  async function sender(event) {
    const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
    const name = frame?.dataset.fragment;
    const s = name && open.get(name);
    if (!s || s.frame !== frame) return null;
    const origin = await originOf(name).catch(() => null);
    return event.origin === origin ? s : null;
  }

  addEventListener("message", async (event) => {
    const d = event.data;
    if (![KIND.commentsAsk, KIND.commentPick, KIND.commentOpen, KIND.commentCancel, KIND.commentMissing].includes(d?.fragment)) return;
    const s = await sender(event);
    if (!s) return;
    if (d.fragment === KIND.commentsAsk) return send(s);
    if (!s.panel?.isConnected) return;
    if (d.fragment === KIND.commentPick && s.picking && d.target && typeof d.target === "object") {
      s.pick = d.target;
      draw(s);
      send(s);
    } else if (d.fragment === KIND.commentCancel) {
      s.picking = false;
      draw(s);
      send(s);
    } else if (d.fragment === KIND.commentOpen && Number.isInteger(d.id)) {
      s.lit = d.id;
      draw(s);
    } else if (d.fragment === KIND.commentMissing && Array.isArray(d.ids)) {
      s.missing = new Set(d.ids.filter(Number.isInteger));
      draw(s);
    }
  });

  return { toggle, isOpen: (name) => !!open.get(name)?.panel?.isConnected };
}
