# A team brain from the old Finite, brought together one move at a time
# (finite-computer.md, "Record it" and "Once you are in the real one").
#
#   start [--restricted-file <file>] [--include-restricted <folder>...] <old id> <name file> <brain folder> <staged folder> [<folder left out>...]
#     takes out of the brain's first push each folder left out (including any
#     restricted folders named for <old id> in --restricted-file or the name
#     file unless explicitly listed with --include-restricted), and the
#     assets their notes name, with versions or without; with them, it
#     records in the brain's imported-from-finite.json which folders it
#     shares and which version of each of their pages it holds.
#   copied [--restricted-file <file>] <old id> <copy's name file> <staged folder>
#     marks in a reference copy's name file which pages were staged as
#     their revision's text, before its asset notes are rewritten, and keeps
#     any restricted-folder facts for <old id> beside them (even when the
#     copy has no page versions).
#   catch-up [--restricted-file <file>] [--include-restricted <folder>...] [--from <agent>] <old id> <copy's name file> <brain folder> <copy folder>
#     brings in what the copy holds newer, in those folders only (honoring
#     any incoming restricted_folders unless explicitly opted in with
#     --include-restricted), and prints what it changed, by folder, and what
#     it leaves for a person.
#   leave-out <old id> <brain folder> <folder>...
#     takes each folder (and those under it) out of the brain and its
#     record: its files go from the brain folder, and no catch-up brings
#     one in again.
#
# The catch-up decides each page from three versions: the record's (the
# base: what the brain took last), the copy's, and the brain's now. Changed
# only in the old brain: taken. Changed only here: kept. Changed on both
# (or changed in the old brain, and deleted or made here): the brain keeps
# its page, and the copy's is put beside it (`beside`), named for `--from`
# and the copy's file time, so nothing is lost. The brain's side is kept
# because it is the one people work in now, and no edit time is kept for
# its pages here. Deleted in the old brain: listed, never deleted. "Changed
# in the old brain" is by its own revisions (the name file's `versions`,
# FIN-773), never two copies' bytes: an import rewrites asset notes.
#
# An attachment (a file of a wiki's `raw/assets/`) is decided by the notes
# that name it, never by where it sits (`withheld`): it stays out of the
# brain when a note of a folder the brain doesn't bring in names it (alone,
# or with one it does), or, while a folder is out, when no note names it.
# Its note still comes. The record keeps each one withheld from the moment
# any copy shows such a note naming it, whether or not the file is there,
# so no later catch-up brings it in; a person lets one in by adding it.
#
# The base is a file of the brain's because an agent can't read the
# brain's history yet: `fragment` reads `main` as it is now, never a file
# at an earlier commit nor `main`'s commit messages (FIN-780). Once it
# can, the import's own commit is the base, and the file goes (technical
# debt ledger, "A team brain's catch-up keeps its base in a file").
import datetime, hashlib, json, os, re, shutil, sys, tempfile

RECORD = "imported-from-finite.json"
MISSING = object()


def stop(why):
    # Exit code 2 distinguishes hard errors (`STOP:`) from expected
    # versionless / recordless exits (exit code 1: `NO VERSIONS:` / `NO RECORD:`)
    # so shell callers never swallow a failed restrictions read as "no versions".
    print(f"STOP: {why}", file=sys.stderr)
    sys.exit(2)


def no_versions(why):
    print(f"NO VERSIONS: {why}", file=sys.stderr)
    sys.exit(1)


def need(ok):
    if not ok:
        raise ValueError


def clean(path):
    # A relative path of `/`-separated names, none empty, `.` or `..`.
    return (
        isinstance(path, str)
        and 0 < len(path.encode()) <= 4096
        and not any(c < " " or c in "\x7f\\" for c in path)
        and all(name not in ("", ".", "..") for name in path.split("/"))
    )


