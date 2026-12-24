# syntax=docker/dockerfile:1.7
# Our Hermes computer image (docs/computers.md; decisions 15, 18, 21; spike
# S3b's boot list). Everything Hermes-specific lives here, never in the
# platform: Hermes' desktop image, the bridge as its Relay connector,
# hermes-boot around it, sandbox-shim, the screen.
# The image holds no secret.
#
# Build from the repo root (it carries the fragment CLI, of the root
# workspace; .dockerignore keeps the context to what the build reads):
#   docker build --platform linux/amd64 -f images/hermes/Dockerfile .
# linux/amd64 is Cloudflare's. linux/arm64 is a self-hosted box's on arm64
# (an Apple silicon Mac's Linux VM, docs/self-host.md): Hermes' image is
# published for both, and each download below is pinned for each
# (`downloads`, picked by BuildKit's TARGETARCH).
#
# Its layers, by how often each changes: a deploy pushes, and a computer's
# first start after it pulls, only the layers that changed (a layer is
# shared by digest while its build step is cached).
#   1. The base (4.0 GB, 1.3 GB compressed): Hermes' image flattened, with
#      everything pinned on it and our edits to it. It changes when a pin,
#      document-requirements.txt or one of its steps changes.
#   1b. SimpleX's core, `simplex-chat` (79.5 MB, 18.8 MB compressed), pinned
#      by checksum: a layer of its own, so it changes only with its pin and
#      a computer pulls it once.
#   2. Ours (about 21 MB): the bridge, hermes-boot, the fragment CLI, and
#      the image's own files. Most changes are only here.
#   3. What `hermes-boot build-info` writes, then the image's version: a
#      few KB each. Neither stamps a time, a commit or a deploy: build-info
#      writes what the layers below it hold, and the version is the
#      IMAGE_VERSION build variable (the e2e's second build), 1 otherwise.
#
# Its inputs are what it runs, and nothing else: images/, the base by its
# digest, and the fragment CLI's build (its stage, below). A change to the
# cell, the shell, the chat page, the e2e or the docs builds this same
# image, every step cached, so its digest, its version, stays, and no
# computer is told of an update (docs/computers.md, "Preview and production":
# what changes a version). That holds while the deploying machine's build
# cache keeps the layers: a cold cache rebuilds them, stamped anew.

# Hermes v0.23.2 (git tag v0.23.2, commit ae2a81ccc00e, 2026-11-16; its
# install stamp says 0.23.2 at that commit), pinned by digest. Upstream
# publishes a release as its last attempt's versioned tag
# (`rc.<N>-vX.Y.Z-desktop`) and moves `stable-desktop` and `latest-desktop`
# to it; v0.23.2's is rc.13 (`v0.23.2-desktop` is the same digest). A bare
# version tag is not always the release: `v0.21.6-desktop` was an earlier
# attempt's build, not v0.21.6. A next release is pinned the same way: its
# attempt's tag and digest, checked against its install stamp's commit and
# version (`/opt/hermes/install-stamp.json`). The digest is the release's
# index, for linux/amd64 and linux/arm64 alike.
ARG HERMES=nousresearch/hermes-agent:rc.13-v0.23.2-desktop@sha256:87f24ae4be14980a3f2334bfe6516695253cb36dee5e9113b4348feea304c2ca

# The bridge and hermes-boot, static (Alpine's Rust targets musl): the
# images' own workspace.
# A target cache is every build's on this Docker, another checkout's
# included, and cargo takes a path crate as built when its sources are older
# than its last build: the sources copied in are touched first, so a build
# of other sources since never stands for these (the step runs only when
# they changed).
FROM rust:1.99-alpine AS build
WORKDIR /src
COPY images/Cargo.toml images/Cargo.lock ./
COPY images/bridge bridge
COPY images/hermes/boot hermes/boot
# the SimpleX door's runner, a member of the workspace this image builds
# none of: its manifest and an empty source, for cargo to read
COPY images/simplex-door/Cargo.toml simplex-door/Cargo.toml
RUN --mount=type=cache,id=images-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=images-target,target=/src/target \
    mkdir -p simplex-door/src && echo 'fn main() {}' > simplex-door/src/main.rs \
 && find bridge hermes/boot -type f -exec touch {} + \
 && cargo build --release --locked -p fragment-bridge -p hermes-boot \
 && mkdir -p /out && cp target/release/fragment-bridge target/release/hermes-boot /out/

# The fragment CLI (cli/), static, for the agents' terminals: it acts as the
# agent its profile names, through the computer's API egress, with no key
# (cli/GUIDE.md, "As an agent"; docs/computers.md). Its sources are touched
# as the build stage's are.
# Its dependencies are built first, from the manifests and the lock alone
# (each of our crates an empty source, the templates' build script none), so
# the layer that holds them is reused until a dependency changes, and a
# change to our own crates (the CLI, core, proto) rebuilds only them. Its
# target is the layers' own (no cache mount), so CI's BuildKit cache keeps
# the dependencies' build: with the target in a mount, which no other runner
# sees, every change to the CLI built them all again, over half the stage's
# four minutes.
# Its inputs are what the CLI builds from and no more, so a change to the
# cell, the shell, the chat page or the other blessed templates, the e2e,
# xtask or the docs leaves this stage cached and the image's digest as it
# was (docs/computers.md, "Preview and production": what changes a version): the
# root workspace's manifest and lock; the CLI and the crates it depends on;
# the templates it scaffolds (each of templates/ but the platform's own,
# crates/templates/src/blessed_names.rs: the CLI builds without them); and
# the workspace's other members as their manifests alone, each with an
# empty src/lib.rs, so cargo loads the workspace and its lock as they are
# (--locked) without their sources. xtask's host test
# `the_cli_stage_copies_what_the_cli_builds_from` keeps this list the CLI's.
FROM rust:1.99-alpine AS cli
WORKDIR /src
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
RUN --mount=type=cache,id=cli-registry,target=/usr/local/cargo/registry \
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
COPY templates/todo templates/todo
RUN --mount=type=cache,id=cli-registry,target=/usr/local/cargo/registry \
    find cli crates templates -type f -exec touch {} + \
 && cargo build --release --locked -p fragment-cli \
 && mkdir -p /out && cp target/release/fragment /out/

# The pinned binaries the image takes from their releases, for the
# architecture it is built for (TARGETARCH, BuildKit's), each by the
# release's own SHA-256 (GitHub's digest of the asset). What each is, and
# why, is said where it is installed.
# - simplex-chat v7.0.3: Ubuntu 24.04's x86_64 build; Ubuntu 22.04's for
#   aarch64, the only Linux arm64 build the release has.
# - cua-driver-rs 0.28.3: its Linux binary tarball.
# - gws 0.22.5: musl's x86_64 build; glibc's for aarch64, the only Linux
#   arm64 build the release has (the base is Debian's).
# - fpac v0.1.4, a computer's disk's daemon (docs/computers.md, "A disk"):
#   its x86_64 static build, named by its own SHA-256 (FPAC's
#   docs/release.md). The release has no arm64 build: there, a stand-in
#   that says so, and no computer of this image goes on a disk.
# - node v26.15.1 (CVE-2026-143945): official Linux tarballs from nodejs.org
#   SHASUMS256.txt, replacing the base image's vulnerable Node 26.12.1.
FROM alpine:3.20 AS downloads-amd64
ADD --checksum=sha256:895fb14cfaa662d1c0947f2f871141fc89680fe3e70bff64c366cbe9e59aa4f0 https://github.com/simplex-chat/simplex-chat/releases/download/v7.0.3/simplex-chat-ubuntu-24_04-x86_64 /simplex-chat
ADD --checksum=sha256:51de56e37e1e57cca613cff06e22a3c64bf8285ed97e518660f3d1cb2a4e6fcf https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.28.3/cua-driver-rs-0.28.3-linux-x86_64-binary.tar.gz /cua-driver.tgz
ADD --checksum=sha256:4db473dde4b1ab872e4ff35d769b0d4af1f1a6441a605e79d5cf8ada9c87e920 https://github.com/googleworkspace/cli/releases/download/v0.22.5/google-workspace-cli-x86_64-unknown-linux-musl.tar.gz /gws.tgz
ADD --checksum=sha256:ab2632398d0823c000b606bb9e1af6bb92bb5c348040466a2a591b82595e4c56 https://github.com/finitecomputer/fpac/releases/download/v0.1.4/fpac-ab2632398d0823c000b606bb9e1af6bb92bb5c348040466a2a591b82595e4c56 /fpac
ADD --checksum=sha256:382e7f8a496c242fcfa2063d23d7904cb5b0629a6cb059e26548f047511e41ae https://nodejs.org/dist/v26.15.1/node-v26.15.1-linux-x64.tar.xz /node.tar.xz
FROM alpine:3.20 AS downloads-arm64
ADD --checksum=sha256:91f332edc813cab78a848da7ba75ed91bcb8d09abf1fc92eca74330dc29ec970 https://github.com/simplex-chat/simplex-chat/releases/download/v7.0.3/simplex-chat-ubuntu-22_04-aarch64 /simplex-chat
ADD --checksum=sha256:392cc554eb916b37d585c2ee2e8090cb1efe8d34b1657df77afd2e7a67d0f83b https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.28.3/cua-driver-rs-0.28.3-linux-arm64-binary.tar.gz /cua-driver.tgz
ADD --checksum=sha256:94490295d9580e1e88574e715a0a162991747d12d62f8c7b8dcc8268b6c1cea0 https://github.com/googleworkspace/cli/releases/download/v0.22.5/google-workspace-cli-aarch64-unknown-linux-gnu.tar.gz /gws.tgz
RUN printf '#!/bin/sh\necho "fpac: v0.1.4 has no arm64 build" >&2\nexit 1\n' > /fpac
ADD --checksum=sha256:47740c479c839dec174bfffccda8207540211c4d33031759fa168472f2fa6420 https://nodejs.org/dist/v26.15.1/node-v26.15.1-linux-arm64.tar.xz /node.tar.xz
FROM downloads-${TARGETARCH} AS downloads

