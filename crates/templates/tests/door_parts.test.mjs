// The connectors' shared reply modules: a long reply goes whole, in
// marked parts cut where a reader would (applib/parts.mjs, Slack's and
// Telegram's), and a turn's id is the one the bridge gives the turn a
// relayed message starts (applib/turn-status.mjs, every door's).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { parts, prose } from "../../../templates/slack/applib/parts.mjs";
import { continuations, turnOf } from "../../../templates/slack/applib/turn-status.mjs";

const unmarked = (said) => said.map((p) => p.replace(/\n\n\(\d+\/\d+\)$/, ""));

test("a reply within a message's length goes as it is, unmarked", () => {
  for (const text of ["", "hi", "x".repeat(4096)]) assert.deepEqual(parts(text, 4096), [text]);
});

test("a long reply goes whole, cut at its paragraphs, then its lines, then its words, each part marked within the length", () => {
  const paragraphs = Array.from({ length: 9 }, (_, i) => `${i}: ${"tok ".repeat(300).trim()}`);
  const text = paragraphs.join("\n\n");
  const said = parts(text, 4096);
  assert.ok(said.length > 1 && said.every((p, i) => p.length <= 4096 && p.endsWith(`\n\n(${i + 1}/${said.length})`)), said.map((p) => p.length).join());
  assert.equal(unmarked(said).join("\n\n"), text, "nothing cut, nothing added but the marks");
  // one paragraph of lines: cut at a line's end
  const lines = Array.from({ length: 400 }, (_, i) => `line ${i} of the log`).join("\n");
  const byLine = unmarked(parts(lines, 4096));
  assert.equal(byLine.join("\n"), lines);
  assert.ok(byLine.every((p) => /^line \d+ of the log$/m.test(p.split("\n")[0]) && p.endsWith("of the log")));
  // one line of words: cut at a space, never mid-word
  const words = Array.from({ length: 2000 }, (_, i) => `w${i}`).join(" ");
  const byWord = unmarked(parts(words, 4096));
  assert.equal(byWord.join(" "), words);
});

test("a run with no place to cut is cut at the length, never mid-character", () => {
  const run = "\u{1f600}".repeat(5000);
  const said = parts(run, 4096);
  assert.ok(said.every((p) => p.length <= 4096 && !/[\ud800-\udbff](?![\udc00-\udfff])/.test(p)), "no surrogate left alone");
  assert.equal(unmarked(said).join(""), run);
});

test("a code block cut in two is closed at its part's end and opened again, its language kept, at the next one's start", () => {
  const code = Array.from({ length: 300 }, (_, i) => `let x${i} = ${i}; // step`).join("\n");
  const text = `Here it is:\n\n\`\`\`js\n${code}\n\`\`\`\n\nThat's all.`;
  const said = unmarked(parts(text, 4096));
  assert.ok(said.length > 1);
  assert.ok(said[0].startsWith("Here it is:\n\n```js\n") && said[0].endsWith("\n```"));
  for (const p of said.slice(1, -1)) assert.ok(p.startsWith("```js\n") && p.endsWith("\n```"), p.slice(0, 40));
  assert.ok(said.at(-1).startsWith("```js\n") && said.at(-1).endsWith("```\n\nThat's all."));
  // every part's fences pair up, and the code is all there, in order
  for (const p of said) assert.equal((p.match(/^```/gm) ?? []).length % 2, 0, p.slice(0, 40));
  const lines = said.join("\n").split("\n").filter((l) => l.startsWith("let "));
  assert.deepEqual(lines, code.split("\n"));
});

test("a code block's info string too long for a language is left out whole where it opens again, never cut mid-character", () => {
  const code = Array.from({ length: 300 }, (_, i) => `let x${i} = ${i}; // step`).join("\n");
  const said = unmarked(parts(`\`\`\`${"a".repeat(31)}\u{1F600}\n${code}\n\`\`\``, 4096));
  assert.ok(said.length > 1);
  assert.ok(said.every((p) => p.isWellFormed()), "no lone surrogate");
  for (const p of said.slice(1)) assert.ok(p.startsWith("```\nlet "), p.slice(0, 40));
});

test("a part's length is a messenger's, at least 1024: any less is refused", () => {
  for (const max of [0, 100, 1023, Number.NaN, undefined]) assert.throws(() => parts("x".repeat(5000), max), /at least 1024/);
});

test("prose maps a reply's lines outside its code blocks alone, its fences its own", () => {
  const text = "# a\n```\n# b\n```\n# c\n~~~~\n# d\n~~~\n# e\n~~~~\n# f";
  assert.equal(prose(text, (l) => l.toUpperCase()), "# A\n```\n# b\n```\n# C\n~~~~\n# d\n~~~\n# e\n~~~~\n# F", "a shorter fence closes none");
});

test("a turn's id is its agent's, of the record that started it, and a restart's cut continues it", async () => {
  const sha = (s) => createHash("sha256").update(s).digest("hex").slice(0, 24);
  assert.equal(await turnOf("juniper--k3x9", "telegram--k3x9", 7), sha("juniper--k3x9|telegram--k3x9/chat/7"));
  assert.deepEqual(await continuations("abc"), [sha("continue\0abc")]);
});
