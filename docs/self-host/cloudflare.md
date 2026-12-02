# Self-hosting Fragment on your own Cloudflare account (outline)

Fragment on Cloudflare is the same cell, the same deploy and the same
features finite.chat runs, in an account you own. Finite's own preview
and production deploy this way, from CI. This page is an outline: it
points to the docs that hold each step, and says what is unproven.

**Unproven:** nobody has yet brought a new deployment up in an empty
Cloudflare account from the docs alone (FIN-338). Treat the first one as
a rehearsal, and expect a hand step the docs don't name yet.

## What you need

| | Why | Where it is described |
|---|---|---|
| A Workers Paid account | Durable Objects, Containers, Workflows, Queues, R2 | [../cloudflare-v1.md](../cloudflare-v1.md) |
| Two hosts, each a zone on the account (one zone may be both) | The platform at `platform_host`; each fragment at `<name>.<fragment_suffix>`. One zone works, at weaker isolation (decision 5) | [../../deploy/example.jsonc](../../deploy/example.jsonc) |
| A WorkOS environment | Sign-in; connections through its Pipes | [../secrets.md](../secrets.md) |
| A code.storage org and its key | Fragments' files | [../../deploy/example.jsonc](../../deploy/example.jsonc) |
| Models | Every slot of `models`: OpenRouter, Finite Private, Tinfoil, Workers AI, or your own OpenAI-compatible server | [../self-host.md](../self-host.md), "Use your own models" |
| Optional: Stripe, tool keys | Selling seats and credit; agents' paid tools | [../billing.md](../billing.md), [../../deploy/example.jsonc](../../deploy/example.jsonc) |
| A machine with this repository's toolchain | `cargo xtask` builds and deploys | [../../AGENTS.md](../../AGENTS.md), Commands |

## The steps

The commands are in the top-level [README](../../README.md), "Self-host on
Cloudflare":

1. Copy `deploy/example.jsonc` outside the repository and fill it in:
   `platform_host` and `fragment_suffix`, not `zone`.
2. Make the host secret: `cargo xtask secret gen fragment-host-secret
   --config <file>`.
3. Set every other secret the config names: `cargo xtask secret set
   <name> --config <file>`. Values go into the account's Secrets Store
   and nowhere else ([../secrets.md](../secrets.md)).
4. With Stripe: `cargo xtask stripe check|setup`
   ([../billing.md](../billing.md)).
5. Deploy: `cargo xtask deploy --config <file>`. It refuses, before
   building anything, when a secret the config names is missing.
6. Update: `git pull`, then the same deploy.

## What differs from bare metal

- **Every feature works,** public sharing included: Cloudflare serves
  outsiders, not your hardware. This is the path for an org whose apps
  outsiders must reach ([README.md](README.md)).
- **Connections work,** through your own WorkOS Pipes. Bare metal has
  none until FIN-883 lands.
- **Your data is in your Cloudflare account,** not on your machines:
  Durable Objects, R2 and the Secrets Store are Cloudflare's. Model calls
  go where your `models` block says.
- **The images:** computers run the Hermes image at the digest your
  config pins ([../computers.md](../computers.md), "Preview and
  production").

## Still to write

- A step-by-step guide for a fresh account, proven from an empty one
  (FIN-338), with a check after each step as bare-metal.md has.
- A restore drill into an empty account (FIN-339).
