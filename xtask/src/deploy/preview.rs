//! A checkout owns a deployment. A run owns a person and that person's data.
//! Publish a replacement only after provisioning it. Journal every unfinished
//! run before touching the network so a later invocation can finish cleanup.
mod resources;
pub(crate) mod scenario;
use super::{devstack, load_at, names, pinned_images, pinned_only, Deployment};
use crate::build::Profile;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Default)]
struct Options {
    config: Option<PathBuf>,
    attach: Option<String>,
    release: Option<String>,
    optimized: bool,
    checkout: Option<PathBuf>,
    branch: Option<String>,
    dry: bool,
}

fn private(dir: &Path) -> Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "expected a private directory at {}",
        dir.display()
    );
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
    f.try_lock().context("another command is using this branch preview")?;
    Ok(f)
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git").current_dir(root).args(args).output()?;
    ensure!(out.status.success(), "could not identify preview source with git {}", args[0]);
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
    let mut tracked = vec!["diff", "--no-renames", "--name-only", "-z", base, "--"];
    let mut others = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
    tracked.extend_from_slice(inputs);
    others.extend_from_slice(inputs);
    let mut paths = git(root, &tracked)?;
    paths.extend(git(root, &others)?);
    if paths.is_empty() {
        return Ok(None);
    }
    Ok(Some(crate::inputs::working_key(root, base, &paths)?))
}

