//! A checkout owns a deployment. A run owns a person and that person's data.
//! Publish a replacement only after provisioning it. Journal every unfinished
//! run before touching the network so a later invocation can finish cleanup.
mod resources;
use super::{devstack, load, names, pinned_images, pinned_only, Deployment};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const USAGE: &str = "cargo xtask scenario
  up calendar [--on preview] [--config <dev.jsonc>] [--attach <branch> --release <commit>]
  status | paths | open [--capture <png>]
  reset --run <id> | sync --run <id> | down --run <id>
  run calendar (--capture <png> | --exec <trusted-program>) [--dir <skill-directory>] [same deployment options as up]
  run calendar --on local|box --exec <trusted-program>  (replay the built release in cell/build)
  run calendar --team --exec <trusted-program> [preview deployment options]
  skill --run <id> --dir <skill-directory>
  clean
  teardown --branch <managed-name> [--dry-run]    after down, irreversible
  --checkout <path> targets another trusted Fragment worktree. A deployment
  runs its code with the dev account token.
up reuses this worktree's run. reset replaces its person. down removes only
that run. clean retries interrupted run cleanup. An attached branch is never
deployed to or torn down. Set CHROME_BIN to an isolated launcher for open/run.";

#[derive(Default)]
struct Args {
    action: String,
    config: Option<PathBuf>,
    attach: Option<String>,
    release: Option<String>,
    run: Option<String>,
    capture: Option<PathBuf>,
    program: Option<PathBuf>,
    skill: Option<PathBuf>,
    checkout: Option<PathBuf>,
    branch: Option<String>,
    dry: bool,
    target: Option<String>,
    team: bool,
}

fn parse(args: &[String]) -> Result<Args> {
    let mut it = args.iter();
    let action = it.next().context(USAGE)?.clone();
    let start = matches!(action.as_str(), "up" | "run");
    let change = matches!(action.as_str(), "reset" | "sync" | "down" | "skill");
    ensure!(start || change || matches!(action.as_str(), "open" | "status" | "paths" | "clean" | "teardown"), "{USAGE}");
    if start {
        ensure!(it.next().map(String::as_str) == Some("calendar"), "{USAGE}");
    }
    let mut out = Args { action, ..Default::default() };
    while let Some(flag) = it.next() {
        if flag == "--team" && out.action == "run" && !out.team {
            out.team = true;
            continue;
        }
        if flag == "--dry-run" && out.action == "teardown" && !out.dry {
            out.dry = true;
            continue;
        }
        let value = it.next().filter(|v| !v.starts_with("--")).context(USAGE)?;
        match flag.as_str() {
            "--branch" if out.action == "teardown" && out.branch.is_none() => out.branch = Some(value.clone()),
            "--checkout" if out.checkout.is_none() => out.checkout = Some(value.into()),
            "--dir" if matches!(out.action.as_str(), "skill" | "run") && out.skill.is_none() => out.skill = Some(value.into()),
            "--on" if start && out.target.is_none() && matches!(value.as_str(), "box" | "local" | "preview") => out.target = Some(value.clone()),
            "--config" if start && out.config.is_none() => out.config = Some(value.into()),
            "--attach" if start && out.attach.is_none() && devstack::valid_branch(value) && !matches!(value.as_str(), "preview" | "production") => out.attach = Some(value.clone()),
            "--release" if start && out.release.is_none() && fragment_core::release::valid(value) => out.release = Some(value.clone()),
            "--run" if change && out.run.is_none() => out.run = Some(value.clone()),
            "--exec" if out.action == "run" && out.program.is_none() => out.program = Some(value.into()),
            "--capture" if matches!(out.action.as_str(), "open" | "run") && out.capture.is_none() => out.capture = Some(value.into()),
            _ => bail!("{USAGE}"),
        }
    }
    if matches!(out.target.as_deref(), Some("box" | "local")) {
        ensure!(
            out.program.is_some() && out.checkout.is_none() && out.config.is_none() && out.attach.is_none() && out.skill.is_none() && !out.team,
            "use run calendar --on box|local --exec <program>"
        );
    }
    ensure!(!out.team || (out.program.is_some() && out.skill.is_none()), "use --team with --exec");
    ensure!((out.action == "teardown") == out.branch.is_some(), "{USAGE}");
    ensure!(out.action != "skill" || out.skill.is_some(), "{USAGE}");
    ensure!(
        out.attach.is_some() == out.release.is_some() && change == out.run.is_some() && (out.action != "run" || out.capture.is_some() != out.program.is_some()),
        "{USAGE}"
    );
    Ok(out)
}

fn private(dir: &Path) -> Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    ensure!(meta.is_dir() && meta.permissions().mode() & 0o077 == 0, "expected a private directory at {}", dir.display());
    Ok(())
}

fn write(file: &Path, data: &[u8]) -> Result<()> {
    let temp = file.with_extension(format!("{}.tmp", devstack::random_hex(8)));
    let mut f = File::options().write(true).create_new(true).mode(0o600).open(&temp)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(temp, file)?;
    Ok(())
}

fn lock(path: &Path) -> Result<File> {
    let f = File::options().read(true).write(true).create(true).truncate(false).mode(0o600).open(path)?;
    f.try_lock().context("a scenario command is already using this environment")?;
    Ok(f)
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git").current_dir(root).args(args).output()?;
    ensure!(out.status.success(), "could not identify scenario source with git {}", args[0]);
    Ok(out.stdout)
}

fn source(root: &Path) -> Result<String> {
    if let Some(commit) = crate::build::checkout_commit_at(root) {
        return Ok(commit);
    }
    let head = String::from_utf8(git(root, &["rev-parse", "HEAD"])?)?;
    Ok(format!(
        "sha256:{}",
        changed(root, head.trim(), &[])?.context("dirty checkout has no fingerprintable changes")?
    ))
}