# sandbox-shim, the Sandbox SDK's in-container half (its DirectoryBackup's
# saves and restores run through it): Cloudflare's own build on amd64, from
# its sandbox image at 1.0.0, the SDK the cell runs; on arm64, which that
# image is not published for, the same source at the same commit (the
# image's revision label), built as Cloudflare builds it (its
# images/sandbox-tools/Dockerfile: Alpine's Rust, statically linked).
# The source is that commit's archive, pinned by hash like every remote
# input here (its files are the commit's tree, checked 2026-11-16).
FROM docker.io/cloudflare/sandbox:1.0.0 AS sandbox-shim-amd64
FROM rust:1.99-alpine AS sandbox-shim-arm64
ADD --checksum=sha256:7ef2580bebc5753eb2a974ec1345b68dfc76b5517ca6c379be7a2a4cc332341a https://github.com/cloudflare/sandbox-sdk/archive/f9e972a14123bef3b93e9bb337bab6e83419fe7e.tar.gz /sandbox-sdk.tgz
RUN mkdir /src && tar -xzf /sandbox-sdk.tgz -C /src --strip-components=1
WORKDIR /src
RUN --mount=type=cache,id=sandbox-shim-registry,target=/usr/local/cargo/registry \
    cargo rustc --release --locked --package sandbox-tools --bin sandbox-shim -- -C target-feature=+crt-static \
 && install -D -m 0755 target/release/sandbox-shim /usr/local/bin/sandbox-shim
FROM sandbox-shim-${TARGETARCH} AS sandbox-shim

# SimpleX's core (the bridge's simplex/run.rs: one per agent its owner
# links, run only while the computer is always on): simplex-chat v7.0.3,
# the latest stable release on 2026-10-22 (`downloads`). It runs on the
# base's Debian trixie with the libraries the base already has (libgmp,
# libffi, libssl, zlib: the bridge's SimpleX lab, tests/simplex.rs). It
# reports itself as v7.0.0.12.
FROM alpine:3.20 AS simplex
COPY --from=downloads /simplex-chat /simplex-chat
RUN chmod 0755 /simplex-chat

# noVNC, the screen page's RFB client (pinned by hash).
FROM alpine:3.20 AS novnc
ADD --checksum=sha256:b1003a11b6e6e8d8f7f5e5586daae7f8ca651d8aee0aa155ff9ac841c48f52c6 https://github.com/novnc/noVNC/archive/refs/tags/v1.7.0.tar.gz /novnc.tgz
RUN mkdir /novnc && tar -xzf /novnc.tgz -C /novnc --strip-components=1

# The base (layer 1): nothing of ours that changes with our code is in it.
FROM ${HERMES} AS hermes
# Upstream's settings, as its image sets them: the flatten below restates
# them, and checks it does. Builder trace context changes per step and is
# not upstream runtime configuration; never capture it into the image.
RUN mkdir -p /opt/fragment && env | grep -Ev '^(TRACEPARENT|TRACESTATE)=' | sort > /opt/fragment/upstream.env
COPY --from=sandbox-shim /usr/local/bin/sandbox-shim /usr/local/bin/sandbox-shim
# it runs on this architecture: with no command it says so (a binary of
# another architecture cannot, and every save of /data would fail)
RUN test "$(/usr/local/bin/sandbox-shim 2>&1)" = 'sandbox-shim: missing command'
# cua-driver, the backend of Hermes' computer_use (screenshots of the agent's
# desktop, XTest input): without it Hermes offers the agent no computer_use.
# Pinned (the release current at Hermes v0.21.5's; Hermes' image has none,
# and its PM's pin is older), named to Hermes by HERMES_CUA_DRIVER_CMD
# below, which Hermes takes over its PM's (`downloads`).
COPY --from=downloads /cua-driver.tgz /tmp/cua-driver.tgz
RUN tar -C /usr/local/bin -xzf /tmp/cua-driver.tgz cua-driver && rm /tmp/cua-driver.tgz \
 && CUA_DRIVER_RS_TELEMETRY_ENABLED=false CUA_DRIVER_RS_UPDATE_CHECK=false /usr/local/bin/cua-driver --version | grep -qx 'cua-driver 0\.28\.3'
# gws, Google's Workspace CLI (github.com/googleworkspace/cli), pinned. Its
# wrapper hands it the agent's Google connection: the placeholder in
# GOOGLE_OAUTH_ACCESS_TOKEN as its access token (GOOGLE_WORKSPACE_CLI_TOKEN),
# which the computer's egress swaps for the real token on Google's hosts
# (`downloads`).
COPY --from=downloads /gws.tgz /tmp/gws.tgz
RUN mkdir -p /opt/gws && tar -C /opt/gws -xzf /tmp/gws.tgz ./gws && rm /tmp/gws.tgz
COPY --chmod=0755 <<'EOF' /usr/local/bin/gws
#!/bin/sh
# gws with the agent's Google connection (images/hermes/Dockerfile).
# Set GOOGLE_ACCOUNT=<email|nickname|id> to target a specific account when
# the agent has several connected Google accounts (`FRAGMENT_CONNECTIONS_FILE`).
if [ -n "${GOOGLE_ACCOUNT+x}" ]; then
  if [ -n "${GOOGLE_WORKSPACE_CLI_TOKEN:-}" ]; then
    echo "cannot set both GOOGLE_ACCOUNT and GOOGLE_WORKSPACE_CLI_TOKEN; unset one" >&2
    exit 2
  fi
  token="$(python3 -c '
import json, os, sys
sel = os.environ.get("GOOGLE_ACCOUNT", "").strip()
if not sel:
    print("GOOGLE_ACCOUNT is set but empty; unset it to use the default account", file=sys.stderr)
    sys.exit(2)
ready_path = os.environ.get("FRAGMENT_READY_FILE", "").strip()
agent_id = os.environ.get("FRAGMENT_AS_AGENT", "").strip()
if ready_path:
    try:
        with open(ready_path, "r", encoding="utf-8") as rf:
            ready_data = json.load(rf)
        runtimes = ready_data.get("runtimes")
        if not isinstance(runtimes, dict) or not agent_id or not runtimes.get(agent_id):
            raise ValueError("not ready")
    except Exception:
        print(f"GOOGLE_ACCOUNT={sel!r} cannot be resolved: connections catalog is refreshing", file=sys.stderr)
        sys.exit(2)
path = os.environ.get("FRAGMENT_CONNECTIONS_FILE", "")
if not path or not os.path.isfile(path):
    print(f"GOOGLE_ACCOUNT={sel!r} cannot be resolved: FRAGMENT_CONNECTIONS_FILE is not available", file=sys.stderr)
    sys.exit(2)
try:
    with open(path, "r", encoding="utf-8") as f:
        data = json.load(f)
