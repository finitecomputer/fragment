// What Telegram delivers, and what an agent asks, for the proof: as they
// are, and as no one has sent them yet.
export const PAUL = { id: 42, is_bot: false, first_name: "Paul 😀", last_name: "Ó", username: "paul" };
export const STRANGER = { id: 77, first_name: "\u200b[Eve]\n", username: "eve" };
export const FILES = [
  { id: "f1", path: "photos/a.jpg", text: "one" }, { id: "f2", path: "photos/b.jpg", text: "two" }, { id: "f3", path: "voice/file_3.oga", text: "OggS" },
  { id: "up", path: "photos/../a", text: "x" }, { id: "deep", path: "a/b/c/d/e.txt", text: "x" }, { id: "big" },
];

export const message = (from, id, content) => ({ message_id: id, date: 1_790_000_000, from, chat: { id: from?.id ?? 42, type: "private" }, ...content });
export const delivery = (update_id, m, kind = "message") => ({ record: { seq: 1, body: { source: "telegram", payload: { update_id, [kind]: m } } } });

/** An agent's question, its choices as buttons. */
export function prompt(turn, id, dice = null) {
  const plain = { kind: "turn.prompt", turn, prompt: id, asks: "npub1paul", text: "Run it?", options: [{ id: "yes", label: "Yes" }, { id: "no", label: "No" }], expiresAt: 1_800_000_000_000 };
  if (!dice) return plain;
  return {
    ...plain,
    text: dice.of(["Run it?", dice.text(100), "long ".repeat(dice.int(1500)), 5]),
    prompt: dice.yes(0.97) ? id : 5,
    asks: dice.yes(0.95) ? plain.asks : "npub1x",
    options: dice.of([plain.options, plain.options, [...plain.options, { id: "w", words: true }], [{ id: "a", label: dice.text(150) }, { id: "b", label: "é".repeat(70) }], [{ id: "c", computer: true }], [], "x", [{ id: "a b", label: "x" }, null, { id: "ok", label: " " }]]),
    expiresAt: dice.of([plain.expiresAt, plain.expiresAt, 1, null, "x"]),
  };
}

const URLS = ["https://a.example/x", "https://a.example/\u200b\u0007 y", "", "x".repeat(2100), "https://é.example/😀", 5];

/** Text as people write it to a bot, and as no one does. */
export const telegramText = (dice) => Array.from({ length: 1 + dice.int(6) }, () => dice.of([
  "hello", "read more", "😀", "me@example.com", "openai:user@a-b.example.co", "a@b", "@x.y", "a@-b.c", "#89", "# Title", "> #tag", "- #x", "-#x", "12. #y", "1234567890. #y", "  * > 3) ##z", "```\n#code\n```", "~~~", "/usage", "\n", "\r\n", "\u2028", "[x]", "“q”", "\u202e", "https://a.example/x",
  dice.text(20), dice.text(200)])).join(dice.of(["", " ", "\n"]));

const quoteOf = (dice) => dice.of([null, { text: telegramText(dice) }, { text: " " }, { text: "é".repeat(1100) }, { text: "", rich_texts: [["Choose ", { type: "bold", text: ["a", { text: "b" }] }], { alternative_text: "🚆" }, { expression: "x^2" }, { type: "button" }, 5, null, telegramText(dice)] }, { rich_texts: "x" }]);
const userOf = (dice) => dice.of([STRANGER, PAUL, { id: 5, username: "only_name" }, { id: 6 }, { first_name: 5, last_name: dice.text(90) }, null, "x"]);
const chatOf = (dice) => dice.of([{ type: "channel", title: dice.of(["News \"x\"", "", dice.text(90)]), username: dice.of([undefined, "news"]) }, { type: "supergroup", title: "Team" }, { type: "group" }, null]);
const originOf = (dice) => dice.of([
  { type: "user", sender_user: userOf(dice) }, { type: "hidden_user", sender_user_name: dice.of(["Hid\u0000den", "", 5]) }, { type: "chat", sender_chat: chatOf(dice), author_signature: dice.of([undefined, "Al", ""]) },
  { type: "channel", chat: chatOf(dice), author_signature: dice.of([undefined, dice.text(80)]) }, { type: "x" }, {}, 5,
]);
const fileOf = (dice) => ({ file_id: dice.of(["f1", "f2", "f3", "f1", "f2", "f3", "up", "deep", "big", "none", "", "x".repeat(257), 5]), ...(dice.yes(0.7) ? { file_size: dice.of([5, 5, 5, 21 * 1024 * 1024, 20 * 1024 * 1024, null, 5.5]) } : {}) });
const placeOf = (dice) => dice.of([{ latitude: 51.5, longitude: -0.1275 }, { latitude: -1e-7, longitude: 180 }, { latitude: 91, longitude: 0 }, { latitude: "5", longitude: 0 }, { latitude: 0, longitude: 0, live_period: 60 }, null, []]);
const emojiOf = (dice) => dice.of(["😀", "👩‍👩‍👧", "", "[", " ", "x".repeat(17), 5, undefined, dice.text(6)]);

