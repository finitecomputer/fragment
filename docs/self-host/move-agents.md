# Moving your people's agents to your box

If your people have agents on Finite's hosted service, each person can
bring theirs to your box. When an agent is ready, its person signs in to
your box and sees **"<agent>'s upgrade is ready"**. They choose
**Upgrade**, and the agent moves itself into its new home on your box,
with its memories, chats, files and skills. Nobody installs or copies
anything, and there is no pairing code.

You decide which agent is offered, when, and to which email, with one
list. The examples use `chat.example.net` for your box and
`example.org` for your email domain: replace them with your own.

## Who does what

| Who | Does |
|---|---|
| You | Keep the list of agents: whose each one is, the email they sign in to your box with, and when to offer it. Run the box mover. |
| Finite | Stops each old agent, then delivers its files to your machine, scanned. Retires the old copy on its hosted service once you say so. |
| Each person | Signs in to your box and says Yes. |

## Before the first agent

### 1. The list

The list is a CSV file, one row per agent. Finite sends you one with a
row for each of your organisation's agents. You fill in the rest. The
box mover reads it again every minute, so a change you save takes
effect within a minute. Keep its header row as it is. Other columns,
such as sizes and notes, are yours, and the box mover ignores them.
Every row needs as many fields as the header, even blank ones. If a row
is short or long, the box mover changes nothing until it's fixed, so it
never reads an address from the wrong column.

| Column | Says |
|---|---|
| `Agent ID` | The agent's id, as Finite named it. Don't change it. |
| `Agent` | Its name, as its person sees it in the offer. |
| `Current sign-in email` | The email its person signs in to Finite's hosted service with. |
| `Needs a new @example.org address` | `yes` when that email can't sign in to your box (a personal address, say). |
| `New address` (or `New address (IT fills in)`) | The email its person signs in to your box with. Fill it in when the row needs one. When it's blank, the current email is used, unless the row needs a new one. Keep one column of this name. |
| `Bring over` | Optional. Blank or `no`: not yet. `yes`: offer it now. A date, such as `2027-01-15`: offer it from that day. Without this column, a row is offered as soon as it has an address and Finite has delivered its files. |

Rows with the same address are one person's: they're offered all their
agents together.

The address must be the one your sign-in sends to the box: the email
your identity provider holds for that person. If it differs (an alias,
say), the person signs in and sees no offer. Fix the row and the offer
appears within a minute.

Save the file as **CSV UTF-8**. A spreadsheet's other CSV formats can
garble names.

### 2. The box mover

The box mover is a program Finite gives you: `finite-mover`. Run it on
the Mac where Finite delivers the agents' files. That Mac only needs to
reach `https://chat.example.net` over your tailnet. Nothing connects to
it.

Make a folder for it, and its key:

```sh
mkdir -p /Users/Shared/box-mover/locks
cd /Users/Shared/box-mover
openssl rand -hex 32 > mover.key
chmod 600 mover.key
```

The key lets the box mover offer agents and deliver their files to your
box, and nothing else. Keep it on that Mac. If you think someone copied
it, make a new one and replace the npub on your box (step 3).

Write its settings to `/Users/Shared/box-mover/box-mover.json`:

```json
{
  "platform": "https://chat.example.net",
  "key_file": "/Users/Shared/box-mover/mover.key",
  "locks": "/Users/Shared/box-mover/locks",
  "list": "/Users/Shared/box-mover/agents.csv",
  "staged": "/Users/Shared/agent-files"
}
```

- `list`: where you keep the list.
- `staged`: the folder Finite delivers into. Each agent's files arrive
  as `<staged>/<Agent ID>/home.zip`. The scan's report, `scan-list.md`,
  sits beside it.

Print its npub, which your box needs in the next step:

```sh
finite-mover box --config /Users/Shared/box-mover/box-mover.json npub
```

### 3. Turn moves on in your box

In the box, add the npub to `/etc/fragment-box/box.jsonc`:

```jsonc
  "migrations": { "mover": "npub1…" }
```

Check it, and restart Fragment:

```sh
/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc
sudo systemctl restart fragment-box
```

`migrations` can also take `cutoff_ms`, a date after which nobody is
asked any more. Leave it out unless you agree one with Finite. On that
day, every agent not yet moved is copied into your box, and kept for 90
days in case its person says Yes late.

### 4. Start the box mover

```sh
finite-mover box --config /Users/Shared/box-mover/box-mover.json run
```

