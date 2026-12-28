// The todo app: one method per operation in fragment.json, over the app's
// own SQLite. Mutations are synchronous; what should happen next (a line in
// the activity feed) they publish, and the platform appends it once the
// mutation commits.
//
// Asking someone to do a todo is a wait (docs/api.md, "Waiting on you"):
// `ask` publishes one on `asks`, which their notifications show with Done
// and Dismiss. Their answer is their own post there, which only they may
// make, and the channel's triggers run `done` or `dismissed` on it. One ask
// a member, as the channel lists one wait a poster: asking again replaces
// it. What the app keeps of an ask (`asks`) is only what it needs to act on
// an answer: which todo, and whom it asked.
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
    // each member's open ask, as `asks` lists each poster's newest wait
    ctx.storage.sql.exec(`CREATE TABLE IF NOT EXISTS asks (
      id INTEGER PRIMARY KEY AUTOINCREMENT, by TEXT NOT NULL UNIQUE, who TEXT NOT NULL, todo INTEGER NOT NULL, at INTEGER NOT NULL)`);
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
    call.publish("activity", { did: done ? "finished" : "reopened", id, text: todo.text, by: call.principal });
    return { id, done: done === 1 };
  }

  remove({ id }, call) {
    const todo = this.#get(id);
    this.ctx.storage.sql.exec("DELETE FROM todos WHERE id = ?", id);
    // the caller's own ask about it waits no more; anyone else's stays
    // theirs to take back, and its answer then finds nothing to do
    if (this.#askBy(call.principal)?.todo === id) this.#takeBack(call);
    call.publish("activity", { did: "removed", id, text: todo.text, by: call.principal });
    return { id };
  }

  // A wait on `who` about todo `id`, in place of the caller's last.
  ask({ id, who, from }, call) {
    if (call.principal.startsWith("anon:")) throw new Error("sign in to ask someone");
    if (who === call.principal) throw new Error("you can't ask yourself: choose someone else on this list");
    const todo = this.#get(id);
    if (todo.done) throw new Error("that todo is done already");
    this.ctx.storage.sql.exec("DELETE FROM asks WHERE by = ?", call.principal);
    const { id: ask } = this.ctx.storage.sql
      .exec("INSERT INTO asks (by, who, todo, at) VALUES (?, ?, ?, ?) RETURNING id", call.principal, who, id, Date.now())
      .one();
    // `from` is the asker's own word for themselves, as their page says it
    call.publish("asks", {
      kind: WAITING,
      asks: who,
      title: todo.text,
      text: `${from} asked you to do this.`,
      open: "/",
      actions: [{ label: "Done", op: "done" }],
      ref: String(ask),
    }, WAITING);
    // whom it asks is members' to read (`list`), never the public activity's
    call.publish("activity", { did: "asked someone to do", id, text: todo.text, by: call.principal });
    return { id, who };
  }

  take_back(_input, call) {
    if (!this.#askBy(call.principal)) return { taken: false };
    this.#takeBack(call);
    return { taken: true };
  }

  // Whom an ask asks answered Done (the `asks` channel's trigger, its
  // record the input): the platform took the post from them alone, and the
  // ask it names must be one of them still. Anyone who may call this
  // directly could mark a todo done with `toggle` anyway.
  done({ record }, call) {
    const ask = this.#answered(record);
    if (!ask) return { done: false };
    const todo = this.ctx.storage.sql.exec("SELECT id, text FROM todos WHERE id = ?", ask.todo).toArray()[0];
    this.ctx.storage.sql.exec("DELETE FROM asks WHERE id = ?", ask.id);
    if (!todo) return { done: false };
    this.ctx.storage.sql.exec("UPDATE todos SET done = 1 WHERE id = ?", todo.id);
    call.publish("activity", { did: "finished", id: todo.id, text: todo.text, by: record.principal });
    return { done: true, id: todo.id };
  }

  dismissed({ record }) {
    const ask = this.#answered(record);
    if (ask) this.ctx.storage.sql.exec("DELETE FROM asks WHERE id = ?", ask.id);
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
    const asks = call.role === "public" ? [] : this.ctx.storage.sql.exec("SELECT id, todo, by, who FROM asks ORDER BY id").toArray();
    return { todos: todos.map((t) => ({ ...t, done: t.done === 1 })), asks };
  }

  #askBy(principal) {
    return this.ctx.storage.sql.exec("SELECT id, todo FROM asks WHERE by = ?", principal).toArray()[0] ?? null;
  }

  // the caller's ask taken back: forgotten, and its wait replaced
  #takeBack(call) {
    this.ctx.storage.sql.exec("DELETE FROM asks WHERE by = ?", call.principal);
    call.publish("asks", { kind: WAITING_DONE }, WAITING_DONE);
  }

  // The ask an answer's record names by its `ref`, if it asks the answer's
  // poster: the one check that matters, since whoever answers could send
  // any `ref`.
  #answered(record) {
    const body = record?.body;
    if (record?.channel !== "asks" || !body?.answers || typeof body.ref !== "string" || !/^\d{1,15}$/.test(body.ref)) return null;
    return this.ctx.storage.sql.exec("SELECT id, todo FROM asks WHERE id = ? AND who = ?", Number(body.ref), record.principal).toArray()[0] ?? null;
  }

  #get(id) {
    const todo = this.ctx.storage.sql.exec("SELECT id, text, done FROM todos WHERE id = ?", id).toArray()[0];
    if (!todo) throw new Error(`no todo ${id}`);
    return todo;
  }
}
