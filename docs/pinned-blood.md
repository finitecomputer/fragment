# The pinned Blood

The stranger client (`clients/desktop-blood`) is written in Blood
(https://blood-lang.org), which Paul chose for it on 2026-12-28. It is a
client, not tooling. Its compiler is one Blood release, pinned in
`crates/devstack/src/blood_release.rs` with the SHA-256 of each
platform's release tarball (linux-arm64, linux-x86_64, macos-arm64; the
release has no other). The workspace names the same release
(`clients/desktop-blood/workspace.blood`, `toolchain`), and its packages
are pinned by `clients/desktop-blood/package.lock`.

The e2e's `stranger` section fetches it into `target/tools/` on first
use, refusing a download whose hash differs, an entry that leaves its
directory, or one that is neither a file nor a directory. It runs only
that binary: a `blood` on PATH is never used, and Blood is told not to
fetch a toolchain of its own (`BLOOD_TOOLCHAIN_AUTO=0`). Blood refuses
stores inside a checkout, so its package cache, object cache and
database live in `$XDG_CACHE_HOME/fragment-blood` (`~/.cache` when that
is unset or inside the checkout), the database one per checkout
(`crates/devstack/src/blood.rs`, `Blood::command`).

To move the pin:

1. Pick the release from https://github.com/anomalyco/blood/releases.
2. Fetch its `SHA256SUMS.txt`. The release is not signed, so compare
   the sums with those its release notes or tag name, if any.
3. Set `BLOOD_VERSION`, and each `TARBALLS` hash to its
   `blood-<version>-<platform>.tar.gz` line.
4. Set `toolchain` in `clients/desktop-blood/workspace.blood`, then run
   `blood pkg lock` there with the new binary (its stores outside the
   checkout, as above) and commit `package.lock`.
5. `cargo xtask e2e --only stranger`.

CI keeps Blood in a cache of its own (`.github/workflows/ci.yml`,
`e2e-shard`), keyed on this pin and `package.lock`: the compiler in
`target/tools` and its packages in `~/.cache/fragment-blood/pkgs`. Every
shard restores it, and a hit fetches nothing, neither the compiler nor a
package; the `stranger` section's log says what it fetched. A new pin or
lock is a new key, fetched once from GitHub by master's next run and
saved by its shard that ran `stranger`, when that shard is green.
