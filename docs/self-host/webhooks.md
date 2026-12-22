# Webhooks and Slack (optional)

Nothing on your box is reachable from the internet. Some outside services
deliver events to an app by calling it: a **webhook**. Slack calls an
agent's Slack app this way, and GitHub, Linear and many others call apps
the same way.

The **public inbox** lets those calls in, and nothing else. It is off
until you turn it on. Turn it on if your people want their agents in
Slack, or want apps that take webhooks.

These steps use `<tailnet>` as [install.md](install.md#before-you-begin)
does: your tailnet's DNS name, such as `tail1234.ts.net`.

## What it opens, and what stays closed

- **One public name,** `https://inbox.<tailnet>`, through
  [Tailscale Funnel](https://tailscale.com/kb/1223/funnel). A small
  Tailscale node of the box's own, `inbox`, holds it.
- **One kind of request** is answered there: a delivery to an app's
  inbox, `POST https://inbox.<tailnet>/api/f/<app>/inbox`. Fragment
  refuses everything else there itself, before it reaches the platform:
  the site, sign-in, the API and every app's pages stay on your tailnet.
- **Each delivery is checked** before the app sees it, the way the app
  says: it carries the app's inbox token, or a signature made with the
  sender's secret (Slack's signing secret, GitHub's webhook secret). A
  delivery without what its app asks for is refused.
- **Bounded.** A delivery holds at most 64 KiB. Each sender's address may
  send 10 a second, in bursts of up to 60, with at most 8 open at once.
  Past that, its deliveries are refused for a moment, and senders like
  Slack send them again.
- **What the internet learns:** the name `inbox.<tailnet>`, since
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
  off ([operate.md](operate.md#messengers)).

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
to them. Then check the rest of the policy:

- **No grant reaches the tag.** No device of yours needs to reach the
  `inbox` node, and it needs to reach none. A rule for every device
  (`"*"`), such as a new tailnet's allow-all, covers it too: remove it, as
  [prepare.md](prepare.md#tailscale) already asks.
- **Funnel for this tag alone.** If another `nodeAttrs` entry gives
  `funnel` to other devices, narrow it, unless you meant it.

Funnel also needs HTTPS certificates on, which prepare.md already asks
for.

### 2. The `inbox` node

In the box. Install Tailscale's own build for Linux, checked, from a
folder of your own:

```sh
T=1.104.7 D="$(mktemp -d)" && cd "$D" \
  && curl -fLO https://pkgs.tailscale.com/stable/tailscale_${T}_arm64.tgz \
  && echo "d6bed2720310b328b861f943d7b4016c5358a9bad60575eb51e8143b79068484  tailscale_${T}_arm64.tgz" | sha256sum -c \
  && tar -xzf tailscale_${T}_arm64.tgz \
  && sudo install -m 0755 tailscale_${T}_arm64/tailscaled tailscale_${T}_arm64/tailscale /usr/local/bin/ \
  && cd / && rm -rf "$D"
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
# It reaches Fragment through Fragment's socket alone: none of the box's
# own addresses, on any port
IPAddressDeny=localhost link-local 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 fc00::/7
# but the box's name resolver, on 127.0.0.53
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
tailscale status --json | jq -r .Self.DNSName
```

`tailscale up` prints a link: open it, and log in as your organisation's
admin. Approve the device if your tailnet needs approval. A tagged
device's key doesn't expire.

**Note its name,** which the last command prints with a final dot, such
as `inbox.tail1234.ts.net.`. If another device already had the name
`inbox`, Tailscale names this one `inbox-1`: rename it in the admin
console, or use the name it prints in every step below.

### 3. Fragment's side

In the box, add the public inbox to `/etc/fragment-box/box.jsonc`, with
the node's name:

```jsonc
  "public_inbox": { "url": "https://inbox.<tailnet>" }
```

Check it, and restart Fragment:

```sh
/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc
sudo systemctl restart fragment-box
sudo journalctl -u fragment-box --since -2min -f | grep --line-buffered 'inbox:'
```

`check` prints `public inbox at https://inbox.<tailnet>`. Once Fragment is
ready, the log prints `inbox:     public at https://inbox.<tailnet>: POST
/api/f/<name>/inbox alone, through /var/lib/fragment-box/public-inbox.sock`
(Ctrl-C to stop following). Note that socket's path: it is in your
`state_dir`. If the line says `did not start` instead, the line above it
says why.

### 4. Funnel

Point Funnel at that socket:

```sh
sudo tailscale funnel --bg unix:/var/lib/fragment-box/public-inbox.sock
tailscale funnel status
```

**Check,** from a device that is **not** on your tailnet (a phone on
mobile data):

- `https://inbox.<tailnet>/` answers `{"error":"not_found"}`;
- `curl -s -X POST -H 'content-type: application/json' -d '{}'
  https://inbox.<tailnet>/api/f/nothing--zzzz/inbox` prints
  `{"error":"refused"}`;
- `https://chat.example.net/` doesn't open.

And from a tailnet device, `https://chat.example.net/` still opens.

In the box, `sudo journalctl -u fragment-box | grep 'public inbox'` shows
each delivery Fragment forwarded, and a count of those it refused.

## Slack

With the public inbox on, Slack works: each agent can have its own Slack
app, in your team's Slack. Without it, Settings doesn't offer Slack. To
turn Slack off with the inbox on, leave it out of `messengers`
([operate.md](operate.md#messengers)).

- **A person sets it up** from Settings, Slack, Set up, for one of their
  agents. The page makes the app in Slack from a manifest that already
  names the public inbox as where Slack sends its events. The person
  then pastes the app's signing secret and bot token, presses Connect,
  and pairs their own Slack account. The page says each step.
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

Then remove `public_inbox` from `box.jsonc`, and `slack` from
`messengers` if it names it, and restart Fragment. Slack apps stop
receiving events, and Settings no longer offers Slack: a chat set up
before is kept, Off on this platform ([operate.md](operate.md#messengers)).
Remove the `inbox` device in the admin console if you won't turn it on
again.

## If Studio B takes over

The `inbox` node's state isn't in Fragment's backups. On Studio B, after
the restore: remove the old `inbox` device in the admin console first,
then do steps 2 to 4 again. Check that the new node's name is the old
one (step 2 prints it): only then do Slack apps and other senders keep
their address. If it isn't, rename it in the admin console.
