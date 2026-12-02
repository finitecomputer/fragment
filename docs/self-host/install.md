# Install

This guide installs Fragment on Studio A, step by step. Each step ends
with a check. Don't go on until the check passes; if it fails, look in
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
| `apps.example.net` | Your apps' domain (each app is `<name>.apps.example.net`) |
| `models.example.net` | Your own model servers' name, if you run any (Step 10) |
| `TAILNET_IP` | Studio A's tailnet address, 100.x.y.z (Step 1) |
| `<tailnet>` | Your tailnet's DNS name, such as `tail1234.ts.net` (admin console, DNS) |

## Step 0. macOS (each Mac)

A person at the Mac does this step.

Create a macOS admin user named `fragment`, and log in as it. Then, in
Terminal:

```sh
sysctl -n machdep.cpu.brand_string   # Apple M3, M4 or later (not M1 or M2)
sw_vers -productVersion              # 15.0 or later
sudo pmset -a sleep 0 disksleep 0 powernap 0 autorestart 1 womp 1
pmset -g | egrep 'sleep|autorestart|womp'
fdesetup status                      # matches your FileVault decision
```

In System Settings:

- **General > Software Update > Automatic Updates:** turn off "Install
  macOS updates".
- **General > Sharing:** turn on Remote Login, for `fragment` only, and
  Screen Sharing.
- **Network > Firewall:** off, or on with `limactl` allowed to accept
  incoming connections. pf and your tailnet's access rules guard the box.
- **Users & Groups:** automatic login of `fragment`, if FileVault is off.

**Check:** `pmset -g` shows `sleep 0` and `autorestart 1`, and `ssh
fragment@<the Mac's LAN address> true` works from another machine on
your network.

## Step 1. Tailscale (each Mac)

A person at the Mac does this step.

Install Tailscale's Standalone variant for macOS from tailscale.com.
macOS asks to allow its system extension and its VPN configuration:
click Allow at the Mac. Log in as your organisation's admin.

In the Tailscale admin console:

