//! Optional Calendar fixtures, pairings and disposable runs on a branch preview.
use super::*;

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
    options: Options,
    action: String,
    run: Option<String>,
    capture: Option<PathBuf>,
    program: Option<PathBuf>,
    skill: Option<PathBuf>,
    target: Option<String>,
    team: bool,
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
    if start {
        ensure!(it.next().map(String::as_str) == Some("calendar"), "{USAGE}");
    }
    let mut out = Args { action, ..Default::default() };
    while let Some(flag) = it.next() {
        if flag == "--team" && out.action == "run" && !out.team {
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
            "--dir" if matches!(out.action.as_str(), "skill" | "run") && out.skill.is_none() => out.skill = Some(value.into()),
            "--on" if start && out.target.is_none() && matches!(value.as_str(), "box" | "local" | "preview") => out.target = Some(value.clone()),
            "--config" if start && out.options.config.is_none() => out.options.config = Some(value.into()),
            "--attach" if start && out.options.attach.is_none() && devstack::valid_branch(value) && !matches!(value.as_str(), "preview" | "production") => {
                out.options.attach = Some(value.clone())
            }
            "--release" if start && out.options.release.is_none() && fragment_core::release::valid(value) => out.options.release = Some(value.clone()),
            "--run" if change && out.run.is_none() => out.run = Some(value.clone()),
            "--exec" if out.action == "run" && out.program.is_none() => out.program = Some(value.into()),
            "--capture" if matches!(out.action.as_str(), "open" | "run") && out.capture.is_none() => out.capture = Some(value.into()),
            _ => bail!("{USAGE}"),
        }
    }
    if matches!(out.target.as_deref(), Some("box" | "local")) {
        ensure!(
            out.program.is_some()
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

impl Environment {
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
        facts["scenario"] = json!("calendar");
        facts["target"] = json!("preview");
        facts["branch"] = json!(self.state.branch);
        facts["release"] = json!(self.state.release);
        facts["source"] = json!(self.state.source);
        facts["attached"] = json!(self.state.attached);
        facts["images"] = json!(pinned_images(&self.deployment)
            .iter()
            .filter_map(|p| p.split_once('@').map(|(_, d)| d))
            .collect::<Vec<_>>());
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
    let current = || active.as_deref().context("no active run. Use scenario up calendar");
    match args.action.as_str() {
        "status" => {
            return Ok(
                json!({"version":1,"branch":env.state.branch,"release":env.state.release,"attached":env.state.attached,
            "active":active,"pending":env.state.pending}),
            )
        }
        "paths" => {
            return Ok(env.paths(current()?));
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
    if let Some(target @ ("box" | "local")) = args.target.as_deref() {
        return disposable(&devstack::repo_root().canonicalize()?, target, args.program.as_deref().context(USAGE)?);
    }
    let seed = matches!(args.action.as_str(), "up" | "run");
    let result = with_environment(
        &args.options,
        seed,
        |root| {
            ensure!(
                root.join("templates/calendar").is_dir(),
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
}
