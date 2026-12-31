# syntax=docker/dockerfile:1.7
# The stub computer image (docs/computers.md): the bridge with its `script`
# runtime, the fragment CLI its agents ask each other with (`ask`, as our
# Hermes image's do), and a screen page on 6080, nothing else. The
# platform's own lanes run against it, which is the proof that the platform
# needs nothing Hermes-specific (docs/cloudflare-v1.md, the rule).
#
# Build from the repo's root (it carries the CLI, of the root workspace):
# docker build --platform linux/amd64 -f images/stub/Dockerfile .

# The bridge, static (Alpine's Rust targets musl), built where it runs. Its
# sources are touched first: the target cache is every build's on this
# Docker, and cargo takes a path crate as built when its sources are older
# than its last build (images/hermes/Dockerfile).
FROM rust:1.99-alpine AS build
WORKDIR /src
COPY images/Cargo.toml images/Cargo.lock ./
COPY images/bridge bridge
COPY images/hermes/boot hermes/boot
# the SimpleX door's runner, a member of the workspace (its manifest and an
# empty source, for cargo to read; this image builds none of it)
COPY images/simplex-door/Cargo.toml simplex-door/Cargo.toml
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    mkdir -p simplex-door/src && echo 'fn main() {}' > simplex-door/src/main.rs \
 && find bridge -type f -exec touch {} + \
 && cargo build --release --locked -p fragment-bridge \
 && cp target/release/fragment-bridge /fragment-bridge \
 && cp target/release/fake-claude /fake-claude \
 && cp target/release/fake-codex /fake-codex \
 && cp target/release/fake-agy /fake-agy

# The fragment CLI (cli/), static, its agents ask each other with. Its
# dependencies first, built from the manifests and the lock alone (each of
# our crates an empty source, the templates' build script none), so the
# layer that holds them is reused until a dependency changes, and a change
# to our own crates (the CLI, core, proto) rebuilds only them; then our
# crates, whole. Its target is the layers' own (no cache mount), so CI's
# BuildKit cache keeps the dependencies' build. Unoptimized: the stub's
# agents make a few calls with it, and it builds in a third of the time.
# Its inputs are the CLI's alone, as our Hermes image's CLI stage is (that
# one says why each), and xtask's host test
# `the_cli_stage_copies_what_the_cli_builds_from` keeps them so.
FROM rust:1.99-alpine AS cli
WORKDIR /src
ENV CARGO_PROFILE_RELEASE_OPT_LEVEL=0
COPY Cargo.toml Cargo.lock ./
COPY cli/Cargo.toml cli/Cargo.toml
COPY crates/core/Cargo.toml crates/core/Cargo.toml
COPY crates/nip98/Cargo.toml crates/nip98/Cargo.toml
COPY crates/proto/Cargo.toml crates/proto/Cargo.toml
COPY crates/templates/Cargo.toml crates/templates/Cargo.toml
COPY crates/devstack/Cargo.toml crates/devstack/Cargo.toml
COPY crates/e2e/Cargo.toml crates/e2e/Cargo.toml
COPY crates/fakes/Cargo.toml crates/fakes/Cargo.toml
COPY crates/identity-door/Cargo.toml crates/identity-door/Cargo.toml
COPY crates/box/Cargo.toml crates/box/Cargo.toml
COPY xtask/Cargo.toml xtask/Cargo.toml
RUN --mount=type=cache,id=stub-cli-registry,target=/usr/local/cargo/registry \
    for m in crates/core crates/nip98 crates/proto crates/templates crates/devstack crates/e2e crates/fakes crates/identity-door crates/box xtask; do mkdir -p "$m/src" && : > "$m/src/lib.rs"; done \
 && mkdir -p cli/src && echo 'fn main() {}' > cli/src/main.rs && echo 'fn main() {}' > crates/templates/build.rs \
 && cargo build --release --locked -p fragment-cli
COPY cli cli
COPY crates/core crates/core
COPY crates/nip98 crates/nip98
COPY crates/proto crates/proto
COPY crates/templates crates/templates
COPY templates/blank templates/blank
COPY templates/board templates/board
COPY templates/calories templates/calories
COPY templates/doc templates/doc
COPY templates/inbox templates/inbox
COPY templates/notes templates/notes
COPY templates/slides templates/slides
COPY templates/studio templates/studio
COPY templates/todo templates/todo
RUN --mount=type=cache,id=stub-cli-registry,target=/usr/local/cargo/registry \
    find cli crates templates -type f -exec touch {} + \
 && cargo build --release --locked -p fragment-cli \
 && mkdir -p /out && cp target/release/fragment /out/

