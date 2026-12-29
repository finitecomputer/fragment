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
| What starts the VM | `/Library/LaunchDaemons/chat.finite.fragment-box-vm.plist`, which runs `~/fragment-box/fragment-box-vm` |
| Tailscale | `/usr/local/bin/tailscaled`, started by `/Library/LaunchDaemons/com.tailscale.tailscaled.plist`; its source build in `~/fragment-box/tailscale/` |
| The firewall rules | `/etc/pf.anchors/fragment-box`, loaded by `/Library/LaunchDaemons/chat.finite.fragment-box-pf.plist` |

**In the box:**

| What | Where |
|---|---|
| All of Fragment's data | `/var/lib/fragment-box/` |
| The host secret, the operator key, the door's secrets | `/var/lib/fragment-box/secrets/` |
| OpenBao's state and seal key | `/var/lib/fragment-box/openbao/` |
| Every app's source and history (macrofiche) | `~/fragment-box/macrofiche/state/` |
| Fragment's settings | `/etc/fragment-box/box.jsonc` |
| Fragment's releases | `/opt/fragment-box/releases/`; `current` is the one that runs, `previous` the one before |
| Your secrets for Fragment; macrofiche | `~/fragment-box/` (`secrets/`, `bin/`, `macrofiche/`) |
| The certificate nginx serves | `/etc/nginx/fragment/` |
| The certificate's settings and DNS token | `/etc/fragment-box/` (`cert.env`, `dns-token`; root only) |
| lego's account and certificates | `/var/lib/fragment-box-cert/lego/` (root only) |
| The renewal script | `/usr/local/sbin/fragment-box-cert` |
| nginx's settings | `/etc/nginx/conf.d/fragment.conf` |
| tsidp's state | `/var/lib/tsidp/` |
| The engine's settings | `/etc/sandcastle/engine.json` |
| The placer's settings, and its record of where each computer runs | `/etc/sandcastle-placer/placer.json`; `/var/lib/sandcastle-placer/state.json` |
| The secret each Mac you added shares with the placer | `~/fragment-box/secrets/<its name>.secret` |
| The services | `fragment-box`, `macrofiche`, `sandcastle-engine`, `sandcastle-placer`, `nginx`, `tsidp`, and the timer `fragment-box-cert.timer` |