def carried(path):
    # A path `fragment sync` carries (cli/src/sync/scan.rs `syncable`, and
    # proto's `valid_repo_path`): one it skips would stay in this folder
    # alone, and look settled here.
    if not clean(path) or len(path.encode()) > 300 or path[1:2] == ":" or path.split("/")[0] == "node_modules":
        return False
    return not any(
        name[0] == "." or name[-1] == "~" or name[:2] == "~$" or name.endswith(".swp")
        or ".conflict-" in name or ".fragment-partial" in name
        for name in path.split("/")
    )


def at(root, path):
    # `root`/`path`, or None when a part of it is a link.
    full = os.path.join(root, *path.split("/"))
    real = os.path.join(os.path.realpath(root), *path.split("/"))
    return full if os.path.realpath(full) == real else None


def sha(root, path):
    # A plain file's SHA-256, or None.
    full = at(root, path)
    try:
        if full is None or not os.path.isfile(full):
            return None
        with open(full, "rb") as f:
            return hashlib.sha256(f.read()).hexdigest()
    except OSError:
        return None


def blocked(root, path):
    # A link there, or something that isn't a plain file (a folder, say).
    full = at(root, path)
    return full is None or (os.path.lexists(full) and not os.path.isfile(full))


def whole(path, write):
    # Written whole beside it, under a dot name of its own that never syncs,
    # then moved over it: a link there is replaced, never followed, and a
    # write that fails leaves what was there.
    fd, part = tempfile.mkstemp(dir=os.path.dirname(path) or ".", prefix=".", suffix=".fragment-partial")
    try:
        with os.fdopen(fd, "wb") as f:
            os.fchmod(f.fileno(), 0o644)
            write(f)
        os.replace(part, path)
    except OSError:
        os.unlink(part)
        raise


def put(src_root, dst_root, path, to=None):
    # The copy's file onto the brain's (at `to`, else the same path), never
    # through a link: whether it went.
    src, dst = at(src_root, path), at(dst_root, to or path)
    if sha(src_root, path) is None or dst is None or blocked(dst_root, to or path):
        return False
    try:
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        with open(src, "rb") as f:
            whole(dst, lambda out: shutil.copyfileobj(f, out))
        return True
    except OSError:
        return False  # a file where its folder goes, or a full disk


def files_in(root):
    # Every file under `root`, by its path there, but in dot folders.
    for top, folders_here, names in os.walk(root):
        folders_here[:] = [name for name in folders_here if not name.startswith(".")]
        for name in names:
            yield os.path.relpath(os.path.join(top, name), root).replace(os.sep, "/")


def attachment_of(wiki, resource):
    # The one name an attachment has in the brain, from its note's
    # `resource:`: `raw/assets/<file>` as it is, and a file of the old
    # computer (`/data/<path>`, `file:///data/<path>`) where the profile's
    # rewrite puts it, `raw/assets/<path>`, whether or not it is there.
    # None for anything else (a web address).
    for old_place in ("file:///data/", "/data/"):
        if resource.startswith(old_place):
            resource = "raw/assets/" + resource[len(old_place):]
    asset = wiki + "/" + resource
    return asset if resource.startswith("raw/assets/") and clean(asset) else None


def assets(root, path):
    # The attachments a note's frontmatter names, by their paths in the
    # brain (under the note's wiki, its top folder).
    full = at(root, path)
    try:
        with open(full, errors="replace") as f:
            lines = f.read(1 << 20).split("\n")
    except (OSError, TypeError):
        return []
    if lines[0].strip() != "---":
        return []
    found = []
    for line in lines[1:]:
        if line.strip() == "---":
            break
        if line.startswith("resource:"):
            # A YAML value, read only in the forms it can't be misread in:
            # plain up to a comment, or quoted with no escape in it. Any
            # other names nothing, so its asset stops `start`.
            value = line[len("resource:"):].strip()
            read = re.fullmatch(r"""'([^']*)'(?:\s+#.*)?|"([^"\\]*)"(?:\s+#.*)?|([^'"\s].*?)(?:\s+#.*)?""", value)
            name = next((g for g in read.groups() if g is not None), "") if read else ""
            asset = attachment_of(path.split("/", 1)[0], name)
            if asset is not None:
                found.append(asset)
    return found


