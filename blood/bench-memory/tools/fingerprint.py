"""Writes grade_impl.blood: the hash of the grader's and the state checks' sources.

The Rust compiles its four files in (`include_str!`) and hashes them when it runs.
A Blood program cannot read its own source, so the hash is written down here; run
this after a change to them (`python3 bench-memory/tools/fingerprint.py`).
`grader_impl_is_the_sources` fails while it is stale.
"""
import hashlib
import pathlib

here = pathlib.Path(__file__).resolve().parent.parent
names = sorted(
    p.name
    for kind in ("grade", "fixture", "main", "client")
    for p in here.glob(kind + "*.blood")
    if not p.name.endswith("_tests.blood") and p.name != "grade_impl.blood"
)
h = hashlib.sha256()
for name in names:
    h.update(name.encode() + b"\0" + (here / name).read_bytes() + b"\0")
(here / "grade_impl.blood").write_text(
    "/// Written by tools/fingerprint.py, which says of what.\n"
    "namespace fragment.bench_memory.grade\n\n"
    f'priv const GRADER_IMPL: str = "{h.hexdigest()}"\n'
)
