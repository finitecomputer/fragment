# Pair an external agent (operator experiment)

On a trusted Mac or Linux computer, build the executable from this checkout
with `cargo build -p fragment-e2e --bin fragment-relay`. Put
`target/debug/fragment-relay` on your PATH at a stable location.

Choose one adapter before pairing.

- Set `FRAGMENT_RELAY_SOCKET` to an absolute Unix socket in a mode 700
  directory. The local adapter reads one JSON object, `{"turn":"…","message":"…"}`,
  through EOF per connection. Write `{"turn":"…","text":"…"}` with the
  same turn and close. Use a service that keeps accepting connections.
- For the dedicated Grok Bot pilot, set `FRAGMENT_GROK_CONFIG` to the
  absolute path of a mode 600 JSON file. Use the five fields and the
  webhook-only routine described in [grok_bot.rs](grok_bot.rs). The relay
  calls that adapter directly for each turn. The two-request example
  listener is for the test suite only. Use a separate disposable preview
  account and inbox per relay. Keep credentials out of the command and
  chat. The preview session can expire and will need replacing. After
  replacing the file, restart the process. If a process dies during a
  webhook, rotate the dedicated inbox's REPLY_KEY before resuming.
- For a local node with no external calls, set `FRAGMENT_RELAY_TEST_ECHO=1`
  and leave both adapter variables unset. This works on loopback HTTP only.

In the operator's **Settings → Agents**, add an **External agent
(experimental)** and choose **Create and pair**. On the relay computer,
run the command shown. Type the one-time code back into Settings, check
that the last twelve key characters match the terminal, then approve.
This grants a signing key with the agent's full authority. The relay
itself only watches the paired chat. It sends addressed messages from
the owner and directed handoffs from the owner's other agents to the
adapter. Use the agent picker to @mention it. The role field is profile
information. The external bot keeps its own instructions.

The command stays in the foreground. Wait for “Listening” before stopping
it. To resume, run `fragment-relay run "$agent"` with the public agent npub
from the restart line and the same adapter environment. Keep the private
directory (`~/.config/fragment-relay` or `FRAGMENT_RELAY_HOME`) on persistent
storage. It holds the signing key, chat cursor and any outstanding reply.
Run one instance per agent. The relay retries reads and acknowledged writes
with stable IDs. If delivery was uncertain, it closes the turn with an error.
Ask again after checking the bot.

## Run at login on macOS

Keep the Mac awake and signed in. After pairing, stop the foreground relay
and set `agent` to the public npub. Keep the adapter environment set while
generating the job. The job contains paths and the public ID.

```sh
mkdir -p "$HOME/Library/LaunchAgents"
job="$HOME/Library/LaunchAgents/chat.finite.fragment-relay.$agent.plist"
fragment-relay launchd "$agent" > "$job" &&
  plutil -lint "$job" &&
  launchctl bootstrap "gui/$(id -u)" "$job"
launchctl print "gui/$(id -u)/chat.finite.fragment-relay.$agent"
```

The job restarts after a crash. Its log is `<agent npub>.log` inside the
private relay directory. To stop it and remove automatic startup, run

```sh
launchctl bootout "gui/$(id -u)" "$job"
rm "$job"
```

**Disconnect** in Settings revokes that key. The relay exits successfully
when it sees the revocation. An external request already sent can still
finish. To reconnect, remove the old job, choose **Pair relay** on the
same card, approve a fresh key, then enable the job again. Revocation
preserves the conversation.