fn changed(root: &Path, base: &str, inputs: &[&str]) -> Result<Option<String>> {
    // Hash actual working bytes, including untracked inputs, mode changes,
    // symlink targets and deletions. Never stage the user's working tree.
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(base);
    digest.update(b"\n");
    let mut tracked = vec!["diff", "--no-renames", "--name-only", "-z", base, "--"];
    let mut others = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
    tracked.extend_from_slice(inputs);
    others.extend_from_slice(inputs);
    let mut paths = git(root, &tracked)?;
    paths.extend(git(root, &others)?);
    if paths.is_empty() {
        return Ok(None);
    }
    for path in paths.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let file = root.join(std::str::from_utf8(path)?);
        digest.update((path.len() as u64).to_le_bytes());
        digest.update(path);
        let meta = match fs::symlink_metadata(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                digest.update([0]);
                continue;
            }
            other => other?,
        };
        digest.update(meta.permissions().mode().to_le_bytes());
        if meta.is_symlink() {
            digest.update(fragment_core::blob::sha256_hex(fs::read_link(file)?.as_os_str().as_encoded_bytes()));
        } else {
            ensure!(meta.is_file(), "cannot fingerprint {}", file.display());
            let mut sha = Sha256::new();
            std::io::copy(&mut File::open(file)?, &mut sha)?;
            digest.update(sha.finalize());
        }
    }
    Ok(Some(format!("{:x}", digest.finalize())))
}

fn live(host: &str) -> Result<String> {
    releases(host, None)
}

fn releases(host: &str, retry: Option<&State>) -> Result<String> {
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()?;
    let mut release = None;
    for path in ["objects", "admin"] {
        let response = client.get(format!("https://{host}/healthz/{path}")).send()?.error_for_status()?;
        let header = response.headers().get("x-fragment-deploy").context("missing release")?.to_str()?.to_owned();
        let body: Value = response.json()?;
        let objects = body["objects"].as_object().context("missing object health")?;
        ensure!(
            fragment_core::release::valid(&header)
                && body["release"] == header
                && !objects.is_empty()
                && objects.values().all(|o| o["release"] == header)
                && match retry {
                    Some(state) => state.accepts_retry(&header),
                    None => release.as_ref().is_none_or(|prior| prior == &header),
                },
            "inconsistent Worker releases at {host}"
        );
        release.get_or_insert(header);
    }
    release.context("missing release")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    root: PathBuf,
    branch: String,
    config: PathBuf,
    config_hash: String,
    attached: bool,
    release: String,
    source: String,
    // Saved before deploy can mutate Cloudflare. A retry may see either the
    // last verified release or this attempt. Never reuse an unverified build.
    #[serde(default)]
    deploying: Option<String>,
    active: Option<String>,
    pending: Vec<String>,
    #[serde(default)]
    owned: Option<resources::Inventory>,
    #[serde(default)]
    retiring: bool,
    #[serde(default)]
    hermes_base: Option<String>,
    #[serde(default)]
    hermes_pin: Option<String>,
}

impl State {
    fn can_retire(&self, branch: &str, dry: bool) -> Result<()> {
        ensure!(
            !self.attached && self.branch == branch && self.owned.is_some(),
            "teardown requires this checkout's managed branch"
        );
        ensure!(
            dry || (self.active.is_none() && self.pending.is_empty()),
            "first use down --run <id> or clean to retire the test data"
        );
        Ok(())
    }

    fn accepts_retry(&self, release: &str) -> bool {
        self.release == release
            || self
                .deploying
                .as_ref()
                .is_some_and(|expected| expected == release || (expected.ends_with("-dirty-") && release.strip_prefix(expected).is_some_and(|s| s.parse::<u64>().is_ok())))
    }

    fn require_run(&self, expected: &str) -> Result<()> {
        ensure!(self.active.as_deref() == Some(expected), "stale run id. Check cargo xtask scenario status");
        Ok(())
    }

    fn publish(&mut self, run: String) {
        self.pending.retain(|id| *id != run);
        if let Some(old) = self.active.replace(run) {
            self.pending.push(old);
        }
    }

    fn validate(&self, root: &Path) -> Result<()> {
        ensure!(
            self.root == root && devstack::valid_branch(&self.branch) && !matches!(self.branch.as_str(), "preview" | "production"),
            "wrong scenario owner or branch"
        );
        ensure!(self.attached || (self.branch.starts_with("sc-") && self.branch.len() == 15), "invalid managed branch");
        for id in self.pending.iter().chain(&self.active) {
            ensure!(id.len() == 10 && id.bytes().all(|b| b.is_ascii_hexdigit()), "invalid run id");
        }
        ensure!(self.active.as_ref().is_none_or(|id| !self.pending.contains(id)), "an active run cannot be swept");
        Ok(())
    }
}

// The existing image command writes the deploy config entry in its summary.
fn image_reference(report: &str, account: &str) -> Result<String> {
    let entry = report.lines().find(|line| line.starts_with("\"hermes\":")).context("no Hermes image in build report")?;
    let parsed: Value = serde_json::from_str(&format!("{{{}}}", entry.trim_end_matches(',')))?;
    let pin = parsed["hermes"]["image"].as_str().context("no digest in image report")?;
    ensure!(super::pinned_ok(pin, account) && pin.contains("/fragment-scenario-hermes@"), "invalid scenario image");
    Ok(pin.to_owned())
}

