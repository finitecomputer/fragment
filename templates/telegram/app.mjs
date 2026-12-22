// The Telegram connector (docs/api.md, "An agent's doors": a hosted door).
// A chat that is also its owner's direct messages with their own bot:
//
// - Its owner, in person, gives the bot's token and a webhook secret from
//   the page (`__secrets`, never this code's), then `connect` checks the
//   token (getMe) and points the bot's webhook at this chat's inbox, which
//   takes a delivery only with that secret in Telegram's header
//   (fragment.json `inbox`).
// - `pair` makes one pairing, for ten minutes, answered either way: its
//   single-use link (`/start <nonce>`), which a phone with Telegram opens,
//   or its six-digit code, which its owner sends the bot from their phone
//   while they set it up on a computer. The Telegram account that answers
//   it is proposed, and its owner confirms it on the page (`confirm`): its
//   numeric user and chat ids are bound, its name only shown.
// - `intake` (the inbox's trigger alone) takes a direct message from that
//   account and publishes it here as its owner's words to their agent
//   (`job.door`'s `relayed`, `to` that agent), which the platform takes
//   only while its owner has bound this chat as that agent's `telegram`
//   door. A message they forward, or send through an inline bot, is not
//   their words: it goes marked so (`marked`), its text quoted. Its words
//   keep their hidden links (`linked`); a sticker, a place, a contact or a
//   roll of the dice goes as words (`described`). A reply to a message of
//   this chat quotes that message's record (`reply_to`, as the chat's own
//   Reply does: `said` remembers which record each Telegram message is),
//   and an edit (`edited_message`) goes as a correction of the message it
//   edits (applib/edited.mjs). A photo, voice message or file they send
//   (`fileOf`) is kept as one of this chat's blobs first, as a file
//   attached in the chat is, and goes as the message's attachment, its
//   caption its words; one too big, or of a kind it does not carry, is
//   answered so there. What they send together (an album, a text just
//   before a photo, a long paste Telegram splits) goes as one message: a
//   batch, gathered until it has been quiet a moment (`gather`). A line
//   of theirs that starts with `/` and names a command on their agent's
//   menu (`/usage`, `/model opus`, `/stop`: applib/command.mjs) is that
//   command, as typed in the chat; any other line is words. A tap on one of a question's buttons (`tapped`) answers
//   it, as pressing it in the chat does.
// - `mirror` (each reply an agent posts here, and what of its turns on
//   `work` its owner hears: its questions, a turn's start and end, and the
//   platform's own card asking them, as applib/turn-status.mjs takes and
//   words each) sends it to that account, while the door is open. A
//   reply, and a question, answers the message its turn answers (`took`,
//   kept as `intake` publishes it): a reply's words, whole (`say`, in
//   parts past a message's length), then each of its files (`sendFile`),
//   from this chat's blobs, as Telegram shows it (a photo, a voice
//   message, an audio file, or a document by its name); one that cannot
//   go is said so, in a line after them. A question's choices go as
//   buttons (`ask`), which go once it closes, however it was answered;
//   their next message answers a question that takes words. The agent's
//   menu, as it posts it, is the bot's `/` menu (`setMenu`). A
//   refusal Telegram would give again however often it is asked (its
//   bot's token revoked, the bot blocked, the account gone) ends its run,
//   which returns saying so and keeps it as this door's trouble
//   (`refused`, applib/refusals.mjs), never thrown, so its trigger is
//   never paused for it; what Telegram delivers next from the chat that
//   refused it, or a pairing, ends a chat's, and a connect any.
// - `typing`, started by `intake` as it relays a message, shows that
//   account the bot typing while its agent works on it, as the chat's page
//   shows it working: until `mirror` sends the agent's answer or its work
//   here ends (its turn's end, with none after it), again as a turn starts
//   (the next one, after one before it; a cut turn's continuation), and for
//   at most TYPING_ROUNDS_MAX rounds from the message, after which a
//   message its agent never started on is said so. Whichever turn takes
//   the message (its own, or one it answers in words) is its agent's.
//
// No one but its owner edits this chat: its secrets, its code, its pages
// and the operations here that are an editor's are theirs alone, the
// platform's rule for a connector (docs/api.md, "An agent's doors").
//
// Telegram carries it all in the clear to and from its servers: it is not
// end-to-end encrypted. Direct messages only; text and its edits, voice
// messages, photos and files in (stickers, places, contacts and dice as
// words), text, voice messages, photos and files out.
import { DurableObject } from "cloudflare:workers";
import { parts, prose } from "./applib/parts.mjs";
import { buttoned } from "./applib/question.mjs";
import { menuOf, relaysOf, typed } from "./applib/command.mjs";
import { edited } from "./applib/edited.mjs";
import { Refused, refusing } from "./applib/refusals.mjs";
import { NOT_PICKED_UP, continuations, onWork, turnOf } from "./applib/turn-status.mjs";

const TELEGRAM = "https://api.telegram.org";
const PAIRING_MS = 10 * 60_000;
// A pairing's code is typed on a phone, so it is short enough to guess: a
// pairing takes at most MISSES_MAX wrong codes, from anyone, then ends,
// and its owner pairs again. "Yes, it's me", under the account's name, is
// still what pairs.
const CODE_DIGITS = 6;
const MISSES_MAX = 5;
// A message is a code as a person types one (its digits, spaced or
// dashed) only up to this long.
const CODE_TEXT_MAX = 32;
// What Telegram is told of each answer to a pairing, and what to do next.
const PROPOSED = "Almost there: confirm it's you on the page where you started.";
const TWO_ACCOUNTS = "Two accounts answered this pairing, so it was cancelled. Start again from the page.";
const CODE_WRONG = "That code didn't match. Check it on the page where you started, and send it again.";
const CODE_ENDED = "Too many wrong codes, so pairing was cancelled. Start again from the page.";
const CODE_EXPIRED = "That code has expired. Start again from the page.";
const LINK_EXPIRED = "That link has expired. Start again from the page.";
// Telegram's Start with no link (the bot opened from search, say), from an
// account not paired: where the code is.
const HOW_TO_PAIR = `To pair this Telegram, send the ${CODE_DIGITS}-digit code shown in Finite's Telegram setup.`;
// Telegram's limit on one plain `sendMessage`; a reply's words go in parts
// of at most half a `sendRichMessage`'s 32,768, room for `literal` to
// escape every `#` of one.
const TEXT_MAX = 4096;
const RICH_PART_MAX = 16_384;
// A question with buttons is one message, which its buttons need: words
// past it are cut, said so.
const MORE_NOTE = "(The rest is in the chat.)";
// 400s that mean the recipient cannot be reached, so falling back to plain
// `sendMessage` would only repeat the same refusal.
const NO_FALLBACK = /chat not found|user is deactivated|blocked/i;
// The refusals no retry mends, in its owner's words (Telegram's own status
// and code, never a 500 wrapping one): its bot's token (401), the account
// (403: it blocked the bot, or is gone), or its chat (400: not found).
const TOKEN_REFUSED = "Telegram refused your bot's token: set it up again.";
const BLOCKED = "Your Telegram account blocked the bot: unblock it in Telegram.";
const UNREACHABLE = "Telegram can't reach your paired account: pair it again.";
function refusal(sent) {
  if (sent.status !== sent.code) return null;
  if (sent.code === 401) return TOKEN_REFUSED;
  if (sent.code === 403) return /blocked/i.test(sent.description) ? BLOCKED : UNREACHABLE;
  if (sent.code === 400 && /chat not found|user is deactivated/i.test(sent.description)) return UNREACHABLE;
  return null;
}
// What a send Telegram refused throws: a refusal no retry mends, said
// (applib/refusals.mjs ends its run with it), or any other, which fails
// its step, to be tried again.
function failure(method, sent, chat) {
  const said = refusal(sent);
  return said ? new Refused(said, said === TOKEN_REFUSED ? null : chat) : new Error(`${method}: ${sent.description}`);
}
// Updates remembered, so a delivery Telegram sends again is taken once;
// turns, so a reply answers the message its turn does.
const SEEN_MAX = 2000;
const TURNS_MAX = 1000;
// What its webhook takes from Telegram (`setWebhook`'s `allowed_updates`):
// messages, their edits, and taps on a question's buttons. The one list: a
// webhook set with another (an older release's) is set again with this one,
// once (`subscribe`), so a name added here reaches every connection.
const UPDATES = ["message", "edited_message", "callback_query"];
// How long a run setting its webhook again holds it (`subscribing`), so two
// runs at once (an update's and its reply's) set it once: past Telegram's
// two calls, each tried as the platform retries it, a run cut short meanwhile
// gives it up.
const SUBSCRIBING_MS = 10 * 60_000;
// Telegram messages whose chat record is remembered (`said`), the newest
// kept, so a reply to one of them, or an edit of one, names its record.
const SAID_MAX = 2000;
// Questions whose buttons it remembers, the newest kept: a tap on an older
// one's says it is closed.
const CARDS_MAX = 64;
// A button's label, in characters, and a tap's answer (`answerCallbackQuery`
// shows at most 200).
const LABEL_MAX = 64;
const TAP_SAID_MAX = 200;
// A command Telegram's `/` menu can name (`setMyCommands`): lowercase
// letters, digits and underscores.
const BOT_COMMAND = /^[a-z0-9_]{1,32}$/;
// What a tap is answered with, but its own question's answer.
const NOT_YOURS = "Only the Telegram account paired with your agent answers its questions.";
const TAP_STALE = { answered: "This question was already answered.", expired: "This question has expired.", "not sent yet": "One moment: tap it again." };
const TAP_CLOSED = "This question is closed.";
const TAP_ELSEWHERE = "Answer this one in your agent's chat in Finite.";
// Connect attempts whose answer is kept, the latest last, so a page sees its
// own however many answered between its polls.
const ANSWERED_MAX = 16;
// Telegram shows a chat action for 5 s at most, or until the bot's next
// message, so `typing` says it again this often while the agent works.
const TYPING_EVERY_MS = 4000;
// Its hard cap: about five minutes of "typing", three steps a round (a
// look, the action, a sleep) within a job's JOB_STEPS_MAX of 256, from the
// message however often a turn's start shows it again. A turn that ends
// with no answer here (an error, a card, silence) stops it.
const TYPING_ROUNDS_MAX = 60;
const TYPING_MS_MAX = TYPING_ROUNDS_MAX * TYPING_EVERY_MS;
// Whether a turn's record at `seq` on `work` is older than the newest one
// heard (`k`, the turns kept): its run came late, as a menu's may, so it
// changes nothing.
const late = (k, seq) => Number.isInteger(k?.seq) && Number.isInteger(seq) && seq <= k.seq;
// The most of a file the Bot API hands a bot (`getFile`): Telegram's own
// bound, below what a person may attach in the chat
// (docs/chat-records.md, "Attachments").
const FILE_MAX = 20 * 1024 * 1024;
// A file's name and type, in UTF-8 bytes: the most an agent's bridge
// takes of an attachment's (images/bridge records.rs `attachment`), past
// which it drops the whole message.
const FILE_NAME_MAX_BYTES = 200;
const FILE_TYPE_MAX_BYTES = 100;
// What a bot may send (Bot API): a file of at most 50 MB, a photo of at
// most 10 MB; a photo is a JPEG, PNG or WebP, which Telegram shows in the
// chat (compressed, as it shows every photo). A voice message is Ogg Opus,
// played in the chat as one. MP3 and M4A, all Telegram's player takes
// (`sendAudio`), go to it, as Hermes' own Telegram adapter sends them
// (its `send_voice`), since an MP3 "renders broken" as a voice message
// (its tools/tts_tool.py, `OPUS_VOICE_PLATFORMS`). Other audio (a WAV, a
// FLAC: Telegram plays neither), and anything else, goes as a document,
// its name and type kept.
const SEND_MAX = 50 * 1024 * 1024;
const PHOTO_MAX = 10 * 1024 * 1024;
const PHOTO_TYPES = new Set(["image/jpeg", "image/png", "image/webp"]);
const VOICE_TYPES = new Set(["audio/ogg", "audio/opus"]);
const AUDIO_TYPES = new Set(["audio/mpeg", "audio/mp3", "audio/mp4", "audio/m4a", "audio/x-m4a"]);
// A reply's files sent at most: as many as one message carries
// (limits::FILES_PER_MESSAGE); past them, said so.
const FILES_OUT_MAX = 8;
// What its owner sends together is one message, as Hermes' own Telegram
// connector gathers it (plugins/platforms/telegram/adapter.py, in the
// pinned Hermes image): a long paste its app splits, an album (Telegram
// sends each of its photos as a message of its own, the caption on one),
// a burst of photos, and a text sent just before a file. Each message
// they send is a part of the chat's open batch, kept in this chat's
// database (`gather`), and its file is kept as it comes (`kept`). A batch
// is of one kind (`kindOf`): words, a burst of photos, one album, or
// another file. Words join words; a file claims the words open just
// before it (Hermes' #33270), the batch then its kind; an edit of a
// message still gathering joins that message, and a message whose run
// was slower than the next one's joins the batch of the message Telegram
// sent after it, in its place. Quiet, a batch takes no other part, nor
// does one a lost run left. The batch goes as one
// message once nothing more has come for its quiet period (`quietOf`, each
// part starting it again) and every part's file is kept: the part that
// opened it leads, its run waiting (`job.sleep`, a step that outlives the
// app's isolate) and taking it (`take`), so a restart loses none of it.
// A batch carries at most what one message does: BATCH_PARTS_MAX parts
// (Telegram's album is 10), BATCH_FILES_MAX files (limits::
// FILES_PER_MESSAGE) and BATCH_TEXT_MAX_BYTES of words (the bridge's 32
// KiB), so it gathers for BATCH_PARTS_MAX quiet periods at most; a part
// past any of them, of another kind, or a reply to another message than
// the batch's, opens the next batch, which goes after it (a batch taken is
// kept until it went, `went`). Another part's file still coming holds its
// batch GATHER_READY_MS after the last part at most; one later than that
// goes as a message of its own. The leader's own file holds it while it
// comes (the platform's fetch, two minutes a try at most).
//
// Hermes' quiet periods (`_text_batch_delay_for`, MEDIA_GROUP_WAIT_SECONDS,
// HERMES_TELEGRAM_MEDIA_BATCH_DELAY_SECONDS): words that come to at most
// 320 characters wait 0.18 s, at most 1,024 wait 0.24 s, and longer 1.5 s;
// words whose last part is 4,000 characters or more (where Telegram's app
// splits a paste) wait 2 s; an album 1.5 s; a burst of photos 0.8 s;
// another file nothing, once its words before it have come.
const QUIET_SHORT_CHARS = 320;
const QUIET_SHORT_MS = 180;
const QUIET_MEDIUM_CHARS = 1024;
const QUIET_MEDIUM_MS = 240;
const QUIET_WORDS_MS = 1500;
const SPLIT_CHARS = 4000;
const QUIET_SPLIT_MS = 2000;
const QUIET_ALBUM_MS = 1500;
const QUIET_PHOTOS_MS = 800;
const GATHER_READY_MS = 60_000;
// A batch waits for the one before it this long after it opened, at most
// (that one's leader's own file, two fetches, and its minute for others');
// one older than that, its run lost, holds no one.
const GATHER_BEFORE_MS = 5 * 60_000;
// The leader's looks at its batch, at most (two steps each): its waits
// grow with how long it has waited, to 10 s, so this covers
// GATHER_BEFORE_MS and GATHER_READY_MS well within a run's JOB_STEPS_MAX.
const GATHER_ROUNDS_MAX = 64;
// a wait that grows with how long it has waited (`since`), 1 s to 10 s
const grown = (since) => Math.min(Math.max(since, 1000), 10_000);
const BATCH_PARTS_MAX = 10;
const BATCH_FILES_MAX = 8;
const BATCH_TEXT_MAX_BYTES = 30 * 1024;
// A batch whose leader never took it (its run held) is let go this long
// after it opened, with its parts.
const BATCH_KEPT_MS = 24 * 60 * 60_000;
// Parts' words are joined as paragraphs, so a part's quoted lines never
// run on into the next one's.
const PART_BREAK = "\n\n";

