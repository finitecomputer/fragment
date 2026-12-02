# Self-hosting Fragment on your own machines

This is the operator's playbook for running Fragment on hardware you own:
one or two Apple silicon Mac Studios (or a Linux server), your people
reaching it over a Tailscale tailnet, or over your company network. It
says what to have ready, how to install, how to check each step, what
went wrong when we did it, and how we set a box up for you over a remote
session.

Words used here:

- **The box:** the machine that serves Fragment. On a Mac it is a Linux
  VM (Lima, Debian 13 arm64) running everything below.
- **The node:** celld, our fork of the runtime that runs the cell as
  Cloudflare would ([../self-host.md](../self-host.md), seam 1).
- **A computer:** an agent's own Linux machine, a libkrun microVM on the
  box's sandcastle engine (seam 2). Never Docker.
- **The door:** the identity door, which signs people in through an
  OpenID Connect provider (seam 4). On a tailnet that provider is tsidp.

## Read this first: where this stands (2026-12-02)

**Proven.** On 2026-11-16 and 11-17, two MacBook Airs (M5, 16 GB, macOS
26.4) ran this shape, and Paul used it for real from his own Mac over the
tailnet. The proofs that day:

- sign-in through the door and tsidp took 0.5 s;
- a real model answered;
- an arm64 microVM started in 161 ms (median);
- a file survived the computer's sleep and wake;
- an agent published an app in 47 s;
- the VM rebooted and came back in 46 s with the chat intact.

**Not yet a release.** A box today runs Fragment's dev stack on celld
(`cargo xtask dev --runtime celld --real-agent`), built from source on the
box, with a patch master does not have. There is no install command and
no released binary of celld or sandcastle. The testbed is still up on
2026-12-02, but its checkout is master of 2026-11-16 plus that patch.

### Ready before the first client

Each of these must be done, or knowingly accepted, before we install for a
client. The steps below say where each one bites.

