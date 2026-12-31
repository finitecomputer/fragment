// One picture, large, and what can be done with it. Each change is a new
// picture: this view follows it as it is drawn, and the one it was made
// from stays a click away.
import * as fragment from "./__fragment.js";
import { album, lost } from "./album.js";
import { ago, el, icon, named, said, source, whyNot } from "./dom.js";
import { shapeOf } from "./gallery.js";
import { opened } from "./pixels.js";
import { TOOLS } from "./tools.js";

export class Viewer {
  #dialog;
  #acts;
  #p = null;
  #img = null;
  // the open tool ({node, over?, close?}) and its name, kept between pictures
  #tool = null;
  #using = "change";
  // {parent, after}: a change asked for here, whose picture is not here yet
  #awaited = null;
  // a painted part that failed, painted again here in its place
  #again = null;
  // what the view shows ({status, v}, said as one), and which drawing of it
  // is the latest: an earlier one, still waiting on a picture, gives way
  #drawn = "";
  #turn = 0;
  #says = el("p.says", { role: "status", "aria-live": "polite" });

  // `acts`: {mayEdit(), me(), remove(p), reuse(p)}
  constructor(dialog, acts) {
    this.#dialog = dialog;
    this.#acts = acts;
    dialog.onclose = () => {
      this.#p = this.#again = null;
      album.opened(null);
      this.#turn += 1;
      this.#drop();
      if (location.hash) history.pushState(null, "", location.pathname + location.search);
    };
    new ResizeObserver(() => this.#tool?.fit?.()).observe(dialog);
  }

  // Shows picture `id`; null closes.
  async show(id) {
    if (id === null) return this.#dialog.open ? this.#dialog.close() : undefined;
    const p = await album.find(id);
    if (!p) {
      location.hash = "";
      throw new Error("That picture is gone.");
    }
    if (this.#p?.id !== p.id) this.#awaited = null;
    if (this.#again?.parent !== p.id) this.#again = null;
    this.#p = p;
    album.opened(p.id);
    this.#say();
    await this.#draw();
  }

  // Paint again what failed as `p`, on the picture it was to change.
  repaint(p) {
    this.#again = p;
    this.#using = "paint";
    location.hash = p.parent;
  }

  // The album changed: this picture may be ready now, or gone, or a change
  // asked for here may have begun.
  refresh() {
    if (!this.#p) return;
    if (this.#awaited) {
      const { parent, after } = this.#awaited;
      const made = album.pictures.find((p) => p.parent === parent && p.id > after && p.by === this.#acts.me()?.principal);
      if (made) return void (location.hash = made.id);
    }
    const now = album.get(this.#p.id);
    if (!now) return this.#dialog.close();
    this.#p = now;
    const drawn = shownAs(now) === this.#drawn ? this.#strip() : this.#draw();
    drawn.catch((error) => this.#say(error.message));
  }

  #say(text = "") {
    this.#says.textContent = text;
  }

  #drop() {
    this.#tool?.over?.remove();
    this.#tool = null;
  }

  async #draw() {
    const p = this.#p;
    const turn = (this.#turn += 1);
    this.#drawn = shownAs(p);
    this.#drop();
    const parent = p.parent ? await album.find(p.parent) : null;
    if (this.#turn !== turn) return;
    const stage = el("div.stage", { "data-status": p.status });
    const panel = el("div.panel");
    this.#dialog.replaceChildren(stage, panel, el("button.close", { type: "button", "aria-label": "Close", onclick: () => this.#dialog.close() }, icon("close")));
    if (!this.#dialog.open) this.#dialog.showModal();
    const img = await this.#pictured(stage, p, parent).catch((error) => void this.#say(error.message));
    if (this.#turn !== turn) return;
    this.#img = img;
    panel.replaceChildren(...this.#facts(p), this.#says, ...(this.#img && this.#acts.mayEdit() ? this.#tools(stage) : []), this.#deeds(p, parent), el("div.strip", { hidden: true }));
    await this.#strip();
  }

  // The picture on the stage, or, while it is drawn, the one it is made
  // from. Answers its image once it can be worked on.
  async #pictured(stage, p, parent) {
    const shown = p.status === "ready" ? p : parent?.status === "ready" ? parent : null;
    const frame = el("div.frame");
    frame.style.setProperty("--r", shapeOf(shown ?? p));
    stage.replaceChildren(frame);
    if (p.status !== "ready") frame.append(el("p.badge", {}, notReady(p)));
    if (!shown) return null;
    const img = await opened(source(shown));
    img.alt = said(shown);
    img.draggable = false;
    frame.prepend(img);
    return p.status === "ready" ? img : null;
  }

  #facts(p) {
    const by = el("span");
    named(p.by).then((name) => name && (by.textContent = `${name}, `));
    const size = p.status === "ready" ? ` · ${p.width} × ${p.height}` : "";
    return [el("p.asked", {}, p.prompt ?? said(p)), el("p.facts", {}, by, `${ago(p.at)}${size}`)];
  }

  #tools(stage) {
    const place = el("div.tool");
    const tabs = Object.entries(TOOLS).map(([name, { title }]) => el("button.tab", { type: "button", role: "tab", "data-tool": name, onclick: () => use(name) }, icon(name), title));
    const use = (name) => {
      this.#drop();
      this.#using = name;
      const p = this.#p;
      this.#tool = TOOLS[name].open(this.#img, (made) => this.#ask(p, made), name === "paint" ? this.#again?.prompt : "");
      place.replaceChildren(this.#tool.node);
      if (this.#tool.over) stage.firstChild.append(this.#tool.over);
      this.#tool.fit?.();
      for (const tab of tabs) tab.setAttribute("aria-selected", tab.dataset.tool === name);
    };
    use(this.#using);
    return [el("div.tabs", { role: "tablist", "aria-label": "Change this picture" }, ...tabs), place];
  }

  // `made` asks for the change ({op, input}), given the picture's id.
  async #ask(p, made) {
    this.#say("Sending");
    try {
      const { op, input } = await made(p.id);
      this.#awaited = { parent: p.id, after: album.pictures[0]?.id ?? 0 };
      const failed = op === "edit" ? this.#again?.id : undefined;
      await fragment.call(op, failed ? { ...input, instead: failed } : input);
      if (failed) album.again(failed);
      this.#again = null;
      this.refresh();
    } catch (error) {
      this.#awaited = null;
      this.#say(error.message);
    }
  }

  #deeds(p, parent) {
    const deeds = el("div.deeds");
    if (p.status === "ready") deeds.append(el("a.deed", { href: source(p), download: `studio-${p.id}.jpg` }, icon("download"), "Download"));
    if (p.status === "ready" && parent?.status === "ready") deeds.append(this.#compare(parent));
    if (!this.#acts.mayEdit()) return deeds;
    if (p.prompt && p.kind === "create") deeds.append(el("button.deed", { type: "button", onclick: () => this.#acts.reuse(p) }, icon("words"), "Use its words"));
    deeds.append(this.#removal(p));
    return deeds;
  }

  // Held down, it shows the picture this one was made from.
  #compare(parent) {
    const before = el("img.before", { src: source(parent), alt: said(parent), draggable: false });
    const show = (on) => (on ? this.#img?.parentNode?.append(before) : before.remove());
    return el("button.deed", {
      type: "button",
      onpointerdown: () => show(true),
      onpointerup: () => show(false),
      onpointerleave: () => show(false),
      onpointercancel: () => show(false),
      onkeydown: (e) => (e.key === " " || e.key === "Enter") && show(true),
      onkeyup: () => show(false),
      onblur: () => show(false),
      oncontextmenu: (e) => e.preventDefault(),
    }, icon("back"), "Hold to compare");
  }

  // Asked twice: a picture removed does not come back.
  #removal(p) {
    const label = el("span", {}, "Remove");
    let sure = false;
    const button = el("button.deed", {
      type: "button",
      onblur: () => ((sure = false), (label.textContent = "Remove")),
      onclick: async () => {
        if (!sure) return void ((sure = true), (label.textContent = "Remove for good?"));
        button.disabled = true;
        try {
          await this.#acts.remove(p);
          if (this.#p?.id === p.id) this.#dialog.close();
        } catch (error) {
          button.disabled = false;
          this.#say(error.message);
        }
      },
    }, icon("remove"), label);
    return button;
  }

  // What this one was made from, and what was made from it.
  async #strip() {
    const p = this.#p;
    const family = await album.family(p);
    const strip = this.#dialog.querySelector(".strip");
    if (this.#p?.id !== p.id || !strip) return;
    const known = family.filter((one) => one.path || one.id === p.id);
    strip.hidden = known.length < 2;
    strip.replaceChildren(
      ...known.map((one) => {
        const thumb = one.status === "ready" ? el("img", { src: source(one), alt: said(one), loading: "lazy", draggable: false }) : el("span.waiting");
        return el("button.thumb", { type: "button", "aria-current": one.id === p.id ? "true" : null, title: said(one), onclick: () => (location.hash = one.id) }, thumb);
      }),
    );
  }
}

const shownAs = (p) => `${p.id} ${p.status} ${p.v ?? ""}`;

function notReady(p) {
  if (p.status === "failed" || lost(p)) return whyNot(p);
  return p.status === "blending" ? "Finishing" : "Drawing";
}
