// A turn's id, as a door's connector knows it from the message it relayed
// (docs/chat-records.md, "Turns": the agent's, of the record that started
// it), so the replies of that turn go back where its message came from.
// Shared by every connector that answers where it heard, one file
// (templates/telegram's is a link to templates/slack's).

const sha24 = async (s) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)))].map((b) => b.toString(16).padStart(2, "0")).join("").slice(0, 24);

/// The turn `agent` (its fragment's name) starts of the record at `seq` of
/// `fragment`'s `chat`.
export const turnOf = (agent, fragment, seq) => sha24(`${agent}|${fragment}/chat/${seq}`);

/// The turn a restart's cut makes of `turn` (docs/chat-records.md,
/// "Turns"; the bridge continues a turn once): its replies go where its do.
const CONTINUATIONS = 1;
export async function continuations(turn) {
  const out = [];
  for (let t = turn; out.length < CONTINUATIONS; ) out.push((t = await sha24(`continue\0${t}`)));
  return out;
}