struct Environment {
    dir: PathBuf,
    state: State,
    deployment: Deployment,
    // The deployer and runner inherit this lock on stdin. An interrupted
    // parent must not let a new invocation sweep a child still seeding.
    guard: File,
}

impl Environment {
    fn save(&self) -> Result<()> {
        write(&self.dir.join("state.json"), &serde_json::to_vec(&self.state)?)
    }

    fn host(&self) -> Result<String> {
        Ok(names(&self.deployment, Some(&self.state.branch))?.platform_host)
    }

    fn verify(&self) -> Result<()> {
        ensure!(live(&self.host()?)? == self.state.release, "the deployment changed. Refusing to reuse another release");
        Ok(())
    }

    // A checkout without computers (e.g. a native calendar) never touches
    // Docker. Skills installed in the profile are outside the image inputs.
    fn deploy_config(&self) -> Result<(PathBuf, Option<String>)> {
        let Some(base) = &self.state.hermes_base else {
            return Ok((self.state.config.clone(), None));
        };
        let inputs = crate::image::by_name("hermes").context("missing Hermes image definition")?.inputs;
        let Some(key) = changed(&self.state.root, base, inputs)? else {
            return Ok((self.state.config.clone(), None));
        };
        let account = &self.deployment.account_id;
        let cache = self.dir.join("images");
        private(&cache)?;
        let file = cache.join(&key);
        let pin = if file.try_exists()? {
            fs::read_to_string(&file)?
        } else {
            let summary = cache.join(format!("{}.summary", devstack::random_hex(8)));
            // Keep all BuildKit and disk diagnostics off the manifest stream.
            let status = Command::new(std::env::current_exe()?)
                .current_dir(&self.state.root)
                .env("CARGO_MANIFEST_DIR", self.state.root.join("xtask"))
                .env("CLOUDFLARE_ACCOUNT_ID", account)
                .args(["image", "push", "hermes", "--repository", "fragment-scenario-hermes", "--tag", &key, "--summary"])
                .arg(&summary)
                .stdin(self.guard.try_clone()?)
                .stdout(Stdio::from(std::io::stderr()))
                .status()?;
            ensure!(status.success(), "Hermes image push failed");
            let report = fs::read_to_string(&summary)?;
            fs::remove_file(summary)?;
            let reference = image_reference(&report, account)?;
            ensure!(changed(&self.state.root, base, inputs)?.as_ref() == Some(&key), "Hermes inputs changed during the build");
            write(&file, reference.as_bytes())?;
            reference
        };
        ensure!(super::pinned_ok(&pin, account), "invalid cached Hermes image");
        let mut config = super::read_json(&self.state.config)?;
        config["computers"]["images"]["hermes"] = json!({"image":pin});
        let path = self.dir.join("image.json");
        write(&path, &serde_json::to_vec(&config)?)?;
        Ok((path, Some(pin)))
    }

    fn sync(&mut self) -> Result<()> {
        ensure!(!self.state.attached, "an attached deployment is read-only. Sync a managed deployment instead");
        let root = &self.state.root;
        let fingerprint = source(root)?;
        let initial = self.state.release.is_empty();
        let retry = self.state.deploying.is_some();
        if !initial {
            if retry {
                releases(&self.host()?, Some(&self.state))?;
            } else {
                self.verify()?;
            }
            if !retry && self.state.source == fingerprint {
                return Ok(());
            }
        }
        let api = crate::cloudflare::Api::from_env(&self.deployment.account_id)?;
        let names = names(&self.deployment, Some(&self.state.branch))?;
        let containers = self.deployment.computers.is_some() || self.deployment.doors.is_some();
        let before = resources::inventory(&api, &names, containers)?;
        resources::reconcile(self.state.owned.as_ref().context("missing resource record")?, &before, initial, retry)?;
        self.state.owned = Some(before);
        self.save()?;
        let (config, pin) = self.deploy_config()?;
        let head = super::short_commit(root, "HEAD")?;
        self.state.deploying = Some(if fingerprint.starts_with("sha256:") { format!("{head}-dirty-") } else { head.clone() });
        self.save()?;
        // A different checkout may predate scenario. Compile its own deployer,
        // including its own static assets, without exposing credentials to Cargo.
        // Compile even when called via the shortcut: an already running
        // xtask can have yesterday's shell assets compiled into it.
        let mut cmd = {
            crate::run(devstack::outside_cargo("cargo").current_dir(root).env_remove("CLOUDFLARE_API_TOKEN").args([
                "build",
                "--quiet",
                "--locked",
                "--target-dir",
                "target",
                "-p",
                "xtask",
            ]))?;
            Command::new(root.join("target/debug/xtask"))
        };
        cmd.current_dir(root).env_remove("CARGO_MANIFEST_DIR");
        cmd.stdin(self.guard.try_clone()?);
        cmd.arg("deploy").arg("--config").arg(&config).arg("--branch").arg(&self.state.branch).arg("--pinned-only");
        if !fingerprint.starts_with("sha256:") && devstack::built::release_from(&root.join("cell/build"), &fingerprint).is_ok() {
            cmd.arg("--no-build");
        }
        // Use the deployer's normal release build, checks, rollout and rollback.
        // Keep stdout machine-readable even on the first (cold) invocation.
        let status = cmd.stdout(Stdio::from(std::io::stderr())).status()?;
        let inventory = resources::inventory(&api, &names, containers)?;
        resources::reconcile(self.state.owned.as_ref().context("missing inventory")?, &inventory, initial, true)?;
        self.state.owned = Some(inventory);
        self.save()?;
        ensure!(status.success(), "branch deployment failed");
        let release = live(&self.host()?)?;
        ensure!(
            source(root)? == fingerprint
                && if fingerprint.starts_with("sha256:") {
                    release.starts_with(&format!("{head}-dirty-"))
                } else {
                    release == head
                },
            "source or release changed during deployment"
        );
        self.deployment = settings(&config, &self.state.branch)?;
        self.state.hermes_pin = pin;
        self.state.deploying = None;
        self.state.source = fingerprint;
        self.state.release = release;
        self.save()
    }

