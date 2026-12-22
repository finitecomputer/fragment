# Troubleshooting

Each entry is what you see, why it happens, and what to do. Commands
marked "in the box" run in the Linux VM (`limactl shell box` on
Studio A).

## The site doesn't answer

### `https://chat.example.net` times out from every device

**Cause:** something between the tailnet and Fragment is down: the Mac
is asleep, Tailscale is off, the VM isn't running, or pf's rules aren't
loaded.

**Fix:** on Studio A, check each in turn:

```sh
pmset -g | egrep 'sleep|autorestart'
tailscale status
limactl list
sudo pfctl -a com.apple/fragment-box -s nat
```

In turn: `sleep 0` and `autorestart 1`; this Mac online; `box` as
`Running`; and the `rdr` line.

If the VM isn't running, read `~/fragment-box/vm.log` and start it
again ([operate.md](operate.md#start-stop-and-restart)). If pf's rules
are missing, load them again:
`sudo launchctl kickstart -k system/chat.finite.fragment-box-pf`.

### The site stopped answering, and `limactl list` says `Running`

**Cause:** the VM's own process on the Mac ended (macOS ended it under
memory pressure, or it crashed), and Lima kept running. The
LaunchDaemon's script ends Lima then, and launchd starts the VM again,
in about a minute: `~/fragment-box/vm.log` says `the VM's process … died`.
A LaunchDaemon written before that script runs `limactl` itself, and the
box stays down.

**Fix:** start the VM again: `sudo launchctl kickstart -k
system/chat.finite.fragment-box-vm`. If the LaunchDaemon runs `limactl`
itself, stop Fragment in the box (`sudo systemctl stop fragment-box`),
then write the script and the LaunchDaemon as
[Step 11](install.md#step-11-the-stack-as-a-service) says, and load it
again (`sudo launchctl bootout system/chat.finite.fragment-box-vm`,
then Step 11's `install` and `bootstrap` lines). If it happens again,
the Mac may be short of memory
([below](#macos-slows-down-and-computers-time-out-while-starting)).

### The site answers `502 Bad Gateway`

**Cause:** nginx runs, but Fragment doesn't: it is still starting, or it
stopped.

**Fix:** in the box, `systemctl status fragment-box` and `journalctl -u
fragment-box -n 100`. After a restart, Fragment takes about a minute to
answer. Its very first start takes longer, while it downloads the
agents' system image (a few GB).

### A first start takes half an hour

The log says `still starting after N min` well past five minutes, while
the release downloads and prepares a new agents' system image.

**Cause:** the engine prepares the image in a virtual machine of its
own, nested on a Mac, rather than on the box. It does so when
`engine.json` names no `trusted_images`, or the file it names doesn't
list the release's image or isn't root's alone.

**Fix:** run `/opt/fragment-box/current/bin/fragment-box check --config
/etc/fragment-box/box.jsonc`, and do what its error or warnings say: add
`"trusted_images": "/etc/sandcastle/release-images.json"` to
`/etc/sandcastle/engine.json` and restart the engine
([install.md Step 4](install.md#step-4-the-sandcastle-engine)), or run
`sudo /opt/fragment-box/current/bin/fragment-box activate` again. A start
already preparing the image finishes it either way.

### The site was down for a minute, and the log says `SELF-FENCE`

The log shows "SELF-FENCE: node lease not renewed within TTL".

**Cause:** celld must write a small record to its disk every few seconds.
When it can't within 10 seconds, it stops itself so that its data stays
safe. Fragment then exits with an error ("the node (celld dev) exited by
itself"), and systemd starts it again 10 seconds later: `systemctl show
fragment-box -p NRestarts` counts these restarts. The disk was too slow or
full, or the box was short of memory.

**Fix:** in the box, check `df -h /` and `free -m`. Keep Fragment's data
on the box's own disk, and never copy large files into or out of
`/var/lib/fragment-box/` while Fragment runs. If it happens more than
once a week, contact Finite with the log.

### Studio A answers on port 443 from the office network

**Cause:** the VM forwards ports to every address of the Mac:
`box.yaml` is missing the `ignore` rules, or its port 8791 forward has a
`hostIP` other than `127.0.0.1`.

**Fix:** put [Step 2](install.md#step-2-the-linux-vm)'s `portForwards`
in `~/fragment-box/lima-home/box/lima.yaml`, then restart the VM
([operate.md](operate.md#start-stop-and-restart)).

## After a reboot, the site never comes back

Find the first of these that matches:

- **The Mac is at its FileVault unlock screen** (it answers on its
  office-network address, but not over the tailnet). Unlock it, and
  Tailscale and the box start by themselves, with nobody logged in. On
  macOS 26 and later, from a machine on your office network, such as
  Studio B, SSH in as `fragment` to the Mac's office-network address,
  and give `fragment`'s password. In this example, replace `192.0.2.10`
  with that address:

  ```sh
  ssh -o PreferredAuthentications=keyboard-interactive,password -o PubkeyAuthentication=no fragment@192.0.2.10
  ```

  It says `System successfully unlocked`, closes the connection, and the
  Mac goes on starting. The options make SSH ask for the password: the
  locked Mac accepts no keys.

  From elsewhere on the tailnet, go through Studio B, if it is up and on
  the tailnet. Replace `studio-b.tail1234.ts.net` with Studio B's
  MagicDNS name, and `192.0.2.10` as above:

  ```sh
  ssh -J fragment@studio-b.tail1234.ts.net -o PreferredAuthentications=keyboard-interactive,password -o PubkeyAuthentication=no fragment@192.0.2.10
  ```

  Studio B is reached with your usual key; the options apply to the
  locked Mac only. Screen Sharing can't reach the unlock screen. Someone
  must unlock it at the Mac on older macOS, when the Mac's network port
  needs 802.1X sign-in, or when both Macs are locked (after a power cut,
  say) and nothing else on your office network can reach them. For
  planned reboots, follow
  [operate.md](operate.md#after-a-mac-restarts): it ends with `sudo
  fdesetup authrestart`, which unlocks FileVault once by itself.
- **The Mac stayed off after a power cut.** Set `sudo pmset -a
  autorestart 1`.
- **The Mac isn't on the tailnet** (`tailscale status` fails, or the
  admin console shows it offline). `sudo launchctl print
  system/com.tailscale.tailscaled` should show `state = running`. If it
  says the service isn't found, install it again from Step 1's build:
  `sudo ~/fragment-box/tailscale/bin/tailscaled install-system-daemon`.
- **`limactl list` shows `box` as Running, but the tailnet gets no
  answer, and `lsof -nP -iTCP:8791 -sTCP:LISTEN` on the Mac doesn't show
  `127.0.0.1:8791`.** First check that nginx listens on port 8791 in the
  box: `limactl shell box -- ss -ltn 'sport = :8791'` shows a `LISTEN`
  line. Lima forwards the port only while something listens on it; if
  nothing does, check nginx's settings
  ([Step 8](install.md#step-8-the-front-door)). If nginx listens, the
  VM's front door forwards to another address.
  On a tailnet address it fails whenever the VM starts before Tailscale
  has that address. Set the forward's `hostIP` to `127.0.0.1` in
  `~/fragment-box/lima-home/box/lima.yaml`, use Step 8's pf rules, and
  restart the VM ([operate.md](operate.md#start-stop-and-restart)).
- **A macOS prompt asks whether `limactl` may accept incoming
  connections.** The application firewall is on. Allow `limactl` (System
  Settings > Network > Firewall > Options), or turn the firewall off.

## Sign-in

### A person's sign-in is refused at the door

**Cause:** the door accepts only email addresses at the domains it
trusts. Either the person's email domain isn't one of them, or they are
signed in to Tailscale with a login that isn't an email address, such as
a GitHub login (`someone@github`).

**Fix:** add the domain to the trusted domains
([Step 9](install.md#step-9-sign-in-tsidp-and-the-door)) and restart
Fragment, or have the person sign in to Tailscale with their work email.

### tsidp refuses a person's device

**Cause:** the device is tagged in the Tailscale admin console. tsidp
signs in people, not tagged devices.

**Fix:** remove the device's tags.

### Registering the door at tsidp is refused

**Cause:** your tailnet policy doesn't let Studio A register clients at
tsidp: the grant is missing, or `hosts` has the wrong address for
`studio-a` or `idp`.

**Fix:** check the grants and `hosts` in [prepare.md](prepare.md#tailscale)
against the admin console's addresses, then register again.

### People get "too many requests" signing in with the CLI

**Cause:** behind the VM's port forward, every device looks to Fragment
like the same address, so all CLI sign-ins share one limit.

**Fix:** wait a minute, then sign in again, one person at a time.

### An agent's computer can't sign in to an app through tsidp

**Cause:** tsidp signs in the person a device belongs to. An agent's
computer runs on the box, so it has no person of its own. This is by
design.

**Fix:** none needed. Agents open apps through share links.

### A colleague never got an invite email

**Cause:** your box sends no email. An invite still waits for its
person in Fragment.

**Fix:** none needed. Tell them: once they sign in as the email you
invited, they see the invite among their notices and accept it there.
Someone new joins by signing in over the tailnet first.

## Names and certificates

### A device says a name doesn't exist, though its record is there

**Cause:** the device looked the name up before its record existed, and
remembers the answer "missing" for up to an hour.

**Fix:** wait an hour, or clear the device's DNS cache (on a Mac: `sudo
dscacheutil -flushcache; sudo killall -HUP mDNSResponder`).

### The browser says the certificate has expired

**Cause:** the renewal timer didn't run, or its renewal failed.

**Fix:** in the box, `systemctl list-timers fragment-box-cert.timer` shows
whether the timer is on (`sudo systemctl enable --now
fragment-box-cert.timer` if not), and `journalctl -u fragment-box-cert -n
50` shows why its last run failed. Fix that, then run it now: `sudo
systemctl start fragment-box-cert`. See
[operate.md](operate.md#the-certificate).

## Agents and computers

### Agents' computers never start, and the box has no `/dev/kvm`

**Cause:** the Mac is an M1 or M2, or runs macOS older than 15. Agents'
computers need nested virtualization, which Apple offers from M3 and
macOS 15 on.

**Fix:** run Fragment on an M3 or later Mac with macOS 15 or later.

### An agent can't open the platform or its own apps from its computer

The agent reports an error such as "unexpected eof". If every public
website fails too, each after a few minutes, the box's DNS is out
([below](#an-agents-web-requests-hang-for-minutes-then-fail)).

**Cause:** see what the engine's latest start said, in the box:

```sh
journalctl -u sandcastle-engine -o cat \
  --since "$(systemctl show -p ActiveEnterTimestamp --value sandcastle-engine)" \
  | grep -E 'serving on|front door'
```

- `front door: …` without your four names, or with another port:
  `front_door` in `/etc/sandcastle/engine.json` is wrong. Or nginx
  doesn't listen on its port (`127.0.0.1:8443`,
  [Step 8](install.md#step-8-the-front-door)).
- `no front door`: `engine.json` has no `front_door`.
- `serving on` alone, with neither: the engine was built before it had
  the setting, and ignores it.

**Fix:** set `front_door` in `/etc/sandcastle/engine.json`
([Step 4](install.md#step-4-the-sandcastle-engine)), or fix nginx. If
the engine ignores the setting, build it again at the commit your
Fragment release's notes name first. Then, in the box, stop Fragment, restart the engine,
and start Fragment again:

```sh
sudo systemctl stop fragment-box
sudo systemctl restart sandcastle-engine
sudo systemctl start fragment-box
```

### An agent's web requests hang for minutes, then fail

The agent says a web page or download failed after two or three
minutes, with an error such as `unexpected eof while reading`, `TLS
connect error` or `Connection timed out`. Every public website fails,
not just one. The site and chats keep working, and so do the agent's
other tools.

**Cause:** the box can't look up names: its DNS is out. Agents'
computers reach the web through the box, which asks the Mac to look
each name up, and the Mac asks the DNS servers in its network settings,
usually your router's. When none answers, each request waits about two
and a half minutes for that lookup, then fails with an error that names
TLS, not DNS. The box's own names, such as `chat.example.net`, are in
its `/etc/hosts`, so the site and chats keep working.

While DNS is out:

- if your models come from a hosted provider, agents may not answer at
  all, since the box looks the provider's name up too;
- the nightly backup, its off-site copy and the certificate's renewal
  may fail. Each tries again at its next run.

**Check:** on Studio A, as `fragment`:

```sh
scutil --dns | grep 'nameserver\[' | sort -u
curl -sS -o /dev/null -m 10 -w '%{http_code}\n' https://example.com
```

The first lists the DNS servers macOS knows: your network's, and
Tailscale's `100.100.100.100` if it's there. The second prints `200`
when all is well. If the Mac's DNS is out, it says `Could not resolve
host`, or that resolving timed out.

Then in the box:

```sh
resolvectl query example.com
curl -sS -o /dev/null -m 10 -w '%{http_code}\n' https://example.com
```

`resolvectl` prints the name's addresses within a second or two, and
`curl` prints `200`. If the box's DNS is out, `resolvectl` fails with
`resolve call failed`, and `curl` can't resolve the host either.

It's DNS only when a lookup fails: `Could not resolve host`, resolving
timed out, or `resolve call failed`. If names resolve but `curl` still
fails, DNS is fine and this entry doesn't apply: check the Mac's
internet connection.

**Fix:** if the Mac can't resolve names, fix its DNS:

- If its servers are your router's, or your network's own resolver,
  that resolver is down or unreachable: restart it, or ask whoever runs
  your network.
- If someone set the Mac's DNS servers by hand and they no longer
  answer, set working ones, or clear them to use the router's again.
  In System Settings, that's Network, the Mac's connection, Details,
  DNS. Over SSH, `networksetup -listallnetworkservices` names the
  Mac's connections. Replace `Ethernet` with yours, and
  `<resolver address>` with the address of a DNS server that answers:

  ```sh
  networksetup -getdnsservers "Ethernet"
  sudo networksetup -setdnsservers "Ethernet" <resolver address>
  ```

  The first shows the servers set by hand.
  `sudo networksetup -setdnsservers "Ethernet" empty` clears them, so
  the Mac uses the servers your router hands out.

Run the Mac's check again until it prints `200`.

**Once DNS is back:** nothing needs a restart: not Fragment, the engine
or the VM. The box looks names up again within seconds. To clear any
failed answer it kept, in the box:

```sh
sudo resolvectl flush-caches
```

Then run the box's check again. If the Mac resolves names but
`resolvectl` in the box still fails a few minutes later, restart the VM
([operate.md](operate.md#start-stop-and-restart)). That stops every
awake agent's computer, which loses what it did since its last save, so
do it when agents are quiet.

A request that was already waiting when DNS came back may still fail
at the end of its wait. If it does, ask the agent to try again.

**To confirm it's fixed:** run the box's check again: `resolvectl`
prints addresses, and `curl` prints `200`. Then ask an agent to open a
web page, such as `https://example.com`: it answers within seconds. The
next day, check that the backup, its off-site copy and the certificate's
renewal succeeded ([operate.md](operate.md#the-daily-health-check)).

### A person's `fragment sync` or `deploy --dir` can't connect

The CLI reports `code.storage unreachable: error sending request for
url (http://127.0.0.1:8792/…)`, or names `code.example.net`.

**Cause:** the platform tells the CLI where the code store is, and it
says what `CODESTORAGE_API_URL` in `run.sh` says. That must be
`https://code.example.net`, reachable from the tailnet
([Step 11](install.md#step-11-the-stack-as-a-service)): a loopback
address is the laptop's own.

**Fix:** check, from the laptop, that `curl -s -o /dev/null -w
'%{http_code}\n' https://code.example.net/api/repos` prints `401`. If
it doesn't, check the name's DNS record, the certificate's names
([Step 7](install.md#step-7-names-dns-and-the-certificate)) and its
nginx server ([Step 8](install.md#step-8-the-front-door)). Then set
`CODESTORAGE_API_URL` and restart Fragment.

### After a restart, an agent's computer lost its latest work

The agent's chat says its computer restarted, and that changes made
before it stopped weren't kept.

**Cause:** the computer stopped before it was saved. Fragment restarting
or crashing doesn't do that by itself: a computer running then keeps
running, and its agent takes it back when Fragment starts again. What
stops one unsaved:

- the box or its Mac restarting or losing power
  ([operate.md](operate.md#after-a-mac-restarts));
- the engine restarting (below);
- its saves failing for 30 minutes, the longest a computer runs unsaved.

The work lost is what the computer did since its last save: an agent's
computer saves once its work ends and every 15 minutes while it works.

**Fix:** none for the work already lost. An agent that was answering a
message when its computer stopped may carry on by itself once the
computer is back, but not always. If a minute later its chat shows no
reply and it isn't working on one, send the message again; sending it
sooner can make the agent do the work twice. The notice says so too. A
UPS keeps a power cut from reaching the box ([prepare.md](prepare.md)).
For saves that fail, send Finite the end of Fragment's log (`journalctl
-u fragment-box -n 200`).

### Each stop of Fragment ends `failed`, with `usage: fragment-box run`

**Cause:** Fragment's unit still has the `ExecStop` line of an earlier
release, which asked every computer to sleep at each stop. Releases
since leave the computers running, and have no `stop` to run.

**Fix:** in `/etc/systemd/system/fragment-box.service`, delete the
`ExecStop=` line and its comment, and set `TimeoutStopSec=90`, as
[Step 11](install.md#step-11-the-stack-as-a-service) shows. Then run
`sudo systemctl daemon-reload`, and delete the list that line's stop
kept, so a rollback doesn't wake those computers:

```sh
sudo rm -f /var/lib/fragment-box/asleep-at-stop.json /var/lib/fragment-box/asleep-at-stop.lock
```

The next stop takes the new unit, even with Fragment running.

### Every awake agent stopped at once

**Cause:** the engine restarted, for an upgrade or after a crash.
Restarting the engine stops every awake computer.

**Fix:** none needed. Each computer starts again from its last save the
next time it's used. To restart the engine on purpose, stop Fragment
first ([operate.md](operate.md#start-stop-and-restart)). Restarting the
placer doesn't stop an awake computer.

### Every agent that was awake shows its computer "Won't start"

**Cause:** the placer was down for more than 10 minutes while Fragment
ran. Fragment counted each awake computer as ended, but the old copies
still run, so each new start is refused: at once for those at work or
always on, and for the rest when next used. A single computer can show it too, if the
placer restarted while that computer was starting.

**Fix:** once the placer answers again, each person whose computer
shows it opens Settings, Computer, and presses **Restart computer**.
Their computer starts again within seconds, from its last save.
Restarting Fragment doesn't do it. While the placer is down, stop
Fragment before 10 minutes pass
([operate.md](operate.md#start-stop-and-restart)).

### Fragment won't start, and its log names `/run/sandcastle-placer/engine.sock`

**Cause:** the placer isn't running. Fragment reaches the engine
through it.

**Fix:** in the box, `systemctl status sandcastle-placer` and
`journalctl -u sandcastle-placer -n 20`. If the log says the settings
can't be read, fix `/etc/sandcastle-placer/placer.json`: `sudo jq -e .
/etc/sandcastle-placer/placer.json` names the place JSON breaks, and the
log names a setting it refuses. Then `sudo systemctl restart
sandcastle-placer`, and Fragment starts within a minute. If the placer
was down for more than 10 minutes while Fragment ran, see also
[Every agent that was awake shows its computer "Won't start"](#every-agent-that-was-awake-shows-its-computer-wont-start).

If the log names `/var/lib/sandcastle-placer/state.json`, the placer's
record of where each computer runs can't be read. Without it, the
placer takes in each computer it finds running. A Mac you added may
still run an old copy of a computer that runs elsewhere now, so end
those first: in the VM of each Mac you added, `sudo systemctl stop
sandcastle-node sandcastle-engine`. Then, in the box, move the record
aside with Fragment stopped:

```sh
sudo systemctl stop fragment-box
sudo mv /var/lib/sandcastle-placer/state.json /var/lib/sandcastle-placer/state.json.unreadable
sudo systemctl restart sandcastle-placer
sudo systemctl start fragment-box
```

Then start each added Mac's engine and node again (`sudo systemctl
start sandcastle-engine sandcastle-node`). Their computers start again
from their last saves. Send the moved file to Finite.

### A Mac you added doesn't answer

`fragment-box check` warns `machine studio-b (over the tailnet) doesn't
answer`. No computer starts there while it doesn't. After up to 2
minutes, the computers that were at work there or always on start again
on another Mac, the rest when next used, each from its last save. A
computer that had been asleep for more than a few seconds when the Mac
stopped answering starts on another Mac without waiting.

**Cause and fix:** look, in this order:

- **The Mac or its VM is down.** On that Mac, `limactl list` shows
  `computers` as `Running`. If it doesn't, see
  [After a reboot, the site never comes back](#after-a-reboot-the-site-never-comes-back),
  with `fragment-computers-vm` in place of `fragment-box-vm`.
- **Its engine or node is down.** In its VM, `systemctl is-active
  sandcastle-engine sandcastle-node` prints `active` twice. If not,
  `journalctl -u sandcastle-node -n 20` says why.
- **pf isn't sending the port on.** On that Mac, `sudo pfctl -a
  com.apple/fragment-computers -s nat` shows the `rdr` line. If it
  doesn't, `sudo launchctl kickstart -k
  system/chat.finite.fragment-computers-pf`.
- **Tailscale's Mac app runs there, not `tailscaled`.** Under the app,
  pf's redirect never reaches the VM: on that Mac, `curl -s -o /dev/null
  -w '%{http_code}\n' http://127.0.0.1:7300/v1/health` prints `401`, but
  the same call from Studio A's box to `STUDIO_B_IP` times out. Remove
  the app and install `tailscaled`
  ([install.md Step 1](install.md#step-1-tailscale-each-mac)).
- **The tailnet doesn't let Studio A reach it.** From Studio A's box,
  `curl -s -o /dev/null -w '%{http_code}\n'
  http://STUDIO_B_IP:7300/v1/health` prints `401`. If it times out, check
  your tailnet policy's rule for port 7300
  ([prepare.md](prepare.md#tailscale)).
- **The secrets differ.** If that `curl` prints `401` and the warning
  says `unauthorized`, the secret in the box isn't the node's: copy it
  again ([install.md](install.md#on-studio-a-add-studio-b-to-the-placer)).

Once it answers, the computers still running there from before are
stopped: the ones Fragment started again elsewhere are the only copies.

### Agents' computers on a Mac you added lose their latest work

They start again from older saves, or their agents say a save failed.

**Cause:** that Mac's computers save, and reach Fragment, through
Studio A's port 7301, and something on the way refuses them.

**Fix:** in that Mac's VM, `curl -s -o /dev/null -w '%{http_code}\n'
http://TAILNET_IP:7301/` prints `404`: Studio A's placer answers there.
If it times out, check on Studio A that `box.yaml` forwards port 7301
and pf sends it on (`sudo pfctl -a com.apple/fragment-box -s nat` shows
its `rdr` line;
[install.md Step 8](install.md#step-8-the-front-door)), and that your
tailnet policy lets that Mac reach Studio A on port 7301
([prepare.md](prepare.md#tailscale)).

### Agents on a Mac you added can't open the platform or its apps

**Cause:** that Mac's engine sends your names to Studio A's tailnet
address on port 443 (its `front_door`), and something on the way refuses
them.

**Fix:** in that Mac's VM, `journalctl -u sandcastle-engine | grep
'front door'` names `TAILNET_IP:443`, Studio A's address. Then, in the
same VM, `curl -sS -o /dev/null -w '%{http_code}\n' --resolve
chat.example.net:443:TAILNET_IP https://chat.example.net/` prints `200`.
If it times out, your tailnet policy doesn't let that Mac reach Studio A
on port 443 ([prepare.md](prepare.md#tailscale)).

### A computer takes many seconds to start instead of under one

**Cause:** the box's transparent huge pages are set to `madvise`, not
`always`.

**Fix:** in the box, `cat /sys/kernel/mm/transparent_hugepage/enabled`
should show `[always]`. If it doesn't, set it, and keep it across
reboots:

```sh
echo always | sudo tee /sys/kernel/mm/transparent_hugepage/enabled
echo 'w /sys/kernel/mm/transparent_hugepage/enabled - - - - always' | sudo tee /etc/tmpfiles.d/thp.conf
```

### An agent's web browser is very slow, or its pages time out

The agent says its browser didn't respond or timed out, even on a
simple page, while its other tools work.

**Cause:** the engine's settings ask every computer to hand each freed
4 KiB page back at once (`page_reporting.page_reporting_order=0`). On a
Mac, each hand-back is costly, and a web browser frees pages all the
time: it takes a minute or more to start, and its pages seconds to load.

**Fix:** in a quiet hour, since it stops every awake agent's computer.
In the box, `sudo grep -n kernel_args /etc/sandcastle/engine.json`. If
that line names `page_reporting.page_reporting_order=0`, remove it from
the line, and remove the whole line if nothing else is left in it
([install.md Step 4](install.md#step-4-the-sandcastle-engine)). Check
that the file still reads as JSON before you stop anything:

```sh
sudo jq -e . /etc/sandcastle/engine.json >/dev/null && echo valid
```

If it doesn't print `valid`, fix the commas around the line you
changed. Then stop Fragment and restart the engine:

```sh
sudo systemctl stop fragment-box
sudo systemctl restart sandcastle-engine
```

Then check the engine you just started, and only this one, says it is
serving:

```sh
journalctl -u sandcastle-engine _SYSTEMD_INVOCATION_ID=$(systemctl show -p InvocationID --value sandcastle-engine) | grep 'serving on'
```

It prints `serving on /var/lib/sandcastle/engine.sock …`. If it prints
nothing, run it again a few seconds later; if it still doesn't, read
`journalctl -u sandcastle-engine -n 20`. Once it does, start Fragment
again:

```sh
sudo systemctl start fragment-box
```

Each computer gets the new setting the next time it starts. An agent's
browser then starts in a few seconds, and loads a page in under a
second.

### A new agent's computer times out while starting

**Cause:** the computers' budget is full, or the box is out of memory.

**Fix:** in the box, check `free -m`. Idle computers go to sleep by
themselves and free their memory. If this happens at your busiest times,
the box needs more memory ([prepare.md](prepare.md#hardware)).

### SimpleX's setup says "Couldn't reach SimpleX"

**Cause:** each person who sets up SimpleX gets a small VM that stays on:
256 MB of the computers' budget and one of the engine's `vms_max`. Its
first start sets up its databases, which takes about a minute on a Mac.
When the budget or `vms_max` is full, it can't start at all.

**Fix:** press **Try again** once, since a first link on a busy box can
outlast the first try. If it fails again, check in the box that
`/etc/sandcastle/engine.json` leaves room for it: `memory_mib_max` and
`vms_max` as [install.md](install.md) sizes them for your people.

Change nothing if they already do. Restarting the engine ends every
awake agent's computer, each back from its last save, so if you raise
them, do it at a quiet hour. Check that the file still reads as JSON
before you stop anything:

```sh
sudo jq -e . /etc/sandcastle/engine.json >/dev/null && echo valid
```

Once it prints `valid`, stop Fragment and restart the engine:

```sh
sudo systemctl stop fragment-box
sudo systemctl restart sandcastle-engine
journalctl -u sandcastle-engine _SYSTEMD_INVOCATION_ID=$(systemctl show -p InvocationID --value sandcastle-engine) | grep 'serving on'
```

Once the last line prints `serving on`, start Fragment again. If it
prints nothing, run it again a few seconds later.

```sh
sudo systemctl start fragment-box
```

### Agents can't reach a service on your network

**Cause:** by default, agents' apps and jobs reach only public internet
addresses. Addresses such as 10.x, 192.168.x, tailnet addresses and
`.internal` names are refused, to keep apps away from your own network.

**Fix:** offer the service at a public address, or ask Finite about
opening that one service to apps. Every app on the box could then reach
it.

## Models

### Agents' turns fail, or a voice memo or search fails

**Cause:** a model slot is missing from the `models` of
`/etc/fragment-box/box.jsonc`, or uses the provider `workers_ai`. That
provider is Cloudflare's, and your box has none, so each use of that slot
fails. Fragment names each such slot in its log as it starts
(`journalctl -u fragment-box | grep "left on Workers AI"`).

**Fix:** name every slot ([prepare.md](prepare.md#models)), then restart
Fragment.

### Fragment won't start, and the log refuses a model's `base_url`

**Cause:** each `base_url` must be `https://` and a host name, with no
port. An IP address, `localhost`, `host.lima.internal` or a LAN name is
refused.

**Fix:** give your own model servers an HTTPS name inside the box
([Step 10](install.md#step-10-models)).

### Models with different keys can't be mixed

**Cause:** the box gives one model key to every slot.

**Fix:** use one provider's key for every hosted slot. Your own servers
ignore the key.

### A silent voice memo is transcribed as "Thank you."

**Cause:** hosted transcription models invent words on silence.

**Fix:** none. It does no harm.

### Voice memos are refused, or come back as placeholder text

**Cause:** placeholder text means no `transcription` slot is named. A
refusal means a text slot is private and the transcription slot isn't.

**Fix:** name a `transcription` slot. If your text slots are private,
its model must be private too (your own server, or Tinfoil's): mark it
`"private": true` only if it is.

## Webhooks and Slack

These apply only with the public inbox on ([webhooks.md](webhooks.md)).

### `tailscale up` refuses the `inbox` node's tag

The tailnet policy has no owner for `tag:fragment-inbox`. Add the
`tagOwners` entry from [webhooks.md](webhooks.md#1-the-tailnet-policy),
then run `tailscale up` again.

### `tailscale funnel` says Funnel isn't enabled

The policy's `nodeAttrs` don't give `tag:fragment-inbox` the `funnel`
attribute, or HTTPS certificates are off (admin console, DNS). Fix
either, then run the `tailscale funnel` command again.

### Slack says the Request URL didn't respond

Slack checks the app's Request URL when the app is made, before its
signing secret is in Fragment, so the first check fails. On the setup
page, paste the signing secret and the bot token and press **Connect**.
Once it connects, press **Retry** by the Request URL in the app's Event
Subscriptions in Slack.

If it still fails, from a device off your tailnet,
`https://inbox.<tailnet>/` should answer `{"error":"not_found"}`. If it
doesn't, in the box:

- `tailscale funnel status` names Fragment's socket. If not, turn Funnel
  on again ([webhooks.md](webhooks.md#4-funnel));
- `sudo journalctl -u fragment-box | grep 'inbox:' | tail -1` names the
  socket (`alone, through …`). If it says `tailnet only`, `box.jsonc` has
  no `public_inbox`: add it and restart Fragment. If it says `did not
  start`, the line above it says why.

### Deliveries are refused with `403`

The sender doesn't send what the app asks for: its inbox token, or a
signature made with the secret set in the app. An app that checks
signatures takes no token. The public inbox gives every refusal the same
answer, so it can't say which. Send the same delivery from a tailnet
device to `https://chat.example.net/api/f/<app>/inbox` instead: Fragment's
answer there says why. For Slack, paste the signing secret again on the
setup page and press **Connect**.

### Senders get `502`

Fragment is starting, or stopped. Deliveries are refused until it answers,
and senders like Slack send them again later.

## Memory and disk

### macOS slows down, and computers time out while starting

**Cause:** the box was given too much of the Mac's memory. macOS then
compresses the box's memory to survive, and everything in it slows down.

**Fix:** leave macOS at least 16 GB. Stop the VM
([operate.md](operate.md#start-stop-and-restart)), set a smaller
`memory` with `limactl edit box --memory <GiB>`, and start it again.
Lower `memory_mib_max` in `/etc/sandcastle/engine.json` to match
([Step 4](install.md#step-4-the-sandcastle-engine)).

On a Mac you added, the computers placed there slow down. The same fix
applies to its `computers` VM and the `engine.json` in it
([install.md](install.md#another-mac-for-agents-computers)). Anything
else that Mac runs, such as your own models or apps open on its
desktop, needs its memory beside the VM and macOS's 16 GB.

### `check` says `memory_mib_max` leaves chats and pages too little

**Cause:** the computers' budget takes nearly all of the box's memory.
Chats, pages and apps then have no room once computers are busy, and the
box answers them "the server is busy right now". It happens to a large
box whose budget was worked out from the memory the VM was given in
`box.yaml`: Linux in the box has about 2% less, several GB on a large
VM.

**Fix:** set `memory_mib_max` in `/etc/sandcastle/engine.json` to at most
the number `check` gives. The budget
[Step 4](install.md#step-4-the-sandcastle-engine) prints is below it.
Then stop Fragment, restart the engine, and start Fragment again, so chats
and pages get their share:

```sh
sudo systemctl stop fragment-box
sudo systemctl restart sandcastle-engine
sudo systemctl start fragment-box
```

Or give the box more memory, as above.

### An agent's computer won't start: "There's no room on its server for another computer right now"

**Cause:** no Mac that answers has room for another computer. The
computers awake there fill its budget (`memory_mib_max`), or the number
of computers its engine runs at once. The placer refuses another until
one goes to sleep. `fragment-box check` shows the free memory of each
Mac that answers, and warns for one that doesn't.

**Fix:** wait for an agent to finish and its computer to sleep, then press
Restart on the notice. If this happens often, add a Mac for computers
([install.md](install.md#another-mac-for-agents-computers)), or give
the box more memory and raise the budget to match.

### The Mac's memory use only grows while the box runs

**Cause:** macOS doesn't take memory back from a running VM. This is
expected: the box's memory is a fixed pool.

**Fix:** none needed. Restarting the VM resets it.

### The box's disk is more than 70% full

**Cause:** people's data grows, and the engine keeps the agents' system
image of each release the box has run, a few GB each.

**Fix:** in the box, `sudo du -xh --max-depth=2 / | sort -h | tail -20`
shows what's largest. A full disk stops Fragment, so make the disk bigger
before it fills, if the Mac has room: stop the VM
([operate.md](operate.md#start-stop-and-restart)), run `limactl edit box
--disk <new size in GiB>`, and start it again. In the box, `df -h /` then
shows the new size.

## macOS prompts

### `tailscale` shows another version, or says Tailscale is stopped while `tailscaled` runs

**Cause:** one of Tailscale's Mac apps is installed too, and running: it
starts when someone logs in. The `tailscale` command then talks to the
app instead of to `tailscaled`.

**Fix:** remove the app from Applications. Until then, call
`tailscale --socket=/var/run/tailscaled.socket`.

### macOS asks for access to Desktop or Documents

**Cause:** the VM's files are under one of those folders.

**Fix:** keep everything under `~/fragment-box`.

## Copying files to a Mac

### `rsync` on a Mac says ``unrecognized option `--append-verify'``

**Cause:** macOS's own `rsync` is openrsync. It has `--partial` and
`--append`, which pick up a copy that was cut short, but not
`--append-verify`, which also checks the part already copied. Run on a
Mac, it refuses that option. When another machine's `rsync` sends to a
Mac, don't count on that check either.

**Fix:** copy with `--partial --append`. Once the copy is done, compare
the file's checksum at both ends: `shasum -a 256 <file>` on the Mac,
and `sha256sum <file>` (or `shasum -a 256`) where it came from. If they
differ, delete the copy and send it again.
