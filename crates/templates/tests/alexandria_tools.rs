//! Helper contract tests for both byte-identical copies of `alexandria_tools.py` (PR #1786):
//! - Unknown pricing (e.g. `aviato`) stops before transport under `--max-credits`.
//! - Unbounded per-record requests stop before transport under `--max-credits` (even with `--estimate-count`).
//! - Conflicting counts (`--estimate-count` vs outgoing `max_results`, or conflicting option keys) stop before transport.
//! - Explicitly bounded per-record requests within budget and flat-priced requests within budget still execute.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

const OFFICIAL_HELPER: &str = "../../templates/skills/skills/research/official-records-finite/alexandria_tools.py";
const PEOPLE_HELPER: &str = "../../templates/skills/skills/research/people-and-companies-finite/alexandria_tools.py";

#[test]
fn alexandria_tools_enforces_strict_max_credits_before_transport() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let h1 = manifest.join(OFFICIAL_HELPER);
    let h2 = manifest.join(PEOPLE_HELPER);
    assert_eq!(
        std::fs::read(&h1).unwrap(),
        std::fs::read(&h2).unwrap(),
        "both alexandria_tools.py copies must stay byte-identical"
    );

    let script = r#"
import contextlib, importlib.util, io, json, sys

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

def load(path, name):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

for idx, helper_path in enumerate(sys.argv[1:]):
    mod = load(helper_path, f"alexandria_tools_{idx}")

    def run_cli(argv):
        calls = []
        def fake_urlopen(req, timeout=90):
            calls.append(json.loads(req.data.decode("utf-8")))
            return FakeResp(200, {"success": True, "data": {"creditsCost": 20, "alexandria": [{"creditsCost": 20, "records": []}]}})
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
        return code, out.getvalue(), err.getvalue(), calls

    # 1. Unknown-price broker (aviato) must block before transport even at --max-credits 0 or 100
    for cap in ("0", "100"):
        code, stdout, _, calls = run_cli(["run", "aviato", "companies/search", "--options-json", '{"max_results":1}', "--max-credits", cap])
        assert code == 2, f"aviato cap={cap} must block (exit 2), got {code}"
        assert calls == [], f"aviato must never touch transport: {calls}"
        body = json.loads(stdout)
        assert body["block_reason"] == "unknown_pricing", body

    # 2. Unbounded per-record call must block before transport (even with --estimate-count 2)
    for extra in ([], ["--estimate-count", "2"]):
        code, stdout, _, calls = run_cli(["run", "blitzapi", "companies/search", "--options-json", "{}", "--max-credits", "25", *extra])
        assert code == 2, f"unbounded blitzapi must block (exit 2), got {code}"
        assert calls == [], f"unbounded blitzapi must never touch transport: {calls}"
        body = json.loads(stdout)
        assert body["block_reason"] == "unbounded_record_count", body

    # 3. Conflicting --estimate-count (exact repro from review: max_results=50, --estimate-count 2, --max-credits 25)
    code, stdout, _, calls = run_cli([
        "run", "blitzapi", "companies/search",
        "--options-json", '{"max_results":50}',
        "--estimate-count", "2",
        "--max-credits", "25",
    ])
    assert code == 2, f"conflicting --estimate-count must block, got {code}"
    assert calls == [], f"conflicting --estimate-count must never touch transport: {calls}"
    body = json.loads(stdout)
    assert body["block_reason"] == "conflicting_count_override", body
    assert body["estimated_credits"] == 500, body

    # 4. Conflicting outgoing option keys (max_results=50, limit=2) must block before transport
    code, stdout, _, calls = run_cli([
        "run", "blitzapi", "companies/search",
        "--options-json", '{"max_results":50,"limit":2}',
        "--max-credits", "25",
    ])
    assert code == 2, f"conflicting option bounds must block, got {code}"
    assert calls == [], calls
    body = json.loads(stdout)
    assert body["block_reason"] == "conflicting_record_bounds", body

    # 5. Explicitly bounded request exceeding budget (max_results=3 -> 30 > 25) must block
    code, stdout, _, calls = run_cli([
        "run", "blitzapi", "companies/search",
        "--options-json", '{"max_results":3}',
        "--max-credits", "25",
    ])
    assert code == 2, code
    assert calls == [], calls
    body = json.loads(stdout)
    assert body["block_reason"] == "exceeds_max_credits", body

    # 6. Explicitly bounded per-record request within budget (max_results=2 -> 20 <= 25) MUST run
    code, stdout, _, calls = run_cli([
        "run", "blitzapi", "companies/search",
        "--options-json", '{"max_results":2}',
        "--max-credits", "25",
    ])
    assert code == 0, f"bounded in-budget call must succeed, got {code}: {stdout}"
    assert len(calls) == 1, calls
    assert calls[0]["alexandria"]["options"]["max_results"] == 2, calls

    # 7. Flat-priced known provider within budget (sec-gov 5 <= 5) MUST run; over budget (5 > 4) blocks
    code, _, _, calls = run_cli(["run", "sec-gov", "filings/filings", "--options-json", '{"ticker":"AAPL"}', "--max-credits", "5"])
    assert code == 0 and len(calls) == 1, (code, calls)
    code, stdout, _, calls = run_cli(["run", "sec-gov", "filings/filings", "--options-json", '{"ticker":"AAPL"}', "--max-credits", "4"])
    assert code == 2 and calls == [] and json.loads(stdout)["block_reason"] == "exceeds_max_credits"
"#;

    let out = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            script,
            h1.to_str().unwrap(),
            h2.to_str().unwrap(),
        ])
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