except Exception:
    print(f"GOOGLE_ACCOUNT={sel!r} cannot be resolved: FRAGMENT_CONNECTIONS_FILE is unreadable", file=sys.stderr)
    sys.exit(2)
accts = (data.get("providers") or {}).get("google") or []
low = sel.lower()
def label(a):
    n, e, i = a.get("nickname"), a.get("account"), a.get("id")
    if n and e: return f"{n} ({e})"
    return n or e or i or "?"
exact = [a for a in accts if (a.get("id") or "").strip().lower() == low]
if not exact:
    exact = [a for a in accts if (a.get("account") or "").strip().lower() == low]
if not exact:
    exact = [a for a in accts if (a.get("nickname") or "").strip().lower() == low]
if len(exact) == 1:
    p = exact[0].get("placeholder") or ""
    if not p:
        print(f"GOOGLE_ACCOUNT={sel!r} has no placeholder", file=sys.stderr)
        sys.exit(2)
    print(p)
elif len(exact) > 1:
    names = ", ".join(label(a) for a in exact)
    print(f"GOOGLE_ACCOUNT={sel!r} is ambiguous (matches: {names}); use the email address or account id", file=sys.stderr)
    sys.exit(2)
else:
    avail = ", ".join(label(a) for a in accts) if accts else "none"
    print(f"GOOGLE_ACCOUNT={sel!r} matched no allowed Google account (available: {avail})", file=sys.stderr)
    sys.exit(2)
')" || exit 2
  export GOOGLE_WORKSPACE_CLI_TOKEN="$token"
elif [ -z "${GOOGLE_WORKSPACE_CLI_TOKEN:-}" ] && [ -n "${GOOGLE_OAUTH_ACCESS_TOKEN:-}" ]; then
  export GOOGLE_WORKSPACE_CLI_TOKEN="$GOOGLE_OAUTH_ACCESS_TOKEN"
fi
exec /opt/gws/gws "$@"
EOF
RUN /usr/local/bin/gws --version | grep -q '0\.22\.5'

# Root for the session (Paul, 2026-10-05: "hermes needs to be able to
# install binaries (not persisted)"). Hermes stays its unprivileged user, as
# upstream runs it, and reaches root by passwordless sudo: `sudo apt-get
# install`, a binary into /usr/local/bin, `sudo npm install -g`. The
# computer is one person's VM and holds no secret (decisions 13, 43, 44),
# so root inside it opens nothing of anyone else's. The system's
# directories stay root's, as on a CI runner. What it installs lasts until
# the computer's next start from this image (docs/computers.md, "Root in
# our Hermes image"). apt's package lists are not kept (the last install
# below removes them), and apt fetches them itself the first time root
# asks it for a package (its wrappers, below), so an install as the
# skills write it (`sudo apt-get install -y <package>`) works on a fresh
# computer. A build's lists go stale as Debian replaces versions, weigh
# 21 MB, and change with every Debian update, which the image's secret
# scan (images.yml) would read as new. sudo keeps npm's global prefix
# (npm_config_prefix, below), so `sudo npm install -g` puts a program in
# /usr/local/bin, and Playwright's browsers
# directory (PLAYWRIGHT_BROWSERS_PATH), so `sudo playwright install` puts
# a browser where an agent's own launch looks, never in root's cache, and
# PLAYWRIGHT_SKIP_BROWSER_GC (the final stage), so it removes nothing there.
RUN apt-get -o Acquire::Retries=3 update \
 && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 install -y --no-install-recommends sudo \
 && printf 'Defaults env_keep += "npm_config_prefix PLAYWRIGHT_BROWSERS_PATH PLAYWRIGHT_SKIP_BROWSER_GC"\nhermes ALL=(ALL:ALL) NOPASSWD: ALL\n' > /etc/sudoers.d/hermes \
 && chmod 0440 /etc/sudoers.d/hermes \
 && visudo -c -q

# Four small tools an agent reaches for, from Debian's own packages (Paul,
# 2026-11-02): archives (unzip, zip), JSON (jq) and SQLite's shell
# (sqlite3). Upstream puts its newer SQLite library in /usr/local/lib,
# which the loader finds first for every program, and Debian's shell
# refuses a library not its own ("SQLite header and source version
# mismatch"), so `sqlite3` by name runs it with Debian's library first: its
# multiarch directory, named for the machine the image is built for (Debian
# names both of ours by the kernel's machine name).
RUN <<'EOF'
set -eu
cat > /usr/local/bin/sqlite3 <<WRAPPER
#!/bin/sh
# Debian's sqlite3 with Debian's SQLite library (images/hermes/Dockerfile).
LD_LIBRARY_PATH="/usr/lib/$(uname -m)-linux-gnu\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}" exec /usr/bin/sqlite3 "\$@"
WRAPPER
chmod 0755 /usr/local/bin/sqlite3
EOF
RUN DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 install -y --no-install-recommends unzip zip jq sqlite3 \
 && unzip -v > /dev/null && zip -v > /dev/null && jq --version \
 && test "$(/usr/local/bin/sqlite3 :memory: 'select sqlite_version()')" = "$(dpkg-query -W -f '${Version}' sqlite3 | cut -d- -f1)"

# A computer's disk (docs/computers.md, "A disk"): its daemon, fpac
# (`downloads`), and Debian's mke2fs, which makes a new disk's ext4 with an
# option 1.47 added (assume_storage_prezeroed). The boot mounts it. The
# last install from apt, so apt's lists go here (sudo's install says why).
COPY --from=downloads --chmod=0755 /fpac /usr/local/bin/fpac
RUN DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 install -y --no-install-recommends e2fsprogs \
 && mke2fs -V 2>&1 | grep -Eq '^mke2fs 1\.(4[7-9]|[5-9][0-9])' \
 && rm -rf /var/lib/apt/lists/*

# apt-get and apt, run as root with no package lists, fetch them first
# when the command names a package from Debian's archive, then run as
# Debian's: skills that install without `apt-get update` (Hermes'
# ascii-art, minecraft-modpack-server, bioinformatics and hyperframes, the
# Office skill's recalculation helper: Codex on #1679) work as written. A
# local .deb, a removal, `update` itself or a call by anyone but root goes
# straight through (Codex's second round: the lanes' offline install of a
# .deb must not reach the network). Why a wrapper: Hermes' upstream skills
# install without `update`, and we don't edit upstream skills. One script,
# named for its tool. sudo's PATH (Debian's secure_path) and root's find
# /usr/local/bin first. After the image's own installs, which run Debian's.
RUN <<'EOF'
set -eu
cat > /usr/local/bin/apt-get <<'WRAPPER'
#!/bin/sh
# Debian's apt-get or apt (this file's name), its package lists fetched
# first when root has none and the command names a package from Debian's
# archive (images/hermes/Dockerfile): the image keeps no lists.
sub= named= skip=
for a in "$@"; do
  if [ -n "$skip" ]; then skip=; continue; fi
  case $a in
    -o|-c|-t|-a|--option|--config-file|--target-release|--host-architecture) skip=1 ;;
    -*) ;;
    *) if [ -z "$sub" ]; then sub=$a; else case $a in */*|*.deb) ;; *) named=1 ;; esac; fi ;;
  esac
done
case $sub in
  ''|update|clean|autoclean|remove|purge|autoremove|autopurge) fetch= ;;
  install|reinstall) fetch=$named ;;
  *) fetch=1 ;;
esac
if [ -n "$fetch" ] && [ "$(id -u)" = 0 ] && [ -z "$(find /var/lib/apt/lists -maxdepth 1 -name '*_Packages*' -print -quit 2>/dev/null)" ]; then
  /usr/bin/apt-get -o Acquire::Retries=3 update >&2 || true
fi
exec "/usr/bin/${0##*/}" "$@"
WRAPPER
chmod 0755 /usr/local/bin/apt-get
cp -p /usr/local/bin/apt-get /usr/local/bin/apt
test "$(command -v apt-get)" = /usr/local/bin/apt-get
EOF

# Every agent reads the pinned Hermes skills through the boot's read-only
# view, beside the platform skill. Move them out of Hermes' sync source:
# stage2 and the gateway must not copy them into the default profile or an
# agent's versioned skills/. Google is the exception: its local OAuth flow
# contradicts our connected-account placeholders; google-workspace-finite
# teaches the platform's connection and the image's gws instead.
RUN mv /opt/hermes/skills /opt/fragment/bundled-skills \
 && rm -r /opt/fragment/bundled-skills/productivity/google-workspace

