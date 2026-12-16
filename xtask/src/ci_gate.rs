//! Master's push is the one gate before the preview (.github/workflows/
//! ci.yml). These run two of its steps, read from the workflows, against a
//! fake `gh` that answers from canned API bodies and applies each call's
//! own `--jq`:
//!
//! - images.yml's `changes` compares a master push with the newest master
//!   commit the workflow passed on, never the push's `before`: a push
//!   whose waiting run a newer one replaced never ran, and its image
//!   change is the newer run's to test (Codex review of #1118).
//! - ci.yml's `master-red` names what failed, and says the preview keeps
//!   its last deploy only when the deploy never started.
//! - ci.yml's `proven` names, for production, master's run of this very
//!   commit that kept its build, whose cell the deploy ships: never
//!   another commit's, nor one whose artifact is gone.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

use crate::ci_caches::step_script;

/// A run's scratch: the fake `gh` on its PATH, the bodies it answers with
/// (`answers/<path with / as _>`), the calls it was asked, and the files a
/// step writes to.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("ci-gate-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("answers")).unwrap();
        let gh = dir.join("bin/gh");
        fs::write(&gh, r#"#!/usr/bin/env bash
set -eu
printf '%s\n' "$*" >> "$ASKED"
args=("$@"); expr=""; path=""
for ((i = 1; i < ${#args[@]}; i++)); do
  case "${args[i]}" in
    --jq) expr=${args[i+1]}; i=$((i + 1)) ;;
    -X | -f) i=$((i + 1)) ;;
    --paginate) ;;
    *) path=${args[i]} ;;
  esac
