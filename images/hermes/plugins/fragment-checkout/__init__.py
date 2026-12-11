"""Local file edits are not receipts from main. The same reminder reaches
Hermes in the tool result and Claude Code as PostToolUse context.
"""
import json
import os
import stat
import sys
from pathlib import Path

NOTE = (
    "Local Fragment checkout. This tool only edited files on disk. "
    "Review the intended changes before publishing. For a Brain, use "
    "fragment write for selected files or fragment sync for a reviewed folder, "
    "then fragment verify <brain> --page <path> --dir <folder> to confirm the "
    "saved revision. Search for the changed fact before saying it is searchable."
)


def checkout(path):
    # Only look up ancestors. Neither read nor interpolate guest-controlled
    # journal contents, paths or fragment names into instructions.
    try:
        for parent in Path(path).resolve().parents:
            marker = parent / ".fragment"
            try:
                if stat.S_ISDIR(marker.lstat().st_mode) and stat.S_ISREG((marker / "state.json").lstat().st_mode):
                    return True
            except OSError:
                continue
    except (OSError, RuntimeError, ValueError, TypeError):
        pass
    return False


def register(ctx):
    ctx.register_hook("transform_tool_result", after_edit)


def after_edit(*, tool_name, result, status, **kwargs):
    if status != "ok" or tool_name not in ("write_file", "patch"):
        return None
    # Hermes resolves the tool's task cwd, including both sides of moves
    # and every path in a multi-file patch. A gateway's cwd may differ.
    try:
        data = json.loads(result)
    except (TypeError, ValueError):
        return None
    if not isinstance(data, dict) or data.get("error"):
        return None
    paths = data.get("files_modified") or [data.get("resolved_path")]
    if any(checkout(path) for path in paths if isinstance(path, str) and os.path.isabs(path)):
        data["fragment_checkout"] = NOTE
        return json.dumps(data, ensure_ascii=False)
    return None


if __name__ == "__main__":
    event = json.load(sys.stdin)
    args = event["tool_input"]
    path = args.get("file_path") or args.get("notebook_path")
    if path and checkout(Path(event["cwd"]) / os.path.expanduser(path)):
        print(json.dumps({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": NOTE}}))
