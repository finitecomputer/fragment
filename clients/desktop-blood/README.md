# The stranger client

A desktop client of Fragment written as a stranger would write one: it
knows the wire only from what Fragment publishes, `docs/wire/openapi.json`
and `docs/wire/README.md`, with `docs/api.md`'s prose where the schema is
silent. It reads `openapi.json` at run time and finds every route by its
`operationId`. Nothing here was learned from `cell/`, `crates/` or the
shell.

Paul asked for it on 2026-12-28, as an ongoing benchmark of whether the
wire is written down: "someone else being able to build a client isn't
the goal, it's a symptom of achieving the goal." It is written in Blood
(https://blood-lang.org) because he chose Blood for it. It is a client,
not tooling, so it is not Rust.

What it does, with a key of its own:

- **Discover**: the signer's fragments (`fragments.list`).
- **Describe**: a fragment's role, operations and channels
  (`fragments.status`, `channels.list`), and which channels the role may
  read, by the wire's own order of roles; and what live runs, typed
  (`fragments.manifestLive`), which must say the same.
- **Read**: a query's answer (`ops.read`) and a channel's records
  (`channels.read`).
- **Call**: a mutation, once per id (`ops.call`).
- **Watch**: what `__live` says around the call (`live.open`).

## The rule

When the client needs something the published description doesn't
have, that is a wire gap. Close it in `crates/proto` (type the route, its
body and its answer) and run `cargo xtask wire`. Never close it by
writing what the cell does into the client. `stranger gaps --wire
docs/wire/openapi.json` lists every gap, a line each, and exits 1 while
there is one. Its list of needs is `core/wire.blood`'s `needs()`.

## Layout

- `core/`: the package `stranger`, which runs headless. BIP-340 Schnorr
  signatures (`schnorr.blood`), NIP-98 and npubs (`nostr.blood`), the
  wire's reader (`wire.blood`), signed calls (`api.blood`), the live
  socket (`live.blood`), the five verbs (`flow.blood`) and a command
  line (`main.blood`). Its crypto is its own and unaudited, and is fit
  for test keys against a dev or e2e stack only.
- `app/`: the package `stranger.app`, the desktop window, on Blood's
  `ui` (macOS, Linux and the browser). It draws what `core` answers.

The e2e's `stranger` section (`crates/e2e/src/lanes/stranger.rs`) fetches
the pinned Blood (docs/pinned-blood.md), runs the workspace's tests,
builds the command line, runs `gaps`, signs its key in, and then makes
a todo, lists, describes, watches, calls and reads it back. A route the
wire stops describing fails it.

## Running it

Blood comes from the pin, never from PATH: after one e2e run it is
`target/tools/blood-<version>-<platform>/blood`. Blood refuses stores
inside a checkout, so give it `BLOOD_DB`, `BLOOD_PKG_CACHE` and
`BLOOD_CACHE_DIR` outside one.

```sh
blood --frozen test
blood --frozen build stranger.main -o stranger
./stranger keygen key                     # a new key, as hex, in ./key
./stranger begin --host http://127.0.0.1:<port> --key key --wire ../../docs/wire/openapi.json
# type its code at the url it prints, signed in, then:
./stranger run --host … --key key --wire … --label groceries --text milk
./stranger create --host … --key key --wire … --label notes --template doc
```

The window: `blood build stranger.app.main -o stranger-app`, then
`./stranger-app --host … --key key --wire … [--fragment NAME] [--add WORDS]
[--theme light|dark] [--size WxH]`. On Linux it needs wgpu-native v29,
a Vulkan driver and Clang 19 (Blood's `ui` README). Blood 0.0.25 takes
C headers only from the package or `/usr/include` and
`/usr/local/include`, so wgpu-native's `include/` must be in one of
those for the build (a user namespace can bind it there for the build
alone: `unshare --user --map-root-user --mount`). Any `ui.app` window
also takes `--headless-render out.png --frames N`, which draws it
offscreen at 2x with no display.
