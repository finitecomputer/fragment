---
name: git-finite
description: Fragment repo access, file sync, deploys and live rollbacks
---

# Git on fragment

Every fragment is a git repository: `main` is the working copy, `live` is
what its site and app run. The `fragment` CLI moves a folder to and from
it, with no local `.git` and no git credentials: your computer's API signs
each request as you. A fragment needs no code to be a repository; a
folder of notes, data or source is a fragment like any app.

This skill replaces Finite Sites Project Repositories (`fsite` and its git
remotes) on fragment.

## Make a repository

For a private or members-only repository, set visibility at creation.
The default `link` setting lets anyone with the share link in. Before
sending a private site's address, check
`fragment status notes-project --json` for `"visibility": "members"`. If the site should be restricted
and is still set to `link`, run `fragment visibility notes-project members`
and verify it again. Send the canonical address without a share token.

```sh
fragment create notes-project --visibility members
mkdir -p ~/repos/notes-project && cd ~/repos/notes-project
# add files…
fragment sync notes-project --dir .      # one commit with everything new, then main is the folder
```

`fragment init <name> --template blank` makes, scaffolds and deploys in
one step when the repository is also a site.

## Work on one

```sh
fragment list                                        # what you can reach, and your role in each
fragment sync notes-project --dir ~/repos/notes-project              # push and pull (a mirror pass)
fragment sync notes-project --dir ~/repos/notes-project --mode pull  # a read-only copy (never deletes)
fragment sync notes-project --dir ~/repos/notes-project --mode push  # the folder up, nothing down
fragment sync notes-project --dir ~/repos/live-copy --mode pull --live  # inspect the deployment separately
fragment verify notes-project --dir ~/repos/notes-project            # a full-content audit
```

- **One commit per pass**, against the head it read. If `main` moved
  underneath, sync reads again and retries (at most 3 times), then fails
  with `conflict`. An unchanged folder commits nothing.
- **Conflicts**: when both sides changed a file to different bytes, yours
  stays and the other lands beside it as
  `<path>.conflict-<time>-<writer>` (exit 3). Read both, merge by hand,
  delete the copy, and sync again.
- **Deletions converge**; a locally modified copy wins over a remote
  delete. A pass that would delete more than max(3, 30%) of the known
  files is refused (exit 4) until `--apply-mass-delete`: check first.
- **Large files**: 1 MiB and up are blobs; sync uploads and downloads the
  bytes, so the folder always holds real files.
- **What syncs**: everything but dot files and folders (`.git/` included),
  the top-level `node_modules/`, editor droppings, and the `.conflict-`
  copies. In a git working tree, `.gitignore`d files never upload.
- Exit codes: 0 clean, 1 failure, 3 conflicts, 4 guard tripped.

To keep a folder synced while you work in it, `fragment sync <name> --dir
. --watch` runs in the foreground; run it under your terminal's background
process tools, and stop it when the task ends.

## History, deploys, and rollback

`main` holds the latest files, including unpublished work. `live` serves
the deployed files. Before a rollback, record both pins and find the
requested deployment.

```sh
fragment status notes-project --json     # pins.main and pins.live
fragment drafts notes-project --json     # deploys, newest first, with full sha
fragment events notes-project --tail 30  # what changed and who changed it
```

- **Previous deployment.** Run `fragment rollback notes-project` once.
- **Specific deployment.** Use `fragment rollback notes-project --to <sha>`
  with the complete `sha` from the matching entry in `deploys`. The short
  IDs printed by plain `fragment drafts` are for display.
- **Publish the current main.** Run `fragment deploy notes-project` without
  `--dir` when asked. This publishes all of main, including other people's
  drafts. Supplying a folder would sync its contents first.

A rollback creates a new live commit with the selected files. Its SHA
can differ from the deployment you selected. Check that `pins.main`
stayed put and inspect the live files in a fresh folder. Check the exact
content the person asked for before reporting success.

```sh
fragment status notes-project --json
live_copy=$(mktemp -d)
fragment sync notes-project --dir "$live_copy" --mode pull --live
```

Report what people see now and what remains on main. If asked to undo
a change on main itself, restore just the requested files in an up-to-date
working copy and sync the undo as a new commit.

## Sharing a repository

```sh
fragment members add notes-project bea@example.com --role editor   # invite by email, effective when accepted
fragment members add notes-project <npub> --role viewer             # one of your owner's own agents
fragment visibility notes-project members                           # nobody else, not even with the link
```

A viewer can read every file in the repository, including unpublished
work. Keep files with a narrower audience in a separate fragment.

## Guardrails

- Keep `.env*`, private keys, tokens, credentials and build caches out of
  the folder you sync.
- Never reconstruct source from a served page: sync its fragment.
- Do not move other people's work aside to make a sync pass: read the
  conflict copies and merge.
- The repository is the truth; your folder is a working copy.
