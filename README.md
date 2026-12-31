# Fragment

Fragment is a platform for stateful, multiplayer web apps and the agents
that make and use them. It powers [Finite](https://finite.chat), our
hosted product: agents that work for you on a computer of your own, and
the apps they make, each at its own address on `*.finite.place`. Fragment
is also built to be self-hosted: it runs entirely on your own Cloudflare
account (below). Self-hosting on your own hardware is coming soon.

A fragment is a folder of files in git, an app of named operations over
its own SQLite, channels that pages follow live, and members with roles.
Hosting, permissions, sharing, crons, jobs and channels are built in.
Your **agents** are fragments too, run by a computer of your own (Hermes,
in a container), and act on other fragments as their members. On
Cloudflare, each fragment is a Durable Object that sleeps when idle, with
its app in a Worker of its own
([docs/MODEL.md](docs/MODEL.md)), and each computer is a
Container beside an object of its own ([docs/computers.md](docs/computers.md)).

This repo holds:

- **the cell** (`cell/`): Rust (workers-rs) on Cloudflare Workers, with a
  small JavaScript shim. It answers the control API, serves sites, runs each
  fragment's app in its own loaded worker, and runs jobs as Workflows.
- **the `fragment` CLI** (`cli/`): the whole control surface, built for
  agents. `fragment guide` prints the agent guide.
- **the computer images** (`images/`): the bridge between an agent runtime
  and the fragment API, and our Hermes image.
- **the harness** (`xtask/`, `crates/`): the dev stack, Rust fakes for each
  vendor, and the e2e suite that drives the real cell, CLI, and a browser.

Read [docs/MODEL.md](docs/MODEL.md) for the model,
[docs/api.md](docs/api.md) for the wire contract, and
[docs/cloudflare-v1.md](docs/cloudflare-v1.md) for the decisions that bind.
MIT licensed; see [LICENSE](LICENSE).

## Use Finite

Sign in at https://finite.chat. To build an app with your coding agent
(Claude Code, Codex), tell it:

```
Read https://finite.chat/llms.txt and help me build: …
```

Or install the CLI yourself (macOS or Linux, no sudo; put `~/.local/bin`
on your PATH if it is not), then pair it with you:

```
mkdir -p ~/.local/bin && curl -fsSL https://github.com/finitecomputer/fragment/releases/download/v0.15.26/fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin
fragment login --host https://finite.chat
```

`fragment login --host` saves its host for every later command; with
none ever named, the CLI calls https://finite.chat. `fragment guide` is
the manual; `fragment skill` prints a SKILL.md for your coding agent.
Any deployment's `/llms.txt` names its own URLs.

## Self-host on Cloudflare

Fragment deploys to your own Cloudflare account from one config file kept
outside the repo. [deploy/example.jsonc](deploy/example.jsonc) names every
field and what it needs: a Workers Paid account, two hosts that are each a
zone on it (one zone may be both), a code.storage org for files, and a
WorkOS environment for sign-in; Stripe, models and tool keys are optional.
In your copy, replace the example's `zone` (a branch deployment's) with
`platform_host`, where people sign in, and `fragment_suffix`, under which
each fragment gets its own address. Secrets live in your account's Secrets
Store, set by name ([docs/secrets.md](docs/secrets.md)):

```
cp deploy/example.jsonc ~/fragment.jsonc        # fill it in: platform_host and fragment_suffix, not zone
cargo xtask secret gen fragment-host-secret --config ~/fragment.jsonc
cargo xtask secret set <name> --config ~/fragment.jsonc   # each other secret it names
cargo xtask deploy --config ~/fragment.jsonc
```

`deploy` refuses, before building anything, when a secret the config
names is missing, and says which. A step-by-step guide for a fresh
account is coming; [docs/self-host-cloudflare.md](docs/self-host-cloudflare.md)
is its outline. Finite's own preview and production deploy the same
way, from CI ([AGENTS.md](AGENTS.md)).

To run Fragment on Macs of your own instead, for people on a Tailscale
tailnet, start at [docs/self-host/](docs/self-host/README.md).

## Branch previews

Before opening a PR, use a trusted worktree to deploy your edits to a
dedicated Cloudflare branch. No scenario or template is required.

```sh
cargo xtask preview plan --config ~/dev.jsonc
cargo xtask preview up --config ~/dev.jsonc
cargo xtask preview open
# After editing this worktree, including uncommitted changes
cargo xtask preview sync
cargo xtask preview status
```

Use a private branch config with a dev zone and pinned container images.
Leave out Stripe, migrations and DNS credentials. Set
`CLOUDFLARE_API_TOKEN` for deploys and `CHROME_BIN` to an isolated browser
launcher for `open`. You can also open the printed URL yourself. Add
`--checkout <path>` to target a different trusted worktree of this repo.
Its deployer runs with the dev token.

`plan` reads the config offline. It lists configured connections and
connectors. Once `up` verifies the release, register the reported
`configured.callbacks` URLs with the dev WorkOS environment and each
OAuth provider that needs them. Test sign-in and the connections on
the new host. The release check only verifies Workers and Durable Objects.
`up` and `sync` use incremental dev Wasm by default (older checkouts
predating incremental previews automatically fall back to the release
profile). For benchmarking, run `cargo xtask preview sync --release` or
add `--release` to `up`.
Both commands reuse a verified deployment only when the checkout and
profile match. Omit the flag to switch back to dev. `status` shows the
last verified profile offline. `open` checks the deployed release and
opens the platform home without publishing edits.