def load(path, what):
    # A plain file's JSON, never one through a link; MISSING when absent.
    if not os.path.lexists(path):
        return MISSING
    if os.path.islink(path) or not os.path.isfile(path):
        stop(f"{what} isn't a plain file: {path}")
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        stop(f"{what} can't be read as JSON: {path}")


def save(path, value):
    try:
        whole(path, lambda f: f.write(json.dumps(value, indent=1, sort_keys=True).encode()))
    except OSError as e:
        stop(f"{path} can't be written ({e}): push nothing")


def ident(value):
    # Who a page or folder is in the old brain: its brain (null for the
    # tree's own) and its id there. A path can change hands; this can't.
    need(isinstance(value, list) and len(value) == 2)
    need((value[0] is None or isinstance(value[0], str)) and isinstance(value[1], str))
    return value


def count(n):
    need(type(n) is int and n >= 0)
    return n


def attachment(rel):
    # A file of a wiki's `raw/assets/`.
    parts = rel.split("/")
    return len(parts) > 3 and parts[1:3] == ["raw", "assets"]


def namers(roots):
    # Each attachment, and the notes (as (root, path)) that name it.
    found = {}
    for root in roots:
        for rel in files_in(root):
            for a in assets(root, rel):
                found.setdefault(a, set()).add((root, rel))
    return found


def withheld_by(names, excluded, anything_out):
    # The one rule: kept out when a note it doesn't bring in names it, or,
    # while a folder is out, when no note names it.
    return any(excluded(root, rel) for root, rel in names) or (not names and anything_out)


def folder_of(path, known):
    # The deepest of `known` that `path` is in (a child folder is under its parent).
    return max((f for f in known if path.startswith(f + "/")), key=len, default=None)


def restricted_entries_for(data, old_id, what):
    # RestrictedBrain entries for `old_id`, from survey.json, stage.json,
    # manifest.json, a name file, or a direct list of RestrictedBrain objects.
    if isinstance(data, dict):
        if "restricted_folders" in data:
            items = data["restricted_folders"]
        elif isinstance(data.get("manifest"), dict) and "restricted_folders" in data["manifest"]:
            items = data["manifest"]["restricted_folders"]
        else:
            return []
    elif isinstance(data, list):
        items = data
    else:
        stop(f"{what} is not a JSON object or list")
    if not isinstance(items, list):
        stop(f"{what} has malformed restricted_folders")
    matched = []
    for entry in items:
        if not isinstance(entry, dict) or not isinstance(entry.get("brain"), str) or not isinstance(entry.get("folders"), list):
            stop(f"{what} has malformed restricted_folders entry")
        if entry["brain"] != old_id:
            continue
        clean_folders = []
        for f in entry["folders"]:
            if not isinstance(f, dict) or not isinstance(f.get("path"), str):
                stop(f"{what} has malformed restricted folder")
            path = f["path"].strip("/")
            if not clean(path):
                stop(f"{what} names invalid restricted folder path: {f['path']!r}")
            clean_folders.append({
                "path": path,
                "access": f.get("access", "restricted") if isinstance(f.get("access"), str) else "restricted",
                "readers": [r for r in f.get("readers", []) if isinstance(r, str)] if isinstance(f.get("readers", []), list) else [],
            })
        if clean_folders:
            matched.append({
                "brain": old_id,
                "members": entry["members"] if type(entry.get("members")) is int and entry["members"] >= 0 else 0,
                "folders": clean_folders,
            })
    return matched