    fn invoke(&self, action: &str, id: &str) -> Result<()> {
        self.invoke_with_skill(action, id, None)
    }

    fn invoke_with_skill(&self, action: &str, id: &str, skill: Option<&Path>) -> Result<()> {
        let binaries = devstack::repo_root().join("target/scenario-tools");
        let mut command = Command::new(binaries.join("fragment-e2e"));
        if let Some(path) = skill {
            command.env("FRAGMENT_SCENARIO_SKILL", path.canonicalize()?);
        } else {
            command.env_remove("FRAGMENT_SCENARIO_SKILL");
        }
        command
            .arg("scenario")
            .arg(action)
            .arg(self.dir.join(id))
            .arg(id)
            .arg(&self.state.release)
            .arg("--hosted")
            .arg("--zone")
            .arg(self.deployment.zone.as_deref().context("missing zone")?)
            .arg("--branch")
            .arg(&self.state.branch)
            .arg("--max-paid-calls")
            .arg("0")
            .arg("--secret-file")
            .arg(super::expand(self.deployment.test_secret_file.as_deref().context("missing test secret")?))
            .env("FRAGMENT_BIN", binaries.join("fragment"))
            .env_remove("CLOUDFLARE_API_TOKEN")
            .stdout(Stdio::from(std::io::stderr()));
        if action != "open" {
            command.stdin(self.guard.try_clone()?);
        }
        ensure!(command.status()?.success(), "scenario {action} failed for run {id}");
        Ok(())
    }

    fn manifest(&self, id: &str) -> Result<Value> {
        let mut facts: Value = serde_json::from_slice(&fs::read(self.dir.join(id).join("facts.json"))?)?;
        ensure!(facts["run"] == id && facts["platform"] == format!("https://{}", self.host()?), "wrong run directory");
        facts["version"] = json!(1);
        facts["scenario"] = json!("calendar");
        facts["target"] = json!("preview");
        facts["branch"] = json!(self.state.branch);
        facts["release"] = json!(self.state.release);
        facts["source"] = json!(self.state.source);
        facts["attached"] = json!(self.state.attached);
        facts["images"] = json!(pinned_images(&self.deployment).iter().filter_map(|p| p.split_once('@').map(|(_, d)| d)).collect::<Vec<_>>());
        facts["providers"] = json!({"sign_in":"test","calendar":"native","paid_calls":0});
        Ok(facts)
    }

    fn paths(&self, id: &str) -> Value {
        let dir = self.dir.join(id);
        let mut paths = json!({"run":id,"cli_home":dir.join("cli"),"storage_state":dir.join("storage.json")});
        if dir.join("viewer.json").is_file() {
            paths["viewer"] = json!({"cli_home":dir.join("viewer"),"storage_state":dir.join("viewer.json")});
        }
        paths
    }

    // Keep the lock and the pending run until the consumer has finished.
    // Only trusted local programs should receive a disposable person's credentials.
    fn consume(&self, id: &str, manifest: &Value, program: &Path) -> Result<()> {
        let dir = self.dir.join(id);
        let public = dir.join("scenario.json");
        let private = dir.join("paths.json");
        write(&public, &serde_json::to_vec(manifest)?)?;
        write(&private, &serde_json::to_vec(&self.paths(id))?)?;
        let status = Command::new(program.canonicalize().context("cannot resolve scenario program")?)
            .env("FRAGMENT_SCENARIO", public)
            .env("FRAGMENT_SCENARIO_PATHS", private)
            .env_remove("CLOUDFLARE_API_TOKEN")
            .stdin(self.guard.try_clone()?)
            .stdout(Stdio::from(std::io::stderr()))
            .status()?;
        ensure!(status.success(), "scenario program exited with {status}");
        self.verify()
    }

    fn clean(&mut self) -> Result<()> {
        while let Some(id) = self.state.pending.last().cloned() {
            let dir = self.dir.join(&id);
            if dir.try_exists()? {
                self.invoke("sweep", &id).context("run is still recorded. Retry with scenario clean")?;
                fs::remove_dir_all(dir)?;
            }
            self.state.pending.pop();
            self.save()?;
        }
        Ok(())
    }

    fn seed(&mut self) -> Result<String> {
        let id = devstack::random_hex(5);
        let dir = self.dir.join(&id);
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        self.state.pending.push(id.clone());
        self.save()?;
        self.invoke("seed", &id)?;
        Ok(id)
    }

    fn capture(&self, id: &str, path: &Path) -> Result<()> {
        self.invoke("capture", id)?;
        let mut out = File::options().write(true).create_new(true).mode(0o600).open(path)?;
        std::io::copy(&mut File::open(self.dir.join(id).join("calendar.png"))?, &mut out)?;
        Ok(())
    }
}

fn config_hash(config: &Path) -> Result<String> {
    Ok(fragment_core::blob::sha256_hex(&fs::read(config)?))
}

fn settings(config: &Path, branch: &str) -> Result<Deployment> {
    let d = load(config)?;
    names(&d, Some(branch))?;
    pinned_only(&d)?;
    ensure!(
        d.stripe.is_none() && d.migrations.is_none() && d.dns_token_file.is_none(),
        "use a dedicated dev config without Stripe, migration or DNS credentials"
    );
    let zone = d.zone.as_deref().context("a branch config needs a zone")?;
    ensure!(
        zone.contains('.')
            && zone
                .split('.')
                .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')),
        "invalid preview zone"
    );
    Ok(d)
}

