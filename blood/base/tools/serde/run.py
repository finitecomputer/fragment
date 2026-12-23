#!/usr/bin/env python3
"""Holds `shape.Serde` (base/shape.blood) to serde itself.

  run.py WORK [SEED] [CASES]

WORK    a folder of your own, kept between runs (serde's program takes some
        minutes to build the first time). Give its whole path
SEED    of the random texts (1)
CASES   how many texts a type (100)

Two programs, one of Rust with the repo's own crates/proto and crates/core and
serde_json, one of Blood with blood/proto and blood/core, read the same texts
as the same types: of every type of the two crates that others can name, and
of this folder's own (types.blood.in, main.rs.in), which have what no wire
type has yet. A text is right for its type, or broken in one of the ways of
tree.py: another kind of value, a member twice, missing or not known, a number
at a bound, a text cut off, bytes that are no UTF-8, 127 levels. Each reads it
from a text, from bytes and from a `Value`, writes what it read, and says it
or why not. The run fails when one reads what the other refuses, or writes
other bytes; where only the words differ it shows them.

WORK/rust/target/release/oracle and WORK/blood/both.exe take the cases on
their standard input, a line each: `TYPE HOW HEX`, HOW being s, b or j.
rows.py makes the table of base/shape_serde_tests.blood of such cases.
"""
import os, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
BLOOD = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
REPO = os.path.dirname(BLOOD)
PACKAGES = ["base", "proto", "core", "crypto", "secp", "bech32", "nip98", "os", "formats", "fpac-format", "fpac-remote", "fpac-store", "sqlite", "time"]


def ran(cmd, **how):
    done = subprocess.run(cmd, **how)
    if done.returncode:
        sys.exit("run.py: %s ended with %d" % (" ".join(cmd[:4]), done.returncode))
    return done


def given(name, to):
    with open(os.path.join(HERE, name)) as f:
        text = f.read().replace("@REPO@", REPO)
    os.makedirs(os.path.dirname(to), exist_ok=True)
    with open(to, "w") as f:
        f.write(text)


def wired(env, rust, blood):
    """The lists of both crates' types, one for each program."""
    ran([sys.executable, os.path.join(HERE, "model.py"), "wire", "proto,core", rust, blood], env=env)
    for path in (rust, blood):  # EndedIn is private in the Rust
        with open(path) as f:
            lines = [l for l in f if "saves::EndedIn" not in l and "saves.EndedIn" not in l]
        with open(path, "w") as f:
            f.writelines(lines)


def built(work, env):
    rust, blood = os.path.join(work, "rust"), os.path.join(work, "blood")
    given("Cargo.toml.in", os.path.join(rust, "Cargo.toml"))
    # the repo's own versions, whatever crates.io says of them since
    shutil.copyfile(os.path.join(REPO, "Cargo.lock"), os.path.join(rust, "Cargo.lock"))
    given("main.rs.in", os.path.join(rust, "src", "main.rs"))
    for name in ("main", "types", "package"):
        given(name + ".blood.in", os.path.join(blood, "both", name + ".blood"))
    wired(env, os.path.join(rust, "src", "wire.rs"), os.path.join(blood, "both", "wired.blood"))
    ran(["cargo", "build", "--release", "--quiet"], cwd=rust, env={**env, "CARGO_TARGET_DIR": os.path.join(rust, "target")})
    for package in PACKAGES:
        shutil.rmtree(os.path.join(blood, package), ignore_errors=True)
        shutil.copytree(os.path.join(BLOOD, package), os.path.join(blood, package))
    with open(os.path.join(blood, "workspace.blood"), "w") as f:
        f.write('Workspace {\n    members: [%s]\n    toolchain: "0.0.19"\n}\n' % ", ".join('"%s"' % p for p in PACKAGES + ["both"]))
    ran(["blood", "build", "both.main", "-o", os.path.join(blood, "both.exe")], cwd=blood)
    return os.path.join(rust, "target", "release", "oracle"), os.path.join(blood, "both.exe")


def main(argv):
    if not argv or not os.path.isabs(argv[0]):
        sys.exit(__doc__)
    work, seed, cases = argv[0], argv[1] if len(argv) > 1 else "1", argv[2] if len(argv) > 2 else "100"
    env = {**os.environ, "W": REPO, "S": work}
    programs, worse = built(work, env), False
    asked = [("proto", ["model.py", "cases", "proto", seed, cases]), ("core", ["model.py", "cases", "core", seed, cases]),
             ("own", ["own.py", seed, str(int(cases) * 15)])]
    for name, cmd in asked:
        text = os.path.join(work, "%s-%s.txt" % (name, seed))
        with open(text, "w") as f:
            ran([sys.executable, os.path.join(HERE, cmd[0])] + cmd[1:], env=env, stdout=f)
        print("== " + name, flush=True)
        worse |= subprocess.run([sys.executable, os.path.join(HERE, "differ.py"), text, *programs, "6"]).returncode != 0
    sys.exit(1 if worse else 0)


main(sys.argv[1:])