/** What a message carries. */
export function telegramMessage(dice, recent) {
  const text = telegramText(dice);
  const entities = () => Array.from({ length: dice.int(5) }, () => dice.of([
    { type: "text_link", offset: dice.int(text.length + 1), length: 1 + dice.int(9), url: dice.of(URLS) }, { type: "text_link", offset: dice.int(text.length + 1), length: 1 + dice.int(9), url: dice.of(URLS) }, { type: "bold", offset: 0, length: 2 },
    { type: "text_link", offset: dice.of([-1, 0.5, "0", 0]), length: dice.of([0, 5, 1e9]), url: "https://b.example" }, null, 5]));
  const words = () => ({ text, ...(dice.yes(0.5) ? { entities: dice.yes(0.95) ? entities() : "x" } : {}) });
  const caption = () => (dice.yes() ? { caption: text, ...(dice.yes() ? { caption_entities: entities() } : {}) } : {});
  const album = dice.yes(0.3) ? { media_group_id: dice.of(["g1", "g2", "", "é".repeat(80), 5]) } : {};
  const typed = { mime_type: dice.of([undefined, "audio/ogg", "AUDIO/MP4; codecs=x", "video/mp4", " Text/Plain ", "x".repeat(120), "audio/wav", 5]), file_name: dice.of([undefined, " a.pdf ", "é".repeat(150), "", dice.text(300), 5]) };
  const content = dice.of([
    words, words, words, words, words, words,
    () => ({ text: dice.of(["/usage", "/model opus\nnow", "/MODEL@e2e_fragment_bot x", "/model@other x", "/big-one", "/none", "/", "/usage".padEnd(4100, "x "), "x".repeat(4000), "é".repeat(4096), "123456", `/start ${"a".repeat(32)}`]) }),
    () => ({ photo: dice.of([Array.from({ length: dice.int(4) }, () => fileOf(dice)), "x", [null]]), ...caption(), ...album }),
    () => ({ photo: [fileOf(dice)], ...caption(), ...album }),
    () => ({ voice: { ...fileOf(dice), ...typed }, ...caption() }),
    () => ({ [dice.of(["document", "video", "audio"])]: { ...fileOf(dice), ...typed }, ...caption(), ...album }),
    () => ({ video_note: dice.of([{}, fileOf(dice), 0]) }),
    () => ({ sticker: dice.of([{ emoji: emojiOf(dice) }, {}, [], "x"]) }),
    () => ({ venue: dice.of([{ title: dice.of(["Café", "", 5]), address: dice.text(80), location: placeOf(dice) }, null]), location: placeOf(dice) }),
    () => ({ location: placeOf(dice) }),
    () => ({ contact: dice.of([{ first_name: "Ann", last_name: dice.of([undefined, "B"]), phone_number: dice.of(["+1 555", 5, ""]) }, {}]) }),
    () => ({ dice: dice.of([{ emoji: emojiOf(dice), value: 6 }, { value: "6" }, { value: 1.5 }]) }),
    () => ({ poll: {} }),
    () => ({}),
  ])();
  if (dice.yes(0.1)) Object.assign(content, dice.of([{ forward_origin: originOf(dice) }, { forward_from: userOf(dice) }, { forward_from_chat: chatOf(dice), forward_signature: dice.of([undefined, "Sig"]) }, { forward_sender_name: dice.of(["Hidden", "", 5]) }, { forward_date: 5 }, { forward_date: null }]));
  if (dice.yes(0.05)) content.via_bot = dice.of([{ username: "gif" }, { username: "" }, {}, "x", 0]);
  if (dice.yes(0.15)) content.reply_to_message = dice.of([{ message_id: dice.of(recent) }, { message_id: 20_001 }, {}, null]);
  if (dice.yes(0.05)) content.external_reply = dice.of([{ origin: originOf(dice) }, {}, 5]);
  if (dice.yes(0.15)) content.quote = quoteOf(dice);
  return content;
}