fn start(root: &Path, dir: &Path, args: &Args, guard: File) -> Result<Environment> {
    let config = args.config.as_ref().context("first use needs --config <dev.jsonc>")?.canonicalize()?;
    let branch = args.attach.clone().unwrap_or_else(|| format!("sc-{}", devstack::random_hex(6)));
    let mut deployment = settings(&config, &branch)?;
    let (config, release, source) = if let Some(release) = &args.release {
        ensure!(
            release.len() >= 12 && release.bytes().all(|b| b.is_ascii_hexdigit()),
            "attach needs the deployed clean commit"
        );
        let commit = String::from_utf8(git(root, &["rev-parse", "--verify", &format!("{release}^{{commit}}")])?)?;
        let id = super::short_commit(root, commit.trim())?;
        super::read_test_secret(deployment.test_secret_file.as_deref().context("attach requires test_secret_file")?)?;
        (config, id, commit.trim().to_owned())
    } else {
        ensure!(
            root.join("templates/calendar").is_dir(),
            "this checkout lacks Calendar. Use a worktree containing the template or attach its deployed release"
        );
        let api = crate::cloudflare::Api::from_env(&deployment.account_id)?;
        let names = names(&deployment, Some(&branch))?;
        ensure!(resources::inventory(&api, &names, false)?.is_empty(), "scenario name already in use");
        let mut value = super::read_json(&config)?;
        let secret = dir.join("test.secret");
        write(&secret, devstack::random_hex(32).as_bytes())?;
        value["test_secret_file"] = json!(secret);
        let copy = dir.join("dev.json");
        write(&copy, &serde_json::to_vec(&value)?)?;
        deployment = settings(&copy, &branch)?;
        (copy, String::new(), String::new())
    };
    // The dev pin is the baseline. Include committed branch edits and
    // uncommitted changes since the branch forked, even on first use.
    let hermes_base = if args.attach.is_none() && deployment.computers.as_ref().is_some_and(|c| c.images.contains_key("hermes")) {
        let fork = git(root, &["merge-base", "HEAD", "origin/master"]).or_else(|_| git(root, &["rev-parse", "HEAD"]))?;
        Some(String::from_utf8(fork)?.trim().to_owned())
    } else {
        None
    };
    let state = State {
        hermes_base,
        hermes_pin: None,
        root: root.to_owned(),
        branch,
        config_hash: config_hash(&config)?,
        config,
        attached: args.attach.is_some(),
        retiring: false,
        owned: args.attach.is_none().then(resources::Inventory::new),
        source,
        release,
        deploying: None,
        active: None,
        pending: vec![],
    };
    Ok(Environment {
        dir: dir.to_owned(),
        state,
        deployment,
        guard,
    })
}

fn resume(root: &Path, dir: &Path, args: &Args, bytes: &[u8], guard: File) -> Result<Environment> {
    let state: State = serde_json::from_slice(bytes)?;
    state.validate(root)?;
    ensure!(config_hash(&state.config)? == state.config_hash, "the saved dev config changed");
    if let Some(config) = &args.config {
        if state.attached {
            ensure!(config.canonicalize()? == state.config, "different deployment config");
        } else {
            let mut requested = super::read_json(config)?;
            let saved = super::read_json(&state.config)?;
            requested["test_secret_file"] = saved["test_secret_file"].clone();
            ensure!(requested == saved, "different deployment config");
        }
    }
    if let Some(branch) = &args.attach {
        ensure!(
            state.attached && branch == &state.branch && args.release.as_ref().is_some_and(|id| id == &state.release || id == &state.source),
            "another deployment is attached"
        );
    }
    if let Some(id) = &args.run {
        state.require_run(id)?;
    }
    let mut deployment = settings(&state.config, &state.branch)?;
    if let Some(pin) = &state.hermes_pin {
        ensure!(!state.attached && super::pinned_ok(pin, &deployment.account_id), "invalid scenario pin");
        let images = &mut deployment.computers.as_mut().context("missing computer config")?.images;
        images.insert("hermes".into(), super::Image::Pinned(super::Pinned { image: pin.clone() }));
    }
    Ok(Environment {
        dir: dir.to_owned(),
        state,
        deployment,
        guard,
    })
}

// Freeze the tool pair for a warm run. Invoking Cargo here on every retake
// waits for even unrelated builds holding the checkout's target lock.
fn tools(root: &Path, refresh: bool) -> Result<()> {
    let dir = root.join("target/scenario-tools");
    fs::create_dir_all(&dir)?;
    let guard = File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("build.lock"))?;
    guard.lock()?;
    let bins = ["fragment", "fragment-e2e"];
    let stamp = dir.join("runner");
    // Cargo replaces xtask during unrelated test builds. Refresh the
    // protocol when its implementation changes, never on a binary mtime.
    let version = fragment_core::blob::sha256_hex(&[fs::read(root.join("crates/e2e/src/hosted/scenario.rs"))?, fs::read(root.join("crates/e2e/src/main.rs"))?].concat());
    if !refresh && fs::read_to_string(&stamp).ok().as_ref() == Some(&version) && bins.iter().all(|name| dir.join(name).is_file()) {
        return Ok(());
    }
    crate::run(devstack::outside_cargo("cargo").current_dir(root).env_remove("CLOUDFLARE_API_TOKEN").args([
        "build",
        "--quiet",
        "--locked",
        "--target-dir",
        "target",
        "-p",
        "fragment-e2e",
        "-p",
        "fragment-cli",
    ]))?;
    for bin in bins {
        let tmp = dir.join(devstack::random_hex(8));
        fs::hard_link(root.join("target/debug").join(bin), &tmp)?;
        fs::rename(&tmp, dir.join(bin))?;
        if tmp.try_exists()? {
            fs::remove_file(tmp)?;
        }
    }
    write(&stamp, version.as_bytes())?;
    Ok(())
}