# The gateway is hermes-boot's main program (preloaded): no s6 gateway
# service, which upstream's reconciler starts from a restored
# gateway_state.json, a second gateway (S3b, cut b). Nor upstream's
# `profile-gateways` service (v0.23): an s6-svscan, as Hermes' user, over
# the per-profile gateways `hermes gateway start` registers in
# /run/hermes-service, which only that reconciler makes; without it the
# scan fails and s6 restarts it every second. The build fails if no script
# or service of those names is there to remove, or another still runs or
# scans them.
RUN rm /etc/cont-init.d/02-reconcile-profiles \
 && rm /etc/s6-overlay/s6-rc.d/user/contents.d/profile-gateways \
 && rm -r /etc/s6-overlay/s6-rc.d/profile-gateways \
 && ! grep -rqs container_boot /etc/cont-init.d \
 && ! grep -rqs 'exec .*s6-svscan' /etc/s6-overlay/s6-rc.d

# A login shell's PATH is Debian's with the computer's Python environment
# first (fragment-python.sh, below), as each command of an agent's terminal
# runs in one: `python` and `pip` are that environment's, and `hermes` is
# the image's shim (/usr/local/bin/hermes, which refuses `cron`). Upstream's
# hermes.sh (v0.23) would put Hermes' venv and its own bin ahead of both,
# and its home's .local/bin (/opt/data, not ours). Hermes' terminal already
# appends the gateway's PATH directories a login profile dropped, after the
# login PATH (`tools/environments/local.py`, `_append_dropped_path_entries`),
# so nothing it needs is lost. The build fails if it is not there to remove,
# or another login script still names Hermes' directories.
RUN rm /etc/profile.d/hermes.sh \
 && ! grep -rqs /opt/hermes /etc/profile.d /etc/profile /etc/environment

# What our agents use is in the image, never installed at run time (lazy
# installs are off: boot/src/hermes.rs, `managed_config`). Hermes'
# keyless text_to_speech speaks with Edge; operator-backed tools also need
# Firecrawl, FAL and ElevenLabs. Upstream leaves those extras to a first-use
# install, which is off here. Installed here into
# Hermes' venv by its PM's own uv, at the versions and hashes its uv.lock
# pins (the existing packages remain at those same pins), its
# environment lock removed as upstream removes it after its own builds. The
# build fails unless Hermes' PM reads the extra available.
RUN cd /opt/hermes \
 && uv="$(/opt/hermes/.venv/bin/python -c 'from pm._uv import _toolchain; print(_toolchain(realize=False)[0])')" \
 && "$uv" export --frozen --no-default-groups --no-emit-project --extra edge-tts --extra firecrawl --extra fal --extra tts-premium --format requirements-txt --output-file /tmp/edge-tts.txt > /dev/null \
 && UV_CACHE_DIR=/tmp/uv-cache "$uv" pip install --python /opt/hermes/.venv/bin/python --require-hashes --no-build -r /tmp/edge-tts.txt \
 && rm -rf /tmp/uv-cache /tmp/edge-tts.txt /opt/hermes/.venv/.lock \
 && /opt/hermes/.venv/bin/python -c 'from pm.extras import available; assert all(available(e) for e in ("edge-tts", "firecrawl", "fal", "tts-premium")), "a tool extra is not in the venv"'

# Hermes' document skills carry deterministic create/read/render helpers,
# but its desktop image leaves their Python dependencies uninstalled. Bake
# them in: no first-turn installation and no writes at runtime. They are the
# image's own packages, /opt/fragment/python, which the computer's Python
# environment names (boot/src/python.rs, a .pth), where an agent's `python`
# runs a skill's helper, and which Hermes' venv names by the same .pth;
# never Hermes' PM store, whose Python it records a digest of. What the lock
# shares with Hermes' venv (cffi, cryptography, pillow and the like) is at
# the releases that venv already holds, which it reads first. The lock pins
# versions and SHA-256s, resolved on Hermes' Python 3.14; its PM's uv
# installs wheels only. Chromium already handles HTML-to-PDF; no second
# browser or LaTeX distribution is needed.
COPY images/hermes/document-requirements.txt /tmp/document-requirements.txt
RUN uv="$(/opt/hermes/.venv/bin/python -c 'from pm._uv import _toolchain; print(_toolchain(realize=False)[0])')" \
 && UV_CACHE_DIR=/tmp/uv-cache "$uv" pip install --quiet --python /usr/local/bin/python3 --target /opt/fragment/python --require-hashes --no-build -r /tmp/document-requirements.txt \
 && rm -rf /tmp/uv-cache /tmp/document-requirements.txt \
 && /usr/local/bin/python3 -m compileall -q --invalidation-mode unchecked-hash /opt/fragment/python > /dev/null \
 && echo /opt/fragment/python > "$(/opt/hermes/.venv/bin/python -c 'import sysconfig; print(sysconfig.get_path("purelib"))')/fragment-image.pth" \
 && /opt/hermes/.venv/bin/python -c 'import reportlab, pypdf, pdfplumber, pypdfium2, pymupdf, docx, pptx, openpyxl' \
 && PYTHONPATH=/opt/fragment/python /usr/local/bin/python3 -c 'import reportlab, pypdf, pdfplumber, pypdfium2, pymupdf, docx, pptx, openpyxl'

# Replace the Hermes base image's vulnerable Node.js 26.12.1 with 26.15.1
# (CVE-2026-143945: critical V8 JSON.parse() use-after-free on 26.x < 26.15.1).
# Update Hermes PM's lockfile and store facts (including its tree digest) so
# `pm.installed_package("node")` and `mcp_tool_node_abi.py` stay consistent and
# no 26.12.1 binary remains in the image. Drop this block once the pinned
# upstream Hermes image ships Node 26.15.1+.
RUN --mount=type=bind,from=downloads,source=/node.tar.xz,target=/tmp/node.tar.xz <<'EOF'
set -eu
case "$(uname -m)" in
  x86_64)  arch=x64;   sha=382e7f8a496c242fcfa2063d23d7904cb5b0629a6cb059e26548f047511e41ae ;;
  aarch64) arch=arm64; sha=47740c479c839dec174bfffccda8207540211c4d33031759fa168472f2fa6420 ;;
  *) echo "unsupported arch $(uname -m)" >&2; exit 1 ;;
esac
old="/opt/hermes/tools/node-26.12.1-linux-${arch}"
new="/opt/hermes/tools/node-26.15.1-linux-${arch}"
test -d "$old"
mkdir -p "$new"
tar -xJf /tmp/node.tar.xz -C "$new" --strip-components=1
chown -R root:root "$new"
chmod 755 "$new"
ln -sfn "${new}/bin/node" /usr/local/bin/node
rm -rf "$old"
/opt/hermes/.venv/bin/python - "$arch" "$sha" <<'PY'
import json, sys
from pathlib import Path
from pm import installed_package
from pm.store import digest_matches, tree_digest

arch, sha = sys.argv[1], sys.argv[2]
version = "26.15.1"
entry_name = f"node-{version}-linux-{arch}"
entry_path = Path("/opt/hermes/tools") / entry_name

lock_path = Path("/opt/hermes/pm/lock.json")
lock = json.loads(lock_path.read_text())
node_lock = lock["packages"]["node"]
assert node_lock["version"] == "26.12.1", f"unexpected base node lock version: {node_lock['version']}"
node_lock["version"] = version
node_lock["artifacts"]["linux-x64"] = {
    "sha256": "382e7f8a496c242fcfa2063d23d7904cb5b0629a6cb059e26548f047511e41ae",
    "url": f"https://nodejs.org/dist/v{version}/node-v{version}-linux-x64.tar.xz",
}
node_lock["artifacts"]["linux-arm64"] = {
    "sha256": "47740c479c839dec174bfffccda8207540211c4d33031759fa168472f2fa6420",
    "url": f"https://nodejs.org/dist/v{version}/node-v{version}-linux-arm64.tar.xz",
}
lock_path.write_text(json.dumps(lock, indent=2, sort_keys=True) + "\n")