Keep it running while agents move: in a terminal window that stays
open, or as a LaunchAgent. When it starts, and each time the list
changes, it prints a line for each row, with its `#`, its Agent ID and
its status. It never prints an email. Then a summary:

```
{"row":"1","agent":"wren","status":"offered"}
{"row":"2","agent":"kite","status":"waiting: no address yet"}
{"offered":1,"rows":2,"bound":0,"withdrawn":0,"replay":false}
```

It then prints a line for each agent it delivers to your box. It
delivers several at once, so one person's large agent doesn't hold up
anyone else's.

## For each agent

1. **Finite delivers its files.** Finite stops the old agent and puts
   its files in `<staged>/<Agent ID>/`. From then until it moves, the old
   agent doesn't answer. So agree the timing with its person.
2. **You make its row ready:** an address, and `yes` in `Bring over`
   if you use that column. Within a minute the box mover says
   `offered` for that row.
3. **Its person signs in** to `https://chat.example.net` with that
   address, and sees the upgrade. They choose **Upgrade**, then a new
   agent, or one they made already, to move it into.
4. **The agent moves itself.** The box mover sends its files to your box,
   and the agent imports them. A small agent takes minutes, and a large
   one can take a few hours. Its person can keep using the box meanwhile.

Tell each person:

- Their agent has a new key on your box. Secrets it held on the old
  service don't come with it: a Telegram bot, an OpenRouter key, a Nostr
  key. They connect those again.
- Files the scan held back aren't in it. `scan-list.md` beside its files
  lists them.
- A Brain folder that was open to only some of a team stays out of the
  team's Brain unless its person chooses to include it.
- **Not now** asks them again the next day. **Never** stops asking, and
  they can change their mind on the move page, `https://chat.example.net/move`.

## Where each move is

In the box, as an operator ([operate.md](operate.md#operator-tasks)):

```sh
fragment operator moves
```

It lists each agent's move by its Agent ID:

| State | Means |
|---|---|
| `listed` | Offered, but its person hasn't signed in to your box yet. |
| `open`, `later`, `never` | Its person has the offer: not answered, Not now, or Never. |
| `asked`, `staging`, `importing` | They said Yes, and it is moving. |
| `retiring` | Moved. Its person has it. It waits for your word that the old copy can go. |
| `moved` | Done. |
| `held` | Something went wrong. The line says why. |
| `withdrawn` | No longer offered. |

- A **held** move: fix what its line says (often a file missing beside
  its zip), then `fragment operator retry <Agent ID>`.
- A **moved** agent its person is happy with:
  `fragment operator retire <Agent ID>` closes its move. Then tell
  Finite, who retires the old copy on the hosted service.

## Changing your mind

- **A wrong address:** fix the row. Until its person says Yes, the offer
  moves to the new address within a minute.
- **Not yet:** clear its `Bring over`, or delete its row. The offer is
  withdrawn within a minute, unless its person already said Yes. Put the
  row back and it is offered again.
- **Not at all:** delete its row, then
  `fragment operator withdraw <Agent ID> --why "<why>"`. Its person is
  never asked again.

## What the box mover says

| Status | What to do |
|---|---|
| `offered` | Nothing: its person sees the offer when they sign in. |
| `waiting: no address yet` | Fill in `New address`. |
| `waiting: not marked to bring over` | Put `yes` in `Bring over` when it should be offered. |
| `waiting: bring over from <date>` | Nothing: it's offered on that day. |
| `waiting: its files are not staged yet` | Finite hasn't delivered them yet, or the folder isn't named by its Agent ID. |
| `waiting: its zip holds Brains, and no brains.json beside it yet` | Ask Finite for its `brains.json`. It says which Brain folders were open to only some of a team. Finite writes it for that agent's files: one written for another agent's is refused. |
| `refused: …` | The row can't be used as it is. The line says why: an Agent ID on two rows, say, or an address that isn't an email. |

If the list can't be read, or the staged folder isn't there (a drive
not mounted, say), the box mover changes nothing on your box and says
why. It never withdraws offers because of what it can't see.

## Disk space

While an agent moves, your box holds a copy of its files for 14 days,
in its state directory, so your backups include it. Before you offer
your largest agents, make sure your box has free space for each one
moving at the same time. `fragment operator moves` shows which are.

## When every agent has moved

When no move is `held`, and each is `moved` or `withdrawn`, tell
Finite. Then stop the box mover, remove `migrations` from
`/etc/fragment-box/box.jsonc`, and restart Fragment. Keep the list and
the scan reports for your records.