fn execute(env: &mut Environment, args: &Args) -> Result<Value> {
    let active = env.state.active.clone();
    let current = || active.as_deref().context("no active run. Use scenario up calendar");
    match args.action.as_str() {
        "status" => {
            return Ok(json!({"version":1,"branch":env.state.branch,"release":env.state.release,"attached":env.state.attached,
            "active":active,"pending":env.state.pending}))
        }
        "paths" => {
            return Ok(env.paths(current()?));
        }
        _ => (),
    }
    if let Some(branch) = &args.branch {
        env.state.can_retire(branch, args.dry)?;
        let api = crate::cloudflare::Api::from_env(&env.deployment.account_id)?;
        let names = names(&env.deployment, Some(branch))?;
        if !args.dry {
            env.state.retiring = true;
            env.save()?;
        }
        let count = resources::teardown(
            &api,
            &names,
            env.state.owned.as_ref().context("missing resource record")?,
            args.dry,
            env.deployment.computers.is_some() || env.deployment.doors.is_some(),
        )?;
        return Ok(json!({"branch":branch,"resources":count,"destroyed":!args.dry,"verified":true}));
    }
    ensure!(!env.state.retiring, "teardown in progress. Retry teardown --branch {}", env.state.branch);
    if let Some(path) = &args.capture {
        ensure!(!path.try_exists()?, "capture already exists: {}", path.display());
    }
    let cleaning = matches!(args.action.as_str(), "clean" | "down");
    if args.action == "clean" && env.state.pending.is_empty() {
        return Ok(json!({"pending":[]}));
    }
    let before = env.state.source.clone();
    if args.action == "sync" || (!env.state.attached && env.state.active.is_none() && matches!(args.action.as_str(), "up" | "run")) {
        env.sync()?;
    } else if !cleaning {
        env.verify()?;
        if !env.state.attached && matches!(args.action.as_str(), "up" | "run" | "reset") {
            ensure!(
                env.state.deploying.is_none() && env.state.source == source(&env.state.root)?,
                "local code changed. Use scenario sync --run {}",
                current()?
            );
        }
    }
    tools(
        &devstack::repo_root(),
        before != env.state.source && env.state.root == devstack::repo_root().canonicalize()?,
    )?;
    env.clean()?;
    match args.action.as_str() {
        "clean" => return Ok(json!({"pending":env.state.pending})),
        "down" => {
            env.state.pending.push(current()?.to_owned());
            env.state.active = None;
            env.save()?;
            env.clean()?;
            return Ok(json!({"removed":current()?,"branch":env.state.branch,"deployment":"retained"}));
        }
        "run" => {
            let result = (|| {
                let id = env.seed()?;
                if args.skill.is_some() {
                    env.invoke_with_skill("skill", &id, args.skill.as_deref())?;
                }
                if args.team {
                    env.invoke("team", &id)?;
                }
                let mut evidence = env.manifest(&id)?;
                if args.team {
                    ensure!(evidence["people"]["viewer"]["id"].is_string(), "missing viewer");
                    evidence["providers"]["google_calendar"] = json!("simulated_events_list");
                    evidence["checks"] = json!({"hidden_before_share":true,"viewer_read":true,"viewer_write_denied":true,"imported_all_day":true});
                }
                if let Some(program) = &args.program {
                    evidence["disposable"] = json!(true);
                    env.consume(&id, &evidence, program)?;
                } else {
                    env.capture(&id, args.capture.as_deref().context(USAGE)?)?;
                    evidence["capture"] = json!(args.capture);
                }
                evidence["cleaned"] = json!(true);
                Ok(evidence)
            })();
            env.clean()?;
            return result;
        }
        "reset" | "up" if args.action == "reset" || active.is_none() => {
            let id = env.seed()?;
            let manifest = env.manifest(&id)?;
            env.state.publish(id);
            env.save()?;
            env.clean()?;
            return Ok(manifest);
        }
        "skill" => env.invoke_with_skill("skill", current()?, args.skill.as_deref())?,
        "open" => match &args.capture {
            Some(path) => env.capture(current()?, path)?,
            None => env.invoke("open", current()?)?,
        },
        "up" | "sync" => {
            env.invoke("check", current()?)?;
        }
        _ => bail!("{USAGE}"),
    }
    env.manifest(current()?)
}

