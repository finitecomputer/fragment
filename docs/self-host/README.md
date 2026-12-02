# Self-hosting Fragment: which guide

Fragment runs the same cell everywhere. Where it runs is the choice:

> "we'll eventually have two guides: self-hosting guide (baremetal),
> self-hosting guide (cloudflare). the baremetal one splits into three
> paths: public internet (not a priority right now), tailnet (priority,
> what this first client will use), and private intranet (higher priority
> than public internet)." (Paul, 2026-12-02)

| You have | Read | State on 2026-12-02 |
|---|---|---|
| Machines of your own (Mac Studios, a Linux server), and your people on a Tailscale tailnet | [bare-metal.md](bare-metal.md), **Path 1: tailnet** | Proven on a two-Mac testbed since 2026-11-16, from a patched dev stack. Not yet a released install: read "Ready before the first client" first |
| Machines of your own on a company network with no Tailscale | [bare-metal.md](bare-metal.md), **Path 2: private intranet** | Designed, not run |
| Machines of your own, reachable from the internet | [bare-metal.md](bare-metal.md), **Path 3: public internet** | An outline. Not recommended (below) |
| Your own Cloudflare account | [cloudflare.md](cloudflare.md) | The same deploy finite.chat uses. Not yet proven from an empty account (FIN-338) |

## How to choose

- **Your data never leaves your machines:** bare metal. Your agents'
  computers are microVMs on your hardware, and your secrets sit in
  OpenBao on your box. Models are the exception unless you run your own
  (bare-metal.md, "Models").
- **You want Cloudflare's reach and none of the hardware:** Cloudflare.
  Fragment runs in your account exactly as it does on finite.chat, with
  every feature, including public sharing.
- **You need outsiders to use your apps:** Cloudflare, or finite.chat.
  A bare-metal box runs only its own people's work:

  > "I don't like the risk of public apps running on their box, so I
  > don't think Cloudflare Tunnel is the move. that would be fine for
  > webhooks but not for apps." (Paul, 2026-11-17)

## The documents

- [bare-metal.md](bare-metal.md): the operator's playbook for your own
  machines. It has a checklist of what to have ready, the install with a
  check after each step, the gotchas we hit, and how we set a box up for
  you over a remote session.
- [cloudflare.md](cloudflare.md): the outline for your own Cloudflare
  account, pointing to the deploy docs.
- [../self-host.md](../self-host.md): the engineering reference behind
  bare metal. It lists each seam where self-hosting swaps an
  implementation, every binding on celld, and what differs from
  Cloudflare. Read it when a step here says "why".
