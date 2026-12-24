# Fragment's Rust, rewritten in Blood

An experiment, finished on 2026-12-23, and not meant to be merged as it is.
Every Rust crate of this repo, and the fragments' own apps, in
[Blood](https://github.com/anomalyco/blood) 0.0.19, a pre-alpha compiler. The
Rust is unchanged. It was the oracle: each part was held beside the Rust of
d2c2953e5, the commit this branch starts from.

It is about 585,000 lines of Blood beside 446,000 of Rust. Part of that is
what Rust takes from crates: TLS, SQLite's binding, image and archive formats,
regular expressions, time zones.

## What is where

A package here has the name of its crate: `core`, `proto`, `nip98`, `cli`,
`xtask`, `fakes`, `devstack`, `e2e`, `templates`, `box`, `identity-door`,
`bridge`, `hermes-boot`, `simplex-door` and so on. Those with no crate of the
same name:

- `cell` is the cell's code. `cell_main`, `cell_admin`, `cell_registry`,
  `cell_computer`, `cell_search_index`, `cell_finite_agent` and `cell_cleaner`
  are its seven Wasm modules, each only a list of exports.
- `worker`: what the `worker` crate gives the Rust cell.
- `bench-cell`: the comparison of a whole build with the Rust's (`verify.mjs`),
  and what each module takes beside it (`score.mjs`).
- `app` and `fragments`: a fragment's own code as Wasm, and eleven of the
  repo's apps written that way.
- `base`, `native`, `os`, `crypto`, `secp`, `bech32`, `tls`, `sqlite`,
  `formats`, `time`: the libraries.
- `*/side*`, `*/test`, `cell_sides`, `cell_health`, `xcheck`: the harnesses
  that run Blood and Rust beside each other and compare every answer.

## Checking and building

It needs Blood 0.0.19, and clang and lld 20 (`BLOOD_CC`, `BLOOD_WASM_LD`).

    cd blood
    python3 workspace.py core && blood test core

    python3 workspace.py cell_main cell_admin cell_registry cell_computer \
      cell_search_index cell_finite_agent cell_cleaner
    WASM_OPT=<wasm-opt 130> ESBUILD=<esbuild 0.28> python3 cell/tools/into_build.py build OUT --release

- `templates` and what uses it: first `blood run templates_build -- ..`.
- `xtask`: `--skip-tag whole`. `bridge`: `--skip-tag docker --skip-tag tools
  --skip-tag internet`, unless Docker and the internet are there.
- `BLOOD_TEST_TIMEOUT_MS=400000` for `bridge`, whose tests first compile the
  programs they run.
- `e2e`: `blood check e2e/main.blood`. Its own tests need more than 16 GB to
  compile.
- Each harness says at its top what it wants. Some scripts under `tools/`, and
  comments that name `notes/…`, refer to a working folder that is not in the
  repo.

## What came of it

| Check | Result |
|---|---|
| The packages' own tests, without Docker's and the end-to-end suite's | 3,750 of 3,751. The one is `xtask`'s: the lockfiles of the harnesses here are not in its audit list |
| Registry, 6,000 random calls; the cell's pages, 3,000 requests; the Computer's object, 1,734 steps | none differ from the Rust |
| The whole cell, 20 scenarios, 6,238 steps | a few dozen differ a run, as the Rust does beside itself: background order, random keys |
| All of `bench-cell/verify.mjs`, 28,042 steps | nothing that the Rust does not do beside itself |
| Requests billed | every one, once |

The seven modules beside the Rust's release, on 2026-12-24. The Rust's is 1:
less is smaller or faster. Time (at the caller) and CPU are the mean of the
module's jobs in workerd on Linux (`bench-cell/score.mjs`, 15 rounds); a cold
start is a new isolate's first answer.

| Module | Blood, bytes | Rust, bytes | Budget | Size | Time | CPU | Cold start |
|---|---|---|---|---|---|---|---|
| main | 6,467,125 | 6,993,863 | 8,000,000 | 0.92 | 0.75 | 0.74 | 0.76 |
| registry | 1,798,891 | 1,927,275 | 3,000,000 | 0.93 | 0.89 | 0.89 | 0.67 |
| computer | 1,860,203 | 2,001,444 | 2,500,000 | 0.93 | 0.89 | 0.90 | 0.75 |
| admin | 1,222,437 | 1,318,795 | 2,000,000 | 0.93 | 0.82 | 0.79 | 0.74 |
| finite agent | 852,113 | 2,510,116 | 3,200,000 | 0.34 | 0.80 | 0.82 | 0.40 |
| cleaner | 461,342 | 617,887 | 650,000 | 0.75 | 0.64 | 0.64 | 1.02 |
| search index | 480,839 | 582,269 | 700,000 | 0.83 | 0.92 | 0.93 | 0.98 |

None of the 58 jobs took over 1.05 of the Rust's CPU. Read a single job with
care: the Rust beside itself had 11 of them over 1.05, up to 1.27, while each
module's mean stayed within 0.02. A job is slower for certain when its instructions, system
calls or page faults are up as well.

Part of this is no longer Blood's own: C stands in the place of its allocator
and of the functions that grow strings and vectors, and LLVM compiles each
module as one program (`worker/README.md`, "What is not Blood's own").

**Not proven.** The repo's end-to-end suite passed (4,914 checks) with a Blood
cell and the Rust CLI, and with the Rust cell and the Blood CLI, but before the
cell was made smaller and faster; it has not run on these files. Nothing ran on
Cloudflare or against a real vendor. The crypto, TLS and passkey code has had
no audit: don't use it.

**What stands in the way of using it**

- main holds about 40 KB of Wasm memory for each fragment made, the Rust 3 KB:
  9.8 MB beside 2.7 after 100 of them. It has not been looked into. The process
  as a whole takes less than the Rust's (526 MB beside 700), and so does a
  Registry with 1,000 calls waiting (2.5 MB beside 6.8).
- A trap (a broken assert, an index past the end) ends the whole program or
  object it is in.
- JSON takes 1.07 of serde_json's time over 35 texts, and a long list of long
  numbers 3.1.
- A new version of Blood needs `worker/runtime.py`, `lto.py` and `waits.py`
  looked at again: they change what its compiler makes, and stop when it is not
  what they know.
- The compiler is pre-alpha, and this repo's tooling is Rust (AGENTS.md).

**Known differences from the Rust.** TLS 1.3 only, and no proxies. Other words
for a wrong JSON body, `-0` read as 0, and whole numbers past 2^53 in places.
An object whose only key is serde_json's own mark for raw text
(`$serde_json::private::RawValue`) is read as any other. A request whose client
has left runs to its end. PNGs are larger. Names in
other scripts are not mapped in URLs. Fragment apps as Wasm would need a
change to the platform, and are 2 to 50 times larger than their JavaScript.
