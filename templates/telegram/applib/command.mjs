// An agent's menu in a chat app: the commands its runtime takes (its
// `commands` record on `work`: docs/chat-records.md), as a door reads them,
// and a command its owner types there (`/usage`, `/model opus`). A line
// that starts with `/` and names a command on the menu is that command;
// anything else is words, as it would be typed in the chat. Telegram's is
// the first door to read them; another links to this file, as Telegram's
// question module links to SimpleX's.
//
// Which commands the agent takes, and from whom, is its bridge's: a door
// sends only its owner's, and the bridge passes over any its runtime does
// not take.

// A command's name, as the bridge reads one (images/bridge records.rs
// `valid_command`).
const NAME = /^[a-z0-9_-]{1,32}$/;
// The most of a menu a door keeps, and of a command's description.
const MENU_MAX = 100;
const DESCRIPTION_MAX = 256;

// `body`'s menu, posted by `poster`: each command's `{name, description}`,
// at most MENU_MAX, or null when it is no menu of that poster's.
export function menuOf(body, poster) {
  if (body?.kind !== "commands" || typeof body.agent !== "string" || body.agent !== poster || !Array.isArray(body.commands)) return null;
  const menu = [];
  for (const c of body.commands.slice(0, MENU_MAX)) {
    if (typeof c?.name !== "string" || !NAME.test(c.name) || menu.some((m) => m.name === c.name)) continue;
    const description = typeof c.description === "string" ? [...c.description.replace(/\s+/g, " ").trim()].slice(0, DESCRIPTION_MAX).join("") : "";
    menu.push({ name: c.name, description });
  }
  return menu;
}

// `text` as a command of `menu` (its names), typed as a chat app types one:
// `/name`, then its words after a space or a line; `/name@bot` only for
// this bot (`bot`, its username). `{command, args}`, or null for words.
export function typed(text, menu, bot) {
  if (typeof text !== "string" || !Array.isArray(menu)) return null;
  const m = /^\/([A-Za-z0-9_-]{1,32})(?:@([A-Za-z0-9_]{1,64}))?(?=\s|$)\s*([\s\S]*)$/.exec(text.trim());
  if (!m) return null;
  if (m[2] !== undefined && (typeof bot !== "string" || m[2].toLowerCase() !== bot.toLowerCase())) return null;
  const command = m[1].toLowerCase();
  if (!menu.some((c) => c?.name === command)) return null;
  return { command, args: m[3].trim() };
}

// What of its owner's `body`'s agent takes through a door besides their
// words (its menu's `relays`, as its bridge says: `stop`, `command`,
// `prompt_response`), or none: a bridge before it says nothing, and a
// door sends it none of them (docs/chat-records.md, "commands").
export function relaysOf(body) {
  if (!Array.isArray(body?.relays)) return [];
  return [...new Set(body.relays.filter((k) => typeof k === "string" && NAME_KIND.test(k)))].slice(0, 8);
}
const NAME_KIND = /^[a-z_.]{1,32}$/;
