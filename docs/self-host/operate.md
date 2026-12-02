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
| Settings, secrets, celld | `~/fragment-box/` (`run.sh`, `models.jsonc`, `secrets/`, `bin/`, `lego/`) |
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

**For a planned reboot:** take a backup
(`sudo systemctl start fragment-box-backup`), then, with FileVault on, run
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
systemctl show -p Result fragment-box-backup fragment-box-backup-tidy  # Result=success twice
```

On the Mac, `memory_pressure | tail -1` should report most memory free,
and Activity Monitor's Memory Pressure graph should stay green.

When a number is off, [troubleshoot.md](troubleshoot.md) says what it
means.

## Backups

[Step 13](install.md#step-13-the-first-backup-and-a-restore) sets them
up: restic, a passphrase only you hold, a first copy on Studio B, an
off-site copy in an S3-compatible bucket, and a nightly timer.

**What a backup holds** (`/etc/fragment-box/backup/paths`):

- all of Fragment's data: `~/src/fragment/cell/.celld/dev/`. That is
  every person's chats, files, apps and Vault, and their agents'
  computers' saves;
- `~/src/fragment/target/devstack/`: the host secret, which seals every
  person's Vault, OpenBao, the operator key and the door's secrets;
- `~/fragment-box/`: settings, secrets and the certificate's lego folder,
  but not `bin/` (celld is built again at
  [Step 5](install.md#step-5-celld));
- `/etc/nginx/fragment/` and `/etc/nginx/conf.d/fragment.conf`;
- `/etc/sandcastle/engine.json` and `/var/lib/tsidp/`;
- the services' files in `/etc/systemd/system/`;
- `/etc/fragment-box/backup/` itself, with `versions`: the commits of
  Fragment and celld that wrote the data.

Logs and anything built from source are left out
(`/etc/fragment-box/backup/exclude`).

**How it runs.** At 03:30 each night (the timer's time), systemd stops
Fragment, takes one snapshot to the first copy, and starts Fragment
again, whether the backup worked or not. Fragment is down for a few
minutes. Then, with Fragment running, the tidy job drops snapshots past
7 daily, 5 weekly and 12 monthly, checks the first copy, and copies the
new snapshot off site.

Never copy Fragment's data any other way while it runs: its databases
are not consistent mid-write, and such a copy may not restore. The
backup script refuses to run while Fragment's port is open.

A backup starts Fragment again even if you had stopped it. To keep it
stopped overnight (for work on the box), stop the timer too: `sudo
systemctl stop fragment-box-backup.timer`, and start it again after.

**Take one by hand** (before an upgrade or a planned reboot), in the box:

```sh
sudo systemctl start fragment-box-backup
```

It returns once the snapshot is taken. Fragment then starts again, and
the tidy job copies the snapshot off site.

**Check, each morning** (the [daily health check](#the-daily-health-check)
includes it): `systemctl show -p Result fragment-box-backup
fragment-box-backup-tidy` prints `Result=success` twice. To see the
snapshots, as root in the box:

```sh
sudo -i
set -a; . /etc/fragment-box/backup/env; set +a
restic snapshots                              # the first copy
restic -r "$FRAGMENT_BOX_COPY_TO" snapshots   # the off-site copy
```

**If a backup failed:** `journalctl -u fragment-box-backup -u
fragment-box-backup-tidy -n 100` says why. Fragment was started again
either way.

- "is in /etc/fragment-box/backup/paths, but not on this box": a path
  moved or was removed. Correct `paths`.
- "repository is already locked": another restic run was cut short.
  When no restic runs (`pgrep restic` prints nothing), `restic unlock`.
- Studio B or the bucket can't be reached, or the backup was stopped
  after two hours: check `ssh studio-b true`, and the bucket's key at
  the storage service.
- restic couldn't read some files (`exit status 3`): that snapshot is
  tagged `fragment-box-unfinished`, and is never kept or copied. Fix
  what the log names, then take a backup by hand.

**Once a month, read part of each copy back**, in the box as root, with
the env loaded as above. Over a year, every part is read once:

```sh
restic check --read-data-subset="$(date +%-m)/12"
restic -r "$FRAGMENT_BOX_COPY_TO" check --read-data-subset="$(date +%-m)/12"
```

Then [test a restore](#test-a-restore).

## Restore

Restore when the box's disk or VM is lost, when Fragment's data is
damaged, or to undo an upgrade that changed how data is stored.

1. **A box to restore onto.** The same box, or a new VM built with
   [install.md](install.md) Steps 2 to 11. Its first start makes new,
   empty data, which the restore moves aside.
2. **In the box, as root (`sudo -i`):** install restic and write
   `/etc/fragment-box/backup/env` and `password` as in
   [Step 13](install.md#step-13-the-first-backup-and-a-restore) items 1
   to 4. The passphrase comes from your offline copy. A new VM also needs
   its own SSH key on Studio B (item 3).
3. **Stop Fragment, tsidp and the backups,** including one that may be
   running, and check that all five are stopped:

   ```sh
   systemctl stop fragment-box-backup.timer fragment-box-backup fragment-box-backup-tidy
   systemctl stop fragment-box tsidp
   systemctl is-active fragment-box-backup.timer fragment-box-backup fragment-box-backup-tidy fragment-box tsidp
   set -a; . /etc/fragment-box/backup/env; set +a
   ```

   The third line prints `inactive` five times. Don't go on until it
   does.

4. **Pick the snapshot, and check its commits.** From Studio B, use
   `restic`; if Studio B is lost too, use `restic -r
   "$FRAGMENT_BOX_COPY_TO"` in each command below.

   ```sh
   restic snapshots --host fragment-box --tag fragment-box
   S=<the ID of the snapshot to restore, usually the newest>
   restic dump "$S" /etc/fragment-box/backup/versions
   ```

   `versions` names the Fragment commit and the celld binary that wrote
   the data. Check out that commit
   ([Step 6](install.md#step-6-fragment)) and build that celld
   ([Step 5](install.md#step-5-celld)) if the box runs others.

5. **Move aside the data that's there**, so nothing of it mixes with
   the restored data:

   ```sh
   cd /home/fragment.guest/src/fragment
   for d in cell/.celld/dev target/devstack; do
     [ ! -e "$d" ] || mv "$d" "$d.before-restore-$(date +%F-%H%M)"
   done
   ls -d cell/.celld/dev target/devstack     # both: No such file or directory
   ```

6. **Restore,** keeping the `env` and `password` you just wrote:

   ```sh
   restic restore "$S" --target / --ownership-by-name --verify \
     --exclude /etc/fragment-box/backup/env --exclude /etc/fragment-box/backup/password
   ```

   It puts every file back at its own path, owned as it was, and reads
   each back to check it. It prints `Summary: Restored …` and `finished
   verifying …`, and no errors; if not, run it again before going on. Files it doesn't
   hold, such as `~/fragment-box/bin/`, stay as they are. If the
   `fragment` user's id differs on this box (`id -u fragment`), set
   `client_uid` and `client_gid` in `/etc/sandcastle/engine.json` again
   ([Step 4](install.md#step-4-the-sandcastle-engine)) and restart the
   engine.

7. **Start it all again:**

   ```sh
   systemctl daemon-reload
   systemctl restart nginx
   systemctl start tsidp fragment-box
   systemctl enable --now fragment-box-backup.timer
   ```

**Check:** `fragment operator people` (as in
[Step 12](install.md#step-12-first-sign-in-and-a-smoke-test), item 9)
lists your people. A person signs in as before, and sees their agents,
chats and files. An app that uses a secret from their Vault still works.

Once you're sure, delete the `.before-restore-*` folders.

**To move Fragment to Studio B** (when Studio A fails):

1. Make sure Studio A's VM is stopped, so two copies never run at once:
   both would be the same `idp` device on the tailnet, and both would
   back up as the same box.
2. Restore onto Studio B as above, with Studio B's tailnet address in its
   `box.yaml` and pf rules.
3. Point the three DNS records at Studio B's tailnet address.

### Test a restore

Once a month, and once at install, restore the latest backup into
Studio B's stopped copy of the install. It checks that the backup opens,
holds everything, and starts Fragment.

First, on Studio B's copy, make sure nothing of it starts by itself,
not even after a reboot:

```sh
sudo systemctl disable --now fragment-box fragment-box-backup.timer tsidp
systemctl is-enabled fragment-box fragment-box-backup.timer tsidp   # disabled, three times
```

A backup timer left enabled there would back up the test copy as if it
were Studio A, and tsidp there would join the tailnet as a second `idp`
device. Then follow [Restore](#restore) steps 2 to 7, with two changes:

- in step 6, also leave out tsidp's state: add `--exclude /var/lib/tsidp`;
- in step 7, restart nginx and start Fragment only: `systemctl restart
  nginx && systemctl start fragment-box`. Don't start tsidp or the
  timer.

**Check,** in that VM: `fragment operator people`, with the restored
operator key as in Step 12 item 9, lists the people of Studio A as of
last night. Then stop Fragment there again: `sudo systemctl stop
fragment-box`.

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
4. `sudo systemctl restart fragment-box`. Watch the log, sign in once,
   and check that the SELF-FENCE count stays at 0.
5. If the engine changed, upgrade it only when no agent's computer is
   awake: restarting the engine stops every awake computer.

Don't edit files under `~/src/fragment` while Fragment starts: it builds
the agents' system image from that folder.

## Rolling back

Keep the previous Fragment commit, the previous `celld-<commit>` binary,
and the engine's previous binaries.

- **To roll back:** stop Fragment, check out the previous commit, point
  the `celld` link back at the previous binary, and start Fragment.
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
