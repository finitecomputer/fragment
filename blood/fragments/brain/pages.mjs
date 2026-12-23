// Pages made up of all that trips a markdown reader up, for side_by_side.mjs.
const PIECES = ["#", "##", "###", "######", "#######", " ", "  ", "    ", "\t", "\n", "\n", "\n\n", "\r\n", "\r", "\u2028", "```", "~~~", "````", "``", "[[", "]]", "[", "]", "|", "(", ")", "!", "*", "_", "`", "~", "-", "--", "---", "...", "a", "Word", "some words", "frost-dates", "lease.md", "home/", ".markdown", "é", "😀", "日本", "\u3000", "\ufeff", "\u0007", "\u007f", "\u0000", "title:", "tags:", "\"", "'", ",", ":", "[[frost-dates]]", "[[home/lease.md|the lease]]", "![alt](x.png)", "[a](b)"];
const LINES = ["# One", "# Two ##", "## Deep #", "### *Marked* `code`", "#", "# #", "   ## Three in", "    # code", "#no space", "```", "```js", "~~~", "text", "", "- item", "title: \"Quoted\"", "---", "[[frost-dates]] and [[a|b]]", "# [[x-y]] [z](q)", "###### Six", "\t# tab", "# a\u2028b", "# end\r"];
const VALUES = ["", "Plain", "\"Quo'ted\"", "'x'", "\"", "\"\"", " [a, 'b c' ,, \"d\"] ", "a, b", "[", "[]", "x: y", "[[l-i|nk]]", "\u3000wide\u3000", "a\rb"];
const KEYS = ["title", "summary", "description", "tags", "Title", "other", "_x-1", "9a", "ti tle"];

function frontmatter(dice) {
  const nl = dice.of(["\n", "\n", "\r\n"]);
  const lines = Array.from({ length: dice.int(6) }, () => dice.of([
    () => `${dice.of(KEYS)}:${dice.of(["", " ", "  "])}${dice.of(VALUES)}`,
    () => `${dice.of(["  ", " ", "", "\t"])}-${dice.of([" ", "  ", ""])}${dice.of(VALUES)}`,
    () => `tags:${dice.of(["", " "])}${nl}  - one${nl}  - "two"${nl} -${nl}  - `,
    () => dice.of(LINES),
  ])());
  return ["---", dice.of(["", " ", "\t ", "x"]), nl, lines.join(nl), dice.of([nl, nl, ""]), dice.of(["---", "---", "...", "--"]), dice.of(["", " ", "-"]), dice.of([nl, nl, "", "\r"])].join("");
}

/** Text a section has to be cut in, with an empty line here and there and characters of two units. */
function long(dice) {
  const word = dice.of(["ab", "a", "😀", "日", "a😀", "word "]);
  const at = dice.of([null, 0, 3995, 3999, 4000, 4001, 7995, 7998, 7999, 8000, 8001, 9000]);
  const text = word.repeat(Math.ceil((7000 + dice.int(12000)) / word.length));
  return at === null ? text : `${text.slice(0, at).toWellFormed()}${dice.of(["\n\n", "\n\n\n", "\n"])}${text.slice(at).toWellFormed()}`;
}

export function page(dice) {
  const parts = [];
  if (dice.yes(0.1)) parts.push("\ufeff");
  if (dice.yes(0.1)) parts.push("\ufeff");
  if (dice.yes(0.5)) parts.push(frontmatter(dice));
  const kinds = [
    () => Array.from({ length: dice.int(12) }, () => dice.of(LINES)).join(dice.of(["\n", "\n", "\r\n"])),
    () => Array.from({ length: dice.int(40) }, () => dice.of(PIECES)).join(""),
    () => dice.text(200),
  ];
  for (let i = dice.int(5); i >= 0; i--) parts.push(dice.of(kinds)(), dice.of(["", "\n"]));
  if (dice.yes(0.12)) parts.push(long(dice), dice.of(["", "\n# After\n\nx"]));
  if (dice.yes(0.02)) parts.push("# h\n\nx\n".repeat(505));
  return parts.join("");
}

export const PATHS = ["w/a.md", "w/b-c_d.MD", "w/deep/er/_x-.markdown", "index.md", "w/AGENTS.md", "w/_index.md", "w/agents.md", "w/myAGENTS.md", "site/x.md", "applib/y.md", ".hid/z.md", "w/.hid.md", "w/a.conflict-1.md", "w/pic.png", "fragment.json", "app.mjs", "é日/😀.md", `${"w".repeat(70)}/x.md`, `w/${"é".repeat(140)}.md`, "w\u0007x/y.md", "w/-.md", "w/.md", "/lead.md", "x.md/y"];