def parse_args(argv):
    usage = (
        "usage: start [--restricted-file <file>] [--include-restricted <folder>...] <old id> <name file> <brain folder> <staged folder> [<folder left out>...]"
        " | copied [--restricted-file <file>] <old id> <name file> <staged folder>"
        " | catch-up [--restricted-file <file>] [--include-restricted <folder>...] [--from <agent>] <old id> <name file> <brain folder> <copy folder>"
        " | leave-out <old id> <brain folder> <folder>..."
    )
    if len(argv) < 2:
        sys.exit(usage)
    mode = argv[1]
    restricted_file = None
    include_restricted = []
    source = None
    pos = []
    i = 2
    while i < len(argv):
        arg = argv[i]
        if arg == "--restricted-file" and mode in ("start", "copied", "catch-up"):
            if i + 1 >= len(argv):
                sys.exit(usage)
            restricted_file = argv[i + 1]
            i += 2
        elif arg == "--include-restricted" and mode in ("start", "catch-up"):
            if i + 1 >= len(argv):
                sys.exit(usage)
            include_restricted.append(argv[i + 1].strip("/"))
            i += 2
        elif arg == "--from" and mode == "catch-up":
            if i + 1 >= len(argv):
                sys.exit(usage)
            source = argv[i + 1]
            i += 2
        elif arg == "--":
            pos.extend(argv[i + 1:])
            break
        else:
            pos.append(arg)
            i += 1
    if not (
        (mode == "start" and len(pos) >= 4)
        or (mode == "copied" and len(pos) == 3)
        or (mode == "catch-up" and len(pos) == 4)
        or (mode == "leave-out" and len(pos) >= 3)
    ):
        sys.exit(usage)
    return mode, pos, restricted_file, include_restricted, source


def checked_record(record_path, old):
    # The brain's record, as this file wrote it, for `old`; MISSING when absent.
    record = load(record_path, RECORD)
    if record is MISSING:
        return record
    try:
        need(isinstance(record, dict) and record["from"] == "finite.computer" and isinstance(record["old"], str))
        for f, seen in record["folders"].items():
            need(clean(f)), ident(seen["id"]), count(seen["sequence"])
        for p, seen in record["pages"].items():
            need(clean(p) and (seen["written"] is None or isinstance(seen["written"], str)))
            ident(seen["id"]), count(seen["revision"])
        need(isinstance(record["withheld"], list) and all(clean(a) for a in record["withheld"]))
    except (TypeError, KeyError, ValueError, AttributeError):
        stop(f"{RECORD} is not one this file wrote: change nothing")
    if record["old"] != old:
        stop(f"{RECORD} is another brain's ({record['old']}), not {old}")
    return record


def beside(path, source, stamp):
    # Where a copy's page goes when the brain has another at its path:
    # `<page> (from <agent>, <date>)<.ext>`, in the same folder.
    who = " ".join(re.sub(r"[\x00-\x1f\x7f/\\]", " ", source or "").split())[:60].strip() or "an old copy"
    date = datetime.datetime.fromtimestamp(stamp, datetime.timezone.utc).date().isoformat()
    folder, _, name = path.rpartition("/")
    stem, dot, ext = name.rpartition(".")
    stem, ext = (stem, dot + ext) if stem else (name, "")
    side = f"{stem} (from {who}, {date}){ext}"
    return f"{folder}/{side}" if folder else side


mode, pos, restricted_file, include_restricted, source = parse_args(sys.argv)

if mode == "leave-out":
    # Taken out on a person's word: the whole folder, from the brain and
    # its record, so no later catch-up brings any of it in.
    old, work, gone = pos[0], pos[1], pos[2:]
    record_path = os.path.join(work, RECORD)
    record = checked_record(record_path, old)
    if record is MISSING:
        print(f"NO RECORD: no {RECORD} here; take the folder out by hand", file=sys.stderr)
        sys.exit(1)

    def under(rel):
        return any(rel == f or rel.startswith(f + "/") for f in gone)

    for f in gone:
        # Only a folder the old brain had: a catch-up decides by those alone.
        if f not in record["folders"] or at(work, f) is None:
            stop(f"{f} is no folder this brain shares; those are: {', '.join(sorted(record['folders'])) or 'none'}")
    # Out with it goes each attachment a note of it names (the rule: kept out
    # when a note it doesn't bring in names it), wherever the attachment sits.
    named = {a for a, by in namers((work,)).items() if any(under(rel) for _, rel in by)}
    removed = sorted(rel for rel in files_in(work) if (under(rel) or rel in named) and rel != RECORD)
    try:
        for rel in removed:
            os.unlink(os.path.join(work, *rel.split("/")))  # a link itself, never what it names
    except OSError as e:
        stop(f"{e.filename} can't be taken out ({e.strerror}): push nothing")
    record["folders"] = {f: seen for f, seen in record["folders"].items() if not under(f)}
    record["pages"] = {p: seen for p, seen in record["pages"].items() if not under(p)}
    record["withheld"] = sorted(set(record["withheld"]) | named)
    save(record_path, record)
    print(json.dumps({"left_out": sorted(gone), "removed": removed, "withheld": sorted(named)}))
    sys.exit(0)

