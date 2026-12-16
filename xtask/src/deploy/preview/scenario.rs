//! Persistent and disposable scenarios on a branch preview.
use super::*;
use devstack::scenario::{check_path, check_role, role_dir, roles};
use fragment_core::levers::{E2E_LABEL_PREFIX, E2E_PAID_CALLS_MAX};

const USAGE: &str = "cargo xtask scenario
  up calendar [--on preview] [--config <dev.jsonc>] [--attach <branch> --release <commit>]
  up world [--roles <a,b,...>] [--max-paid-calls <N>] [--exec <trusted-seed-program>] [preview deployment options]
  run world [--roles <a,b,...>] [--max-paid-calls <N>] --exec <trusted-program> [preview deployment options]
  status | paths | open [--role <role>] [--path </relative/path>] [--capture <png>]
  reset --run <id> [--exec <trusted-seed-program>] | sync --run <id> | down --run <id>
  run calendar (--capture <png> | --exec <trusted-program>) [--dir <skill-directory>] [same deployment options as up]
  run calendar --on local|box --exec <trusted-program>  (replay the built release in cell/build)
  run calendar --team --exec <trusted-program> [preview deployment options]
  skill --run <id> --dir <skill-directory>
  clean
  teardown --branch <managed-name> [--dry-run]    after down, irreversible
  --checkout <path> targets another trusted Fragment worktree. A deployment
  runs its code with the dev account token.
up reuses this worktree's run. reset replaces its people. Only a new world
runs a seed program. Supply it again on reset. down removes only
that run. clean retries interrupted run cleanup. An attached branch is never
deployed to or torn down. Set CHROME_BIN to an isolated launcher for open/run.";

#[derive(Default)]
struct Args {
    options: Options,
    action: String,
    run: Option<String>,
    capture: Option<PathBuf>,
    program: Option<PathBuf>,
    skill: Option<PathBuf>,
    target: Option<String>,
    team: bool,
    world: bool,
    roles: Option<Vec<String>>,
    paid: Option<u64>,
    role: Option<String>,
    path: Option<String>,
}

fn parse(args: &[String]) -> Result<Args> {
    let mut it = args.iter();
    let action = it.next().context(USAGE)?.clone();
    let start = matches!(action.as_str(), "up" | "run");
    let change = matches!(action.as_str(), "reset" | "sync" | "down" | "skill");
    ensure!(
        start || change || matches!(action.as_str(), "open" | "status" | "paths" | "clean" | "teardown"),
        "{USAGE}"
    );
    let scenario = if start { it.next().context(USAGE)?.as_str() } else { "" };
    ensure!(!start || matches!(scenario, "calendar" | "world"), "{USAGE}");
    let world = scenario == "world";
    let mut out = Args { action, world, ..Default::default() };
    while let Some(flag) = it.next() {
        if flag == "--team" && !world && out.action == "run" && !out.team {
            out.team = true;
            continue;
        }
        if flag == "--dry-run" && out.action == "teardown" && !out.options.dry {
            out.options.dry = true;
            continue;
        }
        let value = it.next().filter(|v| !v.starts_with("--")).context(USAGE)?;
        match flag.as_str() {
            "--branch" if out.action == "teardown" && out.options.branch.is_none() => out.options.branch = Some(value.clone()),
            "--checkout" if out.options.checkout.is_none() => out.options.checkout = Some(value.into()),
            "--dir" if !world && matches!(out.action.as_str(), "skill" | "run") && out.skill.is_none() => out.skill = Some(value.into()),
            "--on" if start && out.target.is_none() && matches!(value.as_str(), "box" | "local" | "preview") => out.target = Some(value.clone()),
            "--config" if start && out.options.config.is_none() => out.options.config = Some(value.into()),
            "--attach" if start && out.options.attach.is_none() && devstack::valid_branch(value) && !matches!(value.as_str(), "preview" | "production") => {
                out.options.attach = Some(value.clone())
            }
            "--release" if start && out.options.release.is_none() && fragment_core::release::valid(value) => out.options.release = Some(value.clone()),
            "--run" if change && out.run.is_none() => out.run = Some(value.clone()),
            "--roles" if world && out.roles.is_none() => out.roles = Some(roles(value)?),
            "--max-paid-calls" if world && out.paid.is_none() => {
                let n = value.parse::<u64>().context("--max-paid-calls needs a whole number")?;
                ensure!(n <= E2E_PAID_CALLS_MAX, "--max-paid-calls is at most {E2E_PAID_CALLS_MAX}");
                out.paid = Some(n);
            }
            "--role" if out.action == "open" && out.role.is_none() => {
                check_role(value)?;
                out.role = Some(value.clone());
            }
            "--path" if out.action == "open" && out.path.is_none() => {
                check_path(value)?;
                out.path = Some(value.clone());
            }
            "--exec" if (world || matches!(out.action.as_str(), "run" | "reset")) && out.program.is_none() => out.program = Some(value.into()),
            "--capture" if !world && matches!(out.action.as_str(), "open" | "run") && out.capture.is_none() => out.capture = Some(value.into()),
            _ => bail!("{USAGE}"),
        }
    }
    if matches!(out.target.as_deref(), Some("box" | "local")) {
        ensure!(
            !world && out.program.is_some()
                && out.options.checkout.is_none()
                && out.options.config.is_none()
                && out.options.attach.is_none()
                && out.skill.is_none()
                && !out.team,
            "use run calendar --on box|local --exec <program>"
        );
    }
    ensure!(!out.team || (out.program.is_some() && out.skill.is_none()), "use --team with --exec");
    ensure!((out.action == "teardown") == out.options.branch.is_some(), "{USAGE}");
    ensure!(out.action != "skill" || out.skill.is_some(), "{USAGE}");
    ensure!(
        out.options.attach.is_some() == out.options.release.is_some()
            && change == out.run.is_some()
            && (out.action != "run" || out.capture.is_some() != out.program.is_some()),
        "{USAGE}"
    );
    Ok(out)
}