// Local and self-hosted runs never acquire the preview lease or read its
// config. Remove only the unique directory we created, including on error.
fn disposable(root: &Path, target: &str, program: &Path) -> Result<()> {
    let program = program.canonicalize()?;
    let bin = root.join("target/scenario-tools");
    let source = devstack::built::release(&root.join("cell/build"))?
        .made_from
        .context("use a commit-pinned release for a disposable node")?;
    ensure!(source.len() == 40 && source.bytes().all(|b| b.is_ascii_hexdigit()), "invalid release commit");
    eprintln!("Replaying cell/build from {source}. Unbuilt worktree edits are excluded.");
    tools(root, false)?;
    let e2e = bin.join("fragment-e2e");
    let configure = |command: &mut Command| {
        command
            .env("FRAGMENT_BIN", bin.join("fragment"))
            .env("FRAGMENT_SCENARIO_SOURCE", &source)
            .env_remove("FRAGMENT_E2E_RUNTIME")
            .env_remove("CLOUDFLARE_API_TOKEN")
            .env_remove("FRAGMENT_E2E_CODESTORE");
    };
    if target == "box" {
        use std::os::unix::process::CommandExt;
        let adapter = std::env::var_os("FRAGMENT_BOX_LAB").context("set FRAGMENT_BOX_LAB to the disposable guest launcher")?;
        let mut lab = Command::new(fs::canonicalize(adapter)?);
        configure(&mut lab);
        // Let the VM supervisor own the whole lifetime including signals.
        return Err(lab.arg(e2e).arg(program).exec().into());
    }
    let dir = root.join("target").join(format!("scenario-{}", devstack::random_hex(12)));
    let scratch = dir.clone();
    devstack::signals::on_termination(move |_| {
        let _ = fs::remove_dir_all(scratch);
    })?;
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let result = (|| -> Result<Value> {
        let mut command = Command::new(e2e);
        configure(&mut command);
        let status = command
            .arg("scenario-once")
            .arg(target)
            .arg(&dir)
            .arg(program)
            .stdout(Stdio::from(std::io::stderr()))
            .status()?;
        ensure!(status.success(), "disposable {target} run failed with {status}");
        let mut m: Value = serde_json::from_slice(&fs::read(dir.join("scenario.json"))?)?;
        ensure!(m["target"] == target && m["disposable"] == true, "wrong node receipt");
        m["cleaned"] = json!(true);
        Ok(m)
    })();
    fs::remove_dir_all(&dir)?;
    println!("{}", serde_json::to_string_pretty(&result?)?);
    Ok(())
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    if args.first().is_some_and(|a| a == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    let args = parse(args)?;
    let here = devstack::repo_root().canonicalize()?;
    if let Some(target @ ("box" | "local")) = args.target.as_deref() {
        return disposable(&here, target, args.program.as_deref().context(USAGE)?);
    }
    let root = args.checkout.as_deref().unwrap_or(&here).canonicalize()?;
    if root != here {
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        ensure!(
            git(&root, &common)? == git(&here, &common)? && root.join("xtask/Cargo.toml").is_file() && git(&root, &["rev-parse", "--show-prefix"])? == b"\n",
            "expected another worktree of this Fragment repository"
        );
    }
    let base = PathBuf::from(std::env::var_os("HOME").context("missing HOME")?).join(".local/state/fragment/scenarios");
    private(&base)?;
    let key = fragment_core::blob::sha256_hex(root.as_os_str().as_encoded_bytes());
    let dir = base.join(&key);
    private(&dir)?;
    let worktree = lock(&dir.join("lock"))?;
    let file = dir.join("state.json");
    let existing = file.try_exists()?;
    let mut env = if existing {
        resume(&root, &dir, &args, &fs::read(&file)?, worktree)?
    } else {
        ensure!(matches!(args.action.as_str(), "up" | "run"), "no scenario in this checkout");
        start(&root, &dir, &args, worktree)?
    };
    let host = env.host()?;
    let claim = base.join(format!("{host}.owner"));
    let _branch = lock(&base.join(format!("{host}.lock")))?;
    if claim.try_exists()? {
        ensure!(fs::read_to_string(&claim)? == key, "another checkout owns {host}");
    }
    if !existing {
        env.save()?;
    }
    write(&claim, key.as_bytes())?;
    let result = execute(&mut env, &args);
    if args.action == "teardown" && !args.dry && result.is_ok() {
        fs::remove_file(&claim)?;
        fs::remove_file(file)?;
        for private_file in ["dev.json", "test.secret", "image.json"] {
            let path = dir.join(private_file);
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
    } else if env.state.attached && env.state.active.is_none() && env.state.pending.is_empty() {
        fs::remove_file(&claim)?;
        fs::remove_file(file)?;
    }
    println!("{}", serde_json::to_string_pretty(&result?)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Result<Args> {
        parse(&line.split_ascii_whitespace().map(String::from).collect::<Vec<_>>())
    }

    fn state() -> State {
        State {
            root: "/test".into(),
            branch: "sc-123456789abc".into(),
            config: "dev.json".into(),
            config_hash: String::new(),
            attached: false,
            owned: None,
            hermes_base: None,
            hermes_pin: None,
            retiring: false,
            release: "123456789abc".into(),
            source: "test".into(),
            deploying: None,
            active: Some("0123456789".into()),
            pending: vec![],
        }
    }

    #[test]
    fn image_report_only_accepts_the_scenario_repository_and_account() {
        let pin = format!("registry.cloudflare.com/account/fragment-scenario-hermes@sha256:{}", "a".repeat(64));
        let report = format!("### build\n\"hermes\": {{ \"image\": \"{pin}\" }},\n");
        assert_eq!(image_reference(&report, "account").unwrap(), pin);
        assert!(image_reference(&report, "other").is_err());
        assert!(image_reference(&report.replace("scenario", "preview"), "account").is_err());
    }

    #[test]
    fn only_the_recorded_managed_branch_can_be_retired_after_down() {
        let mut s = state();
        assert!(s.can_retire(&s.branch, true).is_err());
        s.owned = Some(resources::Inventory::new());
        assert!(s.can_retire(&s.branch, false).is_err());
        s.can_retire(&s.branch, true).unwrap();
        s.active = None;
        s.can_retire(&s.branch, false).unwrap();
        assert!(s.can_retire("another", false).is_err());
        s.attached = true;
        assert!(s.can_retire(&s.branch, true).is_err());
    }

    #[test]
    fn interrupted_sync_only_accepts_the_recorded_old_or_attempted_release() {
        let s = State {
            deploying: Some("aabbccddeeff-dirty-".into()),
            ..state()
        };
        assert!(s.accepts_retry("123456789abc"));
        assert!(s.accepts_retry("aabbccddeeff-dirty-123"));
        assert!(!s.accepts_retry("aabbccddeeff-dirty-bad"));
        assert!(!s.accepts_retry("666666666666-dirty-123"));
        assert!(!s.accepts_retry("aabbccddeeff"));
    }

    #[test]
    fn explicit_target_and_mutation_scope() {
        for ok in [
            "up calendar --on preview",
            "run calendar --on box --exec ./film",
            "run calendar --on local --exec ./film",
            "run calendar --team --exec ./check",
            "up calendar --config dev --attach cal-test --release 123456789abc",
            "run calendar --capture clip.png",
            "run calendar --exec ./film",
            "open",
            "open --capture shot.png",
            "skill --run 1234567890 --dir my-skill",
            "up calendar --checkout /my/branch",
            "teardown --branch sc-123456789abc --dry-run",
            "reset --run 1234567890",
            "sync --run 1234567890",
            "down --run 1234567890",
        ] {
            args(ok).unwrap();
        }
        for bad in [
            "run calendar --exec ./film --capture clip.png",
            "up calendar --exec ./film",
            "run calendar --exec ./film --exec ./film",
            "",
            "up",
            "up calendar --on production",
            "up calendar --on box",
            "run calendar --on box --exec ./film --config preview",
            "run calendar --on local --capture a.png",
            "run calendar --on box --on preview --exec ./film",
            "run calendar --team --capture a.png",
            "up calendar --attach preview --release abc",
            "up calendar --attach production --release abc",
            "up calendar --attach foo",
            "up calendar --release abc",
            "up calendar --attach ../x --release abc",
            "reset",
            "down",
            "down --run x --run y",
            "run calendar",
            "open --config other",
            "clean --sweep-all",
            "teardown",
            "up calendar --branch preview",
            "skill --dir some-skill",
            "skill --run 1234567890",
        ] {
            assert!(args(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reset_publishes_after_seeding_and_sweeps_only_the_retired_run() {
        let mut s = state();
        s.pending.push("abcdefabcd".into());
        let mut restarted: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        restarted.validate(Path::new("/test")).unwrap();
        restarted.require_run("0123456789").unwrap();
        restarted.publish("abcdefabcd".into());
        let after: State = serde_json::from_slice(&serde_json::to_vec(&restarted).unwrap()).unwrap();
        assert!(after.require_run("0123456789").is_err());
        after.require_run("abcdefabcd").unwrap();
        assert_eq!(after.pending, ["0123456789"]);
        assert!(after.validate(Path::new("/different")).is_err());
    }

    #[test]
    fn refuses_unsafe_state_before_opening_a_path_or_sweeping() {
        let bad = |s: State| assert!(s.validate(Path::new("/test")).is_err());
        bad(State {
            branch: "preview".into(),
            ..state()
        });
        bad(State {
            branch: "some-team".into(),
            ..state()
        });
        bad(State {
            pending: vec!["../secrets".into()],
            ..state()
        });
        bad(State {
            pending: vec!["0123456789".into()],
            ..state()
        });
    }

    #[test]
    fn private_atomic_state_and_exclusive_access() -> Result<()> {
        let dir = std::env::temp_dir().join(devstack::random_hex(12));
        private(&dir)?;
        let path = dir.join("lock");
        let guard = lock(&path)?;
        assert!(lock(&path).is_err());
        // Parallel tests fork git. A fork can briefly inherit the open file
        // description before exec, so explicitly unlock before reacquiring.
        guard.unlock()?;
        let _next = lock(&path)?;
        let file = dir.join("state.json");
        write(&file, b"old")?;
        write(&file, b"new")?;
        assert_eq!(fs::read(&file)?, b"new");
        assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn checkout_fingerprint_covers_dirty_new_deleted_and_ignored_inputs() -> Result<()> {
        let root = std::env::temp_dir().join(devstack::random_hex(12));
        private(&root)?;
        git(&root, &["init", "-q"])?;
        fs::write(root.join(".gitignore"), "target/\n")?;
        fs::write(root.join("file"), "one")?;
        git(&root, &["add", "file", ".gitignore"])?;
        git(
            &root,
            &["-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--no-gpg-sign", "-qm", "sample"],
        )?;
        let clean = source(&root)?;
        let inputs = crate::image::by_name("hermes").unwrap().inputs;
        assert_eq!(changed(&root, &clean, inputs)?, None);
        fs::create_dir_all(root.join("templates/skills"))?;
        fs::write(root.join("templates/skills/SKILL.md"), "profile change")?;
        assert_eq!(changed(&root, &clean, inputs)?, None);
        fs::create_dir_all(root.join("images/hermes"))?;
        let docker = root.join("images/hermes/Dockerfile");
        fs::write(&docker, "one")?;
        let first = changed(&root, &clean, inputs)?.unwrap();
        fs::write(&docker, "two")?;
        assert_ne!(changed(&root, &clean, inputs)?.unwrap(), first);
        fs::remove_file(docker)?;
        fs::remove_file(root.join("templates/skills/SKILL.md"))?;
        assert_eq!(changed(&root, &clean, inputs)?, None);
        assert_eq!(clean, crate::build::checkout_commit_at(&root).unwrap());
        fs::write(root.join("file"), "two")?;
        let changed = source(&root)?;
        assert_ne!(clean, changed);
        fs::create_dir(root.join("target"))?;
        fs::write(root.join("target/log"), "ignored")?;
        assert_eq!(changed, source(&root)?);
        fs::write(root.join("new"), "more")?;
        let new = source(&root)?;
        assert_ne!(changed, new);
        fs::remove_file(root.join("file"))?;
        assert_ne!(new, source(&root)?);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
