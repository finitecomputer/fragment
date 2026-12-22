---
name: disk-space-finite
description: "Use before fragment offload or --back. Resume interrupted moves, restore files from notes, check disk usage or free space. Keep newer files at the exact local paths requested and report total bytes."
---

# Room on your disk

Your computer's disk holds 20 GB for everything under `/data`: your work,
your home and their tools. A full disk stops your computer saving your
work, so keep room on it.

For a command example or dry run, show the exact commands and stop.
Use the path and destination the person supplied. Leave their files alone.

For a specific move or restore, go straight to Storage. Work only on
the paths requested. Leave unrelated folders and caches alone.

## Check

```
du -sxh /data
du -sxh --apparent-size /data
du -xh --max-depth=3 /data/work 2>/dev/null | sort -h | tail -20
```

`du` counts your files at their full size, which is what your computer
needs room for when it starts again from its save: go by the larger of
the first two (a file with holes in it, or many small ones, counts more
than it seems). `df -h /` shows less used, since the disk compresses
them: don't go by it.

Your files may take about 16 GB in all. Past about 13 GB, make room
before anything big: you are told then, with the room left, and so is
your owner, who may ask you to.

## Make room, in this order

1. **Delete what tools make again.** Caches and dependencies:
   `pip cache purge`, `uv cache clean`, `npm cache clean --force`, and a
   project's `node_modules/`, `.venv/` or build folder you can build
   again. Nothing is lost.
2. **Move big files you aren't using to storage**: downloads, datasets,
   videos, archives, finished outputs. They stay your owner's and come
   back byte for byte.
3. **Ask your owner** before deleting anything else of theirs.

Never move or delete:

- anything under `/data/hermes`: your memory, skills, sessions and
  settings, which you need to run (`fragment offload` refuses them);
- a browser profile, keys, `.env` or other credential files;
- a file a running program is still writing.

## Storage

Use the existing members-only fragment the owner names. In “move it to
my storage fragment archive”, the word `archive` is the label, even
without quotes. Copy that exact label or full name after `--into`.
Check the command against the request before replying. A placeholder
would send the owner looking for a name they already gave you.

The CLI resolves a unique label. If it is ambiguous, use `fragment list`
and confirm the full name before moving anything.

For a file or directory, keep the absolute path. Later, append
`.offloaded.md` to that same path to restore it once there is room.

```sh
fragment offload /data/work/downloads/talk.mp4 --into archive
# Later, to restore the file
fragment offload --back /data/work/downloads/talk.mp4.offloaded.md
```

If the agent has no storage yet, create one members-only fragment named
for the agent (for example, `fragment create finch-storage --visibility members`).
After the first move, deploy it once with `fragment deploy finch-storage`
so the owner can see its contents.

`offload` reads each stored file back and verifies it before writing
the note and removing the local file. Quote paths that contain spaces.
Add `--json` to either command for exact byte counts.

### Resume an interrupted move

If the note and original are both present, rerun the same offload with
the original path and destination. The CLI checks the stored copy again
before removing matching local data. Keep the note in place. If only the
note remains, verify the stored copy against it. Retrying a move cut off
before its note was written can leave an extra stored copy. Check storage
before claiming there's only one.

### Restore from storage

Restoring reads storage. Keep the stored copies and permissions unchanged.
Before running a command, match each requested original to its note and
copy any destination for a newer version directly from the latest message.

1. **Local moves stay local.** If a newer file occupies an original path,
   use the owner's exact local destination. Check that it is free, then
   run `mv -nT -- "$original" "$destination"` with those absolute paths.
   Verify the destination hash matches the newer file and the original
   path is clear. Never upload that file or choose another name. Ask if
   the destination is missing, occupied or ambiguous.
2. Run `fragment offload --back "$note" --json` for every requested note.
   Each success verifies the file and removes the note. After a restart,
   retry the remaining notes. Matching files in place are safe.
3. Check the whole list, including files without collisions. Confirm each
   original is back at its path. Start the reply with how many came back
   and their combined size in bytes. Give the exact path of any newer
   version. Identify anything still missing.

### If a move fails

A disk with no room for the note needs space first (step 1). A folder
holding links, a `.env` or a key, or more than 10,000 files, is refused.
Move eligible subfolders separately within the requested scope. If storage
is full, use another members-only fragment such as `<your name>-storage-2`
when the owner allows a different destination.

If this computer lacks `fragment offload`, ask the owner to restart it
from Settings to get the update.

## Byte counts

Calculate the total across the request by summing the original sizes
once per file, including completed moves. Exclude retries, notes and
newer versions. After a move, say how much room it made, where the files
went and how to get them back. Storage is billed like any app's files,
a few cents a month per GB.