facts_path = Path("/opt/hermes/tools/facts.json")
facts = json.loads(facts_path.read_text())
node_fact = facts["packages"]["node"]
node_fact["version"] = version
node_fact["entry"] = entry_name
node_fact["env"] = {"PATH": [f"{{{{store}}}}/{entry_name}/bin"]}
node_fact["artifacts"] = [sha]
node_fact["digest"] = tree_digest(entry_path)
facts_path.write_text(json.dumps(facts, indent=2, sort_keys=True) + "\n")

inst = installed_package("node")
assert inst is not None and inst.version == version, inst
assert inst.binary == entry_path / "bin" / "node", inst
assert digest_matches(entry_path, node_fact["digest"]), "PM tree digest mismatch"
PY
test "$(/usr/local/bin/node -v)" = "v26.15.1"
/usr/local/bin/npm --version > /dev/null
! ls -d /opt/hermes/tools/node-26.12.* 2>/dev/null
EOF

# Playwright for an agent's own code, Python's and Node's, at one release,
# and no browser of its own: it launches the system Chromium (links in the
# final stage). Python's is the image's own package directory,
# /opt/fragment/python, which the boot names in the computer's Python
# environment (boot/src/python.rs, a .pth); never Hermes' PM store, whose
# Python it records a digest of. Its lock pins versions and SHA-256s,
# resolved on Python 3.14 (`uv pip compile --generate-hashes
# --python-version 3.14 --python-platform x86_64-manylinux_2_28` of
# `playwright==<release>`, in /opt/hermes, so upstream's uv config holds
# it to releases two weeks old, as npm's min-release-age does Node's).
# Node's is global (/usr/local, as `sudo npm install -g` puts one),
# required through NODE_PATH, and its CLI is `playwright`. The build fails unless both are the same release. Python's
# wheel bundles a Node of its own for its driver (121 MB, as a second
# Chromium would be): it goes, and the driver runs on the image's Node,
# which PLAYWRIGHT_NODEJS_PATH names (the final stage), the override
# Playwright's Python driver reads.
COPY images/hermes/playwright-requirements.txt /tmp/playwright-requirements.txt
RUN uv="$(/opt/hermes/.venv/bin/python -c 'from pm._uv import _toolchain; print(_toolchain(realize=False)[0])')" \
 && UV_CACHE_DIR=/tmp/uv-cache "$uv" pip install --quiet --python /usr/local/bin/python3 --target /opt/fragment/python --require-hashes --no-build -r /tmp/playwright-requirements.txt \
 && PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 npm install --global --prefix /usr/local --cache /tmp/npm-cache --no-fund --no-audit "playwright@$(sed -n 's/^playwright==\([0-9.]*\).*/\1/p' /tmp/playwright-requirements.txt)" \
 && rm -rf /tmp/uv-cache /tmp/npm-cache /tmp/playwright-requirements.txt /opt/fragment/python/playwright/driver/node \
 && /usr/local/bin/python3 -m compileall -q --invalidation-mode unchecked-hash /opt/fragment/python > /dev/null \
 && test "$(PYTHONPATH=/opt/fragment/python /usr/local/bin/python3 -c 'from importlib.metadata import version; print(version("playwright"))')" = "$(/usr/local/bin/playwright --version | sed 's/^Version //')"
