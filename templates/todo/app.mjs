// The todo app: one method per operation in fragment.json, over the app's
// own SQLite. Mutations are synchronous; what should happen next (a line in
// the activity feed) they publish, and the platform appends it once the
// mutation commits.
//
// Asking someone to do a todo is a wait (docs/api.md, "Waiting on you"):
// `ask` publishes one on `asks` about that todo (its `ref`), which their
// notifications show with Done and Dismiss. Their answer is their own post
// there, which only they may make, and the channel's triggers run `done` or
// `dismissed` on it. A todo has one ask at most: its asker may ask again,
// which replaces it, or take it back. What the app keeps of an ask (`asks`)
// is only what it needs to act on an answer: whom it asked, and its wait's
// place in the channel (`asked`, the channel's trigger), which the page
// answers when whom it asks ticks the todo.
import { DurableObject } from "cloudflare:workers";

const LIST_MAX = 500;
// fragment_proto::waiting's kinds
const WAITING = "waiting";
const WAITING_DONE = "waiting.done";

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.sql.exec(`CREATE TABLE IF NOT EXISTS todos (
      id INTEGER PRIMARY KEY AUTOINCREMENT, text TEXT NOT NULL, done INTEGER NOT NULL DEFAULT 0, at INTEGER NOT NULL)`);
    // each todo's open ask, as `asks` lists each poster's newest wait about it
    ctx.storage.sql.exec(`CREATE TABLE IF NOT EXISTS asks (
      todo INTEGER PRIMARY KEY, by TEXT NOT NULL, who TEXT NOT NULL, at INTEGER NOT NULL, seq INTEGER)`);
  }

  add({ text }, call) {
    const { id } = this.ctx.storage.sql
      .exec("INSERT INTO todos (text, at) VALUES (?, ?) RETURNING id", text, Date.now())
      .one();
    call.publish("activity", { did: "added", id, text, by: call.principal });
    return { id };
  }

  toggle({ id }, call) {
    const todo = this.#get(id);
    const done = todo.done ? 0 : 1;
    this.ctx.storage.sql.exec("UPDATE todos SET done = ? WHERE id = ?", done, id);
    // done by whoever asked it: their ask waits no more
    if (done && this.#askOf(id)?.by === call.principal) this.#takeBack(call, id);
    call.publish("activity", { did: done ? "finished" : "reopened", id, text: todo.text, by: call.principal });
    return { id, done: done === 1 };
  }

  remove({ id }, call) {
    const todo = this.#get(id);
    this.ctx.storage.sql.exec("DELETE FROM todos WHERE id = ?", id);
    // the caller's own ask about it waits no more; anyone else's stays
    // theirs to take back, and its answer then finds nothing to do
    if (this.#askOf(id)?.by === call.principal) this.#takeBack(call, id);
    call.publish("activity", { did: "removed", id, text: todo.text, by: call.principal });
    return { id };
  }

  // A wait on `who` about todo `id`: its asker asking again replaces theirs,
  // and another member's ask of it stands till it is answered or taken back.
  ask({ id, who, from }, call) {
    if (call.principal.startsWith("anon:")) throw new Error("sign in to ask someone");
    if (who === call.principal) throw new Error("you can't ask yourself: choose someone else on this list");
    const todo = this.#get(id);
    if (todo.done) throw new Error("that todo is done already");
    const was = this.#askOf(id);
    if (was && was.by !== call.principal) throw new Error("someone on this list asked about it already");
    this.ctx.storage.sql.exec(
      "INSERT INTO asks (todo, by, who, at) VALUES (?, ?, ?, ?) ON CONFLICT (todo) DO UPDATE SET who = excluded.who, at = excluded.at, seq = NULL",
      id, call.principal, who, Date.now(),
    );
    // `from` is the asker's own word for themselves, as their page says it
    call.publish("asks", {
      kind: WAITING,
      asks: who,
      title: todo.text,
      text: `${from} asked you to do this.`,
      open: "/",
      actions: [{ label: "Done", op: "done" }],
      ref: String(id),
    }, WAITING);
    // whom it asks is members' to read (`list`), never the public activity's
    call.publish("activity", { did: "asked someone to do", id, text: todo.text, by: call.principal });
    return { id, who };
  }

  take_back({ id }, call) {
    if (this.#askOf(id)?.by !== call.principal) return { taken: false };
    this.#takeBack(call, id);
    return { taken: true };
  }

  // The wait `ask` published, appended (the `asks` channel's trigger, its
  // record the input): its place, which the page answers it by. A late
  // trigger of one asked again before it never moves the place back.
  asked({ record }) {
    const body = record?.body;
    if (record?.channel !== "asks" || body?.kind !== WAITING || typeof body.ref !== "string" || !/^\d{1,15}$/.test(body.ref) || !Number.isInteger(record.seq)) return { kept: false };
    const kept = this.ctx.storage.sql
      .exec("UPDATE asks SET seq = MAX(COALESCE(seq, 0), ?) WHERE todo = ? AND by = ? AND who = ? RETURNING todo", record.seq, Number(body.ref), record.principal, body.asks)
      .toArray();
    return { kept: kept.length === 1 };
  }

  // Whom an ask asks answered Done (the `asks` channel's trigger, its
  // record the input): the platform took the post from them alone, and the
  // ask it names must be one of them still. Anyone who may call this
  // directly could mark a todo done with `toggle` anyway.
  done({ record }, call) {
    const ask = this.#answered(record);
    if (!ask) return { done: false };
    const todo = this.ctx.storage.sql.exec("SELECT id, text FROM todos WHERE id = ?", ask.todo).toArray()[0];
    this.ctx.storage.sql.exec("DELETE FROM asks WHERE todo = ?", ask.todo);
    if (!todo) return { done: false };
    this.ctx.storage.sql.exec("UPDATE todos SET done = 1 WHERE id = ?", todo.id);
    call.publish("activity", { did: "finished", id: todo.id, text: todo.text, by: record.principal });
    return { done: true, id: todo.id };
  }

  dismissed({ record }) {
    const ask = this.#answered(record);
    if (ask) this.ctx.storage.sql.exec("DELETE FROM asks WHERE todo = ?", ask.todo);
    return { forgot: !!ask };
  }

  // the newest LIST_MAX todos, oldest first as the page shows them: a
  // query's answer is bounded like everything else, and what is new is
  // what someone just added
  // and the asks open on them, to members alone: who asked whom is no
  // visitor's to read
  list(_input, call) {
    const todos = this.ctx.storage.sql
      .exec("SELECT id, text, done FROM (SELECT id, text, done FROM todos ORDER BY id DESC LIMIT ?) ORDER BY id", LIST_MAX)
      .toArray();
    const asks = call.role === "public" ? [] : this.ctx.storage.sql.exec("SELECT todo, by, who, seq FROM asks ORDER BY todo").toArray();
    return { todos: todos.map((t) => ({ ...t, done: t.done === 1 })), asks };
  }

  #askOf(id) {
    return this.ctx.storage.sql.exec("SELECT todo, by, who, seq FROM asks WHERE todo = ?", id).toArray()[0] ?? null;
  }

  // the caller's ask about todo `id` taken back: forgotten, and its wait
  // replaced by the record about it that asks no one
  #takeBack(call, id) {
    this.ctx.storage.sql.exec("DELETE FROM asks WHERE todo = ?", id);
    call.publish("asks", { kind: WAITING_DONE, ref: String(id) }, WAITING_DONE);
  }

  // The ask an answer's record names by its `ref`, if it asks the answer's
  // poster and the wait it answers is that ask's (one the app has not
  // learned the place of yet, any): the one check that matters, since
  // whoever answers could send any `ref`, or answer a wait taken back.
  #answered(record) {
    const body = record?.body;
    if (record?.channel !== "asks" || !Number.isInteger(body?.answers?.seq) || typeof body.ref !== "string" || !/^\d{1,15}$/.test(body.ref)) return null;
    return this.ctx.storage.sql.exec("SELECT todo FROM asks WHERE todo = ? AND who = ? AND (seq IS NULL OR seq = ?)", Number(body.ref), record.principal, body.answers.seq).toArray()[0] ?? null;
  }

  #get(id) {
    const todo = this.ctx.storage.sql.exec("SELECT id, text, done FROM todos WHERE id = ?", id).toArray()[0];
    if (!todo) throw new Error(`no todo ${id}`);
    return todo;
  }
}
