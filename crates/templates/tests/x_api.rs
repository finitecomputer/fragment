//! Exercise the bundled X helper against a thread where the target is itself a reply.
#![cfg(unix)]

use std::process::Command;

#[test]
fn direct_replies_match_the_requested_parent_before_limiting() {
    let helper = "../../templates/skills/skills/social-media/x-api-finite/x-api.py";
    let script = r#"
import contextlib, importlib.util, io, sys

spec = importlib.util.spec_from_file_location("x_api", sys.argv[1])
x = importlib.util.module_from_spec(spec)
spec.loader.exec_module(x)

def api_get(path, params):
    if path.startswith("/tweets/") and path != "/tweets/search/recent":
        return {"data": {"conversation_id": "10"}}
    assert path == "/tweets/search/recent"
    assert params["query"] == "conversation_id:10"
    return {"data": [
        {"id": "10", "text": "root"},
        {"id": "20", "text": "source", "referenced_tweets": [{"type": "replied_to", "id": "10"}]},
        {"id": "30", "text": "nested", "referenced_tweets": [{"type": "replied_to", "id": "40"}]},
        {"id": "31", "text": "quote", "referenced_tweets": [{"type": "quoted", "id": "20"}]},
        {"id": "40", "text": "first", "referenced_tweets": [
            {"type": "quoted", "id": "99"}, {"type": "replied_to", "id": "20"}]},
        {"id": "41", "text": "second", "referenced_tweets": [{"type": "replied_to", "id": "20"}]},
    ]}

x.api_get = api_get
def run(target, *options):
    args = x.build_parser().parse_args(["conversation", target, *options])
    with contextlib.redirect_stdout(io.StringIO()) as out:
        x.cmd_conversation(args)
    return out.getvalue().splitlines()

posts = {"root", "source", "nested", "quote", "first", "second"}
assert posts.intersection(run("20")) == posts
assert posts.intersection(run("20", "--limit", "1")) == {"root"}
assert posts.intersection(run("https://x.com/example/status/20", "--direct")) == {"first", "second"}
assert posts.intersection(run("20", "--direct", "--limit", "1")) == {"first"}
assert "_No posts returned._" in run("41", "--direct")
"#;
    let result = Command::new("python3")
        .args(["-I", "-B", "-c", script, helper])
        .output()
        .expect("python3 must run");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
