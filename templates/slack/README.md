# slack

The Slack connector (docs/api.md, "An agent's doors": a hosted door), a
blessed connector template (decision 40; `blessed::CONNECTORS`): a chat
of its owner's that is also their agent's own Slack app (FIN-508, Paul's
decisions of 2026-11-16: an app an agent, one chat a workspace, a session
a room, anyone in a room may ask). Its page is the chat's own (its site's
files are the chat template's, linked); its owner's setup is a page of its
own (`site/setup.html`), which Settings opens in a dialog, or, where that
frame can't sign in, in a tab. Its rules as a connector are Telegram's
(templates/telegram/README.md): its owner's alone to edit, made and bound
from Settings, its secrets theirs, a fork no door again.

- **Setup, its owner's, on its setup page:**
  - Create the app: a link to Slack's "create an app from a manifest"
    (`setup.js` `manifest`), filled in with the agent's name, the scopes
    below, and this chat's inbox as the app's Request URL (where outside
    senders reach it: a self-hosted box's public inbox, `me().inbox`, else
    the platform) for
    `app_mention` and `message.im`. Its owner picks the workspace and
    installs it (a workspace that needs an admin's approval asks one).
    Slack's free plan installs at most 10 apps. Socket Mode stays off:
    its events come to the Request URL, so it has no app-level token.
  - Its signing secret (Basic Information → App Credentials, where Slack
    opens the app it made) and bot token (OAuth & Permissions → Bot User
    OAuth Token, once installed), pasted, each field saying where it is.
    A value of another kind is refused as it's pasted, saying which it
    is and where the right one is (FIN-943: an app-level token, `xapp-`,
    pasted as the signing secret). Each is set as this fragment's secret
    toward `slack.com` (`PUT __secrets/{KEY}`: written, never read back,
    never through its code or a model). `connect` checks the token
    (`auth.test`) and keeps its workspace and bot user.
  - Slack's check of the Request URL: the inbox takes a delivery only
    signed by the signing secret (`fragment.json` `inbox`, `hmac`), and
    answers Slack's `url_verification` with its challenge (`handshake`).
    Slack may check before the secret is here: the page says, until a
    signed delivery comes (`state.verified`), to press Retry by the
    Request URL in the app's Event Subscriptions.
  - Pairing: `pair` makes a code (`pair <16 hex>`, single use, ten
    minutes) that its owner sends the bot in a Slack DM; the account that
    sends it is proposed, and its owner confirms it on the page. Two
    accounts sending one code propose no one. Its user and DM ids are
    bound; its name is only shown. Another workspace's or bot's token
    forgets the account, and everything it remembered.
- **Scopes:** `app_mentions:read`, `chat:write`, `im:history` (what it
  takes and says), `channels:history`, `groups:history` (a channel's
  context), `channels:read`, `groups:read`, `users:read` (rooms' and
  people's names), `reactions:write` (👀).
- **What comes in** (`intake`, the inbox's trigger alone): a message that
  mentions the bot in a channel it was added to, or a DM, from a person
  of the workspace it connected to; never a bot's (its own included), an
  edit, a deletion or another subtype. Each message once (`seen`, by its
  channel and `ts`: Slack sends again until it hears a 2xx, and a DM's
  mention twice). While the door is open (`job.door`), it is published
  here to the agent (docs/chat-records.md, "A message heard in a room"):
  - its paired owner's DM, relayed with `ownerDm: true` in the chat's own
    conversation. The sender and DM must both match the pairing.
  - its owner's words in a channel, a relayed message with its `room`;
  - anyone else's, as someone heard (`heard: {via: "slack", from: <user
    id>, name}`), in its `room` (a channel, `#name`, or their DM, `DM`).
  A channel's message comes with what was said there just before
  (`context`: in a thread its earlier replies, otherwise the channel's
  latest; at most 20 lines, 600 characters each, 16 KiB in all; a
  thread's read up to its first 100 replies), less the
  bot's own words and the messages that mentioned it, which the room's
  conversation has. Slack's mentions and links are said by name.
  👀 goes on the message as it is taken.
- **Who may ask, and the cap:** anyone in a room the bot is in, and anyone
  who DMs it, on its owner's computer and credits. Others' messages in a
  room are taken at most 30 an hour (`ROOM_TURNS_PER_HOUR`); past them,
  the first says once that the agent is resting, and the rest are left
  until the hour turns. Its owner's are never counted. Its owner pauses
  it all as any fragment's runs pause, or unlinks it.
- **When it stops working** (FIN-1294): a post Slack refuses for good
  (its token: `invalid_auth`, `token_revoked`, `account_inactive`, …; a
  room that won't take it: `not_in_channel`, `channel_not_found`,
  `is_archived`) ends `mirror`'s run, which returns saying so and keeps
  it as the door's trouble (`refused`, `state`'s `refused`,
  `applib/refusals.mjs`, Telegram's), never fails it, so its triggers are
  never paused for it. Settings says it under its agent's name until
  what mends it: a connect, for its token; what Slack delivers next
  from that room, for a room's. A pairing's answers are tried and never fail `intake`'s
  run. Anything else past the platform's tries still holds its run, and
  five in ten minutes pause its triggers: Settings then says it is
  paused, with Resume, and its Set up resumes it too.
- **What goes out** (`mirror`, each reply its bound agent posts here,
  not interim): in the thread of the message its turn answers (`took`,
  kept as its record is published: the turn's id is the record's); a
  reply whose turn it doesn't know, in its `room`, or else its owner's
  DM. As Markdown (`markdown_text`), whole: a reply past Slack's 12,000
  characters goes in marked parts, cut where a reader would
  (`applib/parts.mjs`, Telegram's too); any file stays in this chat.
  What of its turns on `work` Slack hears is taken and worded by
  `applib/turn-status.mjs`, every connector's. A question the agent asks
  its owner (worded by `applib/question.mjs`) goes only to their paired
  DM, never to a room or anyone else's DM, even when its turn was asked
  in a room; with no account paired it stays in Finite. Their words in
  that DM answer only a question asked there, so one from a room's turn
  says to answer it on the card in Finite; the turn's reply still goes
  where it was asked. One asking anyone else stays here. A turn's end
  takes its message's 👀 off, and one that failed says so in its thread,
  by the bot's name ("juniper could not finish: …"), or else in its
  owner's DM. The platform's own card asking its owner (their credit,
  their accounts, a delete or a cap) goes to their DM, saying to answer
  it in Finite.
- **Remembered, each bounded:** messages taken (2000), names (2000, a
  day each), turns' threads (1000), and each room's count this hour.

Slack carries it all as plain text to and from its servers, and everyone
in a room reads what the agent says there. Text only, for now. Not built
yet: edits and deletions, files in or out, the agent speaking first in a
room, Slack Connect and Enterprise Grid, and the app's own picture (its
owner sets it in Slack). On a self-hosted stack, whose platform Slack
can't reach, only with its public inbox on (docs/self-host.md): its
Request URL is there.
