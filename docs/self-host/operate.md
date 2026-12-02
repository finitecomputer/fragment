# Running Fragment

Day-to-day care of a Fragment box installed with [install.md](install.md).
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
| All of Fragment's data | `~/src/fragment/cell/.celld/dev/` |
| The host secret, OpenBao, the operator key, the door's secrets | `~/src/fragment/target/devstack/` |
| Every app's source and history (macrofiche) | `~/fragment-box/macrofiche/state/` |
| Settings, secrets, celld, macrofiche | `~/fragment-box/` (`run.sh`, `models.jsonc`, `secrets/`, `bin/`, `lego/`, `macrofiche/`) |
| The certificate | `/etc/nginx/fragment/` |
| nginx's settings | `/etc/nginx/conf.d/fragment.conf` |
| tsidp's state | `/var/lib/tsidp/` |
| The engine's settings | `/etc/sandcastle/engine.json` |
| The services | `fragment-box`, `macrofiche`, `sandcastle-engine`, `nginx`, `tsidp` |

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

macrofiche, which keeps every app's source, is a service of its own:
restarting Fragment leaves it running. Stop it only with Fragment
stopped first (`sudo systemctl stop fragment-box macrofiche`), and start
it before Fragment.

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

On the Mac, `memory_pressure | tail -1` should report most memory free,
and Activity Monitor's Memory Pressure graph should stay green.

When a number is off, [troubleshoot.md](troubleshoot.md) says what it
means.

## Backups

**What a backup holds:**

- all of Fragment's data: `~/src/fragment/cell/.celld/dev/`;
- `~/src/fragment/target/devstack/`: the host secret, OpenBao, the
  operator key and the door's secrets;
- `~/fragment-box/`: settings, secrets, celld, the certificate's lego
  folder, and macrofiche with every app's source
  (`~/fragment-box/macrofiche/state/`);
- `/etc/nginx/fragment/` and `/etc/nginx/conf.d/fragment.conf`;
- `/var/lib/tsidp/`;
- `/etc/sandcastle/engine.json`;
- the systemd units: `/etc/systemd/system/fragment-box.service`,
  `macrofiche.service`, `tsidp.service`, and the certificate's renewal
  timer;
- which commits of Fragment, celld, macrofiche and sandcastle run (`git -C <folder>
  rev-parse HEAD` in each checkout).

**How it runs,** nightly, at a quiet hour:

1. Stop Fragment, then macrofiche: `sudo systemctl stop fragment-box
   macrofiche`.
2. Copy the list above with an encrypting backup tool, such as restic,
   to Studio B over the tailnet and to your off-site copy.
3. Start them again: `sudo systemctl start macrofiche fragment-box`.

Fragment is down for a few minutes. Never copy Fragment's data or
macrofiche's state while they run: Fragment's databases are not
consistent mid-write, and a copy of macrofiche's state taken file by
file can catch a write half done. Either copy may not restore.

**Check:** your backup tool lists last night's backup.

## Restore

Restore onto a box built with [install.md](install.md) Steps 2 to 11, at
the same commits as the backup, with Fragment stopped:

1. In the box: `sudo systemctl stop fragment-box macrofiche`.
2. Move the current folders aside first, so nothing newer than the backup
   stays mixed in with it: `mv ~/src/fragment/cell/.celld/dev
   ~/src/fragment/cell/.celld/dev.before-restore`, and the same for
   `~/src/fragment/target/devstack` and `~/fragment-box/macrofiche/state`.
   Then restore every item in the backup to the same path.
3. `sudo systemctl daemon-reload && sudo systemctl start macrofiche fragment-box`.
4. Sign in, and check that a person's agents, chats, files and apps are
   there.

**To move Fragment to Studio B** (when Studio A fails):

1. Make sure Studio A's VM is stopped, so two copies never run at once.
2. Restore onto Studio B as above, with Studio B's tailnet address in its
   `box.yaml` and pf rules.
3. Point the three DNS records at Studio B's tailnet address.

**Test a restore** once a month, into a scratch VM on Studio B. Leave
tsidp's state out of a test restore: two copies of the `idp` device on one
tailnet clash. From a test laptop whose hosts file points the platform's
and door's names at Studio B's tailnet address, sign in and check a
person's chats and files.

## The certificate

The renewal timer from [Step 7](install.md#step-7-names-dns-and-the-certificate)
renews the certificate 30 days before it expires, and reloads nginx.
The daily health check shows its expiry date. If the date is less than
30 days away, the timer has failed: check `systemctl list-timers` and the
timer's log, then run its `lego run` command by hand.

## Upgrades

Finite tells you which release commit to move to, and whether celld or
the engine changed with it.

1. Take a backup.
2. In the box:

   ```sh
   cd ~/src/fragment && git fetch && git checkout <the new release commit>
   ```

3. If celld changed, build the new one as in
   [Step 5](install.md#step-5-celld), at its new commit. Keep the old
   binary: the `celld` link names the one in use.
4. If macrofiche changed, stop Fragment and macrofiche first (`sudo
   systemctl stop fragment-box macrofiche`): building it replaces the git
   it runs. Build the new one as in [Step 6](install.md#step-6-fragment),
   at its new commit, its git included, and keep the old binary: the
   `macrofiche` link names the one in use. Then `sudo systemctl start
   macrofiche`.
5. `sudo systemctl restart fragment-box`. Watch the log, sign in once,
   and check that the SELF-FENCE count stays at 0.
6. If the engine changed, upgrade it only when no agent's computer is
   awake: restarting the engine stops every awake computer.

Don't edit files under `~/src/fragment` while Fragment starts: it builds
the agents' system image from that folder.

## Rolling back

Keep the previous Fragment commit, the previous `celld-<commit>` and
`macrofiche-<commit>` binaries, and the engine's previous binaries.

- **To roll back:** stop Fragment, check out the previous commit, and
  point the `celld` link back at the previous binary. If macrofiche
  changed, stop it too, point the `macrofiche` link back, and build its
  git again at the previous macrofiche commit (Step 6's `cargo xtask
  engine` line), then start macrofiche. Start Fragment.
- **If the release notes say a release changed how data is stored,**
  don't check out the older commit. Restore the backup taken before the
  upgrade instead.

## Never run these

In `~/src/fragment`, never run:

- `cargo xtask dev --clean`: it deletes all of Fragment's data, and
  OpenBao's;
- `cargo clean`: it deletes the host secret, which seals every person's
  Vault, so their secrets are lost;
- `git clean -fdx`: it deletes both.

An upgrade is a checkout of a commit, and nothing more.