| # | What | Why it matters | State |
|---|---|---|---|
| B1 | **A supported box command.** Master's `xtask dev` names the platform `http://127.0.0.1:8790` and its fragments `*.fragment.localhost`, signs in through its own OpenID Connect fake, and lets apps' jobs fetch the box's private addresses (`egress_local`) | Without the testbed's patch, a box can't serve its own names or sign in through tsidp. With dev's egress, an app's job could reach the box's own loopback services | The patch lives only on the testbed. Land it on master (xtask and devstack only, no cell change), with apps' local egress off |
| B2 | **The code store.** macrofiche keeps apps' source on the box (`--codestore`) | Without it, apps' source lives at code.storage (off the box, an account of the client's) or in dev's fake | Runs on the testbed since 2026-11-17; not on master |
| B3 | **Agents reach the box's own apps.** sandcastle#16 adds the engine's `front_door` | Without it, an agent can't open its own apps or the platform from its computer ("unexpected eof") | Open, not merged; the testbed runs it |
| B4 | **Supervision.** `xtask dev` exits 0 when its node dies (FIN-516) | A unit with `Restart=on-failure` never restarts it | Workaround: `Restart=always` (Step 11) |
| B5 | **Backups.** | The testbed has none | Step 13 is designed, not run |
| B6 | **A reboot with nobody at the Mac.** | Never tested: the testbed's Macs have been up 16 and 58 days | The rehearsal, below |
| B7 | **Certificate renewal.** | The testbed's certificate has no renewal job | Step 7's timer, untested |

## The shape

```
Mac Studio A: the box                        Mac Studio B
macOS                                        macOS
├─ Tailscale (the Mac app)                   ├─ Tailscale
├─ pf: tailnet :443 → :8791, nothing else    ├─ model servers, if local (Metal)
└─ Lima VM "box": Debian 13 arm64, nested    ├─ the backups' first copy
   ├─ nginx: TLS for the box's names         └─ a stopped copy of A's install
   ├─ the stack (one systemd unit)
   │  ├─ celld: the cell, its admin Worker, every Durable Object,
   │  │         R2 and Queues on the VM's own disk
   │  ├─ the identity door      :8804, loopback
   │  ├─ OpenBao                :8802, loopback
   │  └─ macrofiche             :8792, loopback (B2)
   ├─ sandcastle-engine (root): one microVM per computer
   └─ tsidp: its own tailnet node, idp.<tailnet>.ts.net
```

**Two Macs: which runs what (proposed; Paul decides).** Studio A serves.
Studio B runs local models if the client wants them, keeps the backups'
first copy, and holds a stopped copy of A's install to bring up if A dies.

Not a two-node celld fleet yet, for three reasons:

- On two nodes, celld fails over only with `CELLD_DURABILITY=bucket`
  (FIN-517). Every write then waits for the bucket.
- A node whose bucket stalls past its 10 s lease shuts itself down
  (FIN-756). We saw this on the testbed, whose bucket sat on another
  machine across the tailnet. Its node fenced itself 113 times on
  2026-12-02 alone.
- The fleet needs a third machine for the bucket (RustFS, qualified on
  2026-11-13 with conditions).

A single node keeps its leases and data on its own disk, so neither
failure applies. Its risk is that disk, and backups (Step 13) cover it.
Revisit the fleet when FIN-517 and FIN-756 are closed.

## The three paths

| Path | Who reaches the box | State |
|---|---|---|
| **1. Tailnet** | People on the org's Tailscale tailnet | Below in full. Proven on the testbed |
| **2. Private intranet** | People on the company network, no Tailscale | After Path 1: what changes. Not run |
| **3. Public internet** | Anyone | An outline. Not recommended |

## Before you start: the checklist

Send this to the client a week ahead. Every box is a question with one
answer; the "Open questions" at the end are the ones only they or Paul can
answer.

### Hardware

- [ ] **Apple silicon M3 or later** in every Mac that runs computers.
  Check with `sysctl -n machdep.cpu.brand_string`. **An M1 or M2 Mac Studio
  cannot run agents' computers:** they need nested virtualization, which
  Apple offers from M3 and macOS 15 (sandcastle's docs/mac.md, "On an M1
  or M2"). Ask for the exact model before anything else.
- [ ] **macOS 15 or later.** Check with `sw_vers -productVersion`. The
  testbed runs 26.4.
- [ ] **Memory, sized as a fixed pool.** The Linux VM holds what it is
  given, and macOS never gets it back (Gotcha 14). Leave macOS 16 GB and
  give the VM the rest, less what Studio B's models need if they run on A.
  - The engine admits a computer by its declared 6 GiB against its
    `memory_mib_max`. A Hermes agent uses about 0.7 GB idle and 2.1 GB
    with its browser open.
  - So `memory_mib_max` divided by 6 GiB is how many agents can be awake
    at once. The testbed set it above its VM's memory, which made the
    VM's real memory the limit: nine idle agents fitted an 8 GiB VM, and
    the tenth timed out. Overcommitting has no safety net yet: celld's
    "sleep the idlest computer under pressure" (celld#26) is not merged.
  - Start with `memory_mib_max` at the VM's memory less 8 GiB. Plan 3 GB
    per awake agent and one in three awake at peak. Validate on the
    client's first Studio: no one has measured past nine agents.
- [ ] **Disk.** The VM's disk is a sparse file; give it at least 500 GiB.
  - The testbed's 100 GiB VMs are 75% and 89% full after two weeks.
  - The image builder alone keeps a 64 GiB cache, collected at 44 GB.
  - Plan 20 GB per person beyond that.
- [ ] **Wired Ethernet** for both Macs, and a **UPS** for each. A power cut
  is a reboot (Gotcha 8).

### Power, sleep and reboots (each Mac)

- [ ] **Never sleeps.** On 2026-11-17 a testbed Mac slept when its lid
  closed. Its node lost its lease and stopped; the site was back about 5
  minutes after it woke. Step 0 sets `pmset`.
- [ ] **Starts after a power failure** (`autorestart`, Step 0).
- [ ] **Automatic macOS updates off.** They reboot. Update by hand, in a
  window, with a backup first.
- [ ] **FileVault and login after a reboot: decide one.**

  | | Unattended reboot | Data at rest |
  |---|---|---|
  | FileVault off, automatic login of the `fragment` user | Comes back by itself | Not encrypted |
  | FileVault on | Planned: `sudo fdesetup authrestart` comes back by itself. Unplanned (a power cut, a panic): waits at the unlock screen for a person | Encrypted |

  The VM starts at the `fragment` user's login (Step 11). With neither,
  every reboot needs a person to log in. Recommended: FileVault on, a UPS,
  and `fdesetup authrestart` for planned reboots. That is Paul's bar:

  > "we have to own that HARD for self-hosted version. we are
  > cloudflare, let's act like it for everything that could put user
  > data at risk." (Paul, 2026-11-11)

- [ ] **A dedicated macOS admin user, `fragment`,** which owns and runs the
  VM. Not anyone's personal account.

### Network: Tailscale

- [ ] **The org's own tailnet,** on a plan that covers its people.
- [ ] **Every person's devices on it,** signed in with an identity whose
  login is a real email at the org's domain. The door refuses a login it
  can't read as a mailbox: a GitHub login (`user@github`) can't sign in
  (Gotcha 22).
- [ ] **MagicDNS on and HTTPS certificates on** (admin console, DNS).
  tsidp serves `https://idp.<tailnet>.ts.net` with a Tailscale
  certificate. Certificates are public record (Certificate Transparency),
  so the tailnet's name is too.
- [ ] **Both Macs on the tailnet, key expiry disabled** for both and for
  the `idp` node. A node key expires after 180 days by default, and the
  box then drops off the tailnet.
- [ ] **Studio A's tailnet address kept** (100.x). Public DNS points at it
  (below). Removing and re-adding the Mac gives it a new one; the admin
  console can pin it.
- [ ] **Access rules (grants):** people reach Studio A on 443 only; admins
  reach both Macs on 22 and 5900; Studio A may register clients at tsidp
  (Step 9). The testbed ran an allow-all policy, which left pf as its only
  guard (Gotcha 11).

### Names, DNS and TLS

- [ ] **A domain used only by the box,** or a subdomain delegated to its
  own zone. Its DNS host needs an API token that lego supports, limited
  to that one zone. Paul bought a domain just for the testbed. The box
  keeps the token for renewals, so never give it the org's main zone.
- [ ] **Three names**, each a DNS-only A record (no proxying, TTL 300) to
  Studio A's tailnet address. A public record pointing at a 100.x address
  is reachable only from the tailnet.

  | Name | What | Example |
  |---|---|---|
  | The platform | sign-in, chats, the shell | `chat.example.net` |
  | The door | the identity door | `door.example.net` |
  | Fragments | each app, `<name>.<suffix>` | `*.apps.example.net` |

  Keep the door outside the fragment suffix. The testbed put it at
  `door.<suffix>`, where an app whose public address is `door` would
  never be reached.
- [ ] **One Let's Encrypt certificate** for the three names (Step 7).
  Wildcards need the DNS-01 challenge. Tailscale's own names can't serve
  fragments: ts.net has no wildcard certificates and no subdomains of a
  node (Gotcha 17).
- [ ] **Optional, stronger isolation:** fragments on a second registrable
  domain, as finite.chat's are on finite.place. One domain is allowed, at
  weaker isolation (docs/cloudflare-v1.md, decision 5).

### Sign-in

- [ ] **The email domains to vouch for.** tsidp sends no
  `email_verified`, so the door vouches for the logins' domains it is
  told to (`vouched_domains`).
- [ ] **The first operator:** the email of the org's admin, who can wipe
  people, grant credit and read the operators' page.

### Secrets

None of these goes in chat or email. Hand them over through a password
manager's share, and keep offline copies of the ones marked.

| Secret | Who makes it | Where it lives on the box | Offline copy |
|---|---|---|---|
| The DNS API token | The client | A file, 0600, for renewals | |
| The model key | The client (or Finite, for Finite Private) | A file, 0600 (`FRAGMENT_DEV_MODEL_KEY_FILE`) | |
| A code.storage org key | The client, only without macrofiche (B2) | `codestorage.*` | |
| The host secret | The stack, at its first start | `target/devstack/host-secret` | **Yes:** it seals every person's Vault. Lose it, lose their secrets |
| OpenBao's state and seal key | The stack | `target/devstack/openbao-8802/` | **Yes** |
| The operator key | The stack | `target/devstack/operator-key` | **Yes** |
| The door's secret and its client's secret | The stack | `target/devstack/` | |
| tsidp's client secret for the door | Step 9's registration | A file, 0600 | |
| The backups' passphrase | The client | Step 13's tool | **Yes** |
| The `fragment` user's macOS password | The client | | |

### Models

> "we just need a way to point at local models as desired by the
> self-hoster. we don't need to carry whisper specifically as product
> code" (Paul, 2026-11-24)

- [ ] **Where text runs: decide.**
  - Hosted and private: Tinfoil's confidential inference, or Finite
    Private, which runs on Tinfoil. Either needs a key.
  - Local: OpenAI-compatible servers on Studio B (llama.cpp's server,
    MLX, LM Studio, Ollama), priced at zero.
  - A mix.
- [ ] **Every slot named:** `cheap`, `medium`, `fallback`, `vision`, any
  Deep a tier names, `embeddings` and `transcription`
  ([../../deploy/example.jsonc](../../deploy/example.jsonc) shows each
  shape). A slot left out, or left on `workers_ai`, answers from dev's
  Workers AI fake, which echoes. Agents then get nonsense instead of an
  error (Gotcha 20).
- [ ] **Private routes marked `"private": true`.** A deployment with any
  private route transcribes only on a private slot, or refuses the memo
  (FIN-750).
  - Tinfoil's Whisper costs $0.01 a request.
  - It invents words on silence ("Thank you."): Workers AI's filter isn't
    there.
- [ ] **Told the client what no box has:** AI images, video and decisions
  in jobs, drawn icons, preview cards ([../self-host.md](../self-host.md),
  "Not on self-host at all").

### Backups

- [ ] **Where:** Studio B over the tailnet, and an encrypted copy off
  site.
- [ ] **A restore drill before go-live** (Step 13).

### Remote access for us

- [ ] **The tailnet:** invite our admins as users, or share the two Macs
  to our tailnet (Tailscale's node sharing). Sharing reaches those two
  machines and nothing else of theirs.
- [ ] **SSH:** macOS Remote Login on for `fragment`, with our public key in
  its `~/.ssh/authorized_keys`. Not Tailscale SSH: the Mac app's variants
  don't run a Tailscale SSH server.
- [ ] **Screen Sharing** on, reached over the tailnet only: for
  approvals, the login window and anything SSH can't do.
- [ ] **A person at the Macs for the first hour:** some macOS approvals
  ignore remote clicks (Gotcha 9).

## Path 1: tailnet, step by step

Each step says what to run and how to check it. "Testbed" marks what ran
on 2026-11-16 or 11-17. Steps 0 and 1 are on each Mac; the rest are on
Studio A unless they say otherwise. Inside the VM, commands run as the
`fragment` user (`limactl shell box`), with sudo where shown.

`~/fragment-box` is two folders: one on the Mac (Lima, in Steps 2 and
11), and one in the VM for everything else. Nothing of the Mac's is
shared into the VM. In the VM, make its secrets folder first:
`install -d -m 0700 ~/fragment-box/secrets`.

### Step 0. macOS (each Mac; a person at the Mac)

```sh
sysctl -n machdep.cpu.brand_string   # Apple M3, M4, M5 ... (not M1 or M2)
sw_vers -productVersion              # 15.0 or later
sudo pmset -a sleep 0 disksleep 0 powernap 0 autorestart 1 womp 1
pmset -g | egrep 'sleep|autorestart|womp'
fdesetup status                      # matches the FileVault decision
```

In System Settings:

- General > Software Update > Automatic Updates: "Install macOS updates"
  off.
- General > Sharing: Remote Login on, for `fragment` only; Screen Sharing
  on. Use Settings, not `systemsetup -setremotelogin`, which needs Full
  Disk Access for the terminal.
- Network > Firewall: off, or on with `limactl` allowed (Gotcha 9). The
  testbed's is off; pf and the tailnet's rules guard the box.
- Users & Groups: automatic login of `fragment`, if FileVault is off.

**Check:** `pmset -g` shows `sleep 0` and `autorestart 1`; Remote Login
answers from another machine on the LAN.

### Step 1. Tailscale (each Mac; a person at the Mac)

Install Tailscale's Standalone variant from tailscale.com (the testbed
runs 1.104.7). macOS asks to allow its system extension and its VPN
configuration: click Allow at the Mac. Log in as the org's admin.

In the admin console:

- disable key expiry for the Mac;
- note its tailnet address;
- tag it if the access rules use tags.

```sh
/Applications/Tailscale.app/Contents/MacOS/Tailscale status
/Applications/Tailscale.app/Contents/MacOS/Tailscale ip -4      # Studio A's goes in DNS
```

**Check:** from one of our machines, `ssh fragment@<the Mac's MagicDNS
name> true` exits 0.

### Step 2. The Linux VM (Studio A)

Lima from its release tarball, checked, kept under the `fragment` user's
home. No Homebrew and no sudo. Keep it out of Desktop and Documents
(Gotcha 9).

```sh
mkdir -p ~/fragment-box/lima && cd ~/fragment-box
V=2.2.1      # the testbed's; pin the one you rehearsed
curl -fLO https://github.com/lima-vm/lima/releases/download/v$V/lima-$V-Darwin-arm64.tar.gz
curl -fLO https://github.com/lima-vm/lima/releases/download/v$V/SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS
tar -xzf lima-$V-Darwin-arm64.tar.gz -C lima
export LIMA_HOME=~/fragment-box/lima-home PATH=~/fragment-box/lima/bin:$PATH
```

`~/fragment-box/box.yaml`, with `TAILNET_IP` replaced by Studio A's
address. The image is pinned by digest, the same pin as sandcastle's
docs/mac.md. Nothing of the Mac's is shared in, and only the front door's
port leaves the VM (Gotcha 12):

```yaml
minimumLimaVersion: "2.0.0"
vmType: vz
nestedVirtualization: true
cpus: 16              # leave macOS 2 or more
memory: "96GiB"       # the fixed pool: the Mac's memory less 16 GB for macOS
disk: "600GiB"        # sparse
images:
  - location: "https://cloud.debian.org/images/cloud/trixie/20261001-2618/debian-13-genericcloud-arm64-20261001-2618.qcow2"
    arch: "aarch64"
    digest: "sha512:d8470b8c6c38fead046c794b5800a5a7b96672d5bcf543cc230ceb0c4b8ace05ed341a0c8928045422243fde26b2f1f2f58e99244c65709ffda2e3d4b674dd5a"
mounts: []
containerd:
  system: false
  user: false
portForwards:
  - guestPort: 8791
    hostIP: "TAILNET_IP"
    hostPort: 8791
  - guestPortRange: [1, 65535]
    guestIP: "0.0.0.0"
    ignore: true
  - guestPortRange: [1, 65535]
    guestIP: "127.0.0.1"
    ignore: true
```

```sh
limactl start --name=box --tty=false ./box.yaml
limactl shell box -- ls -l /dev/kvm          # crw-rw---- 1 root kvm ...
limactl shell box -- sudo dmesg | grep -i kvm   # VHE mode initialized
```

**Check:** `limactl list` says `box` is Running, and `/dev/kvm` exists.
No `/dev/kvm` means no nested virtualization: an M1 or M2, or macOS older
than 15. Testbed: Lima 2.2.1, Debian 13 on vz, nested KVM, both Macs.

### Step 3. The VM's base

```sh
sudo apt-get update
sudo apt-get install -y build-essential git curl ca-certificates e2fsprogs nftables openssl \
  clang lld pkg-config libssl-dev nginx jq
echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf
sudo modprobe vhost_vsock
cat /sys/kernel/mm/transparent_hugepage/enabled   # [always] madvise never: keep it (Gotcha 15)
```

Rust, pinned, as sandcastle's docs/mac.md step 5 installs it (rustup-init
by its published SHA-256, then the box's toolchain), with
`wasm32-unknown-unknown` added and `worker-build` 0.8.5:

```sh
rustup target add wasm32-unknown-unknown
cargo install worker-build --version 0.8.5 --locked
```

**Check:** `clang --print-targets | grep wasm32` lists it; `rustc -V`
prints the pinned toolchain.

### Step 4. The sandcastle engine

Follow sandcastle's docs/mac.md (github.com/finitecomputer/sandcastle,
branch `node`) steps 4 to 6 in the VM: build sandcastle from `node`, and
libkrun and libkrunfw at its pins, install them root-owned under
`/opt/sandcastle`, and run the engine as a systemd unit. Skip its step 7:
celld talks to the engine's socket itself, and no sandcastle node dials
anything.

Differences in `/etc/sandcastle/engine.json`:

- `client_uid` and `client_gid`: the `fragment` user's in the VM (Lima
  gives it the Mac's uid, e.g. 501).
- `memory_mib_max`: the computers' budget (checklist, Memory).
- `front_door`, once B3 lands: the box's names on 443 go to nginx in the
  VM, TLS end to end.

  ```json
  "front_door": { "hosts": ["chat.example.net", "door.example.net", "*.apps.example.net"],
                  "ports": { "443": "127.0.0.1:443" } }
  ```

**Check:**

- `journalctl -u sandcastle-engine -n 5` says `serving on
  /var/lib/sandcastle/engine.sock`;
- the driver's `boot --n 5` reports `start_to_ready_ms`, and `exec`
  says `"pass": true` (docs/mac.md step 6).

Testbed: an arm64 busybox microVM started in 161 ms, median.

### Step 5. celld

From the fork's `selfhost` line, which has the admin Worker's
`script_name` bindings (finitecomputer/celld#35) and the Cache API (#38).
A celld without #35 refuses to start the cell and its admin together.
celld links our own V8 build, pinned per target. On arm64 Linux, name the
target's pin:

```sh
git clone -b selfhost https://github.com/finitecomputer/celld ~/src/celld && cd ~/src/celld
git log -1 --format='%h %cs'     # note it: the rollback names this
cargo --config .cargo/aarch64-unknown-linux-gnu.toml build --release --locked -p celld
install -D -m 0755 target/release/celld ~/fragment-box/bin/celld-$(git rev-parse --short HEAD)
ln -sfn celld-$(git rev-parse --short HEAD) ~/fragment-box/bin/celld
```

**Check:** `~/fragment-box/bin/celld --version` prints `celld 0.6.3 (V8
15.8.62.31-rusty)` or the fork's newer pin. A build that stops with "no
pinned V8 archive for aarch64-unknown-linux-gnu" forgot the `--config`.

### Step 6. Fragment's checkout

```sh
git clone https://github.com/finitecomputer/fragment ~/src/fragment && cd ~/src/fragment
git checkout <the master commit we rehearsed>
```

Until B1 and B2 land, this step needs the testbed's patch, so it can't
run from master alone.

**The box's state lives inside this checkout:**

- `cell/.celld/dev/` holds every person's data, apps' data and
  computers' saves;
- `target/devstack/` holds the host secret, OpenBao and the operator key.

Never run `cargo xtask dev --clean`, `cargo clean` or `git clean` here
(Gotcha 2).

**Check:** `cargo xtask build --dev` finishes.

### Step 7. Names, DNS and the certificate

1. Create the three A records first, before anyone looks the names up.
   A name looked up too early is cached as missing for the zone's
   negative TTL: an hour for the testbed's domain.
2. Get the certificate with lego 5 (5.8.2 on 2026-12-02), from its
   release tarball, checked against its `checksums.txt`. Ask the zone's
   own name servers, so no cached answer slows the challenge. The token
   stays in a file: every lego provider's variable takes a `_FILE`
   suffix.

   ```sh
   # the DNS host's token, by its file: Cloudflare's, here
   export CF_DNS_API_TOKEN_FILE=~/fragment-box/secrets/dns-token
   lego run --accept-tos --email <the client's admin> --dns cloudflare \
     --dns.resolvers <the zone's name server>:53 --path ~/fragment-box/lego \
     -d chat.example.net -d door.example.net -d '*.apps.example.net'
   sudo install -D -m 0644 ~/fragment-box/lego/certificates/chat.example.net.crt /etc/nginx/fragment/fullchain.pem
   sudo install -D -m 0600 ~/fragment-box/lego/certificates/chat.example.net.key /etc/nginx/fragment/key.pem
   ```

3. Renew it on a timer: a systemd timer, daily, running the same `lego
   run` with `--renew-days 30` (it renews only when due), then installing
   the files again and reloading nginx. The testbed has no such timer
   (B7).

**Check:**

- `dig +short chat.example.net @1.1.1.1` prints Studio A's 100.x;
- `openssl x509 -in /etc/nginx/fragment/fullchain.pem -noout -enddate
  -ext subjectAltName` names all three;
- `systemctl list-timers | grep lego` shows the renewal.

### Step 8. The front door

**nginx in the VM**, `/etc/nginx/conf.d/fragment.conf`. The testbed's,
with its names. The stack trusts the forwarded host and scheme, so nginx
replaces both on every request:

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' close; }
proxy_http_version 1.1;
proxy_set_header Host $http_host;
proxy_set_header X-Forwarded-Host $http_host;
proxy_set_header X-Forwarded-Proto https;
proxy_set_header X-Forwarded-For $remote_addr;
proxy_set_header CF-Connecting-IP $remote_addr;     # 127.0.0.1 behind Lima: Gotcha 10
proxy_set_header Upgrade $http_upgrade;
proxy_set_header Connection $connection_upgrade;
proxy_buffering off;
proxy_request_buffering off;
proxy_read_timeout 3600s;
proxy_send_timeout 3600s;
client_max_body_size 200m;
ssl_certificate /etc/nginx/fragment/fullchain.pem;
ssl_certificate_key /etc/nginx/fragment/key.pem;
ssl_protocols TLSv1.2 TLSv1.3;
server {   # the platform and its fragments
    listen 8791 ssl default_server;
    listen 127.0.0.1:443 ssl default_server;
    http2 on;
    server_name chat.example.net *.apps.example.net;
    location / { proxy_pass http://127.0.0.1:8790; }
}
server {   # the identity door
    listen 8791 ssl;
    listen 127.0.0.1:443 ssl;
    http2 on;
    server_name door.example.net;
    location / { proxy_pass http://127.0.0.1:8804; }
}
```

**The box's own calls go to itself.** The cell calls the door, and
computers reach the platform through the engine's `front_door`. So in the
VM, the names resolve to loopback, where nginx also listens on 443:

```sh
echo '127.0.0.1 chat.example.net door.example.net' | sudo tee -a /etc/hosts
```

**On the Mac, pf** sends the tailnet's 443 to Lima's forward on 8791, and
lets nothing else in. `/etc/pf.anchors/fragment-box`, with Studio A's
address:

```
rdr inet proto tcp from any to TAILNET_IP port 443 -> TAILNET_IP port 8791
pass in quick on lo0 proto tcp from any to any port 8791
pass in quick proto tcp from 100.64.0.0/10 to TAILNET_IP port 8791
block drop in quick proto tcp from any to any port 8791
```

A LaunchDaemon, `/Library/LaunchDaemons/chat.finite.fragment-box-pf.plist`,
loads it at every boot. Its program is `/bin/sh -c 'sleep 20; /sbin/pfctl
-a com.apple/fragment-box -f /etc/pf.anchors/fragment-box; /sbin/pfctl
-E'`, with `RunAtLoad` true. The testbed's runs the same, proven.

Load nginx's new configuration, and pf's for the first time:

```sh
sudo nginx -t && sudo systemctl restart nginx                 # in the VM
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-box-pf.plist   # on the Mac
```

**Check:**

- `sudo pfctl -a com.apple/fragment-box -s nat` on the Mac shows the
  `rdr` line;
- from a tailnet device, `curl -sS -o /dev/null -w '%{http_code}\n'
  https://chat.example.net/` prints 502 before the stack runs (nginx
  answering, TLS verified) and 200 after Step 11;
- from the LAN, the Mac's LAN address refuses 443 and 8791.

### Step 9. Sign-in: tsidp and the door

> "OIDC everywhere, with tsidp as the tailnet default" (Paul, 2026-11-11)

**tsidp** runs in the VM as its own tailnet node, `idp`, from its release
binary checked against its `checksums.txt`. The testbed runs v0.0.18; a
newer one is untested. Give it a state directory and a systemd unit
(`tsidp -dir /var/lib/tsidp -hostname idp`, `Restart=always`). At its
first start it prints a login link, or it takes an auth key from a file
(`TS_AUTHKEY_FILE`).

In the admin console:

- approve the `idp` node;
- disable its key expiry;
- add a grant that lets Studio A register clients (tsidp's README,
  "Application capabilities"):

```hujson
{ "src": ["<Studio A, by tag or address>"], "dst": ["<the idp node>"],
  "app": { "tailscale.com/cap/tsidp": [{ "allow_dcr": true, "users": ["*"], "resources": ["*"] }] } }
```

**Register the door** at tsidp, by dynamic client registration, from the
VM. Its redirect is the door's callback. Keep the secret in a file:

```sh
umask 077
curl -sS --fail-with-body -H 'content-type: application/json' \
  -d '{"client_name":"Fragment","redirect_uris":["https://door.example.net/oidc/callback"],"grant_types":["authorization_code"],"response_types":["code"],"token_endpoint_auth_method":"client_secret_basic"}' \
  https://idp.<tailnet>.ts.net/register > /tmp/dcr.json
jq -r .client_secret /tmp/dcr.json > ~/fragment-box/secrets/tsidp-client-secret
jq -r .client_id /tmp/dcr.json; rm /tmp/dcr.json
```

The box command (B1) then names:

- the provider: tsidp's issuer `https://idp.<tailnet>.ts.net`, that
  client id and its secret's file;
- the door's public URL;
- the vouched domains.

On the testbed these were `TESTBED_OIDC_ISSUER`,
`TESTBED_OIDC_CLIENT_ID`, `TESTBED_OIDC_CLIENT_SECRET_FILE`,
`TESTBED_DOOR_URL` and `TESTBED_VOUCHED_DOMAINS`. The door, its client at
the platform and its secrets are the stack's, made at its first start
([../self-host.md](../self-host.md), seam 4).

**Check:**

- `curl -s https://idp.<tailnet>.ts.net/.well-known/openid-configuration
  | jq -r .issuer` prints the issuer, from the VM;
- Step 12's sign-in.

Testbed: sign-in in 0.5 s.

### Step 10. Models

A deployment config whose `models` block names every slot (checklist,
Models), as `~/fragment-box/models.jsonc`, and the model key in
`~/fragment-box/secrets/model-key` (0600).

The box command (`--real-agent --models`) checks the block as a deploy
does:

- Each `base_url` is https on a host name, with no port. A loopback or
  LAN address is refused (xtask/src/dev_agent.rs, `models_of`). Only
  `FRAGMENT_MODELS_FILE` takes `http://127.0.0.1`, and it runs no Hermes.
- Each slot's `key` is a secret's name, not a path. Dev binds the one
  key file's value to every slot.
- Each slot on your own server names its `price` (zero, say). A model the
  price book doesn't know, with no price, is refused.

So a model server of the client's own gets an https name the VM can
reach. The way proposed here is not yet run: nginx in the VM serves
`models.example.net` and proxies it on.

1. Add `-d models.example.net` to Step 7's certificate.
2. Add `models.example.net` to the VM's `/etc/hosts` line (Step 8).
3. Add an nginx `server` for it, listening on `127.0.0.1:443`, whose
   `proxy_pass` is the model server:
   - on Studio A itself: `http://host.lima.internal:<port>`, the Mac as
     the VM sees it;
   - on Studio B: `http://<B's MagicDNS name>:<port>`, over the tailnet,
     which encrypts it. Studio B's server listens on its tailnet address
     only.

No public DNS record is needed: only the VM resolves the name. The
testbed reached a Whisper server on its Mac through a celld change Paul
closed (#1318), so this path is new.

**Check:** each server answers from the VM. The key goes in curl's
config on standard input, never on its command line:

```sh
printf 'header = "Authorization: Bearer %s"\n' "$(cat ~/fragment-box/secrets/model-key)" \
  | curl -sS -K - https://<its host>/v1/models | jq -r '.data[].id'
```

### Step 11. The stack as a service

**In the VM:** `/etc/systemd/system/fragment-box.service`, the testbed's
unit with its names changed:

```ini
[Unit]
Description=Fragment box (celld, the identity door, agents on sandcastle)
After=network-online.target sandcastle-engine.service nginx.service tsidp.service
Wants=network-online.target sandcastle-engine.service

[Service]
User=fragment
Group=fragment
ExecStart=/home/fragment.guest/fragment-box/run.sh
# xtask dev stops its node and its computers on SIGINT, across its group
KillMode=control-group
KillSignal=SIGINT
TimeoutStopSec=90
# Always, not on-failure: xtask dev exits 0 when its node dies (FIN-516)
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

`run.sh` sets the node's settings and runs the stack. Until B1 lands, the
platform's names and the door come from the testbed's patch:

```sh
#!/bin/bash
set -euo pipefail
. "$HOME/.cargo/env"
cd "$HOME/src/fragment"
export CELLD_BIN=$HOME/fragment-box/bin/celld
export CELLD_CONTAINER_ENGINE=krun:/var/lib/sandcastle/engine.sock
export FRAGMENT_DEV_MODEL_KEY_FILE=$HOME/fragment-box/secrets/model-key
# B1: the platform's URL, the fragments' suffix, the door and its provider
exec cargo xtask dev --runtime celld --real-agent --models "$HOME/fragment-box/models.jsonc"
```

```sh
chmod 0700 ~/fragment-box/run.sh
sudo systemctl daemon-reload && sudo systemctl enable --now fragment-box
```

The first start builds the Hermes image in the engine's builder, with no
Docker: 449 s cold on our x86 box, slower nested on a Mac. Later starts
take about a minute.

**On the Mac:** a LaunchAgent for the `fragment` user,
`~/Library/LaunchAgents/chat.finite.fragment-box-vm.plist`, the
testbed's. It runs `limactl start box --foreground --tty=false` with
`LIMA_HOME` set, and `RunAtLoad` and `KeepAlive` true, so a VM that exits
is started again. Testbed: a killed Lima host agent was back in 34 s. A
LaunchAgent runs only once `fragment` is logged in (the checklist's
FileVault decision; Gotcha 8).

**Check:**

- `systemctl is-active sandcastle-engine nginx tsidp fragment-box` prints
  `active` four times;
- `journalctl -u fragment-box | grep -c SELF-FENCE` prints 0, and stays
  0 (Gotcha 3);
- https://chat.example.net/ answers 200 from a tailnet device.

### Step 12. First sign-in and a smoke test

From a person's laptop on the tailnet:

1. Open https://chat.example.net, sign in: tsidp, then the door, then
   the platform.
2. Make an agent. It answers on the real model.
3. Its computer says `uname -m` is `aarch64`.
4. It writes a file. The file is still there after the computer sleeps
   and wakes.
5. It publishes an app, and the app opens at `https://<name>.apps.example.net`.
6. A voice memo transcribes, if a transcription slot is named.
7. The CLI works: `fragment login --host https://chat.example.net`.
8. The iOS app works with the server's address typed in. Release builds
   need the public certificate, which Step 7 gives.
9. The operator key works: `fragment --host https://chat.example.net
   operator ... --key-file .../operator-key`.

**Check:** every item above, with the client's admin watching. Note the
times.

### Step 13. Backups (designed, not run: B5)

**What to keep:**

- the node: `cell/.celld/dev/`;
- `target/devstack/`: host secret, OpenBao, operator key, door secrets;
- macrofiche's state (B2);
- `/etc/nginx/fragment/` and lego's directory;
- `/var/lib/tsidp/`;
- `/etc/sandcastle/engine.json`;
- the box's files: `~/fragment-box/` (models, run.sh, secrets) and the
  units;
- which commits of fragment, celld and sandcastle run.

**How:**

1. Nightly, at a quiet hour, stop the stack (`systemctl stop
   fragment-box`). Awake agents restart from their last save.
2. Copy with an encrypting backup tool (restic, pinned) to Studio B and to
   the off-site copy.
3. Start the stack again. A few minutes of downtime.

Never copy a running node's files: SQLite under celld is not consistent
mid-write.

**Check:** the tool lists the night's snapshot. Before go-live, and then
monthly, restore the latest into a scratch VM on Studio B and sign in
there.

## Day two

**Health, each day** (or a script that mails the client):

```sh
journalctl -u fragment-box --since -1d | grep -c SELF-FENCE   # 0
systemctl show fragment-box -p NRestarts                       # flat
df -h /                                                        # under 70%
free -m                                                        # the VM's memory
openssl x509 -in /etc/nginx/fragment/fullchain.pem -noout -enddate
```

The testbed on 2026-12-02 shows why: 320 restarts in 15 days, its disks
75% and 89% full, and no renewal job.

**Upgrades.**

1. Take a backup.
2. Move the checkout to a master commit we have rehearsed, and rebuild
   celld only when the fork moved.
3. Restart the stack. Watch the first sign-in and the SELF-FENCE count.
4. Swap the engine only with no computer running: a restarted engine ends
   every awake computer (FIN-520).

**Rollback.**

- Keep the previous binaries (`celld-<sha>`, the engine's `.prev`) and
  the previous commit.
- Stored rows stay readable across releases ([../MODEL.md](../MODEL.md)),
  but going back across a schema step is not promised. Restore the
  backup instead.

**When a Mac reboots:**

| | Comes back by itself? |
|---|---|
| Tailscale | Yes (its system extension). Untested before login (B6) |
| pf | Yes, the LaunchDaemon |
| The VM | Only once `fragment` is logged in (the FileVault decision) |
| Lima's forward on the tailnet address | Unknown if Tailscale is not up yet (B6) |
| The engine, nginx, tsidp, the stack | Yes, enabled units in the VM |
| Computers | Each restarts from its last save: a node that starts reaps what it left ([../self-host.md](../self-host.md), seam 2) |
| The first agent turn | About 2 minutes, cold caches; then about 3 s |

## Gotchas

Each one is something we hit, with what to do.

### Data

1. **An M1 or M2 Mac can't run computers.** There is no nested
   virtualization, so the VM has no `/dev/kvm`. Check the chip before
   anything else.
2. **The box's state lives in its checkout.** `xtask dev --clean`
   deletes the node's data, the code store's and OpenBao's. `cargo clean`
   deletes the host secret, which seals every person's Vault. `git clean
   -fdx` takes both. None of these is ever run on a box. Upgrades are a
   checkout of a commit, nothing more.
3. **A node fences itself when its lease can't be written within 10 s**
   ("SELF-FENCE: node lease not renewed within TTL", exit 3).
   - Seen 2026-11-16: a 4.3 GB copy inside the testbed's bucket made it
     answer 503, the node fenced, and the site was down 56 minutes.
   - Seen 2026-12-02: 113 fences in one day, against a bucket across the
     tailnet on a busy machine.
   - Do: keep a single node's store on the VM's own disk; never copy big
     objects in a live bucket; count fences every day; `Restart=always`
     brings it back (FIN-756).
4. **`xtask dev` exits 0 when its node dies** (FIN-516). A unit with
   `Restart=on-failure` leaves the site down. Use `Restart=always`.
5. **Backups don't exist until Step 13 runs and a restore is proven**
   (B5).

### Reboots, sleep and macOS

6. **A sleeping Mac takes the box down.** A closed lid, a `pmset` typo,
   or the Energy settings: Step 0 sets them, and `pmset -g` checks them.
7. **Automatic macOS updates reboot.** Turn them off; update by hand.
8. **A reboot brings back only what doesn't need a login.**
   - The VM is a LaunchAgent: no login, no Fragment.
   - FileVault holds the Mac at its unlock screen after an unplanned
     reboot.
   - Lima's forward binds the Mac's tailnet address, which may not exist
     yet when the VM starts.
   - None of this has been tested on a real reboot (B6). The rehearsal
     reboots on purpose.
9. **Some macOS approvals need a person at the Mac.**
   - Tailscale's system extension and VPN configuration need a click
     there; macOS may ignore clicks from Screen Sharing.
   - `systemsetup` needs Full Disk Access for the terminal; use System
     Settings instead.
   - With the application firewall on, a prompt to let `limactl` accept
     connections waits for a click nobody sees, and the front door stays
     shut. Allow `limactl` or keep the firewall off.
   - A VM under Desktop or Documents triggers privacy prompts. Keep it
     under `~/fragment-box`.

### Tailscale and the network

10. **Behind Lima's forward, every client is 127.0.0.1.** nginx sets
    `CF-Connecting-IP` from it, so every CLI sign-in ask shares one rate
    bucket ([../self-host.md](../self-host.md), note 48). Measured on the
    testbed on 2026-12-02: 2,000 of 2,000 requests. Candidate fix, to
    rehearse: `tailscale serve --tcp 443 --proxy-protocol 2` in front of
    nginx, which passes on the peer's address. It was proven on Linux in
    the tailnet spike (2026-11-12); not run on a Mac.
11. **The box's internal listeners have no authentication.** These are
    celld's operator API, OpenBao (loopback), the stack's fakes, and the
    door's port. Forward only 8791 out of the VM, keep pf's block, and
    write tailnet rules that reach 443 alone. The testbed's tailnet was
    allow-all, so pf was its only guard.
12. **Lima forwards every guest port by default**, the privileged ones to
    the Mac's wildcard address. The testbed's LAN saw 443 for two minutes
    on 2026-11-16. Step 2's `ignore` rules end that.
13. **Tailscale on Linux breaks container proxies.** tailscaled sets
    `src_valid_mark=1` at each start. On the Macs Tailscale runs on macOS,
    not in the VM: the VM read `src_valid_mark=0` on 2026-12-02, so
    nothing is needed. On a Linux box that runs tailscaled and containers,
    set `net.core.devconf_inherit_init_net = 2` in sysctl.d (our Linux
    box, 2026-11-30).

### Memory and disk

14. **The VM's memory only grows.** Virtualization.framework never gives
    freed memory back to macOS. On a 16 GB testbed Mac, a 12 GiB VM was
    compressed by macOS until the fourth computer's start timed out. An
    8 GiB VM kept macOS at normal pressure. Size the VM once, as a pool.
    Restarting the VM resets it.
15. **Keep transparent huge pages at `always` in the VM.** With
    `madvise`, a computer took 7 to 34 s to start against 0.26 s.
16. **The VM's disk fills.** The testbed's 100 GiB disks are 75% and 89%
    full after two weeks. The image builder keeps up to 44 GB. Size the
    disk at install (Step 2), and watch `df`.

### DNS, TLS and sign-in

17. **ts.net names can't serve fragments.** There are no wildcard
    certificates and no subdomains of a node (the tailnet spike,
    2026-11-12). Use your own domain and DNS-01.
18. **Look names up only after their records exist.** A name looked up
    early is cached as missing for the zone's negative TTL.
19. **Computers can't reach the box's own names without B3.** The engine
    refuses private and tailnet addresses, the box's included. The box's
    names resolve to its 100.x address. The `front_door` setting sends
    those names to nginx, TLS end to end.
20. **Models.**
    - The box command binds one key to every slot. Hosts that need
      different keys can't be mixed; a local server ignores the key.
    - A slot left on `workers_ai` answers from the echo fake.
    - `base_url` takes https on a host name, nothing else: not
      loopback, not `host.lima.internal`, not a LAN address (Step 10).
    - Tinfoil's Whisper writes "Thank you." on silence.
21. **Certificates expire.** Let's Encrypt's last 90 days or less. Renew
    on a timer and check its date daily (B7).
22. **tsidp has rules of its own.**
    - It refuses requests from tagged devices, so people's devices are
      user devices.
    - A GitHub login, `user@github`, is no mailbox, and the door refuses
      it.
    - It sends no `email_verified`, so vouch for the org's domains.
    - It needs a grant before the door can register.
    - Computers can't sign in through it, by design: it identifies the
      device, which would be the box's owner. Agents open their apps by
      share link.
23. **No mail.** celld has no mailer, so an invite by email to someone new
    is refused ([../self-host.md](../self-host.md), Mail). People join by
    signing in through tsidp.
24. **Agents' skill text may name finite.chat.** Hermes' platform skill
    names its host when the image is built. Not checked on a box.

### krun and Docker on a Mac

25. **Computers are krun microVMs, never Docker.** The box needs no
    Docker: celld builds images in a microVM of the engine. Don't edit
    the checkout while the stack starts: the builder builds from the
    live tree.
26. **An engine restart ends every awake computer** (FIN-520). Swap the
    engine only when none runs.

## Doing it for them over a remote session

What we need from the client, in order.

**A week before (by message; no secrets in it):**

1. The checklist's answers: the Macs' chips, memory and disks (the
   output of Step 0's first two commands), the FileVault decision, the
   domain, the email domains, the first operator, the models, the backup
   target off site.
2. The domain, and its DNS API token for that zone, by a password
   manager's share.
3. The tailnet: our admins invited, or the two Macs shared to us.
4. The model key, the same way, or a decision on local models.
5. A UPS for each Mac, and wired Ethernet.

**Day 1, the first hour (a person at each Mac, us on a call):**

1. Step 0 and Step 1 on both Macs.
2. The `fragment` user, Remote Login and Screen Sharing on, and our SSH
   key installed.
3. We check SSH and Screen Sharing from our side, over the tailnet.

**Day 1, the rest (us, remote):**

1. Steps 2 to 11 on Studio A.
2. Studio B's role: models (Step 10), the backups' target, the cold copy.
3. The client's admin approves the `idp` node and adds the grant (Step
   9), unless our admins may.

**Day 1 end (with the client's admin):**

1. Step 12's smoke test, on their devices.
2. Step 13's first backup, and a restore into a scratch VM.
3. A reboot of Studio A on purpose, timed until the site answers 200.

**Handover:**

- The offline copies of the host secret, OpenBao's state, the operator
  key and the backups' passphrase go to the client, and are confirmed
  read back.
- The daily health check.
- What never to run (Gotcha 2).
- How to reach us.
- Whether we keep access: the client decides.

## Path 2: private intranet (not yet run)

Path 1, with the tailnet replaced by the company network. What changes:

- **Sign-in:** the door in front of the org's own OpenID Connect provider
  (Entra, Okta, Google Workspace, Keycloak, Authentik). Register the door
  there with the same callback. Give the door the company's CA
  (`ca_file`) if the provider's certificate comes from it. A true
  intranet has no Tailscale, so identity is the provider's, never the
  network's ([../self-host.md](../self-host.md), seam 4).
- **Names:** the company's internal DNS points the three names at
  Studio A's LAN address.
- **TLS:**
  - Recommended: a public certificate by DNS-01 on a public zone the
    company owns. The names need not resolve publicly. The iOS app needs
    a publicly trusted certificate.
  - Otherwise: the company's CA, on every device (by MDM), and the iOS
    app with a CA profile on each phone.
- **The front door:** Lima's forward and pf on the LAN address instead of
  the tailnet's, limited to the company's client subnets.
- **Remote access for us:** the company's VPN, or a Tailscale node on the
  Macs for admins alone, if the company allows it.
- **Outbound internet:** the box needs it for hosted models, the first
  image builds and updates.
  - An air-gapped box needs local models, macrofiche (B2), OpenBao's
    tarball from an internal copy (`FRAGMENT_OPENBAO_TARBALL`), and
    images built elsewhere. That isn't supported yet.
  - An outbound HTTP proxy is untested.
- **Apps can't call internal services.** Apps' jobs are refused 10/8,
  192.168/16, `.internal` and single-label names. Allowing them is a
  decision for each intranet, not a default.
- **macOS's Local Network privacy** (macOS 15 and later) can block a
  LaunchAgent's process from reaching LAN addresses without a prompt
  anyone sees. Rehearse it.

## Path 3: public internet (outline; not recommended)

A box reachable from the internet runs strangers' traffic on the org's
own hardware. Paul rejected that for apps (2026-11-17, quoted in
[README.md](README.md)). An org that needs outsiders to use its apps runs
Fragment on Cloudflare ([cloudflare.md](cloudflare.md)), or on
finite.chat.

What a public box would need, if it is ever built:

- a front proxy that sets the real `CF-Connecting-IP`;
- rate limits and denial-of-service protection in front of it;
- a public OpenID Connect provider;
- celld's operator API and every internal port unreachable;
- the cell's public-only egress, which today breaks sign-in on the box
  ([../self-host.md](../self-host.md), seam 4, Egress).

**Webhooks are the exception Paul allowed:** a narrow inbound path, such
as a tunnel that admits only `POST /api/f/<app>/inbox` with its token, or
a mailbox Worker the box pulls from. Neither is built.

## Not supported yet

- **Connections (Google, Linear and the rest) without WorkOS:** FIN-883,
  planned.

  > "for self-hosting we need the self-hoster to store and refresh
  > tokens so they don't need workos for that. and then we can keep pipes
  > for the hosted product that's a better security posture for hosted"
  > (Paul, 2026-12-01)

  A box today has no connection rows, so agents connect to nothing that
  needs OAuth. A person's own OpenRouter key works. Paid tools need the
  org's own key per row, or the row dropped. This section gets the steps
  when FIN-883 lands.
- **Public or "anyone with the link" sharing:** on a tailnet, "public"
  means the tailnet. By Paul's decision, the box never serves outsiders
  (Path 3).
- **Telegram and Slack:** off. "self-hosters do not want telegram (too
  much of a security hole)" (Paul, 2026-11-17). SimpleX is the box's
  connector.
- **Inbound webhooks, Stripe and email.**
- **AI images, video and decisions in jobs, drawn icons, preview cards.**
- **FPAC disks for computers:** off, as on production (docs/computers.md,
  "A disk"). When turned on, a single node keeps the disks' objects in
  its own bucket on the VM's disk, as our e2e's `disks` section runs on
  celld; no other store is needed.
- **A two-node fleet:** FIN-517 and FIN-756.
- **Computers on a second box, and the org's own machines as computers.**

## The rehearsal

Before the client's day, one person follows only this document, from
nothing, on a Mac like theirs. Every place they leave the document is a
fix to it.

**The machine, proposed (needs Paul's OK; it changes his machine):** one
of Paul's two MacBook Airs, erased and reinstalled. The other keeps
serving Paul's testbed.

- They are M5 Macs on macOS 26.4, the generation the client will have.
- Erasing it ends the computers and the measurements on it. Copy
  anything worth keeping to the Linux box first.
- Reinstalling needs a person at it for Setup Assistant, which is the
  client's first hour too.

**The tailnet:** a scratch tailnet of its own, with the Air shared into
ours. That rehearses the client's admin console steps (MagicDNS, HTTPS,
key expiry, grants, tsidp's approval) and remote access by sharing.

**The name:** a scratch subdomain of the testbed's domain, with its own
records. Adding them needs Paul's OK.

**Before it runs:** B1 and B3 landed, B2 decided, so the rehearsal tests
what the client gets.

**Done when:**

1. Steps 0 to 13 pass their checks, from the document alone, with the
   time each took.
2. Every chip, version and command the document names is the one that
   ran.
3. A planned reboot (`sudo reboot` over SSH) comes back to 200 with
   nobody at the Mac, timed. A reboot with FileVault on is done once
   both ways (`fdesetup authrestart`, then plain).
4. A restore from Step 13's backup into a fresh VM signs the same person
   in, with their agent's chat and files.
5. Gotcha 10's `tailscale serve` front is tried, and kept if it passes.
6. Five agents awake at once, and the memory and swap numbers taken.
7. A day later, the SELF-FENCE count is 0.

Then this document is corrected, and the corrections go in one PR before
the client's day.

## Where the evidence is

- [../self-host.md](../self-host.md): every seam, binding and celld
  difference.
- sandcastle's docs/mac.md (github.com/finitecomputer/sandcastle, branch
  `node`): the engine on a Mac.
- celld's docs/README.md (github.com/finitecomputer/celld, branch
  `selfhost`): nodes, fleets, durability, shutdown.
- Linear: FIN-510 (owning celld), FIN-516, FIN-517, FIN-520, FIN-728,
  FIN-750, FIN-756, FIN-883.