**On each Mac you added for agents' computers**
([install.md](install.md#another-mac-for-agents-computers)):

| What | Where |
|---|---|
| The VM and Lima | `~/fragment-box/` (`computers.yaml`, `lima/`, `lima-home/`), started by `/Library/LaunchDaemons/chat.finite.fragment-computers-vm.plist` |
| The firewall rules | `/etc/pf.anchors/fragment-computers`, loaded by `/Library/LaunchDaemons/chat.finite.fragment-computers-pf.plist` |
| In its VM: the engine's settings, and the agents' system image list | `/etc/sandcastle/engine.json`, `/etc/sandcastle/release-images.json` |
| In its VM: the node's settings and its secret | `/etc/sandcastle-node/node.json`, `/etc/sandcastle-node/node.secret` |
| In its VM: the services | `sandcastle-engine`, `sandcastle-node` |

## Start, stop and restart

In the box:

```sh
sudo systemctl stop fragment-box       # stop Fragment
sudo systemctl start fragment-box      # start it
sudo systemctl restart fragment-box    # restart it
journalctl -u fragment-box -n 100      # its recent log
```

Stopping or restarting Fragment leaves every agent's computer running,
with whatever it hasn't saved yet. When Fragment starts again, each
agent takes its computer back, as it was. So does every agent when
Fragment crashes. While Fragment is down, agents can't reach their
models or chats. The exception is a computer whose saves have failed
for 30 minutes, the longest one runs unsaved: it stops then, whatever
Fragment does, and starts again from its last save.

Stopping the engine or the VM does stop the computers: see [After a
Mac restarts](#after-a-mac-restarts).

**The placer** stays up while Fragment restarts, and you can restart it
with Fragment running. Every awake computer keeps running through it.
Fragment holds a call open to the placer for each awake computer. When a
restart cuts those calls, Fragment asks the placer each second whether
each computer still runs, and holds on to it once the placer answers.
Awake agents pause for the few seconds the restart takes. A computer
that was starting at that moment can fail to start, and show "Won't
start"
([troubleshoot.md](troubleshoot.md#every-agent-that-was-awake-shows-its-computer-wont-start)),
so restart the placer in a quiet hour. Check its settings first, so it
comes back:

```sh
sudo jq -e . /etc/sandcastle-placer/placer.json >/dev/null && sudo systemctl restart sandcastle-placer
```

Fragment waits up to 10 minutes for the placer to answer. If the placer
doesn't come back
([troubleshoot.md](troubleshoot.md#fragment-wont-start-and-its-log-names-runsandcastle-placerenginesock)),
stop Fragment (`sudo systemctl stop fragment-box`) before those 10
minutes pass, and start it once the placer answers: Fragment then takes
each computer back, still running. Left running longer, Fragment counts
each awake computer as ended, and it won't start until its owner
restarts it
([troubleshoot.md](troubleshoot.md#every-agent-that-was-awake-shows-its-computer-wont-start)).

macrofiche, which keeps every app's source, is a service of its own:
restarting Fragment leaves it running. Stop it only with Fragment
stopped first (`sudo systemctl stop fragment-box macrofiche`), and start
it before Fragment.

**To restart the whole VM,** stop Fragment in the box first, then on the
Mac:

```sh
sudo launchctl kickstart -k system/chat.finite.fragment-box-vm
```

The VM shuts down cleanly and starts again within seconds, and the box
starts its services by itself. Don't use `limactl stop box` while the
LaunchDaemon runs: the LaunchDaemon starts the VM again at once, and
`limactl stop` waits three minutes for a stop that never comes.

**To stop the VM for longer** (to resize it, or before work on the Mac),
stop Fragment in the box, then on the Mac:

```sh
sudo launchctl bootout system/chat.finite.fragment-box-vm
limactl list
```

`limactl list` shows `box` as `Stopped`.

Start it again with:

```sh
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-box-vm.plist
```

## After a Mac restarts

| | Comes back by itself? |
|---|---|
| Tailscale | Yes, at boot |
| The firewall rules (pf) | Yes, about 20 seconds after the Mac starts |
| The VM | Yes, at boot. With FileVault on, once the disk is unlocked: by `sudo fdesetup authrestart` for a planned reboot, otherwise over SSH from your office network on macOS 26 and later ([troubleshoot.md](troubleshoot.md#after-a-reboot-the-site-never-comes-back)), or by a person at the Mac. Nobody needs to log in |
| The engine, nginx, tsidp and Fragment | Yes, once the VM is up |
| The certificate's daily check | Yes. One missed while the box was off runs soon after it starts |
| Agents' computers | Those at work or always on start again by themselves, the rest when next used, each from its last save |
| A Mac you added for computers | Yes, as Studio A does: Tailscale, pf, its VM, then its engine and node. Its computers end with its VM. After up to 2 minutes, those that were at work or always on start again on another Mac, the rest when next used, each from its last save. A computer that had been asleep for more than a few seconds when the Mac went away starts on another Mac without waiting, the next time its agent is used |

The first agent turn after a restart takes about 2 minutes, while
caches warm up. Later turns take a few seconds.

**For a planned reboot,** and before a macOS update: when macOS shuts
down, it ends the VM at once, without letting the box's Linux shut down.
So stop Fragment and the VM first. Take a backup
(`sudo systemctl start fragment-box-backup`), then, in the box:

```sh
sudo systemctl stop fragment-box
```

Wait for it to return, then, on the Mac:

```sh
sudo launchctl bootout system/chat.finite.fragment-box-vm && sudo fdesetup authrestart
```

`bootout` returns once the box's Linux has shut down, and the Mac
restarts only if it worked. The VM starts again at boot by itself. With
FileVault off, use `sudo shutdown -r now` in place of `fdesetup
authrestart`. Afterwards, check that
`https://chat.example.net/` answers `200` from a tailnet device.

Either way, the VM's stop ends the agents' computers. Each comes back
from its last save. An agent's computer saves once its work ends and
every 15 minutes while it works, so one that was at work loses what it
did since its last save: about 15 minutes of work, a little more if a
save was still under way. A backup holds those same saves. Reboot when
agents are quiet, if you can.

A restart without these steps, such as a power cut, a crash, or Restart
in the Apple menu, ends the box as a power cut would.

If it doesn't come back, see
[troubleshoot.md](troubleshoot.md#after-a-reboot-the-site-never-comes-back).

## The daily health check

In the box, once a day, or from a script that mails you the output:

```sh
journalctl -u fragment-box --since -1d | grep -c SELF-FENCE   # 0
systemctl show fragment-box -p NRestarts                       # no higher than yesterday
df -h /                                                        # under 70% used
free -m                                                        # memory left in the box
echo | openssl s_client -connect 127.0.0.1:443 -servername chat.example.net 2>/dev/null \
  | openssl x509 -noout -enddate                                # what nginx serves: more than 14 days away
systemctl is-failed fragment-box-cert                          # inactive, not failed
systemctl show -p Result fragment-box-backup fragment-box-backup-tidy  # Result=success twice
systemctl is-active macrofiche                                 # active
curl -s -o /dev/null -w '%{http_code}\n' https://code.example.net/api/repos   # 401: the code store answers
/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc | grep machine   # each Mac: up
du -sh ~/fragment-box/macrofiche/state                         # the apps' source: grows slowly
```

On the Mac, Activity Monitor's Memory Pressure graph should stay green,
and its Swap Used should stay low. The box holds its memory, so macOS
shows little memory free: that is expected.

When a number is off, [troubleshoot.md](troubleshoot.md) says what it
means.

## The weekly code-store check

Once a week, check that last night's backup holds every app's source,
and that a repository reads back whole from it. In the box, as root:

```sh
sudo -i
set -a; . /etc/fragment-box/backup/env; set +a
S=/home/fragment.guest/fragment-box/macrofiche/state
ls $S/repos/fragment-box | wc -l                                  # repositories on the box
restic ls latest $S/repos/fragment-box | grep -c '\.git$'         # the same number in the backup
R=$(ls -d $S/repos/fragment-box/*.git | shuf -n 1)                # one at random
restic restore latest --target /var/tmp/code-check --include "$R"
/home/fragment.guest/fragment-box/macrofiche/git-2.55.0/bin/git --git-dir="/var/tmp/code-check$R" fsck --strict && echo whole
rm -rf /var/tmp/code-check
```

The two counts match, and `fsck` ends with `whole`. An app whose first
file came after last night's backup isn't in it yet, so the box's count
can be higher by that many. If `fsck` reports an error, check the
snapshot before it the same way (`restic snapshots` lists them), and
tell Finite.

## Backups

[Step 13](install.md#step-13-the-first-backup-and-a-restore) sets them
up: restic, a passphrase only you hold, a first copy on Studio B, an
off-site copy in an S3-compatible bucket, and a nightly timer.

**What a backup holds** (`/etc/fragment-box/backup/paths`):

- all of Fragment's data: `/var/lib/fragment-box/`. That is every
  person's chats, files, apps and Vault, and their agents' computers'
  saves; the host secret, which seals every person's Vault, OpenBao,
  the operator key and the door's secrets;
- every app's source and history: macrofiche's state,
  `~/fragment-box/macrofiche/state/`;
- Fragment's settings: `/etc/fragment-box/box.jsonc`, and the
  certificate's settings and DNS token (`/etc/fragment-box/cert.env`,
  `dns-token`), with lego's account and certificates
  (`/var/lib/fragment-box-cert/lego/`);
- `~/fragment-box/`: your secrets for Fragment, but not the release
  files you copied there (keep those as Finite gave them), nor `bin/` or
  macrofiche's git (macrofiche is built again at
  [Step 6](install.md#step-6-fragment));
- `/etc/nginx/fragment/` and `/etc/nginx/conf.d/fragment.conf`;
- `/etc/sandcastle/engine.json` and `/var/lib/tsidp/`;
- the box's other settings: `/etc/hosts`, `/etc/tmpfiles.d/thp.conf`
  and `/etc/modules-load.d/vhost_vsock.conf`;
- the services' files in `/etc/systemd/system/`: Fragment's, tsidp's,
  the engine's, the certificate's renewal and the backups' own, and the
  renewal's and the backups' scripts in `/usr/local/sbin/`;
- `/etc/fragment-box/backup/` itself, with `versions`: the Fragment
  release (and the celld it carries), and the macrofiche and sandcastle
  commits, that wrote the data.

Logs and Fragment's releases are left out
(`/etc/fragment-box/backup/exclude`): a release is the file Finite gave
you, installed again at restore.

**The Mac's own files** are outside the box, so its backups can't hold
them: `~/fragment-box/box.yaml`, `~/fragment-box/fragment-box-vm`,
`/etc/pf.anchors/fragment-box`, and the two launchd files (`/Library/LaunchDaemons/chat.finite.fragment-box-pf.plist`
and `/Library/LaunchDaemons/chat.finite.fragment-box-vm.plist`). They
change only when you change the install. Keep a copy of each with your
offline copies, and update it after any change.

**How it runs.** At 03:30 each night (the timer's time), systemd stops
Fragment and macrofiche, takes one snapshot to the first copy, and
starts them again, whether the backup worked or not. Fragment is down for a few
minutes. Then, with Fragment running, the tidy job drops snapshots past
7 daily, 5 weekly and 12 monthly, checks the first copy, and copies the
new snapshot off site.

Never copy Fragment's data or macrofiche's state any other way while
they run: Fragment's databases are not consistent mid-write, macrofiche
tidies its repositories while it is idle, and such a copy may not
restore. The backup script refuses to run while either one's port is
open.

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
damaged, or to undo an upgrade that changed how data is stored. On the
same box, start at **Then restore**.

**Build the restore target** on the Mac that will run it, from
[install.md](install.md):

- Steps 0 to 5, as written, with the engine at the commit the backup
  names, built and installed as that commit's own `docs/mac.md` says
  (in `~/src/sandcastle`, once it is checked out). If that commit has no
  `sandcastle-placer`, skip Step 4's placer: a box backed up before it
  had one names the engine itself;
- Step 6's release install, of the release the backup names (its file
  and checksum), and its two folders;
- Step 6's macrofiche: its clone at the commit the backup names, its
  git, and its binary and link. Not its key, config or service: they
  come from the backup;
- nginx installed (Step 3), lego installed (Step 7, item 2), and tsidp's
  binary installed (Step 9).

Skip everything else in Steps 6 to 11. The DNS records already exist, and
the certificate, tsidp's state, Fragment's settings and data and the
services all come from the backup. Don't register the door at tsidp
again. Step 3 below shows the release and commit the backup names.

**Then restore,** in the box as root (`sudo -i`):

1. **restic and its settings.** On a new box, install restic and write
   `/etc/fragment-box/backup/env` and `password` as in
   [Step 13](install.md#step-13-the-first-backup-and-a-restore) items 1
   to 4, with the passphrase from your offline copy. To restore from
   Studio B, the new box needs its own SSH key there (item 3).
2. **Stop Fragment, macrofiche, tsidp and the backups,** including one
   that may be running, and check that all six are stopped:

   ```sh
   systemctl stop fragment-box-backup.timer fragment-box-backup fragment-box-backup-tidy
   systemctl stop fragment-box macrofiche tsidp
   systemctl is-active fragment-box-backup.timer fragment-box-backup fragment-box-backup-tidy fragment-box macrofiche tsidp
   set -a; . /etc/fragment-box/backup/env; set +a
   ```

   The third line prints `inactive` six times. Don't go on until it
   does. On a new restore target the units aren't there yet, and the
   first line says so: that's expected.
3. **Pick the snapshot, and check its commits.** From Studio B, use
   `restic`; if Studio B is lost too, use `restic -r
   "$FRAGMENT_BOX_COPY_TO"` in each command below.

   ```sh
   restic snapshots --host fragment-box --tag fragment-box
   S=<the ID of the snapshot to restore, usually the newest>
   restic dump "$S" /etc/fragment-box/backup/versions
   ```

   `versions` names the Fragment release (and the celld it carries), and
   the macrofiche and sandcastle commits, that wrote the data. The box
   must run those ([Steps 4](install.md#step-4-the-sandcastle-engine) and
   [6](install.md#step-6-fragment)): `/opt/fragment-box/current/bin/fragment-box
   version` names the release that is current.

   On the box you upgraded, all three are still there. Put back each one
   `versions` names that differs from what the box runs:

   - **The release:** make it current again with its own `activate`:
     `/opt/fragment-box/releases/<the release>/bin/fragment-box activate`.
     If you added Macs for computers, copy the list it wrote to each of
     them again ([install.md](install.md#the-agents-system-image-list)):
     they still hold the newer release's. Their engines read it as each
     computer starts, so it needs no restart.
   - **The engine,** if `versions` names another sandcastle commit than
     `~/src/sandcastle` has checked out: put back the programs and
     libraries that [Upgrades](#upgrades) step 4 kept, and check that
     commit out again, so later backups name it. `<commit>` is its first
     9 characters. On each Mac you added, put back its own the same way,
     in its VM. Step 5 restarts the engines on them. The engine is still
     running here, so `--remove-destination` replaces each program
     instead of writing into it (a running program can't be written:
     "Text file busy"); the restart picks up the old ones.

     ```sh
     cp -a --remove-destination /opt/sandcastle/previous-<commit>/bin/. /opt/sandcastle/bin/
     cp -a --remove-destination /opt/sandcastle/previous-<commit>/lib/. /opt/sandcastle/lib/
     sudo -u fragment git -C /home/fragment.guest/src/sandcastle checkout <commit>
     ```

   - **macrofiche,** if `versions` names another binary than
     `~/fragment-box/bin/macrofiche` points at. The backup leaves out
     macrofiche's binaries and its git, so a restore doesn't put them
     back. Point the link at that binary, and build its git again at its
     commit, as `fragment`. Step 7 starts it:

     ```sh
     sudo -iu fragment
     ln -sfn macrofiche-<its commit> ~/fragment-box/bin/macrofiche
     . ~/.cargo/env && cd ~/src/macrofiche && git checkout <its commit>
     cargo xtask engine --prefix "$HOME/fragment-box/macrofiche/git-2.55.0"
     exit
     ```
4. **Move aside the data that's there**, so nothing of it mixes with
   the restored data:

   ```sh
   cd /home/fragment.guest
   for d in /var/lib/fragment-box fragment-box/macrofiche/state; do
     [ ! -e "$d" ] || mv "$d" "$d.before-restore-$(date +%F-%H%M)"
   done
   ls -d /var/lib/fragment-box fragment-box/macrofiche/state   # both: No such file or directory
   ```

5. **Restore,** keeping the `env` and `password` you just wrote:

   ```sh
   restic restore "$S" --target / --ownership-by-name --verify \
     --exclude /etc/fragment-box/backup/env --exclude /etc/fragment-box/backup/password
   ```

   It puts every file back at its own path, owned as it was, and reads
   each back to check it. It prints `Summary: Restored …` and `finished
   verifying …`, and no errors; if not, run it again before going on.
   Files it doesn't hold, such as the releases in `/opt/fragment-box/`,
   stay as they are. If the `fragment` user's id differs on this box (`id -u
   fragment`), set `client_uid` and `client_gid` in
   `/etc/sandcastle/engine.json` again. If the restored `engine.json`
   names `page_reporting` (`sudo grep -c page_reporting
   /etc/sandcastle/engine.json` prints more than `0`), remove it. Either
   way, restart the engine after (`systemctl restart sandcastle-engine`;
   [Step 4](install.md#step-4-the-sandcastle-engine)).

   Then the placer. If the restored `box.jsonc` sends Fragment through
   it, restart it. A backup from before the placer sends Fragment to the
   engine itself. In that case, if this box has a placer, stop it and
   move its record aside. A placer left running would end each computer
   Fragment starts, taking it for a stray. Add the placer again later, as
   [Upgrades](#upgrades) step 4 does for a box whose `engine` names the
   engine itself.

   ```sh
   if grep -q /run/sandcastle-placer/engine.sock /etc/fragment-box/box.jsonc; then
     systemctl restart sandcastle-placer
   elif [ -e /etc/systemd/system/sandcastle-placer.service ]; then
     systemctl disable --now sandcastle-placer
     mv /var/lib/sandcastle-placer /var/lib/sandcastle-placer.before-restore-$(date +%F-%H%M)
   fi
   ```

   If you added Macs for computers, restart each one's engine and node
   too, in its VM: `sudo systemctl restart sandcastle-engine
   sandcastle-node`. That ends the computers running there, whose work
   may be newer than the backup, so the restored Fragment takes none of
   them back. Each starts again from the backup's save.
6. **On a new Mac,** put back the Mac's own files from your copy. If the
   Mac's tailnet address differs from the backup's, put the new one in
   the pf rules. Load the pf LaunchDaemon and the VM's
   LaunchDaemon as [Steps 8](install.md#step-8-the-front-door) and
   [11](install.md#step-11-the-stack-as-a-service) do. Point each Mac you
   added at the new address too: in its VM, `platform` in
   `/etc/sandcastle-node/node.json` and the `443` address of
   `front_door` in `/etc/sandcastle/engine.json`, then restart its engine
   and node.

   A new restore target's placer runs computers on its own Mac alone:
   its settings aren't in the backup. Once Fragment runs, and your
   tailnet's rules let each Mac you added reach this one (ports 443 and
   7301), add it back
   ([install.md](install.md#on-studio-a-add-studio-b-to-the-placer)),
   and run that section's checks from its VM. Its secret came back with
   the backup, in `~/fragment-box/secrets/`.
7. **Start it all again,** in the box:

   ```sh
   systemctl daemon-reload
   systemctl restart nginx
   systemctl enable --now tsidp macrofiche fragment-box
   systemctl enable --now fragment-box-backup.timer fragment-box-cert.timer
   ```

**Check:** `fragment operator people` (as in
[Step 12](install.md#step-12-first-sign-in-and-a-smoke-test), item 9)
lists your people. A person signs in as before, and sees their agents,
chats and files. An app that uses a secret from their Vault still works.

Once you're sure, delete the `/var/lib/fragment-box.before-restore-*`
folder.

**To move Fragment to Studio B** (when Studio A fails):

1. Stop Studio A's VM so it can't start again, even after a reboot. Two
   copies must never run at once: both would be the same `idp` device on
   the tailnet, and both would back up as the same box. On Studio A, if
   you can still reach it, stop Fragment in the box first
   (`sudo systemctl stop fragment-box`, and wait for it to return), then
   on the Mac:

   ```sh
   sudo launchctl disable system/chat.finite.fragment-box-vm
   sudo launchctl bootout system/chat.finite.fragment-box-vm
   ```

   If you can't reach it, keep it off the network until you can.
2. If Studio B runs agents' computers, take it out first, to give the
   box its memory: stop its VM and remove its LaunchDaemons, as
   [install.md](install.md#taking-a-mac-out) says on that Mac.
3. Build the restore target on Studio B and restore onto it as above,
   with Studio B's tailnet address in its pf rules. Add back the Macs
   you added only after the next step.
4. In your tailnet policy, swap the addresses of `studio-a` and
   `studio-b` under `hosts`
   ([prepare.md](prepare.md#tailscale)). Then add back each Mac you
   added, as the restore's step 6 says.
5. Point the four DNS records at Studio B's tailnet address.
6. Sign in, and check that a person's agents, chats and files are there.

To serve from Studio A again later, do the same the other way round:
stop Fragment in Studio B's box, stop and disable Studio B's VM, restore
its latest backup onto Studio A,
and swap the addresses back. Studio A's VM stays disabled until you turn
it on again:

```sh
sudo launchctl enable system/chat.finite.fragment-box-vm
sudo launchctl bootstrap system /Library/LaunchDaemons/chat.finite.fragment-box-vm.plist
```

### Test a restore

Once a month, and once at install, restore the latest backup into a
scratch VM on Studio B, while Studio A keeps serving. If Studio B runs
agents' computers, its VM leaves no memory for a scratch box: use
another Mac for the test.

1. Build the restore target there and restore as above, with these
   changes, so the scratch box never acts as Studio A:
   - in step 5, also leave out tsidp's state: add `--exclude
     /var/lib/tsidp`. Two copies of the `idp` device on one tailnet
     clash;
   - in steps 5 and 6, skip everything about Macs you added: don't
     restart them, don't point them anywhere, and never add one to the
     scratch box's placer. They belong to Studio A, and their computers
     are its people's;
   - in step 7, only `systemctl daemon-reload && systemctl restart nginx
     && systemctl start fragment-box`. Then make sure tsidp and the
     backup timer stay off, even after a reboot (a timer there would back
     up the scratch box as if it were Studio A):

     ```sh
     systemctl disable --now tsidp fragment-box-backup.timer
     systemctl is-enabled tsidp fragment-box-backup.timer   # disabled, twice
     ```

2. In the scratch box, `fragment operator people`, with the restored
   operator key as in Step 12 item 9, lists the people of Studio A as of
   the snapshot.
3. In your tailnet policy, add two temporary grants: from your test
   laptop to `studio-b` on `tcp:443`, and from `studio-b` to `idp` on
   `tcp:443`. The restored door signs people in through Studio A's
   tsidp.
4. On the test laptop, point the platform's and door's names at Studio
   B's tailnet address in its hosts file. Sign in, and check a person's
   chats and files.
5. Undo the hosts file and the temporary grants, and stop the scratch
   VM.

## The certificate

[Step 7](install.md#step-7-names-dns-and-the-certificate) set up its
renewal:

- `fragment-box-cert.timer` runs `fragment-box-cert.service` every day
  between 14:00 and 15:00, and soon after the box starts if it was off
  then;
- the service runs `/usr/local/sbin/fragment-box-cert`, with lego's
  settings from `/etc/fragment-box/cert.env`. lego renews only when the
  certificate is due, with about a third of its life left. A renewed
  certificate is checked and installed in `/etc/nginx/fragment/`. Then
  the service asks nginx which certificate it serves. If that isn't the
  new one, it reloads nginx and waits until it is, so a reload that
  failed is done again on the next run;
- the service fails if lego fails, if nginx's configuration doesn't
  load, or if the certificate nginx serves expires within a day.

In the box:

```sh
systemctl list-timers fragment-box-cert.timer   # its next run
journalctl -u fragment-box-cert -n 30           # its last run: "nginx serves: serial=..."
sudo systemctl start fragment-box-cert          # run it now
```

**To add a name,** add it to `LEGO_DOMAINS` in `/etc/fragment-box/cert.env`
and run the service now: lego gets a new certificate with every name.

**To renew now, before it's due** (if the certificate's key may have
leaked), run the script once with lego told to renew. It gets a new key
and certificate, and gives them to nginx:

```sh
sudo systemd-run --wait --pipe -p EnvironmentFile=/etc/fragment-box/cert.env \
  -E LEGO_RENEW_FORCE=true -E LEGO_NO_RANDOM_SLEEP=true /usr/local/sbin/fragment-box-cert
```

Let's Encrypt issues at most 5 certificates for the same names each
week, so keep this for when it's needed.

**If the daily health check shows the service failed,** or the expiry
date is less than 14 days away, read its log: lego says what went wrong
(often the DNS token, expired or without access to the zone). Fix it, and
run the service now.

## Upgrades

Each new release is on
[github.com/finitecomputer/fragment-in-a-box/releases](https://github.com/finitecomputer/fragment-in-a-box/releases),
named `box-` and its date: its file and its checksum
([install.md Step 6](install.md#step-6-fragment)). Its notes say whether
the engine or macrofiche changed with it, and name the commits to build.
To be emailed each new release, choose **Watch → Custom → Releases** on
github.com/finitecomputer/fragment-in-a-box. `activate` and `rollback` also
write the release's system images, the agents' and the SimpleX doors', to
`/etc/sandcastle/release-images.json`, for the engine (install.md Step 4).

1. Take a backup ([by hand](#backups)), and note its snapshot's ID
   (`restic snapshots`): when the new release changes how data is
   stored, this snapshot is your way back, for about a week. The tidy
   keeps only the last snapshot of each day, on both copies, by the
   box's own date (`date` in the box), whatever time zone the timer
   names. So a later backup the same day drops this one, the nightly
   one too. Before you take it, `systemctl list-timers
   fragment-box-backup.timer` shows when the nightly runs next, in the
   box's time. If that is still today, wait until it has run, or stop
   the timer (`sudo systemctl stop fragment-box-backup.timer`) and start
   it again tomorrow, not where steps 2 and 3 start it. Take no other
   backup by hand until tomorrow. Then, if
   `/etc/systemd/system/fragment-box.service`
   still has an `ExecStop=` line, from an earlier install, apply
   [its fix](troubleshoot.md#each-stop-of-fragment-ends-failed-with-usage-fragment-box-run)
   now, before anything stops Fragment for this upgrade.
2. In the box, download both files into `~/fragment-box/`, as
   [install.md Step 6](install.md#step-6-fragment) does, then check, unpack
   and make the release current:

   ```sh
   cd ~/fragment-box && sha256sum -c fragment-box-<version>-linux-aarch64.tar.gz.sha256 \
     && { [ /opt/fragment-box/current -ef /opt/fragment-box/releases/<version> ] \
          || sudo tar -xzf fragment-box-<version>-linux-aarch64.tar.gz -C /opt/fragment-box/releases; } \
     && /opt/fragment-box/releases/<version>/bin/fragment-box check --config /etc/fragment-box/box.jsonc \
     && sudo /opt/fragment-box/releases/<version>/bin/fragment-box activate
   ```

   If this release is there already, from an upgrade you went back from
   ([Rolling back](#rolling-back), [Restore](#restore)) or a step 2 that
   was cut short, `tar` writes the archive you just checked over it, so
   its programs are the ones the checksum covers. The current release is
   never unpacked over. `activate` then checks each of the release's
   files against its own list, and refuses one it didn't ship.

   `check` warns that `/etc/sandcastle/release-images.json` does not
   name this release's images. That is expected before `activate`, which
   writes it. It also warns if your box has no placer yet: step 4 adds
   it. Fix any other warning first. `activate` says whether you
   can roll back to the release before. When the new release changes how
   data is stored, you can't: the backup is the way back.

   If you added Macs for computers, stop the backup timer before
   `activate` (`sudo systemctl stop fragment-box-backup.timer`): a backup
   restarts Fragment, which would start the new release before the Macs
   have its list. Right after `activate`, copy the list it wrote to each
   of them ([install.md](install.md#the-agents-system-image-list)), then
   `sudo systemctl start fragment-box-backup.timer`. A Mac without the
   list prepares the new image in a virtual machine of its own, which
   takes about half an hour.
3. If macrofiche changed, stop the backup timer, Fragment and macrofiche
   first (`sudo systemctl stop fragment-box-backup.timer fragment-box
   macrofiche`): building it replaces the git it runs, and a backup would
   start macrofiche again. In `~/src/macrofiche`, `git fetch && git
   checkout <the macrofiche commit its notes name>`, then run
   [Step 6](install.md#step-6-fragment)'s `cargo xtask engine`, `cargo
   build`, `install` and `ln` lines. Keep the old binary: the `macrofiche`
   link names the one in use. Then `sudo systemctl start macrofiche
   fragment-box-backup.timer`.
4. If the engine changed, replace its programs and keep its settings.
   From sandcastle's `docs/mac.md`, run step 5 only. Build first, with
   Fragment running, so it is down only for the install and the
   engine's restart: the engine runs the programs installed in
   `/opt/sandcastle`, not this build. Step 1's backup recorded the commit
   checked out in `~/src/sandcastle` as the engine's, so check out the
   new one only now. Note the one before it:

   ```sh
   cd ~/src/sandcastle && OLD=$(git rev-parse --short=9 HEAD) && echo $OLD
   git fetch && git checkout <the sandcastle commit its notes name>
   ```

   Then run its two `cargo build` lines. Rebuild libkrun or libkrunfw
   only if its notes say their versions changed. Then stop Fragment
   (`sudo systemctl stop fragment-box`), keep the engine's programs and
   libraries for the way back ([Restore](#restore) step 3), and run its
   `sudo install` lines:

   ```sh
   [ -d /opt/sandcastle/previous-$OLD ] || { sudo mkdir /opt/sandcastle/previous-$OLD \
     && sudo cp -a /opt/sandcastle/bin /opt/sandcastle/lib /opt/sandcastle/previous-$OLD/; }
   ```

   Restarting the engine ends the agents' computers, each back from its
   last save, as [a reboot](#after-a-mac-restarts) does.
   Don't run its step 6: it writes a new `/etc/sandcastle/engine.json`
   without your box's own settings
   ([install.md Step 4](install.md#step-4-the-sandcastle-engine)), and
   agents would lose their way to your platform and apps. Then start the
   engine on its new programs, and Fragment after it:

   ```sh
   sudo systemctl restart sandcastle-engine
   sudo journalctl -u sandcastle-engine _SYSTEMD_INVOCATION_ID=$(systemctl show -p InvocationID --value sandcastle-engine) | grep -E 'serving on|front door'
   ```

   The journal shows `serving on`, then `front door:` with your names.
   If it shows nothing yet, run that line again a few seconds later.

   **If `/etc/fragment-box/box.jsonc`'s `engine` still names
   `/var/lib/sandcastle/engine.sock`,** your box has no placer yet: add
   it now, in this order. Each part can be done again, so if you stop
   part way, start again here:

   - Write its settings and its service, start it, and run its Check
     ([install.md Step 4](install.md#step-4-the-sandcastle-engine), The
     placer). Don't go on until the placer answers.
   - In `/etc/systemd/system/fragment-box.service`, add
     `sandcastle-placer.service` to the `After=` and `Wants=` lines, as
     [install.md Step 11](install.md#step-11-the-stack-as-a-service) has
     them, then `sudo systemctl daemon-reload`.
   - Last, in `/etc/fragment-box/box.jsonc`, set `"engine":
     "/run/sandcastle-placer/engine.sock"`.

   Port 7301 waits for your next planned VM restart: add its forward to
   `~/fragment-box/box.yaml` (`limactl edit box`, with the VM stopped)
   and its lines to pf
   ([install.md Step 8](install.md#step-8-the-front-door)) then. You need
   them before you add a Mac.

   Otherwise, restart the placer on its new program:
   `sudo systemctl restart sandcastle-placer`.

   On each Mac you added, replace the engine's programs the same way, in
   its VM, and restart its engine and node: `sudo systemctl restart
   sandcastle-engine sandcastle-node`. That ends the computers running
   there, each back from its last save.

   Then check, and start Fragment only if the check passes:

   ```sh
   /opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc \
     && sudo systemctl start fragment-box
   ```

   `check` ends with `ok` and no warning, and prints a `machine … up`
   line for each Mac. It stops with an error if `engine.json` lost its
   `front_door` or `trusted_images`: put them back as Step 4 says,
   restart the engine, and run it again. Fragment now runs the new
   release: skip step 5, so it starts once, not twice.

5. If the engine didn't change, restart Fragment on the new release:
   `sudo systemctl restart fragment-box`.

Either way, watch the log, sign in once, and check that the SELF-FENCE
count stays at 0. When the release names a new agents' system image
(`fragment-box version` before and after), the start downloads and
prepares it first, as at install: a few minutes.

An upgrade changes `/opt/fragment-box` alone: your data in
`/var/lib/fragment-box` and your settings stay as they are. Keep the last
two releases in `/opt/fragment-box/releases/`, and delete older ones.

## Rolling back

`rollback` makes the release before current again, and its agents'
system image the engine's. It refuses when the two releases store data
differently, because the newer one may already have changed your data.
Then restore the backup taken before the upgrade instead
([Restore](#restore)). Every release before the placer stores data
differently from the releases with it, so a rollback never goes back
past the placer.

If only Fragment's release changed with the upgrade, in the box:

```sh
sudo /opt/fragment-box/current/bin/fragment-box rollback
sudo systemctl restart fragment-box
```

If macrofiche or the engine changed too, stop Fragment first, and start
it once, last:

1. `sudo systemctl stop fragment-box`, then `sudo
   /opt/fragment-box/current/bin/fragment-box rollback`.
2. If macrofiche changed: `sudo systemctl stop macrofiche`, put back
   the macrofiche from before the upgrade as [Restore](#restore) step 3
   does, then `sudo systemctl start macrofiche`.
3. If the engine changed: as root (`sudo -i`), put back the programs
   and libraries [Upgrades](#upgrades) step 4 kept, as
   [Restore](#restore) step 3 does, then `systemctl restart
   sandcastle-engine sandcastle-placer`. On each Mac you added, the same
   in its VM, then `sudo systemctl restart sandcastle-engine
   sandcastle-node`. This ends the agents' computers, each back from its
   last save.
4. `sudo systemctl start fragment-box`.

The older release then stops and starts as it did: if it predates
keeping computers across restarts, a computer still running at the
restart starts again from its last save.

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

## Messengers

People can message their agents from a chat app as well as from
Fragment: SimpleX Chat, Slack or Telegram. You choose which of these
your box offers, in `/etc/fragment-box/box.jsonc`:

```jsonc
  "messengers": ["simplex", "slack"]
```

- **Left out,** your box offers SimpleX, and Slack when the public inbox
  is on ([webhooks.md](webhooks.md)). An upgrade keeps that.
- **`[]`** offers none.
- `check` refuses a name it doesn't know, a name given twice, `slack`
  without the public inbox (Slack's events come in through it), and
  `telegram`: Telegram doesn't run on a box yet.

Check it, and restart Fragment:

```sh
/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc | grep messengers
sudo systemctl restart fragment-box
```

`check` prints what your box offers and what it leaves off, such as
`messengers: SimpleX, Slack; off: Telegram`. A release from before
SimpleX ran on a box can't run it, so while `messengers` names it the
line ends `SimpleX: not on this release, so Settings doesn't offer it`.
Upgrading offers it with no change to your config.

People see only what your box offers in Settings. When you turn one off:

- Settings no longer offers to set it up.
- A person who set it up before keeps a row for it, saying **Off on this
  platform**, with **Open** for its chat and **Remove**. The chat and
  everything said in it are kept until they remove it. Remove deletes
  that chat, and with it the account it paired and its token.
- Nothing passes between the app and the agent while it's off: messages
  sent from the app are dropped.
- Turned back on, it works again as before. Nobody sets it up again.

## A public copy of an app

Your box serves apps to your tailnet only. A person who wants people
outside your organisation to see an app can copy it to Finite's hosted
service, with their own account at `https://finite.chat`. Whether to
do this is your organisation's choice, app by app.

The copy is a separate app on Finite's service. It takes the app's code
and the files in its folder, including any the app wrote there. It
doesn't take the rest of what the app stored as people used it, or its
secrets. Whatever the copy stores from then on stays on Finite's
service, and later changes to one copy don't reach the other.

On the person's laptop, with the Fragment CLI signed in to your box
([install.md Step 12](install.md#step-12-first-sign-in-and-a-smoke-test)),
in a new, empty folder. Stop if any step fails:

```sh
mkdir -p ~/public && mkdir ~/public/<label>                   # mkdir refuses a folder that's already there
fragment sync <its full name> --dir ~/public/<label> --live   # the app as your box serves it
rm -rf ~/public/<label>/.fragment                            # the copy is no longer the box's
```

Look through `~/public/<label>` before you go on: everything in it will
be public. Remove anything private. Then:

```sh
export FRAGMENT_HOST=https://finite.chat                     # this shell only
fragment login                                               # once, as their finite.chat account
fragment create <label> --visibility public                  # prints the copy's full name
fragment deploy <the copy's full name> --dir ~/public/<label>
```

`FRAGMENT_HOST` points only that shell at Finite's service. Everywhere
else the CLI still talks to your box.

## Keeping software up to date

Once a month, in a quiet hour, after a backup:

- **macOS** on each Mac, by hand (General > Software Update). An update
  restarts the Mac by itself, so on the Mac that serves Fragment (Studio
  A, or Studio B after a move) first stop Fragment, then the VM, as for a
  planned reboot
  ([After a Mac restarts](#after-a-mac-restarts)), without the last
  command, `fdesetup authrestart`.
- **Tailscale** on each Mac, when Finite names a newer version: Step 1's
  commands with that version as `T`, then `sudo tailscale up` again if
  it asks. `install-system-daemon` replaces the running `tailscaled`,
  which drops the tailnet for a moment, so do it at the Mac or over SSH
  to its address on your office network.
- **The box's Debian packages:** in the box, `sudo apt-get update &&
  sudo apt-get upgrade`, then restart the VM
  ([Start, stop and restart](#start-stop-and-restart)). The same in the
  VM of each Mac you added, then `sudo launchctl kickstart -k
  system/chat.finite.fragment-computers-vm` on that Mac: its computers
  start again elsewhere, each from its last save.

Upgrade Fragment, celld, macrofiche and the engine only as Finite's
releases say ([Upgrades](#upgrades)). A new macrofiche release is
Upgrades' step 3: its git and its binary built at the new commit while
Fragment and macrofiche are stopped.

## Never run these

- Never delete, move or edit anything under `/var/lib/fragment-box`. It
  holds all of Fragment's data, and its `secrets/host-secret` seals every
  person's Vault: lose it and their secrets are lost.
- Never run a second `fragment-box run` beside the service: two would
  share one set of data, so the second is refused. Use `systemctl` to
  stop, start and restart.
- Never change files under `/opt/fragment-box/releases/`. A release is
  checked when it's made current, and replaced whole.

An upgrade is a new release made current, and nothing more.
