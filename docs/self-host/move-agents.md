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
box mover reads it again every 10 seconds, so a change you save takes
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

The box mover is part of your box's release: `fragment-box`, built for
the Mac, which Finite gives you with each release of your box. Run it on
the Mac where Finite delivers the agents' files. That Mac only needs to
reach `https://chat.example.net` over your tailnet. Nothing connects to
it.

Make a folder for it, and write its settings to
`/Users/Shared/box-mover/box-mover.json`:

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

Make its key. It prints the key's npub, which your box needs in the next
step:

```sh
fragment-box mover key --config /Users/Shared/box-mover/box-mover.json
```

The key lets the box mover offer agents and deliver their files to your
box, and nothing else. Only its owner can read its file. Keep it on that
Mac. If you think someone copied it, delete it, make a new one the same
way, and replace the npub on your box (step 3).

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

Check it first. It reads its settings, the list and the delivered files,
and asks your box whether it knows the key. It changes nothing:

```sh
fragment-box mover check --config /Users/Shared/box-mover/box-mover.json
```

Then run it:

```sh
fragment-box mover run --config /Users/Shared/box-mover/box-mover.json
```

Keep it running while agents move: in a terminal window that stays
open, or as a LaunchAgent. When it starts, and each time a row's status
changes, it prints a line for each row, with its `#`, its Agent ID and
its status. It never prints an email. Then a summary:

```
row 1 (wren): offered: its person has the offer.
row 2 (kite): waiting: no address yet
1 of 2 rows offered; 0 newly open, 0 withdrawn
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
- Their agent's Brains come with it as their own, shared with no one,
  and they share them out. If a teammate who moved first has shared a
  team's Brain with them, their agent brings its copy into that one
  instead, keeps both sides of any page changed on both, and tells them
  which folders it changed.
- Whoever they share a Brain with sees all of its folders, including
  ones only some of the team could read on the old service. They check
  its folders before they share it. The box can't tell whether a folder
  was narrowed on the old service since a team's Brain came over: if
  one their agent changed shouldn't be there, they tell their agent,
  and it takes that folder out.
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

The list decides whom each agent goes to. Change a row, and within a
minute your box follows it, as long as none of that agent is in anyone's
new agent yet:

- **A wrong address, or a new one:** fix the row. The offer moves to the
  new address. That goes for an offer not answered yet, and for a Yes
  whose files haven't started arriving in its person's new agent: the
  person who said Yes no longer sees it, and the new address's person is
  asked.
- **Not yet:** clear its `Bring over`, or delete its row. The offer is
  withdrawn within a minute, unless its person already said Yes. Put the
  row back and it is offered again.
- **Not at all:** delete its row, then
  `fragment operator withdraw <Agent ID> --why "<why>"`. Its person is
  never asked again.
- **After the cutoff:** an agent no one said Yes to is kept on your box
  for 90 days. Change its row's address and it goes to that person, who
  can still say Yes.

Once an agent's files have started arriving in its person's new agent,
your box keeps it with the person who said Yes, even if you change the
row, and even if its move is tried again: moving it then would leave
part of an agent with each person. The box mover says so on its row
(`kept: …`), and what you can do:

- If the new address is the same person's (their email changed), do
  nothing. Once they sign in with it, the row says `moving` again.
- If it should go to someone else: `fragment operator restart-old
  <Agent ID>`, when its row names that command. Within a minute the
  row's address is offered it from the start, from the files Finite
  delivered. What already arrived stays with the person who said Yes.
- If its row says the box can't offer it to this row's address (an
  agent the cutoff archived, or one whose retirement began), its old
  agent is gone: it stays with the person who said Yes, and what it
  holds reaches anyone else only through them.
- If it has finished moving (`moved`), it is the person's who said Yes.
  Put their address back on the row, or delete the row.

Your identity provider decides who holds an email. If you give an
address to someone new while an agent is moving under it, the agent
stays with the person who said Yes, and its row says `kept`. Every other
offer under that address goes to its new holder, who is asked afresh.

## What the box mover says

| Status | What to do |
|---|---|
| `offered: its person has the offer.` | Nothing. `Not now` and `Never` are said too. |
| `offered: no one has signed in to the box with this address yet. …` | Nothing, if its person hasn't signed in yet. If they have, your sign-in knows them by another email: put that one in `New address`. |
| `moving: …` | Nothing. Its person said Yes, and it is on its way. |
| `moved: once its person is happy with it, …` | When they are, `fragment operator retire <Agent ID>`, then tell Finite. |
| `kept: …` | The row names someone other than the person who said Yes. See "Changing your mind". |
| `held: <reason>. …` | Fix what it says (often a file missing beside its zip), then `fragment operator retry <Agent ID>`. |
| `archived at the cutoff: …` | Nothing, unless its person can't see it. Then check its row's address. |
| `withdrawn by an operator: …` | `fragment operator include <Agent ID>` offers it again. |
| `waiting: no address yet` | Fill in `New address`. |
| `waiting: not marked to bring over` | Put `yes` in `Bring over` when it should be offered. |
| `waiting: bring over from <date>` | Nothing: it's offered on that day. |
| `waiting: its files are not staged yet` | Finite hasn't delivered them yet, or the folder isn't named by its Agent ID. |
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
