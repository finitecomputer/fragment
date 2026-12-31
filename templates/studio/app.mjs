// A studio: pictures made, changed and kept together. Everyone on it sees
// one gallery. A picture is never changed in place: each change is a new
// picture that says what it was made from, so nothing is lost and any two
// can be compared.
//
// A picture is one row here and one JPEG at main (`pictures/<id>.jpg`), so
// it syncs to folders and an agent reads it as a file. A changed part waits
// beside them (`parts/<id>.jpg`) until its whole picture is made. The models draw in
// jobs (`job.ai.image`); what a browser does better, it does (site/):
// cropping, and blending a changed part back into its picture, so that
// nothing outside the paint is drawn again (a model draws a whole picture
// afresh, and takes in at most 511 pixels a side of it).
//
//   pictures (query)    the gallery, the newest first
//   picture  (query)    one of them
//   create   (job)      a picture from words
//   edit     (job)      a picture changed as asked: whole, or a painted part
//   add      (job)      an upload, or a crop, which a page made
//   blend    (job)      a changed part's whole picture, which a page made
//   remove   (mutation) a picture and its file
//   begin, settle       the jobs' own: a picture's row, before and after
//
// fragment.json's input schemas hold each field's bounds; what a schema
// cannot say is checked here.
import { DurableObject } from "cloudflare:workers";

// What `erase` asks: the page fills the painted spot with one flat colour
// (site/paint.js), and the model is told what that colour is.
const ERASE = "Remove the flat magenta area completely. Continue the background that surrounds it, with the same light, texture and grain, as if nothing had ever been there. Keep everything else exactly the same.";
const REPLACE = (what) => `Replace the flat magenta area with: ${what}. Match the light, perspective, texture and grain around it, and leave no magenta. Keep everything else exactly the same.`;
// What a job is told of a picture it cannot draw from.
const NOT_READY = "That picture isn't finished: wait for it, or choose another.";
// A drawing its job began this long ago is never coming: it may be tried
// again. A minute under what the page calls lost (site/album.js).
const LOST_MS = 9 * 60_000;
const SHA = /^[0-9a-f]{64}$/;
// Where the paint is, as a page's canvas writes it: a PNG.
const MASK = /^data:image\/png;base64,iVBORw0KGgo[A-Za-z0-9+/]+={0,2}$/;
const COLUMNS = "id, kind, prompt, shape, parent, status, why, v, width, height, by, agent, at";
export const PAGE = 60;

