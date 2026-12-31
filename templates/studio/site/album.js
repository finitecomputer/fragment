// The studio's pictures as this page knows them, the newest first: the
// gallery's newest page, live; the older pages, as asked for; and any
// picture one of them was made from. Past the newest page, the one that is
// open and each one still being made are followed on their own.
import * as fragment from "./__fragment.js";

// A picture still drawing after this long has lost its job.
const LOST_MS = 10 * 60_000;
export const lost = (p) => p.status === "drawing" && Date.now() - p.at > LOST_MS;
const making = (p) => p.status === "blending" || (p.status === "drawing" && !lost(p));

const watchers = new Set();
// the pictures followed, by id: what stops each
const followed = new Map();
let open = null;
// those tried again here, each until its new picture takes its place
let retried = new Set();
let newest = [];
let older = [];
let others = new Map();
let more = false;
let ready = false;

const tell = () => {
  follow();
  watchers.forEach((watcher) => watcher());
};
export const watch = (watcher) => watchers.add(watcher);

export const album = {
  // whether the gallery has answered yet
  get ready() {
    return ready;
  },
  get pictures() {
    return [...newest, ...older];
  },
  // Each changed part this page knows of that waits to be blended.
  get parts() {
    return [...this.pictures, ...others.values()].filter((p) => p.status === "blending");
  },
  get more() {
    return more;
  },
  get(id) {
    return this.pictures.find((p) => p.id === id) ?? others.get(id) ?? null;
  },
  // A picture by its id, asked for when this page has not seen it; null
  // when it is gone.
  async find(id) {
    const known = this.get(id);
    if (known) return known;
    const found = await fragment.call("picture", { id }).catch(() => null);
    if (found) others = new Map([...others, [id, found]]);
    return found;
  },
  // The picture that is open, by its id, or null: it is kept as it is now.
  opened(id) {
    open = id;
    follow();
  },
  // A failed picture asked for again: gone once the new one is begun.
  again(id) {
    retried = new Set([...retried, id]);
    follow();
  },
  // What a picture was made from, back to the first, then it, then what
  // was made from it. One whose line this page has not all of is asked for.
  async family(p) {
    let line = [p];
    while (line[0].parent) {
      const before = await this.find(line[0].parent);
      if (!before || line.includes(before)) break;
      line = [before, ...line];
    }
    return [...line, ...this.pictures.filter((c) => c.parent === p.id && c.status === "ready").reverse()];
  },
  async showOlder() {
    const last = this.pictures.at(-1);
    if (!last) return;
    const page = await fragment.call("pictures", { before: last.id });
    older = [...older, ...page.pictures];
    more = page.more;
    tell();
  },
  // One of the older pictures changed by this page: the live list is only
  // the newest.
  forget(id) {
    older = older.filter((p) => p.id !== id);
    others = new Map([...others].filter(([known]) => known !== id));
    tell();
  },
};

function follow() {
  const live = new Set(newest.map((p) => p.id));
  const due = new Set([...older.filter((p) => making(p) || retried.has(p.id)).map((p) => p.id), ...(open === null ? [] : [open])].filter((id) => !live.has(id)));
  for (const [id, stop] of followed) {
    if (due.has(id)) continue;
    stop();
    followed.delete(id);
  }
  for (const id of due) {
    if (followed.has(id)) continue;
    // the newest up to it: another's, once it is gone
    const stop = fragment.live("pictures", { before: id + 1, limit: 1 }, ({ pictures: [p] }) => learned(id, p?.id === id ? p : null), () => {});
    followed.set(id, stop);
  }
}

// How a picture past the newest page is now; null once it is gone.
function learned(id, now) {
  if (!now) return album.forget(id);
  if (JSON.stringify(album.get(id)) === JSON.stringify(now)) return;
  older = older.map((p) => (p.id === id ? now : p));
  if (others.has(id)) others = new Map([...others, [id, now]]);
  tell();
}

fragment.live(
  "pictures",
  {},
  (page) => {
    // one pushed off the newest page by a new one is an older one now;
    // when that page is all there is, any other is gone
    const last = page.pictures.at(-1)?.id ?? 0;
    const known = new Set(older.map((p) => p.id));
    const pushed = newest.filter((p) => p.id < last && !known.has(p.id));
    const before = older.filter((p) => p.id < last);
    if (!older.length || !page.more) more = page.more;
    older = page.more ? [...pushed, ...before] : [];
    newest = page.pictures;
    ready = true;
    tell();
  },
  (error) => watchers.forEach((watcher) => watcher(error)),
);
