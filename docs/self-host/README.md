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

## What a self-hosted Fragment doesn't do

Tell your people before they start. On a box of your own:

- **No outsiders.** An app shared "publicly" is shared with your tailnet.
  People outside it can't open it.
- **Connections only where you set up an app.** People can connect only
  the providers you configured ([connections.md](connections.md)). A
  Slack connection, which lets agents read Slack, needs no public inbox. A
  person can still add their own OpenRouter key.
- **No email.** Fragment sends no mail, so an invite by email to someone
  new is refused. People join by signing in over the tailnet.
- **No Telegram.** Slack only with the public inbox ([webhooks.md](webhooks.md)).
- **No inbound webhooks unless you turn on the public inbox
  ([webhooks.md](webhooks.md)), and no payments.** Nothing is bought
  inside Fragment.
- **No AI images or video, no drawn app icons, and no link preview
  cards.**
- **Voice memos** transcribe only if you name a transcription model
  ([prepare.md](prepare.md#models)).

## How it fits together

```
Mac Studio A: serves Fragment                Mac Studio B: the spare
macOS                                        macOS
├─ Tailscale (tailscaled, at boot)           ├─ Tailscale
├─ pf: tailnet :443 → :8791, nothing else    ├─ model servers, if you run your own
└─ a Linux VM, "box" (Lima, Debian 13)       ├─ the backups' first copy
   ├─ nginx: TLS for your names              └─ a stopped copy of A's install
   ├─ the stack (one systemd service)
   │  ├─ celld: Fragment's runtime and all its data
   │  ├─ the identity door            :8804, VM only
   │  └─ OpenBao (secrets)            :8802, VM only
   ├─ macrofiche: every app's source, :8792, VM only
   ├─ the sandcastle engine: one microVM per agent's computer
   └─ tsidp: sign-in, as its own tailnet device "idp"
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
  sandcastle engine.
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