struct World {
    roles: Vec<String>,
    paid: u64,
}

impl World {
    fn recorded(facts: &Value) -> Result<Option<Self>> {
        if facts["scenario"] != "world" {
            return Ok(None);
        }
        let people = facts["people"].as_object().context("missing world roles")?;
        ensure!(people.contains_key("owner"), "missing owner");
        let roles = devstack::scenario::role_names(people.keys().map(String::as_str))?;
        let paid = facts["providers"]["paid_calls"].as_u64().context("missing world budget")?;
        ensure!(paid <= E2E_PAID_CALLS_MAX, "invalid world budget");
        Ok(Some(Self { roles, paid }))
    }
}

// Omission is allowed, explicit null is not. Deserialize the envelope as a
// struct so duplicate fields cannot hide an earlier value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    #[serde(default, deserialize_with = "present")]
    landing_path: Option<String>,
    #[serde(default)]
    fragments: serde_json::Map<String, Value>,
    #[serde(default, deserialize_with = "present")]
    world: Option<serde_json::Map<String, Value>>,
}

fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn apply_receipt(facts: &mut Value, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.trim_ascii_start().starts_with(b"{"), "expected a scenario receipt object");
    let receipt: Receipt = serde_json::from_slice(bytes).context("invalid scenario receipt")?;
    // Trusted programs must supply public metadata. Catch accidental copies
    // of the private handoff, CLI config, pairing journal or browser state.
    let mut objects = vec![&receipt.fragments];
    objects.extend(receipt.world.as_ref());
    let mut values = Vec::new();
    while let Some(object) = objects.pop() {
        for (key, value) in object {
            ensure!(
                !matches!(key.as_str(), "cli_home" | "storage_state" | "secret_key" | "cookies" | "email" | "session" | "token"),
                "private field in scenario receipt"
            );
            values.push(value);
        }
        while let Some(value) = values.pop() {
            match value {
                Value::Array(items) => values.extend(items),
                Value::Object(map) => objects.push(map),
                _ => (),
            }
        }
    }
    if let Some(path) = receipt.landing_path {
        check_path(&path)?;
        facts["url"] = json!(format!("{}{path}", facts["platform"].as_str().context("missing platform")?));
    }
    facts["fragments"].as_object_mut().context("missing fragments")?.extend(receipt.fragments);
    if let Some(world) = receipt.world {
        facts["world"] = Value::Object(world);
    }
    Ok(())
}