old, name_file = pos[0:2]
named = load(name_file, "the name file")
if named is not MISSING and not isinstance(named, dict):
    stop(f"the name file is not a JSON object: {name_file}")
try:
    v = named["versions"]
    sequence = count(v["sequence"])
    # path -> (identity, read)
    folders = {f["path"]: (ident([f["brain"], f["id"]]), f["read"] is True) for f in v["folders"]}
    # path -> (identity, revision, sha256)
    listed = {p["path"]: (ident([p["brain"], p["object"]]), count(p["revision"]), p["sha256"]) for p in v["pages"]}
    need(all(clean(f) for f in folders) and all(isinstance(p, str) for p in listed))
    versions = True
except (TypeError, KeyError, ValueError, AttributeError):
    versions, sequence, folders, listed = False, 0, {}, {}
unread = sorted(f for f, (_, read) in folders.items() if not read)

if mode == "copied":
    staged = pos[2]
    matched = []
    if restricted_file is not None:
        rf_data = load(restricted_file, "the restricted-folders file")
        if rf_data is MISSING:
            stop(f"the restricted-folders file does not exist: {restricted_file}")
        matched = restricted_entries_for(rf_data, old, "the restricted-folders file")
    if not versions:
        # Persist restricted-folder facts even when the copy has no page
        # versions (or no original `<id>.json`), so a later delayed `start`
        # without `survey.json` still leaves restricted folders out.
        if matched:
            out_named = dict(named) if isinstance(named, dict) else {}
            out_named["restricted_folders"] = matched
            save(name_file, out_named)
        no_versions("this copy has no page versions; compare by hand")
    named["exact"] = sorted(p for p, (_, _, h) in listed.items() if clean(p) and sha(staged, p) == h)
    if matched:
        named["restricted_folders"] = matched
    save(name_file, named)
    print(json.dumps({"pages": len(listed), "exact": len(named["exact"]), "unread": unread}))
    sys.exit(0)

if mode == "catch-up" and not versions:
    no_versions("this copy has no page versions; compare by hand")

work, other = pos[2:4]
record_path = os.path.join(work, RECORD)
record = checked_record(record_path, old)

