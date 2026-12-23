# Fragment on your own Macs

These guides are for the person who installs and runs Fragment for an
organisation: on one or two Apple silicon Mac Studios, for people who
reach it over the organisation's Tailscale tailnet.

Fragment is where your people work with AI agents. Each person makes
agents and chats with them. An agent can build and publish small web
apps, called fragments, which the person can share with colleagues by a
link.

Read the guides in this order:

1. [prepare.md](prepare.md): what to have ready, and the decisions you
   make before you start.
2. [install.md](install.md): the install, step by step, with a check
   after each step.
3. [operate.md](operate.md): starting and stopping, restarts after a
   reboot, the daily health check, backups, restore, upgrades and
   operator tasks.
4. [troubleshoot.md](troubleshoot.md): what you see when something is
   wrong, why, and what to do.
5. [webhooks.md](webhooks.md), if you want it: the public inbox, which
   lets outside services such as Slack deliver events to your apps.
6. [connections.md](connections.md): letting people connect Google,
   Salesforce and Slack, with apps you create in your own accounts.
   Optional, and any time after the install.
7. [move-agents.md](move-agents.md), if your people have agents on
   Finite's hosted service: each brings theirs to your box with one Yes,
   when your list says it's ready.

Each release of Fragment for your Macs is on
[github.com/finitecomputer/fragment-in-a-box/releases](https://github.com/finitecomputer/fragment-in-a-box/releases).
To be emailed each new one, choose **Watch → Custom → Releases** there.

## What you get

- **Fragment on your own hardware.** Your people's chats, agents, apps
  and secrets are stored on your Mac, not in anyone's cloud.
- **Reached only over your tailnet.** People open
  `https://chat.<your domain>` from any device signed in to your tailnet.
  Nothing is reachable from the internet.
- **Sign-in with your tailnet identity.** People sign in as the person
  their device is signed in to Tailscale as. There are no separate
  passwords.
- **An agent's own computer.** Each agent gets a small Linux machine, a
  microVM on your Mac, where it keeps its files and runs its tools.
- **Your choice of models.** Hosted models with a key you hold, or models
  you run yourself, or a mix.
- **Connections to Google, Salesforce and Slack**, through apps you
  create in your own accounts ([connections.md](connections.md)). Fragment
  keeps and renews each person's tokens on your Mac; no other service is
  involved.

What leaves your machines is what your agents send out in their work:
calls to a hosted model, if you choose one, and the web pages and public
services agents and apps use. [prepare.md](prepare.md#outbound-internet)
lists what the box itself needs to reach.

## What works differently on your own Macs

Tell your people before they start. Each line says what your box does
today, and what to do instead or what's coming.

- **Apps for people outside your organisation.** An app shared
  "publicly" is open to everyone on your tailnet, and to no one outside
  it. To show an app to outsiders, a person can copy it to Finite's
  hosted service with their own account there
  ([operate.md](operate.md#a-public-copy-of-an-app)). That copy, and
  whatever it stores, lives on Finite's service, not your box. A way to
  publish an app from your box to Finite's hosted service in one step is
  planned.
- **Email.** Your box sends no email. When someone shares an app or a
  chat with a colleague by email, the invite waits for them in Fragment,
  so tell them: they see it when they sign in. Tell us if you need
  Fragment to send mail through your own mail server.
- **Connections** work for the providers you set up
  ([connections.md](connections.md)): Google, Salesforce and Slack. Tell
  us if you need another, such as Linear. For a service that takes an API
  key, a person can keep the key in their Vault, for the agents and the
  service's address they choose. Their agents use it without seeing it.
- **Slack, Telegram, and webhooks from outside services.** Nothing
  outside your tailnet can reach your box until you turn on the public
  inbox ([webhooks.md](webhooks.md)), which takes signed webhooks to your
  apps and nothing else. Agents in Slack work through it. Telegram is
  coming, through the same inbox. You choose which chat apps people may
  use with their agents ([operate.md](operate.md#messengers)).
- **Built-in AI images, video, drawn icons and decisions.** These use
  models that only Finite's hosted service runs. On your box, the
  built-in steps that make images and video, and the built-in decisions
  (quick yes-or-no and multiple-choice answers about text or pictures),
  don't run. App icons aren't drawn: upload one as a 256 × 256 PNG of at
  most 256 KB. An agent or an app can still make images with a service
  you choose, using an API key kept in a Vault. Tell us if you need these
  on your box.
- **Preview pictures.** Apps have no preview picture of their page.
  Tell us if you need them.

There are no payments on your box: each new person starts with a seat,
operators manage plans and credit ([operate.md](operate.md#operator-tasks)),
and a hosted model provider bills you directly. Voice memos are
transcribed by the transcription model you name
([prepare.md](prepare.md#models)); with none, they get placeholder text.

## How it fits together

```
Mac Studio A: serves Fragment                Mac Studio B: more agents' computers
macOS                                        macOS
├─ Tailscale (tailscaled, at boot)           ├─ Tailscale
├─ pf: tailnet :443 → :8791,                 ├─ pf: tailnet :7300 → :7300, nothing else
│      tailnet :7301 → :7301, nothing else   ├─ a Linux VM, "computers"
└─ a Linux VM, "box" (Lima, Debian 13)       │  ├─ the sandcastle engine
   ├─ nginx: TLS for your names              │  └─ its node: offers the engine
   ├─ the stack (one systemd service)        │     to Studio A's placer, :7300
   │  ├─ celld: Fragment's runtime and all its data
   │  ├─ the identity door            :8804, VM only
   │  └─ OpenBao (secrets)            :8802, VM only
   ├─ macrofiche: every app's source, :8792, VM only
   ├─ the placer: starts each agent's computer on the Mac with room
   ├─ the sandcastle engine: one microVM per agent's computer
   └─ tsidp: sign-in, as its own tailnet device "idp"
                                             and, if you choose:
                                             ├─ model servers, if you run your own
                                             ├─ the backups' first copy
                                             └─ a stopped copy of A's install
```

Words these guides use:

- **The box:** the Linux VM on Studio A that runs everything Fragment
  needs.
- **The stack:** Fragment's services in the box, run as one systemd
  service, `fragment-box`.
- **celld:** the runtime that runs Fragment in the box and stores its
  data.
- **macrofiche:** the code store. It keeps every app's source and
  history as git, in the box, as a service of its own.
- **A computer:** an agent's own Linux machine, a microVM started by the
  sandcastle engine, on Studio A or a Mac you added.
- **The placer:** chooses the Mac each computer starts on, and keeps the
  record of where each one runs.
- **The door:** the identity door. It signs people in through tsidp,
  Tailscale's OpenID Connect provider.
- **The platform:** the site people use, at `https://chat.<your domain>`.
  Each app is a fragment at `https://<name>.apps.<your domain>`.
- **An operator:** a Fragment administrator, named at install. An
  operator can see everyone who has signed in and remove a person and
  their data ([operate.md](operate.md#operator-tasks)).

## Getting help

For anything these guides don't cover, contact Finite through the
support channel agreed for your installation. Include the output of the
[daily health check](operate.md#the-daily-health-check) and the last 100
lines of `journalctl -u fragment-box`.