const file = (id) => `pictures/${id}.jpg`;
// A part has a place of its own: were it the picture's, a page still
// blending it could be answered with the whole picture another page made.
const piece = (id) => `parts/${id}.jpg`;
const where = ({ id, status }) => ({ ready: file(id), blending: piece(id) })[status] ?? null;

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // status: drawing → ready, or → blending → ready (a part), or → failed.
    // v: the commit that wrote its file (`where`), its version for `__file`
    // part: where its part goes and its mask, until it is blended
    ctx.storage.sql.exec(`CREATE TABLE IF NOT EXISTS pictures (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      kind TEXT NOT NULL,
      prompt TEXT,
      shape TEXT,
      parent INTEGER,
      status TEXT NOT NULL,
      why TEXT,
      v TEXT,
      width INTEGER,
      height INTEGER,
      part TEXT,
      by TEXT NOT NULL,
      agent TEXT,
      at INTEGER NOT NULL
    )`);
  }

  pictures({ limit = PAGE, before = Number.MAX_SAFE_INTEGER }) {
    const rows = this.ctx.storage.sql.exec(`SELECT ${COLUMNS} FROM pictures WHERE id < ? ORDER BY id DESC LIMIT ?`, before, limit + 1).toArray();
    return { pictures: rows.slice(0, limit).map(shown), more: rows.length > limit };
  }

  picture({ id }) {
    const row = this.#row(id);
    if (!row) throw new Error(`No picture ${id} in this studio.`);
    const { part } = this.ctx.storage.sql.exec("SELECT part FROM pictures WHERE id = ?", id).one();
    return { ...shown(row), ...(part ? { part: JSON.parse(part) } : {}) };
  }

  // `instead`: a failed picture this one takes the place of, both or
  // neither; once, so that a second click draws nothing.
  begin({ kind, prompt, shape, parent, part, instead }, call) {
    if (parent !== undefined && !this.#row(parent)) throw new Error(`No picture ${parent} in this studio.`);
    if (instead !== undefined) {
      const { status, at } = this.#row(instead) ?? {};
      const lost = status === "drawing" && Date.now() - at > LOST_MS;
      if (status !== "failed" && !lost) throw new Error(`Picture ${instead} is not one to try again.`);
      this.remove({ id: instead }, call);
    }
    return this.ctx.storage.sql
      .exec(
        "INSERT INTO pictures (kind, prompt, shape, parent, status, part, by, agent, at) VALUES (?, ?, ?, ?, 'drawing', ?, ?, ?, ?) RETURNING id",
        kind, prompt ?? null, shape ?? null, parent ?? null, part ? JSON.stringify(part) : null, call.principal, call.agent ?? null, Date.now(),
      )
      .one();
  }

  // How a picture's job went. Two pages may blend one part: the later is as
  // good a picture, and a failure never undoes the one before. Answers
  // whether the picture is gone, removed meanwhile.
  settle({ id, status, v, width, height, why }, call) {
    const before = this.ctx.storage.sql.exec("SELECT part, v FROM pictures WHERE id = ?", id).toArray()[0];
    if (status === "ready" && before?.part && before.v) call.files.remove(piece(id));
    this.ctx.storage.sql.exec(
      `UPDATE pictures SET status = ?, v = COALESCE(?, v), width = COALESCE(?, width), height = COALESCE(?, height), why = ?,
         part = CASE WHEN ? = 'ready' THEN NULL ELSE part END
       WHERE id = ? AND NOT (status = 'ready' AND ? = 'failed')`,
      status, v ?? null, width ?? null, height ?? null, why ?? null, status, id, status,
    );
    return { gone: !this.#row(id) };
  }

  remove({ id }, call) {
    const waiting = this.ctx.storage.sql.exec("SELECT id FROM pictures WHERE parent = ? AND status IN ('drawing', 'blending') LIMIT 1", id).toArray();
    if (waiting.length) throw new Error("Another picture is being made from this one: remove it once that is done.");
    const [gone] = this.ctx.storage.sql.exec("DELETE FROM pictures WHERE id = ? RETURNING v, part", id).toArray();
    if (gone?.v) call.files.remove(gone.part ? piece(id) : file(id));
    return { removed: gone ? 1 : 0 };
  }

  async create({ prompt, shape = "1:1", ...instead }, job) {
    const { id } = await job.call("begin", { kind: "create", prompt, shape, ...instead });
    return this.#draw(job, id, { prompt, aspect_ratio: shape });
  }

  async edit({ id: parent, prompt, part, ...instead }, job) {
    const from = await job.call("picture", { id: parent });
    if (from.status !== "ready") throw new Error(NOT_READY);
    if (!part) {
      if (!prompt) throw new Error("Say what to change (`prompt`).");
      const { id } = await job.call("begin", { kind: "edit", prompt, parent, ...instead });
      return this.#draw(job, id, { prompt, images: [file(parent)] });
    }
    const { sha256, ...place } = part;
    if (!SHA.test(sha256)) throw new Error("A part names the picture its page cut out, by its sha256.");
    if (!MASK.test(place.mask)) throw new Error("A part's mask is a PNG, as the studio's page draws it.");
    if (place.x + place.width > from.width || place.y + place.height > from.height) throw new Error("A part is inside its picture.");
    const { id } = await job.call("begin", { kind: prompt ? "part" : "erase", parent, part: place, ...(prompt ? { prompt } : {}), ...instead });
    return this.#draw(job, id, { prompt: prompt ? REPLACE(prompt) : ERASE, images: [{ sha256 }] }, "blending", from);
  }

  async add({ sha256, width, height, parent }, job) {
    const { id } = await job.call("begin", { kind: parent === undefined ? "upload" : "crop", ...(parent === undefined ? {} : { parent }) });
    return this.#keep(job, id, { sha256, width, height });
  }

  async blend({ id, sha256 }, job) {
    const { status, width, height } = await job.call("picture", { id });
    if (status !== "blending") return { id, status };
    return this.#keep(job, id, { sha256, width, height });
  }

  // One picture drawn, its row told how it went. A refusal (no credit, a
  // prompt the model won't draw) is the picture's, shown where it would
  // be, so the run ends well: trying again is one more picture.
  // A part's row keeps its whole picture's size (`whole`), not its patch's.
  async #draw(job, id, ask, status = "ready", whole = null) {
    try {
      const { commit, width, height } = await job.ai.image({ ...ask, path: where({ id, status }) });
      return await this.#settle(job, { id, status, v: commit, width: whole?.width ?? width, height: whole?.height ?? height });
    } catch (e) {
      return this.#failed(job, id, e);
    }
  }

  // A picture a page made (an upload, a crop, a blend), kept as its file.
  async #keep(job, id, { sha256, width, height }) {
    try {
      const { commit } = await job.files.write(file(id), { sha256 });
      return await this.#settle(job, { id, status: "ready", v: commit, width, height });
    } catch (e) {
      return this.#failed(job, id, e);
    }
  }

  async #settle(job, settled) {
    const { id, status } = settled;
    const { gone } = await job.call("settle", settled);
    if (!gone) return { id, status, path: where(settled) };
    // removed while it was drawn: its file goes too
    await job.files.remove(where(settled));
    return { id, status: "removed" };
  }

  async #failed(job, id, e) {
    const why = String(e?.message ?? e).slice(0, 300);
    await job.call("settle", { id, status: "failed", why });
    return { id, status: "failed", why };
  }

  #row(id) {
    return this.ctx.storage.sql.exec(`SELECT ${COLUMNS} FROM pictures WHERE id = ?`, id).toArray()[0];
  }
}

// A row as the queries answer it: its file where it has one, and what it
// has none of left out.
function shown({ v, ...row }) {
  const path = where(row);
  const facts = { ...row, ...(path ? { v, path } : {}) };
  return Object.fromEntries(Object.entries(facts).filter(([, value]) => value !== null));
}