if mode == "start":
    # From a reference copy, `copied` checked its staged pages already.
    staged, explicit_left_out = other, pos[4:]
    exact = named.get("exact") if isinstance(named, dict) else None
    for f in explicit_left_out:
        if not clean(f) or not os.path.isdir(at(staged, f) or ""):
            stop(f"{f} is no folder of {staged}: name each folder left out as `ls` names it")
        # With versions, only a folder the old brain had: a catch-up decides
        # by those alone, so a part of one left out would come back by it.
        if versions and f not in folders:
            stop(f"{f} is no folder of the old brain; those are: {', '.join(sorted(folders)) or 'none'}")
    for f in include_restricted:
        if not clean(f):
            stop(f"{f} is no valid folder name for --include-restricted")

    restricted_paths = set()
    if restricted_file is not None:
        rf_data = load(restricted_file, "the restricted-folders file")
        if rf_data is MISSING:
            stop(f"the restricted-folders file does not exist: {restricted_file}")
        for entry in restricted_entries_for(rf_data, old, "the restricted-folders file"):
            for f in entry["folders"]:
                restricted_paths.add(f["path"])
    if isinstance(named, dict) and "restricted_folders" in named:
        for entry in restricted_entries_for(named, old, "the name file"):
            for f in entry["folders"]:
                restricted_paths.add(f["path"])
    include_set = set(include_restricted)
    restricted_left_out = sorted(p for p in restricted_paths if p not in include_set)
    left_out = list(dict.fromkeys([*explicit_left_out, *restricted_left_out]))

    def out(rel):
        # In a folder its owner left out, or that folder itself.
        return any(rel == f or rel.startswith(f + "/") for f in left_out)

    here = {p: h for p in listed if not out(p) and (h := sha(work, p)) is not None}
    # The folders it shares: each the old agent could read, with a page
    # here (or, with no pages, a folder here), and not left out.
    held = {folder_of(p, folders) for p in here}
    empty = set(folders) - {folder_of(p, folders) for p in listed}
    shared = {
        f: {"id": id_, "sequence": sequence}
        for f, (id_, read) in folders.items()
        if read and not out(f) and (f in held or (f in empty and os.path.isdir(at(work, f) or "")))
    }

    def outside(rel):
        # In a folder it doesn't share: one left out, or one the old agent
        # couldn't read (which only versions name).
        return out(rel) or folder_of(rel, folders) not in (None, *shared)

    pages, refused = {}, []
    for path, h in sorted(here.items()):
        id_, revision, old_sha = listed[path]
        if outside(path):
            continue
        if not carried(path):
            refused.append(path)  # sync never carries it
            continue
        # Staged as other text than its revision's: an edit the old brain
        # never got. Nothing is recorded as written, so any later change
        # to it in the old brain is for a person.
        exact_text = path in exact if isinstance(exact, list) else sha(staged, path) == old_sha
        pages[path] = {"id": id_, "revision": revision, "written": h if exact_text else None}
    # Out of the push goes all a folder it doesn't share holds, with or
    # without versions: its files, and each attachment the rule withholds,
    # by the notes here and in the copy (a folder's sit in its parent
    # wiki's `raw/assets/`).
    mine = list(files_in(work))
    names = namers((work, staged))
    anything_out = bool(left_out) or any(f not in shared for f in folders)
    withheld = sorted(
        {a for a, by in names.items() if a not in listed and withheld_by(by, lambda root, rel: outside(rel), False)}
        | {a for a in mine if attachment(a) and a not in listed and not outside(a) and not names.get(a) and anything_out}
    )
    if record is not MISSING:
        withheld = sorted(set(withheld) | set(record["withheld"]))  # again: what it withheld before
    new = {"from": "finite.computer", "old": old, "folders": shared, "pages": pages, "withheld": withheld} if versions else MISSING
    if record is not MISSING and record != new:
        stop(f"{RECORD} is there already, and isn't this brain's start: push nothing")
    removed = sorted({rel for rel in mine if outside(rel)} | {a for a in withheld if a in mine})
    # What is left of a folder (empty folders, dot folders) never syncs.
    try:
        for rel in removed:
            os.unlink(os.path.join(work, *rel.split("/")))  # a link itself, never what it names
    except OSError as e:
        stop(f"{e.filename} can't be taken out of the push ({e.strerror}): push nothing")
    if versions:
        save(record_path, new)
    result = {
        "versions": versions, "recorded": len(pages), "shared": sorted(shared),
        "not shared": sorted(set(folders) - set(shared) | set(left_out)),
        "removed": removed, "withheld": withheld, "refused": refused,
    }
    if restricted_left_out:
        result["restricted_left_out"] = restricted_left_out
    print(json.dumps(result))
    sys.exit(0)

if record is MISSING:
    print(f"NO RECORD: no {RECORD} here; compare by hand", file=sys.stderr)
    sys.exit(1)
exact = named.get("exact")
if not isinstance(exact, list):
    no_versions("this copy was kept without its pages checked (`copied`); compare by hand")
exact = {p for p in exact if isinstance(p, str)}
for f in include_restricted:
    if not clean(f):
        stop(f"{f} is no valid folder name for --include-restricted")
