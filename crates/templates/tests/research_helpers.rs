//! Exercise the shipped CLI entry points with no external service or real credentials.
#![cfg(unix)]

use std::process::Command;

fn check(helper: &str, test: &str) {
    let setup = r#"
import contextlib, importlib.util, io, json, os, sys, tempfile, urllib.request, urllib.error
spec = importlib.util.spec_from_file_location("helper", sys.argv[1])
h = importlib.util.module_from_spec(spec)
sys.modules["helper"] = h
spec.loader.exec_module(h)

def run(*args):
    sys.argv = ["helper", *args]
    with contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()) as err:
        try:
            status = h.main() or 0
        except SystemExit as exc:
            status = exc.code
    return status, out.getvalue(), err.getvalue()
"#;
    let result = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            &format!("{setup}\n{test}"),
            &format!("../../templates/skills/skills/research/{helper}"),
        ])
        .env_clear()
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn domain_filter_keeps_total_charge_and_avoids_repeat_lookups() {
    check(
        "people-and-companies-finite/alexandria_tools.py",
        r#"
calls = []
def lookup(*args, **kwargs):
    calls.append(args)
    return 200, {"data":{"alexandria":[{"creditsCost":20, "records":[
        {"id":"excluded","company_domain":"sales.example.org"},
        {"id":"match","company_domain":"Example.org"}]}]}}
h.api_request = lookup
args = ["run","blitzapi","people/search","--options-json",'{"max_results":2}',"--max-credits","20"]
with tempfile.TemporaryDirectory() as directory:
    path = directory + "/record"
    code, out, err = run(*args, "--company-domain", "example.org", "--max-items", "1", "--out", path)
    assert code == 0 and len(calls) == 1 and "credits_used=20" in err, (out,err)
    assert "records_returned=2 domain_matches=1" in err and "remaining_from_cap=0" in err
    for text in (out, open(path).read()):
        assert "excluded" not in text and "match" in text, text
    code, out, err = run(*args, "--company-domain", "missing.org", "--out", directory)
    assert code == 0 and len(calls) == 2 and "credits_used=20" in err and "save" in err
    assert json.loads(out)["data"]["alexandria"][0]["records"] == []
    h.api_request = lambda *a, **kw: (200, {"data":{"alexandria":[{"unknown":"excluded"}]}})
    code, out, err = run(*args, "--company-domain", "example.org")
    assert code and not out and "excluded" not in err
    part = {"creditsCost":10,"records":[]}
    h.api_request = lambda *a, **kw: (200, {"data":{"alexandria":[part,part]}})
    code, out, err = run(*args, "--company-domain", "example.org")
    assert code == 0 and "credits_used=20" in err and "remaining_from_cap=0" in err
"#,
    );
}

#[test]
fn price_quotes_are_distinct_from_snapshots() {
    check(
        "polymarket-finite/scripts/polymarket.py",
        r#"
h.get_json = lambda url: {"price":"0.48"}
args = ["price","--side","buy","--token-id","123"]
code, out, err = run(*args)
assert code == 0 and "buy quote" in out.lower() and "snapshot" in out and "48" in out, out
assert json.loads(run(*args, "--json")[1]) == {"price":"0.48"}
"#,
    );
}