# Hermes' own Chrome for Testing (its PM's `chromium`, 405 MB) goes: no
# browser here runs it. Each profile names the system Chromium to Hermes
# (`browser.executable_path`: boot/src/hermes.rs), the desktop's Browser
# icon runs it, and Chrome for Testing fails Cloudflare's bot check where
# the system Chromium passes (Paul's prod agent, 2026-10-28). Its PM names
# the store's directory after the Playwright release Hermes pins, which
# since v0.23.2 is the image's own (`chromium-1248`), so it would also
# stand where Playwright looks for its Chromium (the final stage's links).
# The path upstream baked for it (`/etc/hermes/chromium-executable-path`,
# under `chrome-linux64` or `chrome-linux-arm64`) goes with it, and its PM
# then reports chromium `outdated`, as for any package not in the store.
RUN for d in /opt/hermes/tools/chromium-*; do \
      [ -e "$d" ] || continue; \
      exe="$(cat /etc/hermes/chromium-executable-path)" \
      && case "$exe" in "$d"/*) ;; *) exit 1 ;; esac \
      && "$exe" --version | grep -q '^Google Chrome for Testing ' && rm -r "$d" || exit 1; \
    done \
 && rm -f /etc/hermes/chromium-executable-path \
 && ! ls -d /opt/hermes/tools/chromium* 2>/dev/null

# Bytecode in the image (S3b, cut a: -6.2 s). unchecked-hash: /opt/hermes is
# sealed, so nothing can make a .pyc stale.
# A few vendored files are not Python 3 (compileall exits 1 for them); the
# count proves the rest compiled. Our plugin's is compiled with it, below.
RUN /opt/hermes/.venv/bin/python -m compileall -q -j0 --invalidation-mode unchecked-hash /opt/hermes > /dev/null || true; \
    test "$(find /opt/hermes -name '*.pyc' | wc -l)" -gt 8000
# And read by `hermes` commands: Hermes' launcher (libexec/hermes, which
# `hermes` and the venv's `hermes` both run) points Python's bytecode at
# $HOME/.cache/hermes-pycache unless a prefix is set, and under a prefix
# Python reads none of the bytecode beside a source, so each command
# compiled its imports and PYTHONDONTWRITEBYTECODE kept none (`hermes
# --version` 0.87 s, 0.22 s with this bytecode, on a computer of the cell's
# size, 2026-11-22). The gateway's preload runs Python directly and reads
# it already; its fallback start goes through the launcher. What
# upstream's prefix protects, an install Python must not write into,
# /opt/hermes already is here (root's, and the image writes no bytecode),
# so the line goes, an exact match (docs/technical-debt-ledger.md, "Hermes
# reads the image's bytecode"). The check: a launcher run with bytecode
# writes on puts nothing in that cache.
RUN line='export PYTHONPYCACHEPREFIX="${PYTHONPYCACHEPREFIX:-${XDG_CACHE_HOME:-$HOME/.cache}/hermes-pycache}"' \
 && test "$(grep -cxF "$line" /opt/hermes/libexec/hermes)" = 1 \
 && grep -vxF "$line" /opt/hermes/libexec/hermes > /tmp/launcher \
 && cat /tmp/launcher > /opt/hermes/libexec/hermes && rm /tmp/launcher \
 && ! grep -q PYTHONPYCACHEPREFIX /opt/hermes/libexec/hermes \
 && mkdir /tmp/rh && env -u PYTHONDONTWRITEBYTECODE -u PYTHONPYCACHEPREFIX -u XDG_CACHE_HOME HOME=/tmp/rh HERMES_HOME=/tmp/rh /opt/hermes/.venv/bin/hermes --version > /dev/null \
 && test ! -e /tmp/rh/.cache/hermes-pycache && rm -rf /tmp/rh

# The files the gateway loads, read ahead on the second CPU while /data is
# restored (S3b, cut h). And the base's directories that ours (below) lands
# in are root's, 0755, as ours' are: its copy sets theirs, so the build
# fails on a base whose differ.
RUN mkdir -p /tmp/rh \
 && HERMES_HOME=/tmp/rh HOME=/tmp/rh /opt/hermes/.venv/bin/python -c "import sys, os, gateway.run, hermes_cli.gateway, gateway.relay.adapter, gateway.relay.ws_transport; fs = {m.__cached__ for m in list(sys.modules.values()) if getattr(m, '__cached__', None)}; fs |= {l.split()[-1] for l in open('/proc/self/maps') if '.so' in l}; open('/opt/fragment/readahead.list', 'w').write(chr(10).join(sorted(f for f in fs if os.path.isfile(f))) + chr(10))" \
 && rm -rf /tmp/rh \
 && mkdir -p /run/computer /var/lib/fragment-run \
 && install -d -m 1777 /tmp/node-compile-cache \
 && test "$(stat -c '%a %u:%g' / /opt /opt/fragment /opt/hermes /opt/hermes/plugins /usr /usr/local /usr/local/bin | sort -u)" = '755 0:0'

# What no computer reads leaves the base: every start that pulls the image
# onto a host pays for its bytes (FIN-1035). That is Debian's documentation
# (no man or info reader is installed), but each package's copyright file,
# which the published image carries (#1675); and the message translations
# in /usr/share/locale, but English's: the image has the C locales alone,
# where gettext reads none. Hermes' own (/opt/hermes/locales) and
# Chromium's (/usr/lib/chromium/locales) stay. About 180 MB, 75 MB
# compressed. The build fails on a base with a man or info reader, or
# another locale, and if a copyright file went.
RUN ! command -v man && ! command -v info \
 && test -z "$(locale -a | grep -vxE 'C|C\.utf8|POSIX')" \
 && kept="$(find /usr/share/doc -name copyright | sort)" \
 && find /usr/share/doc -mindepth 1 -type f ! -name copyright -delete \
 && find /usr/share/doc -mindepth 1 -type d -empty -delete \
 && find /usr/share/man /usr/share/info -mindepth 1 -delete \
 && find /usr/share/locale -mindepth 1 -maxdepth 1 -type d ! -name en ! -name 'en[_@]*' -exec rm -r {} + \
 && test "$(find /usr/share/doc -name copyright | sort)" = "$kept"

# Our Hermes plugin, compiled as the base's bytecode is; it goes in layer 2.
FROM hermes AS plugin
COPY images/hermes/plugins/fragment-skill-fork /opt/hermes/plugins/fragment-skill-fork
COPY images/hermes/plugins/fragment-deploy-wait /opt/hermes/plugins/fragment-deploy-wait
COPY images/hermes/plugins/fragment-activity /opt/hermes/plugins/fragment-activity
COPY images/hermes/plugins/fragment-native-images /opt/hermes/plugins/fragment-native-images
COPY images/hermes/plugins/fragment-ask /opt/hermes/plugins/fragment-ask
COPY images/hermes/plugins/fragment-checkout /opt/hermes/plugins/fragment-checkout
RUN /opt/hermes/.venv/bin/python -m compileall -q --invalidation-mode unchecked-hash /opt/hermes/plugins/fragment-skill-fork /opt/hermes/plugins/fragment-deploy-wait /opt/hermes/plugins/fragment-activity /opt/hermes/plugins/fragment-native-images /opt/hermes/plugins/fragment-ask /opt/hermes/plugins/fragment-checkout > /dev/null

# Ours (layer 2): each of our files at its place in the image, root's, as
# the base's directories they land in are.
FROM scratch AS ours
COPY --from=build /out/ /opt/fragment/bin/
# The check the platform runs after it restores /data, before the gate
# (docs/computers.md): the last hold's copies of Hermes' databases put back,
# then each one's quick_check (hermes-boot's held.rs).
COPY --chmod=755 <<'EOF' /usr/local/bin/computer-check
#!/bin/sh
# The platform runs this after a restore, before the gate (docs/computers.md).
exec /opt/fragment/bin/hermes-boot check-restore
EOF
# A move onto a disk's steps (docs/computers.md, "A move onto a disk"),
# which the platform runs at a sleep: the bridge's (moving.rs), with the
# last hold's database copies put where `check-restore` puts them back.
COPY --chmod=755 <<'EOF' /usr/local/bin/computer-move
#!/bin/sh
exec /opt/fragment/bin/hermes-boot move "$@"
EOF
COPY --from=cli /out/fragment /usr/local/bin/fragment
# Hermes' own CLI, by name, in an agent's terminal (`hermes --version`,
# `hermes config`). Hermes runs its commands from a login shell (`bash -l`,
# its terminal's snapshot; `bash -lic`, a background process), where
# Debian's /etc/profile sets a user's PATH to /usr/local/bin:/usr/bin:/bin:…,
# dropping the image's /opt/hermes/bin, which Hermes puts first. Upstream
# links its other tools into /usr/local/bin (node, npm, python3, rg,
# ffmpeg), not hermes. Hermes' own scheduler is off (decision 38: an
# agent's routines are scheduled records on its own fragment, `fragment
# schedule`), so the shim
# refuses `cron` anywhere among its words, saying what to run instead: a job
# Hermes kept in the container would die at its next restart or sleep.
COPY --chmod=755 <<'EOF' /usr/local/bin/hermes
#!/bin/sh
# Hermes' CLI on a login shell's PATH (images/hermes/Dockerfile).
for word in "$@"; do
  if [ "$word" = cron ]; then
    echo 'hermes cron is off on a Fragment computer: anything later or recurring is a schedule on yourself, which the platform keeps through restarts and sleeps: fragment schedule add --routine "what to do" --chat <chat> --cron "0 * * * *" (fragment schedule --help)' >&2
    exit 2
  fi
done
exec /opt/hermes/bin/hermes "$@"
EOF
# Tunnels are not allowed on a computer (FIN-980): a tunnel exposes its
# owner's accounts and credit to whoever finds the app behind it. The
# image ships none, and `cloudflared` and `ngrok` by name say so and what
# does the job instead, `fragment deploy`: an agent learns the rule when
# it runs one, as some of Hermes' bundled skills tell it to. A nudge, not
# a wall: root can still install a real one.
COPY images/hermes/no-tunnel /usr/local/bin/cloudflared
COPY images/hermes/no-tunnel /usr/local/bin/ngrok
# The computer's Python environment, active in every login shell, as each
# command of Hermes' terminal runs in one (docs/computers.md, "Python in
# our Hermes image"): `python`, `pip` and `uv pip` are its, and what they
# install is kept. The boot makes it (boot/src/python.rs). Its `bin` goes
# first: Debian's /etc/profile sets PATH before it sources this.
COPY <<'EOF' /etc/profile.d/fragment-python.sh
# The computer's Python environment (images/hermes/Dockerfile).
VIRTUAL_ENV=/data/work/python
export VIRTUAL_ENV
PATH="$VIRTUAL_ENV/bin:$PATH"
export PATH
EOF
# On a disk (docs/computers.md, "A disk"), what an agent installs with its
# language's own tool is kept: npm's global prefix, pipx's and uv's tools,
# cargo's and Go's homes, all under /data/work, their programs first on
# PATH. Without a disk they stay the image's, as the save would carry them
# at every sleep. The terminal's commands run in a login shell.
COPY <<'EOF' /etc/profile.d/fragment-disk.sh
# Install prefixes on a computer's disk (images/hermes/Dockerfile).
if [ "$FRAGMENT_DISK" = fpac ]; then
  npm_config_prefix=/data/work/.local
  PIPX_HOME=/data/work/.local/share/pipx
  PIPX_BIN_DIR=/data/work/.local/bin
  UV_TOOL_DIR=/data/work/.local/share/uv/tools
  UV_TOOL_BIN_DIR=/data/work/.local/bin
  CARGO_HOME=/data/work/.cargo
  GOPATH=/data/work/go
  GOBIN=/data/work/.local/bin
  PATH="/data/work/.local/bin:/data/work/.cargo/bin:$PATH"
  export npm_config_prefix PIPX_HOME PIPX_BIN_DIR UV_TOOL_DIR UV_TOOL_BIN_DIR CARGO_HOME GOPATH GOBIN PATH
fi
EOF
# The image's global Node packages (Playwright) for an agent's own
# `require()`, which reads no global folder unless NODE_PATH names it
# (Node's "loading from the global folders").
COPY <<'EOF' /etc/profile.d/fragment-node.sh
# The image's global Node packages (images/hermes/Dockerfile).
NODE_PATH=/usr/local/lib/node_modules
export NODE_PATH
EOF
# The Node that runs Playwright's CLI, `<this> <cli.js> <args>`: Python's
# driver through PLAYWRIGHT_NODEJS_PATH, the global CLI through its
# /usr/local/bin/playwright. Playwright's `install` takes a lock in its
# browsers directory (PLAYWRIGHT_BROWSERS_PATH, root's here: Hermes' store)
# and, as the agent's user, retries it for ten minutes before it fails;
# agents run it from habit and old skills. So, there only, `install` is
# answered at once: for the image's own release, Chromium (or no browser
# named) is installed already, the system Chromium; anything else is
# root's to install. `uninstall` is refused in Hermes' store (below). Every
# other command runs as it is.
COPY --chmod=755 <<'EOF' /opt/fragment/bin/playwright-node
#!/bin/sh
# Playwright's Node, answering an `install` it cannot do (images/hermes/Dockerfile).
browsers="${PLAYWRIGHT_BROWSERS_PATH:-$HOME/.cache/ms-playwright}"
if [ "${2-}" = uninstall ] && [ "$browsers" = /opt/hermes/tools ]; then
  echo "playwright uninstall would remove Hermes' own tools from $browsers; Playwright here has no browser of its own to uninstall." >&2
  exit 1
fi
if [ "${2-}" = install ] && [ -d "$browsers" ] && [ ! -w "$browsers" ]; then
  others="" n=0
  for arg in "$@"; do
    n=$((n + 1))
    [ "$n" -le 2 ] && continue
    case "$arg" in -*|chromium|chromium-headless-shell) ;; *) others="$others $arg" ;; esac
  done
  case "$1" in
  /opt/fragment/python/playwright/driver/package/cli.js|/usr/local/lib/node_modules/playwright/cli.js)
    if [ -z "$others" ]; then
      echo "Playwright's Chromium is installed already: it runs this computer's own Chromium."
      exit 0
    fi ;;
  esac
  echo "playwright install:${others:- this Playwright release's browsers} can only be installed as root here (sudo playwright install${others})." >&2
  exit 1
fi
exec /usr/local/bin/node "$@"
EOF
COPY images/hermes/preload.py /opt/fragment/preload.py
COPY images/hermes/tool_threads.py /opt/fragment/tool_threads.py
COPY images/hermes/dashboard_lazy.py /opt/fragment/dashboard_lazy.py
COPY images/hermes/hook_gate.py /opt/fragment/hook_gate.py
COPY images/hermes/relay_stop.py /opt/fragment/relay_stop.py
COPY images/hermes/start_timing.py /opt/fragment/start_timing.py
COPY images/hermes/deploy_wait.py /opt/fragment/deploy_wait.py
COPY --from=plugin /opt/hermes/plugins/fragment-skill-fork /opt/hermes/plugins/fragment-skill-fork
COPY --from=plugin /opt/hermes/plugins/fragment-deploy-wait /opt/hermes/plugins/fragment-deploy-wait
COPY --from=plugin /opt/hermes/plugins/fragment-activity /opt/hermes/plugins/fragment-activity
COPY --from=plugin /opt/hermes/plugins/fragment-native-images /opt/hermes/plugins/fragment-native-images
COPY --from=plugin /opt/hermes/plugins/fragment-ask /opt/hermes/plugins/fragment-ask
COPY --from=plugin /opt/hermes/plugins/fragment-checkout /opt/hermes/plugins/fragment-checkout
COPY images/hermes/screen /opt/fragment/screen
COPY --from=novnc /novnc/core /opt/fragment/screen/novnc/core
COPY --from=novnc /novnc/vendor /opt/fragment/screen/novnc/vendor

# The base as one layer (S3b, cut i: -0.2 s per warm start against
# upstream's 37 layers and ours), and nothing deleted from it left in a
# lower layer; the image's settings are
# restated, without upstream's VOLUME. Hermes' PM finds its tool store (its
# Python, Node, npm, uv, Chromium) by HERMES_RUNTIME_DIR, and Hermes no
# longer falls back to a system node, npm or uv: unset, both would look in
# /data/hermes/tools. Three differ from upstream's:
# - Hermes' home is /data/hermes, under the only directory a computer
#   keeps, not /opt/data. Hermes and its setup read HERMES_HOME; what still
#   names /opt/data never runs here (main-wrapper.sh, upstream's main
#   program; the dashboard's run, which exits first without
#   HERMES_DASHBOARD) or runs only for root (the `hermes` shim's HOME).
# - Hermes' file tools (write_file, patch) may write its home, its agents'
#   work directories (/data/work, the terminal's cwd since the seam) and
#   /tmp (HERMES_WRITE_SAFE_ROOT, defense in depth: its terminal is not held
#   to it), the last for the scratch an install is made from. /usr/local is not
#   theirs to write: they run as Hermes' user, and root is the terminal's,
#   through sudo.
# - npm's global prefix is /usr/local (npm_config_prefix), as it was before
#   Hermes' PM: its npm's own is its Node's directory in the store, which no
#   PATH names, so `sudo npm install -g` would put a program nowhere an
#   agent runs it from, and write into Hermes' sealed store. Hermes' PM
#   leaves npm_config_* out of its own npm runs.
# Each agent's desktop keeps its data (XDG_DATA_HOME) in Hermes' home's
# ~/.local/share, as its terminal's ~ is Hermes' home, not under its
# profile (upstream's HERMES_BD_DATA_HOME default): the agents are one user
# (decision 44), and what its person installs from a terminal there (their
# Claude Code: docs/computers.md, "Claude Code in our Hermes image") lands
# whole in /data/hermes, never in a profile a removed agent's retirement
# moves aside.
# Lazy installs, which upstream now turns on (into /data/hermes/installs),
# are off: Hermes' managed overlay (security.allow_lazy_installs,
# boot/src/hermes.rs).
# Node's compile cache is kept under /tmp (NODE_COMPILE_CACHE, one directory
# every user may write, each its own inside), never in /data: npm turns it on
# at every start, under TMPDIR, which Hermes points into its home
# (`cache/scratch`), so Hermes' own `npx --version` probes rewrote a file the
# save keeps while the computer was held (docs/computers.md, "What
# changes under the hold"). A cache a start rebuilds.
FROM scratch
COPY --from=hermes / /
ENV PATH="/opt/hermes/bin:/opt/hermes/.venv/bin:/data/hermes/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" \
    PYTHONUNBUFFERED=1 \
    PYTHONDONTWRITEBYTECODE=1 \
    PLAYWRIGHT_BROWSERS_PATH=/opt/hermes/tools \
    HERMES_RUNTIME_DIR=/opt/hermes/tools \
    HERMES_PYTHON=/opt/hermes/.venv/bin/python \
    CC=gcc \
    CXX=g++ \
    npm_config_prefix=/usr/local \
    HERMES_WEB_DIST=/opt/hermes/hermes_cli/web_dist \
    HERMES_TUI_DIR=/opt/hermes/ui-tui \
    HERMES_HOME=/data/hermes \
    HERMES_BD_DATA_HOME=/data/hermes/.local/share \
    HERMES_WRITE_SAFE_ROOT=/data/hermes:/data/work:/tmp \
    XDG_RUNTIME_DIR=/tmp/hermes-runtime \
    NODE_COMPILE_CACHE=/tmp/node-compile-cache \
    SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt \
    REQUESTS_CA_BUNDLE=/etc/ssl/certs/ca-certificates.crt \
    NODE_USE_SYSTEM_CA=1 \
    S6_CMD_RECEIVE_SIGNALS=1 \
    S6_SERVICES_GRACETIME=1000 \
    S6_KILL_GRACETIME=1000 \
    HERMES_CUA_DRIVER_CMD=/usr/local/bin/cua-driver \
    CUA_DRIVER_RS_TELEMETRY_ENABLED=false \
    CUA_DRIVER_RS_UPDATE_CHECK=false \
    FRAGMENT_API=http://api.fragment.internal \
    FRAGMENT_MODEL=http://model.fragment.internal
WORKDIR /opt/hermes
# Every setting of upstream's image is restated, but the two above that
# differ (its PATH's home, read as ours): the build fails on one the
# flatten drops or sets otherwise, as a new base's would be.
RUN env | sort > /tmp/env.now \
 && lost="$(grep -Ev '^(HOME|HOSTNAME|PWD|SHLVL|_|TRACEPARENT|TRACESTATE|HERMES_HOME|HERMES_WRITE_SAFE_ROOT)=' /opt/fragment/upstream.env | sed '/^PATH=/s#/opt/data#/data/hermes#' | grep -vxFf /tmp/env.now || true)" \
 && rm /tmp/env.now \
 && if [ -n "$lost" ]; then printf 'upstream sets what the flatten does not:\n%s\n' "$lost"; exit 1; fi
# SimpleX's core (layer 1b), before ours: a change of ours pulls none of it.
# The bridge's alone (root's, 0700, on no PATH): an agent asked to send
# something over SimpleX found it in /usr/local/bin and began setting up a
# SimpleX of its own (2026-10-26). Its turns from SimpleX are told the
# platform carries their replies (the bridge's note.rs, VIA_SIMPLEX).
COPY --from=simplex --chmod=0700 /simplex-chat /opt/fragment/bin/simplex-chat
RUN /opt/fragment/bin/simplex-chat --version | grep -q 'v7\.0\.0\.12'
COPY --from=ours / /
# The only cloudflared and ngrok on the image's PATH and a login shell's are
# ours, the stand-in, which says what to do instead: the build fails on a
# base that ships either (FIN-980).
RUN for t in cloudflared ngrok; do \
      for d in $(echo "$PATH" | tr : ' ') /usr/local/bin /usr/bin /bin; do \
        [ ! -e "$d/$t" ] || [ "$d/$t" = "/usr/local/bin/$t" ] || { echo "the image ships $d/$t" >&2; exit 1; }; \
      done; \
      "/usr/local/bin/$t" tunnel 2>&1 | grep -q 'publish it with `fragment deploy`' || exit 1; \
    done
# uv by name on every PATH (/usr/local/bin): Hermes' own, the release its
# PM's lock pins, which the boot makes the Python environment with too.
RUN uv="$(/opt/hermes/.venv/bin/python -c 'from pm._uv import _toolchain; print(_toolchain(realize=False)[0])')" \
 && ln -s "$uv" /usr/local/bin/uv && ln -s "$(dirname "$uv")/uvx" /usr/local/bin/uvx \
 && /usr/local/bin/uv --version && /usr/local/bin/uvx --version
# What the boot reads instead of finding it each time: the lean plugin list;
# the image's Chromium, /opt/fragment/bin/chromium
# (regular /usr/bin/chromium from the pinned desktop base, always with the
# flags a container needs and `navigator.webdriver` false: boot/src/hermes.rs);
# and the platform skill every profile has, from the fragment CLI above
# (`fragment skill`: boot/src/skills.rs).
# A link opened on an agent's desktop (a terminal's `claude auth login`
# sign-in, xdg-open) opens in that agent's own Chromium: the desktop's
# default web browser, as Xfce's helper (exo-open reads it), in place of
# Debian's sensible-browser, which names none here, so Xfce asked its person
# which browser to use (FIN-351). It runs what the desktop's Browser icon
# runs (Hermes' `dock_argv`) with the link: a browser already on the
# agent's profile takes it (Chromium's own profile singleton), and
# browser_exec attaches to one it starts.
COPY --chmod=755 <<'EOF' /opt/fragment/bin/desktop-browser
#!/bin/sh
# The desktop's web browser (images/hermes/Dockerfile): the agent's own.
exec /opt/hermes/.venv/bin/python -c '
import os, sys
sys.path.insert(0, "/opt/hermes")
if not os.environ.get("DISPLAY"):
    sys.exit("desktop browser: the desktop is not running; open the link on it")
from tools.bot_desktop import browser
launch = browser.dock_launch()
if launch is None:
    sys.exit("desktop browser: this computer has no Chromium")
os.execv(launch[0], [*browser.dock_argv(*launch), sys.argv[1]])
' "${1:-about:blank}"
EOF
COPY <<'EOF' /usr/share/xfce4/helpers/fragment-browser.desktop
[Desktop Entry]
Version=1.0
Icon=chromium
Type=X-XFCE-Helper
Name=Chromium
StartupNotify=true
X-XFCE-Binaries=/opt/fragment/bin/desktop-browser;
X-XFCE-Category=WebBrowser
X-XFCE-Commands=%B;
X-XFCE-CommandsWithParameter=%B "%s";
EOF
RUN sed -i 's/^WebBrowser=.*/WebBrowser=fragment-browser/' /etc/xdg/xfce4/helpers.rc \
 && grep -qx 'WebBrowser=fragment-browser' /etc/xdg/xfce4/helpers.rc
