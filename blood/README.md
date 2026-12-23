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
    WASM_OPT=<wasm-opt 130> python3 cell/tools/into_build.py build OUT --release

- `templates` and what uses it: first `blood run templates_build -- ..`.
- `xtask`: `--skip-tag whole`. `bridge`: `--skip-tag docker --skip-tag tools
  --skip-tag internet`, unless Docker and the internet are there.
- `e2e`: `blood check e2e/main.blood`. Its own tests need more than 16 GB to
  compile.
- Each harness says at its top what it wants. Some scripts under `tools/`, and
  comments that name `notes/…`, refer to a working folder that is not in the
  repo.

## What came of it

| Check | Result |
|---|---|
| The packages' own tests | 3,829 of 3,829 |
| Registry, 6,000 random calls; the cell's pages, 3,000 requests; the Computer's object, 1,734 steps | none differ from the Rust |
| The whole cell, 19 scenarios, 6,124 steps | a few dozen differ a run, as the Rust does beside itself: background order, random keys |
| Requests billed | every one, once |

| Module | Blood, bytes | Rust, bytes | Budget |
|---|---|---|---|
| main | 7,549,072 | 6,993,863 | 8,000,000 |
| registry | 2,090,309 | 1,927,275 | 3,000,000 |
| computer | 2,205,602 | 2,001,444 | 2,500,000 |
| admin | 1,444,889 | 1,318,795 | 2,000,000 |
| finite agent | 1,009,930 | 2,510,116 | 3,200,000 |
| cleaner | 566,086 | 617,887 | 650,000 |
| search index | 565,146 | 582,269 | 700,000 |

**Not proven.** The repo's end-to-end suite passed (4,914 checks) with a Blood
cell and the Rust CLI, and with the Rust cell and the Blood CLI, but before the
cell was made smaller; it has not run on these files. Nothing ran on
Cloudflare or against a real vendor. The crypto, TLS and passkey code has had
no audit: don't use it.

**What stands in the way of using it**

- The Registry with 1,000 calls waiting at once takes 131 MB of Wasm memory;
  Cloudflare gives 128.
- A trap (a broken assert, an index past the end) ends the whole program or
  object it is in.
- Reading JSON is slower: 97 µs for a chat page of 100 messages, where the
  Rust takes 74 (both native, on a Mac).
- The compiler is pre-alpha, and this repo's tooling is Rust (AGENTS.md).

**Known differences from the Rust.** TLS 1.3 only, and no proxies. Other words
for a wrong JSON body, `-0` read as 0, and whole numbers past 2^53 in places.
A request whose client has left runs to its end. PNGs are larger. Names in
other scripts are not mapped in URLs. Fragment apps as Wasm would need a
change to the platform, and are 2 to 50 times larger than their JavaScript.