- disable key expiry for the Mac;
- note its tailnet address (Studio A's is `TAILNET_IP`);
- tag it, if your access rules use tags.

```sh
/Applications/Tailscale.app/Contents/MacOS/Tailscale status
/Applications/Tailscale.app/Contents/MacOS/Tailscale ip -4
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
curl -fLO https://github.com/lima-vm/lima/releases/download/v$V/lima-$V-Darwin-arm64.tar.gz
curl -fLO https://github.com/lima-vm/lima/releases/download/v$V/SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS
tar -xzf lima-$V-Darwin-arm64.tar.gz -C lima
echo 'export LIMA_HOME=~/fragment-box/lima-home PATH=~/fragment-box/lima/bin:$PATH' >> ~/.zprofile
. ~/.zprofile
```

Every later `limactl` command on the Mac relies on that line.

Write `~/fragment-box/box.yaml`, with `TAILNET_IP` replaced. Size `cpus`,
`memory` and `disk` from [prepare.md](prepare.md#hardware). The image is
pinned by its digest. Nothing on the Mac is shared in, and only the front
door's port, 8791, leaves the VM:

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
    hostIP: "TAILNET_IP"
    hostPort: 8791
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
limactl shell box -- ls -l /dev/kvm             # crw-rw---- 1 root kvm ...
limactl shell box -- sudo dmesg | grep -i kvm   # ... initialized
```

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
cat /sys/kernel/mm/transparent_hugepage/enabled   # should show [always]
```

Install Rust as sandcastle's `docs/mac.md` step 5 does: rustup-init,
checked against its published SHA-256, then the pinned toolchain. Then:

```sh
rustup target add wasm32-unknown-unknown
cargo install worker-build --version 0.8.5 --locked
```

**Check:** `clang --print-targets | grep wasm32` lists wasm32, and
`rustc -V` prints the pinned toolchain.

## Step 4. The sandcastle engine

The engine starts each agent's computer as a microVM. In the box, follow
sandcastle's `docs/mac.md` (github.com/finitecomputer/sandcastle, branch
`node`), steps 4 to 6:

- build sandcastle from `node`, and libkrun and libkrunfw at its pins;
- install them owned by root under `/opt/sandcastle`;
- run the engine as the `sandcastle-engine` systemd service.

Skip its step 7. Fragment talks to the engine's socket directly.

Set these in `/etc/sandcastle/engine.json`:

- `client_uid` and `client_gid`: the `fragment` user's ids in the box
  (`id -u`, `id -g`; Lima gives it the Mac user's, such as 501).
- `memory_mib_max`: the computers' budget, the box's memory less 8 GB, in
  MiB ([prepare.md](prepare.md#hardware)).
- `front_door`: sends the box's own names on port 443 to nginx in the
  box, so agents can open your platform and apps:

  ```json
  "front_door": { "hosts": ["chat.example.net", "door.example.net", "*.apps.example.net"],
                  "ports": { "443": "127.0.0.1:443" } }
  ```

**Check:**

- `journalctl -u sandcastle-engine -n 5` says `serving on
  /var/lib/sandcastle/engine.sock`;
- the driver's `boot --n 5` (`docs/mac.md` step 6) reports
  `start_to_ready_ms`, and its `exec` says `"pass": true`.

## Step 5. celld

celld is the runtime that runs Fragment. In the box, build it from its
`selfhost` branch. On arm64 Linux, the build must name its target's
config, which pins the V8 engine it links:

```sh
git clone -b selfhost https://github.com/finitecomputer/celld ~/src/celld && cd ~/src/celld
git log -1 --format='%h %cs'     # note it: a rollback names this
cargo --config .cargo/aarch64-unknown-linux-gnu.toml build --release --locked -p celld
install -D -m 0755 target/release/celld ~/fragment-box/bin/celld-$(git rev-parse --short HEAD)
ln -sfn celld-$(git rev-parse --short HEAD) ~/fragment-box/bin/celld
```

**Check:** `~/fragment-box/bin/celld --version` prints `celld` and its V8
version. A build that stops with "no pinned V8 archive for
aarch64-unknown-linux-gnu" is missing the `--config`.

## Step 6. Fragment

In the box. Check out the release commit Finite gives you:

```sh
git clone https://github.com/finitecomputer/fragment ~/src/fragment && cd ~/src/fragment
git checkout <the release commit>
```

**All of Fragment's data lives inside this folder:**

- `cell/.celld/dev/` holds every person's data, apps' data and
  computers' saves;
- `target/devstack/` holds the host secret, OpenBao and the operator key.

Never run `cargo xtask dev --clean`, `cargo clean` or `git clean` here.
Each one deletes data ([operate.md](operate.md#never-run-these)).

**Check:** `cargo xtask build --dev` finishes without an error.

**The code store, macrofiche.** Every app's source and history is git,
kept in the box by macrofiche. It runs as the `fragment` user, as a
service of its own, so restarting Fragment never restarts it. In the
box, build it and its own copy of git at the commit Finite gives you:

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

Write `/etc/systemd/system/macrofiche.service`:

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
  refuses a call Fragment didn't sign.

## Step 7. Names, DNS and the certificate

1. **Create the three DNS records** from [prepare.md](prepare.md#domain-dns-and-the-certificate)
   now, before anyone looks the names up. A name looked up before its
   record exists is remembered as missing for up to an hour.
2. **Get the certificate** with lego 5.8.2 or a later 5.x, in the box.
   Download it from its GitHub releases and check it against its
   `checksums.txt`. Put your DNS host's token in
   `~/fragment-box/secrets/dns-token` (mode 0600). Every lego provider's
   variable takes a `_FILE` suffix, so the token stays in that file.
   This example is for Cloudflare's DNS; use your DNS host's lego
   provider and its variable:

   ```sh
   export CF_DNS_API_TOKEN_FILE=~/fragment-box/secrets/dns-token
   lego run --accept-tos --email <your admin's email> --dns cloudflare \
     --dns.resolvers <your zone's name server>:53 --path ~/fragment-box/lego \
     -d chat.example.net -d door.example.net -d '*.apps.example.net'
   sudo install -D -m 0644 ~/fragment-box/lego/certificates/chat.example.net.crt /etc/nginx/fragment/fullchain.pem
   sudo install -D -m 0600 ~/fragment-box/lego/certificates/chat.example.net.key /etc/nginx/fragment/key.pem
   ```

   `--dns.resolvers` asks your zone's own name servers, so the challenge
   doesn't wait on a cached answer.
3. **Renew it on a timer:** a systemd timer, daily, that runs the same
   `lego run` with `--renew-days 30` (it renews only when due), installs
   the two files again, and reloads nginx.

**Check:**

- `dig +short chat.example.net @1.1.1.1` prints `TAILNET_IP`;
- `openssl x509 -in /etc/nginx/fragment/fullchain.pem -noout -enddate
  -ext subjectAltName` names all three names;
- `systemctl list-timers | grep lego` shows the renewal.

## Step 8. The front door

**nginx, in the box.** Write `/etc/nginx/conf.d/fragment.conf`, with your
names. The stack trusts the host and scheme nginx forwards, so nginx sets
both on every request:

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
ssl_protocols TLSv1.2 TLSv1.3;
server {   # the platform and its apps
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

**The box's own calls stay in the box.** Fragment calls the door, and
agents' computers reach the platform. So in the box, the names resolve to
the box itself, where nginx also listens on 443:

```sh
echo '127.0.0.1 chat.example.net door.example.net' | sudo tee -a /etc/hosts
sudo nginx -t && sudo systemctl restart nginx
```

**pf, on the Mac.** pf sends the tailnet's port 443 to the VM's port
8791, and lets nothing else reach 8791. Write
`/etc/pf.anchors/fragment-box`, with `TAILNET_IP` replaced:

```
rdr inet proto tcp from any to TAILNET_IP port 443 -> TAILNET_IP port 8791
pass in quick on lo0 proto tcp from any to any port 8791
pass in quick proto tcp from 100.64.0.0/10 to TAILNET_IP port 8791
block drop in quick proto tcp from any to any port 8791
```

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

- on the Mac, `sudo pfctl -a com.apple/fragment-box -s nat` shows the
  `rdr` line;
- from a tailnet device, `curl -sS -o /dev/null -w '%{http_code}\n'
  https://chat.example.net/` prints `502` (nginx answers with a valid
  certificate; the stack isn't running yet). It prints `200` after
  Step 11;
- from another machine on your office network, Studio A's LAN address
  refuses ports 443 and 8791.

## Step 9. Sign-in: tsidp and the door

**tsidp** is Tailscale's OpenID Connect provider. It runs in the box as
its own tailnet device, `idp`. Download its release binary from
github.com/tailscale/tsidp, check it against the release's
`checksums.txt`, and install it as `/usr/local/bin/tsidp`. Then write
`/etc/systemd/system/tsidp.service`:

```ini
[Unit]
Description=tsidp, sign-in for the tailnet
After=network-online.target
Wants=network-online.target

[Service]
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
- add a grant that lets Studio A register clients at tsidp:

```hujson
{ "src": ["<Studio A, by tag or address>"], "dst": ["<the idp device>"],
  "app": { "tailscale.com/cap/tsidp": [{ "allow_dcr": true, "users": ["*"], "resources": ["*"] }] } }
```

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

**The box's settings.** Step 11 gives the stack these:

| Setting | Value |
|---|---|
| The platform's URL | `https://chat.example.net` |
| The apps' domain | `apps.example.net` |
| The door's URL | `https://door.example.net` |
| The provider | tsidp's issuer, `https://idp.<tailnet>` |
| The door's client id | from the registration above |
| The door's client secret | the file `~/fragment-box/secrets/tsidp-client-secret` |
| The trusted email domains | from [prepare.md](prepare.md#sign-in) |

The stack makes the door's own secrets, and its client at the platform,
at its first start.

**Check:** in the box, `curl -s
https://idp.<tailnet>/.well-known/openid-configuration | jq -r .issuer`
prints the issuer. Step 12 then signs someone in.

## Step 10. Models

In the box. Write `~/fragment-box/models.jsonc`, a `models` block that
names every slot ([prepare.md](prepare.md#models)), in the shape of
`deploy/example.jsonc` in Fragment's checkout. Put the model key in
`~/fragment-box/secrets/model-key` (mode 0600). The stack checks the
block when it starts:

- each `base_url` is `https://` and a host name, with no port. An IP
  address, `localhost` or a LAN name is refused;
- each slot's `key` is a secret's name, not a path. The one key file's
  value is given to every slot;
- each slot on your own server names its `price` (zero, for example).

**Your own model servers** need an HTTPS name the box can reach. nginx in
the box serves `models.example.net` and passes it on:

1. Add `-d models.example.net` to Step 7's certificate.
2. Add `models.example.net` to the box's `/etc/hosts` line (Step 8).
3. Add an nginx `server` for it that listens on `127.0.0.1:443` only,
   with `proxy_pass` to the model server:
   - on Studio A itself: `http://host.lima.internal:<port>`, which is the
     Mac as the box sees it;
   - on Studio B: `http://<Studio B's MagicDNS name>:<port>`, over the
     tailnet, which encrypts it. Have Studio B's server listen on its
     tailnet address only.

No public DNS record is needed for `models.example.net`: only the box
looks it up.

**Check:** each model server answers from the box. The key goes to curl
on its standard input, never on its command line:

```sh
printf 'header = "Authorization: Bearer %s"\n' "$(cat ~/fragment-box/secrets/model-key)" \
  | curl -sS -K - https://<its host>/v1/models | jq -r '.data[].id'
```

## Step 11. The stack as a service

**In the box,** write `~/fragment-box/run.sh`. It sets the stack's
settings and runs it:

```sh
#!/bin/bash
set -euo pipefail
. "$HOME/.cargo/env"
cd "$HOME/src/fragment"
export CELLD_BIN=$HOME/fragment-box/bin/celld
export CELLD_CONTAINER_ENGINE=krun:/var/lib/sandcastle/engine.sock
export FRAGMENT_DEV_MODEL_KEY_FILE=$HOME/fragment-box/secrets/model-key
# apps' source: the box's macrofiche (Step 6)
export CODESTORAGE_API_URL=http://127.0.0.1:8792 CODESTORAGE_ORG=fragment-box
export CODESTORAGE_PRIVATE_KEY_FILE=$HOME/fragment-box/secrets/codestore-key.pem
# The box's settings from Step 9: the platform's URL, the apps' domain,
# the door's URL, tsidp's issuer, the door's client id and secret file,
# and the trusted email domains.
exec cargo xtask dev --runtime celld --codestore external \
  --real-agent --models "$HOME/fragment-box/models.jsonc"
```

```sh
chmod 0700 ~/fragment-box/run.sh
echo $HOME     # the box's home folder, used in the service below
```

Write `/etc/systemd/system/fragment-box.service`, with `ExecStart`
pointing at `run.sh` in that home folder:

```ini
[Unit]
Description=Fragment
After=network-online.target sandcastle-engine.service macrofiche.service nginx.service tsidp.service
Wants=network-online.target sandcastle-engine.service macrofiche.service

[Service]
User=fragment
Group=fragment
ExecStart=/home/fragment.guest/fragment-box/run.sh
KillMode=control-group
KillSignal=SIGINT
TimeoutStopSec=90
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload && sudo systemctl enable --now fragment-box
journalctl -fu fragment-box      # follow the first start
```

The first start builds the agents' system image, and takes much longer
than later starts, which take about a minute.

**On the Mac,** a LaunchAgent starts the VM when `fragment` logs in, and
starts it again if it stops. Write
`~/Library/LaunchAgents/chat.finite.fragment-box-vm.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>chat.finite.fragment-box-vm</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/fragment/fragment-box/lima/bin/limactl</string>
    <string>start</string>
    <string>box</string>
    <string>--foreground</string>
    <string>--tty=false</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>LIMA_HOME</key><string>/Users/fragment/fragment-box/lima-home</string>
    <key>PATH</key><string>/Users/fragment/fragment-box/lima/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>30</integer>
  <key>ProcessType</key><string>Background</string>
  <key>WorkingDirectory</key><string>/Users/fragment/fragment-box</string>
  <key>StandardOutPath</key><string>/Users/fragment/fragment-box/vm.log</string>
  <key>StandardErrorPath</key><string>/Users/fragment/fragment-box/vm.log</string>
</dict>
</plist>
```

The VM is already running from Step 2. Stop it, then let the LaunchAgent
start it:

```sh
limactl stop box
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/chat.finite.fragment-box-vm.plist
```

**Check:**

- in the box, `systemctl is-active sandcastle-engine macrofiche nginx
  tsidp fragment-box` prints `active` five times;
- in the box, `journalctl -u fragment-box | grep -c SELF-FENCE` prints
  `0`;
- `https://chat.example.net/` answers `200` from a tailnet device.

## Step 12. First sign-in and a smoke test

From a person's laptop on the tailnet, with your Fragment administrator
watching:

1. Open `https://chat.example.net` and sign in. You pass through tsidp,
   then the door, then arrive at the platform.
2. Make an agent. It answers, on your model.
3. Ask it to run `uname -m` on its computer. It says `aarch64`.
4. Ask it to write a file. The file is still there after the computer
   sleeps and wakes.
5. Ask it to publish an app. The app opens at
   `https://<name>.apps.example.net`.
6. Send a voice memo, if you named a transcription model. It is
   transcribed.
7. Install the Fragment CLI on the laptop, and sign in with it:

   ```sh
   mkdir -p ~/.local/bin && curl -fsSL https://github.com/finitecomputer/fragment/releases/latest/download/fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin
   ~/.local/bin/fragment login --host https://chat.example.net
   ```
8. In the Fragment iOS app, type `https://chat.example.net` as the
   server, and sign in.
9. The operator key works. In the box, install the CLI with the same
   `curl` line as item 7, then:

   ```sh
   FRAGMENT_HOST=https://chat.example.net ~/.local/bin/fragment operator people \
     --key-file ~/src/fragment/target/devstack/operator-key
   ```

   It lists the people who have signed in.

**Check:** every item above works.

## Step 13. The first backup and a restore

Set up backups as [operate.md](operate.md#backups) says, and take the
first one now. Then restore it into a scratch VM on Studio B
([operate.md](operate.md#restore)), and sign in there.

**Check:** the person from Step 12 signs in on the restored copy, and
sees their agent's chat and files.

## Step 14. A reboot on purpose

Reboot Studio A the way you will in future (with FileVault on: `sudo
fdesetup authrestart`). Time it.

**Check:** with nobody at the Mac, `https://chat.example.net/` answers
`200` again, and the person from Step 12 is still signed in. If it
doesn't come back, see
[troubleshoot.md](troubleshoot.md#after-a-reboot-the-site-never-comes-back).

## When you're done

- Make offline copies of the host secret, OpenBao's state, the operator
  key and the backups' passphrase ([prepare.md](prepare.md#secrets)).
  Read one back to be sure it's whole.
- Put the [daily health check](operate.md#the-daily-health-check) on a
  schedule.
- Tell your people what a self-hosted Fragment doesn't do
  ([README.md](README.md#what-a-self-hosted-fragment-doesnt-do)).