# It also changes one line of Hermes' browser_exec: the agent's tab on its
# Bot Desktop comes to the front (boot/src/desktop.rs, `front_tabs`), its
# bytecode compiled again here.
RUN /opt/fragment/bin/hermes-boot build-info \
 && /opt/hermes/.venv/bin/python -m compileall -q --invalidation-mode unchecked-hash /opt/hermes/tools/browser_use_cli.py
# Playwright launches the system Chromium, the one the desktop and Hermes'
# browser run (/opt/fragment/bin/chromium: /usr/bin/chromium with a
# container's flags), never a browser of its own: Chrome for Testing fails
# Cloudflare's bot check where the system Chromium passes (Paul's prod
# agent, 2026-10-28). Playwright reads no setting for its browser's path,
# only a launch's `executable_path`; it finds a browser by its release's
# revision under PLAYWRIGHT_BROWSERS_PATH. So the system Chromium is put
# there under those names, as nixpkgs' playwright-driver.browsers puts its
# own Chromium, and a plain `chromium.launch()` (the headless shell's name)
# and `channel="chromium"` (the browser's) both run it. INSTALLATION_COMPLETE
# is Playwright's own mark of an installed browser: `sudo playwright install
# chromium` finds them, FFmpeg's too, and downloads nothing. The build fails unless
# both runtimes print a page with it, Python's on the image's Node (through
# playwright-node).
# PLAYWRIGHT_BROWSERS_PATH is Hermes' tool store, and Playwright's install
# collects every browser-named directory there that no Playwright on the
# computer links: a `sudo playwright install` removed Hermes' own Chrome
# for Testing and its FFmpeg (/usr/local/bin/ffmpeg's). It never collects
# here, under sudo too (sudoers, above); `uninstall`, which collects
# whatever is set, playwright-node refuses there.
ENV PLAYWRIGHT_NODEJS_PATH=/opt/fragment/bin/playwright-node \
    PLAYWRIGHT_SKIP_BROWSER_GC=1
