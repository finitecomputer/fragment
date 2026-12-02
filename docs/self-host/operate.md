# Running Fragment

Day-to-day care of a Fragment box installed with [install.md](install.md).
The examples use the names from install.md: replace `chat.example.net`
with your own.
Commands marked "in the box" run in the Linux VM: open a shell there with
`limactl shell box` on Studio A, as the `fragment` user.

## Where everything is

**On the Mac (Studio A):**

| What | Where |
|---|---|
| The VM and Lima | `~/fragment-box/` (`box.yaml`, `lima/`, `lima-home/`) |
| The VM's log | `~/fragment-box/vm.log` |
| What starts the VM | `~/Library/LaunchAgents/chat.finite.fragment-box-vm.plist` |
| The firewall rules | `/etc/pf.anchors/fragment-box`, loaded by `/Library/LaunchDaemons/chat.finite.fragment-box-pf.plist` |

**In the box:**

| What | Where |
|---|---|
| All of Fragment's data | `/var/lib/fragment-box/` |
| The host secret, the operator key, the door's secrets | `/var/lib/fragment-box/secrets/` |
| OpenBao's state and seal key | `/var/lib/fragment-box/openbao/` |
| Fragment's settings | `/etc/fragment-box/box.jsonc` |
| Fragment's releases | `/opt/fragment-box/releases/`; `current` is the one that runs, `previous` the one before |
| Your secrets for Fragment, the certificate's lego folder | `~/fragment-box/` (`secrets/`, `lego/`) |
| The certificate | `/etc/nginx/fragment/` |
| nginx's settings | `/etc/nginx/conf.d/fragment.conf` |
| tsidp's state | `/var/lib/tsidp/` |
| The engine's settings | `/etc/sandcastle/engine.json` |
| The services | `fragment-box`, `sandcastle-engine`, `nginx`, `tsidp` |

## Start, stop and restart

In the box:

```sh
sudo systemctl stop fragment-box       # stop Fragment
sudo systemctl start fragment-box      # start it
sudo systemctl restart fragment-box    # restart it
journalctl -u fragment-box -n 100      # its recent log
```

Stopping Fragment stops every awake agent's computer. Each starts again
from its last save the next time it's used.

**To restart the whole VM,** stop Fragment in the box first, then on the
Mac:

```sh
limactl stop box
```

The LaunchAgent starts the VM again within a minute, and the box starts
its services by itself.

**To stop the VM for longer** (to resize it, or before work on the Mac),
stop Fragment in the box, then on the Mac:

```sh
launchctl bootout gui/$(id -u)/chat.finite.fragment-box-vm
limactl stop box
```

Start it again with:

```sh
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/chat.finite.fragment-box-vm.plist
```

## After a Mac restarts

| | Comes back by itself? |
|---|---|
| Tailscale | Yes |
| The firewall rules (pf) | Yes, about 20 seconds after the Mac starts |
| The VM | Once `fragment` is logged in: by automatic login, or after FileVault is unlocked (by `sudo fdesetup authrestart` for a planned reboot, or by a person at the Mac) |
| The engine, nginx, tsidp and Fragment | Yes, once the VM is up |
| Agents' computers | Each starts again from its last save when it's next used |

The first agent turn after a restart takes about 2 minutes, while
caches warm up. Later turns take a few seconds.

**For a planned reboot:** take a backup, then, with FileVault on, run
`sudo fdesetup authrestart`. Afterwards, check that
`https://chat.example.net/` answers `200` from a tailnet device.

