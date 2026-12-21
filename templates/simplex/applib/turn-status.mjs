// What a door tells its owner's chat app of its agent's turns, beyond
// its replies: the records on `work` that a chat's page shows and no chat
// app sees, which left the person there waiting with no word (FIN-489,
// FIN-1294). Shared by every connector, one file (templates/telegram's
// and templates/slack's are links to templates/simplex's), as
// question.mjs is.
//
// - A question of its agent's to its owner (`turn.prompt`): worded by
//   question.mjs.
// - A turn that ended (`turn.end`): the door's sign that the agent works
//   (Telegram's typing, Slack's 👀) stops, and one that failed says so in
//   the chat page's words ("… could not finish: <why>").
// - The platform's own card asking its owner (`ask`: their credit, their
//   accounts, a delete or a cap; docs/api.md, "One ask"), which only
//   Finite answers: said so, and what it asks.
// - A turn that started (`turn.start`), for a door that says when its
//   agent hasn't picked a message up (`NOT_PICKED_UP`, the chat page's
//   line).
// - A question that closed (`turn.prompt.closed`) and its agent's menu
//   (`commands`), for a door that shows buttons and a menu (Telegram):
//   taken here as its agent's, worded by that door.
//
// Whose record it is is decided here, once, for every door: its bound
// agent's own records, and the card the platform writes as the fragment
// itself (whose key a triggered run acts as: `job.principal`), never
// another member's.
import { asked } from "./question.mjs";

/// What a door says of a message its agent has not started on in the
/// time it shows it working, as the chat's page says it.
export const NOT_PICKED_UP = "Your agent hasn't picked this up yet. Open its chat in Finite to see why.";

const sha24 = async (s) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)))].map((b) => b.toString(16).padStart(2, "0")).join("").slice(0, 24);

/// A turn's id, as docs/chat-records.md defines it: the agent's, of the
/// record on `chat` that started it.
export const turnOf = (agent, fragment, seq) => sha24(`${agent}|${fragment}/chat/${seq}`);

/// The turns a restart's cut makes of `turn` (docs/chat-records.md,
/// "Turns"; the bridge continues a turn once): its records go where its
/// do.
const CONTINUATIONS = 1;
export async function continuations(turn) {
  const out = [];
  for (let t = turn; out.length < CONTINUATIONS; ) out.push((t = await sha24(`continue\0${t}`)));
  return out;
}

/// The turns of the message at `seq` of `chat`, its own and its
/// continuation's.
export async function turnsOf(agent, fragment, seq) {
  const turn = await turnOf(agent, fragment, seq);
  return [turn, ...(await continuations(turn))];
}

/// How a turn ended, in its owner's app: words when it failed, as the
/// chat's page says it, of the agent as `name` (a room's people know it by
/// its bot's); none for one that ended as asked (`idle`) or was stopped.
export function ended(body, name = "Your agent") {
  if (body?.kind !== "turn.end" || body.outcome !== "error") return null;
  const why = typeof body.error === "string" ? body.error.trim().replace(/[\s.]+$/u, "") : "";
  return why ? `${name} could not finish: ${why}.` : `${name} could not finish.`;
}

const dollars = (micros) => (Number.isInteger(micros) ? `$${(micros / 1e6).toFixed(micros % 1e6 ? 2 : 0)}` : "the default");

/// The platform's card, in its owner's app: what it asks, as the chat's
/// page says it, and that it is answered in Finite alone.
export function waiting(body) {
  const title = typeof body?.title === "string" && body.title ? body.title : typeof body?.fragment === "string" ? body.fragment : "";
  const named = title ? `“${title}”` : "an app";
  const where = body?.elsewhere === true ? " in another chat" : "";
  const wants = {
    accounts: `use your accounts${where}`,
    spend: `spend your credit${where}`,
    delete: `delete ${named}`,
    cap: `set ${named}'s cap to ${dollars(body?.micros)}`,
  }[body?.what];
  const asks = wants ? `: it wants to ${wants}` : "";
  return `Your agent is waiting for your OK in Finite${asks}. Answer it on the card in its chat there.`;
}

/// What a record on `work` is to a door bound as `door` (`job.door`), its
/// run acting as `self` (`job.principal`), its agent called `name` where
/// it says how a turn ended: `{kind, turn?, text}`, or `{why}` it is
/// nothing of its door's.
/// - `question`: its agent's question to its owner (`text`, question.mjs's).
/// - `start`: its agent's turn `turn` started.
/// - `end`: its agent's turn `turn` ended; `text` says how, or is null.
/// - `ask`: the platform's card asking its owner for its agent (`text`).
/// - `closed`: its agent's question `turn` closed, for a door that shows
///   its choices as buttons (Telegram's), which go then.
/// - `menu`: its agent's menu, for a door that shows one (Telegram's `/`).
export function onWork(record, door, self, name) {
  const b = record?.body;
  if (b?.kind === "ask") {
    if (typeof self !== "string" || record.principal !== self) return { why: "not the platform's card" };
    if (b.agent !== door.to) return { why: "not its bound agent's" };
    if (b.asks !== door.relayed?.for) return { why: "it asks someone else" };
    return { kind: "ask", text: waiting(b) };
  }
  if (record?.principal !== door.to) return { why: "not its bound agent's" };
  if (b?.kind === "commands") return { kind: "menu" };
  if (typeof b?.turn !== "string") return { why: "not a turn's" };
  switch (b.kind) {
    case "turn.prompt": {
      const text = asked(b);
      if (!text) return { why: "not a question" };
      if (b.asks !== door.relayed?.for) return { why: "it asks someone else" };
      return { kind: "question", turn: b.turn, text };
    }
    case "turn.start":
      return { kind: "start", turn: b.turn };
    case "turn.end":
      return { kind: "end", turn: b.turn, text: ended(b, name) };
    case "turn.prompt.closed":
      return { kind: "closed", turn: b.turn };
    default:
      return { why: "nothing its door tells" };
  }
}