restricted_paths = set()
if restricted_file is not None:
    rf_data = load(restricted_file, "the restricted-folders file")
    if rf_data is MISSING:
        stop(f"the restricted-folders file does not exist: {restricted_file}")
    for entry in restricted_entries_for(rf_data, old, "the restricted-folders file"):
        for f in entry["folders"]:
            restricted_paths.add(f["path"])
if isinstance(named, dict) and "restricted_folders" in named:
    for entry in restricted_entries_for(named, old, "the name file"):
        for f in entry["folders"]:
            restricted_paths.add(f["path"])
incoming_restricted = {p for p in restricted_paths if p not in set(include_restricted)}
copy_dir, shared = other, record["folders"]
known = set(folders) | set(shared) | incoming_restricted
names = namers((copy_dir, work))


def is_restricted(rel):
    return rel is not None and any(rel == r or rel.startswith(r + "/") for r in incoming_restricted)


def ours(folder):
    # Shared, the same folder in this copy (not another at its path),
    # one this copy could read, and not marked restricted in the incoming copy.
    return (
        folder in shared
        and folder in folders
        and folders[folder] == (shared[folder]["id"], True)
        and not is_restricted(folder)
    )


def older(folder):
    # The brain took this folder from a copy newer than this one.
    return sequence < shared[folder]["sequence"]


def kept_out(asset):
    # Withheld already (the record), by the rule (a note of the copy's in a
    # folder it doesn't bring in names it), or one that would come into such
    # a folder. The brain's own notes are all its.
    return (
        asset in record["withheld"]
        or is_restricted(asset)
        or not ours(folder_of(asset, known))
        or withheld_by(
            names.get(asset, ()),
            lambda root, rel: root == copy_dir and (is_restricted(rel) or not ours(folder_of(rel, known))),
            False,
        )
    )


def asset_plan(named):
    # The assets to bring with a note, and those it keeps out; None when
    # one can't come or differs here: none is ever written over.
    plan, out = [], []
    for asset in named:
        there, here = sha(copy_dir, asset), sha(work, asset)
        if not carried(asset) or blocked(copy_dir, asset) or blocked(work, asset):
            return None  # one sync never carries, or a link or a folder there
        if there is None:
            continue  # nothing to bring: here already, or one the old home never held
        if here is not None and there != here:
            return None  # different here
        if here is None:
            (out if kept_out(asset) else plan).append(asset)
    return plan, out


took = {"added": 0, "updated": 0, "assets": 0}
put_beside, changed = [], set()
held = {k: [] for k in ("both", "gone", "unsynced", "missing", "older", "withheld", "extra", "refused")}
unshared, restricted_skipped, take = set(), set(), []
for path, (id_, revision, _) in sorted(listed.items()):
    if not carried(path) or at(copy_dir, path) is None or at(work, path) is None:
        held["refused"].append(path)  # climbs out, goes through a link, or never syncs
        continue
    folder = folder_of(path, known)
    if is_restricted(path) or not ours(folder):
        unshared.add(folder or "")
        if is_restricted(path) or is_restricted(folder):
            restricted_skipped.add(folder or path)
        continue
    there = sha(copy_dir, path)
    if there is None:
        held["missing"].append(path)  # listed, and not in this copy
        continue
    seen, here = record["pages"].get(path), sha(work, path)
    base = seen if seen is not None and seen["id"] == id_ else None
    plan = asset_plan(assets(copy_dir, path))
    entry = {"id": id_, "revision": revision, "written": there}
    if here == there:
        # Here already, byte for byte: settled once its assets are. Recorded
        # when the record lost it, or holds an older version.
        # Never to an older revision: what the brain took stays the base.
        heal = path in exact and (
            base["revision"] < revision or base["revision"] == revision and base["written"] is None
            if base else seen is None or not older(folder)
        )
        if plan is None:
            held["both"].append(path)
        else:
            take.append(("same", path, entry if heal else None, plan))
        continue
    if path not in exact:
        held["unsynced"].append(path)  # an edit the old brain never got
        continue
    if base is not None and revision <= base["revision"]:
        # Not changed in the old brain since: what is here stays, even an
        # edit of that revision the brain took (`written` null).
        continue
    if older(folder):
        held["older"].append(path)
        continue
    if blocked(work, path):
        held["both"].append(path)  # a folder, say, where the page goes
        continue
    if seen is None and here is None:
        kind = "added"
    elif base is not None and here is not None and here == base["written"]:
        kind = "updated"  # changed in the old brain, and not here
    else:
        kind = "beside"  # changed or deleted here, made here, or another page
        # Its revision taken, as no text here: a later one goes beside it too,
        # never over the page people work in.
        entry = {"id": id_, "revision": revision, "written": None}
    if plan is None:
        held["both"].append(path)  # its asset differs here, or can't come
        continue
    take.append((kind, path, entry, plan))

