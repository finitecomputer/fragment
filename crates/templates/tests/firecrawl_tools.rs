//! Helper contract tests for `deep-web-research-finite/firecrawl_tools.py` (PR #1774 / #1786):
//! - `batch-scrape` preserves completed pages when another URL hits a transport or read failure
//!   and reports failed URLs in `retryUrls` (both mixed and all-failed batches).
//!   (Alexandria retry idempotency is tested in `alexandria_tools.rs` once Alexandria splits out.)
#![cfg(unix)]

use std::process::Command;

const HELPER: &str = "../../templates/skills/skills/research/deep-web-research-finite/firecrawl_tools.py";

fn run_py_suite(script: &str) {
    let out = Command::new("python3")
        .args(["-I", "-B", "-c", script, HELPER])
        .env("FIRECRAWL_API_KEY", "fc-test-placeholder")
        .output()
        .expect("python3 must run");
    assert!(
        out.status.success(),
        "python suite failed (status={:?})\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn batch_scrape_preserves_completed_pages_on_mixed_and_all_failed_transport_errors() {
    run_py_suite(
        r#"
import contextlib, http.client, importlib.util, io, json, sys, urllib.error

spec = importlib.util.spec_from_file_location("firecrawl_tools", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

class FakeResp:
    def __init__(self, status, payload):
        self.status = status
        self._raw = json.dumps(payload).encode("utf-8")
    def read(self):
        return self._raw
    def __enter__(self):
        return self
    def __exit__(self, *a):
        return False

def run_cli(argv, fake_urlopen):
    orig = mod.urllib.request.urlopen
    mod.urllib.request.urlopen = fake_urlopen
    out, err = io.StringIO(), io.StringIO()
    code = 0
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                mod.main(argv)
            except SystemExit as exc:
                code = exc.code if isinstance(exc.code, int) else 1
    finally:
        mod.urllib.request.urlopen = orig
    return code, out.getvalue(), err.getvalue()

# 1. Mixed batch: 1 succeeds, 1 raises URLError, 1 raises IncompleteRead
def mixed_urlopen(req, timeout=90):
    body = json.loads(req.data.decode("utf-8"))
    url = body["url"]
    if url == "https://ok.example/a":
        return FakeResp(200, {"success": True, "data": {"markdown": "page A", "metadata": {"sourceURL": url}}})
    if url == "https://drop.example/b":
        raise urllib.error.URLError("connection reset by peer")
    raise http.client.IncompleteRead(b'{"partial":')

code, stdout, _ = run_cli(
    ["batch-scrape", "https://ok.example/a", "https://drop.example/b", "https://trunc.example/c"],
    mixed_urlopen,
)
assert code == 0, f"mixed batch should preserve results (exit 0), got {code}"
parsed = json.loads(stdout)
assert parsed["success"] is False, parsed
assert parsed["completed"] == 1, parsed
assert parsed["failed"] == 2, parsed
assert parsed["total"] == 3, parsed
assert len(parsed["data"]) == 1 and parsed["data"][0]["markdown"] == "page A", parsed
assert parsed["retryUrls"] == ["https://drop.example/b", "https://trunc.example/c"], parsed
assert len(parsed["errors"]) == 2, parsed

# 2. All-failed batch: every URL fails transport -> structured JSON + non-zero exit
def all_fail_urlopen(req, timeout=90):
    raise urllib.error.URLError("timed out")

code, stdout, _ = run_cli(
    ["batch-scrape", "https://fail1.example/a", "https://fail2.example/b"],
    all_fail_urlopen,
)
assert code == 1, f"all-failed batch should exit 1, got {code}"
parsed = json.loads(stdout)
assert parsed["success"] is False, parsed
assert parsed["completed"] == 0, parsed
assert parsed["failed"] == 2, parsed
assert parsed["data"] == [], parsed
assert parsed["retryUrls"] == ["https://fail1.example/a", "https://fail2.example/b"], parsed
"#,
    );
}
