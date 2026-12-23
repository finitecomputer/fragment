#!/usr/bin/env python3
"""How soon each binary does what its loop's ticks do: ten messages to the
door, and a door adopted, by the clock.

    python3 pace.py RUST_BIN BLOOD_BIN
"""
import sys, time

import compare


def ten(binary):
    at = []
    r = compare.Run(binary, "chat", {}, lambda d, m, p, b: at.append(time.time()) if p == "/deliver" else None)
    r.linked()
    began = time.time()
    for i in range(10):
        r.do(do="message", text=f"m{i}")
    r.until(lambda: r.state().get("delivered") == 10, "ten")
    r.stop()
    r.end()
    return [round((t - began) * 1000) for t in at]


def adopted(binary):
    def adopt(k):
        return {"link": {"phase": "off"}, "mark": 0, "adopt": {"owner": 3, "name": "paul", "newest": 2, "leftovers": []}}
    at = []
    began = time.time()
    r = compare.Run(binary, "adopted", {}, lambda d, m, p, b: at.append((m + " " + p.split("?")[0], time.time())), restore=(compare.changed(adopt), 0, False))
    r.up()
    at.append(("ready", time.time()))
    r.until(lambda: r.state().get("replies") == 0, "told it moved")
    at.append(("replies 0", time.time()))
    r.until(lambda: len([1 for w, _ in at if w == "POST /deliver"]) == 3, "three")
    r.stop()
    r.end()
    return [f"{w} {round((t - began) * 1000)}" for w, t in at]


compare.BLOOD = sys.argv[2]
compare.CASES["chat"](sys.argv[1])  # `changed` starts from its save
for _ in range(3):
    for name, b in zip(("rust ", "blood"), sys.argv[1:]):
        print(name, "ten", ten(b))
        print(name, "adopted", ", ".join(adopted(b)))
