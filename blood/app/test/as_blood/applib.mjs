// The connectors' shared code (templates/*/applib) as its Blood port has it
// (fragments/applib, its test app), under the JavaScript's names: what a
// test that imports one of those modules gets where there is an applib.wasm.
import { App, plainly } from "../../js/app.mjs?name=applib";

const OPS = ["parts", "prose", "asked", "buttoned", "ended", "waiting", "onWork", "turnOf", "continuations", "menuOf", "typed", "relaysOf", "edited"];
for (const op of OPS) plainly.add(op);
const app = new App({ storage: { transactionSync: (f) => f() } }, {});
const ask = (op, input) => app[op](input, {});
const text = (v) => (typeof v === "string" ? v : null);

export const parts = (s, max) => ask("parts", { text: s, max });
/** Its function is the caller's: Blood marks each line that is prose. */
export const prose = (s, fn) => ask("prose", { text: s }).split("\n").map((l) => (l.startsWith("\u0001") ? fn(l.slice(1)) : l)).join("\n");
export const asked = (body) => ask("asked", { body }) ?? null;
export const buttoned = (body) => ask("buttoned", { body }) ?? null;
export const ended = (body, name) => ask("ended", { body, name }) ?? null;
export const waiting = (body) => ask("waiting", { body });
export const onWork = (record, door, self, name) => ask("onWork", { record: record ?? null, door, me: text(self), name });
export const turnOf = async (agent, fragment, seq) => ask("turnOf", { agent, fragment, seq });
export const continuations = async (turn) => ask("continuations", { text: turn });
export const menuOf = (body, poster) => ask("menuOf", { body, poster }) ?? null;
export const typed = (s, menu, bot) => ask("typed", { text: s, menu: menu.map((c) => ({ name: c.name, description: "" })), bot: text(bot) }) ?? null;
export const relaysOf = (body) => ask("relaysOf", { body });
export const edited = (door, s) => ask("edited", { text: s, door });
export { NOT_PICKED_UP } from "../../../../templates/simplex/applib/turn-status.mjs?js";
