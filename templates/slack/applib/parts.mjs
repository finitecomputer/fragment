// A reply too long for one message, in the parts a messenger carries,
// never cut short: each at most `max` UTF-16 units (a messenger's
// "characters"), mark included, cut where a reader would (a blank line,
// else a line's end, else a space, else mid-word, never mid-character). A
// code block cut in two is closed at its part's end and opened again at
// the next one's start, and each part is marked (`(1/3)`) when there are
// several. A reply is bounded by its record (docs/chat-records.md: at most
// 56 KiB), so its parts are too. Shared by every connector that sends a
// reply's words, one file (templates/telegram's is a link to
// templates/slack's), with the one reader of its code blocks (`prose`).

// Each part's room for its mark ("\n\n(12/15)"), and for a code block's
// fence opened again at its start and closed at its end.
const MARK_ROOM = 16;
const CARRY_MAX = 64;
// A fence (CommonMark's: three or more backticks or tildes, its info
// string after); one longer than this is no fence here.
const FENCE = /^ {0,3}(`{3,16}|~{3,16})([^`\n]*)$/;

export function parts(text, max) {
  if (!(max >= 1024)) throw new Error("a part holds at least 1024 characters");
  if (text.length <= max) return [text];
  const room = max - MARK_ROOM - 2 * CARRY_MAX;
  const out = [];
  let open = null;
  // bounded: each part takes at least half its room of `text`, or the rest
  for (let at = 0; at < text.length; ) {
    const end = at + room >= text.length ? text.length : cut(text, at, at + room);
    const piece = text.slice(at, end).trimEnd();
    const head = open ? `${open.again}\n` : "";
    open = fenced(open, piece);
    const part = `${head}${piece}${open ? `\n${open.marker}` : ""}`;
    if (part.trim()) out.push(part);
    at = end;
  }
  return out.length > 1 ? out.map((p, i) => `${p}\n\n(${i + 1}/${out.length})`) : out;
}

// where a part ending by `end` is cut: after the last blank line, line end
// or space in its second half, else at `end`
function cut(text, at, end) {
  const half = at + Math.floor((end - at) / 2);
  for (const mark of ["\n\n", "\n", " "]) {
    const i = text.lastIndexOf(mark, end - mark.length);
    if (i >= half) return i + mark.length;
  }
  const c = text.charCodeAt(end - 1);
  return c >= 0xd800 && c <= 0xdbff ? end - 1 : end;
}

// the code block open after `piece`'s lines, given the one open before:
// its fence, and the line that opens it again (its info string's first
// word, so a language still colours it; one past 32 units is no
// language, and is left out whole rather than cut)
function fenced(open, piece) {
  for (const line of piece.split("\n")) {
    const m = FENCE.exec(line);
    if (!m) continue;
    const word = m[2].trim().split(/\s/)[0];
    if (!open) open = { marker: m[1], again: `${m[1]}${word.length <= 32 ? word : ""}` };
    else if (m[1][0] === open.marker[0] && m[1].length >= open.marker.length && !m[2].trim()) open = null;
  }
  return open;
}

/// `text` with each line outside its code blocks mapped by `fn`: a reply's
/// prose, as a messenger renders its Markdown (a code block's lines, and
/// its fences, are its own).
export function prose(text, fn) {
  let open = null;
  return text
    .split("\n")
    .map((line) => {
      const was = open;
      open = fenced(open, line);
      return was || open ? line : fn(line);
    })
    .join("\n");
}
