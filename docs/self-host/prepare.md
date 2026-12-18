# Before you install

Have everything here ready before you start [install.md](install.md).
Most of it is ordering hardware, setting up accounts, and four decisions
that are yours to make, with a fifth you can leave for later.

## Decisions you make

### What each Mac does

Fragment runs on one Mac, Studio A: the platform, all its data, and
agents' computers. **Each Mac you add runs more agents' computers,** so
more agents can be awake at once ([Hardware](#hardware) says how many).
Studio A starts each computer on a Mac with room for it: the one it ran
on last, while that one has room, and otherwise the one with the most
room. A computer on a Mac that goes away starts again on another Mac,
from its last save. An added Mac keeps no data of its own: only the computers
running on it. Give it to Fragment alone, with nobody using it as a
desktop ([Hardware](#hardware) says why).

You can add a Mac at any time after the install
([install.md](install.md#another-mac-for-agents-computers)), and take
one out again.

A second Mac, Studio B, can also do any of these, beside running
computers or instead:

- **Run your own models**, if you choose local models (below).
- **Hold the backups' first copy** (below).
- **Hold a stopped copy of Studio A's install**, so you can bring the
  service up there if Studio A fails. You restore Studio A's latest
  backup onto it first ([operate.md](operate.md#restore)).

Fragment does not run on both Macs at once, and doesn't fail over by
itself. One Mac serving keeps all its data on its own disk, which is the
simplest and most reliable setup. Backups protect that disk.

With one Mac only, everything above runs on Studio A, and backups go to
another machine or a disk you choose.

### FileVault and reboots

Tailscale and the box start at boot, before anyone logs in, so no one
needs to stay logged in to the Mac. Choose one:

| | After a reboot | Data at rest |
|---|---|---|
| FileVault off | Comes back by itself | Not encrypted |
| FileVault on | A planned reboot, which ends with `sudo fdesetup authrestart`, comes back by itself. After an unplanned one (a power cut, a crash), the Mac waits at its unlock screen until someone unlocks it: over SSH from your office network on macOS 26 and later, or at the Mac | Encrypted |

With FileVault on, `fragment` must be one of the users who can unlock
the disk, and you run `fdesetup authrestart` as `fragment`. After an
unplanned reboot, Screen Sharing can't reach the unlock screen, and
Tailscale isn't running yet. On macOS 26 and later, SSH from your office
network can unlock it
([troubleshoot.md](troubleshoot.md#after-a-reboot-the-site-never-comes-back)),
so keep a note of each Mac's office-network address. On older macOS,
someone must be at the Mac. Have someone at the Mac for the first planned
reboot too ([Step 14](install.md#step-14-a-reboot-on-purpose)), in case it
stops at the unlock screen.

**Recommended:** FileVault on, a UPS on each Mac, and for every planned
reboot, Fragment and the VM stopped first, then `sudo fdesetup
authrestart` ([operate.md](operate.md#after-a-mac-restarts)).

### Where models run

Agents need text models. Choose:

- **Hosted and private:** Tinfoil's confidential inference, or Finite
  Private, which runs on Tinfoil. Either needs a key: from Tinfoil, or
  from Finite for Finite Private.
- **Local:** your own OpenAI-compatible model servers on Studio B
  (llama.cpp's server, MLX, LM Studio, Ollama). They cost nothing per
  call.
- **A mix** of the two.

[Models](#models) below says what each choice needs.

### Where backups go

The box encrypts each backup with a passphrase only you hold, before it
leaves the box. Choose two places for it:

- **The first copy, close by,** for a fast restore: Studio B, reached
  over the tailnet by SSH. With one Mac only, any other machine on your
  network that accepts SSH logins.
- **The off-site copy, in another building:** a bucket at a storage
  service that speaks the S3 protocol (Amazon S3, Cloudflare R2,
  Backblaze B2, Wasabi, or your own MinIO), with an access key that
  reaches that bucket and nothing else.

Each place needs room for about one copy of the box's data, plus what
changes each day. Backups are kept for 7 days, then weekly for 5 weeks,
then monthly for a year. [operate.md](operate.md#backups) says how they
run.

### Webhooks and Slack

Decide whether outside services may deliver events to your apps:
**webhooks**, which Slack needs to bring agents into your team's Slack,
and which GitHub, Linear and others use. It's off unless you turn on the
**public inbox**: one public name, such as `inbox.tail1234.ts.net`, that takes
deliveries to apps' inboxes and nothing else. You can turn it on at any
time after the install. [webhooks.md](webhooks.md) says what it opens,
and how.

## Hardware

- **Apple silicon M3 or later** in Studio A, and in each Mac that runs
  agents' computers or may ever serve. An M1 or M2 Mac can't run agents' computers: they need
  nested virtualization, which Apple offers from M3 on. Check with
  `sysctl -n machdep.cpu.brand_string`.
- **macOS 15 or later.** Check with `sw_vers -productVersion`.
- **Memory.** The box is given a fixed amount of memory, and macOS never
  gets it back while the box runs. Leave macOS 16 GB and give the box the
  rest. Then:
  - the computers' budget is the box's memory less 8 GB
    ([Step 4](install.md#step-4-the-sandcastle-engine));
  - the engine counts each awake agent's computer as 6 GB against that
    budget, so the budget divided by 6 GB is how many agents can be awake
    at once;
  - an awake agent really uses about 0.7 GB, and about 2 GB while its
    browser is open;
  - plan for one person in three having an agent awake at the busiest
    time;
  - each person who links SimpleX to their agent gets a SimpleX door: a
    small VM that holds their SimpleX connection, always on, whether or
    not their agent is awake. The engine counts each as 256 MB against the
    same budget.

  For example, a Mac Studio with 128 GB leaves the box 112 GB. The budget
  is then 104 GB, room for 17 agents awake at once. But the engine's
  settings from [Step 4](install.md#step-4-the-sandcastle-engine) let it
  run at most 16 computers at a time, so 16: enough for about 50 people.
  If all 50 link SimpleX, their doors take 12.5 GB of the budget, which
  leaves room for 15 agents awake at once.
  Watch memory in the first weeks
  ([operate.md](operate.md#the-daily-health-check)) and adjust.

  **Each Mac you add** gives its own VM the Mac's memory less 16 GB, and
  its computers' budget is that VM's memory less 4 GB, since nothing else
  runs there. It runs at most 16 computers too. So a second Mac Studio
  with 128 GB adds 16 agents awake at once: enough for about 100 people
  in all: Studio A counts each added Mac's budget as room for
  computers.

  Keep each Mac you add for Fragment alone: nobody signed in at its
  desktop, and no other apps. Its macOS needs the 16 GB the VM leaves
  it, so don't give the VM more. On a test Mac whose macOS ran short of
  memory, with a desktop session open, pages in agents' browsers there
  loaded 10 to 25 times slower than on a Mac with memory to spare. A
  Mac with 32 GB adds room for two computers; one with less adds none.
- **Disk.** The box needs 64 GB for agents' system images (a few GB for
  each release it has run), plus
  about 20 GB per person, and should stay under 70% full. So give it 64
  GB plus 20 GB per person, plus a half again: about 1.6 TB for 50
  people, and never less than 500 GB. The box's disk is a file on the
  Mac's disk that grows as it fills, so the Mac's free space must cover
  it. You can make it bigger later
  ([troubleshoot.md](troubleshoot.md#the-boxs-disk-is-more-than-70-full)),
  but never smaller. A Mac you add needs 200 GB free for its VM: the
  agents' system images, and what its computers write between saves.
- **Wired Ethernet** for both Macs, each with a fixed address on your
  office network (a DHCP reservation), so you can reach it there when the
  tailnet can't. A Mac at its FileVault unlock screen can't sign in to a
  network port that needs 802.1X: give the Macs ports that don't.
- **A UPS** for each Mac. A power cut is a reboot.

## Each Mac's settings

[install.md](install.md#step-0-macos-each-mac) sets these. Know them in
advance, since some need a person at the Mac.

- **Never sleeps.** A sleeping Mac takes Fragment down.
- **Starts again after a power failure.**
- **Automatic macOS updates off.** They reboot the Mac. Update by hand,
  in a quiet hour, after a backup, with Fragment and the VM stopped
  first ([operate.md](operate.md#keeping-software-up-to-date)).
- **A dedicated macOS admin user, `fragment`,** which owns and runs the
  box. Not anyone's personal account.

## Tailscale

- **Your organisation's own tailnet,** on a plan that covers your people.
- **Every person's devices on it,** signed in with an identity whose login
  is their real email address at your domain. A GitHub login (such as
  `someone@github`) can't sign in to Fragment.
- **People's devices are not tagged.** tsidp refuses sign-in from tagged
  devices. Leave Studio A untagged too: the box's calls to tsidp come
  from it.
- **Tailscale's open-source `tailscaled` on each Mac,** not Tailscale's
  Mac apps. It starts at boot, before anyone logs in; the apps connect
  only once someone logs in ([Step 1](install.md#step-1-tailscale-each-mac)).
- **MagicDNS on, and HTTPS certificates on** (admin console, DNS). Note
  that HTTPS certificates are public record, so your tailnet's name is
  too.
- **Key expiry disabled** for each Mac and for the `idp` device you add
  in [Step 9](install.md#step-9-sign-in-tsidp-and-the-door). By default a
  device's key expires after 180 days and the device drops off the
  tailnet.
- **Studio A's tailnet address kept.** Your DNS points at it. If you
  remove and re-add the Mac, it gets a new address. The admin console can
  pin it.
- **Access rules.** Add these to your tailnet policy file (admin console,
  Access controls). Fill in the `idp` device's address after
  [Step 9](install.md#step-9-sign-in-tsidp-and-the-door):

  ```hujson
  "hosts": {
    "studio-a": "<Studio A's 100.x address>",
    "studio-b": "<Studio B's 100.x address>",
    "idp":      "<the idp device's 100.x address>",
  },
  "grants": [
    // people reach Fragment, and sign in at tsidp
    { "src": ["autogroup:member"], "dst": ["studio-a", "idp"], "ip": ["tcp:443"] },
    // admins reach both Macs by SSH and Screen Sharing
    { "src": ["autogroup:admin"], "dst": ["studio-a", "studio-b"], "ip": ["tcp:22", "tcp:5900"] },
    // Studio A reaches Studio B: the backups, its agents' computers, and
    // your model servers' ports
    { "src": ["studio-a"], "dst": ["studio-b"], "ip": ["tcp:22", "tcp:7300", "tcp:<model server ports>"] },
    // Studio B's agents' computers reach your platform and apps, and hand
    // their requests back to Fragment
    { "src": ["studio-b"], "dst": ["studio-a"], "ip": ["tcp:443", "tcp:7301"] },
    // Studio A reaches tsidp, and may register clients there
    { "src": ["studio-a"], "dst": ["idp"], "ip": ["tcp:443"],
      "app": { "tailscale.com/cap/tsidp": [{ "allow_dcr": true, "users": ["*"], "resources": ["*"] }] } },
  ],
  ```

  Leave out what Studio B doesn't do: port 7300 and Studio B's own rule
  if it runs no computers, port 22 if it holds no backups. Each other Mac
  you add for computers gets a `hosts` entry and the same two rules as
  Studio B, with its own name.

  Remove the policy's allow-all rule (a new tailnet's default lets every
  device reach every other) and any rule broader than these. Then check
  from an ordinary person's device: `https://chat.example.net` opens once
  Fragment runs, and `ssh` to either Mac is refused.

  If Studio B ever takes over from Studio A, swap their addresses under
  `hosts`.

## Outbound internet

Give both Macs and the box open outbound HTTPS. An outbound proxy, or an
allow-list of hosts, isn't supported. The box reaches:

- GitHub, Debian's package mirrors, and Rust's servers
  (`static.rust-lang.org`, `crates.io`), to install and upgrade;
- the registry Finite publishes the system images to (`ghcr.io`): the
  agents' and the SimpleX doors',
  at the first start and after an upgrade;
- Let's Encrypt and your DNS host's API, for the certificate;
- your off-site backups' storage service;
- Tailscale's coordination servers;
- your hosted model provider, if you use one;
- each provider your people connect, if you set any up
  ([connections.md](connections.md)): its sign-in and API addresses, such
  as `oauth2.googleapis.com`, `login.salesforce.com` and `slack.com`;
- the public internet, for the web pages and public services your agents
  and their apps use.

## Domain, DNS and the certificate

- **A domain used only by Fragment,** or a subdomain delegated to its own
  DNS zone. The box keeps an API token for this zone to renew its
  certificate, so never give it your organisation's main zone.
- **Your DNS host supports the DNS-01 challenge through lego**, the
  certificate tool the install uses (most do: Cloudflare, Route 53,
  Gandi, DigitalOcean and many more). You need an API token for it,
  limited to that one zone.
- **Four names**, each an A record pointing at Studio A's tailnet address
  (100.x), not proxied, with a TTL of 300 seconds:

  | Name | What | Example |
  |---|---|---|
  | The platform | Sign-in, chats, everything people use | `chat.example.net` |
  | The door | Sign-in's identity door | `door.example.net` |
  | The code store | Your apps' source, which people's CLI and agents' computers read and write | `code.example.net` |
  | Apps | Each app, `<name>.apps.example.net` | `*.apps.example.net` |

  A public record that points at a tailnet address works only from the
  tailnet. Keep the door and the code store outside the apps' wildcard,
  or an app named `door` or `code` could never be reached.

Tailscale's own `ts.net` names can't serve Fragment's apps: they have no
wildcard certificates. That is why you need your own domain.

## Sign-in

- **The email domains to trust.** tsidp doesn't say whether an email
  address was verified, so the door trusts the domains you name, such as
  `example.org`. Anyone signed in to your tailnet with an address at those
  domains can sign in.
- **The first operator:** your Fragment administrator. Fragment makes an
  operator key at its first start, and whoever holds it in the box is an
  operator ([install.md Step 12](install.md#step-12-first-sign-in-and-a-smoke-test)).
  An operator can see everyone who has signed in, remove a
  person and their data, and manage people's plans and credit
  ([operate.md](operate.md#operator-tasks)).

## Secrets

Keep these out of chat and email. Share them through a password manager,
and keep an offline copy of the ones marked. The install makes most of
them.

| Secret | Who makes it | Where it lives in the box | Offline copy |
|---|---|---|---|
| The DNS API token | You | `/etc/fragment-box/dns-token`, root only | |
| The model key | You, or Finite for Finite Private | `~/fragment-box/secrets/model-key` | |
| The host secret | Fragment, at its first start | `/var/lib/fragment-box/secrets/host-secret` | **Yes.** It seals every person's Vault, the secrets they keep in Fragment for their agents. Lose it and those secrets are lost |
| OpenBao's state and seal key | Fragment | `/var/lib/fragment-box/openbao/` | **Yes** |
| The operator key | Fragment | `/var/lib/fragment-box/secrets/operator-key` | **Yes** |
| The door's secrets | Fragment | `/var/lib/fragment-box/secrets/` (`door-secret`, `door-client-secret`) | |
| The code-store key, which Fragment signs its calls to macrofiche with | [Step 6](install.md#step-6-fragment) | `~/fragment-box/secrets/codestore-key.pem` | |
| tsidp's secret for the door | [Step 9](install.md#step-9-sign-in-tsidp-and-the-door) | `~/fragment-box/secrets/tsidp-client-secret` | |
| The backups' passphrase | You, at [Step 13](install.md#step-13-the-first-backup-and-a-restore) | `/etc/fragment-box/backup/password` | **Yes.** Without it, no backup can be opened |
| The off-site bucket's access key | You, at the storage service | `/etc/fragment-box/backup/env` | **Yes,** or make a new key there when you restore |
| The `fragment` user's macOS password | You | | |

## Models

Fragment calls a model for each of these slots. Name every one:

| Slot | Used for |
|---|---|
| `cheap` | Quick, everyday turns |
| `medium` | Most agents' work |
| `fallback` | When another slot's model fails |
| `vision` | Reading images |
| `embeddings` | Search |
| `transcription` | Voice memos. Left out, voice memos get placeholder text instead of a transcript |

The rules:

- Each model server offers the OpenAI-compatible API over HTTPS, at a
  host name with no port. A server of your own gets such a name inside the
  box ([Step 10](install.md#step-10-models)).
- Each slot names its `key`, and the box's settings say which file
  holds each key (`model_keys`, [Step 11](install.md#step-11-the-stack-as-a-service)).
  Slots on one provider name the same key. Your own servers ignore it.
- A model Fragment doesn't know names its `price`: zero for your own
  servers.
- Mark a slot `"private": true` only when its provider keeps your data
  private: your own servers, Tinfoil, Finite Private. When a text slot
  is private, Fragment transcribes voice memos only with a private
  transcription model, and refuses them otherwise.

This is a complete `models` block, for the box's settings
(`/etc/fragment-box/box.jsonc`, [Step 11](install.md#step-11-the-stack-as-a-service)),
for models on your own servers behind `models.example.net`
([Step 10](install.md#step-10-models)).
Replace each model id with the one your server serves:

```jsonc
{
  "models": {
    "cheap":    { "provider": "openai", "base_url": "https://models.example.net/v1",
                  "key": "fragment-model-key", "model": "<a fast text model>",
                  "price": { "input": 0, "output": 0 }, "private": true },
    "medium":   { "provider": "openai", "base_url": "https://models.example.net/v1",
                  "key": "fragment-model-key", "model": "<your main text model>",
                  "price": { "input": 0, "output": 0 }, "private": true },
    "fallback": { "provider": "openai", "base_url": "https://models.example.net/v1",
                  "key": "fragment-model-key", "model": "<a text model that reads images>",
                  "price": { "input": 0, "output": 0 }, "images": true, "private": true },
    "vision":   { "provider": "openai", "base_url": "https://models.example.net/v1",
                  "key": "fragment-model-key", "model": "<a text model that reads images>",
                  "price": { "input": 0, "output": 0 }, "images": true, "private": true },
    "embeddings": { "provider": "openai", "base_url": "https://models.example.net/v1",
                    "key": "fragment-model-key", "model": "BAAI/bge-m3",
                    "dimensions": 1024, "version": "1", "max_input_tokens": 8192,
                    "price": { "input": 0, "output": 0 }, "private": true },
    "transcription": { "provider": "openai", "base_url": "https://models.example.net/v1",
                       "key": "fragment-model-key", "model": "whisper-large-v3",
                       "price": { "audio_minute": 0 }, "private": true }
  }
}
```

For Tinfoil, a text slot is:

```jsonc
"medium": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1",
            "key": "fragment-model-key", "model": "deepseek-v4-1-flash",
            "price": { "input": 0.65, "cached_input": 0.13, "output": 1.45 },
            "images": true, "private": true },
```

and its transcription slot is:

```jsonc
"transcription": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1",
                   "key": "fragment-model-key", "model": "whisper-large-v3-turbo",
                   "price": { "request": 0.01 }, "private": true }
```

Prices are in US dollars: per million tokens for text, per minute or per
request for transcription. A model call spends a person's credit at
its model's price, with nothing added, so give each model the price your
provider charges you. For Finite Private, Finite gives you the base
URL and model ids. If your hosted provider has no embeddings model, run
one on Studio B (for example Hugging Face's text-embeddings-inference with
`BAAI/bge-m3`) and keep the rest hosted.

Hosted transcription may write words such as "Thank you." for a silent
memo.

## If Finite helps with the install

Finite's team can do the install with you over a remote session. Before
that session:

- **Tailnet access:** invite Finite's admins to your tailnet, or share
  the two Macs with Finite's tailnet (Tailscale's device sharing). Sharing
  reaches those two Macs and nothing else of yours. If you share them:
  - The admins' rule in [Tailscale](#tailscale) doesn't cover the people
    you share with. Add a rule that names each email address you shared
    the Macs with, for the time Finite helps, and remove it after:

    ```hujson
    { "src": ["<each address you shared with>"], "dst": ["studio-a", "studio-b"], "ip": ["tcp:22"] },
    ```

    Name the addresses, not `autogroup:shared`: that covers everyone
    who accepted any share into your tailnet. Add `tcp:5900` to it if
    Finite will use Screen Sharing over the tailnet.
  - Finite reaches a shared Mac only by its full name, such as
    `studio-a.<your tailnet>.ts.net`, not by its short name. Send Finite
    both Macs' full names: the admin console's Machines page shows them.
- **SSH:** turn on Remote Login, and add the public key Finite sends to
  the `~/.ssh/authorized_keys` of the macOS user Finite signs in as. That
  is `fragment`, unless you give Finite an admin user of its own. Then:
  - add that user to Remote Login's allowed users (System Settings >
    General > Sharing), where
    [Step 0](install.md#step-0-macos-each-mac) allows only `fragment`,
    and take it out again after. Check it as Step 0 checks `fragment`:
    `ssh <that user>@<the Mac's LAN address> true`;
  - Finite runs the box's commands as `fragment` with `sudo`, which asks
    for that user's password: send it as you send the secrets below.
- **Screen Sharing** on, for the macOS approvals that SSH can't do.
- **A person at the Macs for the first hour.** Some macOS approvals
  ignore clicks made over Screen Sharing.
- Send the secrets above through a password manager's share, never by
  chat or email.

After the install, you decide whether Finite keeps that access.

## Ready to start

You are ready when you have:

- [ ] Studio A (and each Mac you add), M3 or later, macOS 15 or later, wired, on
      a UPS;
- [ ] decided what Studio B does, FileVault, models and backups;
- [ ] the tailnet set up as above, with both Macs on it;
- [ ] the domain, its DNS API token, and the four names planned;
- [ ] the email domains to trust, and who your Fragment administrator is;
- [ ] the model key, or your own model servers running;
- [ ] the backups' two places: SSH to Studio B (or another machine),
      and an S3-compatible bucket off site with an access key for it;
- [ ] the newest release on
      [github.com/finitecomputer/fragment-in-a-box/releases](https://github.com/finitecomputer/fragment-in-a-box/releases):
      its file, its checksum, and the sandcastle and macrofiche commits its
      notes name;
- [ ] access to Finite's repositories on GitHub: `git ls-remote` works
      for `https://github.com/finitecomputer/fragment`,
      `https://github.com/finitecomputer/celld` and
      `https://github.com/finitecomputer/sandcastle`.