done
[ "${args[0]}" = api ] || { echo "unexpected: gh $*" >&2; exit 2; }
body=$(cat "$ANSWERS/${path//\//_}" 2> /dev/null) || { echo "HTTP 502: $path" >&2; exit 1; }
if [ -n "$expr" ]; then jq -r "$expr" <<< "$body"; else printf '%s\n' "$body"; fi
"#)
        .unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Command::new("jq").arg("--version").output().is_ok_and(|o| o.status.success()), "the fake gh runs jq, which is not installed");
        Scratch { dir }
    }

    fn answer(&self, path: &str, body: Value) {
        fs::write(self.dir.join("answers").join(path.replace('/', "_")), body.to_string()).unwrap();
    }

    /// `script` run with the fake `gh` and `env`, GITHUB_OUTPUT and
    /// GITHUB_STEP_SUMMARY in the scratch.
    fn run(&self, script: &str, env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new("bash");
        cmd.args(["-c", script])
            .env("PATH", format!("{}:{}", self.dir.join("bin").display(), std::env::var("PATH").unwrap_or_default()))
            .env("ASKED", self.dir.join("asked"))
            .env("ANSWERS", self.dir.join("answers"))
            .env("GITHUB_OUTPUT", self.dir.join("output"))
            .env("GITHUB_STEP_SUMMARY", self.dir.join("summary"))
            .env("GITHUB_REPOSITORY", "owner/repo")
            .env("GITHUB_RUN_ID", "41")
            .env("GITHUB_RUN_ATTEMPT", "1")
            .env("GITHUB_SHA", "c".repeat(40));
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn said(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"]).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", said(&out));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn base_step() -> String {
    step_script("images.yml", "changes", "the newest master commit this workflow passed on")
}

/// Valid, the case the review found: while master's run of A is under
/// way, B changes the bridge and waits, and C, a change to the shell
/// alone, replaces B's waiting run. C's run compares with A, the newest
/// commit the workflow passed on (B never ran), so B's image change is in
/// its diff; the push's `before`, B, would have left it out.
#[test]
fn a_master_push_compares_with_the_newest_commit_its_workflow_passed_on() {
    let repo = Scratch::new("repo");
    let dir = repo.dir.join("git");
    fs::create_dir_all(dir.join("images/bridge")).unwrap();
    fs::create_dir_all(dir.join("cell/shell")).unwrap();
    git(&dir, &["init", "-q"]);
    let commit = |path: &str, text: &str, message: &str| {
        fs::write(dir.join(path), text).unwrap();
        git(&dir, &["add", path]);
        git(&dir, &["commit", "-qm", message]);
        git(&dir, &["rev-parse", "HEAD"])
    };
    let a = commit("images/bridge/engine.rs", "a", "A");
    let b = commit("images/bridge/engine.rs", "b", "B: the bridge");
    let c = commit("cell/shell/shell.js", "c", "C: the shell");

    let s = Scratch::new("base");
    s.answer("repos/owner/repo/actions/runs/41", json!({ "id": 41, "workflow_id": 7 }));
    // as the API lists the workflow's green master pushes, newest first:
    // A's passed, B's was replaced before it ran, C's is this one
    s.answer("repos/owner/repo/actions/workflows/7/runs", json!({ "total_count": 1, "workflow_runs": [{ "id": 40, "head_sha": a, "conclusion": "success" }] }));
    let out = s.run(&base_step(), &[]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(s.read("output").trim(), format!("sha={a}"));
    let asked = s.read("asked");
    for want in ["-f branch=master", "-f event=push", "-f status=success", "-f per_page=1"] {
        assert!(asked.contains(want), "the runs asked for are {want}: {asked}");
    }
    let since = |base: &str| git(&dir, &["diff", "--name-only", &format!("{base}..{c}")]);
    assert!(since(&a).lines().any(|f| f == "images/bridge/engine.rs"), "C's run tests B's bridge change: {}", since(&a));
    assert!(!since(&b).lines().any(|f| f.starts_with("images/")), "the push's `before` would not: {}", since(&b));
}

/// Invalid: with no green master run to name (none listed, one without a
/// commit, a malformed one, or an API that fails), the step fails and names
/// no base, so `changes` fails and every job runs.
#[test]
fn with_no_passed_run_to_name_every_job_runs() {
    for runs in [Some(json!({ "total_count": 0, "workflow_runs": [] })), Some(json!({ "workflow_runs": [{ "id": 40 }] })), Some(json!({ "workflow_runs": [{ "head_sha": "not-a-sha" }] })), None] {
        let s = Scratch::new("none");
        s.answer("repos/owner/repo/actions/runs/41", json!({ "workflow_id": 7 }));
        if let Some(runs) = &runs {
            s.answer("repos/owner/repo/actions/workflows/7/runs", runs.clone());
        }
        let out = s.run(&base_step(), &[]);
        assert!(!out.status.success(), "{runs:?}: {}", said(&out));
        assert!(!s.read("output").contains("sha="), "{runs:?}: {}", s.read("output"));
    }
}

fn red_step() -> String {
    step_script("ci.yml", "master-red", "name what failed")
}

fn jobs(list: &[(&str, &str)]) -> Value {
    json!({ "total_count": list.len(), "jobs": list.iter().map(|(name, conclusion)| json!({ "name": name, "conclusion": conclusion, "html_url": format!("https://example.com/{}", name.replace(' ', "-")) })).collect::<Vec<_>>() })
}

const JOBS: &str = "repos/owner/repo/actions/runs/41/attempts/1/jobs";

/// Valid: a red gate (a shard failed, so `e2e` did, and the deploy never
/// started) names those jobs, and only then says the preview keeps its
/// last deploy. The step is red itself, its annotation naming them.
#[test]
fn a_red_gate_names_what_failed_and_the_preview_it_left() {
    let s = Scratch::new("skipped");
    s.answer(JOBS, jobs(&[("check", "success"), ("e2e shard 3/5", "failure"), ("e2e", "failure"), ("preview-image", "success"), ("deploy", "skipped")]));
    let out = s.run(&red_step(), &[("DEPLOY", "skipped")]);
    assert!(!out.status.success());
    let summary = s.read("summary");
    assert!(summary.starts_with("### Preview not deployed\n"), "{summary}");
    assert!(summary.contains("the preview keeps its last deploy"), "{summary}");
    assert!(summary.contains("- [e2e shard 3/5](https://example.com/e2e-shard-3/5): failure") && summary.contains("- [e2e](https://example.com/e2e): failure"), "{summary}");
    assert!(!summary.contains("[check]") && !summary.contains("[preview-image]"), "{summary}");
    assert!(said(&out).contains("::error title=Preview not deployed::e2e shard 3/5, e2e"), "{}", said(&out));
}

/// Invalid to claim: a deploy that started and did not end green either
/// rolled back to the release before (verified, and failed all the same)
/// or is stuck forward-only with this release live (rollout.rs); a
/// cancelled one, either or neither. None says the preview kept its last
/// deploy: each points at the deploy's log.
#[test]
fn a_deploy_that_started_claims_no_preview() {
    for result in ["failure", "cancelled"] {
        let s = Scratch::new(result);
        s.answer(JOBS, jobs(&[("check", "success"), ("e2e", "success"), ("preview-image", "success"), ("deploy", result)]));
        let out = s.run(&red_step(), &[("DEPLOY", result)]);
        assert!(!out.status.success());
        let summary = s.read("summary");
        assert!(summary.starts_with(&format!("### Preview deploy {result}\n")), "{summary}");
        assert!(!summary.contains("keeps its last deploy"), "{result}: {summary}");
        assert!(summary.contains("rolled back to the release before, or is stuck forward-only") && summary.contains("only its log says which"), "{summary}");
        assert!(summary.contains(&format!("- [deploy](https://example.com/deploy): {result}")), "{summary}");
    }
}

/// Invalid input: when this run's jobs cannot be read, the step still
/// says what it knows of the preview and fails, rather than stopping
/// before its summary.
#[test]
fn an_unread_job_list_still_says_what_the_preview_runs() {
    let s = Scratch::new("unread");
    let out = s.run(&red_step(), &[("DEPLOY", "skipped")]);
    assert!(!out.status.success());
    let summary = s.read("summary");
    assert!(summary.contains("### Preview not deployed") && summary.contains("this run's jobs could not be read"), "{summary}");
}

fn proven_step() -> String {
    step_script("ci.yml", "proven", "find the run that proved this tree")
}

/// A run of this workflow, as the API gives one.
fn run_of(id: u64, head: &str) -> Value {
    json!({
        "id": id, "html_url": format!("https://example.com/runs/{id}"), "run_attempt": 1, "workflow_id": 7,
        "status": "completed", "conclusion": "success", "event": "push",
        "head_branch": "master", "head_sha": head, "head_repository": { "full_name": "owner/repo" },
    })
}

/// A scratch whose API knows this run (41, of `GITHUB_SHA`, all c's, whose
/// tree is all e's) and, as `tested`, the runs that recorded that tree.
fn proven_scratch(name: &str, tested: &[u64]) -> Scratch {
    let s = Scratch::new(name);
    s.answer("repos/owner/repo/actions/runs/41", json!({ "workflow_id": 7 }));
    s.answer(&format!("repos/owner/repo/git/commits/{}", "c".repeat(40)), json!({ "tree": { "sha": "e".repeat(40) } }));
    s.answer("repos/owner/repo/actions/artifacts", json!({ "artifacts": tested.iter().map(|id| json!({ "workflow_run": { "id": id } })).collect::<Vec<_>>() }));
    s
}

/// What the step said it found: (`proven`, `build-run`).
fn proven_outputs(s: &Scratch, out: &Output) -> (String, String) {
    assert!(out.status.success(), "{}", said(out));
    let output = s.read("output");
    let get = |key: &str| output.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).unwrap_or_else(|| panic!("no {key}: {output}")).to_string();
    (get("proven"), get("build-run"))
}

/// Valid: production's push of a commit master's run tested and kept the
/// build of: the deploy ships that run's (`build-run`), asked for by name,
/// and e2e-build need not run.
#[test]
fn production_ships_the_build_master_kept_of_its_commit() {
    let s = proven_scratch("kept", &[]);
    s.answer("repos/owner/repo/actions/workflows/7/runs", json!({ "workflow_runs": [{ "id": 40 }] }));
    s.answer("repos/owner/repo/actions/runs/40", run_of(40, &"c".repeat(40)));
    s.answer("repos/owner/repo/actions/runs/40/artifacts", json!({ "total_count": 1, "artifacts": [{ "name": "e2e-build", "expired": false }] }));
    let out = s.run(&proven_step(), &[("GITHUB_REF", "refs/heads/production")]);
    assert_eq!(proven_outputs(&s, &out), ("true".into(), "40".into()), "{}", said(&out));
    assert!(s.read("asked").contains("actions/runs/40/artifacts -f name=e2e-build"), "{}", s.read("asked"));
}

/// Invalid to ship: on production, a proof whose build is gone (expired,
/// or the API failing to say), or that is another commit's of the same
/// tree, names no build-run: e2e-build builds this commit's. Master's
/// push always builds its own, and asks for no run's artifact; with no
/// proof, nothing is proven and nothing named.
#[test]
fn no_other_commits_build_ships_and_master_builds_its_own() {
    let this = "c".repeat(40);
    let other = "d".repeat(40);
    for (name, kept) in [("expired", Some(json!({ "artifacts": [{ "name": "e2e-build", "expired": true }] }))), ("none-kept", Some(json!({ "artifacts": [] }))), ("api-down", None)] {
        let s = proven_scratch(name, &[]);
        s.answer("repos/owner/repo/actions/workflows/7/runs", json!({ "workflow_runs": [{ "id": 40 }] }));
        s.answer("repos/owner/repo/actions/runs/40", run_of(40, &this));
        if let Some(kept) = kept {
            s.answer("repos/owner/repo/actions/runs/40/artifacts", kept);
        }
        let out = s.run(&proven_step(), &[("GITHUB_REF", "refs/heads/production")]);
        assert_eq!(proven_outputs(&s, &out), ("true".into(), String::new()), "{name}: {}", said(&out));
        assert!(said(&out).contains("e2e-build builds it for the deploy"), "{name}: {}", said(&out));
    }

    // another commit of the same tree proved it: proven, but its build is not this commit's
    let s = proven_scratch("other-commit", &[40]);
    s.answer("repos/owner/repo/actions/workflows/7/runs", json!({ "workflow_runs": [] }));
    s.answer("repos/owner/repo/actions/runs/40", run_of(40, &other));
    s.answer(&format!("repos/owner/repo/git/commits/{other}"), json!({ "tree": { "sha": "e".repeat(40) } }));
    s.answer("repos/owner/repo/actions/runs/40/artifacts", json!({ "artifacts": [{ "name": "e2e-build", "expired": false }] }));
    let out = s.run(&proven_step(), &[("GITHUB_REF", "refs/heads/production")]);
    assert_eq!(proven_outputs(&s, &out), ("true".into(), String::new()), "{}", said(&out));
    assert!(!s.read("asked").contains("/artifacts -f name=e2e-build"), "{}", s.read("asked"));

    for head in [&this, &other] {
        let s = proven_scratch("master", &[40]);
        s.answer("repos/owner/repo/actions/runs/40", run_of(40, head));
        s.answer(&format!("repos/owner/repo/git/commits/{other}"), json!({ "tree": { "sha": "e".repeat(40) } }));
        s.answer("repos/owner/repo/actions/runs/40/artifacts", json!({ "artifacts": [{ "name": "e2e-build", "expired": false }] }));
        let out = s.run(&proven_step(), &[("GITHUB_REF", "refs/heads/master")]);
        assert_eq!(proven_outputs(&s, &out), ("true".into(), String::new()), "{}", said(&out));
        assert!(!s.read("asked").contains("/artifacts -f name=e2e-build"), "{}", s.read("asked"));
    }

    let s = proven_scratch("unproven", &[]);
    s.answer("repos/owner/repo/actions/workflows/7/runs", json!({ "workflow_runs": [] }));
    let out = s.run(&proven_step(), &[("GITHUB_REF", "refs/heads/production")]);
    assert_eq!(proven_outputs(&s, &out), ("false".into(), String::new()), "{}", said(&out));
    assert!(said(&out).contains("testing it first"), "{}", said(&out));
}
