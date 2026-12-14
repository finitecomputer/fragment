"""The same old checkout is recognized by both runtimes without a registry."""
import importlib.util
import json
import subprocess
import sys
import tempfile
from pathlib import Path

hook = "/opt/hermes/plugins/fragment-checkout/__init__.py"
spec = importlib.util.spec_from_file_location("fragment_checkout", hook)
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)
hooks = {}
plugin.register(type("Hooks", (), {"register_hook": staticmethod(hooks.__setitem__)})())
edit = hooks["transform_tool_result"]

with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    book = root / "old ' book"
    page = book / "wiki" / "summary.md"
    page.parent.mkdir(parents=True)
    page.write_text("22%")
    other = root / "other.md"
    marker = book / ".fragment"
    marker.mkdir()
    state = marker / "state.json"
    state.write_text('{"schemaVersion":3,"name":"never quote this"}')
    result = {"files_modified": [str(other), str(page)], "_warning": "keep this"}
    def hermes(tool, data, status="ok"):
        return edit(tool_name=tool, status=status, result=json.dumps(data))
    def claude(path):
        event = {"cwd": work, "tool_input": {"file_path": str(path)}}
        return subprocess.check_output([sys.executable, "-I", "-S", hook], input=json.dumps(event), text=True)
    modified = json.loads(hermes("patch", result))
    assert modified.pop("fragment_checkout") == plugin.NOTE and modified == result
    assert "never quote" not in plugin.NOTE
    assert hermes("write_file", {"resolved_path": str(page)})
    assert hermes("patch", result, "error") is None
    assert hermes("read_file", result) is None
    assert hermes("write_file", {"files_modified": [str(other)]}) is None
    assert json.loads(claude(page.relative_to(root)))["hookSpecificOutput"] == {
        "hookEventName": "PostToolUse", "additionalContext": plugin.NOTE}
    assert not claude(other)
    state.unlink()
    state.symlink_to(page)
    assert hermes("patch", result) is None and not claude(page)
