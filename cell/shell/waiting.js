// Waiting on you (docs/api.md, "Waiting on you"; fragment_proto::waiting):
// what any fragment waits on the person for, from their list's rows, drawn
// in the inbox the same way whatever it is about. A wait is a question
// carried as a listed record: its row says whom it asks, a title, a line
// and until when, and this reads the record itself, once, for what the row
// does not carry (where to look, what to answer, its `ref`). Answering it
// is the person's own post naming it (`answers`), which only whom it asks
// may make (`permit::may_answer`); the platform then lists it no more, and
// the list's change takes it away here. Nothing is kept but what was read
// of each record, and which answers are on their way.
//
// The shell never reads what a wait is about: no kind, no app, no words of
// its own but Dismiss.

export const KIND = "waiting";
export const DISMISSED = "dismissed";
// copies of fragment_proto::waiting's, held to them by a host test
// (xtask/src/guards.rs, `the_shell_copies_its_limits`)
const ACTIONS_MAX = 3;
const LABEL_MAX_CHARS = 32;
const OPEN_MAX_BYTES = 512;
// a listed kind (fragment_proto::valid_listed_kind): an action's op
const KIND_RE = /^[A-Za-z0-9._-]{1,64}$/;

// a record not read: its row offers Try again (`retry`)
const LOAD_FAILED = "Couldn’t load its answers.";

const text = (v) => (typeof v === "string" && v.trim() ? v : null);

/** The waits on `me` in `fragments` (each row's `listed`) at `now`, the newest first. */
export function waitsOn(fragments, me, now) {
  if (!me) return [];
  const out = [];
  for (const f of fragments ?? []) {
    for (const r of f.listed ?? []) {
      if (r.kind !== KIND || !Number.isInteger(r.seq) || r.seq < 1) continue;
      const field = (k) => text(r.fields?.[k]);
      if (field("asks") !== me || !field("title")) continue;
      const u = field("until");
      const until = u && /^\d{1,16}$/.test(u) ? Number(u) : null;
      if (until !== null && until <= now) continue;
      out.push({ key: `${f.name}\n${r.channel}\n${r.seq}`, name: f.name, channel: r.channel, seq: r.seq, from: r.principal, title: field("title"), text: field("text"), until, at: r.at });
    }
  }
  return out.sort((a, b) => b.at - a.at);
}

/** Whether `path` is a place in the fragment's own site (fragment_proto::waiting::place). */
export function isPlace(path) {
  if (typeof path !== "string" || !path.startsWith("/") || new TextEncoder().encode(path).length > OPEN_MAX_BYTES) return false;
  return path[1] !== "/" && path[1] !== "\\" && !/[\u0000-\u001f\u007f-\u009f]/.test(path);
}

/** What a client may offer of a wait's record `body` (fragment_proto::waiting::Waiting::read). */
export function offered(body) {
  const actions = [];
  for (const a of Array.isArray(body?.actions) ? body.actions : []) {
    if (actions.length >= ACTIONS_MAX) break;
    const label = text(a?.label);
    if (!label || typeof a.op !== "string" || !KIND_RE.test(a.op) || a.op === DISMISSED) continue;
    actions.push({ label: [...label].slice(0, LABEL_MAX_CHARS).join(""), op: a.op });
  }
  return { open: isPlace(body?.open) ? body.open : "/", actions, ref: typeof body?.ref === "string" ? body.ref : null };
}

// The longest a browser's timer waits: past it, setTimeout fires at once.
const TIMER_MAX_MS = 2 ** 31 - 1;

/**
 * How long to wait from `t` to draw again as the first wait stops counting
 * at `next`: a second at least, and never past what a timer can wait (it
 * wakes early and waits again).
 */
export function untilDelay(next, t) {
  return Math.min(TIMER_MAX_MS, Math.max(1000, next - t));
}

/** The answer to `w` of `kind` (an action's op, or DISMISSED), its `ref` carried back. */
export function answerOf(w, kind, ref) {
  return { kind, answers: { channel: w.channel, seq: w.seq }, ...(ref ? { ref } : {}) };
}

/**
 * The person's waits, for the inbox: `list(now)`, each with what its record
 * offers once read (`detail`), `answer` and `open`. `fragments()` is their
 * list as it answered last, `me()` who they are; `changed()` draws again.
 */
export function createWaiting({ api, seg = encodeURIComponent, fragments, me, open, changed, now = () => Date.now() }) {
  const details = new Map();
  const answering = new Set();
  const errors = new Map();
  // an answer taken stays hidden until the list stops listing the wait
  const answered = new Set();

  async function read(w) {
    details.set(w.key, { loading: true });
    try {
      const page = await api("GET", `/api/f/${seg(w.name)}/channels/${seg(w.channel)}?after=${w.seq - 1}&limit=1`);
      const record = (page?.records ?? []).find((r) => r.seq === w.seq);
      details.set(w.key, record ? offered(record.body) : { open: "/", actions: [], ref: null, gone: true });
    } catch {
      details.delete(w.key);
      errors.set(w.key, LOAD_FAILED);
    }
    changed();
  }

  function answerable(w) {
    const d = details.get(w.key);
    return !!d && !d.loading && !d.gone;
  }

  function list(t = now()) {
    const all = waitsOn(fragments(), me(), t);
    const keys = new Set(all.map((w) => w.key));
    for (const k of [...answered]) if (!keys.has(k)) answered.delete(k);
    for (const k of [...details.keys()]) if (!keys.has(k)) details.delete(k);
    const shown = all.filter((w) => !answered.has(w.key));
    for (const w of shown) if (!details.has(w.key) && !errors.has(w.key)) read(w);
    return shown;
  }

  return {
    list,
    /** What `w`'s record offers: null while it is read. */
    detail: (w) => (details.get(w.key)?.loading ? null : details.get(w.key) ?? null),
    /**
     * Whether `w` may be answered: its record read and still kept, so an
     * answer carries back its `ref` (an app finds what it asked by that)
     * and names a question the platform can still check.
     */
    answerable: (w) => answerable(w),
    busy: (w) => answering.has(w.key),
    error: (w) => errors.get(w.key) ?? "",
    /** Whether `w`'s record could not be read: Try again (`retry`) reads it again. */
    unread: (w) => errors.get(w.key) === LOAD_FAILED && !details.has(w.key),
    /** The soonest a shown wait stops counting by the clock, or Infinity. */
    nextUntil: (t = now()) => Math.min(...list(t).map((w) => w.until ?? Infinity)),
    async answer(w, kind) {
      if (answering.has(w.key) || !answerable(w)) return false;
      const d = details.get(w.key);
      answering.add(w.key);
      errors.delete(w.key);
      changed();
      try {
        await api("POST", `/api/f/${seg(w.name)}/channels/${seg(w.channel)}`, { id: `wait:${w.channel}:${w.seq}`, body: answerOf(w, kind, d?.ref) });
        answered.add(w.key);
        return true;
      } catch (e) {
        errors.set(w.key, e?.message || "Couldn’t send your answer. Try again.");
        return false;
      } finally {
        answering.delete(w.key);
        changed();
      }
    },
    /** Opens where `w` says to look (its fragment's page until its record is read). */
    open: (w) => open(w.name, details.get(w.key)?.open ?? "/"),
    /** Reads `w`'s record again after a failed read. */
    retry(w) {
      errors.delete(w.key);
      read(w);
      changed();
    },
  };
}
