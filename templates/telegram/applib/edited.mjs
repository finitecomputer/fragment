// A message its sender edited, as a door relays it to their agent. A turn
// that has run is never rewritten (docs/bridge.md), so an edit is a message
// of its own that says it corrects an earlier one; the door names that one
// as the message it quotes (`reply_to`, docs/chat-records.md) when it knows
// it, so the agent reads the words before and after. In the voice of the
// one who said it, as a door's other marks are ("Its words … are not
// mine"). One wording for every door that relays edits (Telegram's
// `edited_message` first; Slack's `message_changed` can take it as it is),
// so an agent reads a correction the same way whichever door it came by.

// `text`, the edited message's words now, as `door` (its name: "Telegram")
// relays it.
export function edited(door, text) {
  return `[${door}: I edited an earlier message. It now says:]\n${text}`;
}
