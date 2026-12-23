// What the cleaner is asked, in order: `on` the disk (its name in DISKS, put
// under an id of its own once a `name`), `body` the call's, `until` its
// turn's end from now, `faults` what its bucket does wrong.
const DAY = 24 * 3_600_000;
const TURN = 60_000;

export function steps(headsOf) {
  const [g, t, l, a] = ["garbage", "tidy", "lives", "apart"].map(headsOf);
  const clean = (does, on, body, more) => ({ does, path: "clean", on: typeof on === "string" ? { disk: on } : on, until: TURN, body: { back: null, ageMsMin: 0, delete: false, charged: 100, ...body }, ...more });
  const compact = (does, on, body, more) => ({ does, path: "compact", on: typeof on === "string" ? { disk: on } : on, until: TURN, body, ...more });
  const raw = (does, path, body, more) => ({ does, path, body, ...more });
  const lives = { head: l[7], back: l[6] };
  const fault = (op, nth, how, more) => ({ faults: [{ op, nth, does: how, ...more }] });
  // names FPAC gives that no checkpoint names, in more than two pages, and
  // some that are not its own
  const junk = [...Array.from({ length: 2300 }, (_, n) => `e1/s${n + 100}`), "fs/x", "e1/x9", "e01/s7", "e1/s1x"];
  const many = { disk: "lives", name: "many", junk };
  const summed = l[7].split(" ");
  const other = (head, sum) => head.replace(/[0-9a-f]{64}/, sum);
  return [
    raw("no such route", "nothing", "{}"),
    { does: "a route by GET", path: "clean", method: "GET" },
    raw("a pass of no JSON", "clean", "{"),
    raw("a pass of nothing", "clean", ""),
    raw("a pass that names no head", "clean", '{"computer":"computer:0"}'),
    raw("a pass with a field too many", "clean", '{"computer":"x","head":"x","back":null,"ageMsMin":0,"delete":false,"untilMs":0,"more":1}'),
    raw("a pass of another shape", "clean", '{"computer":5}'),
    raw("a pass too long", "clean", JSON.stringify({ computer: "x".repeat(5000) })),
    raw("a pass that is not text", "clean", '{"computer":"\ud800"}'),
    raw("a compaction of no JSON", "compact", "[]"),
    raw("a compaction with a field too many", "compact", '{"computer":"x","head":"x","epoch":1,"untilMs":0,"charged":1}'),
    raw("a compaction of an epoch below none", "compact", '{"computer":"x","head":"x","epoch":-1,"untilMs":0}'),
    raw("a pass of no computer", "clean", { computer: "computer:zz", head: l[7], back: null, ageMsMin: 0, delete: false, untilMs: 0 }),
    raw("a pass of a computer in capitals", "clean", { computer: "computer:00000000000000000000000A", head: l[7], back: null, ageMsMin: 0, delete: false, untilMs: 0 }),
    raw("a compaction of no computer", "compact", { computer: "x", head: l[7], epoch: 9, untilMs: 0 }),
    raw("a pass over nothing", "clean", { computer: `computer:${"f".repeat(24)}`, head: l[7], back: null, ageMsMin: 0, delete: true, untilMs: 0 }),
    raw("a compaction of nothing", "compact", { computer: `computer:${"f".repeat(24)}`, head: l[7], epoch: 9, untilMs: 0 }),

    clean("a pass whose head is none", "lives", { head: "x" }),
    clean("a pass whose head breaks a line", "lives", { head: 'a"b\n\u{1f642}\u0007' }),
    clean("a pass whose back is none", "lives", { head: l[7], back: "" }),
    clean("a pass of a first life", "lives", { head: "1 - - - clean" }),
    clean("a pass from a head with no checkpoint", "lives", { head: "9 - - -" }),
    clean("a pass whose back has no checkpoint", "lives", { head: l[7], back: "1 - - -" }),
    clean("planned", "lives", lives),
    clean("planned, falling back far", "lives", { head: l[7], back: l[2] }),
    clean("planned, falling back nowhere", "lives", { head: l[7] }),
    clean("planned from an older head", "lives", { head: l[4], back: l[3] }),
    clean("planned, charged to its third life", "lives", { ...lives, charged: 3 }),
    clean("planned, none charged", "lives", { ...lives, charged: 0 }),
    clean("planned, every object too young", "lives", { ...lives, ageMsMin: DAY }),
    clean("planned, its age below none", "lives", { ...lives, ageMsMin: -5 }),
    clean("a checkpoint not listed", "lives", { head: other(l[7], summed[3]).replace("8 8 1", "8 8 2") }),
    clean("a checkpoint not its head's sum", "lives", { head: other(l[7], "ab".repeat(32)) }),
    clean("its first page the last", "lives", lives, fault("list", 0, "halved")),
    clean("a listing refused", "lives", lives, fault("list", 0, "throws")),
    clean("a listing empty with more after it", "lives", lives, fault("list", 0, "empty")),
    clean("a checkpoint gone at its head", "lives", lives, fault("head", 1, "none")),
    clean("a checkpoint gone at its read", "lives", lives, fault("get", 2, "none")),
    clean("a checkpoint refused at its head", "lives", lives, fault("head", 0, "throws")),
    clean("a checkpoint refused at its read", "lives", lives, fault("get", 0, "throws")),
    clean("its own checkpoint changed", "lives", lives, fault("get", 2, "flipped")),
    clean("an older checkpoint changed", "lives", { head: l[7] }, fault("get", 0, "flipped")),
    clean("an older checkpoint short", "lives", { head: l[7] }, fault("get", 0, "short")),
    clean("an older checkpoint of no sum", "lives", { head: l[7] }, fault("get", 0, "unsummed")),
    clean("asked to delete by a cell that charges none", "lives", { ...lives, delete: true, charged: undefined }),
    clean("asked to delete at its turn's end", "lives", { ...lives, delete: true }, { until: 14_000 }),
    clean("asked to delete, its turn ending as it lists", "lives", { ...lives, delete: true }, fault("list", 0, undefined, { skew: 50_000 })),
    clean("asked to delete, all too young", "lives", { ...lives, delete: true, ageMsMin: DAY }),
    clean("a delete refused", "lives", { ...lives, delete: true }, fault("delete", 0, "throws")),
    clean("deleted", "lives", { ...lives, delete: true }),
    clean("deleted again", "lives", { ...lives, delete: true }),
    clean("a listing with no end", "garbage", { head: g[1] }, { faults: [{ op: "list", does: "endless" }] }),
    clean("an older checkpoint put with no sum", { disk: "lives", name: "unsummed", unsummed: ["e7/c1"] }, { head: l[7] }),
    clean("an older checkpoint filed as another", { disk: "lives", name: "flipped", flipped: ["e7/c1"] }, { head: l[7] }),
    clean("many planned", many, lives),
    ...[1, 2, 3, 4].map((n) => clean(`many deleted, pass ${n}`, many, { ...lives, delete: true })),

    compact("a compaction from a head not clean", "garbage", { head: g[1].replace(" clean", ""), epoch: 3 }),
    compact("a compaction of its own epoch", "garbage", { head: g[1], epoch: 2 }),
    compact("a compaction whose head breaks a line", "garbage", { head: 'a"b\n\u{1f642}\u0007', epoch: 3 }),
    compact("nothing worth moving", "tidy", { head: t[0], epoch: 2 }),
    compact("a compaction whose head's sum is another", "garbage", { head: other(g[1], "ab".repeat(32)), epoch: 3 }),
    compact("a compaction past its pages", "garbage", { head: g[1], epoch: 3 }, { faults: [{ op: "list", does: "endless" }] }),
    ...[0, 1, 2, 3].flatMap((n) => ["none", "throws", "flipped", "short"].map((how) => compact(`a compaction, its read ${n} ${how}`, "garbage", { head: g[1], epoch: 3 }, fault("get", n, how)))),
    compact("a compaction, its turn ended before its puts", "garbage", { head: g[1], epoch: 3 }, fault("list", 0, undefined, { skew: 70_000 })),
    compact("a compaction, its first put refused", "garbage", { head: g[1], epoch: 3 }, fault("put", 0, "throws")),
    compact("a compaction, its first put there already", "garbage", { head: g[1], epoch: 3 }, fault("put", 0, "none")),
    compact("a compaction, its turn ended before its head", "garbage", { head: g[1], epoch: 4 }, fault("put", 0, undefined, { skew: 70_000 })),
    compact("compacted", "garbage", { head: g[1], epoch: 5 }),
    compact("compacted, its names there already", "garbage", { head: g[1], epoch: 5 }),
    compact("a compaction of a disk with no checkpoint", "garbage", { head: "2 - - - clean", epoch: 3 }),
    // the reads after its puts: its new checkpoint's, a page's, an extent's
    ...[28, 29, 31].flatMap((nth, n) => ["none", "flipped", "short"].map((how, m) => compact(`a compaction, its check's read ${nth} ${how}`, "garbage", { head: g[1], epoch: 6 + 3 * n + m }, fault("get", nth, how)))),
    compact("a compaction of many lives", { disk: "lives", name: "pages" }, { head: l[7], epoch: 9 }),
    compact("compacted over many pages", "apart", { head: a[1], epoch: 3 }),
    clean("cleaned after a compaction", "garbage", { head: g[1], back: g[0], delete: true, charged: 99 }),
  ];
}
