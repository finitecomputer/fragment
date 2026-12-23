#!/usr/bin/env python3
"""The same requests to the Rust fakes and the Blood ones, their answers side
by side.

    python3 compare.py RUST_PROGRAM BLOOD_PROGRAM ORG_KEY.pem [--show] [--only=stripe,push]

Both programs (rust/ beside this file, and devstack/programs/stand.blood)
start every fake on a free port of its own and take levers on stdin. Each
step here is sent to both; the raw bytes of an answer (its status line, its
headers in their order, its body) must be the same once what may differ is
written out: a fake's own address, a time, a key made at start and what is
signed with it. A JWT is compared by its header and claims. `--show` prints
every answer as it was compared."""
import sys

import sides
from sides import differed
from steps_accounts import *
from steps_chat import *
from steps_storage import *

only = [a.split("=")[1].split(",") for a in sys.argv if a.startswith("--only=")]
for f in (stripe, stripe_events, workos, telegram, slack, openrouter, mail, observability, upstream, oidc, push, codestorage, workers_ai):
    if only and f.__name__ not in only[0]:
        continue
    was, n = sides.steps, len(differed)
    try:
        f()
    except Exception as e:
        differed.append(f"{f.__name__} stopped: {e!r}")
        print("STOPPED", differed[-1], "line", e.__traceback__.tb_next.tb_lineno if e.__traceback__.tb_next else "")
    print(f"{f.__name__}: {sides.steps - was} steps, {len(differed) - n} differ")
for s in sides.pair:
    s.p.stdin.close()
    s.p.terminate()
print(f"{sides.steps} steps, {len(differed)} differ")
sys.exit(1 if differed else 0)