# A computer's disk's daemon (docs/computers.md, "A disk"): fpac v0.1.4's
# static x86_64 build, named by its SHA-256 (FPAC's docs/release.md), as
# our Hermes image takes it.
FROM alpine:3.20 AS fpac
ADD --checksum=sha256:ab2632398d0823c000b606bb9e1af6bb92bb5c348040466a2a591b82595e4c56 https://github.com/finitecomputer/fpac/releases/download/v0.1.4/fpac-ab2632398d0823c000b606bb9e1af6bb92bb5c348040466a2a591b82595e4c56 /fpac

# Alpine's busybox for the few commands the Computer DO runs in a container
# (`true` while it polls, `touch` for the restore marker), and its mke2fs
# for a new disk's ext4 (1.47's assume_storage_prezeroed); sandbox-shim for
# its DirectoryBackup.
FROM alpine:3.20
RUN apk add --no-cache e2fsprogs \
 && mke2fs -V 2>&1 | grep -Eq '^mke2fs 1\.(4[7-9]|[5-9][0-9])'
COPY --from=fpac --chmod=0755 /fpac /usr/local/bin/fpac
COPY --from=docker.io/cloudflare/sandbox:1.0.0 /usr/local/bin/sandbox-shim /usr/local/bin/sandbox-shim
COPY --from=build /fragment-bridge /usr/local/bin/fragment-bridge
# A move onto a disk's steps (docs/computers.md, "A move onto a disk"),
# which the platform runs at a sleep: the bridge's (moving.rs).
COPY --chmod=755 <<'EOF' /usr/local/bin/computer-move
#!/bin/sh
exec /usr/local/bin/fragment-bridge move "$@"
EOF
COPY --from=cli /out/fragment /usr/local/bin/fragment
COPY images/stub/screen /opt/fragment/screen
# A Claude agent's Claude Code, as the platform's lanes see one: not
# installed until its person presses Install on its turn's card, which runs
# this stand-in for Anthropic's installer (BRIDGE_CLAUDE_INSTALLER). It
# lays out the bridge's test double of Claude Code (fake-claude, here
# answering `echo: <its words>`) as Anthropic's installer lays out the
# real one: a version in the data dir, a launcher linking to it. It starts
# signed out, and signs in from its turn's card with fake-claude's code.
COPY --from=build /fake-claude /opt/fragment/claude/claude
COPY <<'EOF' /opt/fragment/claude/fake-claude.json
{"mode":"echo","signed_out":true}
EOF
COPY --chmod=755 <<'EOF' /opt/fragment/bin/install-claude
#!/bin/sh
# The stub image's stand-in for Anthropic's installer (images/stub/Dockerfile).
set -e
v="$XDG_DATA_HOME/claude/versions/2.1.316"
mkdir -p "$(dirname "$v")" "$HOME/.local/bin"
cp /opt/fragment/claude/claude "$v"
cp /opt/fragment/claude/fake-claude.json "$(dirname "$v")/fake-claude.json"
ln -sf "$v" "$HOME/.local/bin/claude"
echo "Claude Code successfully installed!"
EOF
# A Codex agent's Codex, the same way: not installed until its person
# presses Install, which runs this stand-in for OpenAI's installer
# (BRIDGE_CODEX_INSTALLER), laying out the bridge's test double of Codex
# (fake-codex, answering `echo: <its words>`) as OpenAI's lays out the real
# one: a release in Codex's home, a link to it. It starts signed out, and
# its turn's card links fake-codex's sign-in, whose login on the computer
# takes the address a browser would end on (its code `FAKE-1234`, its
# state the link's), pasted back on the card.
COPY --from=build /fake-codex /opt/fragment/codex/codex
COPY <<'EOF' /opt/fragment/codex/fake-codex.json
{"mode":"echo","signed_out":true}
EOF
COPY --chmod=755 <<'EOF' /opt/fragment/bin/install-codex
#!/bin/sh
# The stub image's stand-in for OpenAI's installer (images/stub/Dockerfile).
set -e
r="$HOME/.codex/packages/standalone/releases/0.177.3"
mkdir -p "$r" "$HOME/.local/bin"
cp /opt/fragment/codex/codex /opt/fragment/codex/fake-codex.json "$r/"
ln -sf "$r/codex" "$HOME/.local/bin/codex"
echo "Codex 0.177.3 installed."
EOF
# An Antigravity agent's Antigravity, the same way: not installed until its
# person presses Install, which runs this stand-in for Google's installer
# (BRIDGE_ANTIGRAVITY_INSTALLER), laying out the bridge's test double of
# Antigravity (fake-agy, answering `echo: <its words>`) as Google's lays out
# the real one: its program in `~/.local/bin`. It starts signed out, and
# its turn's card links fake-agy's sign-in, whose login on the computer
# takes the code Google would show (`4/0FAKE-1234`), pasted back on the card.
COPY --from=build /fake-agy /opt/fragment/antigravity/agy
COPY <<'EOF' /opt/fragment/antigravity/fake-agy.json
{"mode":"echo","signed_out":true}
EOF
COPY --chmod=755 <<'EOF' /opt/fragment/bin/install-antigravity
#!/bin/sh
# The stub image's stand-in for Google's installer (images/stub/Dockerfile).
set -e
mkdir -p "$HOME/.local/bin"
cp /opt/fragment/antigravity/agy /opt/fragment/antigravity/fake-agy.json "$HOME/.local/bin/"
echo "Antigravity CLI installed successfully at $HOME/.local/bin/agy"
EOF
# which build this is, served beside the screen (the platform's upgrade and
# rollback lane reads it through the computer's port)
ARG STUB_VERSION=1
RUN echo "$STUB_VERSION" > /opt/fragment/screen/version.txt
# Its answer to a save's hold names `*.scratch` as what the save leaves out
# (docs/computers.md, "The hold"): nothing it keeps another way, only so the
# platform's lanes can see a save leave out what a guest names. It asks
# public DNS every 5 s (BRIDGE_DNS_CHECK_MS), where an image asks every 5
# minutes (images/bridge hosts.rs): the lanes see its owner told in seconds.
ENV BRIDGE_RUNTIME=script \
    BRIDGE_PINS_HOSTS=1 \
    BRIDGE_DNS_CHECK_MS=5000 \
    BRIDGE_MOUNTS_DISK=1 \
    BRIDGE_HELD_LEAVE_OUT=*.scratch \
    BRIDGE_STATE_DIR=/data/bridge \
    BRIDGE_MEDIA_DIR=/tmp/bridge-media \
    BRIDGE_SCRIPT_SCRATCH=/tmp/bridge-script \
    BRIDGE_SCREEN_LISTEN=0.0.0.0:6080 \
    BRIDGE_SCREEN_DIR=/opt/fragment/screen \
    BRIDGE_CLAUDE_BIN=/data/claude-home/.local/bin/claude \
    BRIDGE_CLAUDE_HOME=/data/claude-home \
    BRIDGE_CLAUDE_INSTALLER=/opt/fragment/bin/install-claude \
    BRIDGE_CODEX_BIN=/data/claude-home/.local/bin/codex \
    BRIDGE_CODEX_HOME=/data/claude-home \
    BRIDGE_CODEX_INSTALLER=/opt/fragment/bin/install-codex \
    BRIDGE_ANTIGRAVITY_BIN=/data/claude-home/.local/bin/agy \
    BRIDGE_ANTIGRAVITY_HOME=/data/claude-home \
    BRIDGE_ANTIGRAVITY_INSTALLER=/opt/fragment/bin/install-antigravity
# no /data: the platform's restore makes it, and a directory from an image
# layer cannot be swapped for a restored one (EXDEV under overlayfs)
RUN mkdir -p /run/computer
EXPOSE 6080
# PID 1 is the bridge: it pins the platform's names first (BRIDGE_PINS_HOSTS,
# when the start names where: fragment_bridge::hosts), handles SIGTERM itself
# (gone within 3 s), and on a disk (BRIDGE_MOUNTS_DISK) mounts /data before it
# runs and makes its final flush before it exits.
ENTRYPOINT ["/usr/local/bin/fragment-bridge", "run"]