impl Environment {
    fn invoke(&self, action: &str, id: &str) -> Result<()> {
        self.invoke_with(action, id, None, None)
    }

    fn invoke_with(&self, action: &str, id: &str, world: Option<&World>, args: Option<&Args>) -> Result<()> {
        let binaries = devstack::repo_root().join("target/scenario-tools");
        let mut command = Command::new(binaries.join("fragment-e2e"));
        for key in ["SKILL", "ROLES", "ROLE", "PATH"] {
            command.env_remove(format!("FRAGMENT_SCENARIO_{key}"));
        }
        if let Some(world) = world {
            command.env("FRAGMENT_SCENARIO_ROLES", world.roles.join(","));
        }
        if let Some(args) = args {
            if let Some(path) = &args.skill {
                command.env("FRAGMENT_SCENARIO_SKILL", path.canonicalize()?);
            }
            if let Some(role) = &args.role {
                command.env("FRAGMENT_SCENARIO_ROLE", role);
            }
            if let Some(path) = &args.path {
                command.env("FRAGMENT_SCENARIO_PATH", path);
            }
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
            .arg(world.map_or(0, |w| w.paid).to_string())
            .arg("--secret-file")
            .arg(crate::deploy::expand(
                self.deployment.test_secret_file.as_deref().context("missing test secret")?,
            ))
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
        ensure!(
            facts["run"] == id && facts["platform"] == format!("https://{}", self.host()?),
            "wrong run directory"
        );
        facts["version"] = json!(1);
        if facts.get("scenario").is_none() || facts["scenario"] == "calendar" {
            facts["scenario"] = json!("calendar");
            facts["providers"] = json!({"sign_in":"test","calendar":"native","paid_calls":0});
        } else {
            ensure!(facts["scenario"] == "world", "unknown scenario");
        }
        let mark = names(&self.deployment, Some(&self.state.branch))?.label_suffix.context("missing branch mark")?;
        facts["label_prefix"] = json!(format!("{E2E_LABEL_PREFIX}{id}-"));
        facts["label_room"] = json!(fragment_proto::label_room(&mark));
        facts["target"] = json!("preview");
        facts["branch"] = json!(self.state.branch);
        facts["release"] = json!(self.state.release);
        facts["source"] = json!(self.state.source);
        facts["attached"] = json!(self.state.attached);
        facts["images"] = json!(pinned_images(&self.deployment)
            .iter()
            .filter_map(|p| p.split_once('@').map(|(_, d)| d))
            .collect::<Vec<_>>());
        Ok(facts)
    }

    fn paths(&self, id: &str, facts: &Value) -> Result<Value> {
        let dir = self.dir.join(id);
        let mut paths = json!({"run":id,"cli_home":dir.join("cli"),"storage_state":dir.join("storage.json"),"people":{}});
        for role in facts["people"].as_object().context("missing scenario people")?.keys() {
            let person = role_dir(&dir, role)?;
            paths["people"][role] = json!({"cli_home":person.join("cli"),"storage_state":person.join("storage.json")});
        }
        if facts["scenario"] == "calendar" && dir.join("viewer.json").is_file() {
            paths["viewer"] = json!({"cli_home":dir.join("viewer"),"storage_state":dir.join("viewer.json")});
            paths["people"]["viewer"] = paths["viewer"].clone();
        }
        Ok(paths)
    }

    // Keep the lock and the pending run until the consumer has finished.
    // Only trusted local programs should receive the run's credentials.
    fn consume(&self, id: &str, manifest: &mut Value, program: &Path) -> Result<()> {
        let dir = self.dir.join(id);
        let public = dir.join("scenario.json");
        let private = dir.join("paths.json");
        write(&public, &serde_json::to_vec(manifest)?)?;
        write(&private, &serde_json::to_vec(&self.paths(id, manifest)?)?)?;
        let receipt = dir.join("receipt.json");
        let mut command = Command::new(program);
        command.env_remove("FRAGMENT_SCENARIO_RECEIPT");
        if manifest["scenario"] == "world" {
            command.env("FRAGMENT_SCENARIO_RECEIPT", &receipt);
        }
        let status = command
            .env("FRAGMENT_SCENARIO", public)
            .env("FRAGMENT_SCENARIO_PATHS", private)
            .env_remove("CLOUDFLARE_API_TOKEN")
            .stdin(self.guard.try_clone()?)
            .stdout(Stdio::from(std::io::stderr()))
            .status()?;
        ensure!(status.success(), "scenario program exited with {status}");
        if manifest["scenario"] == "world" && receipt.try_exists()? {
            ensure!(fs::symlink_metadata(&receipt)?.is_file(), "expected a regular receipt file");
            apply_receipt(manifest, &fs::read(receipt)?)?;
            write(&dir.join("facts.json"), &serde_json::to_vec(manifest)?)?;
            write(&dir.join("scenario.json"), &serde_json::to_vec(manifest)?)?;
        }
        Ok(())
    }

    fn active_world(&self, id: &str, args: &Args) -> Result<Option<World>> {
        let facts = self.manifest(id)?;
        let recorded = World::recorded(&facts)?;
        if args.action == "up" {
            ensure!(args.world == recorded.is_some(), "different active scenario. Use scenario down --run {id} first");
            if let Some(world) = &recorded {
                ensure!(
                    args.paid.is_none_or(|n| n == world.paid)
                        && args.roles.as_ref().is_none_or(|r| *r == world.roles),
                    "different active roles or budget. Use scenario down --run {id} first"
                );
                if args.program.is_some() {
                    eprintln!("Reusing the active world. To seed again use reset --run {id} --exec <program>.");
                }
            }
        }
        if recorded.is_some() {
            ensure!(args.action != "skill", "skill requires a calendar scenario");
            if let Some(role) = &args.role {
                ensure!(facts["people"].get(role).is_some(), "unknown world role {role}");
            }
        } else {
            ensure!(args.program.is_none(), "reset --exec requires a world scenario");
            ensure!(
                args.path.as_deref().is_none_or(|p| p == "/schedules") && args.role.as_deref().is_none_or(|r| r == "owner"),
                "calendar opens the owner's /schedules"
            );
        }
        Ok(recorded)
    }

    fn provision(&mut self, args: &Args, world: Option<&World>) -> Result<(String, Value)> {
        // Resolve a missing seed program before lending a fresh allowance.
        let program = args.program.as_deref().map(Path::canonicalize).transpose().context("cannot resolve scenario program")?;
        let id = self.seed(world)?;
        if args.skill.is_some() {
            self.invoke_with("skill", &id, None, Some(args))?;
        }
        if args.team {
            self.invoke("team", &id)?;
        }
        let mut evidence = self.manifest(&id)?;
        if args.team {
            ensure!(evidence["people"]["viewer"]["id"].is_string(), "missing viewer");
            evidence["providers"]["google_calendar"] = json!("simulated_events_list");
            evidence["checks"] = json!({"hidden_before_share":true,"viewer_read":true,"viewer_write_denied":true,"imported_all_day":true});
        }
        if let Some(program) = &program {
            if args.action == "run" {
                evidence["disposable"] = json!(true);
            }
            self.consume(&id, &mut evidence, program)?;
            self.verify()?;
        } else if args.capture.is_some() {
            self.capture(&id, args)?;
            evidence["capture"] = json!(args.capture);
        }
        Ok((id, evidence))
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

    fn seed(&mut self, world: Option<&World>) -> Result<String> {
        let id = devstack::random_hex(5);
        let dir = self.dir.join(&id);
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        self.state.pending.push(id.clone());
        self.save()?;
        self.invoke_with(if world.is_some() { "seed-world" } else { "seed" }, &id, world, None)?;
        Ok(id)
    }

    fn capture(&self, id: &str, args: &Args) -> Result<()> {
        let path = args.capture.as_deref().context(USAGE)?;
        self.invoke_with("capture", id, None, Some(args))?;
        let mut out = File::options().write(true).create_new(true).mode(0o600).open(path)?;
        std::io::copy(&mut File::open(self.dir.join(id).join("capture.png"))?, &mut out)?;
        Ok(())
    }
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
    let version = fragment_core::blob::sha256_hex(
        &[
            fs::read(root.join("crates/e2e/src/hosted/scenario.rs"))?,
            fs::read(root.join("crates/e2e/src/main.rs"))?,
            fs::read(root.join("crates/e2e/src/hosted.rs"))?,
            fs::read(root.join("crates/e2e/src/hosted/sweep.rs"))?,
            fs::read(root.join("crates/e2e/src/api.rs"))?,
            fs::read(root.join("crates/e2e/src/browser.rs"))?,
            fs::read(root.join("crates/devstack/src/scenario.rs"))?,
            fs::read(root.join("crates/core/src/levers.rs"))?,
            fs::read(root.join("crates/proto/src/lib.rs"))?,
            fs::read(root.join("cli/src/main.rs"))?,
            fs::read(root.join("xtask/src/deploy/preview/scenario.rs"))?,
        ]
        .concat(),
    );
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
    if let Some(id) = &args.run {
        env.state.require_run(id)?;
    }
    let active = env.state.active.clone();
    let current = || active.as_deref().context("no active run. Use scenario up calendar or up world");
    match args.action.as_str() {
        "status" => {
            return Ok(
                json!({"version":1,"branch":env.state.branch,"release":env.state.release,"attached":env.state.attached,
            "active":active,"pending":env.state.pending}),
            )
        }
        "paths" => {
            return env.paths(current()?, &env.manifest(current()?)?);
        }
        _ => (),
    }
    ensure!(!env.state.retiring, "teardown in progress. Retry teardown --branch {}", env.state.branch);
    if let Some(path) = &args.capture {
        ensure!(!path.try_exists()?, "capture already exists: {}", path.display());
    }
    let cleaning = matches!(args.action.as_str(), "clean" | "down");
    if args.action == "clean" && env.state.pending.is_empty() {
        return Ok(json!({"pending":[]}));
    }
    let world = if args.action == "run" || (args.action == "up" && active.is_none()) {
        args.world.then(|| World {
            roles: args.roles.clone().unwrap_or_else(|| vec!["owner".into()]),
            paid: args.paid.unwrap_or(0),
        })
    } else if !cleaning {
        env.active_world(current()?, args)?
    } else {
        None
    };
    let before = env.state.source.clone();
    if args.action == "sync" || (!env.state.attached && env.state.active.is_none() && matches!(args.action.as_str(), "up" | "run")) {
        env.sync(env.state.profile.unwrap_or(Profile::Dev))?;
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
        "run" | "reset" | "up" if args.action != "up" || active.is_none() => {
            let disposable = args.action == "run";
            let result = env.provision(args, world.as_ref());
            // The previous active run stays published until the replacement
            // and its receipt have both succeeded.
            if let Ok((id, _)) = &result {
                if !disposable {
                    env.state.publish(id.clone());
                    env.save()?;
                }
            }
            if let Err(error) = env.clean() {
                return match result {
                    Err(cause) => Err(error.context(format!("scenario failed ({cause:#}) and cleanup is incomplete"))),
                    Ok(_) => Err(error),
                };
            }
            let (_, mut evidence) = result?;
            if disposable {
                evidence["cleaned"] = json!(true);
            }
            return Ok(evidence);
        }
        "skill" => env.invoke_with("skill", current()?, None, Some(args))?,
        "open" => match &args.capture {
            Some(_) => env.capture(current()?, args)?,
            None => env.invoke_with("open", current()?, None, Some(args))?,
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
    if let Some(target @ ("box" | "local")) = args.target.as_deref() {
        return disposable(&devstack::repo_root().canonicalize()?, target, args.program.as_deref().context(USAGE)?);
    }
    let seed = matches!(args.action.as_str(), "up" | "run");
    let result = with_environment(
        &args.options,
        seed,
        |root| {
            ensure!(
                args.world || root.join("templates/calendar").is_dir(),
                "this checkout lacks Calendar. Use a worktree containing the template or attach its deployed release"
            );
            Ok(())
        },
        |env| execute(env, &args),
    )?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(line: &str) -> Result<Args> {
        parse(&line.split_ascii_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn roles_are_unique_and_owner_counts_toward_the_limit() -> Result<()> {
        assert_eq!(roles("alex,owner,dev-1")?, ["owner", "alex", "dev-1"]);
        assert_eq!(roles("dev_2")?, ["owner", "dev_2"]);
        let others = (1..16).map(|i| format!("role{i}")).collect::<Vec<_>>().join(",");
        assert_eq!(roles(&others)?.len(), 16);
        assert!(roles(&format!("{others},extra")).is_err());
        for bad in ["", "a,", "O", "a b", "a/b", "..", "Å", "a,a", "owner,owner"] {
            assert!(roles(bad).is_err(), "{bad:?}");
        }
        Ok(())
    }

    #[test]
    fn receipt_only_updates_public_world_fields() -> Result<()> {
        let mut facts = json!({"platform":"https://p.example","fragments":{"a":"original"},"run":"0123456789"});
        apply_receipt(&mut facts, br#"{"landing_path":"/apps?q=1#list","fragments":{"b":"new"},"world":{"hash":"abc","ready":true}}"#)?;
        assert_eq!(facts["url"], "https://p.example/apps?q=1#list");
        assert_eq!(facts["fragments"], json!({"a":"original","b":"new"}));
        assert_eq!(facts["world"], json!({"hash":"abc","ready":true}));
        for bad in [
            "", "[]", "null", "{", r#"{"run":"other"}"#, r#"{"people":{}}"#, r#"{"world":null}"#,
            r#"{"fragments":[]}"#, r#"{"landing_path":1}"#, r#"{"landing_path":"/a","landing_path":"/b"}"#,
            r#"{"world":{"people":[{"cli_home":"/private"}]}}"#, r#"{"fragments":{"item":{"cookies":[]}}}"#,
        ] {
            assert!(apply_receipt(&mut facts, bad.as_bytes()).is_err(), "{bad:?}");
        }
        for bad in ["", "https://elsewhere", "relative", "//elsewhere", "/\\evil", "/\n/evil", "/\0", "/\u{7f}"] {
            assert!(apply_receipt(&mut facts, &serde_json::to_vec(&json!({"landing_path":bad}))?).is_err());
        }
        assert_eq!(facts["run"], "0123456789");
        Ok(())
    }

    #[test]
    fn legacy_preview_and_calendar_paths_and_world_reset_recipe() -> Result<()> {
        let dir = devstack::repo_root().join("target/xtask-tests").join(devstack::random_hex(8));
        let id = "0123456789";
        let run = dir.join(id);
        private(&run)?;
        let state: State = serde_json::from_value(json!({
            "root":dir,"branch":"sc-123456789abc","config":"dev.json","config_hash":"","attached":false,
            "release":"123456789abc","source":"test","active":id,"pending":[]
        }))?;
        state.validate(&dir)?;
        let deployment = serde_json::from_value(json!({
            "account_id":"acct","zone":"dev.example","host_secret":"host",
            "workos":{"client_id":"client","api_key":"key"},"codestorage":{"org":"org","private_key":"key"}
        }))?;
        let guard = lock(&dir.join("lock"))?;
        let mut env = Environment { dir: dir.clone(), state, deployment, guard };
        let platform = format!("https://{}", env.host()?);
        let mut facts = json!({"run":id,"platform":platform,"people":{"owner":{"id":"o"}},"fragments":{},"event_start_ms":123});
        write(&run.join("facts.json"), &serde_json::to_vec(&facts)?)?;
        let calendar = env.manifest(id)?;
        assert_eq!(calendar["scenario"], "calendar");
        assert_eq!(calendar["event_start_ms"], 123);
        assert_eq!(calendar["providers"], json!({"sign_in":"test","calendar":"native","paid_calls":0}));
        let owner = json!({"cli_home":run.join("cli"),"storage_state":run.join("storage.json")});
        write(&run.join("viewer.json"), b"{}")?;
        let paths = execute(&mut env, &args("paths")?)?;
        assert_eq!(paths["people"]["owner"], owner);
        assert_eq!(paths["viewer"], json!({"cli_home":run.join("viewer"),"storage_state":run.join("viewer.json")}));
        assert_eq!(paths["people"]["viewer"], paths["viewer"]);
        assert!(execute(&mut env, &args("up world")?).is_err());
        assert!(execute(&mut env, &args("reset --run 0123456789 --exec ./seed")?).is_err());

        facts["scenario"] = json!("world");
        facts["people"]["viewer"] = json!({"id":"v"});
        facts["providers"] = json!({"sign_in":"test","paid_calls":17});
        write(&run.join("facts.json"), &serde_json::to_vec(&facts)?)?;
        let mut world = env.manifest(id)?;
        assert_eq!(world["label_prefix"], "e2e-0123456789-");
        assert_eq!(world["label_room"], fragment_proto::label_room("--sc-123456789abc"));
        assert_eq!(world["version"], 1);
        assert_eq!(world["scenario"], "world");
        assert_eq!(world["people"], facts["people"]);
        assert!(!world.to_string().contains("storage.json"));
        let recipe = World::recorded(&world)?.unwrap();
        assert_eq!(recipe.roles, ["owner", "viewer"]);
        assert_eq!(recipe.paid, 17);
        let paths = execute(&mut env, &args("paths")?)?;
        assert_eq!(paths["cli_home"], owner["cli_home"]);
        assert_eq!(paths["storage_state"], owner["storage_state"]);
        assert_eq!(paths["people"]["owner"], owner);
        assert_eq!(paths["people"]["viewer"], json!({"cli_home":run.join("roles/viewer/cli"),"storage_state":run.join("roles/viewer/storage.json")}));
        assert!(paths.get("viewer").is_none());
        assert!(execute(&mut env, &args("up world --max-paid-calls 0")?).is_err());
        assert!(execute(&mut env, &args("open --role unknown")?).is_err());

        let program = dir.join("seed");
        write(&program, br#"#!/bin/sh
set -eu
test -f "$FRAGMENT_SCENARIO"
test -f "$FRAGMENT_SCENARIO_PATHS"
test -z "${CLOUDFLARE_API_TOKEN+x}"
printf '%s' '{"landing_path":"/apps","world":{"fixture":"demo"}}' > "$FRAGMENT_SCENARIO_RECEIPT"
"#)?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
        env.consume(id, &mut world, &program)?;
        assert_eq!(env.manifest(id)?["url"], format!("{platform}/apps"));
        assert_eq!(world["world"]["fixture"], "demo");
        let private: Value = serde_json::from_slice(&fs::read(run.join("paths.json"))?)?;
        assert_eq!(private, paths);

        // Standalone routes such as /cli are also valid receipt landing paths.
        write(&program, br#"#!/bin/sh
set -eu
printf '%s' '{"landing_path":"/cli","world":{"fixture":"cli-demo"}}' > "$FRAGMENT_SCENARIO_RECEIPT"
"#)?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
        env.consume(id, &mut world, &program)?;
        assert_eq!(env.manifest(id)?["url"], format!("{platform}/cli"));
        assert_eq!(world["world"]["fixture"], "cli-demo");
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn explicit_target_and_mutation_scope() {
        for ok in [
            "up world",
            "up world --roles lead,owner,dev_1,dev-2 --max-paid-calls 200 --exec ./seed --checkout /branch",
            "run world --on preview --exec ./score --config dev --attach cal-test --release 123456789abc",
            "open --role lead --path /chat?tab=1 --capture shot.png",
            "reset --run 1234567890 --exec ./seed",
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
            "run world",
            "run world --capture clip.png",
            "run world --on local --exec ./film",
            "run world --team --exec ./film",
            "run world --dir skill --exec ./film",
            "up world --roles a,,b",
            "up world --roles a,a",
            "up world --roles owner,owner",
            "up world --roles a,../b",
            "up world --roles Alice",
            "up world --max-paid-calls 201",
            "up world --max-paid-calls -1",
            "up calendar --roles a",
            "run calendar --max-paid-calls 1 --exec ./film",
            "open --role ../owner",
            "open --path //example.com",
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
}