If it doesn't come back, see
[troubleshoot.md](troubleshoot.md#after-a-reboot-the-site-never-comes-back).

## The daily health check

In the box, once a day, or from a script that mails you the output:

```sh
journalctl -u fragment-box --since -1d | grep -c SELF-FENCE   # 0
systemctl show fragment-box -p NRestarts                       # no higher than yesterday
df -h /                                                        # under 70% used
free -m                                                        # memory left in the box
openssl x509 -in /etc/nginx/fragment/fullchain.pem -noout -enddate   # more than 30 days away
```

On the Mac, Activity Monitor's Memory Pressure graph should stay green,
and its Swap Used should stay low. The box holds its memory, so macOS
shows little memory free: that is expected.

When a number is off, [troubleshoot.md](troubleshoot.md) says what it
means.

## Backups

**What a backup holds:**

- all of Fragment's data: `/var/lib/fragment-box/`, with the host
  secret, OpenBao, the operator key and the door's secrets
  (`/var/lib/fragment-box/logs/` can be left out);
- Fragment's settings: `/etc/fragment-box/`;
- `~/fragment-box/`: your secrets for Fragment and the certificate's lego
  folder;
- `/etc/nginx/fragment/` and `/etc/nginx/conf.d/fragment.conf`;
- `/var/lib/tsidp/`;
- `/etc/sandcastle/engine.json`;
- the systemd units: `/etc/systemd/system/fragment-box.service`,
  `tsidp.service`, `sandcastle-engine.service`, and the certificate's
  renewal timer;
- the box's other settings: its `/etc/hosts` line,
  `/etc/tmpfiles.d/thp.conf` and `/etc/modules-load.d/vhost_vsock.conf`;
- which releases run: Fragment's (`/opt/fragment-box/current/bin/fragment-box
  version`, which names its celld too) and sandcastle's (`git -C <folder>
  rev-parse HEAD` in its checkout). Releases themselves need no backup:
  keep the release files Finite gave you.

And from the Mac: `~/fragment-box/box.yaml`, `/etc/pf.anchors/fragment-box`,
and the two launchd files
(`/Library/LaunchDaemons/chat.finite.fragment-box-pf.plist` and
`~/Library/LaunchAgents/chat.finite.fragment-box-vm.plist`).

**How it runs,** nightly, at a quiet hour:

1. Stop Fragment: `sudo systemctl stop fragment-box`.
2. Copy the list above with an encrypting backup tool, such as restic,
   to Studio B over the tailnet and to your off-site copy.
3. Start Fragment again: `sudo systemctl start fragment-box`.

Fragment is down for a few minutes. Never copy Fragment's data while it
runs: its databases are not consistent mid-write, and the copy may not
restore.

**Check:** your backup tool lists last night's backup.

## Restore

**Build the restore target** on the Mac that will run it, from
[install.md](install.md):

- Steps 0 to 5, as written, with the engine at the commit the backup
  names;
- Step 6's release install, of the release the backup names (its file
  and checksum);
- nginx installed (Step 3), and tsidp's binary installed (Step 9).

Skip everything else in Steps 6 to 11. The DNS records already exist, and
the certificate, tsidp's state, Fragment's settings and data and the
services all come from the backup. Don't register the door at tsidp
again.

**Then restore:**

1. Restore every item in the backup to the same path, in the box and on
   the Mac. If the Mac's tailnet address differs from the backup's, put
   the new one in `box.yaml` and the pf rules.
2. On the Mac, load the pf LaunchDaemon and the VM's LaunchAgent as
   [Steps 8](install.md#step-8-the-front-door) and
   [11](install.md#step-11-the-stack-as-a-service) do.
3. In the box: `sudo systemctl daemon-reload && sudo systemctl enable
   --now tsidp fragment-box && sudo systemctl restart nginx`.
4. Sign in, and check that a person's agents, chats and files are there.

**To move Fragment to Studio B** (when Studio A fails):

1. Make sure Studio A's VM is stopped, so two copies never run at once.
2. Build the restore target on Studio B and restore onto it as above,
   steps 1 to 3, with Studio B's tailnet address in its `box.yaml` and pf
   rules.
3. In your tailnet policy, swap the addresses of `studio-a` and
   `studio-b` under `hosts`
   ([prepare.md](prepare.md#tailscale)).
4. Point the three DNS records at Studio B's tailnet address.
5. Sign in, and check that a person's agents, chats and files are there.

**Test a restore** once a month, into a scratch VM on Studio B, while
Studio A keeps serving:

1. Restore as above, but leave tsidp's state out and keep tsidp off in
   the scratch box (`sudo systemctl disable --now tsidp`): two copies of
   the `idp` device on one tailnet clash. The restored door signs people
   in through Studio A's tsidp.
2. In your tailnet policy, add two temporary grants: from your test
   laptop to `studio-b` on `tcp:443`, and from `studio-b` to `idp` on
   `tcp:443`.
3. On the test laptop, point the platform's and door's names at Studio
   B's tailnet address in its hosts file. Sign in, and check a person's
   chats and files.
4. Undo the hosts file and the temporary grants, and stop the scratch
   VM.

## The certificate

The renewal timer from [Step 7](install.md#step-7-names-dns-and-the-certificate)
renews the certificate 30 days before it expires, and reloads nginx.
The daily health check shows its expiry date. If the date is less than
30 days away, the timer has failed: check `systemctl list-timers` and the
timer's log, then run its `lego run` command by hand.

## Upgrades

Finite gives you each new release as a file and its checksum
([install.md Step 6](install.md#step-6-fragment)), and says whether the
engine changed with it.

1. Take a backup.
2. In the box, copy both files into `~/fragment-box/`, then check, unpack
   and make the release current:

   ```sh
   cd ~/fragment-box && sha256sum -c fragment-box-<version>-linux-aarch64.tar.gz.sha256
   sudo tar --keep-old-files -xzf fragment-box-<version>-linux-aarch64.tar.gz -C /opt/fragment-box/releases
   /opt/fragment-box/releases/<version>/bin/fragment-box check --config /etc/fragment-box/box.jsonc
   sudo /opt/fragment-box/releases/<version>/bin/fragment-box activate
   ```

   `activate` says whether you can roll back to the release before. When
   the new release changes how data is stored, you can't: the backup is
   the way back.
3. `sudo systemctl restart fragment-box`. Watch the log, sign in once,
   and check that the SELF-FENCE count stays at 0.
4. If the engine changed: stop Fragment (`sudo systemctl stop
   fragment-box`), which stops every computer; upgrade the engine as
   sandcastle's `docs/mac.md` says; then start Fragment again.

An upgrade changes `/opt/fragment-box` alone: your data in
`/var/lib/fragment-box` and your settings stay as they are. Keep the last
two releases in `/opt/fragment-box/releases/`, and delete older ones.

## Rolling back

In the box:

```sh
sudo /opt/fragment-box/current/bin/fragment-box rollback
sudo systemctl restart fragment-box
```

`rollback` makes the release before current again. It refuses when the
two releases store data differently, because the newer one may already
have changed your data. Then restore the backup taken before the upgrade
instead ([Restore](#restore)).

Keep the engine's previous binaries too, to put them back the same way
sandcastle's `docs/mac.md` installs them.

## Operator tasks

In the box, with the CLI set up as in
[install.md Step 12](install.md#step-12-first-sign-in-and-a-smoke-test):

```sh
fragment operator people                     # everyone who has signed in
fragment operator people --q ann             # people whose email starts "ann"
fragment operator person <their npub>        # one person: plan, credit, computer
fragment operator wipe <their email> --dry-run   # what removing them deletes
fragment operator wipe <their email> --yes       # remove them and all their data
```

A wipe can't be undone, except by restoring a backup, which also undoes
everything since that backup.

Operators also have the operators' page, at
`https://chat.example.net/admin`, for people's plans and credit.

## Keeping software up to date

Once a month, in a quiet hour, after a backup:

- **macOS** on each Mac, by hand (General > Software Update), then a
  planned reboot ([After a Mac restarts](#after-a-mac-restarts)).
- **Tailscale** on each Mac, from its menu.
- **The box's Debian packages:** in the box, `sudo apt-get update &&
  sudo apt-get upgrade`, then restart the VM
  ([Start, stop and restart](#start-stop-and-restart)).

Upgrade Fragment, celld and the engine only as Finite's releases say
([Upgrades](#upgrades)).

## Never run these

- Never delete, move or edit anything under `/var/lib/fragment-box`. It
  holds all of Fragment's data, and its `secrets/host-secret` seals every
  person's Vault: lose it and their secrets are lost.
- Never run a second `fragment-box run` beside the service: two would
  share one set of data. Use `systemctl` to stop, start and restart.
- Never change files under `/opt/fragment-box/releases/`. A release is
  checked when it's made current, and replaced whole.

An upgrade is a new release made current, and nothing more.