RUN <<'EOF'
set -eu
# the global CLI through Playwright's Node (playwright-node, above)
rm /usr/local/bin/playwright
printf '#!/bin/sh\n# Playwright'"'"'s CLI (images/hermes/Dockerfile).\nexec /opt/fragment/bin/playwright-node /usr/local/lib/node_modules/playwright/cli.js "$@"\n' > /usr/local/bin/playwright
chmod 755 /usr/local/bin/playwright
# the check leaves nothing behind: no compile cache, no headless profile
export NODE_DISABLE_COMPILE_CACHE=1
browsers=/usr/local/lib/node_modules/playwright/node_modules/playwright-core/browsers.json
rev() { /usr/local/bin/node -p "require('$browsers').browsers.find(b => b.name === '$1').revision"; }
# Chromium's two names, and FFmpeg's (which `install chromium` brings, for
# a page's video: the image's own, libvpx's VP8 and MJPEG in it), each where
# Playwright looks on this architecture (its registry's EXECUTABLE_PATHS)
case "$(uname -m)" in
  x86_64) arch=linux64 ;;
  aarch64) arch=linux-arm64 ;;
  *) echo "Playwright's browser directories are named here for x86_64 and aarch64, not $(uname -m)" >&2; exit 1 ;;
esac
for link in "chromium-$(rev chromium)/chrome-$arch/chrome /opt/fragment/bin/chromium" \
  "chromium_headless_shell-$(rev chromium-headless-shell)/chrome-headless-shell-$arch/chrome-headless-shell /opt/fragment/bin/chromium" \
  "ffmpeg-$(rev ffmpeg)/ffmpeg-linux /usr/local/bin/ffmpeg"; do
  at="${link% *}"
  mkdir -p "$PLAYWRIGHT_BROWSERS_PATH/${at%/*}"
  ln -s "${link#* }" "$PLAYWRIGHT_BROWSERS_PATH/$at"
  touch "$PLAYWRIGHT_BROWSERS_PATH/${at%%/*}/INSTALLATION_COMPLETE"
done
cd /tmp
PYTHONPATH=/opt/fragment/python /usr/local/bin/python3 -c '
from playwright.sync_api import sync_playwright
with sync_playwright() as p:
    for channel in (None, "chromium"):
        b = p.chromium.launch(channel=channel)
        pdf = b.new_page().pdf()
        assert pdf.startswith(b"%PDF-") and b.version.startswith("'"$(/usr/bin/chromium --version | sed 's/^Chromium \([0-9.]*\).*/\1/')"'"), (channel, b.version)
        b.close()'
NODE_PATH=/usr/local/lib/node_modules /usr/local/bin/node -e '
require("playwright").chromium.launch().then(async b => {
  const pdf = await (await b.newPage()).pdf();
  await b.close();
  if (pdf.subarray(0, 5).toString() !== "%PDF-") throw new Error("no PDF");
}).catch(e => { console.error(e); process.exit(1); })'
rm -rf /tmp/fragment-chromium-0
EOF
# which build this is, served beside the screen (the platform's upgrade and
# rollback lane reads it through the computer's port): a layer of its own,
# so another build shares the ones above
ARG IMAGE_VERSION=1
RUN echo "$IMAGE_VERSION" > /opt/fragment/screen/version.txt
EXPOSE 6080
ENTRYPOINT ["/opt/fragment/bin/hermes-boot", "pre-init"]
