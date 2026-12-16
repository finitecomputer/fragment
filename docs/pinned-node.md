# The pinned Node and pnpm

The JavaScript the platform needs (wrangler, the Sandbox SDK it
bundles, esbuild, which bundles the shell's and the chat's pages, and
TypeScript, whose `tsc` type-checks the shell's `*.ts`; `package.json`)
runs on one Node release, pinned in
`crates/devstack/src/node_release.rs` with the SHA-256 of each
platform's official tarball. It is installed into node_modules by one
pnpm release, pinned in `crates/devstack/src/pnpm_release.rs` with the
npm registry's integrity of each platform's standalone binary
(`@pnpm/exe.<platform>`), from `pnpm-lock.yaml`, with pnpm's settings in
`pnpm-workspace.yaml`.

`dev`, `e2e`, `deploy` and `teardown` fetch both into `target/tools/` on
first use (refusing a download whose hash differs), run the pinned pnpm's
`pnpm install --frozen-lockfile` when node_modules is missing or stale,
and start every JavaScript process on the pinned Node, first on PATH,
with its caches under `target/cache/` (Browser Rendering's Chrome
included). `check` fetches them too, runs `node --check` on the Node,
and installs node_modules when it is stale, for `tsc`
(`typescript_checks`). The build of the platform's files
(crates/templates, its `platform` feature: the cell, xtask, the e2e)
does the same from its build script, as it bundles the shell's and the
chat's pages with esbuild (crates/templates/bundle.rs): it fetches the pinned Node and pnpm and
installs node_modules when it is missing or stale, so a fresh clone
builds with no step first. It runs esbuild's native binary from
node_modules, checking its version against `package.json`'s exact pin.
The CLI builds without that feature and needs neither. A `node` or
`pnpm` on PATH is never used, and there is no other: a machine the pins
have no download for runs nothing.

pnpm keeps each package's files once in its store, which every checkout
on the machine shares (pnpm's default: `~/Library/pnpm/store` on macOS,
`~/.local/share/pnpm/store` on Linux; `PNPM_CONFIG_STORE_DIR` names
another, as CI does). Each checkout's node_modules links into it, so a
new worktree's install fetches and copies nothing the machine already
holds (FIN-924). The registry's metadata pnpm checks the lockfile
against before it installs is in its per-user cache (`~/.cache/pnpm`,
`~/Library/Caches/pnpm`), shared the same way. A package's install script runs only when
`pnpm-workspace.yaml`'s `allowBuilds` names it; a new one fails the
install until it is named there or refused. An override of a version a
package asks for is `pnpm-workspace.yaml`'s `overrides` too: pnpm
ignores npm's `overrides` in `package.json`.

To move the Node pin:

1. Pick the release from https://nodejs.org/dist/index.json: the newest
   of an LTS line that wrangler's `engines` allows.
2. Fetch `https://nodejs.org/dist/v<version>/SHASUMS256.txt` and its
   `SHASUMS256.txt.sig`, and check the signature against the releaser's
   key from nodejs/node's README (`gpg --verify SHASUMS256.txt.sig
   SHASUMS256.txt`).
3. Set `NODE_VERSION`, and each `TARBALLS` hash to its
   `node-v<version>-<platform>.tar.gz` line (darwin-arm64, darwin-x64,
   linux-arm64, linux-x64).
4. `cargo xtask check`, then `cargo xtask e2e`: the first run fetches
   the new Node and installs node_modules with it. CI's cache of
   `target/tools` keys on that file, so it fetches afresh too.

To move the pnpm pin:

1. Pick the release from https://registry.npmjs.org/pnpm: the newest of
   the `latest` line at least 14 days old.
2. For each platform (darwin-arm64, darwin-x64, linux-arm64, linux-x64),
   fetch `https://registry.npmjs.org/@pnpm%2Fexe.<platform>/<version>`,
   check its `dist.integrity` against the tarball its `dist.tarball`
   names, and its `dist.signatures` entry against the registry's key
   (https://registry.npmjs.org/-/npm/v1/keys): the signed message is
   `@pnpm/exe.<platform>@<version>:<integrity>`.
3. Set `PNPM_VERSION`, and each `TARBALLS` integrity.
4. `cargo xtask check`, then `cargo xtask e2e`, as for the Node. A new
   pnpm may rewrite `pnpm-lock.yaml`'s format: the install refuses to, so
   rewrite it on purpose with `target/tools/pnpm-<version>-<platform>/pnpm
   install --lockfile-only` and commit it with the pin.

To change a package: edit `package.json`'s exact pin, then run the pinned
pnpm's `install --lockfile-only` at the repo root with the pinned Node
first on PATH, and commit both files.
