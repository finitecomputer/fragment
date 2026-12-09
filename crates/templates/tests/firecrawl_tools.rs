//! Helper contract tests for `deep-web-research-finite/firecrawl_tools.py` (PR #1774):
//! - `batch-scrape` preserves completed pages when another URL hits a transport or read failure
//!   and reports failed URLs in `retryUrls` (both mixed and all-failed batches).
//! - `alexandria-run` surfaces `requestId` even on lost responses and sends the exact same
//!   `x-request-id` header across a lost response followed by a `--request-id` retry.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

const HELPER: &str = "../../templates/skills/skills/research/deep-web-research-finite/firecrawl_tools.py";

fn run_py_suite(script: &str) {
    let helper = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(HELPER);
    let out = Command::new("python3")
        .args(["-I", "-B", "-c", script, helper.to_str().unwrap()])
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

#[test]
fn alexandria_run_preserves_request_id_on_lost_response_and_reuses_it_on_retry() {
    run_py_suite(
        r#"
import contextlib, importlib.util, io, json, sys, urllib.error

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

seen_ids = []
attempt = {"n": 0}

def flaky_urlopen(req, timeout=90):
    attempt["n"] += 1
    seen_ids.append(req.get_header("X-request-id"))
    if attempt["n"] == 1:
        raise urllib.error.URLError("response lost after provider accepted request")
    return FakeResp(200, {"success": True, "data": {"creditsCost": 5, "records": [{"id": "rec-1"}]}})

def run_cli(argv):
    orig = mod.urllib.request.urlopen
    mod.urllib.request.urlopen = flaky_urlopen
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

# Attempt 1 with caller-retained ID: response lost -> prints same requestId, exits 1
req_id = "req-fixed-idempotency-1234"
code1, out1, err1 = run_cli(["alexandria-run", "sec-gov", "filings/filings", "--request-id", req_id])
assert code1 == 1, f"lost response must exit 1, got {code1}"
p1 = json.loads(out1)
assert p1["requestId"] == req_id, p1
assert req_id in err1, err1

# Attempt 2 retrying with the same --request-id -> succeeds and sends identical header
code2, out2, _ = run_cli(["alexandria-run", "sec-gov", "filings/filings", "--request-id", p1["requestId"]])
assert code2 == 0, f"retry must succeed, got {code2}"
p2 = json.loads(out2)
assert p2["requestId"] == req_id, p2
assert seen_ids == [req_id, req_id], f"both attempts must send identical x-request-id: {seen_ids}"

# Also verify auto-generated ID is printed on lost response so caller can reuse it
attempt["n"] = 0
seen_ids.clear()
code3, out3, err3 = run_cli(["alexandria-run", "sec-gov", "filings/filings"])
assert code3 == 1
p3 = json.loads(out3)
auto_id = p3["requestId"]
assert auto_id and auto_id in err3
code4, out4, _ = run_cli(["alexandria-run", "sec-gov", "filings/filings", "--request-id", auto_id])
assert code4 == 0
assert seen_ids == [auto_id, auto_id], seen_ids
"#,
    );
}
