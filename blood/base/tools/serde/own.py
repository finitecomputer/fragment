import random, sys
from tree import *
def o(*m): return ('o', [x for x in m if x])
def may(r, x): return x if r.random() < .5 else None
def num(r, *a): return ('t', str(r.choice(a)))
def st(r): return t(r.choice(WORDS))
def lst(r, f, n=4): return ('a', [f(r) for _ in range(r.randrange(n))])
def leaf(r): return o(("aB", num(r, 0, -5, 9)), may(r, ("b", r.choice([st(r), ('t', 'null')]))), ("type", num(r, "true", "false")))
def colour(r): return t(r.choice(["red", "deep-blue", "g"]))
def held(r): return r.choice([lambda: t("nothing"), lambda: o(("nothing", ('t', 'null'))), lambda: o(("one", num(r, 1, 5))), lambda: o(("many_of", o(("x_y", st(r)), may(r, ("z", lst(r, lambda r: num(r, 1, 2))))))), lambda: o(("deep", leaf(r)))])()
def step(r): return r.choice([lambda: o(("kind", t("start"))), lambda: o(("kind", t("go_on")), ("at", num(r, 3)), may(r, ("why", st(r)))), lambda: ('o', [("kind", t("whole"))] + leaf(r)[1])])()
def shut(r): return r.choice([lambda: o(("op", t("stop"))), lambda: o(("op", t("doIt")), ("theId", num(r, 8)), ("held", held(r)), may(r, ("step", step(r))))])()
def tree(r): return o(("name", st(r)), ("leaves", lst(r, leaf)), may(r, ("one", leaf(r))), may(r, ("live", num(r, "true", "false"))), may(r, ("n", num(r, 4))), may(r, ("dock", num(r, "true", "false"))), ("colour", colour(r)), may(r, ("was", num(r, "null", 7))))
def outer(r): return ('o', [("id", st(r))] + step(r)[1] + [("last", num(r, 6))])
def loose(r): return ('o', [("id", num(r, 6))] + [(r.choice(KEYS), any_value(r)) for _ in range(r.randrange(4))])
def on(r): return r.choice([lambda: ("cron", st(r)), lambda: ("files", lst(r, st)), lambda: ("woke", num(r, "true"))])()
def trigger(r): return o(on(r), ("run", st(r)), may(r, ("kinds", lst(r, colour))))
def mapped(r, f): return ('o', [(r.choice(WORDS), f(r)) for _ in range(r.randrange(4))])
def many(r): return o(("big", num(r, 5, 18446744073709551615)), ("small", num(r, -5)), ("short", num(r, 9)), ("far", num(r, 1.5, 2, "1e300", "1e-9", "0.30000000000000004")), may(r, ("colour", colour(r))),
    ("by", mapped(r, step)), ("set", lst(r, st)), ("any", any_value(r)), may(r, ("maybe", any_value(r))), may(r, ("kept", any_value(r))), ("needed", num(r, "null", "true")), ("raw", any_value(r)), ("list", lst(r, lambda r: shut(r) if r.random() < .8 else ('t', 'null'))),
    may(r, ("map", mapped(r, lambda r: lst(r, lambda r: num(r, 4))))), may(r, ("text", st(r))), may(r, ("zero", num(r, 0, 4))))
def paired(r): return r.choice([lambda: o(("kind", t("keep")), may(r, ("args", ('t', 'null')))), lambda: o(("kind", t("set")), ("args", st(r))), lambda: o(("kind", t("maybe")), may(r, ("args", num(r, 4, "null")))), lambda: o(("kind", t("open")), ("args", o(("a", num(r, 7)), may(r, ("b", num(r, "true")))))), lambda: o(("args", leaf(r)), ("kind", t("whole")))])()
def sort(r): return t(r.choice(["one", "other", "three", "else"]))
def mixed(r): return ('o', [("p", paired(r))] + [x for x in [may(r, ("s", sort(r)))] if x] + r.choice([[("t", t("A")), ("x", num(r, 3))], [("t", t("Rest"))], [("t", t("B"))]]) + [("q", lst(r, paired)), ("pair", ('a', [num(r, 5), num(r, "true")]))] + ([("or", colour(r))] if r.random() < .5 else []) + [("two", ('a', [st(r), num(r, 1)]))] + ([("un", num(r, 1))] if r.random() < .5 else []))
ALL = dict(Paired=(paired, ["kind", "args"]), Sort=(sort, KEYS), Mixed=(mixed, ["p", "s", "t", "x", "n", "q", "pair", "kind", "or", "two", "un"]), Leaf=(leaf, ["aB", "b", "type"]), Tree=(tree, ["name", "leaves", "one", "live", "n", "dock", "colour", "was"]), Held=(held, ["nothing", "one", "many_of", "deep"]), Step=(step, ["kind", "at", "why", "aB", "type"]),
  Shut=(shut, ["op", "theId", "held", "step"]), Outer=(outer, ["id", "kind", "last", "at", "aB"]), Loose=(loose, ["id"]), Trigger=(trigger, ["cron", "files", "woke", "run", "kinds"]), Many=(many, [k for k, _ in many(random.Random(3))[1]]), Value=(any_value, KEYS), Colour=(colour, KEYS))
if __name__ == "__main__":
    r = random.Random(int(sys.argv[1])); random.seed(int(sys.argv[1])); n = int(sys.argv[2])
    for name in (sys.argv[3].split(",") if len(sys.argv) > 3 else ALL):
        for l in lines(r, name, *ALL[name], n): print(l)
