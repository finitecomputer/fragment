# Install

This guide installs Fragment on Studio A, step by step, then says how
to add a Mac for agents' computers
([Another Mac for agents' computers](#another-mac-for-agents-computers)).
Each step ends with a check. Don't go on until the check passes; if it fails, look in
[troubleshoot.md](troubleshoot.md).

Have everything in [prepare.md](prepare.md) ready first.

## Before you begin

**Where commands run.** Steps 0 and 1 run on each Mac. Everything else
runs on Studio A. Each step says whether a command runs on the Mac or in
the box (the Linux VM). In the box, commands run as the `fragment` user:
open a shell there with `limactl shell box`, and use `sudo` where shown.

**Two folders called `~/fragment-box`.** One is on the Mac, for the VM
(Steps 2 and 11). The other is in the box, for everything else. Nothing
on the Mac is shared into the box.

**Replace these placeholders** everywhere you see them:

| Placeholder | What it is |
|---|---|
| `chat.example.net` | Your platform's name |
| `door.example.net` | The door's name |
| `code.example.net` | Your code store's name: your apps' source (Steps 6 and 8) |
| `apps.example.net` | Your apps' domain (each app is `<name>.apps.example.net`) |
| `models.example.net` | Your own model servers' name, if you run any (Step 10) |
| `TAILNET_IP` | Studio A's tailnet address, 100.x.y.z (Step 1) |
| `STUDIO_B_IP` | The tailnet address of a Mac you add for agents' computers ([Another Mac](#another-mac-for-agents-computers)) |
| `<tailnet>` | Your tailnet's DNS name, such as `tail1234.ts.net` (admin console, DNS) |

## Step 0. macOS (each Mac)

A person at the Mac does this step.

Create a macOS admin user named `fragment`, and log in as it. Then, in
Terminal:

```sh
sysctl -n machdep.cpu.brand_string
sw_vers -productVersion
sudo pmset -a sleep 0 disksleep 0 powernap 0 autorestart 1 womp 1
pmset -g | egrep 'sleep|autorestart|womp'
fdesetup status
xcode-select --install
```

The chip is an Apple M3, M4 or later (not an M1 or M2), macOS is 15.0 or
later, and `fdesetup status` matches your FileVault decision.
`xcode-select --install` opens a dialog for Apple's Command Line Tools,
which Step 1 builds Tailscale with: click Install, and wait for it to
finish. If it says they're already installed, go on.

In System Settings:

- **General > Software Update > Automatic Updates:** turn off "Install
  macOS updates".
- **General > Sharing:** turn on Remote Login, for `fragment` only, and
  Screen Sharing.
- **Network > Firewall:** off, or on with `limactl` allowed to accept
  incoming connections. pf and your tailnet's access rules guard the box.
- **Users & Groups:** leave automatic login off. Tailscale and the box
  start at boot, before anyone logs in.

**Check:** `pmset -g` shows `sleep 0` and `autorestart 1`; `defaults
read /Library/Preferences/com.apple.SoftwareUpdate
AutomaticallyInstallMacOSUpdates` prints `0`; and `ssh fragment@<the
Mac's LAN address> true` works from another machine on your network.

## Step 1. Tailscale (each Mac)

On the Mac, as `fragment`, in Terminal or over SSH from your network.

The Macs run Tailscale's open-source `tailscaled`, which starts at boot,
before anyone logs in. Tailscale's Mac apps (App Store and Standalone)
connect only once someone has logged in, so don't install them on these
Macs. `tailscaled` is built from Tailscale's source with Go, both pinned
and checked:

```sh
mkdir -p ~/fragment-box/tailscale && cd ~/fragment-box/tailscale
G=1.27.4 T=1.104.7
curl -fLO https://go.dev/dl/go$G.darwin-arm64.tar.gz \
  && echo "91a44a2b8a716600ad94a4f143e156116620db8828086a6e3602291be9bd0bb4  go$G.darwin-arm64.tar.gz" | shasum -a 256 -c \
  && tar -xzf go$G.darwin-arm64.tar.gz \
  && GOPATH=$PWD/gopath GOBIN=$PWD/bin ./go/bin/go install tailscale.com/cmd/tailscale@v$T tailscale.com/cmd/tailscaled@v$T \
  && sudo ./bin/tailscaled install-system-daemon \
  && sudo install -m 0755 bin/tailscale /usr/local/bin/tailscale
sudo tailscale up
```

`go install` checks every module it builds against Go's checksum
database. `install-system-daemon` copies `tailscaled` to
`/usr/local/bin` and starts it at every boot. `tailscale up` prints a
link: open it, and log in as your organisation's admin.

In the Tailscale admin console:

- disable key expiry for the Mac;
- note its tailnet address (Studio A's is `TAILNET_IP`). Leave the Mac
  untagged ([prepare.md](prepare.md#tailscale)).

```sh
tailscale status
tailscale ip -4
```

**Check:** from another device on the tailnet, `ssh fragment@<the Mac's
MagicDNS name> true` exits without an error.

## Step 2. The Linux VM

On Studio A, as `fragment`. Lima runs the VM. Install it from its release
tarball, checked, under `~/fragment-box`. Keep it out of Desktop and
Documents, which trigger macOS privacy prompts.

```sh
mkdir -p ~/fragment-box/lima && cd ~/fragment-box
V=2.2.1
curl -fLO https://github.com/lima-vm/lima/releases/download/v$V/lima-$V-Darwin-arm64.tar.gz \
  && curl -fLO https://github.com/lima-vm/lima/releases/download/v$V/SHA256SUMS \
  && grep " lima-$V-Darwin-arm64.tar.gz\$" SHA256SUMS | shasum -a 256 -c \
  && tar -xzf lima-$V-Darwin-arm64.tar.gz -C lima
echo 'export LIMA_HOME=~/fragment-box/lima-home PATH=~/fragment-box/lima/bin:$PATH' >> ~/.zprofile
. ~/.zprofile
```

Every later `limactl` command on the Mac relies on that line.

Write `~/fragment-box/box.yaml`. Size `cpus`,
`memory` and `disk` from [prepare.md](prepare.md#hardware). The image is
pinned by its digest. Nothing on the Mac is shared in, and only two
ports leave the VM, and only to the Mac's own loopback address: the
front door's, 8791, and 7301, where Macs you add hand their agents'
computers' requests back to Fragment. pf sends the tailnet's ports 443
and 7301 there ([Step 8](#step-8-the-front-door)), so the VM never waits
for Tailscale:

```yaml
minimumLimaVersion: "2.0.0"
vmType: vz
nestedVirtualization: true
cpus: 16              # leave macOS 2 or more
memory: "112GiB"      # the Mac's memory less 16 GB
disk: "600GiB"        # at least 500 GB; it grows as it fills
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
    hostIP: "127.0.0.1"
    hostPort: 8791
  - guestPort: 7301
    hostIP: "127.0.0.1"
    hostPort: 7301
  - guestPortRange: [1, 65535]
    guestIP: "0.0.0.0"
    ignore: true
  - guestPortRange: [1, 65535]
    guestIP: "127.0.0.1"
    ignore: true
```

Start it:

```sh
limactl start --name=box --tty=false ./box.yaml
limactl shell box -- sh -c 'ls -l /dev/kvm; sudo dmesg | grep -i kvm'
```

The last command prints `crw-rw---- 1 root kvm …`, then a line ending
`initialized`.

**Check:** `limactl list` shows `box` as `Running`, and `/dev/kvm`
exists in it. If `/dev/kvm` is missing, the Mac is an M1 or M2, or runs
macOS older than 15.

## Step 3. The box's base

In the box. Make the box's folders first, then install its packages:

```sh
install -d -m 0700 ~/fragment-box ~/fragment-box/secrets
sudo apt-get update
sudo apt-get install -y build-essential git curl ca-certificates e2fsprogs nftables openssl \
  clang lld pkg-config libssl-dev nginx jq
echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf
sudo modprobe vhost_vsock
echo always | sudo tee /sys/kernel/mm/transparent_hugepage/enabled
echo 'w /sys/kernel/mm/transparent_hugepage/enabled - - - - always' | sudo tee /etc/tmpfiles.d/thp.conf
```

Transparent huge pages set to `always` keep agents' computers quick to
start.

The box builds the engine and macrofiche from source (Steps 4 and 6),
so it needs Rust:
rustup-init, checked against its published SHA-256, then the pinned
toolchain. Each line runs only if the one before it worked. The
`~/.profile` line puts Rust on the path of each later login shell, such
as a new `limactl shell box`. Fragment and celld come built, in Finite's
release (Step 6).

```sh
d=$(mktemp -d) && curl -fsSLo "$d/rustup-init" https://static.rust-lang.org/rustup/archive/1.29.1/aarch64-unknown-linux-gnu/rustup-init \
  && echo "15f6e4ce9f583b929c996c91562bad6d4454f3281de858b02cdfdef615fac433  $d/rustup-init" | sha256sum -c \
  && chmod +x "$d/rustup-init" \
  && "$d/rustup-init" -y --no-modify-path --profile minimal --default-toolchain 1.99.0 --target aarch64-unknown-linux-musl \
  && echo '. "$HOME/.cargo/env"' >> ~/.profile
. ~/.cargo/env
```

**Check:** `rustc -V` prints `rustc 1.99.0`; in a new `limactl shell
box`, `cargo -V` works; and `cat
/sys/kernel/mm/transparent_hugepage/enabled` shows `[always]`.

## Step 4. The sandcastle engine

The engine starts each agent's computer as a microVM. In the box, follow
sandcastle's `docs/mac.md` (github.com/finitecomputer/sandcastle, branch
`main`), steps 4 to 6:

- build sandcastle from `main` at the commit your Fragment release's
  notes name ([Step 6](#step-6-fragment)), and
  libkrun and libkrunfw at its pins. Its step 5 builds the engine and
  the placer (`sandcastle-placer`, below);
- install them owned by root under `/opt/sandcastle`;
- run the engine as the `sandcastle-engine` systemd service.

Skip its step 7: Fragment reaches this engine through the placer
(below), and computers on other Macs come to it through their nodes.

Set these in `/etc/sandcastle/engine.json`. Keep the file owned by root
and readable by everyone (`0644`, as `docs/mac.md` writes it): it holds
no secrets, and `fragment-box check` reads it as `fragment`.

- `client_uid` and `client_gid`: the `fragment` user's ids in the box
  (`id -u`, `id -g`; Lima gives it the Mac user's, such as 501).
- `memory_mib_max`: the computers' budget, the box's memory less 8 GB, in
  MiB ([prepare.md](prepare.md#hardware)). Agents' computers and SimpleX
  doors share it. The rest is for chats, pages and apps, and 2 GiB of it
  for the system. `fragment-box check` shows
  this split, and refuses a budget that leaves chats and pages less than
  2 GiB. Take the box's memory as Linux in the box counts it, which is
  about 2% less than the VM was given in `box.yaml`, and print the
  budget in the box:

  ```sh
  awk '/^MemTotal:/ {print int($2 / 1024) - 8192}' /proc/meminfo
  ```

  On a large VM, a budget worked out from `box.yaml`'s memory leaves
  chats and pages too little, and `check` refuses it.
- `vms_max`: how many VMs the engine runs at once. Each awake agent's
  computer is one, and so is each person's SimpleX door, which is always
  on from the moment they set SimpleX up. Set 16, as sandcastle's guide
  does, plus one for each person who may set up SimpleX (66 for 50
  people), so doors never take an agent's place. The memory budget then
  limits how many agents are awake at once.
- `front_door`: sends the box's own names on port 443 to nginx in the
  box, on a port nginx keeps for agents' computers (8443, Step 8), so
  agents can open your platform and apps:

  ```json
  "front_door": { "hosts": ["chat.example.net", "door.example.net", "code.example.net", "*.apps.example.net"],
                  "ports": { "443": "127.0.0.1:8443" } }
  ```

  An agent's computer reaches these names, on these ports, at that
  address, and nothing else of the box or your network. Its connection
  stays TLS end to end with your certificate. Name 1 to 16 hosts (a full
  name, or `*.` and a domain, which also covers every name below it;
  never an address or a bare `*`) and 1 to 8 ports. A computer whose
  internet is off can't reach these names either.

  The engine won't start with a `front_door` that breaks these rules.
- `trusted_images`: `"/etc/sandcastle/release-images.json"`, the file
  where each Fragment release lists the system images it names, the
  agents' and the SimpleX doors' (Step 6 writes it). The engine then
  prepares each image on the box
  itself, in a few minutes, rather than in a virtual machine of its own,
  which on a Mac runs nested and takes about half an hour. It reads the
  file only while it is root's and writable by root alone, as Step 6
  makes it, and trusts nothing else by it.

Leave out `kernel_args`. If your copy of `docs/mac.md` writes
`"kernel_args": ["page_reporting.page_reporting_order=0"]`, remove that
line. On a Mac it makes agents' computers many times slower, their web
browsers most of all.

The engine reads `engine.json` only when it starts. Write all four
settings before `docs/mac.md` starts the engine; if it is already
running (its step 6 starts it), restart it now: `sudo systemctl restart
sandcastle-engine`. No agent's computer is awake yet, so nothing stops.

**Check:**

- `journalctl -u sandcastle-engine -n 5` says `serving on
  /var/lib/sandcastle/engine.sock`, then `front door:
  chat.example.net, door.example.net, code.example.net, *.apps.example.net;
  443 to 127.0.0.1:8443`. An engine built without `front_door` says neither
  this nor `no front door`: build it from the commit the release's notes name;
- `sudo grep -c page_reporting /etc/sandcastle/engine.json` prints `0`;
- the driver's `boot --n 5` (`docs/mac.md` step 6) reports
  `start_to_ready_ms`, and its `exec` says `"pass": true`.

**The placer.** Fragment reaches the engine through sandcastle's placer.
It starts each agent's computer on the Mac with the most room for it,
and keeps the record of where each one runs. Until you add a Mac
([Another Mac for agents' computers](#another-mac-for-agents-computers)),
that is always this one. In the box, write its settings:

```sh
sudo install -d -m 0755 /etc/sandcastle-placer
sudo tee /etc/sandcastle-placer/placer.json >/dev/null <<'EOF'
{
  "listen": "/run/sandcastle-placer",
  "state_dir": "/var/lib/sandcastle-placer",
  "egress_listen": "127.0.0.1:7301",
  "engines": [
    { "id": "studio-a", "socket": "/var/lib/sandcastle/engine.sock" }
  ]
}
EOF
```

The file holds no secrets: keep it root's, readable by everyone.
`egress_listen` is where Macs you add hand their computers' requests
back to Fragment, through the VM's port 7301 (Step 2).

The placer runs as `fragment`, the engine's client. Write
`/etc/systemd/system/sandcastle-placer.service`, with the user and group
`id -un; id -gn` print:

```ini
[Unit]
Description=sandcastle placer
After=network-online.target sandcastle-engine.service
Wants=network-online.target sandcastle-engine.service

[Service]
User=fragment
Group=fragment
ExecStart=/opt/sandcastle/bin/sandcastle-placer serve --config /etc/sandcastle-placer/placer.json
RuntimeDirectory=sandcastle-placer
StateDirectory=sandcastle-placer
Restart=always
RestartSec=1

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload && sudo systemctl enable --now sandcastle-placer
```

**Check** the placer too:

- `journalctl -u sandcastle-placer -n 5` says `serving
  /run/sandcastle-placer`, then `studio-a` and `intercepts on
  127.0.0.1:7301`;
- `curl -s --unix-socket /run/sandcastle-placer/engine.sock
  http://placer/v1/health | jq -c '.placer.engines[] | [.id, .reach]'`
  prints `["studio-a","up"]`.

## Step 5. celld

celld is the runtime that runs Fragment. It comes inside each Fragment
release, built by Finite for your box's architecture: there is nothing
to build or install in this step. Step 6 installs it with the rest of the
release.

**Check:** after Step 6, `/opt/fragment-box/current/bin/fragment-box
version` names the celld the release carries.

## Step 6. Fragment

Each Fragment release is on
[github.com/finitecomputer/fragment-in-a-box/releases](https://github.com/finitecomputer/fragment-in-a-box/releases),
named `box-` and its date (for example `box-2026.12.04`). Download its
file, `fragment-box-<version>-linux-aarch64.tar.gz`, and its checksum, the
same name ending `.sha256`. Its notes name the sandcastle commit to build
([Step 4](#step-4-the-sandcastle-engine)) and the macrofiche commit
(below). A release holds everything Fragment runs: Fragment
itself, celld, OpenBao (which keeps Fragment's own secrets) and the
names of the agents' system image and the SimpleX doors' (a small one),
which Finite builds for your box's architecture and the box downloads at
its first start. It holds none of
your data.

In the box, download both files into `~/fragment-box/`, with the
release's name (`<release>`, such as `box-2026.12.04`) and its file's
version:

```sh
mkdir -p ~/fragment-box && cd ~/fragment-box \
  && curl -fLO https://github.com/finitecomputer/fragment-in-a-box/releases/download/<release>/fragment-box-<version>-linux-aarch64.tar.gz \
  && curl -fLO https://github.com/finitecomputer/fragment-in-a-box/releases/download/<release>/fragment-box-<version>-linux-aarch64.tar.gz.sha256
```

Then check and unpack the release under `/opt/fragment-box/releases/`,
and make it current:

```sh
cd ~/fragment-box && sha256sum -c fragment-box-<version>-linux-aarch64.tar.gz.sha256 \
  && sudo install -d -m 0755 /opt/fragment-box/releases \
  && sudo tar --keep-old-files -xzf fragment-box-<version>-linux-aarch64.tar.gz -C /opt/fragment-box/releases \
  && sudo /opt/fragment-box/releases/<version>/bin/fragment-box activate
```

Each line runs only if the one before it worked, so a release whose
checksum fails is never unpacked. `--keep-old-files` makes `tar` stop
rather than write over a release already there. `activate` checks every
file of the release against the list it shipped with, writes the
release's image to `/etc/sandcastle/release-images.json` for the engine
(Step 4), then points `/opt/fragment-box/current` at it.

Then make the two folders Fragment keeps its own files in:

```sh
sudo install -d -m 0755 /etc/fragment-box
sudo install -d -m 0700 -o "$(id -un)" -g "$(id -gn)" /var/lib/fragment-box
```

- `/etc/fragment-box/box.jsonc` holds the box's settings (Step 11).
- `/var/lib/fragment-box/` holds all of Fragment's data: every person's
  data, apps' data and computers' saves, and the secrets Fragment makes
  for itself, among them the host secret, which seals every person's
  Vault. Nothing replaces or deletes it: a new release, or the one before,
  runs on the same data.

**Check:** `/opt/fragment-box/current/bin/fragment-box version` prints
the release's version, and the celld it carries.

**The code store, macrofiche.** Every app's source and history is git,
kept in the box by macrofiche. It runs as the `fragment` user, as a
service of its own, so restarting Fragment never restarts it. In the
box, build it and its own copy of git at the commit the release's notes
name:

```sh
sudo apt-get install -y zlib1g-dev
git clone https://github.com/finitecomputer/macrofiche ~/src/macrofiche && cd ~/src/macrofiche
git checkout <the macrofiche commit>
install -d -m 0700 ~/fragment-box/macrofiche
cargo xtask engine --prefix "$HOME/fragment-box/macrofiche/git-2.55.0"
cargo build --release --locked -p macrofiche
install -D -m 0755 target/release/macrofiche ~/fragment-box/bin/macrofiche-$(git rev-parse --short HEAD)
ln -sfn macrofiche-$(git rev-parse --short HEAD) ~/fragment-box/bin/macrofiche
```

Fragment signs every call to macrofiche with the box's code-store key.
macrofiche holds only the key's public half. Make the pair once:

```sh
(umask 077; openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 \
  -out ~/fragment-box/secrets/codestore-key.pem)
openssl pkey -in ~/fragment-box/secrets/codestore-key.pem -pubout \
  -out ~/fragment-box/macrofiche/fragment-box.pub.pem
echo $HOME     # the box's home folder, used below
id -un; id -gn # the user and group macrofiche runs as
```

Write `~/fragment-box/macrofiche/macrofiche.json`, with that home folder
in each path:

```json
{"listen": "127.0.0.1:8792",
 "state_dir": "/home/fragment.guest/fragment-box/macrofiche/state",
 "git_prefix": "/home/fragment.guest/fragment-box/macrofiche/git-2.55.0",
 "orgs": [{"name": "fragment-box",
           "keys": [{"pem_file": "/home/fragment.guest/fragment-box/macrofiche/fragment-box.pub.pem"}]}]}
```

Write `/etc/systemd/system/macrofiche.service`, with the user and group
`id -un` and `id -gn` print, and that home folder in `ExecStart`:

```ini
[Unit]
Description=macrofiche, the box's code store
After=local-fs.target

[Service]
User=fragment
Group=fragment
ExecStart=/home/fragment.guest/fragment-box/bin/macrofiche serve --config /home/fragment.guest/fragment-box/macrofiche/macrofiche.json
TimeoutStopSec=30
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

```sh
~/fragment-box/bin/macrofiche check --config ~/fragment-box/macrofiche/macrofiche.json
sudo systemctl daemon-reload && sudo systemctl enable --now macrofiche
```

Its state folder, `~/fragment-box/macrofiche/state/`, holds every app's
source. Keep it on the box's own disk, never a shared folder. Only one
macrofiche can serve it: a second one started on the same folder
refuses to.

**Check:**

- `systemctl is-active macrofiche` prints `active`;
- `curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8792/api/repos`
  prints `401` within a few seconds of the start: macrofiche answers, and
  refuses a call Fragment didn't sign;
- a second one on the same state folder refuses at once, while the
  service runs: `~/fragment-box/bin/macrofiche serve --config
  ~/fragment-box/macrofiche/macrofiche.json` exits with `macrofiche.lock
  is held`. If it starts serving instead, stop it (Ctrl-C): that
  macrofiche is older than the commit the release's notes name, so build
  that commit.

## Step 7. Names, DNS and the certificate

1. **Create the four DNS records** from [prepare.md](prepare.md#domain-dns-and-the-certificate)
   now, before anyone looks the names up. A name looked up before its
   record exists is remembered as missing for up to an hour.
2. **Install lego,** the certificate tool, in the box: version 5.8.2 or a
   later 5.x, from its GitHub releases. One command downloads it into a
   folder of its own and installs it only if both downloads worked and the
   archive's checksum matches the release's `checksums.txt`. On a mismatch
   it prints `FAILED` and installs nothing:

   ```sh
   V=5.8.2 && F=lego_v${V}_linux_arm64.tar.gz && cd "$(mktemp -d)" \
     && curl -fLO https://github.com/go-acme/lego/releases/download/v$V/$F \
     && curl -fLO https://github.com/go-acme/lego/releases/download/v$V/lego_${V}_checksums.txt \
     && grep " $F\$" lego_${V}_checksums.txt | sha256sum -c - \
     && tar -xzf "$F" lego && sudo install -m 0755 lego /usr/local/bin/lego
   ```

3. **Give it your DNS host's token,** readable by root only. Paste the
   token, press Enter, then Ctrl-D:

   ```sh
   sudo install -d -m 0755 /etc/fragment-box
   sudo install -d -m 0755 /etc/nginx/fragment
   sudo sh -c 'umask 077 && cat > /etc/fragment-box/dns-token'
   ```

4. **Write lego's settings** in `/etc/fragment-box/cert.env` (mode 0600,
   with `sudo`). Each line is one of `lego run`'s options, by its
   variable. Use your admin's email, your names, and your zone's own name
   server, which lego asks so the challenge doesn't wait on a cached
   answer. The last line is for Cloudflare's DNS: use your DNS host's lego
   provider (`LEGO_DNS`) and its token variable, with `_FILE` added
   (`lego dnshelp -c <provider>` names it):

   ```sh
   # lego's settings: each is a `lego run` flag, by its LEGO_ variable
   LEGO_ACCEPT_TOS=true
   LEGO_EMAIL=admin@example.net
   LEGO_DOMAINS=chat.example.net,door.example.net,code.example.net,*.apps.example.net
   LEGO_FORCE_CERT_DOMAINS=true
   LEGO_DNS=cloudflare
   LEGO_DNS_RESOLVERS=ns1.example-dns.com:53
   LEGO_PATH=/var/lib/fragment-box-cert/lego
   LEGO_CERT_NAME=fragment-box
   # your DNS host's token, by its file: Cloudflare's variable, here
   CF_DNS_API_TOKEN_FILE=/etc/fragment-box/dns-token
   ```

   `LEGO_FORCE_CERT_DOMAINS=true` gets a new certificate as soon as you
   add a name to `LEGO_DOMAINS`.

5. **Write the renewal script,** `/usr/local/sbin/fragment-box-cert`
   (mode 0755, with `sudo`). It runs lego, which renews only when the
   certificate is due (about a third of its life left), and installs a
   new certificate for nginx. Then it asks nginx, on 127.0.0.1:443, which
   certificate it serves. If that isn't the new one, it reloads nginx and
   waits until it is, so a reload that failed is done again on the next
   run. It fails if lego
   fails, if nginx's configuration doesn't load, or if the certificate
   nginx serves expires within a day:

   ```bash
   #!/bin/bash
   # Gets the box's certificate, or renews it when it's due (lego decides),
   # installs a new one for nginx, and reloads nginx until nginx serves it.
   # fragment-box-cert.service runs it, with /etc/fragment-box/cert.env.
   set -euo pipefail
   crt=$LEGO_PATH/certificates/$LEGO_CERT_NAME.crt
   key=$LEGO_PATH/certificates/$LEGO_CERT_NAME.key
   dir=/etc/nginx/fragment
   # nginx is asked for the first of your names that isn't a wildcard
   name=$(tr ',' '\n' <<<"$LEGO_DOMAINS" | grep -v '^\*' | head -n 1)
   [ -n "$name" ] || { echo "LEGO_DOMAINS names no host without a wildcard" >&2; exit 1; }
   served() { timeout 10 openssl s_client -connect 127.0.0.1:443 -servername "$name" </dev/null 2>/dev/null | openssl x509 2>/dev/null || true; }
   fingerprint() { openssl x509 -noout -fingerprint -sha256 2>/dev/null || true; }

   lego run

   if ! cmp -s "$crt" "$dir/fullchain.pem" || ! cmp -s "$key" "$dir/key.pem"; then
     # valid now, and the key is the certificate's own
     openssl x509 -in "$crt" -noout -checkend 0
     [ "$(openssl x509 -in "$crt" -noout -pubkey | openssl sha256)" = "$(openssl pkey -in "$key" -pubout | openssl sha256)" ]
     install -m 0644 "$crt" "$dir/fullchain.pem.new"
     install -m 0600 "$key" "$dir/key.pem.new"
     mv -f "$dir/fullchain.pem.new" "$dir/fullchain.pem"
     mv -f "$dir/key.pem.new" "$dir/key.pem"
     echo "installed: $(openssl x509 -in "$dir/fullchain.pem" -noout -serial -enddate | tr '\n' ' ')"
   fi

   # nginx's whole configuration, which must load
   config=$(nginx -T 2>/dev/null) || { nginx -t; exit 1; }
   # before Step 8, nginx neither uses the files nor serves the name
   if ! grep -qF "$dir/fullchain.pem" <<<"$config" && [ -z "$(served)" ]; then
     echo "nginx doesn't use $dir yet (Step 8): it serves this certificate once it does"
     openssl x509 -in "$dir/fullchain.pem" -noout -checkend 86400
     exit 0
   fi

   # what nginx serves is what counts: reload it if that isn't this certificate
   want=$(fingerprint < "$dir/fullchain.pem")
   if [ "$(served | fingerprint)" = "$want" ]; then
     echo "nginx already serves the current certificate"
   else
     systemctl reload-or-restart nginx
     # bounded: a reload takes effect within moments
     for _ in $(seq 20); do
       [ "$(served | fingerprint)" = "$want" ] && break
       sleep 0.5
     done
   fi
   now=$(served)
   [ "$(fingerprint <<<"$now")" = "$want" ] || { echo "nginx doesn't serve $dir/fullchain.pem on 127.0.0.1:443 for $name" >&2; exit 1; }
   echo "nginx serves: $(openssl x509 -noout -serial -enddate <<<"$now" | tr '\n' ' ')"
   # fails while the certificate nginx serves expires within a day
   openssl x509 -noout -checkend 86400 <<<"$now"
   ```

6. **Write its service and timer.**
   `/etc/systemd/system/fragment-box-cert.service`:

   ```ini
   [Unit]
   Description=Fragment's certificate: get or renew it, and give nginx a new one
   Wants=network-online.target
   After=network-online.target

   [Service]
   Type=oneshot
   EnvironmentFile=/etc/fragment-box/cert.env
   ExecStart=/usr/local/sbin/fragment-box-cert
   TimeoutStartSec=30min
   StateDirectory=fragment-box-cert
   StateDirectoryMode=0700
   ProtectSystem=full
   ReadWritePaths=/etc/nginx/fragment
   ProtectHome=yes
   PrivateTmp=yes
   NoNewPrivileges=yes
   ```

   The service keeps lego's account and certificates in a folder of its
   own, `/var/lib/fragment-box-cert`. It must not be Fragment's data
   folder (Step 6): systemd gives a service's `StateDirectory` to the
   service's user, root here, at every run.

   `/etc/systemd/system/fragment-box-cert.timer` runs it every day between
   14:00 and 15:00, away from the night's backup, and after a start if
   the box was off at that time:

   ```ini
   [Unit]
   Description=Check Fragment's certificate daily, and renew it when due

   [Timer]
   OnCalendar=*-*-* 14:00:00
   RandomizedDelaySec=1h
   Persistent=true

   [Install]
   WantedBy=timers.target
   ```

7. **Get the certificate,** by running the service once, then turn on the
   timer:

   ```sh
   sudo chmod 0600 /etc/fragment-box/cert.env
   sudo chmod 0755 /usr/local/sbin/fragment-box-cert
   sudo systemctl daemon-reload
   sudo systemctl start fragment-box-cert       # takes a minute or two
   journalctl -u fragment-box-cert -n 20        # "installed: serial=...", then that nginx doesn't use it yet
   sudo systemctl enable --now fragment-box-cert.timer
   ```

**Check:**

- from your laptop, `dig +short chat.example.net @1.1.1.1` prints
  `TAILNET_IP`;
- `sudo openssl x509 -in /etc/nginx/fragment/fullchain.pem -noout -enddate
  -ext subjectAltName` names all four names;
- `systemctl list-timers fragment-box-cert.timer` shows its next run;
- `sudo systemctl start fragment-box-cert` again logs lego's "Skip
  renewal": nothing was due.

## Step 8. The front door

**nginx, in the box.** Write `/etc/nginx/conf.d/fragment.conf`, with your
names. The stack trusts the host and scheme nginx forwards, so nginx sets
both on every request. Fragment reads each request's sender from the
`CF-Connecting-IP` header, a name it keeps from its hosted version, so
nginx sets that too:

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' close; }
proxy_http_version 1.1;
proxy_set_header Host $http_host;
proxy_set_header X-Forwarded-Host $http_host;
proxy_set_header X-Forwarded-Proto https;
proxy_set_header X-Forwarded-For $remote_addr;
proxy_set_header CF-Connecting-IP $remote_addr;
proxy_set_header Upgrade $http_upgrade;
proxy_set_header Connection $connection_upgrade;
proxy_buffering off;
proxy_request_buffering off;
proxy_read_timeout 3600s;
proxy_send_timeout 3600s;
client_max_body_size 200m;
ssl_certificate /etc/nginx/fragment/fullchain.pem;
ssl_certificate_key /etc/nginx/fragment/key.pem;
server {   # the platform and its apps
    listen 8791 ssl default_server;
    listen 127.0.0.1:443 ssl default_server;
    listen 127.0.0.1:8443 ssl;
    http2 on;
    server_name chat.example.net *.apps.example.net;
    location / { proxy_pass http://127.0.0.1:8790; }
}
server {   # the identity door
    listen 8791 ssl;
    listen 127.0.0.1:443 ssl;
    listen 127.0.0.1:8443 ssl;
    http2 on;
    server_name door.example.net;
    location / { proxy_pass http://127.0.0.1:8804; }
}
server {   # the code store: your apps' source (Step 6), its API alone
    listen 8791 ssl;
    listen 127.0.0.1:443 ssl;
    listen 127.0.0.1:8443 ssl;
    http2 on;
    server_name code.example.net;
    location /api/ {
        proxy_pass http://127.0.0.1:8792;
        client_max_body_size 3g;   # one sync's changes, as macrofiche takes them
    }
    location / { return 404; }
}
server {   # agents' computers (Step 4's front_door): these names, nothing else
    listen 127.0.0.1:8443 ssl default_server;
    ssl_reject_handshake on;
    return 444;
}
```

Port 8443 is the agents' computers' way in. It serves the platform, the
apps, the door and the code store, and refuses every other name, so a server you add
later (such as Step 10's `models.example.net`) stays out of their reach:
give it `listen 127.0.0.1:443` alone.

**The code store's name** is how people's CLI and agents' computers
reach your apps' source, as they reach any code store. nginx passes on
its API alone, not git's own protocol. Every read or write of an app's
source carries a short-lived token signed by Fragment's code-store key
(Step 6), for that one app, so a call without one is refused.

**The box's own calls stay in the box.** Fragment calls the door and the
code store, and agents' computers reach the platform. So in the box, the
names resolve to the box itself, where nginx also listens on 443:

```sh
echo '127.0.0.1 chat.example.net door.example.net code.example.net' | sudo tee -a /etc/hosts
sudo nginx -t && sudo systemctl restart nginx
```

**pf, on the Mac.** pf sends the tailnet's port 443 to the VM's port
8791 on the Mac's loopback, and the tailnet's port 7301 to the VM's 7301
(Step 2), and lets nothing else reach either. Write
`/etc/pf.anchors/fragment-box`, with `TAILNET_IP` replaced:

```
rdr inet proto tcp from any to TAILNET_IP port 443 -> 127.0.0.1 port 8791
rdr inet proto tcp from any to TAILNET_IP port 7301 -> 127.0.0.1 port 7301
pass in quick on lo0 proto tcp from any to any port { 8791, 7301 }
pass in quick proto tcp from 100.64.0.0/10 to 127.0.0.1 port { 8791, 7301 }
block drop in quick proto tcp from any to any port { 8791, 7301 }
```

Your tailnet's rules let only the Macs you add reach port 7301
([prepare.md](prepare.md#tailscale)), and the placer believes only what
each one signs.

A LaunchDaemon loads it at every boot. Write
`/Library/LaunchDaemons/chat.finite.fragment-box-pf.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>chat.finite.fragment-box-pf</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string><string>-c</string>
    <string>sleep 20; /sbin/pfctl -a com.apple/fragment-box -f /etc/pf.anchors/fragment-box; /sbin/pfctl -E</string>
  </array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
```

Load it now:

```sh
sudo chown root:wheel /Library/LaunchDaemons/chat.finite.fragment-box-pf.plist
sudo chmod 0644 /Library/LaunchDaemons/chat.finite.fragment-box-pf.plist
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-box-pf.plist
```

**Check:**

- on the Mac, `sudo pfctl -a com.apple/fragment-box -s nat` shows both
  `rdr` lines;
- from a tailnet device, `curl -sS -o /dev/null -w '%{http_code}\n'
  https://chat.example.net/` prints `502` (nginx answers with a valid
  certificate; the stack isn't running yet). It prints `200` after
  Step 11;
- from another machine on your office network, Studio A's LAN address
  refuses ports 443, 8791 and 7301;
- in the box, `sudo systemctl start fragment-box-cert` logs "nginx
  serves: serial=…": Step 7's certificate, and the renewal sees it.

## Step 9. Sign-in: tsidp and the door

**tsidp** is Tailscale's OpenID Connect provider. It runs in the box as
its own tailnet device, `idp`. Download its release binary from
github.com/tailscale/tsidp (release v0.0.18, the one Finite has tested),
check it against the release's `checksums.txt`, and install it as
`/usr/local/bin/tsidp`. Then write
`/etc/systemd/system/tsidp.service`:

```ini
[Unit]
Description=tsidp, sign-in for the tailnet
After=network-online.target
Wants=network-online.target

[Service]
Environment=TAILSCALE_USE_WIP_CODE=1
ExecStart=/usr/local/bin/tsidp -dir /var/lib/tsidp -hostname idp
StateDirectory=tsidp
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload && sudo systemctl enable --now tsidp
journalctl -u tsidp -n 20     # at its first start: a login link
```

Open the login link and add the device to your tailnet. Then, in the
admin console:

- approve the `idp` device, if your tailnet needs approval;
- disable its key expiry;
- put its tailnet address in your policy's `hosts`, as `idp`. The grants
  from [prepare.md](prepare.md#tailscale) then let people sign in there,
  and let Studio A register the door.

**Register the door at tsidp**, from the box. Its redirect is the door's
callback. The secret goes straight into a file:

```sh
umask 077
curl -sS --fail-with-body -H 'content-type: application/json' \
  -d '{"client_name":"Fragment","redirect_uris":["https://door.example.net/oidc/callback"],"grant_types":["authorization_code"],"response_types":["code"],"token_endpoint_auth_method":"client_secret_basic"}' \
  https://idp.<tailnet>/register > ~/fragment-box/secrets/registration.json
jq -r .client_secret ~/fragment-box/secrets/registration.json > ~/fragment-box/secrets/tsidp-client-secret
jq -r .client_id ~/fragment-box/secrets/registration.json      # note the client id
rm ~/fragment-box/secrets/registration.json
```

**The box's settings.** Step 11's `box.jsonc` names these:

| Setting | In `box.jsonc` | Value |
|---|---|---|
| The platform's URL | `platform_url` | `https://chat.example.net` |
| The apps' domain | `fragments` | `apps.example.net` |
| The door's URL | `door.public_url` | `https://door.example.net` |
| The provider | `door.provider.issuer` | tsidp's issuer, `https://idp.<tailnet>` |
| The door's client id | `door.provider.client_id` | from the registration above |
| The door's client secret | `door.provider.client_secret_file` | the file `~/fragment-box/secrets/tsidp-client-secret`, by its full path |
| The trusted email domains | `door.vouched_domains` | from [prepare.md](prepare.md#sign-in) |

Fragment makes the door's own secrets, its client at the platform, and an
operator key, at its first start (Step 12 uses the key).

**Check:** in the box, `curl -s
https://idp.<tailnet>/.well-known/openid-configuration | jq -r .issuer`
prints the issuer. Step 12 then signs someone in.

## Step 10. Models

In the box. Write the `models` block for Step 11's `box.jsonc`, naming
every slot. [prepare.md](prepare.md#models) has a complete one to start
from, and the rules it follows. Put the model key alone in
`~/fragment-box/secrets/model-key` (mode 0600). If all your models are
your own, put any word there: your servers ignore it. Fragment checks the
models when it starts, refuses to start if a slot breaks a rule, and
names in its log any slot you left out (each use of it then fails).

**Your own model servers** need an HTTPS name the box can reach. nginx in
the box serves `models.example.net` and passes each request to the right
server:

1. Add `models.example.net` to `LEGO_DOMAINS` in
   `/etc/fragment-box/cert.env` (Step 7), and run `sudo systemctl start
   fragment-box-cert`. Check that `sudo openssl x509 -in
   /etc/nginx/fragment/fullchain.pem -noout -ext subjectAltName` now
   names `models.example.net`. The timer keeps renewing it with the rest.
2. Add `models.example.net` to the box's `/etc/hosts` line (Step 8).
3. Add this to `/etc/nginx/conf.d/fragment.conf`, with your servers'
   addresses and ports. It listens on the box's own loopback only. Use
   Studio B's tailnet address (100.x), not its name: nginx won't start if
   a name can't be looked up. On Studio A itself, the Mac's address as the
   box sees it is `host.lima.internal`.

   ```nginx
   server {   # your own model servers, for the box alone
       listen 127.0.0.1:443 ssl;
       http2 on;
       server_name models.example.net;
       location / { proxy_pass http://<Studio B's 100.x>:<text server port>; }
       location /v1/embeddings { proxy_pass http://<Studio B's 100.x>:<embeddings server port>; }
       location /v1/audio/ { proxy_pass http://<Studio B's 100.x>:<transcription server port>; }
   }
   ```

   Leave out a `location` whose server you don't run. Have Studio B's
   servers listen on its tailnet address only. The tailnet encrypts the
   traffic between the Macs.
4. `sudo nginx -t && sudo systemctl reload nginx`.

No public DNS record is needed for `models.example.net`: only the box
looks it up.

**Check:** each model server answers from the box. The key goes to curl
on its standard input, never on its command line. Text models, at each
host your models file names (your provider's, or `models.example.net`):

```sh
printf 'header = "Authorization: Bearer %s"\n' "$(cat ~/fragment-box/secrets/model-key)" \
  | curl -sS -K - https://<its host>/v1/models | jq -r '.data[].id'
```

Embeddings, with your embeddings slot's host and model:

```sh
printf 'header = "Authorization: Bearer %s"\n' "$(cat ~/fragment-box/secrets/model-key)" \
  | curl -sS -K - -H 'content-type: application/json' \
    -d '{"model":"BAAI/bge-m3","input":"hello"}' \
    https://<its host>/v1/embeddings | jq '.data[0].embedding | length'
```

It prints the model's dimensions, such as `1024`. Transcription is
checked by a voice memo in Step 12.

## Step 11. The stack as a service

**In the box,** write `/etc/fragment-box/box.jsonc`, the box's settings
(JSON, with `//` comments allowed). Use the values from Steps 6, 9 and 10,
and the box's home folder (`echo $HOME`, such as `/home/fragment.guest`)
in each file's path:

```jsonc
{
  // where Fragment keeps all of its data (Step 6)
  "state_dir": "/var/lib/fragment-box",
  "platform_url": "https://chat.example.net",
  // each app is <name>.apps.example.net
  "fragments": "apps.example.net",
  // Step 9
  "door": {
    "public_url": "https://door.example.net",
    "provider": {
      "issuer": "https://idp.<tailnet>",
      "client_id": "<the door's client id>",
      "client_secret_file": "/home/fragment.guest/fragment-box/secrets/tsidp-client-secret"
    },
    "vouched_domains": ["example.com"]
  },
  // the placer's socket, in front of the engine (Step 4)
  "engine": "/run/sandcastle-placer/engine.sock",
  // the code store (Step 6)
  "codestore": {
    "url": "https://code.example.net",
    "org": "fragment-box",
    "key_file": "/home/fragment.guest/fragment-box/secrets/codestore-key.pem"
  },
  // Step 10: the models block, and the file holding each key it names
  "models": { "cheap": { "provider": "openai", "base_url": "https://models.example.net/v1",
                         "key": "fragment-model-key", "model": "<a fast text model>",
                         "price": { "input": 0, "output": 0 }, "private": true } },
  "model_keys": { "fragment-model-key": "/home/fragment.guest/fragment-box/secrets/model-key" }
}
```

The file holds no secrets: it names the files that do, and each of those
must be readable by the `fragment` user alone (mode 0600). Fragment
refuses to start without a provider or a code store, and never stands in
for either.

To let people connect Google, Salesforce or Slack, add a `connections`
block, now or any time later: [connections.md](connections.md).

Check it, as `fragment`. This reads every file the settings name, checks
the release's files, and asks the engine, changing nothing:

```sh
sudo chown root:"$(id -gn)" /etc/fragment-box/box.jsonc && sudo chmod 0640 /etc/fragment-box/box.jsonc
/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc
id -un; id -gn # the user and group the service runs as
```

Write `/etc/systemd/system/fragment-box.service`, with the user and group
`id` printed:

```ini
[Unit]
Description=Fragment
After=network-online.target sandcastle-engine.service sandcastle-placer.service macrofiche.service nginx.service tsidp.service
Wants=network-online.target sandcastle-engine.service sandcastle-placer.service macrofiche.service

[Service]
User=fragment
Group=fragment
ExecStart=/opt/fragment-box/current/bin/fragment-box run --config /etc/fragment-box/box.jsonc
# A stop sends Ctrl-C (SIGINT) to all of Fragment's processes: it stops
# celld, then exits cleanly. The agents' computers keep running, and each
# agent takes its own back when Fragment starts again
KillMode=control-group
KillSignal=SIGINT
TimeoutStopSec=90
# Fragment exits with an error when celld or OpenBao ends without a stop,
# and systemd starts it again 10 seconds later
Restart=on-failure
RestartSec=10

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload && sudo systemctl enable --now fragment-box
journalctl -fu fragment-box      # follow the first start
```

The first start downloads the agents' system image the release names (a
few GB) and the SimpleX doors' (a small one), once, and the engine
prepares them on the box: a few minutes.
Nothing is built from source on the box. `fragment-box check` stops if
`engine.json` names no `trusted_images` or `front_door` (Step 4), and
warns if the engine would still prepare the image in its own virtual
machine, which on a Mac takes about half an hour. Later starts, and the first
start of a release with the same image, take about a minute. Don't
restart Fragment while it prepares: the log says `still starting after N
min` each minute until then, and `ready` when Fragment answers.

**On the Mac,** a LaunchDaemon starts the VM at boot, as `fragment`,
before anyone logs in, and starts it again if it stops. It runs Lima
through a short script, which also ends Lima when the VM's own process
dies. Lima keeps running then and still lists the VM as `Running`, so
without the script the box would stay down. Write the script as
`~/fragment-box/fragment-box-vm`:

```sh
#!/bin/sh
# The box's VM, as its LaunchDaemon runs it: Lima in the foreground, ended
# when the VM's own process has died, so launchd starts the VM again.
#
# The VM runs in Virtualization.framework's process
# (com.apple.Virtualization.VirtualMachine), apart from Lima's host agent.
# When that process dies (killed, or ended by macOS under memory pressure),
# Lima's host agent outlives it: it answers each use of the VM with "Invalid
# virtual machine state" and `limactl list` still says Running, so
# `limactl start --foreground` never returns and launchd never starts it
# again. This script watches that one process, and ends Lima when it's gone.
#
# Usage, as the LaunchDaemon's program: fragment-box-vm <instance>
set -u
INSTANCE=${1:-box}
DIR=${LIMA_HOME:-$HOME/.lima}/$INSTANCE
LOOK_S=5     # how often the VM's process is looked at
EXIT_S=10    # how long Lima may take to end by itself once it's gone
BOOT_S=300   # how long the VM's process may take to appear after a start
HALT_S=15    # how long the VM's process may take to end after Lima did

say() { echo "$(date '+%Y-%m-%d %H:%M:%S') fragment-box-vm: $*"; }
nap() { sleep "$1" & wait $!; }
# The VM's process: the one holding the VM's disk (<instance>/disk, as Lima
# 2 names it) open. Lima's host agent doesn't; Virtualization.framework's
# process does.
vm_pid() { lsof -t "$DIR/disk" 2>/dev/null | head -n 1; }
# Lima's host agent for this VM, running
lima_runs() { p=$(cat "$DIR/ha.pid" 2>/dev/null) && [ -n "$p" ] && kill -0 "$p" 2>/dev/null; }
# A VM process that outlived its Lima holds the disk, so no start can
# follow: it gets $1 seconds to end by itself, then it ends.
end_left() {
  left=$(vm_pid)
  [ -n "$left" ] || return 0
  i=0
  while [ "$(vm_pid)" = "$left" ] && [ "$i" -lt "$1" ]; do nap 1; i=$((i + 1)); done
  [ "$(vm_pid)" = "$left" ] || return 0
  say "the VM's process $left outlived Lima: ending it"
  kill -KILL "$left"
  i=0
  while [ -n "$(vm_pid)" ] && [ "$i" -lt 10 ]; do nap 1; i=$((i + 1)); done
}

lima= vm=
# A stop asked for (launchd's SIGTERM): Lima stops the VM as it always did.
stop_asked() {
  say "asked to stop: stopping Lima"
  if [ -n "$lima" ]; then
    kill -TERM "$lima" 2>/dev/null
    wait "$lima"
    say "Lima ended ($?)"
  fi
  end_left "$HALT_S"
  exit 0
}
trap stop_asked TERM INT

lima_runs || end_left 0
limactl start "$INSTANCE" --foreground --tty=false &
lima=$!

waited=0
while kill -0 "$lima" 2>/dev/null; do
  nap "$LOOK_S"
  if [ -z "$vm" ]; then
    vm=$(vm_pid)
    if [ -n "$vm" ]; then
      say "watching the VM's process $vm"
      continue
    fi
    waited=$((waited + LOOK_S))
    [ "$waited" -ge "$BOOT_S" ] || continue
    say "no VM process $BOOT_S s after the start: stopping Lima, so launchd starts the VM again"
  elif [ "$(vm_pid)" = "$vm" ]; then
    continue
  else
    # a VM that stopped (shut down from inside) ends Lima by itself; one
    # whose process died doesn't
    i=0
    while kill -0 "$lima" 2>/dev/null && [ "$i" -lt "$EXIT_S" ]; do nap 1; i=$((i + 1)); done
    if ! kill -0 "$lima" 2>/dev/null; then
      say "the VM stopped, and Lima with it"
      wait "$lima"; exit $?
    fi
    say "the VM's process $vm died, and Lima still runs: stopping Lima, so launchd starts the VM again"
  fi
  kill -KILL "$lima"
  wait "$lima"
  end_left 0
  exit 1
done
wait "$lima"
```

Make it executable: `chmod 0755 ~/fragment-box/fragment-box-vm`. Then
write the LaunchDaemon in your home folder, as
`chat.finite.fragment-box-vm.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>chat.finite.fragment-box-vm</string>
  <key>UserName</key><string>fragment</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string>
    <string>/Users/fragment/fragment-box/fragment-box-vm</string>
    <string>box</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key><string>/Users/fragment</string>
    <key>LIMA_HOME</key><string>/Users/fragment/fragment-box/lima-home</string>
    <key>PATH</key><string>/Users/fragment/fragment-box/lima/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>30</integer>
  <key>ExitTimeOut</key><integer>60</integer>
  <key>WorkingDirectory</key><string>/Users/fragment/fragment-box</string>
  <key>StandardOutPath</key><string>/Users/fragment/fragment-box/vm.log</string>
  <key>StandardErrorPath</key><string>/Users/fragment/fragment-box/vm.log</string>
</dict>
</plist>
```

`ExitTimeOut` lets the box's Linux shut down cleanly when you stop or
restart the VM. Without it, macOS ends the VM 5 seconds after asking it
to stop, in the middle of that shutdown. Linux still has at most 30
seconds, so stop Fragment in the box before you stop the VM
([operate.md](operate.md#start-stop-and-restart)).

The VM is already running from Step 2. Once the log says `ready`, stop
Fragment in the box (`sudo systemctl stop fragment-box`). Then, on the
Mac, stop the VM, install the LaunchDaemon and let it start the VM.
Fragment starts again with it. This works in Terminal or over SSH:

```sh
limactl stop box
sudo install -o root -g wheel -m 0644 ~/chat.finite.fragment-box-vm.plist /Library/LaunchDaemons/
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-box-vm.plist
rm ~/chat.finite.fragment-box-vm.plist
```

**Check:**

- on the Mac, `sudo launchctl print system/chat.finite.fragment-box-vm |
  grep 'state ='` prints `state = running`, and `limactl list` shows
  `box` as `Running`;
- on the Mac, `grep fragment-box-vm: ~/fragment-box/vm.log | tail -1`
  says `watching the VM's process` and a number;
- in the box, `systemctl is-active sandcastle-engine sandcastle-placer
  macrofiche nginx tsidp fragment-box` prints `active` six times;
- in the box, `journalctl -u fragment-box | grep -c SELF-FENCE` prints
  `0`;
- `https://chat.example.net/` answers `200` from a tailnet device;
- systemd brings Fragment back when celld dies. In the box, stop celld
  as a crash would, then watch:

  ```sh
  sudo pkill -KILL -x celld
  journalctl -u fragment-box -n 30   # "exited by itself", then "Scheduled restart job"
  systemctl show fragment-box -p NRestarts    # 1
  ```

  `https://chat.example.net/` answers `200` again within about a minute.

## Step 12. First sign-in and a smoke test

From a person's laptop on the tailnet, with your Fragment administrator
watching:

1. Open `https://chat.example.net` and sign in. You pass through tsidp,
   then the door, then arrive at the platform.
2. Make an agent. It answers, on your model.
3. Ask it to run `uname -m` on its computer. It says `aarch64`.
4. Ask it to write a file. Then, in the box, restart Fragment (`sudo
   systemctl restart fragment-box`). Its computer keeps running through
   the restart. Ask the agent again: the file is still there.
5. Ask it to publish an app. The app opens at
   `https://<name>.apps.example.net`. Then ask the agent to open
   `https://chat.example.net` and the app's share link in its own
   computer's browser. Both load.
6. Send a voice memo, if you named a transcription model. It is
   transcribed.
7. Install the Fragment CLI on the laptop, and sign in with it:

   ```sh
   mkdir -p ~/.local/bin && curl -fsSL https://github.com/finitecomputer/fragment/releases/download/v0.15.26/fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin
   ~/.local/bin/fragment login --host https://chat.example.net
   ```

   Then, in an empty folder, make an app and deploy an edit to it: the
   CLI reads and writes the app's source at `code.example.net`.

   ```sh
   ~/.local/bin/fragment init smoke --template todo   # makes ./smoke, deploys it, prints its full name
   echo '<p>edited</p>' >> smoke/site/index.html
   ~/.local/bin/fragment deploy <its full name> --dir smoke
   ```
8. If your people use the Fragment iOS app (Finite tells you how to get
   it), type `https://chat.example.net` as its server, and sign in.
9. The operator key works. In the box, install the CLI with the same
   `curl` line as item 7, and set it up for operator tasks
   ([operate.md](operate.md#operator-tasks)):

   ```sh
   echo 'export FRAGMENT_HOST=https://chat.example.net FRAGMENT_OPERATOR_KEY_FILE=/var/lib/fragment-box/secrets/operator-key PATH=$HOME/.local/bin:$PATH' >> ~/.profile
   . ~/.profile
   fragment operator people
   ```

   It lists the people who have signed in.

**Check:** every item above works.

## Step 13. The first backup and a restore

Backups use [restic](https://restic.net), a widely used open-source
backup tool. It encrypts everything in the box before it leaves, sends
only what changed since the last backup, and checks what it stored.

Fragment's databases are consistent only while it is stopped, and
macrofiche tidies its repositories while it is idle. So each night a
timer stops Fragment and macrofiche, takes one snapshot of the box, and
starts them again: a few minutes down. Then, with Fragment running, old
snapshots are dropped, the first copy is checked, and the new snapshot
is copied off site. [operate.md](operate.md#backups) says
what a backup holds.

Everything in this step runs in the box, as root: `sudo -i`.

1. **Install restic 0.20.0** from its GitHub releases, and check it
   against the release's `SHA256SUMS`:

   ```sh
   V=0.20.0
   cd /tmp
   curl -fLO https://github.com/restic/restic/releases/download/v$V/restic_${V}_linux_arm64.bz2 \
     && curl -fLO https://github.com/restic/restic/releases/download/v$V/SHA256SUMS \
     && grep " restic_${V}_linux_arm64.bz2\$" SHA256SUMS | sha256sum -c \
     && bunzip2 -f restic_${V}_linux_arm64.bz2 \
     && install -m 0755 restic_${V}_linux_arm64 /usr/local/bin/restic
   restic version
   ```

   `SHA256SUMS.asc` from the same release is its signature, by restic's
   release key, `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907`.

2. **Make the passphrase:**

   ```sh
   install -d -m 0700 /etc/fragment-box/backup
   (umask 077; openssl rand -base64 32 > /etc/fragment-box/backup/password)
   ```

   Make its offline copy now ([prepare.md](prepare.md#secrets)). No
   backup can be opened without it.

3. **Let the box reach Studio B.** Give the box's root an SSH key that
   Studio B's `fragment` user accepts:

   ```sh
   install -d -m 0700 /root/.ssh
   ssh-keygen -t ed25519 -N '' -C fragment-box-backup -f /root/.ssh/fragment-backup
   cat >> /root/.ssh/config <<'EOF'
   Host studio-b
     HostName <Studio B's MagicDNS name>
     User fragment
     IdentityFile /root/.ssh/fragment-backup
   EOF
   cat /root/.ssh/fragment-backup.pub
   ```

   On Studio B, add that line to `~/.ssh/authorized_keys` of the
   `fragment` user, and make the folder: `mkdir -p ~/fragment-backups`.
   Then, in the box, `ssh studio-b true` accepts Studio B's host key and
   exits 0. On a Linux machine instead of Studio B, its user's home is
   `/home/<user>`, not `/Users/fragment`: use that in the next item.

4. **Write `/etc/fragment-box/backup/env`** (mode 0600), with your two
   places from [prepare.md](prepare.md#where-backups-go):

   ```sh
   # The first copy: Studio B, over the tailnet
   RESTIC_REPOSITORY=sftp:studio-b:/Users/fragment/fragment-backups/box
   RESTIC_PASSWORD_FILE=/etc/fragment-box/backup/password
   RESTIC_CACHE_DIR=/var/cache/restic
   # The off-site copy: your S3-compatible bucket, and the key for it
   FRAGMENT_BOX_COPY_TO=s3:https://<the service's S3 endpoint>/<bucket>/box
   AWS_ACCESS_KEY_ID=<the key's id>
   AWS_SECRET_ACCESS_KEY=<the key's secret>
   # The box
   FRAGMENT_BOX_BACKUP=/etc/fragment-box/backup
   FRAGMENT_BOX_RELEASE=/opt/fragment-box/current
   FRAGMENT_BOX_SANDCASTLE=<the folder Step 4 built sandcastle in>
   FRAGMENT_BOX_MACROFICHE=/home/fragment.guest/fragment-box/bin/macrofiche
   FRAGMENT_BOX_PORT=8790
   FRAGMENT_BOX_STORE_PORT=8792
   ```

   Some services also need `AWS_DEFAULT_REGION` (Cloudflare R2's is
   `auto`). With only one place, put it in `RESTIC_REPOSITORY`, leave the
   off-site lines out, and skip every command below and in
   [operate.md](operate.md#backups) that names `$FRAGMENT_BOX_COPY_TO`.

5. **Write `/etc/fragment-box/backup/paths`,** what a backup keeps:

   ```
   # Fragment's data, and its secrets: the host secret seals every person's Vault
   /var/lib/fragment-box
   # every app's source and history: macrofiche's state (Step 6)
   /home/fragment.guest/fragment-box/macrofiche/state
   # Fragment's settings; the box's secrets and certificate
   /etc/fragment-box/box.jsonc
   /home/fragment.guest/fragment-box
   /etc/nginx/fragment
   /etc/nginx/conf.d/fragment.conf
   /etc/sandcastle/engine.json
   /var/lib/tsidp
   /etc/hosts
   /etc/tmpfiles.d/thp.conf
   /etc/modules-load.d/vhost_vsock.conf
   # the box's services, and this backup's script
   /etc/systemd/system/*.service
   /etc/systemd/system/*.timer
   /usr/local/sbin/fragment-box-backup
   # the certificate's settings, DNS token, lego's account, and its script
   /etc/fragment-box/cert.env
   /etc/fragment-box/dns-token
   /var/lib/fragment-box-cert/lego
   /usr/local/sbin/fragment-box-cert
   ```

   Leave out a line for anything your box doesn't have, such as tsidp
   on a box with no tailnet.

   Then `/etc/fragment-box/backup/exclude`, what it leaves out:

   ```
   # Fragment's releases: installed again at restore, from Finite's file
   /home/fragment.guest/fragment-box/fragment-box-*.tar.gz*
   # macrofiche and its git: built again at Step 6, at the commit the backup names
   /home/fragment.guest/fragment-box/bin
   /home/fragment.guest/fragment-box/macrofiche/git-2.55.0
   # logs, by name: OpenBao's data folder holds .log files that are data
   /var/lib/fragment-box/logs
   /var/lib/fragment-box/openbao/openbao.log
   ```

6. **Write `/usr/local/sbin/fragment-box-backup`** (mode 0755). It
   refuses to back up while Fragment or macrofiche runs, or when a path
   in `paths` matches nothing (restic alone would skip it and still
   succeed). It records which Fragment release (and its celld), and which
   commits of sandcastle and macrofiche, wrote the data, beside it. A snapshot restic saved without reading every file is tagged
   `fragment-box-unfinished`: it is never kept, copied or restored, and
   the next tidy drops it.

   ```bash
   #!/bin/bash
   # The box's backups, with restic (operate.md, "Backups"). Its settings come
   # from /etc/fragment-box/backup/env, which its systemd units load.
   #
   #   fragment-box-backup backup   Fragment stopped: one snapshot of the box
   #   fragment-box-backup tidy     Fragment running: old snapshots dropped, the
   #                                repository checked, and copied off site
   set -euo pipefail
   conf=$FRAGMENT_BOX_BACKUP
   snapshots=(--host fragment-box --tag fragment-box)
   keep=(--keep-daily 7 --keep-weekly 5 --keep-monthly 12)

   case "${1:-}" in
   backup)
       # Fragment's databases are whole only while it is stopped, and
       # macrofiche's repositories while it is
       for port in "$FRAGMENT_BOX_PORT" "$FRAGMENT_BOX_STORE_PORT"; do
           listening=$(ss -Hltn "sport = :$port")
           if [ -n "$listening" ]; then
               echo "Fragment or macrofiche is running (port $port is open): stop both first" >&2
               exit 1
           fi
       done
       # every path named must be here: restic skips a missing one, and succeeds
       while read -r path || [ -n "$path" ]; do
           case "$path" in '' | '#'*) continue ;; esac
           if ! compgen -G "$path" > /dev/null; then
               echo "$path is in $conf/paths, but not on this box" >&2
               exit 1
           fi
       done < "$conf/paths"
       # the code that wrote this data, kept with it: a restore installs it
       commit() { git -c safe.directory="$1" -C "$1" rev-parse HEAD; }
       fragment=$("$FRAGMENT_BOX_RELEASE/bin/fragment-box" version)
       sandcastle=$(commit "$FRAGMENT_BOX_SANDCASTLE")
       macrofiche=$(readlink -f "$FRAGMENT_BOX_MACROFICHE")
       printf '%s\nsandcastle %s\nmacrofiche %s\n' "$fragment" "$sandcastle" "$macrofiche" > "$conf/versions"
       # a snapshot counts only once restic read every file: one it saved
       # with files it couldn't read (exit 3) keeps the "unfinished" tag
       restic backup --host fragment-box --tag fragment-box-unfinished \
           --files-from "$conf/paths" --exclude-file "$conf/exclude" "$conf"
       saved=$(restic snapshots --host fragment-box --tag fragment-box-unfinished --json | jq -r 'max_by(.time) | .id')
       restic tag --set fragment-box "$saved"
       ;;
   tidy)
       restic snapshots --host fragment-box --tag fragment-box-unfinished --json |
           jq -r '.[].id' | xargs -r restic forget --retry-lock 10m
       restic forget "${snapshots[@]}" "${keep[@]}" --prune --retry-lock 10m
       restic check --retry-lock 10m
       if [ -n "${FRAGMENT_BOX_COPY_TO:-}" ]; then
           restic -r "$FRAGMENT_BOX_COPY_TO" copy --from-repo "$RESTIC_REPOSITORY" \
               --from-password-file "$RESTIC_PASSWORD_FILE" "${snapshots[@]}" --retry-lock 10m
           restic -r "$FRAGMENT_BOX_COPY_TO" forget "${snapshots[@]}" "${keep[@]}" --prune --retry-lock 10m
       fi
       ;;
   *)
       echo "usage: fragment-box-backup backup|tidy" >&2
       exit 2
       ;;
   esac
   ```

7. **Write the three units.** `/etc/systemd/system/fragment-box-backup.service`
   stops Fragment and macrofiche while it runs, and starts them again
   when it ends, whether the backup worked or not. A backup that takes
   more than two hours is stopped, so Fragment is never down longer than
   that:

   ```ini
   [Unit]
   Description=Back up the Fragment box (Fragment and macrofiche stopped meanwhile)
   Conflicts=fragment-box.service macrofiche.service
   After=fragment-box.service macrofiche.service
   OnSuccess=macrofiche.service fragment-box.service fragment-box-backup-tidy.service
   OnFailure=macrofiche.service fragment-box.service

   [Service]
   Type=oneshot
   TimeoutStartSec=2h
   EnvironmentFile=/etc/fragment-box/backup/env
   ExecStart=/usr/local/sbin/fragment-box-backup backup
   ```

   `/etc/systemd/system/fragment-box-backup-tidy.service`, which runs
   after each good backup, with Fragment up:

   ```ini
   [Unit]
   Description=Drop old Fragment backups, check them, and copy them off site

   [Service]
   Type=oneshot
   TimeoutStartSec=12h
   EnvironmentFile=/etc/fragment-box/backup/env
   ExecStart=/usr/local/sbin/fragment-box-backup tidy
   ```

   and `/etc/systemd/system/fragment-box-backup.timer`, at your quiet
   hour in your time zone:

   ```ini
   [Unit]
   Description=Back up the Fragment box each night

   [Timer]
   OnCalendar=*-*-* 03:30:00 Europe/London

   [Install]
   WantedBy=timers.target
   ```

   `systemd-analyze calendar '*-*-* 03:30:00 Europe/London'` shows when
   it next runs.

8. **Make the two repositories, and take the first backup:**

   ```sh
   set -a; . /etc/fragment-box/backup/env; set +a
   restic init
   restic -r "$FRAGMENT_BOX_COPY_TO" init --from-repo "$RESTIC_REPOSITORY" \
     --from-password-file "$RESTIC_PASSWORD_FILE" --copy-chunker-params
   systemctl daemon-reload
   systemctl enable --now fragment-box-backup.timer
   systemctl start fragment-box-backup
   journalctl -u fragment-box-backup -u fragment-box-backup-tidy -n 40
   ```

   `systemctl start fragment-box-backup` returns once the snapshot is
   taken and Fragment is starting again. The first backup copies
   everything, so it takes longer than later ones. If it is stopped at
   two hours, take the first one by hand, with no time limit:

   ```sh
   systemctl stop fragment-box macrofiche
   fragment-box-backup backup     # with the env loaded, as above
   systemctl start macrofiche fragment-box
   fragment-box-backup tidy       # checks it, and copies it off site
   ```

9. **Restore it once,** into a scratch VM on Studio B, as
   [operate.md](operate.md#test-a-restore) says.

**Check:**

- `restic snapshots` lists one snapshot, and so does `restic -r
  "$FRAGMENT_BOX_COPY_TO" snapshots` once the tidy job has finished;
- `systemctl show -p Result fragment-box-backup fragment-box-backup-tidy`
  prints `Result=success` twice;
- `systemctl list-timers fragment-box-backup.timer` shows tonight's run;
- `https://chat.example.net/` answers `200` again;
- the test restore lists the person from Step 12, who signs in there
  and sees their agent's chat and files.

## Step 14. A reboot on purpose

Reboot Studio A the way you will in future, as
[operate.md](operate.md#after-a-mac-restarts) says for a planned
reboot, as `fragment`. Have someone at the Mac this first time, in case
it stops at the unlock screen. Time it.

**Check:** with nobody at the Mac and nobody logged in to it,
`https://chat.example.net/` answers `200` again, and the person from
Step 12 is still signed in. In the box, this prints `Stopped
fragment-box.service - Fragment.`, Fragment's last start or stop before
the reboot:

```sh
journalctl -b -1 -u fragment-box -o cat | grep -E '^(Started|Stopped) ' | tail -n 1
```

If it
doesn't come back, see
[troubleshoot.md](troubleshoot.md#after-a-reboot-the-site-never-comes-back).

## When you're done

- Make offline copies of the host secret, OpenBao's state, the operator
  key and the backups' passphrase ([prepare.md](prepare.md#secrets)).
  Read one back to be sure it's whole.
- Put the [daily health check](operate.md#the-daily-health-check) on a
  schedule.
- Tell your people what works differently on your own Macs
  ([README.md](README.md#what-works-differently-on-your-own-macs)).

## Another Mac for agents' computers

Each Mac you add runs more agents' computers, so more agents can be
awake at once ([prepare.md](prepare.md#what-each-mac-does)). Add one at
any time after the install. Here it is Studio B. Give each further Mac
its own name in place of `studio-b`, and its own tailnet address in
place of `STUDIO_B_IP`. Add its rules to your tailnet policy first
([prepare.md](prepare.md#tailscale)).

Studio A's box must take port 7301 from the tailnet: Studio B's
computers save their work, and reach Fragment, through it. A box
installed before it had a placer adds port 7301 at a planned VM restart
([operate.md](operate.md#upgrades)). On Studio A, check that `sudo pfctl
-a com.apple/fragment-box -s nat` shows an `rdr` line for port 7301, and
that `lsof -nP -iTCP:7301 -sTCP:LISTEN` shows `127.0.0.1:7301`.

### On Studio B: macOS, Tailscale and a VM

Steps 0 and 1, as for Studio A. Then Step 2, with these changes:

- the VM is called `computers`: write `~/fragment-box/computers.yaml`,
  and start it with `limactl start --name=computers --tty=false
  ./computers.yaml`;
- its `memory` is the Mac's less 16 GB, and its `disk` is `"200GiB"`;
- only port 7300 leaves it, where Studio A reaches its computers:

  ```yaml
  portForwards:
    - guestPort: 7300
      hostIP: "127.0.0.1"
      hostPort: 7300
    - guestPortRange: [1, 65535]
      guestIP: "0.0.0.0"
      ignore: true
    - guestPortRange: [1, 65535]
      guestIP: "127.0.0.1"
      ignore: true
  ```

In the VM (`limactl shell computers`), Step 3, as written.

**Check:** as Step 2's, with `computers` in place of `box`.

### In Studio B's VM: the engine and the node

**The engine:** Step 4's, up to the placer, with these settings in
`/etc/sandcastle/engine.json`:

- `client_uid` and `client_gid`: this VM's user's ids (`id -u`, `id -g`);
- `memory_mib_max`: the VM's memory less 4 GB, in MiB;
- `front_door`: the same names as Studio A's, sent to Studio A over the
  tailnet, so these agents reach your platform and apps as Studio A's do:

  ```json
  "front_door": { "hosts": ["chat.example.net", "door.example.net", "code.example.net", "*.apps.example.net"],
                  "ports": { "443": "TAILNET_IP:443" } }
  ```

- `trusted_images`: as on Studio A. You copy Studio A's list here below.

Leave out `kernel_args`, as on Studio A. Skip Step 4's placer: Studio
A's places computers here.

**The node** offers this VM's engine to Studio A on port 7300, and
believes only calls signed with a secret the two Macs share. Make the
secret, without showing it:

```sh
sudo install -d -m 0700 -o "$(id -un)" -g "$(id -gn)" /etc/sandcastle-node
(umask 077; openssl rand -hex 32 > /etc/sandcastle-node/node.secret)
```

Write its settings, with Studio A's `TAILNET_IP`:

```sh
sudo tee /etc/sandcastle-node/node.json >/dev/null <<'EOF'
{
  "listen": "127.0.0.1:7300",
  "engine": "/var/lib/sandcastle/engine.sock",
  "ports": "/var/lib/sandcastle/ports.sock",
  "egress": "/run/sandcastle-node/egress.sock",
  "secret_file": "/etc/sandcastle-node/node.secret",
  "platform": "http://TAILNET_IP:7301",
  "labels": { "node": "studio-b" }
}
EOF
```

The node runs as the engine's client, as the placer does on Studio A.
Write `/etc/systemd/system/sandcastle-node.service`, with the user and
group `id -un; id -gn` print:

```ini
[Unit]
Description=sandcastle node
After=network-online.target sandcastle-engine.service
Wants=network-online.target sandcastle-engine.service

[Service]
User=fragment
Group=fragment
ExecStart=/opt/sandcastle/bin/sandcastle-node serve --config /etc/sandcastle-node/node.json
RuntimeDirectory=sandcastle-node
NoNewPrivileges=yes
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload && sudo systemctl enable --now sandcastle-node
```

**Check:**

- `journalctl -u sandcastle-engine -n 5` says `serving on
  /var/lib/sandcastle/engine.sock`, then `front door:` with your names
  and `443 to TAILNET_IP:443`;
- `journalctl -u sandcastle-node -n 5` says `serving on 127.0.0.1:7300`
  and `to http://TAILNET_IP:7301`;
- `curl -s -o /dev/null -w '%{http_code}\n' http://TAILNET_IP:7301/`
  prints `404`: Studio A's placer answers, where this VM's computers'
  saves go.

### On Studio B: pf, and the VM at boot

pf sends the tailnet's port 7300 to the VM's, and lets nothing else
reach it. Write `/etc/pf.anchors/fragment-computers`, with
`STUDIO_B_IP` replaced:

```
rdr inet proto tcp from any to STUDIO_B_IP port 7300 -> 127.0.0.1 port 7300
pass in quick on lo0 proto tcp from any to any port 7300
pass in quick proto tcp from 100.64.0.0/10 to 127.0.0.1 port 7300
block drop in quick proto tcp from any to any port 7300
```

Then a LaunchDaemon that loads it at every boot,
`/Library/LaunchDaemons/chat.finite.fragment-computers-pf.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>chat.finite.fragment-computers-pf</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string><string>-c</string>
    <string>sleep 20; /sbin/pfctl -a com.apple/fragment-computers -f /etc/pf.anchors/fragment-computers; /sbin/pfctl -E</string>
  </array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
```

```sh
sudo chown root:wheel /Library/LaunchDaemons/chat.finite.fragment-computers-pf.plist
sudo chmod 0644 /Library/LaunchDaemons/chat.finite.fragment-computers-pf.plist
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-computers-pf.plist
```

The VM starts at boot as Studio A's does (Step 11): the same script,
`~/fragment-box/fragment-box-vm`, and a LaunchDaemon written as Step 11's,
with `computers` in place of `box` in its label and its last argument:
`chat.finite.fragment-computers-vm`. Then:

```sh
limactl stop computers
sudo install -o root -g wheel -m 0644 ~/chat.finite.fragment-computers-vm.plist /Library/LaunchDaemons/
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-computers-vm.plist
rm ~/chat.finite.fragment-computers-vm.plist
```

**Check:**

- `sudo pfctl -a com.apple/fragment-computers -s nat` shows the `rdr`
  line;
- `limactl list` shows `computers` as `Running`;
- from Studio A's box, `curl -s -o /dev/null -w '%{http_code}\n'
  http://STUDIO_B_IP:7300/v1/health` prints `401`: the node answers, and
  refuses a call that isn't signed;
- from another machine on your office network, Studio B's LAN address
  refuses port 7300.

### The agents' system image list

Studio B's engine trusts the same agents' system image as Studio A's.
From a computer of yours that reaches both Macs by SSH, copy Studio A's
list into Studio B's VM, with your Macs' MagicDNS names:

```sh
ssh fragment@<Studio A> '. ~/.zprofile; limactl shell box -- cat /etc/sandcastle/release-images.json' \
  | ssh fragment@<Studio B> '. ~/.zprofile; limactl shell computers -- sh -c "sudo tee /etc/sandcastle/release-images.json.new >/dev/null && sudo jq -e .images /etc/sandcastle/release-images.json.new >/dev/null && sudo mv /etc/sandcastle/release-images.json.new /etc/sandcastle/release-images.json && echo copied"'
```

It prints `copied`. If it doesn't, Studio B keeps the list it had: run
it again. Do this again after each `activate`: at each upgrade, before
Fragment starts on the new release ([operate.md](operate.md#upgrades)),
and in a restore that puts an older release back
([operate.md](operate.md#restore)).

**Check:** `sha256sum /etc/sandcastle/release-images.json` prints the
same in Studio B's VM as in Studio A's box.

### On Studio A: add Studio B to the placer

Copy the node's secret into the box, the same way, without showing it:

```sh
ssh fragment@<Studio B> '. ~/.zprofile; limactl shell computers -- cat /etc/sandcastle-node/node.secret' \
  | ssh fragment@<Studio A> '. ~/.zprofile; limactl shell box -- sh -c "umask 077; cat > ~/fragment-box/secrets/studio-b.secret"'
```

In the box, `wc -c < ~/fragment-box/secrets/studio-b.secret` prints
`65`. Then add Studio B to `engines` in
`/etc/sandcastle-placer/placer.json` (`sudo nano` it), with the box's
home folder in the path, as in Step 11:

```json
  "engines": [
    { "id": "studio-a", "socket": "/var/lib/sandcastle/engine.sock" },
    { "id": "studio-b", "node": "http://STUDIO_B_IP:7300",
      "secret_file": "/home/fragment.guest/fragment-box/secrets/studio-b.secret" }
  ]
```

The placer reads its settings only when it starts. Restart it in a
quiet hour, in the box, with Fragment running:

```sh
sudo jq -e . /etc/sandcastle-placer/placer.json >/dev/null \
  && sudo systemctl restart sandcastle-placer \
  && sleep 10 \
  && /opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc
```

Awake agents' computers keep running while the placer restarts, and
their agents pause for a few seconds
([operate.md](operate.md#start-stop-and-restart)).

**Check:**

- `check` prints a line for each Mac: `machine studio-a (this Mac): up`,
  and `machine studio-b (over the tailnet): up`, each with its room for
  computers;
- within 10 minutes, Studio A has Studio B download the agents' system
  image, which can take up to half an hour. From then on, a computer
  starts again on the Mac it ran on last while that Mac has room, and
  otherwise on the Mac with the most room. A person's agents share one
  computer, and one that has never run goes to the Mac with the most
  room. So have someone who has never used an agent make one and open
  its chat, then run `check` again: it counts the computers placed on
  each Mac.

### Taking a Mac out

In a quiet hour, first stop the Mac's VM, on that Mac, and keep it from
starting again:

```sh
sudo launchctl bootout system/chat.finite.fragment-computers-vm
sudo launchctl bootout system/chat.finite.fragment-computers-pf
sudo rm /Library/LaunchDaemons/chat.finite.fragment-computers-vm.plist /Library/LaunchDaemons/chat.finite.fragment-computers-pf.plist
```

Its computers end with its VM, so none runs in two places. After up to
2 minutes, those that were at work or always on start again on a Mac
that remains, from their last saves. The others start there the next
time their agents are used.

Then, in the box on Studio A, remove the Mac's line from `engines` in
`/etc/sandcastle-placer/placer.json`, and run the same `jq … &&
systemctl restart sandcastle-placer …` commands as above. Delete its
secret from `~/fragment-box/secrets/`. In your tailnet policy, remove
the two rules for its computers: port 7300 from Studio A's rule to it,
and its own rule to Studio A ([prepare.md](prepare.md#tailscale)). If
it holds your backups, keep its `hosts` entry and port 22.

**Check:** `check` no longer names it.
