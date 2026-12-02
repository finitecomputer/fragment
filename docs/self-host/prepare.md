# Before you install

Have everything here ready before you start [install.md](install.md).
Most of it is ordering hardware, setting up accounts, and four decisions
that are yours to make.

## Decisions you make

### What each Mac does

Fragment runs on one Mac, Studio A. The second Mac, Studio B, is the
spare. It can do any of these:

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

The box starts when the `fragment` macOS user logs in. Choose one:

| | After a reboot | Data at rest |
|---|---|---|
| FileVault off, with automatic login of `fragment` | Comes back by itself | Not encrypted |
| FileVault on | A planned reboot with `sudo fdesetup authrestart` comes back by itself. After an unplanned one (a power cut, a crash), the Mac waits at its unlock screen until a person unlocks it | Encrypted |

**Recommended:** FileVault on, a UPS on each Mac, and `sudo fdesetup
authrestart` for every planned reboot. Someone must then be able to
reach the Mac after a power cut.

### Where models run

Agents need text models. Choose:

- **Hosted and private:** Tinfoil's confidential inference, or Finite
  Private, which runs on Tinfoil. Either needs a key.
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

## Hardware

- **Apple silicon M3 or later** in Studio A, and in Studio B if it may
  ever serve. An M1 or M2 Mac can't run agents' computers: they need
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
    time.

  For example, a Mac Studio with 128 GB leaves the box 112 GB. The budget
  is then 104 GB: 17 agents awake at once, enough for about 50 people.
  Watch memory in the first weeks
  ([operate.md](operate.md#the-daily-health-check)) and adjust.
- **Disk.** Give the box at least 500 GB. The system image builder alone
  keeps up to 64 GB, and each person needs about 20 GB more.
- **Wired Ethernet** for both Macs.
- **A UPS** for each Mac. A power cut is a reboot.

## Each Mac's settings

[install.md](install.md#step-0-macos-each-mac) sets these. Know them in
advance, since some need a person at the Mac.

- **Never sleeps.** A sleeping Mac takes Fragment down.
- **Starts again after a power failure.**
- **Automatic macOS updates off.** They reboot the Mac. Update by hand,
  in a quiet hour, after a backup.
- **A dedicated macOS admin user, `fragment`,** which owns and runs the
  box. Not anyone's personal account.

## Tailscale

- **Your organisation's own tailnet,** on a plan that covers your people.
- **Every person's devices on it,** signed in with an identity whose login
  is their real email address at your domain. A GitHub login (such as
  `someone@github`) can't sign in to Fragment.
- **People's devices are not tagged.** tsidp refuses sign-in from tagged
  devices.
- **MagicDNS on, and HTTPS certificates on** (admin console, DNS). Note
  that HTTPS certificates are public record, so your tailnet's name is
  too.
- **Key expiry disabled** for both Macs and for the `idp` device you add
  in [Step 9](install.md#step-9-sign-in-tsidp-and-the-door). By default a
  device's key expires after 180 days and the device drops off the
  tailnet.
- **Studio A's tailnet address kept.** Your DNS points at it. If you
  remove and re-add the Mac, it gets a new address. The admin console can
  pin it.
- **Access rules (grants):**
  - people reach Studio A on port 443 only;
  - admins reach both Macs on port 22 (SSH) and 5900 (Screen Sharing);
  - Studio A may register clients at tsidp ([Step 9](install.md#step-9-sign-in-tsidp-and-the-door)).

## Domain, DNS and the certificate

- **A domain used only by Fragment,** or a subdomain delegated to its own
  DNS zone. The box keeps an API token for this zone to renew its
  certificate, so never give it your organisation's main zone.
- **Your DNS host supports the DNS-01 challenge through lego**, the
  certificate tool the install uses (most do: Cloudflare, Route 53,
  Gandi, DigitalOcean and many more). You need an API token for it,
  limited to that one zone.
- **Three names**, each an A record pointing at Studio A's tailnet address
  (100.x), not proxied, with a TTL of 300 seconds:

  | Name | What | Example |
  |---|---|---|
  | The platform | Sign-in, chats, everything people use | `chat.example.net` |
  | The door | Sign-in's identity door | `door.example.net` |
  | Apps | Each app, `<name>.apps.example.net` | `*.apps.example.net` |

  A public record that points at a tailnet address works only from the
  tailnet. Keep the door outside the apps' wildcard, or an app named
  `door` could never be reached.
- **Optional, stronger isolation:** apps on a second domain of their own
  (such as `*.example-apps.net`). One domain works, with weaker isolation
  between apps and the platform.

Tailscale's own `ts.net` names can't serve Fragment's apps: they have no
wildcard certificates. That is why you need your own domain.

## Sign-in

- **The email domains to trust.** tsidp doesn't say whether an email
  address was verified, so the door trusts the domains you name, such as
  `example.org`. Anyone signed in to your tailnet with an address at those
  domains can sign in.
- **The first operator:** the email address of your Fragment
  administrator. The operator can grant credit, remove people and read
  the operators' page.

## Secrets

Keep these out of chat and email. Share them through a password manager,
and keep an offline copy of the ones marked. The install makes most of
them.

| Secret | Who makes it | Where it lives in the box | Offline copy |
|---|---|---|---|
| The DNS API token | You | `~/fragment-box/secrets/dns-token` | |
| The model key | You, or Finite for Finite Private | `~/fragment-box/secrets/model-key` | |
| The host secret | The stack, at its first start | `~/src/fragment/target/devstack/host-secret` | **Yes.** It seals every person's Vault. Lose it and their secrets are lost |
| OpenBao's state and seal key | The stack | `~/src/fragment/target/devstack/openbao-8802/` | **Yes** |
| The operator key | The stack | `~/src/fragment/target/devstack/operator-key` | **Yes** |
| The door's secrets | The stack | `~/src/fragment/target/devstack/` | |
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
| `transcription` | Voice memos (leave it out, and memos are refused) |

Each model server must offer the OpenAI-compatible API over HTTPS. A
server of your own gets an HTTPS name inside the box
([Step 10](install.md#step-10-models)). Mark a slot `"private": true` when its
provider keeps your data private. Then voice memos are transcribed only by
a private model.

Hosted transcription may write words such as "Thank you." for a silent
memo.

## If Finite helps with the install

Finite's team can do the install with you over a remote session. Before
that session:

- **Tailnet access:** invite Finite's admins to your tailnet, or share
  the two Macs with Finite's tailnet (Tailscale's device sharing). Sharing
  reaches those two Macs and nothing else of yours.
- **SSH:** turn on Remote Login for the `fragment` user, and add the
  public key Finite sends to its `~/.ssh/authorized_keys`.
- **Screen Sharing** on, for the macOS approvals that SSH can't do.
- **A person at the Macs for the first hour.** Some macOS approvals
  ignore clicks made over Screen Sharing.
- Send the secrets above through a password manager's share, never by
  chat or email.

After the install, you decide whether Finite keeps that access.

## Ready to start

You are ready when you have:

- [ ] Studio A (and Studio B), M3 or later, macOS 15 or later, wired, on
      a UPS;
- [ ] decided what Studio B does, FileVault, models and backups;
- [ ] the tailnet set up as above, with both Macs on it;
- [ ] the domain, its DNS API token, and the three names planned;
- [ ] the email domains to trust and the first operator's address;
- [ ] the model key, or your own model servers running;
- [ ] the backups' two places: SSH to Studio B (or another machine),
      and an S3-compatible bucket off site with an access key for it.
