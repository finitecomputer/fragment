# telegram

The Telegram connector (docs/api.md, "An agent's doors": a hosted door), a
blessed connector template (decision 40; `blessed::CONNECTORS`): a chat
with its owner's agent that is also their direct messages with a bot of
their own. Its repo names the template; the platform's release serves the
rest. Its page is the chat's own (`site/index.html` and every file it
loads are the chat template's, linked, so no copy drifts from it). Its
owner's setup is a page of its own (`site/setup.html`), which Settings
opens in a dialog (Paul, 2026-11-07: the setup flow is in Settings), or,
where that frame can't sign in, in a tab.

- **Its owner's alone to edit.** As a connector, no one but its owner edits
  it, from its making: every other caller, its agent acting for its owner
  included, is at most a viewer here, so no one else sets its secrets,
  writes its pages, deploys its code or calls an operation of an
  editor's; nor does anyone else share it (no agent sets its visibility,
  members or invites, or holds its share link, whomever it acts for); and
  a fork, or any other code, makes it no door again, for good, and
  removes its secrets (its bot's token and webhook's secret are not the
  new code's to send). So no one but its owner, and Telegram, holds what
  makes its words theirs.
- **Made from Settings:** an agent's Set up, with no Telegram chat bound
  as that agent's door yet, makes one and binds it (below), then opens its
  setup page; with one, Set up opens that chat's.
- **Setup, its owner's, on its setup page:** the bot's token, pasted (from
  @BotFather), and the first time a webhook secret the browser makes,
  each set as this fragment's secret toward `api.telegram.org` (`PUT
  __secrets/{KEY}`: written, never read back, never through its code or
  a model); then `connect` checks the token (`getMe`) and points the
  bot's webhook at this chat's inbox (`setWebhook`, with the secret as
  its `secret_token`); the page names its attempt, and `state`'s
  `answered` lists the attempts Telegram answered lately, so a page sees
  its own come. The inbox takes a delivery only with that secret in
  Telegram's header (`fragment.json` `inbox`); only its owner may set it,
  so no one else can forge a delivery. One bot's token in two connectors:
  the second `connect` takes the bot's webhook from the first.
- **A bot from its owner's Vault** (FIN-463 F11: a finite.computer
  agent's bot, moved there on its owner's Yes): when the Vault holds a
  secret bound to this agent toward `api.telegram.org` alone, Settings
  names it to the setup page (`setup.html?vault=<name>`), which offers
  it before the paste: Use it asks Settings, which framed it, to lend it
  here as `TELEGRAM_BOT_TOKEN` (`vault-lend`: a page may not write a
  Vault, docs/secrets.md; the token stays in the Vault, bound to this
  chat, and the chat's own token of that name goes, as it would fill
  first) and `connect`s, the webhook's secret written first. It says so
  first (`hold`: `state`'s `held`), so a try cut short anywhere (the
  lend's answer lost, the connect not sent) is offered again, the dialog
  reopened too, and goes on from the token lent already (FIN-615, PR 12:
  a person's secret never moves). So the same bot talks in the same Telegram chat;
  pairing is still its one Start tap. Messages sent between the old agent
  stopping and pairing here are dropped (the account isn't paired yet), so
  the Vault offer line and the import report tell the owner to resend them
  and what didn't carry over (other approved users, groups and Telegram
  routines). Use another bot asks for a token.
  In a tab of its own (a frame that cannot sign in) there is no Settings
  to ask, so it asks for a token (docs/technical-debt-ledger.md).
- **Reconnecting** (the bot stopped, or another bot): Settings, Set up,
  New token, and the token pasted again. The webhook's secret is kept, so
  Telegram's deliveries still come in while a token it refused is put
  right; the same bot keeps its account paired, another forgets it.
- **When it stops working** (FIN-1294): a send Telegram refuses for good
  (its token revoked: 401; the bot blocked, or the account gone: 403;
  its chat not found: 400) ends `mirror`'s run, which returns saying so
  and keeps it as the door's trouble (`refused`, `state`'s `refused`,
  `applib/refusals.mjs`), never fails it: a held run counts toward
  pausing its triggers (five in ten minutes), and Telegram would refuse
  it again however often it was tried. Settings says the trouble under
  its agent's name ("Telegram refused your bot's token: set it up
  again."), until what mends it: a connect, for its token; Telegram
  delivering again from the paired chat, or a pairing, for the rest. `intake`'s own words to
  Telegram (a pairing's answers, a "not carried" note) are tried and
  never fail its run. Any other failure past the platform's tries (an
  outage) still holds its run, and five pause its triggers: Settings
  then says it is paused, with Resume, and its Set up resumes it too.
- **Pairing:** `pair` makes one pairing, single-use, for ten minutes, and
  the setup page offers both ways to answer it at once (Paul, 2026-12-18,
  FIN-1286): on a phone, its link, which opens the bot (`/start <nonce>`);
  on a computer, while their Telegram is on their phone, its six-digit
  code, which they send the bot (spaced or dashed as it is typed). Either
  way `propose` decides: the account that answers is proposed, and its
  owner confirms it on the setup page ("Yes, it's me": `confirm`, an
  owner's operation); No forgets it (`unpair`), and nothing is paired.
  Two accounts answering one pairing (a member who read its nonce or code
  in the inbox, racing the owner's own answer) propose no one, and the
  owner pairs again. A code can be guessed, so five wrong codes, from
  anyone, end the pairing; a link that isn't this pairing's is an earlier
  one's, and costs nothing. Telegram tells each answer what happened and
  what to do (confirm on the page; the code didn't match; too many tries;
  the code or link has expired), and a `/start` without the link (no
  Start shows in a chat its owner has had with the bot) where the code
  is. Only their own words answer a pairing: a forwarded link or code is
  someone else's. Anything else from an account not paired gets no answer,
  as before. Its numeric user and chat ids are bound; its name is only
  shown. Another bot's token forgets the account, and the updates it took.
- **The door:** Settings binds it to its agent as it makes it (`POST
  /api/f/{name}/door`: its owner, in person), which makes the agent a
  viewer here; its setup page reads `__door` only to say so when it is
  not bound. No page of it unlinks it for now (Paul, 2026-11-07:
  feature-limited is fine): Unpair stops what it relays. From then on
  `intake`, the inbox's trigger alone, publishes each direct message from
  the paired account here as their words to the agent (`job.door`: its
  `relayed`, `{via: "telegram", for, agent}`, `to` that agent), which the
  platform takes only from a connector its owner bound as that agent's
  door, while it runs this template unforked and the deployment allows
  `telegram`. Its words alone go as theirs: a message they forward, or
  send through an inline bot, is someone else's, so it goes with a first
  line of the connector's saying so and where Telegram says it came from
  (a user's name, a hidden sender's, a group's or channel's title and its
  signature, the bot's username: each on one line, at most 64
  characters), then its text with every line quoted (`> `), so none of it
  reads as theirs; a reply to another chat's message keeps their words
  theirs, after a line naming where the message came from and the part
  they quoted, quoted so. Only their own `/start` pairs.
- **Whole, as they sent it** (FIN-1294): a reply to a message of this
  chat, theirs or their agent's, quotes that message's record
  (`reply_to`, as the chat's own Reply does), so their agent's runtime is
  handed its words, and the chat shows the quote; the part of it they
  chose to quote, if any (from a rich message, as an agent's replies
  go, its rich texts' words), comes quoted after a line saying so. The
  connector remembers which record each Telegram message is (`said`: the
  message it relayed, with a digest of its words, and each message an
  agent's reply went in, as each goes; the newest 2,000), so a reply to
  one it never saw (before this release, a question, a pairing's answer)
  quotes nothing. A hidden link (`text_link`) keeps its address after
  its words, while the addresses fit beside every word (24 KiB). An edit
  (`edited_message`, one of the updates its webhook takes) reaches their
  agent as a message of its own, worded as every door words one
  (`applib/edited.mjs`) and quoting the message it edits; its words
  alone, never its file again. An edit with no words (a live location
  moving), or one that leaves its words as they were (its formatting
  changed), says nothing. A sticker (its emoji), a location or a
  place (with a map's link), a contact (name and number) and a roll of
  the dice reach the agent as a line of words.
- **What they send together is one message** (FIN-1294), as Hermes'
  own Telegram connector gathers it: a long paste Telegram's app splits,
  an album (Telegram sends each photo as a message of its own, the
  caption on one), a burst of photos, a text sent just before a file.
  Each message is a part of the chat's open batch, kept in its database
  (`gather`), its file kept as it comes (`kept`). A batch is of one kind:
  words join words, a burst its photos, an album its items, and a file
  claims the words sent just before it; a message whose run was slower
  than the next one's joins the batch of the message sent after it, in
  its place. Once quiet, a batch takes nothing more. The batch goes once nothing more has come for
  Hermes' quiet period and every file has come, as one message with
  every part's words (paragraphs, in Telegram's order) and files. Each part starts the quiet period again: words to 320
  characters wait 0.18 s, to 1,024 0.24 s, longer 1.5 s, and 2 s after a
  part of 4,000 or more (where Telegram splits a paste); an album 1.5 s;
  a burst of photos 0.8 s; a voice message or other file none of its
  own. The run of the part that opened it waits (`job.sleep`, a step
  that outlives a restart) and takes it (`take`). A batch carries at
  most what one message does (10 parts, 8 files, 30 KiB of words, one
  quoted message); a part past that, or of another kind, opens the next
  batch, which goes only once the one before it went (`went`; one a lost
  run left holds no one after 5 minutes). Another part's file still
  coming holds its batch a minute at most, and one later goes on its
  own; the leader's own file holds it while it comes (the platform's
  fetch, two minutes a try). A command goes at once, unless it starts a
  paste Telegram split. An edit is compared with the words its message
  will go with, if it has not gone yet.
- **Files in:** a photo, voice message, or document, video or audio file,
  they send the bot reaches their agent as a file attached in the chat
  does: the connector asks Telegram for it (`getFile`, then its file
  link, the token filled at the platform's egress) and keeps it as one of
  this chat's blobs (`job.fetch`'s `keep`, the platform hashing and
  storing it), then publishes the message with it as its `attachments`,
  its caption as its words (a photo is its largest size, as a JPEG; a
  voice message is named `voice.<ext>` in its audio type, `audio/ogg` by
  default, which Hermes transcribes through the model route as any voice
  memo). The agent's runtime gets it as any attachment, and the chat
  shows it. A file past Telegram's 20 MB (the most its Bot API hands a
  bot, below what a person may attach in the chat) is answered so in
  Telegram, with what to do instead, as is a video message (`video_note`)
  and anything else that is neither words, a file nor one of the kinds
  above (a poll, a game); none of it goes on.
- **Replies and files out:** `mirror` sends each reply an agent posts
  here (not its interim words), and what of its turns on `work`
  its owner hears, as `applib/turn-status.mjs` (the SimpleX connector's,
  every door's) takes and words it: each question it asks them (worded
  literally by `applib/question.mjs`), a turn that failed (as the chat's
  page says it: "Your agent could not finish: …"), and the platform's own
  card asking them (their credit, their accounts, a delete or a cap),
  which says to answer it in Finite, to the paired chat, while the door
  is open. A reply and a question in words go in Telegram's native
  Markdown (`sendRichMessage`); a question with buttons, a turn that
  failed and the platform's card go as plain text. A reply and a
  question answer the message their turn answers, as Telegram shows one
  (`reply_parameters`: `intake` keeps each relayed message's id under
  its turn's, the id `applib/turn-status.mjs` gives it; one from a chat
  no longer paired answers none). A reply goes whole: past a message's
  length, in marked parts cut where a reader would, a code block closed
  and opened again across a cut (`applib/parts.mjs`, Slack's too); a part
  Telegram refuses as formatted goes as plain text (`sendMessage`), in
  parts of its own. A `#` that starts a line's words (`#89`) goes
  escaped, since Telegram would show it as a heading, and a part with an
  email-shaped token goes with Telegram's link detection off, which would
  otherwise refuse the whole message (Hermes sends both so). A reply's
  files follow its words, each from this chat's blobs (its agent
  uploads them here) as the file of a Bot API upload (`job.fetch`'s
  `form`: the platform streams the blob to Telegram): a JPEG, PNG or WebP
  image up to 10 MB as a photo (`sendPhoto`, which Telegram compresses
  as it shows it), an Ogg Opus file as a voice message (`sendVoice`,
  played in the chat), an MP3 or M4A as an audio file (`sendAudio`,
  which takes those alone), as Hermes' own Telegram adapter sends them,
  and anything else (other audio too: a WAV or a FLAC), or a
  file Telegram will not take as its kind (an image too wide for a
  photo, a voice message from an account that takes none from bots), as
  a document with its name and type (`sendDocument`). At most
  8 go, as many as one message carries. A file past what a bot may send
  (50 MB), or one Telegram refuses, is named in a line after them, which
  says it is in the agent's chat in Finite. Their next message answers a
  question that takes words. While the agent works on a message relayed from Telegram,
  `typing` shows the bot typing there (Bot API `sendChatAction`, which
  Telegram shows for five seconds at most, so it is sent again every four)
  as the chat's page shows it working, whichever turn takes the message
  (its own, or one it answers in words): until `mirror` sends the agent's
  answer, its work here ends (a turn's end, an error or silence, with no
  turn after it), a newer message takes over, the account is unpaired, or
  about five minutes pass; a turn that starts meanwhile (the next one, a
  cut turn's continuation) shows it again. A message its agent never
  started on by then (asleep and not woken: out of credit, say) is said so, as the
  chat's page says it ("Your agent hasn't picked this up yet"), pointing
  to Finite, whose notices say why. Unlinked, or turned off by the deployment, nothing is
  relayed or sent (the inbox still keeps what Telegram delivers, as any
  inbox does); unlinked, Telegram is told so, and the agent stays a
  viewer of the chat, its words there going nowhere else.
- **Commands and its menu:** a line its owner types that starts with `/`
  and names a command on their agent's menu (`/usage`, `/model opus`,
  `/stop`, or `/usage@<bot>`; `applib/command.mjs`) goes as that command
  (a `command` record, relayed), as typed in the chat; anything else
  starting with `/` (a command off the menu, another bot's) is words, as
  is a forwarded one. The agent's menu, as it posts it (a `commands`
  record on `work`, once a life as it first runs in the chat), is the
  bot's `/` menu in Telegram (`setMyCommands`), less a name Telegram
  won't take (one with a `-`, which still runs typed); until its agent
  has run once here there is no menu, and a `/` line is words.
