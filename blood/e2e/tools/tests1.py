#!/usr/bin/env python3
"""tests1.py [few | every-lane] [FILE_tests.blood…] [MORE…]: the unit tests of the harness and of the hosted code (the 54 of the Rust, and 4 of this port's own), by their files, from blood/.

NOT ON ALEX'S MAC (Alex, 2026-12-23): with `few`, on Boat, by blood-boat.

`few`: those that do not reach every lane, 1 to 2 minutes; `every-lane`: the seven that do, whose build is the whole
program (15 to 20 GB, more than an 8 GB sandbox has). Else all, MORE to `blood test`.
A FILE (hosted/tests_tests.blood) names those of that file alone: in 8 GB run them so, and hosted/tests_tests.blood's one by one (-k).
Three want a Chrome, as the Rust's do: name one with CHROME_BIN where none is installed.

Nothing they do leaves this machine: fakes on loopback, scratch folders, a local Chrome."""
import os, re, sys
files = ["e2e/api_tests.blood", "e2e/browser_tests.blood", "e2e/main_tests.blood", "e2e/needs_tests.blood",
         "e2e/hosted/scenario_tests.blood", "e2e/hosted/tests_tests.blood", "e2e/lanes/mod_tests.blood",
         "e2e/suite_cli_tests.blood", "e2e/supervise_tests.blood"]
EVERY_LANE = ["a local node runs only the containers its sections use", "a hosted run takes an upgrade from", "the plan follows what each section needs",
              "the plan names the preview and each skip", "every section is in exactly one shard", "a shard runs its own sections alone",
              "the triggers shard holds the sections from the cron deploy"]
more = sys.argv[1:]
which = more.pop(0) if more[:1] in (["few"], ["every-lane"]) else ""
asked = ["e2e/" + a for a in more if a.endswith("_tests.blood")]
more = [a for a in more if not a.endswith("_tests.blood")]
if any(a not in files for a in asked): sys.exit(f"not a file of these tests: {asked}")
names = [n for f in files for n in re.findall(r'(?m)^ *test "(.*)" \{$', open(f).read())]
gone = [n for n in EVERY_LANE if n not in names]
if not names or gone: sys.exit(f"no such tests: {gone or 'any'}: run it from blood/, and mend this list")
if which == "every-lane": names = EVERY_LANE
elif which == "few": names = [n for n in names if n not in EVERY_LANE]
if asked: names = [n for n in names if any(f'test "{n}" {{' in open(f).read() for f in asked)]
print(len(names), "tests named", flush=True)
os.execvp("blood", ["blood", "test", "e2e"] + [w for n in names for w in ("-k", n)] + more)