pub(super) fn pr_branch(branch: &str) -> bool {
    branch
        .strip_prefix("pr-")
        .is_some_and(|id| (1..=6).contains(&id.len()) && !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn managed_branch(branch: &str) -> bool {
    branch.strip_prefix("sc-").is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        || pr_branch(branch)
}

// The target checkout compiles its own deployer with its own embedded assets.
// Only this private preview command accepts a profile. A normal deploy has
// no flag or environment setting that could select development Wasm.
#[derive(Serialize, Deserialize)]
pub(super) struct Publish {
    pub(super) profile: Profile,
    source: String,
}

impl Publish {
    pub(super) fn check(&self, root: &Path) -> Result<String> {
        ensure!(source(root)? == self.source, "preview source changed during deployment");
        let head = super::short_commit(root, "HEAD")?;
        let id = self.id(&head);
        ensure!(fragment_core::release::valid(&id), "invalid preview release");
        Ok(id)
    }

    // Different profiles must never admit each other's calls, even on a
    // clean tree. Bind a dirty attempt to the exact bytes journaled before
    // launch, instead of accepting any timestamp from this HEAD.
    fn id(&self, head: &str) -> String {
        let mut id = head.to_owned();
        if self.profile == Profile::Dev {
            id.push_str("-dev");
        }
        if let Some(hash) = self.source.strip_prefix("sha256:") {
            id.push_str("-dirty-");
            id.extend(hash.chars().take(16));
        }
        id
    }
}

// Select exactly one protocol from the target's sources before building or
// publishing. A failed modern upload must never trigger a second deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Preview,
    Legacy,
}

impl Protocol {
    fn at(root: &Path) -> Result<Self> {
        let deploy = fs::read_to_string(root.join("xtask/src/deploy.rs"))?;
        let preview = root.join("xtask/src/deploy/preview.rs");
        if preview.try_exists()? && fs::read_to_string(preview)?.contains(r#""--publish""#) {
            return Ok(Self::Preview);
        }
        ensure!(!deploy.contains("preview::Publish"), "inconsistent checkout preview protocol");
        ensure!(
            deploy.contains(r#""--pinned-only""#)
                && deploy.contains(r#""--no-build""#)
                && deploy.contains("/healthz/objects")
                && deploy.contains("/healthz/admin")
                && deploy.contains("--cleaner"),
            "checkout predates supported branch preview deployments"
        );
        Ok(Self::Legacy)
    }

    fn request(self, profile: Profile, source: String) -> Publish {
        if self == Self::Legacy && profile == Profile::Dev {
            eprintln!("This checkout predates incremental previews. Using the optimized release profile.");
            return Publish { profile: Profile::Release, source };
        }
        Publish { profile, source }
    }

    fn expected(self, request: &Publish, root: &Path) -> Result<String> {
        let id = request.check(root)?;
        if self == Self::Legacy && request.source.starts_with("sha256:") {
            return Ok(format!("{}-dirty-window-{}-", super::short_commit(root, "HEAD")?, now_secs()));
        }
        Ok(id)
    }

    fn publish(
        self,
        cmd: &mut Command,
        request: &Publish,
        config: &Path,
        branch: &str,
        no_build: bool,
    ) -> Result<(std::process::ExitStatus, Option<String>)> {
        match self {
            Self::Preview => cmd.args(["preview", "--publish", &serde_json::to_string(request)?]),
            Self::Legacy => cmd.arg("deploy"),
        };
        cmd.arg("--config").arg(config).arg("--branch").arg(branch).arg("--pinned-only");
        if no_build {
            cmd.arg("--no-build");
        }
        if self == Self::Preview {
            return Ok((cmd.stdout(Stdio::from(std::io::stderr())).status()?, None));
        }
        use std::io::{BufRead, BufReader};
        let mut child = cmd.stdout(Stdio::piped()).spawn()?;
        let stdout = child.stdout.take().context("missing deploy stdout")?;
        let mut deployed = None;
        for line in BufReader::new(stdout).lines() {
            let line = line?;
            eprintln!("{line}");
            if let Some(id) = parse_deployed_line(&line) {
                deployed = Some(id.to_owned());
            }
        }
        Ok((child.wait()?, deployed))
    }

    fn cleaner(self, release: &str) -> Option<&str> {
        (self == Self::Preview).then_some(release)
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn parse_deployed_line(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("deployed ")?;
    let id = rest.strip_suffix(", every object class answering it:")?;
    fragment_core::release::valid(id).then_some(id)
}

fn close_dirty_window(expected: &str, end: u64) -> Option<String> {
    let (_, rest) = expected.split_once("-dirty-window-")?;
    rest.ends_with('-').then(|| format!("{expected}{end}"))
}

fn matches_release(expected: &str, release: &str) -> bool {
    if let Some((head, window)) = expected.split_once("-dirty-window-") {
        let Some((min_s, max_s)) = window.split_once('-') else {
            return false;
        };
        let Ok(min) = min_s.parse::<u64>() else {
            return false;
        };
        let max = if max_s.is_empty() {
            None
        } else {
            let Ok(v) = max_s.parse::<u64>() else {
                return false;
            };
            Some(v)
        };
        let Some(suffix) = release.strip_prefix(&format!("{head}-dirty-")) else {
            return false;
        };
        if fragment_core::release::deployed(suffix).is_none() {
            return false;
        }
        let Ok(ts) = suffix.parse::<u64>() else {
            return false;
        };
        return ts >= min && max.is_none_or(|hi| ts <= hi);
    }
    expected == release
}

type Classes = BTreeSet<String>;

fn classes(config: &Value) -> Result<Classes> {
    let bindings = config["durable_objects"]["bindings"].as_array().context("missing Durable Object bindings")?;
    ensure!(!bindings.is_empty(), "empty Durable Object bindings");
    bindings.iter().map(|b| {
        b["class_name"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).context("missing Durable Object class")
    }).collect()
}

fn target_classes(root: &Path) -> Result<Classes> {
    classes(&devstack::read_config(&root.join("cell"))?)
}

fn probe_releases(origin: &str, expected: &Classes, retry: Option<&State>) -> Result<(String, Classes)> {
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()?;
    let health = client.get(format!("{origin}/healthz")).send()?;
    ensure!(health.status() == reqwest::StatusCode::OK, "cell health check failed at {origin}: {}", health.status());
    let cell = health.headers().get("x-fragment-deploy").context("missing cell release")?.to_str()?.to_owned();
    ensure!(fragment_core::release::valid(&cell) && retry.is_none_or(|s| !s.attached && s.owned.is_some() && s.accepts_retry(&cell)), "unexpected cell release at {origin}");
    let mut seen = Classes::new();
    for path in ["objects", "admin"] {
        let response = client.get(format!("{origin}/healthz/{path}")).send()?;
        let split = path == "admin" && response.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE && retry.is_some();
        if !split {
            ensure!(response.status() == reqwest::StatusCode::OK, "{path} health check failed at {origin}: {}", response.status());
        }
        // platform_origin stamps both responses with the cell's release.
        // The JSON names the Worker that actually probed the objects.
        let header = response.headers().get("x-fragment-deploy").context("missing release")?.to_str()?.to_owned();
        let body: Value = response.json()?;
        let worker = body["release"].as_str().context("missing Worker release")?;
        let objects = body["objects"].as_object().context("missing object health")?;
        let required = retry.map_or(expected, |s| s.classes_for(worker, expected));
        let reported: Classes = objects.keys().cloned().collect();
        ensure!(
            cell == header
                && !reported.is_empty()
                && required.is_subset(&reported)
                && (path == "objects" || split || seen == reported)
                && objects.values().all(|o| o.as_object().is_some_and(|v| v.len() == 1)),
            "inconsistent Worker releases at {origin}"
        );
        if split {
            // The old admin's upload failed. Only a managed retry can accept
            // refusals from the attempted cell, never final verification.
            ensure!(
                retry.is_some_and(|s| s.release == worker || s.observed.contains_key(worker))
                    && worker != header
                    && objects.values().any(|o| o["refusedBy"] == header)
                    && objects.values().all(|o| o["release"] == worker || o["refusedBy"] == header),
                "unexpected admin refusal at {origin}"
            );
        } else {
            ensure!(worker == header && objects.values().all(|o| o["release"] == worker), "inconsistent object releases at {origin}");
        }
        if path == "objects" {
            seen = reported;
        }
    }
    Ok((cell, seen))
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
    // Older records and attachments have no verified profile. Refresh a
    // managed deployment once before reusing it.
    #[serde(default)]
    profile: Option<Profile>,
    // Bind each probe to the Worker that answered, even across checkout
    // edits and a split cell/admin rollout. Keep observed partial releases
    // until a replacement passes every check.
    #[serde(default)]
    classes: Classes,
    #[serde(default)]
    observed: BTreeMap<String, Classes>,
    #[serde(default)]
    deploying_classes: Classes,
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
    fn reusable(&self, request: &Publish) -> bool {
        !self.release.is_empty() && self.deploying.is_none() && self.profile == Some(request.profile) && self.source == request.source
    }

    fn can_retire(&self, branch: &str, dry: bool) -> Result<()> {
        ensure!(
            !self.attached && self.branch == branch && self.owned.is_some(),
            "teardown requires this checkout's managed branch"
        );
        ensure!(
            dry || (self.active.is_none() && self.pending.is_empty()),
            "first use scenario down --run <id> or scenario clean to retire the test data"
        );
        Ok(())
    }

    fn accepts_retry(&self, release: &str) -> bool {
        self.release == release || self.observed.contains_key(release)
            || self.deploying.as_ref().is_some_and(|expected| matches_release(expected, release))
    }

    fn classes_for<'a>(&'a self, worker: &str, verified: &'a Classes) -> &'a Classes {
        if worker == self.release {
            verified
        } else {
            self.observed.get(worker).unwrap_or(&self.deploying_classes)
        }
    }

    fn verified_classes(&self) -> Result<Classes> {
        if !self.classes.is_empty() {
            return Ok(self.classes.clone());
        }
        // Old journals and attachments: recover the release's own config
        // from Git. Dirty bytes may be gone, so require matching nonempty
        // public class lists and check the target separately before reuse.
        if !self.source.is_empty() && self.source.bytes().all(|b| b.is_ascii_hexdigit()) {
            let bytes = git(&self.root, &["show", &format!("{}:cell/wrangler.jsonc", self.source)])?;
            return classes(&serde_json::from_str(&devstack::strip_comments(std::str::from_utf8(&bytes)?))?);
        }
        Ok(Classes::new())
    }

    fn check_live(&mut self, origin: &str, request: &Publish, target: &Classes) -> Result<bool> {
        if self.release.is_empty() {
            return Ok(false);
        }
        let retry = self.deploying.is_some();
        let (cell, reported) = probe_releases(origin, &self.verified_classes()?, retry.then_some(self))?;
        if cell != self.release {
            ensure!(retry, "the deployment changed. Refusing to reuse another release");
            self.observed.insert(cell, reported);
        } else if self.reusable(request) {
            ensure!(target.is_subset(&reported), "missing preview Durable Objects");
            return Ok(true);
        }
        Ok(false)
    }

    fn begin(&mut self, expected: String, classes: Classes) {
        self.deploying = Some(expected);
        self.deploying_classes = classes;
    }

    /// Pin an open legacy dirty window immediately after the child exits,
    /// before fallible inventory or probe steps run: exact reported ID on
    /// success, or bounded `[start, end]` window on failure.
    fn record_publish_outcome(
        &mut self,
        expected: &str,
        legacy_dirty: bool,
        ok: bool,
        deployed_id: Option<&str>,
        end_s: u64,
    ) -> Result<String> {
        if !legacy_dirty {
            return Ok(expected.to_owned());
        }
        if ok {
            let Some(id) = deployed_id.filter(|id| matches_release(expected, id)) else {
                if let Some(bounded) = close_dirty_window(expected, end_s) {
                    self.deploying = Some(bounded);
                }
                bail!("legacy deploy did not report a matching deployed release");
            };
            self.deploying = Some(id.to_owned());
            return Ok(id.to_owned());
        }
        let bounded = close_dirty_window(expected, end_s).unwrap_or_else(|| expected.to_owned());
        self.deploying = Some(bounded.clone());
        Ok(bounded)
    }

    fn complete(&mut self, request: Publish, release: String) {
        self.deploying = None;
        self.observed.clear();
        self.classes = std::mem::take(&mut self.deploying_classes);
        self.source = request.source;
        self.profile = Some(request.profile);
        self.release = release;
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
            "wrong preview owner or branch"
        );
        ensure!(
            self.attached || managed_branch(&self.branch),
            "invalid managed branch"
        );
        for id in self.pending.iter().chain(&self.active) {
            ensure!(id.len() == 10 && id.bytes().all(|b| b.is_ascii_hexdigit()), "invalid run id");
        }
        ensure!(
            self.active.as_ref().is_none_or(|id| !self.pending.contains(id)),
            "an active run cannot be swept"
        );
        Ok(())
    }
}

// The existing image command writes the deploy config entry in its summary.
fn image_reference(report: &str, account: &str) -> Result<String> {
    let entry = report
        .lines()
        .find(|line| line.starts_with("\"hermes\":"))
        .context("no Hermes image in build report")?;
    let parsed: Value = serde_json::from_str(&format!("{{{}}}", entry.trim_end_matches(',')))?;
    let pin = parsed["hermes"]["image"].as_str().context("no digest in image report")?;
    ensure!(
        super::pinned_ok(pin, account) && pin.contains("/fragment-scenario-hermes@"),
        "invalid scenario image"
    );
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
        ensure!(
            probe_releases(&format!("https://{}", self.host()?), &self.state.verified_classes()?, None)?.0 == self.state.release,
            "the deployment changed. Refusing to reuse another release"
        );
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
                .args([
                    "image",
                    "push",
                    "hermes",
                    "--repository",
                    "fragment-scenario-hermes",
                    "--tag",
                    &key,
                    "--summary",
                ])
                .arg(&summary)
                .stdin(self.guard.try_clone()?)
                .stdout(Stdio::from(std::io::stderr()))
                .status()?;
            ensure!(status.success(), "Hermes image push failed");
            let report = fs::read_to_string(&summary)?;
            fs::remove_file(summary)?;
            let reference = image_reference(&report, account)?;
            ensure!(
                changed(&self.state.root, base, inputs)?.as_ref() == Some(&key),
                "Hermes inputs changed during the build"
            );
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

    fn sync(&mut self, profile: Profile) -> Result<()> {
        ensure!(!self.state.attached, "an attached deployment is read-only. Sync a managed deployment instead");
        self.sync_at(profile, &format!("https://{}", self.host()?))
    }

    fn sync_at(&mut self, profile: Profile, origin: &str) -> Result<()> {
        let checkout = self.state.root.clone();
        let root = &checkout;
        // Resolve provider rows in the target tree before any cloud change.
        let _ = settings(root, &self.state.config, &self.state.branch)?;
        let protocol = Protocol::at(root)?;
        let request = protocol.request(profile, source(root)?);
        let target = target_classes(root)?;
        let names = names(&self.deployment, Some(&self.state.branch))?;
        if self.state.check_live(origin, &request, &target)? {
            if std::env::var_os("CLOUDFLARE_API_TOKEN").is_some_and(|v| !v.is_empty()) {
                let api = crate::cloudflare::Api::from_env(&self.deployment.account_id)?;
                resources::verify_cleaner(&api, &names, protocol.cleaner(&self.state.release))?;
            }
            return Ok(());
        }
        let api = crate::cloudflare::Api::from_env(&self.deployment.account_id)?;
        let initial = self.state.release.is_empty();
        let retry = self.state.deploying.is_some();
        let containers = self.deployment.computers.is_some() || self.deployment.doors.is_some();
        let before = resources::inventory(&api, &names, containers)?;
        resources::reconcile(self.state.owned.as_ref().context("missing resource record")?, &before, initial, retry)?;
        self.state.owned = Some(before);
        self.save()?;
        let (config, pin) = self.deploy_config()?;
        let expected = protocol.expected(&request, root)?;
        self.state.begin(expected.clone(), target);
        self.save()?;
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
        ensure!(request.check(root).is_ok() && source(root)? == request.source, "source changed while building xtask");
        // Both profiles go through the normal checks, rollout and rollback.
        // Keep stdout machine-readable even on the first (cold) invocation.
        let no_build = request.profile == Profile::Release && !request.source.starts_with("sha256:")
            && devstack::built::release_from(&root.join("cell/build"), &request.source).is_ok();
        let (status, deployed_id) = protocol.publish(&mut cmd, &request, &config, &self.state.branch, no_build)?;
        let legacy_dirty = protocol == Protocol::Legacy && request.source.starts_with("sha256:");
        let outcome = self.state.record_publish_outcome(&expected, legacy_dirty, status.success(), deployed_id.as_deref(), now_secs());
        self.save()?;
        let expected = outcome?;
        let inventory = resources::inventory(&api, &names, containers)?;
        resources::reconcile(self.state.owned.as_ref().context("missing inventory")?, &inventory, initial, true)?;
        self.state.owned = Some(inventory);
        self.save()?;
        ensure!(status.success(), "branch deployment failed");
        let (release, _) = probe_releases(origin, &self.state.deploying_classes, None)?;
        ensure!(source(root)? == request.source && matches_release(&expected, &release), "source or release changed during deployment");
        resources::verify_cleaner(&api, &names, protocol.cleaner(&release))?;
        self.deployment = settings(root, &config, &self.state.branch)?;
        self.state.hermes_pin = pin;
        self.state.complete(request, release);
        self.save()
    }
}

fn config_hash(config: &Path) -> Result<String> {
    Ok(fragment_core::blob::sha256_hex(&fs::read(config)?))
}

fn settings(root: &Path, config: &Path, branch: &str) -> Result<Deployment> {
    branch_settings(load_at(config, root)?, branch)
}

pub(super) fn branch_settings(d: Deployment, branch: &str) -> Result<Deployment> {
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

fn start(root: &Path, dir: &Path, args: &Options, guard: File) -> Result<Environment> {
    let config = args.config.as_ref().context("first use needs --config <dev.jsonc>")?.canonicalize()?;
    let branch = args.attach.clone().unwrap_or_else(|| format!("sc-{}", devstack::random_hex(6)));
    let mut deployment = settings(root, &config, &branch)?;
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
        let api = crate::cloudflare::Api::from_env(&deployment.account_id)?;
        let names = names(&deployment, Some(&branch))?;
        ensure!(resources::inventory(&api, &names, false)?.is_empty(), "branch name already in use");
        let mut value = super::read_json(&config)?;
        let secret = dir.join("test.secret");
        write(&secret, devstack::random_hex(32).as_bytes())?;
        value["test_secret_file"] = json!(secret);
        let copy = dir.join("dev.json");
        write(&copy, &serde_json::to_vec(&value)?)?;
        deployment = settings(root, &copy, &branch)?;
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
        profile: None,
        release,
        classes: Classes::new(),
        observed: BTreeMap::new(),
        deploying_classes: Classes::new(),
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

fn resume(root: &Path, dir: &Path, args: &Options, bytes: &[u8], guard: File) -> Result<Environment> {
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
    // The byte-checked config owns the deployment identity. A provider row
    // in the worktree may be mid-edit while we open or retire this release.
    let mut deployment = branch_settings(serde_json::from_value(super::read_json(&state.config)?)?, &state.branch)?;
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

fn retire(env: &mut Environment, branch: &str, dry: bool) -> Result<Value> {
    env.state.can_retire(branch, dry)?;
    let api = crate::cloudflare::Api::from_env(&env.deployment.account_id)?;
    let names = names(&env.deployment, Some(branch))?;
    if !dry {
        env.state.retiring = true;
        env.save()?;
    }
    let count = resources::teardown(
        &api,
        &names,
        env.state.owned.as_ref().context("missing resource record")?,
        dry,
        env.deployment.computers.is_some() || env.deployment.doors.is_some(),
    )?;
    Ok(json!({"branch":branch,"resources":count,"destroyed":!dry,"verified":true}))
}

fn retire_pr(root: &Path, config: &Path, branch: &str, dry: bool) -> Result<Value> {
    ensure!(pr_branch(branch), "stateless preview down requires a pr-<number> branch name");
    let deployment = settings(root, config, branch)?;
    let api = crate::cloudflare::Api::from_env(&deployment.account_id)?;
    let names = names(&deployment, Some(branch))?;
    let containers = deployment.computers.is_some() || deployment.doors.is_some();
    let owned = resources::inventory(&api, &names, containers)?;
    if owned.is_empty() {
        return Ok(json!({"branch":branch,"resources":0,"destroyed":!dry,"verified":true}));
    }
    let count = resources::teardown(&api, &names, &owned, dry, containers)?;
    Ok(json!({"branch":branch,"resources":count,"destroyed":!dry,"verified":true}))
}

fn checkout(args: &Options) -> Result<PathBuf> {
    let here = devstack::repo_root().canonicalize()?;
    let root = args.checkout.as_deref().unwrap_or(&here).canonicalize()?;
    if root != here {
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        ensure!(
            git(&root, &common)? == git(&here, &common)? && root.join("xtask/Cargo.toml").is_file() && git(&root, &["rev-parse", "--show-prefix"])? == b"\n",
            "expected another worktree of this Fragment repository"
        );
    }
    Ok(root)
}

// Both commands use one lock, deployment record, and ownership check per worktree.
fn with_environment(
    args: &Options,
    create: bool,
    check_source: impl FnOnce(&Path) -> Result<()>,
    execute: impl FnOnce(&mut Environment) -> Result<Value>,
) -> Result<Value> {
    let root = checkout(args)?;
    let base = PathBuf::from(std::env::var_os("HOME").context("missing HOME")?).join(".local/state/fragment/scenarios");
    private(&base)?;
    let key = fragment_core::blob::sha256_hex(root.as_os_str().as_encoded_bytes());
    let dir = base.join(&key);
    private(&dir)?;
    let worktree = lock(&dir.join("lock"))?;
    let file = dir.join("state.json");
    let existing = file.try_exists()?;
    let mut env = if existing {
        let env = resume(&root, &dir, args, &fs::read(&file)?, worktree)?;
        if create && !env.state.attached {
            check_source(&root)?;
        }
        env
    } else {
        ensure!(create, "no branch preview in this checkout. Use cargo xtask preview up --config <dev.jsonc>");
        if args.attach.is_none() {
            check_source(&root)?;
        }
        start(&root, &dir, args, worktree)?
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
    if !claim.try_exists()? {
        write(&claim, key.as_bytes())?;
    }
    let result = if let Some(branch) = &args.branch {
        retire(&mut env, branch, args.dry)
    } else {
        execute(&mut env)
    };
    if args.branch.is_some() && !args.dry && result.is_ok() {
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
    result
}

const USAGE: &str = "cargo xtask preview
  plan --config <dev.jsonc>       inspect configured integrations offline
  up [--config <dev.jsonc>] [--release]  deploy this worktree or reuse its preview
  status                         show saved state and local changes offline
  sync [--release]               publish edits to the managed branch
  open                           open the verified site with CHROME_BIN
  down [--config <dev.jsonc>] --branch <name> [--dry-run]   delete owned Cloudflare resources (irreversible)
up and sync build incremental dev Wasm by default. Use --release for optimized
Wasm and release size budgets. Older checkouts always use release builds.
Use --checkout <path> to target another trusted Fragment worktree. The first
up needs a dedicated dev config. It runs that checkout's deployer with the
dev account token. Attached previews are read-only. No scenario is required.";

fn parse(args: &[String]) -> Result<(&str, Options)> {
    let mut it = args.iter();
    let action = it.next().context(USAGE)?.as_str();
    ensure!(matches!(action, "plan" | "up" | "status" | "sync" | "open" | "down"), "{USAGE}");
    let mut out = Options::default();
    while let Some(flag) = it.next() {
        if flag == "--release" && matches!(action, "up" | "sync") && !out.optimized {
            out.optimized = true;
            continue;
        }
        if flag == "--dry-run" && action == "down" && !out.dry {
            out.dry = true;
            continue;
        }
        let value = it.next().filter(|s| !s.is_empty() && !s.starts_with("--")).context(USAGE)?;
        match flag.as_str() {
            "--config" if matches!(action, "plan" | "up" | "down") && out.config.is_none() => out.config = Some(value.into()),
            "--checkout" if out.checkout.is_none() => out.checkout = Some(value.into()),
            "--branch" if action == "down" && out.branch.is_none() => out.branch = Some(value.clone()),
            _ => bail!("{USAGE}"),
        }
    }
    ensure!(action != "plan" || out.config.is_some(), "{USAGE}");
    ensure!(action != "down" || out.branch.is_some(), "{USAGE}");
    Ok((action, out))
}

pub(super) fn shared_callback(provider: &str) -> String {
    format!("https://branch-connections.finite.build/api/connections/{provider}/callback")
}

// A configured provider still needs callback registration and consent.
pub(super) fn configured(d: &Deployment, platform: Option<&str>) -> Result<Value> {
    let (catalog, _) = super::catalog_of(d)?;
    let defaults = fragment_core::connectors::Policy::default();
    let connectors = d.connectors.as_deref().unwrap_or_else(|| defaults.entries());
    let mut connections = Vec::new();
    let mut without_oauth = Vec::new();
    let mut own_signins = Vec::new();
    for p in catalog.providers() {
        if p.connection_oauth.is_some() {
            connections.push(&p.name);
        } else if p.kind == fragment_core::catalog::Kind::Connection {
            without_oauth.push(&p.name);
        } else if p.oauth.is_some() {
            own_signins.push(&p.name);
        }
    }
    let callbacks = platform.map(|url| {
        let providers: Vec<_> = connections
            .iter()
            .chain(&own_signins)
            .map(|name| {
                if d.preview_oauth.contains(name) {
                    shared_callback(name)
                } else {
                    format!("{url}/api/connections/{name}/callback")
                }
            })
            .collect();
        json!({"workos":format!("{url}/auth/callback"), "providers":providers})
    });
    Ok(json!({
        "callbacks":callbacks,
        "shared_callbacks":d.preview_oauth.iter().map(|name| shared_callback(name)).collect::<Vec<_>>(),
        "computers":d.computers.is_some(), "doors":d.doors.is_some(),
        "models":d.ai_gateway.is_some(), "platform_agents":d.platform_agents,
        "signin_restricted":!d.allowed_emails.is_empty(),
        "outgoing_mail":d.mail_from.is_some(), "connections":connections,
        "connections_without_oauth":without_oauth, "own_key_signins":own_signins,
        "connectors":connectors.iter().map(|c| &c.id).collect::<Vec<_>>(),
    }))
}

fn describe(env: &Environment, verified: bool) -> Result<Value> {
    let s = &env.state;
    let matches = if s.attached || s.deploying.is_some() || s.retiring {
        None
    } else {
        Some(s.source == source(&s.root)?)
    };
    let url = format!("https://{}", env.host()?);
    // Never present a pending edit's provider list as the live release's.
    let capabilities = if matches == Some(true) || s.attached {
        match settings(&s.root, &s.config, &s.branch) {
            Ok(d) => Some(configured(&d, verified.then_some(url.as_str()))?),
            Err(_) => {
                eprintln!("Cannot resolve the checkout's provider configuration. Check it with preview plan.");
                None
            }
        }
    } else {
        None
    };
    Ok(json!({
        "url":url, "branch":s.branch, "release":s.release, "profile":s.profile,
        "attached":s.attached, "verified":verified, "matches_checkout":matches,
        "deploying":s.deploying.is_some(), "retiring":s.retiring,
        "active_scenario":s.active, "pending_cleanup":s.pending,
        "configured":capabilities,
    }))
}

fn execute(env: &mut Environment, action: &str, profile: Profile) -> Result<Value> {
    if action == "status" {
        return describe(env, false);
    }
    ensure!(!env.state.retiring, "teardown in progress. Retry preview down --branch {}", env.state.branch);
    match action {
        "up" if env.state.attached => {
            eprintln!("Attached preview is read-only. Local changes were not published.");
            env.verify()?;
        }
        "up" | "sync" => env.sync(profile)?,
        "open" => env.verify()?,
        _ => bail!("{USAGE}"),
    }
    describe(env, true)
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    if args.first().is_some_and(|a| a == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--publish") {
        let request: Publish = serde_json::from_str(args.get(1).context(USAGE)?)?;
        let args = super::args(&args[2..])?;
        ensure!(request.profile == Profile::Release || !args.no_build, "dev previews always build");
        return super::deploy_with(args, Some(request));
    }
    let (action, options) = parse(args)?;
    let profile = if options.optimized { Profile::Release } else { Profile::Dev };
    let result = if action == "plan" {
        let d = settings(&checkout(&options)?, options.config.as_deref().context(USAGE)?, "sc-000000000000")?;
        json!({"configured":configured(&d, None)?, "verified":false})
    } else if action == "down" && options.config.is_some() {
        retire_pr(
            &checkout(&options)?,
            options.config.as_deref().context(USAGE)?,
            options.branch.as_deref().context(USAGE)?,
            options.dry,
        )?
    } else {
        with_environment(&options, action == "up", |_| Ok(()), |env| execute(env, action, profile))?
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    if action == "open" {
        // Release both locks before launching. The browser may stay up while we sync.
        let launcher = std::env::var_os("CHROME_BIN").context("set CHROME_BIN to an isolated browser launcher")?;
        let err = Command::new(launcher)
            .env_remove("CLOUDFLARE_API_TOKEN")
            .arg(result["url"].as_str().context("missing preview URL")?)
            .exec();
        return Err(err).context("launch preview browser");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            profile: None,
            classes: Classes::new(),
            observed: BTreeMap::new(),
            deploying_classes: Classes::new(),
            deploying: None,
            active: Some("0123456789".into()),
            pending: vec![],
        }
    }

    fn fixture() -> Result<PathBuf> {
        let root = devstack::repo_root().join("target/xtask-tests").join(devstack::random_hex(8));
        private(&root.join("cell"))?;
        private(&root.join("xtask/src/deploy"))?;
        git(&root, &["init", "-q"])?;
        fs::write(root.join("cell/wrangler.jsonc"), r#"{"durable_objects":{"bindings":[{"class_name":"Registry"}]}}"#)?;
        fs::write(
            root.join("xtask/src/deploy.rs"),
            r#""--pinned-only" => pinned_only = true, "--no-build", "/healthz/objects", "/healthz/admin", "--cleaner""#,
        )?;
        fs::write(root.join("xtask/src/deploy/preview.rs"), r#"if arg == "--publish" {}"#)?;
        git(&root, &["add", "cell", "xtask"])?;
        git(&root, &["-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--no-gpg-sign", "-qm", "fixture"])?;
        Ok(root)
    }

    fn healthy(release: &str, bindings: &Classes) -> Result<fragment_fakes::http::Server> {
        use fragment_fakes::http::{Response, Server};
        let mut objects = json!({});
        for class in bindings {
            objects[class] = json!({"release":release});
        }
        let release = release.to_owned();
        Ok(Server::start(0, std::sync::Arc::new(move |req| match req.path.as_str() {
            "/healthz" => Response::bytes(200, "text/plain", b"ok".to_vec()).with_header("x-fragment-deploy", &release),
            "/healthz/objects" | "/healthz/admin" => Response::json(200, &json!({"release":release,"objects":objects}))
                .with_header("x-fragment-deploy", &release),
            _ => Response::json(404, &Value::Null),
        }))?)
    }

    #[test]
    fn checkout_protocol_is_selected_before_one_pinned_publish() -> Result<()> {
        let root = fixture()?;
        let modern = Protocol::at(&root)?;
        assert_eq!(modern, Protocol::Preview);
        let mut saved = state();
        let request = modern.request(Profile::Dev, source(&root)?);
        let mut child = Command::new("sh");
        child.current_dir(&root).args(["-c", r#"echo "$@" >> calls; exit 1"#, "fake-xtask"]);
        assert!(!modern.publish(&mut child, &request, &saved.config, &saved.branch, false)?.0.success());
        let calls = fs::read_to_string(root.join("calls"))?;
        assert_eq!(calls.lines().count(), 1);
        assert!(calls.starts_with("preview --publish ") && calls.ends_with("--pinned-only\n"));
        assert_eq!(modern.cleaner("new"), Some("new"));

        let preview = root.join("xtask/src/deploy/preview.rs");
        fs::write(&preview, "previous preview without private publishing")?;
        assert_eq!(Protocol::at(&root)?, Protocol::Legacy);
        fs::remove_file(preview)?;
        let legacy = Protocol::at(&root)?;
        assert_eq!(legacy, Protocol::Legacy);
        assert_eq!(legacy.cleaner("old"), None);
        let request = legacy.request(Profile::Dev, source(&root)?);
        let expected = legacy.expected(&request, &root)?;
        let head = super::super::short_commit(&root, "HEAD")?;
        let dirty = format!("{head}-dirty-{}", now_secs() + 1);
        assert!(matches_release(&expected, &dirty));
        assert!(!matches_release(&expected, &format!("{head}-dirty-1")));
        assert!(!matches_release(&expected, &format!("{head}-dirty-bad")));
        assert!(!matches_release(&expected, &expected));
        let mut child = Command::new("sh");
        child.current_dir(&root).args([
            "-c",
            &format!(r#"echo "$@" > calls; echo "deployed {dirty}, every object class answering it:""#),
            "fake-xtask",
        ]);
        let (status, deployed) = legacy.publish(&mut child, &request, &saved.config, &saved.branch, false)?;
        assert!(status.success());
        assert_eq!(deployed.as_deref(), Some(dirty.as_str()));
        assert_eq!(fs::read_to_string(root.join("calls"))?, format!("deploy --config dev.json --branch {} --pinned-only\n", saved.branch));
        saved.complete(request, dirty);
        let resumed: State = serde_json::from_slice(&serde_json::to_vec(&saved)?)?;
        assert_eq!(resumed.profile, Some(Profile::Release));
        for requested in [Profile::Dev, Profile::Release] {
            assert!(resumed.reusable(&legacy.request(requested, resumed.source.clone())));
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn unchanged_preview_verifies_public_health_without_a_token() -> Result<()> {
        // Remove the token only for this test, never from parallel tests.
        if std::env::var_os("CLOUDFLARE_API_TOKEN").is_some() {
            let status = Command::new(std::env::current_exe()?).env_remove("CLOUDFLARE_API_TOKEN")
                .args(["--exact", "deploy::preview::tests::unchanged_preview_verifies_public_health_without_a_token"]).status()?;
            ensure!(status.success(), "token-free reuse failed");
            return Ok(());
        }
        let root = fixture()?;
        let dir = root.join("state");
        private(&dir)?;
        let config = dir.join("dev.json");
        write(&config, &serde_json::to_vec(&json!({
            "account_id":"acct", "zone":"dev.example", "host_secret":"host",
            "workos":{"client_id":"client","api_key":"key"}, "codestorage":{"org":"org","private_key":"key"}
        }))?)?;
        let guard = lock(&dir.join("lock"))?;
        let saved = State {
            root: root.clone(), source: source(&root)?, profile: Some(Profile::Dev),
            release: "123456789abc-dev".into(), config, classes: target_classes(&root)?, ..state()
        };
        let deployment = settings(&root, &saved.config, &saved.branch)?;
        let live = healthy(&saved.release, &saved.classes)?;
        let wrong = healthy("abcdefabcdef", &saved.classes)?;
        let missing = healthy(&saved.release, &Classes::from(["Other".into()]))?;
        let mut env = Environment { dir, guard, deployment, state: saved };
        env.sync_at(Profile::Dev, &live.url)?;
        assert!(env.sync_at(Profile::Dev, &wrong.url).is_err());
        assert!(env.sync_at(Profile::Dev, &missing.url).is_err());
        assert!(env.sync_at(Profile::Release, &live.url).unwrap_err().to_string().contains("CLOUDFLARE_API_TOKEN"));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn previous_and_target_bindings_follow_their_own_checkout_and_release() -> Result<()> {
        let root = fixture()?;
        let mut saved = State { root: root.clone(), source: source(&root)?, ..state() };
        let old = target_classes(&root)?;
        assert_ne!(old, target_classes(&devstack::repo_root())?);
        let previous = healthy(&saved.release, &old)?;
        fs::write(root.join("cell/wrangler.jsonc"),
            r#"{"durable_objects":{"bindings":[{"class_name":"Registry"},{"class_name":"Added"}]}}"#)?;
        let next = target_classes(&root)?;
        let request = Publish { profile: Profile::Dev, source: source(&root)? };
        // No saved classes yet. Use the old commit even with pending edits.
        assert_eq!(saved.verified_classes()?, old);
        assert!(!saved.check_live(&previous.url, &request, &next)?);
        saved.classes = old;
        saved.source = "sha256:old".into();
        assert!(!saved.check_live(&previous.url, &request, &next)?);
        let release = request.id("abcdefabcdef");
        saved.begin(release.clone(), next.clone());
        let incomplete = healthy(&release, &saved.classes)?;
        assert!(probe_releases(&incomplete.url, &saved.deploying_classes, None).is_err());
        let published = healthy(&release, &next)?;
        let (live, _) = probe_releases(&published.url, &saved.deploying_classes, None)?;
        saved.complete(request, live);
        let resumed: State = serde_json::from_slice(&serde_json::to_vec(&saved)?)?;
        assert_eq!(resumed.verified_classes()?, next);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn preview_release_is_an_opt_in_for_up_and_sync_only() {
        for action in ["up", "sync"] {
            assert!(parse(&[action.into(), "--release".into()]).unwrap().1.optimized);
            assert!(parse(&[action.into(), "--release".into(), "--release".into()]).is_err());
        }
        for action in ["plan", "status", "open", "down"] {
            assert!(parse(&[action.into(), "--release".into()]).is_err());
        }
    }

    #[test]
    fn only_the_verified_source_and_profile_can_be_reused() -> Result<()> {
        let mut saved = state();
        let dev = Publish { source: saved.source.clone(), profile: Profile::Dev };
        let release = Publish { source: saved.source.clone(), profile: Profile::Release };
        let mut old = serde_json::to_value(&saved)?;
        old.as_object_mut().unwrap().remove("profile");
        let legacy: State = serde_json::from_value(old)?;
        assert!(!legacy.reusable(&dev) && !legacy.reusable(&release));
        for (requested, other, name) in [(&dev, &release, "dev"), (&release, &dev, "release")] {
            saved.profile = Some(requested.profile);
            let record = serde_json::to_value(&saved)?;
            assert_eq!(record["profile"], name);
            let mut resumed: State = serde_json::from_value(record)?;
            assert!(resumed.reusable(requested));
            assert!(!resumed.reusable(other));
            resumed.deploying = Some(other.id("123456789abc"));
            assert!(!resumed.reusable(requested));
            resumed.deploying = None;
            resumed.source.push('x');
            assert!(!resumed.reusable(requested));
        }
        assert_eq!(release.id("123456789abc"), "123456789abc");
        assert_ne!(dev.id("123456789abc"), release.id("123456789abc"));
        let dirty = Publish { source: format!("sha256:{}", "a".repeat(64)), profile: Profile::Dev };
        saved.deploying = Some(dirty.id("123456789abc"));
        assert!(saved.accepts_retry("123456789abc-dev-dirty-aaaaaaaaaaaaaaaa"));
        assert!(!saved.accepts_retry("123456789abc-dev-dirty-bbbbbbbbbbbbbbbb"));
        Ok(())
    }

    #[test]
    fn preview_commands_do_not_select_or_mutate_a_scenario() {
        for line in [
            "plan --config dev.jsonc",
            "up",
            "up --config dev --checkout ../topic",
            "status",
            "sync",
            "open",
            "down --branch sc-123456789abc --dry-run",
            "down --config dev.jsonc --branch pr-1741 --dry-run",
        ] {
            let args = line.split_ascii_whitespace().map(String::from).collect::<Vec<_>>();
            let (_, opts) = parse(&args).unwrap();
            assert!(!opts.optimized);
            assert!(opts.attach.is_none() && opts.release.is_none());
        }
        for line in [
            "up calendar",
            "plan",
            "up --config --checkout tree",
            "up --attach production",
            "up --branch preview",
            "sync --run 123",
            "open --config dev",
            "down",
            "down --dry-run",
            "status --branch x",
            "up --config a --config b",
        ] {
            let args = line.split_ascii_whitespace().map(String::from).collect::<Vec<_>>();
            assert!(parse(&args).is_err(), "{line}");
        }
    }

    #[test]
    fn pr_branch_validator_and_stateless_retire_guard_stay_narrow() {
        for good in ["pr-1", "pr-42", "pr-1741", "pr-999999"] {
            assert!(pr_branch(good), "expected {good} to be valid");
            assert!(managed_branch(good), "expected {good} to be managed");
        }
        for bad in ["pr-", "pr-0", "pr-01", "pr-1234567", "pr-abc", "preview", "production", "sc-123456789abc"] {
            assert!(!pr_branch(bad), "expected {bad} to be rejected by pr_branch");
            let err = retire_pr(Path::new("."), Path::new("dev.jsonc"), bad, true).unwrap_err();
            assert!(err.to_string().contains("pr-<number>"), "{err}");
        }
    }

    #[test]
    fn offline_status_preserves_a_run_and_refuses_to_publish_or_retire_an_attachment() -> Result<()> {
        let dir = std::env::temp_dir().join(devstack::random_hex(12));
        private(&dir)?;
        let config = dir.join("dev.json");
        write(
            &config,
            &serde_json::to_vec(&json!({
                "account_id":"acct", "zone":"dev.example", "host_secret":"host",
                "workos":{"client_id":"client","api_key":"key"}, "codestorage":{"org":"org","private_key":"key"}
            }))?,
        )?;
        let mut saved = State {
            attached: true,
            config_hash: config_hash(&config)?,
            config,
            ..state()
        };
        saved.pending.push("abcdefabcd".into());
        let bytes = serde_json::to_vec(&saved)?;
        let mut env = resume(&saved.root, &dir, &Options::default(), &bytes, lock(&dir.join("lock"))?)?;
        let report = execute(&mut env, "status", Profile::Dev)?;
        assert_eq!(report["url"], "https://sc-123456789abc.dev.example");
        assert_eq!(report["active_scenario"], "0123456789");
        assert_eq!(report["pending_cleanup"], json!(["abcdefabcd"]));
        assert!(report["matches_checkout"].is_null());
        assert!(report["profile"].is_null());
        assert_eq!(report["verified"], false);
        let live = describe(&env, true)?;
        assert_eq!(live["configured"]["callbacks"]["workos"], "https://sc-123456789abc.dev.example/auth/callback");
        assert!(execute(&mut env, "sync", Profile::Dev).unwrap_err().to_string().contains("read-only"));
        assert!(retire(&mut env, &saved.branch, true).is_err());
        assert_eq!(serde_json::to_vec(&env.state)?, bytes);
        let mut config = super::super::read_json(&saved.config)?;
        config["providers"] = json!([{"row":"missing-row"}]);
        write(&saved.config, &serde_json::to_vec(&config)?)?;
        saved.config_hash = config_hash(&saved.config)?;
        // Parallel git tests may hold a forked copy until exec.
        env.guard.unlock()?;
        drop(env);
        let mut env = resume(&saved.root, &dir, &Options::default(), &serde_json::to_vec(&saved)?, lock(&dir.join("lock"))?)?;
        assert!(execute(&mut env, "status", Profile::Dev)?["configured"].is_null());
        assert!(settings(&saved.root, &saved.config, &saved.branch).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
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
    fn retry_after_admin_upload_failed_requires_the_attempted_cell_and_old_admin() -> Result<()> {
        use fragment_fakes::http::{Response, Server};
        let mut saved = State {
            deploying: Some("aabbccddeeff-dirty-window-100-".into()),
            owned: Some(resources::Inventory::new()),
            ..state()
        };
        let expected = target_classes(&devstack::repo_root())?;
        saved.deploying_classes = expected.clone();
        let probe = |origin: &str, retry: Option<&State>| probe_releases(origin, &expected, retry).map(|r| r.0);
        let old = "123456789abc";
        let new = "aabbccddeeff-dirty-123";
        let other = "666666666666";
        let all = |release: &str| {
            let config = devstack::read_config(&devstack::cell_dir()).unwrap();
            let mut objects = json!({});
            for binding in config["durable_objects"]["bindings"].as_array().unwrap() {
                objects[binding["class_name"].as_str().unwrap()] = json!({"release":release});
            }
            objects
        };
        let forward = |cell: &'static str, header: &'static str, admin: &'static str, status, changes: Value| {
            let cell_objects = all(cell);
            let mut objects = all(admin);
            objects.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
            objects.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            Server::start(0, std::sync::Arc::new(move |req| match req.path.as_str() {
                "/healthz" => Response::bytes(200, "text/plain", b"ok".to_vec()).with_header("x-fragment-deploy", cell),
                "/healthz/objects" => Response::json(200, &json!({"release":cell,"objects":cell_objects}))
                    .with_header("x-fragment-deploy", cell),
                "/healthz/admin" => Response::json(status, &json!({"release":admin,"objects":objects}))
                    .with_header("x-fragment-deploy", header),
                _ => Response::json(404, &Value::Null),
            }))
        };
        let serve = |cell, admin, status, objects| forward(cell, cell, admin, status, objects);
        let refused = json!({"Registry":{"refusedBy":new},"Computer":{"refusedBy":new}});
        let split = serve(new, old, 503, refused.clone())?;
        assert_eq!(probe(&split.url, Some(&saved))?, new);
        // The same response cannot confirm completion or ordinary reuse.
        assert!(probe(&split.url, None).is_err());
        let healthy = serve(new, new, 200, json!({"Registry":{"release":new}}))?;
        assert_eq!(probe(&healthy.url, None)?, new);
        let incomplete = serve(new, new, 200, json!({"FiniteAgent":null}))?;
        assert!(probe(&incomplete.url, None).is_err());
        let mixed = serve(new, old, 503, json!({"Registry":{"refusedBy":new},"Computer":{"release":old}}))?;
        assert_eq!(probe(&mixed.url, Some(&saved))?, new);
        let stale = serve(new, old, 200, json!({"Registry":{"release":old}}))?;
        assert!(probe(&stale.url, None).is_err());
        for invalid in [
            stale,
            forward(new, old, old, 503, refused.clone())?,
            forward(new, "aabbccddeeff-dirty-456", old, 503, json!({"Registry":{"refusedBy":"aabbccddeeff-dirty-456"}}))?,
            serve(new, new, 503, refused.clone())?,
            serve(other, old, 503, refused.clone())?,
            serve(new, other, 503, refused.clone())?,
            serve(new, old, 500, refused.clone())?,
            serve(new, old, 200, refused.clone())?,
            serve(new, old, 503, json!({"Registry":{"refusedBy":"aabbccddeeff-dirty-456"}}))?,
            serve(new, old, 503, json!({"Registry":{"refusedBy":new,"error":"offline"}}))?,
            serve(new, old, 503, json!({"Registry":{"refusedBy":new},"Computer":{"refusedBy":other}}))?,
            serve(new, old, 503, json!({"Registry":{"refusedBy":new},"Computer":{"error":"offline"}}))?,
            serve(new, old, 503, json!({"Registry":{"release":old}}))?,
        ] {
            assert!(probe(&invalid.url, Some(&saved)).is_err());
        }
        saved.attached = true;
        assert!(probe(&split.url, Some(&saved)).is_err());
        saved.attached = false;
        saved.owned = None;
        assert!(probe(&split.url, Some(&saved)).is_err());
        Ok(())
    }

    #[test]
    fn observed_partial_cell_survives_another_failed_attempt_until_verified() -> Result<()> {
        use fragment_fakes::http::{Response, Server};
        let old = "123456789abc";
        let partial = "bbbbbbbbbbbb-dev";
        let split = Server::start(0, std::sync::Arc::new(move |req| {
            let response = match req.path.as_str() {
                "/healthz" => Response::bytes(200, "text/plain", b"ok".to_vec()),
                "/healthz/objects" => Response::json(200, &json!({"release":partial,"objects":{
                    "Registry":{"release":partial},"Added":{"release":partial}
                }})),
                "/healthz/admin" => Response::json(503, &json!({"release":old,"objects":{"Registry":{"refusedBy":partial}}})),
                _ => Response::json(404, &Value::Null),
            };
            response.with_header("x-fragment-deploy", partial)
        }))?;
        let mut saved = State {
            owned: Some(resources::Inventory::new()), profile: Some(Profile::Release),
            classes: Classes::from(["Registry".into()]), ..state()
        };
        let b = Classes::from(["Registry".into(), "Added".into()]);
        saved.begin(partial.into(), b.clone());
        let c = Publish { source: "c".into(), profile: Profile::Release };
        let target = Classes::from(["Registry".into(), "Different".into()]);
        assert!(!saved.check_live(&split.url, &c, &target)?);
        saved.begin(c.id("cccccccccccc"), target.clone());
        // C fails before the cell upload. Restart with B still live.
        let mut resumed: State = serde_json::from_slice(&serde_json::to_vec(&saved)?)?;
        assert_eq!(resumed.observed.get(partial), Some(&b));
        let d = Publish { source: "d".into(), profile: Profile::Dev };
        assert!(!resumed.check_live(&split.url, &d, &target)?);
        let foreign = healthy("eeeeeeeeeeee-dev", &target)?;
        assert!(resumed.check_live(&foreign.url, &d, &target).is_err());
        let incomplete = healthy(partial, &saved.classes)?;
        assert!(resumed.check_live(&incomplete.url, &d, &target).is_err());
        let release = d.id("dddddddddddd");
        resumed.begin(release.clone(), target.clone());
        let published = healthy(&release, &target)?;
        let (verified, _) = probe_releases(&published.url, &resumed.deploying_classes, None)?;
        assert_eq!(verified, release);
        resumed.complete(d, verified);
        assert!(resumed.observed.is_empty() && resumed.deploying.is_none());
        assert_eq!(resumed.profile, Some(Profile::Dev));
        assert!(!resumed.accepts_retry(partial) && !resumed.accepts_retry(old));
        Ok(())
    }

    #[test]
    fn interrupted_sync_only_accepts_the_recorded_old_or_attempted_release() {
        let open = State {
            deploying: Some("aabbccddeeff-dirty-window-100-".into()),
            ..state()
        };
        assert!(open.accepts_retry("123456789abc"));
        assert!(open.accepts_retry("aabbccddeeff-dirty-100"));
        assert!(open.accepts_retry("aabbccddeeff-dirty-123"));
        assert!(!open.accepts_retry("aabbccddeeff-dirty-99"));
        assert!(!open.accepts_retry("aabbccddeeff-dirty-bad"));
        assert!(!open.accepts_retry("666666666666-dirty-123"));
        assert!(!open.accepts_retry("aabbccddeeff"));

        let bounded = State {
            deploying: close_dirty_window("aabbccddeeff-dirty-window-100-", 150),
            ..state()
        };
        assert!(bounded.accepts_retry("aabbccddeeff-dirty-100"));
        assert!(bounded.accepts_retry("aabbccddeeff-dirty-150"));
        assert!(!bounded.accepts_retry("aabbccddeeff-dirty-99"));
        assert!(!bounded.accepts_retry("aabbccddeeff-dirty-151"));
        assert_eq!(
            parse_deployed_line("deployed aabbccddeeff-dirty-123, every object class answering it:"),
            Some("aabbccddeeff-dirty-123")
        );
        assert_eq!(parse_deployed_line("deployed not-valid!, every object class answering it:"), None);
    }

    #[test]
    fn legacy_dirty_publish_pins_exact_release_so_mismatch_stays_rejected_on_retry() -> Result<()> {
        let classes = Classes::from(["Registry".into()]);
        let mut saved = State {
            owned: Some(resources::Inventory::new()),
            classes: classes.clone(),
            ..state()
        };
        let window = "aabbccddeeff-dirty-window-100-";
        saved.begin(window.into(), classes.clone());
        let pinned = saved.record_publish_outcome(window, true, true, Some("aabbccddeeff-dirty-120"), 125)?;
        assert_eq!(pinned, "aabbccddeeff-dirty-120");

        // Reload as if inventory or post-deploy verification failed, while a
        // different same-HEAD dirty release B is actually live.
        let mut restarted: State = serde_json::from_slice(&serde_json::to_vec(&saved)?)?;
        let wrong = healthy("aabbccddeeff-dirty-121", &classes)?;
        let req = Publish { source: "sha256:abc".into(), profile: Profile::Release };
        assert!(restarted.check_live(&wrong.url, &req, &classes).is_err());
        assert!(!restarted.accepts_retry("aabbccddeeff-dirty-121"));
        assert!(restarted.accepts_retry("aabbccddeeff-dirty-120"));

        // Failed legacy exit closes the window immediately before inventory/probe.
        let mut failed = State {
            owned: Some(resources::Inventory::new()),
            classes: classes.clone(),
            ..state()
        };
        failed.begin(window.into(), classes.clone());
        let closed = failed.record_publish_outcome(window, true, false, None, 125)?;
        assert_eq!(closed, "aabbccddeeff-dirty-window-100-125");
        let reloaded: State = serde_json::from_slice(&serde_json::to_vec(&failed)?)?;
        assert!(reloaded.accepts_retry("aabbccddeeff-dirty-125"));
        assert!(!reloaded.accepts_retry("aabbccddeeff-dirty-126"));

        // Missing or mismatched ID on exit 0 still closes the window before save().
        let mut missing = State {
            owned: Some(resources::Inventory::new()),
            classes: classes.clone(),
            ..state()
        };
        missing.begin(window.into(), classes);
        assert!(missing.record_publish_outcome(window, true, true, None, 130).is_err());
        let reloaded_missing: State = serde_json::from_slice(&serde_json::to_vec(&missing)?)?;
        assert_eq!(reloaded_missing.deploying.as_deref(), Some("aabbccddeeff-dirty-window-100-130"));
        assert!(!reloaded_missing.accepts_retry("aabbccddeeff-dirty-131"));
        Ok(())
    }

    #[test]
    fn legacy_protocol_requires_full_verifiable_deploy_contract() -> Result<()> {
        let dir = std::env::temp_dir().join(devstack::random_hex(12));
        fs::create_dir_all(dir.join("xtask/src"))?;
        fs::write(dir.join("xtask/src/deploy.rs"), r#" "--pinned-only" "#)?;
        assert!(Protocol::at(&dir).is_err(), "pinned-only alone lacks admin, cleaner, --no-build and health endpoints");
        fs::write(
            dir.join("xtask/src/deploy.rs"),
            r#" "--pinned-only" "--no-build" "/healthz/objects" "/healthz/admin" "--cleaner" "#,
        )?;
        assert_eq!(Protocol::at(&dir)?, Protocol::Legacy);
        fs::remove_dir_all(dir)?;
        Ok(())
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
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "--no-gpg-sign",
                "-qm",
                "sample",
            ],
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
