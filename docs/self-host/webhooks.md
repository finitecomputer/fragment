# Webhooks and Slack (optional)

Nothing on your box is reachable from the internet. Some outside services
deliver events to an app by calling it: a **webhook**. Slack calls an
agent's Slack app this way, and GitHub, Linear and many others call apps
the same way.

The **public inbox** lets those calls in, and nothing else. It is off
until you turn it on. Turn it on if your people want their agents in
Slack, or want apps that take webhooks.

## What it opens, and what stays closed

- **One public name,** `https://inbox.<tailnet>.ts.net`, through
  [Tailscale Funnel](https://tailscale.com/kb/1223/funnel). A small
  Tailscale node of the box's own, `inbox`, holds it.
- **One kind of request** is answered there: a delivery to an app's
  inbox, `POST https://inbox.<tailnet>.ts.net/api/f/<app>/inbox`.
  Fragment refuses everything else there itself, before it reaches the
  platform: the site, sign-in, the API and every app's pages stay on
  your tailnet.
- **Each delivery is checked** before the app sees it: it must carry the
  app's inbox token, or a signature made with the sender's secret (Slack's
  signing secret, GitHub's webhook secret). A delivery with neither is
  refused.
- **Bounded.** A delivery holds at most 64 KiB. Each sender's address may
  send 10 a second, and 60 at once from rest. Past that, its deliveries
  are refused for a moment, and senders like Slack send them again.
- **What the internet learns:** the name `inbox.<tailnet>.ts.net`, since
  certificates are public record (so is your tailnet's name, once HTTPS
  certificates are on); and whether a delivery was taken. A delivery to
  an app that doesn't exist gets the same answer as one with a wrong
  token.
- **Encryption** ends in your box, on the `inbox` node. Tailscale's relays
  carry the connection encrypted.

What stays as it was:

- People, apps and agents are reached only over your tailnet. An app
  shared "publicly" is shared with your tailnet.
- Apps can't open public pages or routes of their own. The inbox route is
  the only one, and every app already has it.
- Fragment still sends no email and takes no payments. Telegram stays
  off.

## Turn it on

### 1. The tailnet policy

In the Tailscale admin console, Access controls, add a tag for the
`inbox` node, and let that tag alone use Funnel:

```hujson
"tagOwners": {
  "tag:fragment-inbox": ["autogroup:admin"],
},
"nodeAttrs": [
  { "target": ["tag:fragment-inbox"], "attr": ["funnel"] },
],
```

If your policy already has `tagOwners` or `nodeAttrs`, add these entries
to them. Give `tag:fragment-inbox` no grants: no device of yours needs to
reach it, and it needs to reach none. Funnel also needs HTTPS
certificates on, which [prepare.md](prepare.md#tailscale) already asks
for.

### 2. Fragment's side

In the box, add the public inbox to `/etc/fragment-box/box.jsonc`, with
your tailnet's name:

```jsonc
  "public_inbox": { "url": "https://inbox.<tailnet>.ts.net" }
```

Check it, and restart Fragment:

```sh
/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc
sudo systemctl restart fragment-box
journalctl -u fragment-box | grep 'inbox:' | tail -1
```

`check` prints `public inbox at https://inbox.<tailnet>.ts.net`, and the
log's line says Fragment listens for it at
`/var/lib/fragment-box/public-inbox.sock` (inside your `state_dir`).

### 3. The `inbox` node

In the box. Install Tailscale's own build for Linux, checked:

```sh
cd /tmp && T=1.104.7
curl -fLO https://pkgs.tailscale.com/stable/tailscale_${T}_arm64.tgz \
  && echo "d6bed2720310b328b861f943d7b4016c5358a9bad60575eb51e8143b79068484  tailscale_${T}_arm64.tgz" | sha256sum -c \
  && tar -xzf tailscale_${T}_arm64.tgz \
  && sudo install -m 0755 tailscale_${T}_arm64/tailscaled tailscale_${T}_arm64/tailscale /usr/local/bin/
```

Write `/etc/systemd/system/tailscale-inbox.service`:

```ini
[Unit]
Description=Tailscale, for Fragment's public inbox
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/usr/local/bin/tailscaled --tun=userspace-networking --statedir=/var/lib/tailscale-inbox --socket=/run/tailscale/tailscaled.sock --port=0
StateDirectory=tailscale-inbox
RuntimeDirectory=tailscale
# It reaches Fragment through Fragment's socket alone, never a port of
# the box's: the box's own services stay out of its reach
IPAddressDeny=localhost
# the box's name resolver, if it has one on 127.0.0.53
IPAddressAllow=127.0.0.53
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

Start it, and add it to your tailnet as `inbox`, tagged:

```sh
sudo systemctl daemon-reload && sudo systemctl enable --now tailscale-inbox
sudo tailscale up --hostname=inbox --advertise-tags=tag:fragment-inbox
```

`tailscale up` prints a link: open it, and log in as your organisation's
admin. Approve the device if your tailnet needs approval. A tagged
device's key doesn't expire.

Then turn Funnel on, pointed at Fragment's socket:

```sh
sudo tailscale funnel --bg unix:/var/lib/fragment-box/public-inbox.sock
tailscale funnel status
```

**Check,** from a device that is **not** on your tailnet (a phone on
mobile data):

- `https://inbox.<tailnet>.ts.net/` answers `{"error":"not_found"}`;
- `curl -s -X POST -H 'content-type: application/json' -d '{}'
  https://inbox.<tailnet>.ts.net/api/f/nothing--zzzz/inbox` prints
  `{"error":"refused"}`;
- `https://chat.example.net/` doesn't open.

And from a tailnet device, `https://chat.example.net/` still opens.

In the box, `journalctl -u fragment-box | grep 'public inbox'` shows each
delivery Fragment forwarded, and a count of those it refused.

## Slack

With the public inbox on, Slack works: each agent can have its own Slack
app, in your team's Slack. Without it, setting up Slack is refused.

- **A person sets it up** from Settings, Slack, Set up, for one of their
  agents. The page makes the app in Slack from a manifest that already
  names the public inbox as where Slack sends its events. The person
  then pastes the app's signing secret and bot token, and pairs their own
  Slack account. The page says each step.
- **Slack's own rules apply:** a workspace that needs an admin's approval
  for new apps asks one, and Slack's free plan installs at most 10 apps.
- **Who may ask the agent:** anyone in a channel the app was added to,
  and anyone who sends it a direct message, on its owner's credit. Slack's
  servers, and everyone in those channels, read what is said there.

## Turn it off

Any of these closes it; do all three to remove it:

```sh
sudo tailscale funnel reset                 # the name stops answering
sudo systemctl disable --now tailscale-inbox
```

Then remove `public_inbox` from `box.jsonc` and restart Fragment. Slack
apps stop receiving events, and setting up Slack is refused again.
Remove the `inbox` device in the admin console if you won't turn it on
again.

## If Studio B takes over

The `inbox` node's state isn't in Fragment's backups. On Studio B, after
the restore: remove the old `inbox` device in the admin console first, so
the name stays `inbox`, then do steps 2 and 3 again. Slack apps and other
senders keep the same address.