withheld = set()
for kind, path, entry, (plan, out) in take:
    to = path
    if kind == "beside":
        try:
            stamp = os.stat(at(copy_dir, path)).st_mtime
        except (OSError, TypeError):
            stamp = 0
        if not 946684800 <= stamp < 4102444800:  # no time kept (or none of 2000 to 2100): today's
            stamp = datetime.datetime.now(datetime.timezone.utc).timestamp()
        to = beside(path, source, stamp)
        if not carried(to) or blocked(work, to) or sha(work, to) not in (None, sha(copy_dir, path)):
            held["both"].append(path)  # no name beside it that sync carries, or another file there
            continue
    # What it writes: an added or updated page, or one beside it not there
    # already from a run before.
    fresh = kind in ("added", "updated") or kind == "beside" and sha(work, to) is None
    brought = [a for a in plan if sha(work, a) is None]
    went = [a for a in brought if put(copy_dir, work, a)]
    changed.update(folder_of(a, known) or a.split("/")[0] for a in went)
    if len(went) < len(brought) or (fresh and not put(copy_dir, work, path, to)):
        held["both"].append(path)  # something here in the way
        continue
    took["assets"] += len(brought)
    withheld.update(out)
    if kind == "beside" and fresh:
        put_beside.append(to)
    elif kind in ("added", "updated"):
        took[kind] += 1
    if fresh:
        changed.add(folder_of(to, known) or to.split("/")[0])
    if entry is not None:
        record["pages"][path] = entry

# On sight: each attachment a note of the copy's, in a folder it doesn't
# bring in, names, whether that note comes or not, and the file is here or not.
seen = {
    a for a, by in names.items()
    if withheld_by(
        by,
        lambda root, rel: root == copy_dir and (is_restricted(rel) or not ours(folder_of(rel, known))),
        False,
    )
}
held["withheld"] = sorted(withheld | {a for a in seen if sha(copy_dir, a) is not None and sha(work, a) is None})
record["withheld"] = sorted(withheld | seen | set(record["withheld"]))
withheld = set(held["withheld"])
# Files the copy holds that no listed page is: kept for a person, unless
# an asset the brain holds the same, or one withheld.
for rel in files_in(copy_dir):
    asset = "/raw/assets/" in "/" + rel and sha(copy_dir, rel) is not None and sha(copy_dir, rel) == sha(work, rel)
    if rel not in listed and not asset and rel not in withheld:
        held["extra"].append(rel)
# Pages the old brain deleted since, by a copy no older: listed, while they're here.
held["gone"] = sorted(
    p for p in record["pages"]
    if p not in listed and not is_restricted(p) and ours(folder_of(p, known)) and not older(folder_of(p, known)) and sha(work, p) is not None
)
for f in shared:
    if ours(f):
        shared[f]["sequence"] = max(shared[f]["sequence"], sequence)
save(record_path, record)
settled = not unshared and not any(held.values())
for listed_here in held.values():
    listed_here.sort()
out = dict(took, **held, beside=sorted(put_beside), changed=sorted(changed), unshared=sorted(unshared), unread=unread, settled=settled)
if restricted_skipped:
    out["restricted_left_out"] = sorted(restricted_skipped)
print(json.dumps(out, indent=1))