#[test]
fn council_resolves_only_authorized_routes_and_checks_actual_reviewers() {
    check(
        "model-council-finite/scripts/model_council.py",
        r#"
os.environ["FRAGMENT_AS_AGENT"] = "chosen"
account = dict(kind="own", provider="studio", placeholder="fixture-secret",
               modelBase="https://studio.example/v1", hosts=["studio.example"])
agent = dict(fragment="chosen", modelProviders=["studio"], credentials=[account,dict(account,provider="hidden")])
choices = [dict(id="a",name=n,private=True) for n in ["one","two"]]
posts = []
mode = "ok"
def fake(req, *args, **kwargs):
    headers = {k.lower():v for k,v in req.header_items()}
    if req.host == "studio.example":
        assert headers.get("authorization") == "Bearer fixture-secret" and "x-fragment-agent" not in headers
    else:
        assert "authorization" not in headers
    if req.selector == "/api/computer":
        data = dict(agents=[dict(agent,fragment="other",modelProviders=["hidden"]), agent],models=dict(choices=choices))
    elif req.selector == "/v1/models":
        ids = ["a","b"] if req.host == "model.fragment.internal" else ["c","b"]
        if req.host == "studio.example" and mode in ("denied","unsupported"):
            raise urllib.error.HTTPError(req.full_url, 403 if mode=="denied" else 404, "fixture-secret", {}, None)
        data = dict(data=[dict(id=i) for i in ids])
    else:
        assert req.selector == "/v1/chat/completions"
        if req.host == "model.fragment.internal":
            assert headers["x-fragment-agent"] == "chosen"
        body = json.loads(req.data)
        posts.append((req.host,body))
        model = body["model"]
        if mode=="timeout" and model=="c": raise TimeoutError()
        if mode=="outage" or (mode=="partial" and model=="c"):
            raise urllib.error.HTTPError(req.full_url, 503, "fixture-secret", {}, None)
        data = dict(model=model, choices=[dict(message=dict(content="review "+model))])
        if model=="c":
            if mode=="blank": data["choices"][0]["message"]["content"] = "  "
            if mode=="substitution": data["model"] = "a"
            if mode=="missing": del data["model"]
    return io.BytesIO(json.dumps(data).encode())
urllib.request.urlopen = fake
urllib.request.OpenerDirector.open = lambda self, req, **kw: fake(req, **kw)
def invoke(*args):
    posts.clear()
    status,out,err = run(*args)
    assert "fixture-secret" not in out+err and "hidden" not in out+err
    return status,out+err
code,listing = invoke("--list")
assert code == 0 and not posts, listing
catalog = json.loads(listing)["models"]
assert set(catalog) == {"a","b","c"}
assert {r["alias"] for r in catalog["a"]} == {"one","two"}
assert catalog["c"][0]["select"] == "studio::c"
assert {r["provider"] for r in catalog["b"]} == {"platform","studio"}
for ids in ["one,two","a,one","a,b","platform::b,studio::b","a,hidden::c","a,unknown"]:
    assert invoke("--question","decide","--models",ids)[0] and not posts, ids
def review(ids="a,c", *args):
    return invoke("--models",ids,"--question","decide",*args)
code,out = review()
assert code == 0 and len(posts)==2 and "complete" in out and "review c" in out, out
assert {host for host,body in posts} == {"model.fragment.internal","studio.example"}
assert posts[0][1]["messages"] == posts[1][1]["messages"]
for mode in ["blank","missing","substitution","partial","outage","timeout"]:
    code,out = review("a,c","--synthesis-model","a")
    assert code != 0 and len(posts)==2 and ("failed" if mode=="outage" else "partial") in out, out
    if mode=="substitution": assert "Served a. Status substitution" in out
    if mode=="missing": assert "unverified identity" in out
    if mode=="timeout": assert "timeout" in out
    if mode=="blank": assert "empty reply" in out
mode = "ok"
code,out = review("platform@one::a,studio::c","--synthesis-model","a")
assert code == 0 and len(posts)==3 and "Optional synthesis" in out
assert posts[2][1]["messages"] != posts[0][1]["messages"]
choices[1]["private"] = False
assert review()[0] and not posts
assert review("two,studio::c")[0] == 0 and len(posts)==2
choices[1]["private"] = True
assert invoke("--question", "decide")[0] and not posts
sys.stdin = io.StringIO("write a title")
assert invoke("--models","studio::c","--mode","task")[0] == 0 and len(posts)==1
assert posts[0][1]["messages"][1]["content"] == "write a title"
mode = "denied"
assert review("a,studio::c")[0] and not posts
mode = "unsupported"
assert review("a,studio::c")[0]==0 and len(posts)==2
account["hosts"] = ["elsewhere.example"]
assert review("a,studio::c")[0] and not posts
agent["credentials"] = []
assert review("a,studio::c")[0] and not posts
"#,
    );
}