- **Buttons:** a question's options go as Telegram buttons under its
  words (an inline keyboard; `ask`), one plain `sendMessage` answering
  the message its turn answers (its words past 4,096 cut, said so: its
  buttons need the one message), and a tap on one by the paired
  account answers it as tapping it in the chat does (a `prompt_response`,
  relayed), Telegram showing "Sent: <its label>"; choices too long for a
  button are numbered, each in full in the question; a question that also
  takes words says so, and their next message answers it. Once the
  question closes, however it was answered, its buttons go; a tap on one
  still shown says it was answered or expired, and a tap from anyone else
  answers nothing. A question with an option done on the agent's
  computer goes in words, as before.
- **What Telegram sends it:** its webhook takes the updates one list in
  `app.mjs` names (`UPDATES`), at the inbox the platform says
  (`job.inbox`), with its secret filled at the platform's egress. A
  connection whose webhook was set with another list (a release before)
  is set again at the first update or reply after (`subscribe`), once,
  while Telegram's webhook is still its own inbox; one Telegram has
  elsewhere (the same bot's other connector, a service its owner moved
  it to) is left there, and its questions go in words until its owner
  connects again.
- **What its agent takes:** its owner's commands and taps go to their
  agent only as its bridge says it takes them (its menu's `relays`); a
  bridge from before them (a computer not restarted since) gets their
  `/` lines as words, its questions go in words, a tap is told to
  answer in the chat, and the bot's `/` menu is none.
- **Marked so:** its setup page and Settings tag it "Experimental" and "Less secure" (Paul,
  2026-10-31), the latter literally: Telegram's servers read its messages,
  where SimpleX's (tagged "Secure" in Settings) are end to end.
- **What it is not:** end-to-end encrypted (Telegram's servers, and the
  platform, carry its words and files), a group bot, or a carrier of
  video messages. Telegram
  topics, several chats per connector, come later: each connector chat is
  its own door.