Each worktree keeps its own deployment and data. Cloudflare resources
can incur charges until retired. On builds with Calendar, the optional
`cargo xtask scenario up calendar` uses the same deployment. An existing
attached preview stays read-only. Use a separate worktree to deploy
changes while keeping that attachment.

For a multi-person fixture, start a world on the preview. No Calendar
template is required.

```sh
cargo xtask scenario up world --roles owner,lead,dev --exec ./seed
cargo xtask scenario open --role lead --path /apps --capture apps.png
cargo xtask scenario reset --run <id> --exec ./seed
cargo xtask scenario run world --roles lead,dev --exec ./evaluate
```

`up` reuses the active run without repeating the callback. `reset` replaces
its people with the same roles and budget. Pass `--exec` again to seed them.
`run` creates a separate world and cleans it up on exit. Both commands
include `owner` automatically (16 roles total). Only the owner receives
`--max-paid-calls N` (default 0, maximum 200), once per new world.

Give only trusted programs these files. `FRAGMENT_SCENARIO` names the v1
manifest with `people[role].id`, `providers.paid_calls`, `label_prefix` and
`label_room`. Start every fragment label with the prefix and keep the
entire label within that byte count. `FRAGMENT_SCENARIO_PATHS` names the
private `people[role].cli_home` and `storage_state` map, also available via
`scenario paths`. The callback may write public JSON to
`FRAGMENT_SCENARIO_RECEIPT`, for example
`{"landing_path":"/apps","fragments":{},"world":{"fixture":"demo"}}`.
All fields are optional. Keep credentials and personal data out.
`open` defaults to the owner and the landing path (otherwise `/`).
Use `scenario status` to find the run ID and `scenario clean` to retry
interrupted cleanup. Cleanup deletes every fragment owned by the world's fresh
accounts (including ones created while clicking around the UI), while refusing
to touch any other run's `e2e-` fragments.

To inspect retirement, run `cargo xtask preview down --branch <name> --dry-run`
with the name from `status`. Removing `--dry-run` permanently deletes the
owned Cloudflare resources. First retire active scenario runs with
`cargo xtask scenario down --run <id>`, remove test data and disconnect
linked accounts. Remove the host's callback registrations. External
repositories in code.storage survive teardown. Check for repositories
with the `<branch>--` prefix and retire them separately.

## Try it locally

One-time setup:

```
rustup target add wasm32-unknown-unknown
cargo install worker-build --version 0.8.5 --locked
```

No Node or package manager to install: xtask fetches its own pinned Node
and pnpm into `target/tools`, and pnpm links node_modules from the store
every checkout on the machine shares ([docs/pinned-node.md](docs/pinned-node.md),
which also says how to move the pins).

Then:

```
cargo xtask dev            # the cell on :8790 under wrangler dev, the code.storage and WorkOS fakes;
                           # an edit to cell/shell or templates/ is served on reload seconds later
cargo xtask try todo       # in another terminal: todo | inbox | notes
```

To try a real agent locally, run its computers on our Hermes image and
its text on real models (deploy/example.jsonc's, or `--models <config>`'s),
paid by the key in a file of yours:

```
FRAGMENT_DEV_MODEL_KEY_FILE=~/.config/fragment/secrets/openrouter-dev-key cargo xtask dev --real-agent
```

Sign in at http://127.0.0.1:8790/ with any email; your first run makes a
fresh agent. To start from zero again, wipe that person (the command dev
prints) and sign in with the same email.

`try` creates and deploys a fragment from a template under
`target/devstack/try/`, and prints the link to open and a `fragment`
alias pointed at the dev stack. Fragments are served at
`http://<name>.fragment.localhost:8790/`.

## Tests

```
cargo xtask check          # node --check on our JavaScript, host tests, clippy on host and wasm, warnings denied
cargo xtask e2e            # the full suite against a fresh wrangler dev node (--only a,b | --except a,b)
cargo xtask e2e --shard 2/4
                           # one of CI's four shards (crates/e2e/src/lanes/mod.rs, SHARDS)
```

The e2e stages its own copy of the cell, so it runs alongside
`cargo xtask dev`. Its browser sections drive headless Chrome
(`CHROME_BIN` to choose one).

## Layout

```
cell/          the cell: router, registry, fragment supervisor, jobs, files, blobs, deliveries, ledger
cli/           the fragment CLI and GUIDE.md (the agent guide)
crates/proto   wire types and limits
crates/core    the cell's pure logic, host-tested (schemas, cron, globs, the ledger and price book, web push)
crates/nip98   NIP-98 signing and verification
crates/templates  the release's files (templates/, the shell, the agent docs): embedded in the CLI, an index in the cell (their bytes are its Static Assets)
crates/fakes   code.storage, Workers AI (and Finite Private and OpenRouter: its OpenAI-compatible face), WorkOS, and push-service fakes

crates/devstack  runs wrangler dev and the fakes
crates/e2e     the end-to-end suite
templates/     blank, board, calories, doc, inbox, notes, slides, studio, todo; the blessed agent, brain, chat, sessions, skills, telegram
xtask/         build, dev, try, check, e2e, deploy, teardown
deploy/        example.jsonc: a deployment's config (yours lives outside the repo)
docs/          the decisions (cloudflare-v1.md), model, contract, the debt ledger
```