// A part's kind (above): words (an edit's too: its words alone); a photo,
// of a burst; an item of album `media_group_id`; another file
function kindOf(m, file) {
  if (!file) return "words";
  if (typeof m.media_group_id === "string" && m.media_group_id) return `album:${m.media_group_id.slice(0, 64)}`;
  return Array.isArray(m.photo) ? "photos" : "file";
}

// How long a batch of `kind` waits after its last part, as Hermes waits
// (above): `chars`, its words' characters, `last` its last part's
function quietOf(kind, chars, last) {
  if (kind === "words") return last >= SPLIT_CHARS ? QUIET_SPLIT_MS : chars <= QUIET_SHORT_CHARS ? QUIET_SHORT_MS : chars <= QUIET_MEDIUM_CHARS ? QUIET_MEDIUM_MS : QUIET_WORDS_MS;
  if (kind === "photos") return QUIET_PHOTOS_MS;
  if (kind.startsWith("album:")) return QUIET_ALBUM_MS;
  return 0;
}

// How much longer batch `id` (of `kind`, its last part at `last`) is quiet
// for at `now`, as Hermes waits for what it holds (`quietOf`): gathering
// (`gather`) and going (`take`) decide it alike
function quietLeft(sql, id, kind, last, now) {
  const words = sql.exec("SELECT COALESCE(SUM(chars), 0) AS chars FROM parts WHERE batch = ? AND ready >= 0", id).toArray()[0].chars;
  const final = sql.exec("SELECT chars FROM parts WHERE batch = ? AND ready >= 0 ORDER BY update_id DESC LIMIT 1", id).toArray()[0]?.chars ?? 0;
  return last + quietOf(kind, words, final) - now;
}
// A type a form carries as it is (the platform's `multipart::header_safe`):
// one with parameters goes as its type alone.
const MEDIA_TYPE = /^[a-z0-9!#$&^_.+-]+\/[a-z0-9!#$&^_.+-]+$/;

const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
// CODE_DIGITS random digits; the modulo's bias (2^32 is no multiple of
// 10^6) is under one part in four thousand, nothing a guess can use
const newCode = () => String(crypto.getRandomValues(new Uint32Array(1))[0] % 10 ** CODE_DIGITS).padStart(CODE_DIGITS, "0");
// a message's text as a code, if it is one as a person types one: decimal
// digits of any script (a Persian or an Arabic keyboard types its own),
// spaced or dashed, and nothing else, each read as its value; else null
function codeOf(text) {
  if (text.length > CODE_TEXT_MAX) return null;
  const typed = [...text.replace(/[\s-]/g, "")];
  return typed.length > 0 && typed.every((c) => DIGIT.test(c)) ? typed.map(digitOf).join("") : null;
}
const DIGIT = /^\p{Nd}$/u;
// A decimal digit's value. Unicode keeps each script's digits in one run,
// zero to nine (some runs abut: a mathematical font's five), so a digit's
// value is how far it sits from the start of its run, ten to a run
function digitOf(c) {
  const at = c.codePointAt(0);
  let start = at;
  while (DIGIT.test(String.fromCodePoint(start - 1))) start -= 1;
  return String((at - start) % 10);
}
const nameOf = (from) => [from?.first_name, from?.last_name].filter((s) => typeof s === "string" && s).join(" ").slice(0, 64) || (from?.username ? `@${from.username}` : "someone");

// Whose words a message carries. A relayed record is its owner's own
// words, so a message they forward, or send through an inline bot, is
// someone else's: it goes marked so, a line of the connector's first
// (where Telegram says it came from), then its text, every line quoted
// (`> `), so no line of it reads as theirs. A reply to another chat's
// message keeps their words theirs, the part they quote marked so.
// Names and titles from Telegram are someone else's text too: one line,
// no control or format characters, none of the marks these lines use,
// at most NAME_MAX characters.
const NAME_MAX = 64;
// Every line break JavaScript or a reader may see: each starts a line
// that is quoted in its turn.
const LINE_BREAK = /\r\n|[\n\r\v\f\u0085\u2028\u2029]/;
// Telegram's own bound on a quote (ReplyParameters `quote`).
const QUOTE_MAX = 1024;
// A message's words relayed, at most, in UTF-8 bytes: Telegram's 4096
// characters of text and the hidden links' addresses it names, beside a
// quote and the connector's marks, within the bridge's 32 KiB of a
// message's text.
const WORDS_MAX_BYTES = 24 * 1024;
const NOT_MINE = "Its words, quoted below, are not mine.";
// Hermes prepends a recording's transcript above the message text, so a
// forwarded audio attachment says explicitly that the recording and any
// transcript above are not its owner's words either.
const NOT_MINE_AUDIO = "Its attached recording (including any transcript above) and any words quoted below are not mine.";

function oneLine(s) {
  if (typeof s !== "string") return "";
  const flat = s.replace(/[\p{C}\p{Z}]+/gu, " ").replace(/[[\]"\u201c\u201d]/g, "").trim();
  return [...flat].slice(0, NAME_MAX).join("").trim();
}

const named = (name, at) => (name ? `\u201c${name}\u201d${at}` : "");
const handle = (u) => (oneLine(u) ? ` (@${oneLine(u)})` : "");
const signed = (s) => (oneLine(s) ? `, signed \u201c${oneLine(s)}\u201d` : "");

function person(u) {
  const name = oneLine([u?.first_name, u?.last_name].filter((s) => typeof s === "string" && s).join(" "));
  return name ? named(name, handle(u?.username)) : oneLine(u?.username) ? `@${oneLine(u.username)}` : "";
}

function aChat(c, signature) {
  const kind = c?.type === "channel" ? "the channel" : "the group";
  const title = oneLine(c?.title);
  return `${title ? `${kind} ${named(title, handle(c?.username))}` : `a ${kind.slice(4)} Telegram doesn't name`}${signed(signature)}`;
}

// Bot API MessageOrigin (`forward_origin`, `external_reply.origin`), said
const NOBODY = "someone Telegram doesn't name";
function origin(o) {
  if (o?.type === "user") return `${person(o.sender_user) || "someone"}, a Telegram user`;
  if (o?.type === "hidden_user") return `${named(oneLine(o.sender_user_name), "") || "someone"}, a Telegram user who hides their account`;
  if (o?.type === "chat") return aChat(o.sender_chat, o.author_signature);
  if (o?.type === "channel") return aChat(o.chat, o.author_signature);
  return NOBODY;
}

// a forward's origin: Bot API 7.0's `forward_origin`, or the fields before it
function forwarded(m) {
  if (m.forward_origin) return origin(m.forward_origin);
  if (m.forward_from) return origin({ type: "user", sender_user: m.forward_from });
  if (m.forward_from_chat) return aChat(m.forward_from_chat, m.forward_signature);
  if (typeof m.forward_sender_name === "string") return origin({ type: "hidden_user", sender_user_name: m.forward_sender_name });
  return m.forward_date !== undefined ? NOBODY : null;
}

function quoted(text) {
  const lines = text.split(LINE_BREAK).map((line) => (line ? `> ${line}` : ">"));
  return lines.join("\n");
}

// Bot API RichText's words: a string, an array of them, or a styled
// part (bold, a link, ...) around one (`text`); a custom emoji by its
// alternative, a formula by its source. Bounded by the update's own size,
// and RICH_DEPTH_MAX parts deep.
const RICH_DEPTH_MAX = 16;
function plain(rt, depth = 0) {
  if (typeof rt === "string") return rt;
  if (depth >= RICH_DEPTH_MAX || rt === null || typeof rt !== "object") return "";
  if (Array.isArray(rt)) return rt.map((r) => plain(r, depth + 1)).join("");
  if (typeof rt.alternative_text === "string") return rt.alternative_text;
  if (typeof rt.expression === "string") return rt.expression;
  return plain(rt.text, depth + 1);
}

// The part of a message a reply quotes (Bot API TextQuote): its text, or,
// chosen from a rich message (as an agent's replies go), its rich texts'
// words, a line each; QUOTE_MAX characters of it at most.
function quoteOf(q) {
  const text = typeof q?.text === "string" && q.text.trim() ? q.text : Array.isArray(q?.rich_texts) ? q.rich_texts.map((r) => plain(r)).join("\n") : "";
  return [...text.trim()].slice(0, QUOTE_MAX).join("");
}

/// What its owner's message says, as theirs: `text` (bounded, trimmed)
/// as it is, or marked as someone else's (above). Null: its owner's own
/// words, unmarked. A reply to a message of this chat names that message
/// apart (`reply_to`); the part of it they quote, if they chose one, is
/// said here, quoted, as another chat's is.
function marked(m, text, file = null) {
  const from = forwarded(m);
  const bot = m.via_bot ? (oneLine(m.via_bot.username) ? `@${oneLine(m.via_bot.username)}` : "a bot Telegram doesn't name") : null;
  const quote = quoteOf(m.quote);
  let said;
  if (from || bot) {
    const what = [from && `forwarded from ${from}`, bot && `sent through the inline bot ${bot}`].filter(Boolean).join(", ");
    const audio = file?.type?.startsWith("audio/") === true;
    said = `[Telegram: a message ${what}. ${audio ? NOT_MINE_AUDIO : NOT_MINE}]\n${quoted(text)}`;
  } else if (m.external_reply) {
    const head = `[Telegram: replying to a message from ${origin(m.external_reply.origin)}, ${quote ? "quoted below" : "not shown here"}.]`;
    return `${head}\n${quote ? `${quoted(quote)}\n` : ""}\n${text}`;
  } else if (m.reply_to_message && quote) {
    return `[Telegram: replying to the part of an earlier message quoted below.]\n${quoted(quote)}\n\n${text}`;
  } else {
    return null;
  }
  // its egress: one line of the connector's, then not one line unquoted
  const [head, ...rest] = said.split(LINE_BREAK);
  if (!head.startsWith("[Telegram: ") || rest.length === 0 || !rest.every((l) => l.startsWith(">"))) throw new Error("a forwarded message's text is quoted, every line");
  return said;
}

// Its words with each hidden link's address after the words that carry
// it, as Hermes inlines them (Bot API MessageEntity `text_link`: a link
// made in Telegram's format menu, a channel post's "read more"), so its
// agent can open it. Telegram counts an entity's offset and length in
// UTF-16 code units, as a JavaScript string does. A link whose words are
// its address already, one too long, out of bounds or splitting a
// character, or one overlapping a link before it, is left as it is; so is
// one whose address no longer fits, in order, within WORDS_MAX_BYTES
// beside every word of the message (no word of theirs is cut for one).
const ENTITIES_MAX = 100; // Telegram's own: at most 100 entities a message
const URL_MAX = 2048;
const splits = (text, at) => at > 0 && at < text.length && /[\uDC00-\uDFFF]/.test(text[at]);
function linked(text, entities) {
  if (!Array.isArray(entities)) return text;
  const links = entities
    .slice(0, ENTITIES_MAX)
    .filter((e) => e?.type === "text_link" && typeof e.url === "string" && Number.isInteger(e.offset) && Number.isInteger(e.length) && e.offset >= 0 && e.length > 0 && e.offset + e.length <= text.length)
    .sort((a, b) => a.offset - b.offset);
  let room = WORDS_MAX_BYTES - utf8.encode(text).length;
  let after = 0;
  const shown = [];
  for (const e of links) {
    const end = e.offset + e.length;
    const url = e.url.replace(/[\p{C}\p{Z}]+/gu, "");
    if (e.offset < after || splits(text, e.offset) || splits(text, end) || !url || url.length > URL_MAX) continue;
    after = end;
    if (text.slice(e.offset, end).trim() === url) continue;
    const bytes = utf8.encode(` (${url})`).length;
    if (bytes > room) continue;
    room -= bytes;
    shown.push({ end, url });
  }
  // from the last, so each one's offset still holds in what is left
  let out = text;
  for (const { end, url } of shown.reverse()) out = `${out.slice(0, end)} (${url})${out.slice(end)}`;
  return out;
}

// What a message that is neither words nor a file carries, in words, as
// the connector's one line, or null: a sticker by its emoji, a place by
// where it is and a map's link, a contact by name and number, a roll of
// the dice by what came up. Telegram's names and numbers in it are
// someone else's text, each on one line (`oneLine`); an emoji is one
// emoji's few characters, or left out.
const emojiOf = (s) => (typeof s === "string" && s.length <= 16 && /^[^\p{Cc}\p{Z}[\]"\u201c\u201d]+$/u.test(s) ? s : "");
function where(l) {
  const [lat, lon] = [l?.latitude, l?.longitude];
  if (!Number.isFinite(lat) || !Number.isFinite(lon) || Math.abs(lat) > 90 || Math.abs(lon) > 180) return null;
  return `${lat}, ${lon} (https://www.google.com/maps/search/?api=1&query=${lat},${lon})`;
}
function described(m) {
  if (m.sticker && typeof m.sticker === "object") {
    const emoji = emojiOf(m.sticker.emoji);
    return `[Telegram: a sticker${emoji ? ` ${emoji}` : ""}]`;
  }
  if (m.venue && typeof m.venue === "object") {
    const at = where(m.venue.location);
    const named = [oneLine(m.venue.title), oneLine(m.venue.address)].filter(Boolean).join(", ");
    if (at) return `[Telegram: a place${named ? `, ${named},` : ""} at ${at}]`;
  }
  if (m.location && typeof m.location === "object") {
    const at = where(m.location);
    if (at) return `[Telegram: ${Number.isInteger(m.location.live_period) ? "my live location" : "a location"}, at ${at}]`;
  }
  if (m.contact && typeof m.contact === "object") {
    const name = oneLine([m.contact.first_name, m.contact.last_name].filter((s) => typeof s === "string" && s).join(" "));
    const phone = oneLine(m.contact.phone_number);
    if (name || phone) return `[Telegram: a contact, ${[name, phone].filter(Boolean).join(", ")}]`;
  }
  if (m.dice && typeof m.dice === "object" && Number.isInteger(m.dice.value)) {
    return `[Telegram: I rolled ${emojiOf(m.dice.emoji) || "a die"}, and it came up ${m.dice.value}]`;
  }
  return null;
}

/// A Bot API call, the bot's token filled at the platform's egress point,
/// toward Telegram's host alone (its secret's): its JSON `body`, or a
/// `form` whose one file is one of this chat's blobs, which the platform
/// streams as Telegram takes an upload (`job.fetch`'s `form`).
async function telegram(job, api, method, { query = "", body, form } = {}) {
  const url = `${api}/bot{{TELEGRAM_BOT_TOKEN}}/${method}${query ? `?${query}` : ""}`;
  const init = body ? { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) } : form ? { method: "POST", form } : {};
  const resp = await job.fetch(url, init);
  let answer = {};
  try {
    answer = resp.json();
  } catch {}
  return { ok: resp.ok && answer.ok === true, status: resp.status, code: Number.isInteger(answer.error_code) ? answer.error_code : resp.status, result: answer.result, description: typeof answer.description === "string" ? answer.description : `Telegram answered ${resp.status}` };
}

// The file a message carries, as Telegram describes it, or null: a photo
// (the largest of its sizes, which Telegram lists smallest first, that a
// bot may fetch; all of them JPEGs), a voice message (Ogg Opus by default,
// typed within the audio types the chat serves and transcribes), or a
// document, video or audio file (an animation comes as a document too). A
// video message, a sticker and the rest are no file here.
const VOICE_EXT = { "audio/ogg": "ogg", "audio/mp4": "m4a", "audio/mpeg": "mp3", "audio/webm": "webm", "audio/wav": "wav" };
function fileOf(m) {
  const valid = (f) => typeof f?.file_id === "string" && f.file_id.length > 0 && f.file_id.length <= 256;
  if (Array.isArray(m.photo)) {
    const sizes = m.photo.filter(valid);
    const best = sizes.filter((p) => !(p.file_size > FILE_MAX)).at(-1) ?? sizes.at(-1);
    if (best) return { id: best.file_id, size: Number.isInteger(best.file_size) ? best.file_size : null, name: "photo.jpg", type: "image/jpeg" };
  }
  if (valid(m.voice)) {
    const f = m.voice;
    const said = typeof f.mime_type === "string" ? f.mime_type.split(";")[0].trim().toLowerCase() : "";
    const type = Object.hasOwn(VOICE_EXT, said) ? said : "audio/ogg";
    return { id: f.file_id, size: Number.isInteger(f.file_size) ? f.file_size : null, name: `voice.${VOICE_EXT[type]}`, type };
  }
  for (const [kind, name, type] of [["document", "file", "application/octet-stream"], ["video", "video.mp4", "video/mp4"], ["audio", "audio.mp3", "audio/mpeg"]]) {
    const f = m[kind];
    if (!valid(f)) continue;
    // a name cut to its bound, never mid-character; a type past its bound
    // is no type Telegram should send, so the kind's own stands
    const said = typeof f.mime_type === "string" ? f.mime_type.trim().toLowerCase() : "";
    return { id: f.file_id, size: Number.isInteger(f.file_size) ? f.file_size : null, name: within(typeof f.file_name === "string" ? f.file_name.trim() : "", FILE_NAME_MAX_BYTES) || name, type: said && utf8.encode(said).length <= FILE_TYPE_MAX_BYTES ? said : type };
  }
  return null;
}

const utf8 = new TextEncoder();
// What a relayed message said, as a short digest (`said`'s `words`): an
// edit that leaves it as it was (its formatting changed, or a field
// Telegram edits that the connector does not carry) is no correction.
const digestOf = async (s) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", utf8.encode(s)))].slice(0, 16).map((b) => b.toString(16).padStart(2, "0")).join("");
// `s` cut to at most `max` UTF-8 bytes, whole characters only
function within(s, max) {
  let out = "";
  let bytes = 0;
  // bounded: one pass over `s`, stopping at `max`
  for (const ch of s) {
    bytes += utf8.encode(ch).length;
    if (bytes > max) break;
    out += ch;
  }
  return out;
}

// A size in Telegram's own unit (its bound is "20 MB").
const mb = (bytes) => `${Math.ceil(bytes / (1024 * 1024))} MB`;

// What its owner is told of a file that did not reach their agent, and
// what to do instead.
const TOO_BIG = (size) => `That file is ${size === null ? "too big" : `${mb(size)}`}: your agent takes files up to ${mb(FILE_MAX)} from Telegram. Send a smaller one, or attach it in your agent's chat in Finite.`;
const NOT_TAKEN = "That file didn't reach your agent. Try sending it again, or attach it in your agent's chat in Finite.";
const NO_VIDEO_NOTE = "Video messages don't reach your agent from Telegram yet. Send a voice message, type it, or send the video as a file.";
const NOT_CARRIED = "That kind of message doesn't reach your agent from Telegram. Text, voice messages, photos and files do.";

// Telegram's own path for a file (`getFile`'s `file_path`): a few
// segments of plain characters, nothing that climbs out.
const PATH_OK = /^(?!.*\.\.)[A-Za-z0-9_.\-]+(?:\/[A-Za-z0-9_.\-]+){0,3}$/;

/// Its owner's file, kept as one of this chat's blobs, as a file attached
/// in the chat is (`job.fetch`'s `keep`: the platform hashes and stores
/// it, at most what a person may attach): `{attachment}`, or `{why}` it
/// was not (`big`: Telegram's bound; `lost`: anything else, said so).
async function keep(job, api, f) {
  let got, r;
  try {
    got = await telegram(job, api, "getFile", { body: { file_id: f.id } });
  } catch {
    return { why: "lost" };
  }
  if (!got.ok) return { why: /too big/i.test(got.description) ? "big" : "lost" };
  const path = got.result?.file_path;
  if (typeof path !== "string" || !PATH_OK.test(path)) return { why: "lost" };
  try {
    r = await job.fetch(`${api}/file/bot{{TELEGRAM_BOT_TOKEN}}/${path}`, { keep: true, type: f.type });
  } catch {
    // past what a person may attach here, or Telegram never answered whole
    return { why: "lost" };
  }
  if (!r.ok || typeof r.blob?.sha256 !== "string") return { why: "lost" };
  return { attachment: { sha256: r.blob.sha256, size: r.blob.size, type: f.type, name: f.name } };
}

// a message sent: its id in the chat, as Telegram answered it, or null
const idOf = (sent) => (Number.isInteger(sent.result?.message_id) ? sent.result.message_id : null);

/// What its owner sent together (`parts`, in the order Telegram sent them)
/// published as one message, theirs to their agent: its parts' words as
/// paragraphs, their files, the message the first that quotes one quotes;
/// each Telegram message of it is that record from then on; its turn's
/// replies answer the last of them (taken with bot `bot`), as Hermes'
/// merged message answers its latest; and "typing…" shows while the agent
/// owes its answer.
async function relay(job, chat, parts, bot, batch = null) {
  const text = parts.map((p) => p.text).filter(Boolean).join(PART_BREAK);
  const attachments = parts.flatMap((p) => (p.attachment ? [p.attachment] : []));
  const replyTo = parts.find((p) => Number.isInteger(p.reply_to))?.reply_to;
  // owed before it is published, so an answer however quick ends it
  const { id } = await job.call("owe", { chat });
  const { seq } = await job.publish("chat", { text, to: [job.door.to], relayed: job.door.relayed, ...(attachments.length ? { attachments } : {}), ...(replyTo ? { reply_to: replyTo } : {}) }, "message");
  // each message's words as it relayed them, so an edit that changes
  // none of them says nothing new
  const messages = parts.filter((p) => Number.isInteger(p.message)).map((p) => ({ id: p.message, ...(typeof p.words === "string" ? { words: p.words } : {}) }));
  if (messages.length && Number.isInteger(seq)) await job.call("said", { chat, messages, seq });
  // the message its turn's replies answer, known as soon as its record is
  const answered = messages.at(-1)?.id;
  const turn = await turnOf(job.door.relayed.agent, job.fragment, seq);
  if (Number.isInteger(answered) && Number.isInteger(bot)) for (const t of [turn, ...(await continuations(turn))]) await job.call("took", { turn: t, chat, message: answered, bot });
  if (batch !== null) await job.call("went", { batch });
  const typing = await job.call("typing", { chat, id });
  return { relayed: true, file: attachments.length > 0, typing: typing.run, ...(parts.length > 1 ? { parts: parts.length } : {}) };
}

async function send(job, api, chat, text, extra = {}) {
  const sent = await telegram(job, api, "sendMessage", { body: { chat_id: chat, text, ...extra } });
  if (!sent.ok) throw failure("sendMessage", sent, chat);
  return idOf(sent);
}

// What makes a message an answer to `message` (its turn's, from this chat),
// as Telegram shows one: above it, quoted. One deleted meanwhile is no
// reason not to send.
const answering = (message) => (Number.isInteger(message) ? { reply_parameters: { message_id: message, allow_sending_without_reply: true } } : {});

// The message turn `turn`'s words answer: the one it was relayed from
// (`took`), if that came from the chat paired now, else none.
async function answers(job, turn, paired) {
  const to = await job.call("answers", { turn });
  return to.chat === paired.chat ? to.message : null;
}

// An email-shaped token (`openai:user@example.com` too): Telegram's own
// links in a rich message take it for an email it cannot link, and refuse
// the whole message (RICH_MESSAGE_EMAIL_INVALID), so a part with one goes
// with that detection off, as Hermes sends it. A match starts only where a
// token does, so a long run with no `@` is read once.
const EMAIL = /(?<![A-Z0-9.!#$%&'*+/=?^_`{|}~-])[A-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[A-Z0-9](?:[A-Z0-9-]{0,61}[A-Z0-9])?(?:\.[A-Z0-9](?:[A-Z0-9-]{0,61}[A-Z0-9])?)+/i;
// A `#` that starts a line's words (`#89`, `#tag`, in a quote or a list
// too): Telegram's rich Markdown reads it as a heading even with no space
// after it, so it goes escaped (`\#`), as Hermes sends it. A heading
// (`# Title`) stays one, and a code block's lines are its own.
// Each mark of a quote or list item takes no space after it, so a line of
// many is read once, never tried every way its spaces could split.
const HASHED = /^((?:[ \t]*(?:>|[-+*](?=[ \t])|\d{1,9}[.)](?=[ \t])))*[ \t]*)(#+)(?=[^\s#])/;
const literal = (text) => prose(text, (line) => line.replace(HASHED, (_, lead, hashes) => lead + "\\#".repeat(hashes.length)));

/// A turn's words, whole: in parts of Telegram's rich Markdown
/// (`sendRichMessage`, applib/parts.mjs), the first an answer to `message`;
/// a part Telegram refuses as formatted (a 400 its Markdown or its size
/// earns) goes as plain text instead, in parts of `sendMessage`'s, as every
/// part does when `plain` (what a turn's status says, in plain words).
/// Each send but the first (which follows `mirror`'s own look) comes after
/// a look that its account is still paired, as a reply's files do.
/// Bounded by its record (at most 56 KiB), each part at least half a
/// part's room: at most 8 rich parts, each at most 9 plain ones, a look
/// before each, within a run's steps. The messages it went in, each one's
/// id (null: Telegram named none), and whether its account was unpaired
/// (or another paired) meanwhile; a refusal no retry mends throws, as
/// `failure` says.
async function say(job, api, paired, text, message = null, plain = false) {
  const ids = [];
  let tries = 0;
  const still = async () => tries++ === 0 || (await stillPaired(job, paired));
  const reply = () => (ids.length === 0 ? answering(message) : {});
  for (const part of parts(text, RICH_PART_MAX)) {
    if (!plain) {
      if (!(await still())) return { ids, unpaired: true };
      const rich = { markdown: literal(part), ...(EMAIL.test(part) ? { skip_entity_detection: true } : {}) };
      const r = await telegram(job, api, "sendRichMessage", { body: { chat_id: paired.chat, rich_message: rich, ...reply() } });
      if (r.ok) {
        ids.push(idOf(r));
        continue;
      }
      if (r.status !== 400 || r.code !== 400 || NO_FALLBACK.test(r.description)) throw failure("sendRichMessage", r, paired.chat);
    }
    for (const piece of parts(part, TEXT_MAX)) {
      if (!(await still())) return { ids, unpaired: true };
      ids.push(await send(job, api, paired.chat, piece, reply()));
    }
  }
  return { ids, unpaired: false };
}

// A reply's file as `sendFile` sends it, or null: one of this chat's blobs
// (the agent uploaded it here), named within what a form carries (no
// control characters, at most FILE_NAME_MAX_BYTES), typed as a form
// carries a type, else as bytes.
function outgoing(a) {
  if (typeof a?.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(a.sha256) || !Number.isInteger(a.size) || a.size < 0) return null;
  const name = within(typeof a.name === "string" ? a.name.replace(/\p{C}+/gu, " ").trim() : "", FILE_NAME_MAX_BYTES) || "file";
  const said = typeof a.type === "string" ? a.type.split(";")[0].trim().toLowerCase() : "";
  return { sha256: a.sha256, size: a.size, name, type: MEDIA_TYPE.test(said) && said.length <= FILE_TYPE_MAX_BYTES ? said : "application/octet-stream" };
}

// Whether the account a run began sending to is still the one paired, read
// again as a step of its own (a run reads each step's answer back as it
// was): one its owner unpaired, or another paired in its place, meanwhile
// is sent nothing more of it.
async function stillPaired(job, paired) {
  const now = (await job.call("route", {})).paired;
  return now?.user === paired.user && now?.chat === paired.chat;
}

// How a reply's file goes (Bot API): its method and its form's field.
const DOCUMENT = ["sendDocument", "document"];
function sendsAs(f) {
  if (PHOTO_TYPES.has(f.type) && f.size <= PHOTO_MAX) return ["sendPhoto", "photo"];
  if (VOICE_TYPES.has(f.type)) return ["sendVoice", "voice"];
  if (AUDIO_TYPES.has(f.type)) return ["sendAudio", "audio"];
  return DOCUMENT;
}

/// One of a reply's files, sent to the paired chat from this chat's blobs:
/// an image within a photo's bound as a photo, Ogg Opus as a voice
/// message, MP3 and M4A as an audio file, anything else as a document;
/// one Telegram will not take as its kind (a photo too wide, a voice
/// message its account takes from no bot) goes as a document, its name
/// and type kept. Each send comes after a look that its account is still
/// paired; no chat action ("sending a voice message…") comes before it,
/// since a fetch answered 429 or 5xx is retried and would hold the file
/// back. A reply's first message (no words before it) answers `message`.
/// `{id}` once it went (its message's, or null), else `{why}` not
/// (`big`: past what a bot sends; `unpaired`: its account no longer the
/// one paired; `lost`: anything else, Telegram's refusal or a step that
/// failed).
async function sendFile(job, api, paired, f, message = null) {
  if (f.size > SEND_MAX) return { why: "big" };
  const file = { blob: f.sha256, name: f.name, type: f.type };
  // a form's fields are text: its answer's, as JSON
  const reply = Object.entries(answering(message)).map(([k, v]) => [k, JSON.stringify(v)]);
  const kind = sendsAs(f);
  // bounded: at most its kind's send, then a document's
  for (const [method, field] of kind === DOCUMENT ? [DOCUMENT] : [kind, DOCUMENT]) {
    if (!(await stillPaired(job, paired))) return { why: "unpaired" };
    let sent;
    try {
      sent = await telegram(job, api, method, { form: { chat_id: String(paired.chat), ...Object.fromEntries(reply), [field]: file } });
    } catch {
      return { why: "lost" };
    }
    if (sent.ok) return { id: idOf(sent) };
    if (sent.status === 413 || /too (big|large)/i.test(sent.description)) return { why: "big" };
    // a file Telegram will not take as its kind goes as a document; any
    // other refusal (the chat unreachable, the bot refused) ends it
    if (method === "sendDocument" || sent.status !== 400 || NO_FALLBACK.test(sent.description)) return { why: "lost" };
  }
  return { why: "lost" };
}

// What its owner is told of a reply's file that did not reach Telegram:
// where it is.
const NOT_SENT = (f, why) => {
  const it = f ? `\u201c${f.name}\u201d` : "A file";
  const where = "it's in your agent's chat in Finite.";
  if (why !== "big") return `${it} didn't come through here: ${where}`;
  return f.size > SEND_MAX ? `${it} is ${mb(f.size)}, more than a Telegram bot can send (${mb(SEND_MAX)}): ${where}` : `${it} is too big for Telegram: ${where}`;
};
const MORE_FILES = (n) => `${n} more ${n === 1 ? "file is" : "files are"} in your agent's chat in Finite.`;

/// What a run says to Telegram when it may: a bound connector whose door
/// is shut (its deployment turned it off) sends nothing, and that is no
/// failure of the run; nor is a note `intake` sends that Telegram refuses
/// or never answers (an account that blocked the bot, an outage past the
/// platform's tries): the message it is about went, or never could, and
/// a run held for it would count toward pausing every message after.
async function tell(job, api, chat, text) {
  try {
    await send(job, api, chat, text);
  } catch {}
}

// Where the message `typing` shows its agent at work on stands
// (`phase`): `waiting` for it to start on anything, `working`, or `idle`
// (it answered, or its work here ended). A row an older release kept says
// `answered` instead.
const phaseOf = (t) => t.phase ?? (t.answered ? "idle" : "working");

/// A pairing answered from Telegram by message `m`'s account, its
/// `answer` the nonce its link's `/start` carried or the code it sent
/// (`propose` decides), and Telegram told how it went, in plain words.
async function answerPairing(job, api, m, answer) {
  const { proposed, conflict, why } = await job.call("propose", { ...answer, user: m.from.id, chat: m.chat.id, name: nameOf(m.from) });
  const said = proposed ? PROPOSED : conflict ? TWO_ACCOUNTS : why === "wrong" ? CODE_WRONG : why === "ended" ? CODE_ENDED : answer.nonce !== undefined ? LINK_EXPIRED : CODE_EXPIRED;
  await tell(job, api, m.chat.id, said);
  return { proposed, conflict: conflict === true, ...(why ? { why } : {}) };
}

/// What of its agent's turns on `work` its owner hears in Telegram, as
/// applib/turn-status.mjs takes and words it: a question (its typing
/// stopped: the turn waits on them), with buttons while its webhook takes
/// their taps (`ask`), and their closure, which takes them off
/// (`cardClosed`); a turn's start (it works: typing that stopped for the
/// turn before shows again) and end (its typing stopped, a failure said);
/// the platform's card asking them (its turn goes on, so its typing does);
/// and its agent's menu (`menuSynced`).
async function mirrorWork(record, job) {
  const w = onWork(record, job.door, job.principal);
  if (w.why) return { sent: 0, why: w.why };
  if (w.kind === "menu") return menuSynced(job, record);
  if (w.kind === "closed") return cardClosed(job, record);
  if (w.kind === "start") {
    const { again } = await job.call("started", { turn: w.turn, seq: record.seq });
    if (again) await job.call("typing", again);
    return { sent: 0, started: true, typing: again !== null };
  }
  if (w.kind === "end") await job.call("ended", { turn: w.turn, seq: record.seq });
  const ended = w.kind === "end" ? { ended: true } : {};
  if (!w.text) return { sent: 0, ...ended };
  const { api, paired, buttons, menu } = await routed(job);
  if (!paired) return { sent: 0, why: "no account paired" };
  const unpaired = (said) => (said.unpaired ? { why: "no longer paired" } : {});
  if (w.kind === "question") {
    await job.call("answered", { turn: w.turn });
    // an answer to the message its turn answers, as a reply is: with
    // buttons while its webhook takes their taps and its agent's bridge
    // their answers, else as words, in Telegram's Markdown, whole
    const message = await answers(job, w.turn, paired);
    const q = buttoned(record.body);
    if (buttons && takes(menu, job.door, "prompt_response") && q.buttons.length && typeof record.body.prompt === "string") return { sent: await ask(job, api, paired, record, q, message) };
    const said = await say(job, api, paired, w.text, message);
    return { sent: said.ids.length, ...unpaired(said) };
  }
  // a turn that failed, or the platform's card: in plain words
  const said = await say(job, api, paired, w.text, null, true);
  return { sent: said.ids.length, ...ended, ...unpaired(said) };
}

/// A question its owner answers with a button (`buttoned`): remembered
/// first (`card`: a button names it by a number, within Telegram's 64
/// bytes of `callback_data`), then sent, one button an option, then its
/// message remembered, so it goes once the card closes (`cardClosed`); a
/// card closed meanwhile loses its buttons at once. An answer to
/// `message`, as a reply is. Its words are cut within one message, which
/// its buttons need.
async function ask(job, api, paired, record, q, message) {
  const b = record.body;
  const card = { agent: record.principal, turn: b.turn, prompt: b.prompt, options: q.buttons, expires: Number.isInteger(b.expiresAt) ? b.expiresAt : null, chat: paired.chat };
  const { n, closed: already } = await job.call("card", card);
  // closed before it came (its closure's run went first): nothing to ask
  if (already) return 0;
  // a label too long for a button: every option numbered, in full in its
  // words, so no two buttons read the same
  const long = q.buttons.some((o) => [...o.label].length > LABEL_MAX);
  const said = long ? `${q.text}\n\n${q.buttons.map((o, i) => `${i + 1}. ${o.label}`).join("\n")}` : q.text;
  const label = (o, i) => {
    const l = [...(long ? `${i + 1}. ${o.label}` : o.label)];
    return l.length <= LABEL_MAX ? l.join("") : `${l.slice(0, LABEL_MAX - 1).join("")}…`;
  };
  const chars = [...said];
  const more = `\n\n${MORE_NOTE}`;
  const text = chars.length <= TEXT_MAX ? said : chars.slice(0, TEXT_MAX - more.length).join("") + more;
  const inline_keyboard = q.buttons.map((o, i) => [{ text: label(o, i), callback_data: `q:${n}:${i}` }]);
  const sent = await telegram(job, api, "sendMessage", { body: { chat_id: paired.chat, text, reply_markup: { inline_keyboard }, ...answering(message) } });
  if (!sent.ok) throw failure("sendMessage", sent, paired.chat);
  const shown = idOf(sent);
  const { closed } = await job.call("card", { ...card, message: shown });
  if (closed && shown !== null) await unbutton(job, api, paired.chat, shown);
  return 1;
}

/// A question's buttons taken off its message, once it closed: nothing
/// more to press. Telegram refusing it (the message deleted) is no failure.
async function unbutton(job, api, chat, message) {
  try {
    await telegram(job, api, "editMessageReplyMarkup", { body: { chat_id: chat, message_id: message, reply_markup: { inline_keyboard: [] } } });
  } catch {}
}

/// A card the agent closed (answered here or in the chat, expired or
/// stopped): its buttons go, so none is pressed for nothing.
async function cardClosed(job, record) {
  const b = record.body;
  if (typeof b.turn !== "string" || typeof b.prompt !== "string") return { sent: 0, why: "not a card's closure" };
  const { chat, message } = await job.call("close", { agent: record.principal, turn: b.turn, prompt: b.prompt, outcome: typeof b.outcome === "string" ? b.outcome : "closed" });
  if (!Number.isInteger(message)) return { sent: 0, why: "no buttons shown" };
  const { api } = await job.call("route", {});
  await unbutton(job, api, chat, message);
  return { sent: 0, unbuttoned: true };
}

/// Its webhook at its own inbox (`job.inbox`, the platform's word for
/// where Telegram reaches it), taking UPDATES, with its secret (filled at
/// the platform's egress, never seen here).
function setHook(job, api) {
  const query = new URLSearchParams({ url: job.inbox, allowed_updates: JSON.stringify(UPDATES) }).toString();
  return telegram(job, api, "setWebhook", { query: `${query}&secret_token={{TELEGRAM_WEBHOOK_SECRET}}` });
}

/// Its webhook set again with UPDATES, once, when what it last set
/// differs (`route`'s `resubscribe`): only while Telegram's webhook is its
/// own inbox, so another connector of the same bot, or a service its owner
/// moved the bot to, keeps it (said so, and not asked again for this
/// list). Whether it takes UPDATES now; a refusal is asked again next run.
async function subscribe(job, api) {
  // another run setting it now: that one's alone
  if (!(await job.call("subscribing", {})).claimed) return false;
  // Telegram not answering (its retries run out: a step that failed) is
  // no answer either: asked again next run, and this run goes on
  const asked = async (call) => {
    try {
      return await call();
    } catch {
      return { ok: false };
    }
  };
  const info = await asked(() => telegram(job, api, "getWebhookInfo"));
  if (!info.ok) return (await job.call("subscribed", { outcome: "unanswered" }), false);
  if (typeof job.inbox !== "string" || info.result?.url !== job.inbox) return (await job.call("subscribed", { outcome: "elsewhere" }), false);
  const hook = await asked(() => setHook(job, api));
  await job.call("subscribed", { outcome: hook.ok ? "taken" : "unanswered" });
  return hook.ok;
}

/// Its route (`route`), its webhook set again first if it takes another
/// list than UPDATES: what Telegram sends it follows from the one list,
/// from the first reply after a release (an update's, `intake`, after its
/// words went, so they never wait on Telegram).
async function routed(job) {
  const route = await job.call("route", {});
  if (!route.resubscribe) return route;
  await subscribe(job, route.api);
  // read again: what its webhook takes, and who is paired, as they are
  // now (its owner may have unpaired it while Telegram answered)
  return job.call("route", {});
}

/// Whether its agent's bridge takes `kind` relayed through this door, as
/// the menu it posted here last says (`relays`): a bridge before it says
/// nothing, and is sent nothing it would pass over, its owner's commands
/// going as words and its questions answered in words.
function takes(menu, door, kind) {
  return menu?.agent === door?.to && Array.isArray(menu.relays) && menu.relays.includes(kind);
}

/// The bot's `/` menu (`setMyCommands`), as its agent's menu says: each
/// command Telegram can name, described as the menu describes it. Whether
/// Telegram took it; a refusal is no failure of the run.
async function setMenu(job, api, menu) {
  const commands = menu.filter((c) => BOT_COMMAND.test(c.name)).map((c) => ({ command: c.name, description: c.description || c.name }));
  try {
    return (await telegram(job, api, "setMyCommands", { body: { commands } })).ok;
  } catch {
    return false;
  }
}

/// The agent's menu, as it posted it here (`commands`): kept, so its
/// owner's `/name` is that command, and set as the bot's `/` menu, while
/// its bridge takes commands through a door (else the bot's menu is
/// none: they would go as words).
async function menuSynced(job, record) {
  const menu = menuOf(record.body, record.principal);
  if (!menu) return { sent: 0, why: "not its menu" };
  const relays = relaysOf(record.body);
  const { kept } = await job.call("menu", { agent: record.principal, commands: menu, relays, seq: record.seq });
  if (!kept) return { sent: 0, why: "an older menu" };
  const { api, bot } = await job.call("route", {});
  if (!bot) return { sent: 0, menu: menu.length, why: "no bot connected" };
  const shown = relays.includes("command") ? menu : [];
  return { sent: 0, menu: shown.length, set: await setMenu(job, api, shown) };
}

/// A tap on one of a question's buttons (`callback_query`), from the
/// account paired alone: the question's answer, as pressing it in the chat
/// sends it (`prompt_response`, relayed as its owner's), taken once
/// (`tap`); one already answered, closed or expired says so. Every tap is
/// answered (`answerCallbackQuery`), so Telegram stops showing it pending.
async function tapped(job, update) {
  const q = update.callback_query;
  if (typeof q?.id !== "string" || !Number.isInteger(q?.from?.id) || q.from.is_bot) return { ignored: "not a tap" };
  if (!(await job.call("seen", { update: update.update_id, chat: q.message?.chat?.id })).fresh) return { ignored: "taken already" };
  const { api, paired, menu } = await job.call("route", {});
  const answer = async (text) => {
    try {
      await telegram(job, api, "answerCallbackQuery", { body: { callback_query_id: q.id, ...(text ? { text: [...text].slice(0, TAP_SAID_MAX).join("") } : {}) } });
    } catch {}
  };
  if (!paired || paired.user !== q.from.id || paired.chat !== q.message?.chat?.id) {
    await answer(NOT_YOURS);
    return { ignored: "not its owner's" };
  }
  if (!job.door) {
    await answer("This chat isn't linked to your agent.");
    return { ignored: "not linked" };
  }
  // a bridge that takes no answer through a door (an older one, its
  // computer not restarted since): not sent, so none is said sent
  if (!takes(menu, job.door, "prompt_response")) {
    await answer(TAP_ELSEWHERE);
    return { ignored: "its agent takes no taps yet" };
  }
  const data = /^q:(\d{1,15}):(\d{1,2})$/.exec(typeof q.data === "string" ? q.data : "");
  const took = data ? await job.call("tap", { n: Number(data[1]), i: Number(data[2]), agent: job.door.to, chat: q.message.chat.id, message: q.message?.message_id }) : { why: "closed" };
  if (!took.card) {
    await answer(TAP_STALE[took.why] ?? TAP_CLOSED);
    return { ignored: `a question ${took.why}` };
  }
  const c = took.card;
  await job.publish("chat", { kind: "prompt_response", prompt: c.prompt, option: c.option, agent: c.agent, turn: c.turn, relayed: job.door.relayed }, "prompt_response");
  await answer(`Sent: ${c.label}`);
  return { answered: c.option };
}

/// The cards kept: the newest CARDS_MAX still open and the newest
/// CARDS_MAX closed, so closures (most of them of questions never shown
/// with buttons) never push out a card still open.
function prune(sql) {
  for (const which of ["closed IS NULL", "closed IS NOT NULL"]) sql.exec(`DELETE FROM cards WHERE n IN (SELECT n FROM cards WHERE ${which} ORDER BY n DESC LIMIT -1 OFFSET ?)`, CARDS_MAX);
}

export class App extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL)");
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS seen (update_id INTEGER PRIMARY KEY)");
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS said (chat INTEGER NOT NULL, message INTEGER NOT NULL, seq INTEGER NOT NULL, words TEXT, PRIMARY KEY (chat, message))");
    // what its owner sends together, until it goes as one message
    // (`gather`); a batch's id is never another's after it went
    // `taken`: its parts taken, the batch kept until it went (`went`);
    // `kind`: `kindOf`'s, its words' until a file claims them
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS batches (id INTEGER PRIMARY KEY AUTOINCREMENT, chat INTEGER NOT NULL, lead INTEGER NOT NULL, opened INTEGER NOT NULL, last INTEGER NOT NULL, joinable INTEGER NOT NULL, taken INTEGER NOT NULL DEFAULT 0, kind TEXT NOT NULL DEFAULT 'words')");
    // `ready`: 0 its file still coming, 1 ready to go, -1 its file lost,
    // 2 taken (kept until its batch went);
    // `message`, `reply_to`: its part's Telegram message, and the record it quotes;
    // `chars`: its words' characters (`quietOf`)
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS parts (update_id INTEGER PRIMARY KEY, batch INTEGER NOT NULL, ready INTEGER NOT NULL, bytes INTEGER NOT NULL, files INTEGER NOT NULL, message INTEGER, reply_to INTEGER, part TEXT NOT NULL, chars INTEGER NOT NULL DEFAULT 0)");
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS turns (turn TEXT PRIMARY KEY, chat INTEGER NOT NULL, message INTEGER NOT NULL, at INTEGER NOT NULL)");
    // the questions sent with buttons: what each button answers, where it
    // was sent, and whether it was tapped or closed since
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS cards (n INTEGER PRIMARY KEY AUTOINCREMENT, agent TEXT NOT NULL, turn TEXT NOT NULL, prompt TEXT NOT NULL, options TEXT NOT NULL, expires INTEGER, chat INTEGER, message INTEGER, tapped TEXT, closed TEXT, UNIQUE (agent, turn, prompt))");
  }

  get(k) {
    const row = this.ctx.storage.sql.exec("SELECT v FROM kv WHERE k = ?", k).toArray()[0];
    return row ? JSON.parse(row.v) : null;
  }

  put(k, v) {
    if (v === null) this.ctx.storage.sql.exec("DELETE FROM kv WHERE k = ?", k);
    else this.ctx.storage.sql.exec("INSERT INTO kv (k, v) VALUES (?, ?) ON CONFLICT (k) DO UPDATE SET v = excluded.v", k, JSON.stringify(v));
  }

  state() {
    const bot = this.get("bot");
    const paired = this.get("paired");
    const p = this.get("pairing");
    // its code null for a pairing a release before made (its link alone)
    const pairing = p && Date.now() <= p.expires ? { link: p.link, code: p.code ?? null, expires: p.expires, candidate: p.candidate ? { user: p.candidate.user, name: p.candidate.name } : null } : null;
    // `answered`: the attempts `connect` answered lately (each a page's own
    // word), so a page that asked sees its own answer come, the same bot's
    // token again included, whatever other connects answered meanwhile
    // `held`: its owner took the bot their Vault held for this chat
    // (`hold`), and it has not connected since
    // `refused`: its door's trouble, a refusal of Telegram's no retry mends
    return { bot: bot ? { username: bot.username } : null, error: this.get("error"), paired: paired ? { name: paired.name } : null, pairing, answered: this.get("answered") ?? [], held: this.get("held") === true, refused: this.get("refused") };
  }

  // its door's trouble (applib/refusals.mjs), in its owner's words, and
  // the chat that refused it (`at`; none for its token), until that chat
  // reaches it again or its owner connects or pairs again
  refused({ error, at = null }) {
    this.put("refused", String(error).slice(0, 300));
    this.put("refused_at", at === null ? null : String(at).slice(0, 64));
    return { ok: true };
  }

  // what mends its trouble met in a chat: that chat reaching it again
  // (`at`), or a pairing (any); a token refused, met in none, only a
  // connect mends (the next refusal says any other again)
  mend(at) {
    const where = this.get("refused_at");
    if (where === null || (at !== undefined && where !== String(at))) return;
    this.put("refused", null);
    this.put("refused_at", null);
  }

  // `platform`, which a page before `job.inbox` named, is not read
  // (docs/technical-debt-ledger.md, "Telegram's connect takes a `platform`
  // it does not read")
  async connect({ api = TELEGRAM, attempt } = {}, job) {
    const base = new URL(api).origin;
    // the attempt its page named, if it named one, with each answer
    const said = typeof attempt === "string" ? { attempt } : {};
    const me = await telegram(job, base, "getMe");
    if (!me.ok || typeof me.result?.username !== "string") {
      await job.call("known", { error: `Telegram didn't take that bot token (${me.description}).`, ...said });
      return { connected: false };
    }
    const hook = await setHook(job, base);
    if (!hook.ok) {
      await job.call("known", { error: `Telegram didn't take its webhook (${hook.description}).`, ...said });
      return { connected: false };
    }
    await job.call("known", { bot: { id: me.result.id, username: me.result.username }, api: base, updates: UPDATES, ...said });
    // the bot's `/` menu, as its agent last posted it here: another bot's
    // token has none until it is set
    const { menu } = await job.call("route", {});
    if (menu && menu.agent === job.door?.to) await setMenu(job, base, takes(menu, job.door, "command") ? menu.commands : []);
    return { connected: true, bot: me.result.username };
  }

  known({ bot, api, error, attempt = null, updates = null }, call) {
    if (call.agent) throw new Error("its owner connects it, in person");
    if (typeof attempt === "string") this.put("answered", [...(this.get("answered") ?? []), attempt.slice(0, 64)].slice(-ANSWERED_MAX));
    if (error) {
      this.put("error", String(error).slice(0, 300));
      return { ok: false };
    }
    this.put("error", null);
    // another bot: the account paired with the one before is no one here,
    // and its update and message ids are another bot's
    if (this.get("bot")?.id !== bot.id) {
      this.put("paired", null);
      this.put("pairing", null);
      this.ctx.storage.sql.exec("DELETE FROM seen");
      this.ctx.storage.sql.exec("DELETE FROM said");
      this.ctx.storage.sql.exec("DELETE FROM turns");
    }
    this.put("bot", { id: bot.id, username: String(bot.username).slice(0, 64) });
    this.put("api", api);
    this.put("held", null);
    this.put("refused", null);
    this.put("refused_at", null);
    // what its webhook takes now, as `connect` set it
    this.put("updates", Array.isArray(updates) ? updates.filter((u) => typeof u === "string").slice(0, 16) : null);
    this.put("elsewhere", null);
    return { ok: true };
  }

  // a run of `subscribe` holding its webhook to set it again, while no
  // other run holds it (or one cut short has held it SUBSCRIBING_MS)
  subscribing() {
    const at = this.get("subscribing");
    if (Number.isFinite(at) && Date.now() < at + SUBSCRIBING_MS) return { claimed: false };
    this.put("subscribing", Date.now());
    return { claimed: true };
  }

  // its webhook set again by `subscribe` (`taken`: it takes UPDATES now),
  // found elsewhere than its inbox (so this list is not asked again until
  // its owner connects it), or not answered (asked again next run); let go
  subscribed({ outcome }) {
    if (outcome === "taken") this.put("updates", [...UPDATES]);
    if (outcome === "elsewhere") this.put("elsewhere", UPDATES.join(","));
    this.put("subscribing", null);
    return { ok: true };
  }

  // its owner takes the bot their Vault holds for this chat (setup.js),
  // said before the token moves here: a page that lost the move's answer,
  // or one opened again, offers that bot again until it connects
  hold(_, call) {
    if (call.agent) throw new Error("its owner sets it up, in person");
    this.put("held", true);
    return { ok: true };
  }

  pair(_, call) {
    if (call.agent) throw new Error("its owner pairs it, in person");
    const bot = this.get("bot");
    if (!bot) throw new Error("connect the bot first");
    const nonce = hex(crypto.getRandomValues(new Uint8Array(16)));
    const code = newCode();
    const expires = Date.now() + PAIRING_MS;
    const link = `https://t.me/${encodeURIComponent(bot.username)}?start=${nonce}`;
    this.put("pairing", { nonce, code, expires, link, candidate: null, misses: 0 });
    return { link, code, expires };
  }

  // the inbox's run, with how an account answered the pairing: the nonce
  // its link's `/start` carried, or the code it sent. The account that
  // answers, while it holds, is proposed, never bound. Its inbox's records
  // are its members' to read, so a member who saw either could call this
  // with an account of its own choosing: the owner's own answer always
  // comes too, so two accounts answering one pairing propose no one, and
  // its owner pairs again. A code can be guessed, so each wrong one counts,
  // from anyone, and the MISSES_MAX-th ends the pairing; a link that is
  // not this pairing's is an earlier one's, no guess. `why` none was
  // proposed: `expired` (no pairing holds: past its ten minutes,
  // confirmed, let go or ended), `wrong` (not its code), `ended` (the
  // wrong code that ended it).
  propose({ nonce, code, user, chat, name }) {
    const p = this.get("pairing");
    if (!p || Date.now() > p.expires) return { proposed: false, why: "expired" };
    if (nonce !== undefined ? nonce !== p.nonce : typeof p.code !== "string" || code !== p.code) {
      if (nonce !== undefined) return { proposed: false, why: "expired" };
      const misses = (p.misses ?? 0) + 1;
      this.put("pairing", misses < MISSES_MAX ? { ...p, misses } : null);
      return { proposed: false, why: misses < MISSES_MAX ? "wrong" : "ended" };
    }
    if (p.candidate) {
      if (p.candidate.user === user && p.candidate.chat === chat) return { proposed: true };
      this.put("pairing", null);
      return { proposed: false, conflict: true };
    }
    this.put("pairing", { ...p, candidate: { user, chat, name: String(name).slice(0, 64) } });
    return { proposed: true };
  }

  confirm({ user }, call) {
    if (call.agent) throw new Error("its owner confirms it, in person");
    const p = this.get("pairing");
    if (!p?.candidate || p.candidate.user !== user || Date.now() > p.expires) throw new Error("no account is waiting to be confirmed: pair again");
    this.put("paired", { ...p.candidate, bot: this.get("bot")?.id });
    this.put("pairing", null);
    this.mend();
    return { paired: { name: p.candidate.name } };
  }

  unpair(_, call) {
    if (call.agent) throw new Error("its owner unpairs it, in person");
    this.put("paired", null);
    this.put("pairing", null);
    return { ok: true };
  }

  // an update taken once: Telegram sends one again until it hears a 2xx;
  // one new, from `chat`, is that chat reaching this door again (`mend`).
  // With the bot connected as it is taken, whose chat its message's id is
  // in: a step's answer, so a run restarted after another bot connected
  // still reads the one it took it with
  seen({ update, chat }) {
    const fresh = this.ctx.storage.sql.exec("INSERT INTO seen (update_id) VALUES (?) ON CONFLICT DO NOTHING RETURNING update_id", update).toArray().length === 1;
    this.ctx.storage.sql.exec("DELETE FROM seen WHERE update_id NOT IN (SELECT update_id FROM seen ORDER BY update_id DESC LIMIT ?)", SEEN_MAX);
    if (fresh && Number.isInteger(chat)) this.mend(chat);
    return { fresh, bot: this.get("bot")?.id ?? null };
  }

  // Telegram messages of chat `chat` that are chat record `seq`: its
  // owner's message relayed (with the digest of what it said, `words`), or
  // the messages an agent's reply went in. The newest SAID_MAX are kept,
  // by message id (Telegram counts a chat's messages up); an edit's record
  // takes its message's place.
  said({ chat, messages, seq }) {
    for (const { id, words = null } of messages) {
      this.ctx.storage.sql.exec("INSERT INTO said (chat, message, seq, words) VALUES (?, ?, ?, ?) ON CONFLICT (chat, message) DO UPDATE SET seq = excluded.seq, words = excluded.words", chat, id, seq, words);
    }
    this.ctx.storage.sql.exec("DELETE FROM said WHERE rowid NOT IN (SELECT rowid FROM said ORDER BY message DESC LIMIT ?)", SAID_MAX);
    return { ok: true };
  }

  // the chat record Telegram message `message` is, or null, and the digest
  // of what it said: one this connector relayed or sent, while it is kept
  quoted({ chat, message }) {
    const row = this.ctx.storage.sql.exec("SELECT seq, words FROM said WHERE chat = ? AND message = ?", chat, message).toArray()[0];
    return { seq: row ? row.seq : null, words: row?.words ?? null };
  }

  // A message of its owner's, update `update` of chat `chat`, as a part of
  // the chat's open batch (above): its `part` ({text, message, words,
  // reply_to?}), its `kind` (`kindOf`), its words' `chars`, and how much of
  // a message it takes (`bytes` of words, `files`). The part that opens a
  // batch leads it. Taken once: the same update again answers as it did.
  // An `edit` whose words are its message's latest (a batch's, gone or
  // not, else the record's) is nothing new (`unchanged`), decided here, at
  // once with its gathering.
  gather({ update, chat, part, bytes, files, kind = "words", chars = 0, edit = false }) {
    const sql = this.ctx.storage.sql;
    const now = Date.now();
    const led = (batch) => ({ batch, lead: sql.exec("SELECT lead FROM batches WHERE id = ?", batch).toArray()[0]?.lead === update });
    const had = sql.exec("SELECT batch FROM parts WHERE update_id = ?", update).toArray()[0];
    if (had) return led(had.batch);
    const old = sql.exec("SELECT id FROM batches WHERE opened < ?", now - BATCH_KEPT_MS).toArray();
    for (const { id } of old) {
      sql.exec("DELETE FROM parts WHERE batch = ?", id);
      sql.exec("DELETE FROM batches WHERE id = ?", id);
    }
    if (edit) {
      const latest = sql.exec("SELECT p.part FROM parts p JOIN batches b ON b.id = p.batch WHERE b.chat = ? AND p.message = ? ORDER BY p.update_id DESC LIMIT 1", chat, part.message).toArray()[0];
      const words = latest ? JSON.parse(latest.part).words : sql.exec("SELECT words FROM said WHERE chat = ? AND message = ?", chat, part.message).toArray()[0]?.words;
      if (typeof words === "string" && words === part.words) return { unchanged: true };
    }
    // whether the part fits batch `id`: at most what one message carries,
    // and one quoted record (a reply to another is the next's)
    const fits = (id) => {
      const held = sql.exec("SELECT COUNT(*) AS n, COALESCE(SUM(bytes), 0) AS bytes, COALESCE(SUM(files), 0) AS files FROM parts WHERE batch = ? AND ready >= 0", id).toArray()[0];
      const quotes = Number.isInteger(part.reply_to) && sql.exec("SELECT 1 FROM parts WHERE batch = ? AND ready >= 0 AND reply_to IS NOT NULL AND reply_to != ? LIMIT 1", id, part.reply_to).toArray().length > 0;
      return !quotes && held.n < BATCH_PARTS_MAX && held.files + files <= BATCH_FILES_MAX && held.bytes + bytes + PART_BREAK.length * held.n <= BATCH_TEXT_MAX_BYTES;
    };
    // a batch a lost run left (older than GATHER_BEFORE_MS) takes no one.
    // A part Telegram sent before one already gathered (its run slower to
    // reach here) takes its place: it joins the batch of the part Telegram
    // sent next after it, unless that batch was taken
    const next = sql.exec("SELECT b.id, b.taken, b.opened FROM parts p JOIN batches b ON b.id = p.batch WHERE b.chat = ? AND p.update_id > ? ORDER BY p.update_id LIMIT 1", chat, update).toArray()[0];
    let open = next && next.taken === 0 && now - next.opened < GATHER_BEFORE_MS && fits(next.id) ? next : null;
    if (!open) {
      // else the open batch: an edit joins its own message's batch;
      // another part joins while the batch is still quiet (`quietLeft`):
      // words join words, a burst its photos, an album its items, and a
      // file claims the words just before it
      open = sql.exec("SELECT id, kind, opened, last FROM batches WHERE chat = ? AND joinable = 1 ORDER BY id DESC LIMIT 1", chat).toArray()[0];
      if (open) {
        const mine = edit && sql.exec("SELECT 1 FROM parts WHERE batch = ? AND message = ? AND ready >= 0 LIMIT 1", open.id, part.message).toArray().length > 0;
        const quiet = quietLeft(sql, open.id, open.kind, open.last, now) > 0 && ((open.kind === kind && kind !== "file") || (open.kind === "words" && kind !== "words"));
        if (!(now - open.opened < GATHER_BEFORE_MS && (mine || quiet) && fits(open.id))) {
          sql.exec("UPDATE batches SET joinable = 0 WHERE id = ?", open.id);
          open = null;
        }
      }
    }
    const batch = open ? open.id : sql.exec("INSERT INTO batches (chat, lead, opened, last, joinable, kind) VALUES (?, ?, ?, ?, 1, ?) RETURNING id", chat, update, now, now, kind).toArray()[0].id;
    // words a file claimed are that file's batch
    if (open) sql.exec("UPDATE batches SET last = ?, kind = CASE WHEN kind = 'words' THEN ? ELSE kind END WHERE id = ?", now, kind, batch);
    const of = (n) => (Number.isInteger(n) ? n : null);
    sql.exec("INSERT INTO parts (update_id, batch, ready, bytes, files, message, reply_to, part, chars) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)", update, batch, files > 0 ? 0 : 1, bytes, files, of(part.message), of(part.reply_to), JSON.stringify(part), Number.isInteger(chars) && chars > 0 ? chars : 0);
    return led(batch);
  }

  // part `update`'s file kept (`attachment`), or lost (none): ready to go,
  // or left out. `left`: its batch went without it, so it goes alone.
  kept({ update, attachment }) {
    const sql = this.ctx.storage.sql;
    const row = sql.exec("SELECT part FROM parts WHERE update_id = ?", update).toArray()[0];
    if (!row) return { left: true };
    if (attachment) sql.exec("UPDATE parts SET ready = 1, part = ? WHERE update_id = ?", JSON.stringify({ ...JSON.parse(row.part), attachment }), update);
    else sql.exec("UPDATE parts SET ready = -1 WHERE update_id = ?", update);
    return { left: false };
  }

  // batch `batch`'s parts ready to go, in the order Telegram sent them,
  // once it may go (above), the batch kept until it went (`went`); else
  // how long to `wait`. `last`: its leader's last look, which takes what
  // is ready.
  take({ batch, last = false }) {
    const sql = this.ctx.storage.sql;
    const now = Date.now();
    const b = sql.exec("SELECT chat, opened, last, joinable, taken, kind FROM batches WHERE id = ?", batch).toArray()[0];
    if (!b || b.taken === 1) return { parts: [] };
    if (!last) {
      // the batch before it goes first, until it went: one a run lost
      // (older than GATHER_BEFORE_MS) holds no one
      const before = sql.exec("SELECT 1 FROM batches WHERE chat = ? AND id < ? AND opened > ? LIMIT 1", b.chat, batch, now - GATHER_BEFORE_MS).toArray().length > 0;
      if (before && now - b.opened < GATHER_BEFORE_MS) return { wait: grown(now - b.opened) };
      const quiet = quietLeft(sql, batch, b.kind, b.last, now);
      if (b.joinable === 1 && quiet > 0) return { wait: quiet };
      const coming = sql.exec("SELECT COUNT(*) AS n FROM parts WHERE batch = ? AND ready = 0", batch).toArray()[0].n;
      if (coming > 0 && now - b.last < GATHER_READY_MS) return { wait: grown(now - b.last) };
    }
    const parts = sql.exec("SELECT part FROM parts WHERE batch = ? AND ready = 1 ORDER BY update_id", batch).toArray().map((r) => JSON.parse(r.part));
    // those taken are kept until it went (an edit is weighed against
    // them); a file still coming goes on its own (`kept`: `left`)
    sql.exec("DELETE FROM parts WHERE batch = ? AND ready != 1", batch);
    sql.exec("UPDATE parts SET ready = 2 WHERE batch = ?", batch);
    sql.exec("UPDATE batches SET joinable = 0, taken = 1 WHERE id = ?", batch);
    return { parts };
  }

  // batch `batch` went (or had nothing to go), its parts with it: the next
  // may go
  went({ batch }) {
    this.ctx.storage.sql.exec("DELETE FROM parts WHERE batch = ?", batch);
    this.ctx.storage.sql.exec("DELETE FROM batches WHERE id = ?", batch);
    return { ok: true };
  }

  // a relayed message the agent owes an answer, from chat `chat`: `typing`
  // shows it working while this one is the latest owed (a newer message
  // takes over), from now: at work at once if a turn of its agent's runs
  // here (it waits its turn, or that turn takes it: an answer in words),
  // else waiting on it
  owe({ chat } = {}) {
    const id = (this.get("typing")?.id ?? 0) + 1;
    this.put("typing", { id, chat: Number.isInteger(chat) ? chat : null, at: Date.now(), phase: this.get("turns")?.running ? "working" : "waiting" });
    return { id };
  }

  // whether `typing` run `id` shows its message worked on, to the account
  // it came from (`chat`: none unpaired since, nor another paired), and
  // whether its agent is still to start on anything since it came
  owed({ id, chat }) {
    const t = this.get("typing");
    if (t?.id !== id) return { typing: false, why: "answered", waiting: false };
    const waiting = phaseOf(t) === "waiting";
    if (chat !== undefined && this.get("paired")?.chat !== chat) return { typing: false, why: "unpaired", waiting };
    if (phaseOf(t) === "idle") return { typing: false, why: "answered", waiting };
    if (Number.isInteger(t.at) && Date.now() - t.at >= TYPING_MS_MAX) return { typing: false, why: "cap", waiting };
    return { typing: true, waiting };
  }

  // its agent said something to them, in turn `turn`: a reply, or a
  // question it waits on. One of a turn before the one running now (its
  // run came late) stops nothing.
  answered({ turn } = {}) {
    const t = this.get("typing");
    const running = this.get("turns")?.running;
    if (t && !(running && typeof turn === "string" && turn !== running)) this.put("typing", { ...t, phase: "idle" });
    return { ok: true };
  }

  // a turn of its agent's started here (its record `seq` on `work`): it
  // works (on the message owed, or on the turn before it, or a cut one's
  // continuation), and typing that stopped as the turn before ended shows
  // again, to the account its message came from, within its cap: a new
  // run (`again`: its input), under a new id, so none before it still
  // shows. A start older than what was heard since (its run came late)
  // changes nothing.
  started({ turn, seq }) {
    const k = this.get("turns");
    if (late(k, seq)) return { again: null };
    this.put("turns", { running: turn, seq: Number.isInteger(seq) ? seq : null });
    const t = this.get("typing");
    if (!t) return { again: null };
    const live = Number.isInteger(t.at) && Date.now() - t.at < TYPING_MS_MAX && Number.isInteger(t.chat) && this.get("paired")?.chat === t.chat;
    if (phaseOf(t) !== "idle" || !live) {
      this.put("typing", { ...t, phase: "working" });
      return { again: null };
    }
    const id = t.id + 1;
    this.put("typing", { ...t, id, phase: "working" });
    return { again: { chat: t.chat, id } };
  }

  // a turn of its agent's ended here (its record `seq` on `work`): its work
  // here ends (a chat's turns run one at a time), unless what was heard
  // since is newer (its run came late)
  ended({ seq }) {
    const k = this.get("turns");
    if (late(k, seq)) return { ok: true };
    this.put("turns", { running: null, seq: Number.isInteger(seq) ? seq : null });
    const t = this.get("typing");
    if (t) this.put("typing", { ...t, phase: "idle" });
    return { ok: true };
  }

  // the Telegram message a turn answers, from the chat it came from, kept
  // as `intake` publishes it (the turn's id is its record's), the latest
  // TURNS_MAX. Only the bot connected now's: a message id is its chat with
  // that bot's, and another connecting meanwhile cleared the rest (`known`)
  took({ turn, chat, message, bot }) {
    if (bot !== this.get("bot")?.id) return { ok: false };
    this.ctx.storage.sql.exec("INSERT INTO turns (turn, chat, message, at) VALUES (?, ?, ?, ?) ON CONFLICT (turn) DO NOTHING", String(turn), chat, message, Date.now());
    this.ctx.storage.sql.exec("DELETE FROM turns WHERE turn NOT IN (SELECT turn FROM turns ORDER BY at DESC, turn LIMIT ?)", TURNS_MAX);
    return { ok: true };
  }

  // the message turn `turn`'s reply answers, if it came from Telegram:
  // `{chat, message}`, else nulls
  answers({ turn }) {
    const row = this.ctx.storage.sql.exec("SELECT chat, message FROM turns WHERE turn = ?", String(turn)).toArray()[0];
    return { chat: row?.chat ?? null, message: row?.message ?? null };
  }

  // where its runs talk to Telegram, and with whom: its bot, the account
  // paired, its agent's menu as it posted it here, and whether its webhook
  // takes taps on buttons (`buttons`: set by this release's `connect`)
  route() {
    const paired = this.get("paired");
    const bot = this.get("bot");
    const updates = this.get("updates");
    const current = Array.isArray(updates) && updates.length === UPDATES.length && UPDATES.every((u) => updates.includes(u));
    // set with another list than this release's, and not found elsewhere
    // for this one: `subscribe` sets it again
    const resubscribe = bot !== null && !current && this.get("elsewhere") !== UPDATES.join(",");
    return { api: this.get("api") ?? TELEGRAM, paired: paired ? { user: paired.user, chat: paired.chat } : null, bot: bot ? { username: bot.username } : null, menu: this.get("menu"), buttons: (updates ?? []).includes("callback_query"), resubscribe };
  }

  // its agent's menu, as `menuSynced` read it from its `commands` record
  // `seq` on `work`: one posted before the menu kept (its run came late)
  // is not kept, so a runtime's old commands never come back
  menu({ agent, commands, relays = [], seq }) {
    if (typeof agent !== "string" || !Array.isArray(commands) || !Number.isInteger(seq)) throw new Error("a menu names its agent, its commands and its seq");
    const was = this.get("menu");
    if (Number.isInteger(was?.seq) && was.seq > seq) return { kept: false };
    this.put("menu", { agent, commands: menuOf({ kind: "commands", agent, commands }, agent), relays: relaysOf({ relays }), seq });
    return { kept: true };
  }

  // a question sent with buttons (`ask`): remembered once by its card
  // (its agent, turn and prompt), the message it went in once sent;
  // answers its number and whether the card closed meanwhile
  card({ agent, turn, prompt, options, expires = null, chat = null, message = null }) {
    if (typeof agent !== "string" || typeof turn !== "string" || typeof prompt !== "string" || !Array.isArray(options)) throw new Error("a card names its agent, turn, prompt and options");
    const sql = this.ctx.storage.sql;
    const kept = options.slice(0, 8).map((o) => ({ id: String(o?.id).slice(0, 32), label: String(o?.label).slice(0, 200) }));
    const int = (v) => (Number.isInteger(v) ? v : null);
    const find = () => sql.exec("SELECT n, closed FROM cards WHERE agent = ? AND turn = ? AND prompt = ?", agent, turn, prompt).toArray()[0];
    let row = find();
    if (!row) {
      sql.exec("INSERT INTO cards (agent, turn, prompt, options, expires, chat) VALUES (?, ?, ?, ?, ?, ?)", agent, turn, prompt, JSON.stringify(kept), int(expires), int(chat));
      prune(sql);
      row = find();
    }
    if (int(message) !== null) sql.exec("UPDATE cards SET message = ? WHERE n = ?", message, row.n);
    return { n: row.n, closed: row.closed !== null };
  }

  // a tap on button `i` of card `n`, on the message in `chat` it went in,
  // for the agent bound now: taken once, while its card is open, unexpired
  // and not tapped already; answers the card's answer, or `why` not
  // (`answered`, `expired`, or another way it closed; `gone`: no such card
  // or button here, or its number another connector's, on another message)
  tap({ n, i, agent, chat, message }) {
    const sql = this.ctx.storage.sql;
    const row = Number.isInteger(n) ? sql.exec("SELECT * FROM cards WHERE n = ?", n).toArray()[0] : undefined;
    if (!row || row.agent !== agent || row.chat !== chat) return { why: "gone" };
    // shown, its message not kept yet (`ask` keeps it once Telegram
    // answers): its owner taps again, and not on another message for it
    if (row.message === null && row.closed === null) return { why: "not sent yet" };
    if (row.message !== message) return { why: "gone" };
    if (row.closed !== null) return { why: row.closed };
    if (row.tapped !== null) return { why: "answered" };
    if (row.expires !== null && Date.now() >= row.expires) return { why: "expired" };
    const o = Number.isInteger(i) ? JSON.parse(row.options)[i] : undefined;
    if (!o) return { why: "gone" };
    sql.exec("UPDATE cards SET tapped = ? WHERE n = ?", o.id, n);
    return { card: { agent: row.agent, turn: row.turn, prompt: row.prompt, option: o.id, label: o.label } };
  }

  // a card closed (`cardClosed`): no tap counts after; answers where its
  // buttons are, the first time alone. One not shown yet (its question's
  // run comes after) is kept closed, so it is never asked.
  close({ agent, turn, prompt, outcome }) {
    if (typeof agent !== "string" || typeof turn !== "string" || typeof prompt !== "string") throw new Error("a closure names its agent, turn and prompt");
    const sql = this.ctx.storage.sql;
    const row = sql.exec("SELECT n, chat, message, closed FROM cards WHERE agent = ? AND turn = ? AND prompt = ?", agent, turn, prompt).toArray()[0];
    if (!row) {
      sql.exec("INSERT INTO cards (agent, turn, prompt, options, closed) VALUES (?, ?, ?, '[]', ?)", agent, turn, prompt, String(outcome).slice(0, 32));
      prune(sql);
      return { chat: null, message: null };
    }
    if (row.closed !== null) return { chat: null, message: null };
    sql.exec("UPDATE cards SET closed = ? WHERE n = ?", String(outcome).slice(0, 32), row.n);
    prune(sql);
    return { chat: row.chat, message: row.message };
  }

  async intake({ record } = {}, job) {
    // its inbox's trigger alone: a member who calls it relays nothing
    if (job.via !== "channel") return { ignored: "only its inbox's trigger" };
    const update = record?.body?.payload;
    if (Number.isInteger(update?.update_id) && update.callback_query) return tapped(job, update);
    // a message, or its sender's edit of one (`edited_message`)
    const edit = update?.message == null && update?.edited_message != null;
    const m = edit ? update.edited_message : update?.message;
    if (!Number.isInteger(update?.update_id) || m?.chat?.type !== "private" || !Number.isInteger(m?.from?.id) || m.from.is_bot) return { ignored: "not a direct message" };
    const taken = await job.call("seen", { update: update.update_id, chat: m.chat.id });
    if (!taken.fresh) return { ignored: "taken already" };
    const { api, paired, bot, menu, resubscribe } = await job.call("route", {});
    // its words: its text, or a photo's or a file's caption, each with its
    // hidden links
    const text = (typeof m.text === "string" ? linked(m.text, m.entities) : typeof m.caption === "string" ? linked(m.caption, m.caption_entities) : "").trim();
    // a pairing's answers, and a command, are their own words alone, as
    // they sent them: a forwarded `/start` or code is someone else's, an
    // edited one no answer
    const own = !edit && forwarded(m) === null && !m.via_bot && typeof m.text === "string" ? m.text.trim() : null;
    const start = own === null ? null : /^\/start(?:@\w+)?\s+([0-9a-f]{32})$/.exec(own);
    if (start) return answerPairing(job, api, m, { nonce: start[1] });
    // anyone but the account its owner confirmed is no one here, but for
    // how they answer a pairing: its code, or Telegram's Start without its
    // link (no Start shows at all in a chat they have had with the bot),
    // told where the code is. Nothing else of theirs is answered.
    if (!paired || paired.user !== m.from.id || paired.chat !== m.chat.id) {
      const code = own === null ? null : codeOf(own);
      if (code !== null) return answerPairing(job, api, m, { code });
      if (own !== null && /^\/start(?:@\w+)?(?:\s|$)/.test(own)) {
        await tell(job, api, m.chat.id, HOW_TO_PAIR);
        return { ignored: "not its owner's", told: "how to pair" };
      }
      return { ignored: "not its owner's" };
    }
    // an edit carries its words alone (its file went with the message), and
    // one with none (a live location moving, a caption taken away) says
    // nothing new
    if (edit && !text) return { ignored: "an edit with no words" };
    // a video message is not carried, so nothing spoken in it is half heard
    if (m.video_note != null) {
      await tell(job, api, m.chat.id, NO_VIDEO_NOTE);
      return { ignored: "a video message" };
    }
    const file = edit ? null : fileOf(m);
    const words = text || described(m) || "";
    if (!words && !file) {
      await tell(job, api, m.chat.id, NOT_CARRIED);
      return { ignored: "not text or a file" };
    }
    // its binding, as the platform tells it: no guess at which agent
    if (!job.door) {
      await tell(job, api, m.chat.id, "This chat isn't linked to your agent.");
      return { ignored: "not linked" };
    }
    // a command of its agent's menu, typed as its owner's own words: that
    // command, as in the chat (docs/chat-records.md, "A command"); off the
    // menu, a menu another agent posted, or one whose bridge takes no
    // command through a door, words; so is a paste Telegram's app split
    // after it (as Hermes reads one), gathered with the rest of the paste
    const command = own === null || [...own].length >= SPLIT_CHARS ? null : typed(own, takes(menu, job.door, "command") ? menu.commands : [], bot?.username);
    if (command) {
      await job.publish("chat", { kind: "command", command: command.command, ...(command.args ? { args: command.args } : {}), to: [job.door.to], relayed: job.door.relayed }, "command");
      if (resubscribe) await subscribe(job, api);
      return { relayed: true, command: command.command };
    }
    // whose words they are, said (`marked`): at most WORDS_MAX_BYTES of
    // its words, links and all, QUOTE_MAX characters of a quote, a mark a
    // line and a header: within a record's text (the bridge's
    // MESSAGE_TEXT_MAX_BYTES, 32 KiB)
    const said = within(words, WORDS_MAX_BYTES);
    const mine = marked(m, said, file) ?? said;
    const relayed = edit ? edited("Telegram", mine) : mine;
    // the message of this chat it quotes, as the chat's record of it: the
    // one it replies to, or the one an edit corrects (none it never saw);
    // an edit that left its words as they were relayed says nothing new
    const quotes = edit ? m.message_id : m.reply_to_message?.message_id;
    const replyTo = Number.isInteger(quotes) ? (await job.call("quoted", { chat: m.chat.id, message: quotes })).seq : null;
    // a part of the chat's open batch, or the first of a new one, which it
    // leads (`gather`); an edit that left its words as they were relayed,
    // or will be, says nothing new
    const part = { text: relayed, message: m.message_id, words: await digestOf(mine), ...(Number.isInteger(replyTo) ? { reply_to: replyTo } : {}) };
    const { batch, lead, unchanged } = await job.call("gather", { update: update.update_id, chat: m.chat.id, part, bytes: utf8.encode(relayed).length, files: file ? 1 : 0, kind: kindOf(m, file), chars: [...words].length, ...(edit ? { edit } : {}) });
    if (unchanged) return { ignored: "an edit that changed none of its words" };
    // its file, kept here before its batch goes: one too big for Telegram
    // to hand over is asked for not at all; one that does not come is said
    // so, and nothing of its message goes
    let lost = null;
    if (file) {
      const kept = file.size !== null && file.size > FILE_MAX ? { why: "big" } : await keep(job, api, file);
      const { left } = await job.call("kept", { update: update.update_id, ...(kept.attachment ? { attachment: kept.attachment } : {}) });
      if (!kept.attachment) {
        await tell(job, api, m.chat.id, kept.why === "big" ? TOO_BIG(file.size) : NOT_TAKEN);
        lost = kept.why === "big" ? "too big" : "file not taken";
        if (!lead) return { ignored: lost };
      } else if (left) {
        // its batch went while its file came: it goes on its own
        return relay(job, m.chat.id, [{ ...part, attachment: kept.attachment }], taken.bot);
      }
    }
    if (!lead) return { gathered: batch };
    // its leader's: once the batch may go, it goes as one message
    let got = await job.call("take", { batch });
    for (let round = 1; got.wait; round += 1) {
      await job.sleep(got.wait);
      got = await job.call("take", { batch, last: round >= GATHER_ROUNDS_MAX });
    }
    // its own file lost, and nothing else came with it
    if (got.parts.length === 0) {
      await job.call("went", { batch });
      return { ignored: lost ?? "nothing came" };
    }
    const out = await relay(job, m.chat.id, got.parts, taken.bot, batch);
    // its webhook set again, once its words went (`routed`)
    if (resubscribe) await subscribe(job, api);
    return out;
  }

  // "typing…" in chat `chat` while the agent works on message `id`, still
  // paired: a look, the action, a sleep, a round; bounded by
  // TYPING_ROUNDS_MAX, and by Telegram refusing it (a shut door fetches
  // nothing). A look then the action, so an answer sent leaves at most one
  // action already on its way. Past its rounds, a message its agent never
  // started on (asleep and not woken: out of credit, say) is said so, as
  // the chat's page says it, where Finite says why; one whose turn runs
  // long just stops showing. Started by `intake`, and again by a turn's
  // start once it stopped (`started`).
  async typing({ chat, id } = {}, job) {
    if (job.via !== "job") return { rounds: 0, why: "only intake starts it" };
    const { api } = await job.call("route", {});
    for (let rounds = 0; rounds < TYPING_ROUNDS_MAX; rounds += 1) {
      const now = await job.call("owed", { id, chat });
      if (!now.typing) {
        if (now.why === "cap" && now.waiting) await tell(job, api, chat, NOT_PICKED_UP);
        return { rounds, why: now.why };
      }
      let said;
      try {
        said = await telegram(job, api, "sendChatAction", { body: { chat_id: chat, action: "typing" } });
      } catch {
        return { rounds, why: "not sent" };
      }
      if (!said.ok) return { rounds, why: "not sent" };
      await job.sleep(TYPING_EVERY_MS);
    }
    const now = await job.call("owed", { id, chat });
    if (now.waiting && (now.typing || now.why === "cap")) await tell(job, api, chat, NOT_PICKED_UP);
    return { rounds: TYPING_ROUNDS_MAX, why: "cap" };
  }

  async mirror(input, job) {
    return refusing(job, () => this.relay(input, job));
  }

  // `mirror`'s run, a refusal of Telegram's no retry mends ending it
  async relay({ record } = {}, job) {
    // its triggers' runs alone: each reply an agent posts here, and what
    // of its turns its owner hears
    if (job.via !== "channel") return { sent: 0, why: "only its triggers send" };
    // unlinked, or its door shut: the agent's words stay in the chat; and
    // only the bound agent's replies reach Telegram, never another's here
    if (!job.door) return { sent: 0, why: "not linked" };
    if (record?.channel === "work") return mirrorWork(record, job);
    if (record?.principal !== job.door.to) return { sent: 0, why: "not its bound agent's" };
    const b = record?.body;
    if (!b || typeof b.turn !== "string" || b.interim === true || (b.kind !== undefined && b.kind !== "message")) return { sent: 0, why: "not a reply" };
    const text = typeof b.text === "string" ? b.text.trim() : "";
    const files = Array.isArray(b.attachments) ? b.attachments : [];
    if (!text && !files.length) return { sent: 0, why: "nothing said" };
    const { api, paired } = await routed(job);
    if (!paired) return { sent: 0, why: "no account paired" };
    // its answer: "typing…" stops, before it goes
    await job.call("answered", { turn: b.turn });
    const message = await answers(job, b.turn, paired);
    // the messages its reply went in are its record as soon as each went,
    // so a reply to one of them in Telegram quotes it, even while the rest
    // of it is still going
    const said = async (ids) => {
      const messages = ids.filter(Number.isInteger).map((id) => ({ id }));
      if (messages.length && Number.isInteger(record.seq)) await job.call("said", { chat: paired.chat, messages, seq: record.seq });
    };
    // its words, then its files, each as Telegram shows it; those that
    // did not go are said so after them, where they are instead
    const words = text ? await say(job, api, paired, text, message) : { ids: [], unpaired: false };
    await said(words.ids);
    let sent = words.ids.length;
    let carried = 0;
    const missed = [];
    // its account unpaired, or another paired, meanwhile: nothing more goes
    const gone = () => ({ sent: sent + carried, ...(files.length ? { files: carried } : {}), why: "no longer paired" });
    if (words.unpaired) return gone();
    // bounded: FILES_OUT_MAX files, each at most two sends
    for (const a of files.slice(0, FILES_OUT_MAX)) {
      const f = outgoing(a);
      const out = f ? await sendFile(job, api, paired, f, sent + carried === 0 ? message : null) : { why: "lost" };
      if (out.why === "unpaired") return gone();
      if (out.why) missed.push(NOT_SENT(f, out.why));
      else {
        carried += 1;
        await said([out.id]);
      }
    }
    if (files.length > FILES_OUT_MAX) missed.push(MORE_FILES(files.length - FILES_OUT_MAX));
    if (missed.length) {
      if (!(await stillPaired(job, paired))) return gone();
      await send(job, api, paired.chat, missed.join("\n"));
      sent += 1;
    }
    return { sent: sent + carried, ...(files.length ? { files: carried } : {}) };
  }
}
