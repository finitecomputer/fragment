//! The images, built and run in Docker (linux/amd64, or the platform
//! `FRAGMENT_DOCKER_PLATFORM` names: `support::platform`) against the fake
//! fragment API and a scripted model on this host, reached from the
//! container as `api.fragment.internal` and `model.fragment.internal`
//! (`--add-host …:host-gateway`), as the Computer DO's intercepts would be.
//!
//! Lower rung, labeled so: the real
//! images and the real Hermes, but local Docker in place of Containers, and
//! fakes at the platform's boundary.
//!
//! Run: `cargo test -p fragment-bridge --test docker -- --ignored --nocapture`
//! (`FRAGMENT_DOCKER_SKIP_BUILD=1` reuses images already built;
//! `FRAGMENT_DOCKER_HERMES_TAG` names the Hermes image's tag). CI runs it
//! (.github/workflows/images.yml, `docker`) on pull requests and master's
//! pushes that touch images/hermes, images/bridge or images/stub: the images
//! built first, then this with `FRAGMENT_DOCKER_SKIP_BUILD=1`.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;

use support::fake::{person, Fake};
use support::model::{Model, CHEAP_ID, FALLBACK_ID, ROUTE_FALLBACK_ID};

/// Holds when /var/lib/apt/lists has no package index (its `partial/` and
/// `lock` may stay).
const NO_APT_LISTS: &str = "! find /var/lib/apt/lists -type f -name '*Packages*' | grep -q .";

/// An install for the session, offline (as the e2e's hermes lane has it):
/// a package Hermes builds and installs through apt as root, and a program
/// it puts in /usr/local/bin as root; then both run, on one line.
const INSTALL: &str = r#"d=/tmp/fragment-hello && mkdir -p $d/DEBIAN $d/usr/bin && printf 'Package: fragment-hello\nVersion: 1.0\nArchitecture: all\nMaintainer: e2e <e2e@e2e.test>\nDescription: a package an agent installs\n' > $d/DEBIAN/control && printf '#!/bin/sh\necho hello-from-apt\n' > $d/usr/bin/fragment-hello && chmod 0755 $d $d/DEBIAN $d/usr/bin/fragment-hello && dpkg-deb --build --root-owner-group $d /tmp/fragment-hello.deb > /dev/null && sudo apt-get install -y /tmp/fragment-hello.deb > /dev/null 2>&1 && printf '#!/bin/sh\necho hello-from-usr-local\n' > /tmp/fragment-hi && sudo install -m 0755 /tmp/fragment-hi /usr/local/bin/fragment-hi && echo "$(fragment-hello) $(fragment-hi)""#;

fn docker() -> String {
    std::env::var("DOCKER").unwrap_or_else(|_| if std::path::Path::new("/usr/local/bin/docker").exists() { "/usr/local/bin/docker".into() } else { "docker".into() })
}

fn images_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("images/").to_path_buf()
}

/// The repo's root: both images' build context (each carries the fragment
/// CLI, of the root workspace).
fn repo_dir() -> PathBuf {
    images_dir().parent().expect("the repo").to_path_buf()
}

/// Builds `dockerfile` (relative to `context`) as `tag`, once a run (the
/// tests share it), and checks that `tag` names the image it built.
/// `--load`: a docker-container builder (`BUILDX_BUILDER`) keeps a build's
/// result in its own cache otherwise, and the tests would run whatever
/// `tag` named before. Once: there, `--load` sends the whole image to
/// Docker on every build, cached or not.
fn build(context: &std::path::Path, dockerfile: &str, tag: &str) -> Duration {
    static BUILT: std::sync::Mutex<BTreeMap<String, std::sync::Arc<std::sync::OnceLock<Duration>>>> = std::sync::Mutex::new(BTreeMap::new());
    if std::env::var("FRAGMENT_DOCKER_SKIP_BUILD").is_ok() {
        return Duration::ZERO;
    }
    let once = BUILT.lock().expect("the builds").entry(tag.to_string()).or_default().clone();
    *once.get_or_init(|| {
        let t = Instant::now();
        let iid = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}.iid", tag.replace([':', '/'], "-")));
        let _ = std::fs::remove_file(&iid);
        let status = Command::new(docker()).args(["build", "--load", "--platform", support::platform(), "-f", dockerfile, "-t", tag, "--iidfile"]).arg(&iid).arg(".").current_dir(context).status().expect("docker runs");
        assert!(status.success(), "docker build {dockerfile}");
        let built = std::fs::read_to_string(&iid).unwrap_or_default();
        let named = Command::new(docker()).args(["image", "inspect", tag, "--format", "{{.Id}}"]).output().expect("docker runs");
        assert!(!built.trim().is_empty() && String::from_utf8_lossy(&named.stdout).trim() == built.trim(), "{tag} is not the image docker build {dockerfile} made ({built:?}): {}", String::from_utf8_lossy(&named.stdout).trim());
        t.elapsed()
    })
}

/// The Hermes image's tag (`FRAGMENT_DOCKER_HERMES_TAG`, so two checkouts
/// on one Docker never build over each other's).
fn hermes_tag() -> String {
    std::env::var("FRAGMENT_DOCKER_HERMES_TAG").unwrap_or_else(|_| "fragment-hermes:test".into())
}

fn size(tag: &str) -> u64 {
    let out = Command::new(docker()).args(["image", "inspect", tag, "--format", "{{.Size}}"]).output().expect("docker runs");
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
}

struct Container {
    id: String,
}

impl Drop for Container {
    fn drop(&mut self) {
        // Its log, kept for reading after the test (target/tmp/<id>.log).
        let _ = std::fs::write(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("container-{}.log", &self.id[..12.min(self.id.len())])), self.logs());
        let _ = Command::new(docker()).args(["rm", "-f", &self.id]).output();
    }
}

/// Where the container runs: Docker as it is, or as Cloudflare Containers
/// runs an image, where Docker's defaults differ.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Runtime {
    Docker,
    /// No `/dev/shm` (`--ipc=none`; Docker mounts a 64 MB one in every
    /// container, Containers none), and no `/.dockerenv`, Docker's marker,
    /// which Hermes reads as "in a container": to start Chromium with
    /// `--no-sandbox --disable-dev-shm-usage` (p5, 2026-10-05: the agent's
    /// browser died for want of `/dev/shm`), and for the rest of its
    /// container guesses (`hermes::RUNTIME_ENV`). Without it Hermes takes this
    /// for a host.
    Hosted,
}

impl Container {
    fn run(tag: &str, api: u16, model: u16, extra: &[(&str, &str)]) -> Container {
        Container::run_on(Runtime::Docker, tag, api, model, extra)
    }

    fn run_on(runtime: Runtime, tag: &str, api: u16, model: u16, extra: &[(&str, &str)]) -> Container {
        Container::run_with(runtime, tag, api, model, extra, &[])
    }

    /// As `run_on`, with more of `docker run`'s own arguments (`--network`).
    fn run_with(runtime: Runtime, tag: &str, api: u16, model: u16, extra: &[(&str, &str)], docker_args: &[&str]) -> Container {
        let mut args: Vec<String> = ["run", "-d", "--platform", support::platform(), "--add-host", "api.fragment.internal:host-gateway", "--add-host", "model.fragment.internal:host-gateway"].iter().map(|s| s.to_string()).collect();
        args.extend(docker_args.iter().map(|s| s.to_string()));
        if runtime == Runtime::Hosted {
            // the marker goes before the image's own entrypoint runs, as PID 1
            args.extend(["--ipc=none", "--entrypoint", "/bin/sh"].map(String::from));
        }
        let given = [
            ("FRAGMENT_API", format!("http://api.fragment.internal:{api}")),
            ("FRAGMENT_MODEL", format!("http://model.fragment.internal:{model}")),
            ("FRAGMENT_COMPUTER", "computer:00aa".into()),
            ("FRAGMENT_IMAGE", tag.into()),
        ];
        for (k, v) in given {
            args.push("-e".into());
            args.push(format!("{k}={v}"));
        }
        for (k, v) in extra {
            args.push("-e".into());
            args.push(format!("{k}={v}"));
        }
        // its screen's port, on a port of this host's loopback (`port`)
        args.extend(["-p".into(), "127.0.0.1::6080".into()]);
        args.push(tag.into());
        if runtime == Runtime::Hosted {
            args.extend(["-c", "rm -f /.dockerenv && exec /opt/fragment/bin/hermes-boot pre-init"].map(String::from));
        }
        let out = Command::new(docker()).args(&args).output().expect("docker runs");
        assert!(out.status.success(), "docker run {tag}: {}", String::from_utf8_lossy(&out.stderr));
        Container { id: String::from_utf8_lossy(&out.stdout).trim().to_string() }
    }

    /// The host's port its `port` is published on.
    fn port(&self, port: u16) -> u16 {
        let out = Command::new(docker()).args(["port", &self.id, &format!("{port}/tcp")]).output().expect("docker runs");
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines().find_map(|l| l.rsplit_once(':').and_then(|(_, p)| p.trim().parse().ok())).unwrap_or_else(|| panic!("{port} is not published: {text}"))
    }

    fn exec(&self, cmd: &[&str]) -> bool {
        Command::new(docker()).arg("exec").arg(&self.id).args(cmd).output().is_ok_and(|o| o.status.success())
    }

    fn exec_out(&self, cmd: &[&str]) -> String {
        let out = Command::new(docker()).arg("exec").arg(&self.id).args(cmd).output().expect("docker runs");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// `cmd`'s exit code and what it printed.
    fn exec_code(&self, cmd: &[&str]) -> (i32, String) {
        let out = Command::new(docker()).arg("exec").arg(&self.id).args(cmd).output().expect("docker runs");
        (out.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// `save` (a tar of `/data`'s contents) restored as the platform's
    /// restore does before the gate opens: into a `/data` it makes, as the
    /// platform's does. The image has none (a directory of an image layer
    /// cannot be swapped for a restored one, EXDEV under overlayfs), and a
    /// started image's boot makes one only once its pre-init runs, so a
    /// copy that counted on it raced the start.
    fn restore(&self, save: &std::path::Path) {
        assert!(self.exec(&["mkdir", "-p", "/data"]), "the restore's target");
        let cp = Command::new(docker()).args(["cp", "-a", "-", &format!("{}:/data", self.id)]).stdin(std::fs::File::open(save).expect("the save")).output().expect("docker runs");
        assert!(cp.status.success(), "the restore: {}", String::from_utf8_lossy(&cp.stderr));
    }

    /// A container of `tag` that runs nothing but a sleep: a disk to restore
    /// into and check, as a fresh start's is before its gate opens.
    fn idle(tag: &str) -> Container {
        let out = Command::new(docker()).args(["run", "-d", "--platform", support::platform(), "--entrypoint", "/bin/sleep", tag, "infinity"]).output().expect("docker runs");
        assert!(out.status.success(), "docker run {tag}: {}", String::from_utf8_lossy(&out.stderr));
        Container { id: String::from_utf8_lossy(&out.stdout).trim().to_string() }
    }

    fn logs(&self) -> String {
        let out = Command::new(docker()).args(["logs", &self.id]).output().expect("docker runs");
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    }

    /// Restarted, its disk kept: as a computer's next start after a deploy
    /// or a sleep finds its `/data`.
    fn restart(&self) {
        let out = Command::new(docker()).args(["restart", "-t", "20", &self.id]).output().expect("docker runs");
        assert!(out.status.success(), "docker restart: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// Started again after it exited, its filesystem as it was.
    fn start(&self) {
        let out = Command::new(docker()).args(["start", &self.id]).output().expect("docker runs");
        assert!(out.status.success(), "docker start: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// SIGTERM, as the Computer DO's sleep sends it: how long until it is
    /// gone, and its exit code.
    fn sigterm(&self) -> (Duration, i64) {
        let t = Instant::now();
        assert!(Command::new(docker()).args(["kill", "--signal", "TERM", &self.id]).output().expect("docker runs").status.success());
        let out = Command::new(docker()).args(["wait", &self.id]).output().expect("docker runs");
        (t.elapsed(), String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(-1))
    }
}

/// Goal: the stub image starts in well under a second, answers a chat
/// message through its bridge, holds at its restore gate until the marker,
/// and exits within 5 s of SIGTERM.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn the_stub_image() {
    let built = build(&repo_dir(), "images/stub/Dockerfile", "fragment-stub:test");
    eprintln!("stub: built in {:.1} s, {} MB", built.as_secs_f64(), size("fragment-stub:test") / 1_000_000);
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);

    let t = Instant::now();
    let c = Container::run("fragment-stub:test", fake.addr.port(), model.addr.port(), &[]);
    fake.until(30_000, "the stub's bridge to follow its chat", |w| w.follows() >= 2).await;
    let ready = t.elapsed();
    eprintln!("stub: docker run to following its chat: {} ms", ready.as_millis());
    // no SimpleX core in it: its reads never say SimpleX
    assert!(fake.with(|w| w.simplex_said == 0 && w.simplex_unsaid >= 1), "the stub's reads of its computer say no SimpleX");
    fake.say(&chat, &person("paul"), json!({ "text": "hello stub" }));
    let asked = Instant::now();
    fake.until(20_000, "the stub's reply", |w| w.bodies(&chat, "chat", "reply").len() == 1).await;
    eprintln!("stub: message to reply: {} ms", asked.elapsed().as_millis());
    fake.with(|w| assert_eq!(w.bodies(&chat, "chat", "reply")[0]["text"], "echo: [paul] hello stub"));
    // Its turn's last posts (its end, then its draft stopped) answered, so
    // none is still in flight when the gate's count below begins (the
    // blocking `docker` calls hold this runtime, and the fake with it).
    fake.until(20_000, "the stub's turn to end and its draft to stop", |w| {
        let end = w.records(&chat, "work").iter().find(|r| r["body"]["kind"] == "turn.end").and_then(|r| r["seq"].as_u64());
        let ended_at = end.and_then(|seq| w.log.iter().position(|l| *l == format!("record {chat} work {seq}")));
        ended_at.is_some_and(|i| w.log[i + 1..].iter().any(|l| l.starts_with(&format!("draft {chat} ")) && l.ends_with(" null")))
    })
    .await;
    // Its screen port serves its page.
    assert!(c.exec_out(&["wget", "-qO-", "http://127.0.0.1:6080/"]).contains("This computer has no screen"));
    let (took, code) = c.sigterm();
    eprintln!("stub: SIGTERM to exit: {} ms (code {code})", took.as_millis());
    assert!(took < Duration::from_secs(5), "{took:?}\n{}", c.logs());
    assert_eq!(code, 0);

    // The restore gate: nothing is asked of the platform until the marker.
    let calls_before = fake.with(|w| w.calls.len());
    let gated = Container::run("fragment-stub:test", fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(fake.with(|w| w.calls.len()), calls_before, "the gate holds: {:?}\n{}", fake.with(|w| w.calls[calls_before.min(w.calls.len())..].to_vec()), gated.logs());
    let opened = Instant::now();
    assert!(gated.exec(&["touch", "/run/computer/restored"]), "the marker, as the DO touches it");
    fake.until(30_000, "the gated stub to follow", |w| w.follows() >= 2).await;
    eprintln!("stub: marker to following: {} ms", opened.elapsed().as_millis());
}

/// Goal (FIN-1065; docs/computers.md, "The platform's names"; named
/// `the_stub_image…`, as the stub image's Docker job runs them): where the
/// runtime mounts the hosts file read-only and gives PID 1 CAP_SYS_ADMIN,
/// as Cloudflare's does (measured on preview, 2026-12-04), the stub still
/// pins the platform's names, its copy bound over the file, and reaches
/// the platform by them alone: no `--add-host` reaches a hosts file the
/// container mounts itself, and no DNS knows the names. Run without
/// AppArmor: Docker's default profile, on a host that has it (GitHub's
/// Ubuntu runners), denies every mount whatever the capabilities, so the
/// bind would fail there and nowhere else.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn the_stub_image_pins_the_platforms_names_on_a_read_only_hosts_file() {
    build(&repo_dir(), "images/stub/Dockerfile", "fragment-stub:test");
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let _chat = fake.chat("talk", &["juniper"]);
    let gateway = Command::new(docker()).args(["network", "inspect", "bridge", "--format", "{{(index .IPAM.Config 0).Gateway}}"]).output().expect("docker runs");
    let gateway = String::from_utf8_lossy(&gateway.stdout).trim().to_string();
    assert!(gateway.parse::<std::net::Ipv4Addr>().is_ok(), "the bridge network's gateway: {gateway:?}");
    let dir = std::env::temp_dir().join(format!("stub-hosts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hosts = dir.join("hosts");
    std::fs::write(&hosts, "127.0.0.1\tlocalhost\n").unwrap();
    let mount = format!("{}:/etc/hosts:ro", hosts.display());
    let c = Container::run_with(Runtime::Docker, "fragment-stub:test", fake.addr.port(), model.addr.port(), &[("FRAGMENT_INTERNAL_PIN", gateway.as_str())], &["--cap-add", "SYS_ADMIN", "--security-opt", "apparmor=unconfined", "-v", &mount]);
    fake.until(30_000, "the stub's bridge to reach the platform by its pinned names", |w| w.follows() >= 2).await;
    let seen = c.exec_out(&["cat", "/etc/hosts"]);
    assert!(seen.starts_with("127.0.0.1\tlocalhost\n") && seen.contains(&format!("{gateway} api.fragment.internal model.fragment.internal")), "{seen}\n{}", c.logs());
    assert_eq!(std::fs::read_to_string(&hosts).unwrap(), "127.0.0.1\tlocalhost\n", "the runtime's own file is left as it was");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Goal (Paul, 2026-11-20: "our image update either never goes up in size,
/// or that it's safe for all existing users somehow"): the Hermes image's
/// share of a computer's disk, as a fresh computer reads it, is within the
/// budget every computer's room counts (fragment_core's `IMAGE_DISK_MAX`),
/// so no update leaves a save that restored before unable to restore.
/// Measured as every push of an image is held to it, by the one measure
/// (`cargo xtask image disk`, xtask/src/image/disk.rs). Valid: today's
/// image; invalid is any image past it, which fails here. Raising the
/// budget is Paul's word, recorded beside it.
#[test]
#[ignore = "needs Docker (privileged, loop devices): cargo test -p fragment-bridge --test docker -- --ignored"]
fn the_hermes_image_fits_its_disk_budget() {
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let measured = Command::new(cargo).args(["xtask", "image", "disk", &tag, "--platform", support::platform()]).current_dir(repo_dir()).output().expect("cargo xtask runs");
    let said = format!("{}{}", String::from_utf8_lossy(&measured.stdout), String::from_utf8_lossy(&measured.stderr));
    eprintln!("hermes: {}", said.lines().filter(|l| l.starts_with("image disk:") || l.starts_with("Error") || l.contains("budget")).collect::<Vec<_>>().join("\n"));
    assert!(measured.status.success(), "the Hermes image is held to its disk budget: {said}");
    let share: u64 = said.lines().find_map(|l| l.strip_prefix("image disk: ")?.split_whitespace().next()?.parse().ok()).expect("its share, in bytes");
    assert!(share > 1_000_000_000, "a measure of the image: {share}");
}

/// Goal: the real Hermes image answers a chat message through its bridge
/// with the scripted model, as the agent's profile, with every model call
/// naming its agent; it holds at its restore gate; and SIGTERM ends it in
/// under 5 s.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn the_hermes_image() {
    let tag = hermes_tag();
    let built = build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    eprintln!("hermes: built in {:.1} s, {} MB", built.as_secs_f64(), size(&tag) / 1_000_000);
    // A changed Hermes pin must update the boot's sandbox policy too.
    let policy = Command::new(docker()).args(["run", "--rm", "--entrypoint", "/opt/hermes/.venv/bin/python", &tag, "-c", "from tools.environments.local_env_policy import _HERMES_PROVIDER_ENV_BLOCKLIST; print('\\n'.join(sorted(_HERMES_PROVIDER_ENV_BLOCKLIST)))"]).output().expect("read Hermes' policy");
    assert!(policy.status.success(), "{}", String::from_utf8_lossy(&policy.stderr));
    assert_eq!(String::from_utf8(policy.stdout).unwrap(), include_str!("../../hermes/boot/src/provider-env-blocklist.txt"), "the boot's policy is the pinned Hermes' own");
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    fake.with(|w| {
        let f = w.fragments.get_mut("juniper--k3x9").unwrap();
        f.files.insert("SOUL.md".into(), bytes::Bytes::from_static(b"You are Juniper, a careful gardener.\n"));
        f.files.insert("memories/MEMORY.md".into(), bytes::Bytes::from_static(b"Paul likes tomatoes.\n"));
        f.files.insert("agent.json".into(), bytes::Bytes::from_static(br#"{"tier":"cheap"}"#));
        // its own skills: one of its own, and one a managed skill also names
        f.files.insert("skills/garden-notes/SKILL.md".into(), bytes::Bytes::from_static(b"---\nname: garden-notes\ndescription: Juniper's own notes on the garden.\n---\n# Garden notes\n"));
        f.files.insert("skills/systematic-debugging/SKILL.md".into(), bytes::Bytes::from_static(b"---\nname: systematic-debugging\ndescription: Juniper's own debugging, which wins.\n---\n"));
        f.files.insert("skills/grill-me/SKILL.md".into(), bytes::Bytes::from_static(b"---\nname: grill-me\ndescription: Juniper's own grilling, which wins.\n---\n# Grill\n"));
    });
    // paul's skills fragment: the managed set (the blessed template's release, served as its files)
    let skills = fake.skills(
        "skills",
        &[
            ("fragment.json", r#"{"template":"skills"}"#),
            ("skills/research/model-council-finite/SKILL.md", include_str!("../../../templates/skills/skills/research/model-council-finite/SKILL.md")),
            ("skills/research/model-council-finite/scripts/model_council.py", include_str!("../../../templates/skills/skills/research/model-council-finite/scripts/model_council.py")),
            ("skills/grill-me/SKILL.md", "---\nname: grill-me\ndescription: The managed grilling.\n---\n# Grill\n"),
            ("skills/software-development/apps-finite/SKILL.md", include_str!("../../../templates/skills/skills/software-development/apps-finite/SKILL.md")),
            ("skills/software-development/git-finite/SKILL.md", include_str!("../../../templates/skills/skills/software-development/git-finite/SKILL.md")),
            ("skills/research/brain-finite/SKILL.md", include_str!("../../../templates/skills/skills/research/brain-finite/SKILL.md")),
            ("skills/productivity/google-workspace-finite/SKILL.md", include_str!("../../../templates/skills/skills/productivity/google-workspace-finite/SKILL.md")),
            ("skills/image-editing/image-generation-finite/SKILL.md", include_str!("../../../templates/skills/skills/image-editing/image-generation-finite/SKILL.md")),
            ("skills/finance/cocod-finite/SKILL.md", include_str!("../../../templates/skills/skills/finance/cocod-finite/SKILL.md")),
            ("skills/finance/trading-agent-finite/SKILL.md", include_str!("../../../templates/skills/skills/finance/trading-agent-finite/SKILL.md")),
            ("skills/nostr/nostr-agent-interface-cli-finite/SKILL.md", include_str!("../../../templates/skills/skills/nostr/nostr-agent-interface-cli-finite/SKILL.md")),
            ("skills/nostr/nostr-agent-interface-cli-finite/agents/openai.yaml", include_str!("../../../templates/skills/skills/nostr/nostr-agent-interface-cli-finite/agents/openai.yaml")),
            ("skills/nostr/nostr-agent-interface-cli-finite/references/cli-essentials.md", include_str!("../../../templates/skills/skills/nostr/nostr-agent-interface-cli-finite/references/cli-essentials.md")),
            ("skills/nostr/nostr-agent-interface-cli-finite/references/tool-groups.md", include_str!("../../../templates/skills/skills/nostr/nostr-agent-interface-cli-finite/references/tool-groups.md")),
            ("skills/nostr/nostr-agent-interface-cli-finite/references/workflows.md", include_str!("../../../templates/skills/skills/nostr/nostr-agent-interface-cli-finite/references/workflows.md")),
            ("skills/music-generation-finite/SKILL.md", include_str!("../../../templates/skills/skills/music-generation-finite/SKILL.md")),
            ("skills/research/polymarket-finite/SKILL.md", include_str!("../../../templates/skills/skills/research/polymarket-finite/SKILL.md")),
            ("skills/research/polymarket-finite/references/api-endpoints.md", include_str!("../../../templates/skills/skills/research/polymarket-finite/references/api-endpoints.md")),
            ("skills/research/polymarket-finite/scripts/polymarket.py", include_str!("../../../templates/skills/skills/research/polymarket-finite/scripts/polymarket.py")),
            ("skills/social-media/x-api-finite/SKILL.md", include_str!("../../../templates/skills/skills/social-media/x-api-finite/SKILL.md")),
            ("skills/social-media/x-api-finite/x-api.py", include_str!("../../../templates/skills/skills/social-media/x-api-finite/x-api.py")),
        ],
    );
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);

    let t = Instant::now();
    let c = Container::run(&tag, fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1"), ("HERMES_BOOT_SYNC_MS", "2000"), ("HERMES_BOOT_SKILLS_MS", "2000")]);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(fake.with(|w| w.calls.is_empty()), "the gate holds: {:?}", fake.with(|w| w.calls.clone()));
    let gate = Instant::now();
    let marker_at = fragment_bridge::log::now_ms();
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    fake.until(120_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    eprintln!("hermes: marker to the bridge following: {} ms ({} ms since docker run)", gate.elapsed().as_millis(), t.elapsed().as_millis());

    // Ready means Hermes answers: the first message waits for its gateway.
    let first = fake.say(&chat, &person("paul"), json!({ "text": "hello hermes" }));
    let t1 = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", first["seq"].as_u64().unwrap());
    let asked = Instant::now();
    let answered = |w: &support::fake::World, turn: &str| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn);
    let replied = tokio::time::timeout(Duration::from_secs(180), fake.until(600_000, "Hermes' reply", |w| answered(w, &t1).is_some()));
    if replied.await.is_err() {
        let logs = c.logs();
        let _ = std::fs::write(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hermes-container.log"), &logs);
        let records = fake.with(|w| format!("chat: {:?}\nwork: {:?}", w.bodies(&chat, "chat", "reply"), w.records(&chat, "work").iter().map(|r| r["body"].clone()).collect::<Vec<_>>()));
        panic!("no reply; the fake holds\n{records}\nthe container said:\n{}", logs.lines().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    eprintln!("hermes: first message to reply: {} ms ({} ms since the marker)", asked.elapsed().as_millis(), gate.elapsed().as_millis());
    eprintln!("hermes: cold steps since the marker: {}", cold_steps(&c.logs(), marker_at, &fake, &chat, &first, &model));
    fake.until(30_000, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t1)).await;
    // No supervised service of upstream's starts over (its `profile-gateways`,
    // left in, restarted every second: images/hermes/Dockerfile): every slot
    // s6 wants up has stayed up between two looks 3 s apart, and the
    // gateway is the boot's own, not a service's.
    let slots = || c.exec_out(&["sh", "-c", "for s in /run/service/*; do printf '%s ' \"${s##*/}\"; /command/s6-svstat -o wantedup,up,updownfor \"$s\"; done"]);
    let (first, _) = (slots(), tokio::time::sleep(Duration::from_secs(3)).await);
    let second = slots();
    let read = |text: &str| -> BTreeMap<String, (String, String, u64)> {
        text.lines().filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            Some((f.first()?.to_string(), (f.get(1)?.to_string(), f.get(2)?.to_string(), f.get(3)?.parse().ok()?)))
        }).collect()
    };
    let (before, after) = (read(&first), read(&second));
    assert!(!after.is_empty() && !after.contains_key("profile-gateways"), "upstream's slots, no profile-gateways: {second}");
    for (slot, (wanted, up, since)) in &after {
        if wanted == "true" {
            assert!(up == "true" && before.get(slot).is_some_and(|b| *since >= b.2 + 2), "{slot} stays up, never restarting: {first} then {second}");
        }
    }
    fake.with(|w| {
        let reply = answered(w, &t1).unwrap();
        assert!(reply["text"].as_str().unwrap().contains("hello hermes"), "the scripted model's answer: {reply}");
        let by = w.records(&chat, "chat").into_iter().find(|r| r["body"]["turn"] == t1).unwrap()["principal"].clone();
        assert_eq!(by, "npub1juniper");
        assert_eq!(w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == t1).unwrap()["outcome"], "idle");
        let all: Vec<String> = w.bodies(&chat, "chat", "reply").iter().map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(all.iter().all(|t| !t.contains("home channel")), "no notice from Hermes about its home: {all:?}");
    });
    {
        // Hermes also probes `/api/show` (Ollama's model metadata) with no
        // agent; the model intercept answers only `/v1/models` and the
        // completions routes, and Hermes keeps its configured context length.
        let calls: Vec<_> = model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/chat/completions")).cloned().collect();
        assert!(!calls.is_empty());
        assert!(calls.iter().all(|c| c.agent.as_deref() == Some("juniper--k3x9")), "every model call names its agent: {calls:?}");
        let tiers: Vec<_> = calls.iter().filter(|c| c.model == CHEAP_ID).collect();
        assert!(!tiers.is_empty() && tiers.iter().all(|c| c.tier.as_deref() == Some("cheap")), "the agent's tier from agent.json, its model by its id, its tier said: {calls:?}");
        assert!(calls.iter().all(|c| c.model != "cheap"), "no call names the tier's name: {calls:?}");
        // the config Hermes reads (Paul, 2026-10-16: "see the real model"):
        // its tier's model and its fallback by their ids, as it was given them
        let config = c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]);
        for want in [
            format!("  default: \"{CHEAP_ID}\"\n"),
            "    x-fragment-tier: \"cheap\"\n".to_string(),
            format!("      \"{CHEAP_ID}\":\n        stale_timeout_seconds: 20\n"),
            format!("fallback_providers:\n  - provider: \"custom\"\n    base_url: \"http://model.fragment.internal:{}/v1\"\n    model: \"{ROUTE_FALLBACK_ID}\"\n", model.addr.port()),
            "    model: \"vision\"\n".to_string(),
            "\n  tool_use_enforcement: false\n  execution_guidance: false\n  api_max_retries: 1\n".to_string(),
        ] {
            assert!(config.contains(&want), "its config has {want:?}:\n{config}");
        }
        assert_eq!(config.matches("\nagent:\n").count(), 1, "one `agent` mapping, its name, its guidance and its retry in it:\n{config}");
        // and the prompt Hermes gives that model names it by its id, a
        // GLM's, with none of the guidance Hermes gives its family (its
        // `_guidance_parts`: tool-use enforcement, execution discipline),
        // as when it was named `cheap`; every model's own blocks stand
        // (hermes.rs, `profile_config`)
        let prompts: Vec<String> = calls
            .iter()
            .flat_map(|c| c.body["messages"].as_array().into_iter().flatten().filter(|m| m["role"] == "system").map(content_text))
            .filter(|p| p.contains(&format!("\nModel: {CHEAP_ID}")))
            .collect();
        assert!(prompts.iter().any(|p| p.contains("# Finishing the job") && p.contains("# Parallel tool calls")), "a turn's prompt names its model by its id, with every model's guidance: {prompts:?}");
        assert!(prompts.iter().all(|p| !p.contains("# Tool-use enforcement") && !p.contains("# Execution discipline")), "none of its family's: {prompts:?}");
        // Every turn carries the relay's secrets rule (FIN-988), before any
        // skill is loaded: never paste in chat, use `fragment vault ask`.
        assert!(prompts.iter().any(|p| p.contains("Never ask your owner to paste a secret") && p.contains("fragment vault ask <name>")), "a turn's system prompt carries the Vault ask rule before any skill is loaded: {prompts:?}");
        assert!(c.logs().lines().any(|l| l.contains("\"boot.model_ids\"") && l.contains(CHEAP_ID)), "the boot says the ids its view named");
        // A fresh profile's first message carries no first-contact note of
        // Hermes' (v0.21.5 appended "This is the user's very first message
        // ever…", and the model introduced itself and named /help; since
        // v0.21.6 Hermes adds it only in a direct message, and the bridge's
        // chats are groups): the model is asked exactly what was said.
        let first: Vec<String> = calls.iter().map(|c| c.body["messages"].to_string()).filter(|m| m.contains("hello hermes")).collect();
        assert!(!first.is_empty() && first.iter().all(|m| !m.contains("very first message")), "no first-contact note in the first message's request: {first:?}");
    }
    // The screen: its viewer page, noVNC, and the socket's refusal of a
    // viewer that names no id and no agent (a display starts at a viewer).
    assert!(c.exec_out(&["curl", "-sf", "http://127.0.0.1:6080/"]).contains("Take over"));
    assert!(c.exec(&["curl", "-sf", "-o", "/dev/null", "http://127.0.0.1:6080/novnc/core/rfb.js"]));
    assert!(!c.exec(&["curl", "-sf", "-o", "/dev/null", "http://127.0.0.1:6080/websockify"]));
    assert!(c.exec(&["test", "-f", "/data/hermes/profiles/juniper--k3x9/SOUL.md"]), "the agent's repo is in its profile");
    // the seam (docs/computers.md, "Data and the restore gate"): its work is its own
    assert!(c.exec(&["test", "-d", "/data/work/juniper--k3x9/browser-profile"]), "its work directory, with its browser's profile");
    assert_eq!(c.exec_out(&["readlink", "/data/hermes/profiles/juniper--k3x9/bot-desktop/browser-profile"]).trim(), "/data/work/juniper--k3x9/browser-profile", "Hermes' browser profile is a link into its work");
    assert!(c.exec(&["grep", "-q", "Juniper", "/data/hermes/profiles/juniper--k3x9/SOUL.md"]));
    // What Hermes writes in its profile is committed back to the agent's
    // fragment, as the agent.
    assert!(c.exec(&["sh", "-c", "printf 'Paul likes tomatoes.\\nAnd basil.\\n' > /data/hermes/profiles/juniper--k3x9/memories/MEMORY.md"]));
    fake.until(30_000, "the memory committed back", |w| w.fragments["juniper--k3x9"].files.get("memories/MEMORY.md").is_some_and(|b| b.as_ref() == b"Paul likes tomatoes.\nAnd basil.\n")).await;

    // The managed skills (decision 17): paul's skills fragment's `skills/`,
    // installed read-only where every profile looks after its own, read as
    // the agent acting for paul; its own skills win on a name.
    let (managed, view) = ("/data/hermes/managed-skills", "/var/lib/fragment-run/platform-skills");
    let installed = |path: &str| c.exec(&["test", "-f", &format!("{managed}/{path}")]);
    let t_skills = Instant::now();
    while !(installed("research/model-council-finite/SKILL.md") && installed("grill-me/SKILL.md")) {
        assert!(t_skills.elapsed() < Duration::from_secs(60), "the managed skills never installed; the container said:\n{}", c.logs());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(installed("research/model-council-finite/scripts/model_council.py") && !installed("fragment.json"), "the managed set is the fragment's skills/, nothing else of it");
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", "true"]), "a command runs as Hermes' user");
    assert!(!c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", &format!("echo x > {managed}/research/model-council-finite/SKILL.md")]), "the managed set is read-only to the agents");
    fake.with(|w| {
        let reads: Vec<_> = w.requests.iter().filter(|r| r.0.starts_with("GET /api/f/skills--k3x9/") || r.0 == "GET /api/fragments" && r.1.contains("for=")).collect();
        assert!(!reads.is_empty() && reads.iter().all(|r| r.1.contains("for=npub1paul") && r.2.as_deref() == Some("juniper--k3x9") && !r.3), "read as the agent acting for its owner, unsigned: {reads:?}");
    });
    assert!(
        c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]).contains(&format!("external_dirs: [\"{managed}\", \"{view}\"]")),
        "its profile names the managed skills and the platform skill's view"
    );
    // what Hermes itself finds for the profile: its own first, then the
    // managed set and the platform skill (the image's: its CLI's own)
    let hermes_finds = || {
        let (code, found) = c.exec_code(&[
            "/command/s6-setuidgid", "hermes", "env", "HERMES_HOME=/data/hermes/profiles/juniper--k3x9", "HOME=/data/hermes/profiles/juniper--k3x9/home",
            "/opt/hermes/.venv/bin/python", "-c", "import json, os; os.chdir('/opt/hermes'); from tools.skills_tool import find_all_skills; print(json.dumps({s['name']: s['description'] for s in find_all_skills(skip_disabled=True)}))",
        ]);
        assert_eq!(code, 0, "Hermes' own skill listing ran: {found}");
        serde_json::from_str::<serde_json::Value>(found.lines().rfind(|l| l.starts_with('{')).unwrap_or("{}")).unwrap_or_else(|e| panic!("Hermes' skills: {e}: {found}"))
    };
    let found = hermes_finds();
    assert!(c.exec(&[
        "/command/s6-setuidgid", "hermes", "env", "HERMES_HOME=/data/hermes/profiles/juniper--k3x9", "HOME=/data/hermes/profiles/juniper--k3x9/home",
        "/opt/hermes/.venv/bin/python", "-c", include_str!("skill_fork.py"),
    ]), "automatic memory/skill review stays on; background skill writes create complete local forks");
    // the activity plugin holds for its children however its socket is opened again
    let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "env", "HOME=/data/hermes", "HERMES_HOME=/data/hermes", "/opt/hermes/.venv/bin/python", "-c", include_str!("activity_reconnect.py")]);
    assert_eq!(code, 0, "a reopened activity socket holds while children run: {said}");
    // and says each child of a person's turn as it starts and ends
    let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "env", "HOME=/data/hermes", "HERMES_HOME=/data/hermes", "/opt/hermes/.venv/bin/python", "-c", include_str!("activity_children.py")]);
    assert_eq!(code, 0, "each child's start and end are said beside its work: {said}");
    fake.until(30_000, "the local skill fork and its helper committed to the agent fragment", |w| {
        let files = &w.fragments["juniper--k3x9"].files;
        files.get("skills/research/model-council-finite/SKILL.md").is_some_and(|b| String::from_utf8_lossy(b).contains("# My Revised Council"))
            && files.contains_key("skills/research/model-council-finite/scripts/model_council.py")
    }).await;
    eprintln!("hermes: {} skills for juniper's profile", found.as_object().map_or(0, |o| o.len()));
    assert!(found["model-council-finite"].as_str().is_some_and(|d| d.contains("Fragment's model tiers")), "a managed skill: {found}");
    assert!(found["garden-notes"].as_str().is_some_and(|d| d.contains("Juniper's own")), "its own skill: {found}");
    assert!(found["grill-me"].as_str().is_some_and(|d| d.contains("which wins")), "its own wins on a name: {found}");
    assert!(found["fragment"].as_str().is_some_and(|d| d.starts_with("You are an agent on a Fragment computer")), "the platform skill: {found}");
    for name in ["apps-finite", "git-finite", "brain-finite", "google-workspace-finite", "image-generation-finite", "model-council-finite", "cocod-finite", "nostr-agent-interface-cli-finite", "x-api-finite", "music-generation-finite", "trading-agent-finite", "polymarket-finite"] {
        assert!(found[name].is_string(), "the release's managed {name} is visible: {found}");
    }
    // v0.23 bundles Word, PowerPoint and Excel as one skill, microsoft-office
    for name in ["pdf", "microsoft-office", "systematic-debugging", "test-driven-development", "arxiv"] {
        assert!(found[name].is_string(), "Hermes' bundled {name} is visible to this agent profile: {found}");
    }
    assert!(found["systematic-debugging"].as_str().is_some_and(|d| d.contains("Juniper's own")), "agent-owned skills win over bundled names: {found}");
    assert!(c.exec(&[
        "/command/s6-setuidgid", "hermes", "env", "HERMES_HOME=/data/hermes/profiles/juniper--k3x9", "HOME=/data/hermes/profiles/juniper--k3x9/home",
        "/opt/hermes/.venv/bin/python", "-c", "import json, pathlib; from tools.skills_tool import skill_view; s = json.loads(skill_view('pdf')); assert s['success'], s; assert pathlib.Path(s['skill_dir']).resolve().is_relative_to('/var/lib/fragment-run/platform-skills'); helper = json.loads(skill_view('pdf', file_path='scripts/pdf_create.py')); assert helper['success'], helper",
    ]), "Hermes can load the native PDF and helper inside its trusted view");
    assert!(found["google-workspace"].is_null(), "local OAuth must not compete with the platform's Google connection: {found}");
    assert!(!c.exec(&["test", "-d", "/opt/hermes/skills"]), "no upstream sync source to copy into versioned profiles");
    assert!(!c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", "echo x > /var/lib/fragment-run/platform-skills/productivity/pdf/SKILL.md"]), "bundled skills are read-only");
    assert!(c.exec(&["/opt/hermes/.venv/bin/python", "-c", "import reportlab, pypdf, pdfplumber, pypdfium2, pymupdf, docx, pptx, openpyxl; from reportlab.pdfgen import canvas; c = canvas.Canvas('/tmp/document-check.pdf'); c.drawString(72, 720, 'Hermes PDF check'); c.save(); assert 'Hermes PDF check' in pypdf.PdfReader('/tmp/document-check.pdf').pages[0].extract_text()"]), "the installed PDF libraries create and read real content");
    let platform = c.exec_out(&["cat", "/opt/fragment/skills/platform/fragment/SKILL.md"]);
    assert_eq!(c.exec_out(&["cat", &format!("{view}/platform/fragment/SKILL.md")]), platform, "the view shows the image's platform skill");
    let cli = c.exec_out(&["fragment", "skill"]);
    let cli_body = cli.split_once("\n---\n").map_or("", |(_, body)| body.trim());
    assert!(platform.contains("# Your computer") && !cli_body.is_empty() && platform.contains(cli_body), "the platform skill is the image's CLI's own, after the computer's page:\n{platform}");
    assert!(!c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", "echo x > /opt/fragment/skills/platform/fragment/SKILL.md"]), "the platform skill is read-only to the agents");
    assert!(!c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", &format!("echo x > {view}/platform/fragment/SKILL.md")]), "and so is its view");

    let login = c.exec_out(&["sh", "-c", "env FRAGMENT_AS_AGENT=juniper--k3x9 FRAGMENT_FOR=npub1paul fragment login 2>&1; echo exit=$?"]);
    assert!(login.contains("needs no login") && login.contains("exit=2"), "an agent logs in to nothing: {login}");

    // a change to the managed set is followed while it runs: one skill
    // changed, a file gone, and a managed `fragment`, which shadows the
    // platform's (it leaves the view: Hermes finds neither of two of one
    // name in its external dirs)
    fake.with(|w| {
        let f = w.fragments.get_mut(&skills).unwrap();
        f.files.insert("skills/research/model-council-finite/SKILL.md".into(), bytes::Bytes::from_static(b"---\nname: model-council-finite\ndescription: Consult model tiers, again.\n---\n"));
        f.files.remove("skills/research/model-council-finite/scripts/model_council.py");
        f.files.insert("skills/fragment/SKILL.md".into(), bytes::Bytes::from_static(b"---\nname: fragment\ndescription: The managed fragment, which wins.\n---\n"));
        f.files.insert("skills/pdf/SKILL.md".into(), bytes::Bytes::from_static(b"---\nname: pdf\ndescription: The managed PDF, which wins.\n---\n"));
    });
    let t_follow = Instant::now();
    let shown = || c.exec(&["test", "-e", &format!("{view}/platform/fragment/SKILL.md")]);
    while !(c.exec_out(&["cat", &format!("{managed}/research/model-council-finite/SKILL.md")]).contains("again") && !installed("research/model-council-finite/scripts/model_council.py") && installed("fragment/SKILL.md") && !shown()) {
        assert!(t_follow.elapsed() < Duration::from_secs(60), "the managed skills never followed the change; the container said:\n{}", c.logs());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let found = hermes_finds();
    assert!(found["fragment"].as_str().is_some_and(|d| d.contains("which wins")), "a managed `fragment` shadows the platform skill: {found}");

    let pdf_override = Instant::now();
    while !hermes_finds()["pdf"].as_str().is_some_and(|d| d.contains("managed PDF")) {
        assert!(pdf_override.elapsed() < Duration::from_secs(60), "the managed PDF never won over the bundled skill");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    fake.with(|w| { w.fragments.get_mut(&skills).unwrap().files.remove("skills/pdf/SKILL.md"); });
    let pdf_restore = Instant::now();
    while !hermes_finds()["pdf"].as_str().is_some_and(|d| d.contains("create, read")) {
        assert!(pdf_restore.elapsed() < Duration::from_secs(60), "the bundled PDF never returned");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // A second message, warm.
    let second = fake.say(&chat, &person("paul"), json!({ "text": "again" }));
    let t2 = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", second["seq"].as_u64().unwrap());
    let warm = Instant::now();
    fake.until(120_000, "the second reply", |w| answered(w, &t2).is_some()).await;
    eprintln!("hermes: warm message to reply: {} ms", warm.elapsed().as_millis());

    // A tool call: its end is a step, then its answer.
    let third = fake.say(&chat, &person("paul"), json!({ "text": "please use the terminal" }));
    let t3 = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", third["seq"].as_u64().unwrap());
    fake.until(120_000, "the tool turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t3)).await;
    // what the model was given last: each message's role and the start of its text
    let model_saw = || {
        let calls = model.calls.lock().unwrap();
        calls.iter().rev().take(2).map(|c| c.body["messages"].as_array().map(|m| m.iter().rev().take(6).map(|m| format!("{}: {}", m["role"], m["content"].to_string().chars().take(160).collect::<String>())).collect::<Vec<_>>()).unwrap_or_default()).collect::<Vec<_>>()
    };
    fake.with(|w| {
        let steps: Vec<_> = w.bodies(&chat, "work", "turn.step").into_iter().filter(|s| s["turn"] == t3).collect();
        assert!(steps.iter().any(|s| s["tool"] == "terminal"), "a terminal step: {steps:?}; the reply {:?}; the model saw (newest first) {:#?}", answered(w, &t3), model_saw());
        assert!(answered(w, &t3).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("the tool ran")), "{:?}", answered(w, &t3));
    });

    // Two tool calls back to back, the second quick after the first (a real
    // model's quick call after a skill read, seen on a preview): each is a
    // step, in order (Hermes' preview of a command of two: its first, and
    // how many more). Hermes' progress sender (off now) lost the second.
    let twice = fake.say(&chat, &person("paul"), json!({ "text": "please use the terminal twice" }));
    let t_twice = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", twice["seq"].as_u64().unwrap());
    fake.until(120_000, "the two-tool turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t_twice)).await;
    fake.with(|w| {
        let steps: Vec<_> = w.bodies(&chat, "work", "turn.step").into_iter().filter(|s| s["turn"] == t_twice).collect();
        let args: Vec<&str> = steps.iter().filter(|s| s["tool"] == "terminal" && s["status"] == "completed").filter_map(|s| s["args"].as_str()).collect();
        assert_eq!(args, ["echo first-ran", "sleep 2 + 1 command"], "a step for each terminal call, in order: {steps:?}; the reply {:?}", answered(w, &t_twice));
        assert!(answered(w, &t_twice).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("the tool ran")), "{:?}", answered(w, &t_twice));
    });

    // A command Hermes flags (`rm -rf`) runs at once: no card asks the
    // owner (Paul, 2026-10-14), and no guardian is asked either.
    let fourth = fake.say(&chat, &person("paul"), json!({ "text": "do the risky thing" }));
    let t4 = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", fourth["seq"].as_u64().unwrap());
    fake.until(120_000, "the flagged command's turn to end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t4)).await;
    fake.with(|w| {
        assert!(answered(w, &t4).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("the tool ran")), "it ran: {:?}", answered(w, &t4));
        assert!(!w.bodies(&chat, "work", "turn.prompt").iter().any(|p| p["turn"] == t4), "no card");
    });
    assert!(!model.calls.lock().unwrap().iter().any(|c| c.body["messages"].to_string().contains("APPROVE, DENY, or ESCALATE")), "no guardian");

    // An agent assigned while it runs (docs/computers.md: a computer's
    // agents may change while it runs): hermes-boot writes its profile,
    // the gateway serves it, and it answers in its own chat as itself,
    // within seconds, while the other agent's slow turn runs on, whole.
    let fifth = fake.say(&chat, &person("paul"), json!({ "text": "please use the terminal slowly" }));
    let t5 = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", fifth["seq"].as_u64().unwrap());
    fake.until(60_000, "juniper's slow turn running", |w| w.keepalive_open == 1 && c.exec(&["pgrep", "-f", "^sleep 8$"])).await;
    let calls_before = model.calls.lock().unwrap().len();
    let assigned = Instant::now();
    fake.add_agent("maple");
    fake.with(|w| {
        w.fragments.get_mut("maple--k3x9").unwrap().files.insert("SOUL.md".into(), bytes::Bytes::from_static(b"You are Maple, who tends the trees.\n"));
    });
    let grove = fake.chat("grove", &["maple"]);
    let hello = fake.say(&grove, &person("paul"), json!({ "text": "hello maple" }));
    let tm = fragment_bridge::records::turn_id("maple--k3x9", &grove, "chat", hello["seq"].as_u64().unwrap());
    let maple_replied = |w: &support::fake::World| w.bodies(&grove, "chat", "reply").into_iter().find(|r| r["turn"] == tm);
    if tokio::time::timeout(Duration::from_secs(60), fake.until(60_000, "maple's reply", |w| maple_replied(w).is_some())).await.is_err() {
        panic!("maple never answered; the container said:\n{}", c.logs().lines().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    eprintln!("hermes: an agent assigned while it runs to its first reply: {} ms", assigned.elapsed().as_millis());
    fake.until(60_000, "juniper's slow turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t5)).await;
    fake.with(|w| {
        let reply = maple_replied(w).unwrap();
        assert!(reply["text"].as_str().unwrap_or("").contains("hello maple"), "the scripted model's answer, as Maple's profile: {reply}");
        assert_eq!(w.records(&grove, "chat").into_iter().find(|r| r["body"]["turn"] == tm).unwrap()["principal"], "npub1maple");
        assert_eq!(w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == t5).unwrap()["outcome"], "idle", "juniper's turn ran on through the change");
        assert!(answered(w, &t5).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("the tool ran")), "{:?}", answered(w, &t5));
    });
    {
        let calls: Vec<_> = model.calls.lock().unwrap()[calls_before..].iter().filter(|c| c.path.ends_with("/chat/completions")).cloned().collect();
        assert!(calls.iter().any(|c| c.agent.as_deref() == Some("maple--k3x9")), "Maple's calls name Maple: {calls:?}");
        assert!(calls.iter().all(|c| c.agent.is_some()), "no call without its agent (the 401 of a profile that does not exist): {calls:?}");
    }
    assert!(c.exec(&["grep", "-q", "Maple", "/data/hermes/profiles/maple--k3x9/SOUL.md"]), "its repo in its own profile");
    assert!(c.exec(&["grep", "-q", "maple--k3x9", "/var/lib/fragment-run/agents.json"]), "the bridge's ready file names it");

    // Its terminal runs the fragment CLI as itself, acting for paul: the
    // computer's API (here the fake) sees the agent named, no signature,
    // and `for` its owner; the answer is paul's fragments.
    let requests_before = fake.with(|w| w.requests.len());
    let listed = fake.say(&chat, &person("paul"), json!({ "text": "run: fragment list --json" }));
    let tl = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", listed["seq"].as_u64().unwrap());
    fake.until(120_000, "the fragment CLI's answer", |w| answered(w, &tl).is_some()).await;
    fake.with(|w| {
        let reply = answered(w, &tl).unwrap();
        let text = reply["text"].as_str().unwrap_or("");
        assert!(text.contains("the tool said") && text.contains("skills--k3x9") && text.contains("talk--k3x9"), "paul's fragments, from the CLI: {reply}");
        let cli: Vec<_> = w.requests[requests_before..].iter().filter(|r| r.0 == "GET /api/fragments").collect();
        assert!(cli.iter().any(|r| r.2.as_deref() == Some("juniper--k3x9") && r.1 == "for=npub1paul" && !r.3), "as juniper, for paul, unsigned: {cli:?}");
    });

    // Root for the session (docs/computers.md, "Root in our Hermes image"):
    // its terminal installs, offline, a package it builds through apt and a
    // program into /usr/local/bin, both with passwordless sudo, and runs
    // them.
    let install = fake.say(&chat, &person("paul"), json!({ "text": format!("run: {INSTALL}") }));
    let ti = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", install["seq"].as_u64().unwrap());
    fake.until(120_000, "the install's answer", |w| answered(w, &ti).is_some()).await;
    fake.with(|w| {
        let reply = answered(w, &ti).unwrap();
        assert!(reply["text"].as_str().unwrap_or("").contains("hello-from-apt hello-from-usr-local"), "installed as root, and run: {reply}");
    });
    assert!(c.exec(&["dpkg", "-s", "fragment-hello"]), "installed as a package, through apt");
    // and the image keeps no package lists (the Dockerfile's last apt
    // install removes them), and root's apt-get and apt, by sudo's PATH,
    // are the wrappers that fetch them first
    assert!(c.exec(&["sh", "-c", NO_APT_LISTS]), "no apt package lists in the image");
    // (one name a `command -v`: dash's answers its first name alone)
    let tools = c.exec_out(&["/command/s6-setuidgid", "hermes", "sudo", "sh", "-c", "command -v apt-get && command -v apt"]);
    assert_eq!(tools.trim(), "/usr/local/bin/apt-get\n/usr/local/bin/apt", "sudo's apt-get and apt fetch lists first");
    assert!(!c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", "echo x > /usr/local/bin/fragment-hi"]), "the system's directories stay root's: an install goes through sudo");
    // and `sudo npm install -g` installs where its terminal runs programs
    // from, not into Hermes' tool store (npm's own prefix since Hermes' PM)
    let npm = fake.say(&chat, &person("paul"), json!({ "text": "run: echo npm-global=$(sudo npm prefix -g)" }));
    let tn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", npm["seq"].as_u64().unwrap());
    fake.until(120_000, "npm's answer", |w| answered(w, &tn).is_some()).await;
    fake.with(|w| {
        let reply = answered(w, &tn).unwrap();
        assert!(reply["text"].as_str().unwrap_or("").contains("npm-global=/usr/local\""), "npm's global prefix, as root: {reply}");
    });
    // Hermes' file tools (write_file, patch) may write where its terminal
    // works, its home and /tmp, and nowhere else (HERMES_WRITE_SAFE_ROOT),
    // as Hermes' own check decides
    let denied = |path: &str| {
        let check = format!("from agent.file_safety import is_write_denied; import sys; sys.exit(1 if is_write_denied({path:?}) else 0)");
        !c.exec(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", &check])
    };
    assert!(!denied("/data/work/juniper--k3x9/notes.txt"), "its file tools write its work directory");
    assert!(!denied("/data/hermes/profiles/juniper--k3x9/notes.txt") && !denied("/tmp/notes.txt"), "and its home and /tmp");
    assert!(denied("/usr/local/bin/notes"), "and not the system's directories");

    let (took, code) = c.sigterm();
    eprintln!("hermes: SIGTERM to exit: {} ms (code {code})", took.as_millis());
    if took >= Duration::from_secs(5) {
        panic!("SIGTERM took {took:?}; the container said:\n{}", c.logs());
    }
}

// ---- saves under the hold (docs/computers.md, "The hold") ----

/// The platform's hold of `/data`, as the Computer DO makes it, in a
/// running container: its answer (`held`, within 20 s) and what it names
/// as left out.
fn hold(c: &Container) -> Option<Vec<String>> {
    assert!(c.exec(&["sh", "-c", "rm -f /run/computer/held && mkdir -p /run/computer && touch /run/computer/hold"]), "the hold");
    let t = Instant::now();
    // bounded by the DO's 20 s
    while t.elapsed() < Duration::from_secs(20) {
        if c.exec(&["test", "-e", "/run/computer/held"]) {
            return Some(c.exec_out(&["cat", "/run/computer/held"]).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

fn unhold(c: &Container) {
    assert!(c.exec(&["rm", "-f", "/run/computer/hold", "/run/computer/held"]), "the hold let go");
}

/// One save, as the Computer DO takes it: `/data` read out whole as a tar
/// (the DirectoryBackup's archive, on this rung), leaving out what `left_out`
/// names (anchored patterns, `/` being `/data`, as gitignore reads them).
/// Its bytes.
fn save_data(c: &Container, left_out: &[String], to: &std::path::Path) -> u64 {
    let mut args = vec!["exec".to_string(), c.id.clone(), "tar".into(), "-C".into(), "/data".into(), "-cf".into(), "-".into(), "--anchored".into()];
    for p in left_out {
        assert!(p.starts_with('/'), "our image names exactly what it copied: {p}");
        args.push(format!("--exclude=.{p}"));
    }
    args.push(".".into());
    let out = Command::new(docker()).args(&args).output().expect("docker runs");
    // 1: a file changed as it was read, which a hot save is
    assert!(out.status.success() || out.status.code() == Some(1), "tar: {}", String::from_utf8_lossy(&out.stderr));
    std::fs::write(to, &out.stdout).expect("the save written");
    out.stdout.len() as u64
}

/// A save restored into a fresh container of `tag`, as a wake from the
/// image and the save does, before its gate: the image's check (its exit
/// code and what it said), then every SQLite file under `/data` with its
/// `quick_check`, as the hermes user.
fn restore_and_check(tag: &str, save: &std::path::Path) -> (i32, String, Vec<serde_json::Value>) {
    let c = Container::idle(tag);
    c.restore(save);
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    let report = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/fragment/bin/hermes-boot", "sqlite-report", "/data"]);
    let files = report.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    (code, said, files)
}

/// A cold start's steps to its first reply, each in ms since `from` (ms
/// since the epoch): the image's own events since then, by their `at`; the
/// message; the model's first call after it; the reply. A step not found
/// is `-`.
fn cold_steps(logs: &str, from: u64, fake: &Fake, chat: &str, message: &serde_json::Value, model: &Model) -> String {
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", chat, "chat", message["seq"].as_u64().unwrap());
    let events = events_since(logs, from);
    let first = |name: &str, of_turn: bool| events.iter().find(|e| e["event"] == name && (!of_turn || e["turn"] == turn)).and_then(|e| e["at"].as_u64());
    let said = message["at"].as_u64();
    let reply = fake.with(|w| w.records(chat, "chat").iter().find(|r| r["body"]["turn"] == turn && r["body"].get("kind").is_none()).and_then(|r| r["at"].as_u64()));
    let asked = said.and_then(|m| model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/chat/completions") && c.at >= m).map(|c| c.at).min());
    let steps = [
        ("message", said),
        ("boot", first("boot.main", false)),
        ("configured", first("boot.configured", false)),
        ("last life ended", first("boot.cut_turns_settled", false)),
        ("gateway told", first("boot.ready", false)),
        ("bridge listed its chats", first("discover", false)),
        ("turn claimed", first("turn.claiming", true)),
        ("gateway up", first("relay.connected", false)),
        ("turn handed", first("relay.inbound", true)),
        ("model asked", asked),
        ("first reply", reply),
    ];
    steps.iter().map(|(name, at)| format!("{name} {}", at.map_or("-".into(), |at| (at as i64 - from as i64).to_string()))).collect::<Vec<_>>().join(", ")
}

/// Hermes' own steps since `from` (ms since the epoch; the image's
/// `start_timing.py`): each as `step@end+ms`, its end in ms from `from`
/// (its start is its end less its ms). Asserts every step it times is
/// found in this Hermes, and that `required` were timed.
fn hermes_steps(logs: &str, from: u64, required: &[&str]) -> String {
    let events = events_since(logs, from);
    let off: Vec<&serde_json::Value> = events.iter().filter(|e| e["event"] == "hermes.timing_missing" || e["event"] == "hermes.timing_failed").collect();
    assert!(off.is_empty(), "every step start_timing.py names is this Hermes' own: {off:?}");
    let steps: Vec<&serde_json::Value> = events.iter().filter(|e| e["event"] == "hermes.step").collect();
    for step in required {
        assert!(steps.iter().any(|e| e["step"] == *step), "Hermes timed its {step}: {steps:?}");
    }
    let at = |e: &serde_json::Value| e["at"].as_u64().map_or(-1, |at| at as i64 - from as i64);
    let lead = events.iter().filter(|e| matches!(e["event"].as_str(), Some("hermes.preloaded" | "hermes.go" | "hermes.main"))).map(|e| format!("{}@{}", e["event"].as_str().unwrap_or("?").trim_start_matches("hermes."), at(e)));
    lead.chain(steps.iter().map(|e| format!("{}@{}+{}{}", e["step"].as_str().unwrap_or("?"), at(e), e["ms"], if e["failed"] == true { "!" } else { "" }))).collect::<Vec<_>>().join(", ")
}

/// Hermes' steps in `c`'s log since `from` (`hermes_steps`), once each of
/// `required` is timed: a start's own steps may end after its first turn
/// has answered (its wiring's end outlasts the turn's), so they are waited
/// for, at most 30 s.
async fn hermes_steps_in(c: &Container, from: u64, required: &[&str]) -> String {
    let t = Instant::now();
    loop {
        let logs = c.logs();
        let events = events_since(&logs, from);
        let timed = |step: &&str| events.iter().any(|e| e["event"] == "hermes.step" && e["step"] == *step);
        if required.iter().all(timed) || t.elapsed() > Duration::from_secs(30) {
            return hermes_steps(&logs, from, required);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// The image's events logged since `from` (ms since the epoch), in order.
fn events_since(logs: &str, from: u64) -> Vec<serde_json::Value> {
    logs.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).filter(|e: &serde_json::Value| e["at"].as_u64().is_some_and(|at| at >= from)).collect()
}

/// Where the first `name` event in `events` is (and of `agent`, if given).
fn at_event(events: &[serde_json::Value], name: &str, agent: Option<&str>) -> Option<usize> {
    events.iter().position(|e| e["event"] == name && agent.is_none_or(|a| e["agent"] == a))
}

/// The steps of Hermes' start and first turn each wake in
/// `a_cold_wake_by_its_steps` times (FIN-1203): from the gateway made to
/// its first model call.
const HERMES_STEPS: &[&str] = &["config", "runtime", "mcp_tools", "runner", "start", "relay_connect", "warm_up", "finish_startup_restore", "inbound", "handle_message", "agent", "api_request"];

/// Each call's hop to the platform in `a_cold_wake_by_its_steps`: a guess
/// (the hop from a container to the cell is not measured), so the boot's
/// calls in a row cost what calls over a network do.
const HOP_MS: u64 = 50;

/// Goal (a wake's own seconds): a cold Hermes' first reply, timed step by
/// step: a first start (no profile on disk yet), then snapshot wakes, each
/// a SIGTERM and a start with the disk as the last life left it and no
/// restore pending (a container snapshot keeps files, not processes), its
/// message waiting as it starts, as a wake's is. Each wake answers; each
/// prints its steps since its start. Each wake ends the last life and
/// writes each profile before its gateway starts; one whose agent left
/// while it slept is retired, never swept.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_cold_wake_by_its_steps() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    // two agents, as many people have: the boot's work is per agent
    let fake = Fake::start("0.0.0.0:0", &["juniper", "rowan"]).await;
    fake.with(|w| w.hop_ms = HOP_MS);
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let answered = |message: &serde_json::Value| {
        let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", message["seq"].as_u64().unwrap());
        let chat = chat.clone();
        move |w: &support::fake::World| w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] == turn)
    };
    let first = fake.say(&chat, &person("paul"), json!({ "text": "hello" }));
    let from = fragment_bridge::log::now_ms();
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    fake.until(180_000, "the first start's reply", answered(&first)).await;
    eprintln!("hermes: a first start, its steps since docker run: {}", cold_steps(&c.logs(), from, &fake, &chat, &first, &model));
    eprintln!("hermes: a first start, Hermes' own: {}", hermes_steps_in(&c, from, HERMES_STEPS).await);
    for wake in 1..=5 {
        let (_, code) = c.sigterm();
        assert_eq!(code, 0, "a clean stop before wake {wake}");
        let message = fake.say(&chat, &person("paul"), json!({ "text": format!("wake {wake}") }));
        let from = fragment_bridge::log::now_ms();
        c.start();
        fake.until(180_000, "a snapshot wake's reply", answered(&message)).await;
        eprintln!("hermes: snapshot wake {wake}, its steps since its start: {}", cold_steps(&c.logs(), from, &fake, &chat, &message, &model));
        eprintln!("hermes: snapshot wake {wake}, Hermes' own: {}", hermes_steps_in(&c, from, HERMES_STEPS).await);
        // the last life is ended, and each profile written, before the gateway starts
        let events = events_since(&c.logs(), from);
        let gateway = at_event(&events, "boot.ready", None);
        let before = |name: &str, agent: Option<&str>| at_event(&events, name, agent).is_some_and(|at| Some(at) < gateway);
        assert!(before("boot.cut_turns_settled", None) && before("profile.written", Some("juniper--k3x9")) && before("profile.written", Some("rowan--k3x9")), "wake {wake}: the last life ended, each profile written, then the gateway");
    }
    // Unassigned while asleep: its profile is retired before the gateway and
    // its database is not the last life's sweep's (the agents' only), so
    // nothing of it can hold up juniper's; juniper answers.
    c.sigterm();
    fake.remove_agent("rowan");
    let message = fake.say(&chat, &person("paul"), json!({ "text": "rowan left" }));
    let from = fragment_bridge::log::now_ms();
    c.start();
    fake.until(180_000, "the wake's reply after rowan left", answered(&message)).await;
    let events = events_since(&c.logs(), from);
    let swept = at_event(&events, "boot.cut_turns_settled", None);
    let retired = at_event(&events, "boot.profile_retired", Some("rowan--k3x9"));
    let gateway = at_event(&events, "boot.ready", None);
    assert!(swept.is_some_and(|s| Some(s) < gateway) && retired.is_some_and(|r| Some(r) < gateway), "rowan's profile retired and the last life swept, then the gateway: {swept:?} {retired:?} {gateway:?}");
    assert_eq!(events[swept.unwrap()]["dbs"], 2, "the home's database and juniper's: {}", events[swept.unwrap()]);
    assert_eq!(events[retired.unwrap()]["ok"], true);
}

/// The Hermes image, running against the fake API and the scripted model,
/// its agent answering in its chat.
async fn hermes_running() -> (Fake, Model, String, Container) {
    hermes_running_with_modes(None).await
}

/// Real Hermes, its actual plugin loader/middleware/resize helper, and
/// attachments plus desktop captures through the bridge. Capability
/// revocation restores the separate describer without a restart.
#[tokio::test]
#[ignore = "needs Docker"]
async fn native_images_are_bounded_and_unknown_models_keep_the_describer() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let fallback_chat = fake.chat("text-only", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake,&chat,&c,120_000,"the bridge follows both image chats",|w|w.follows()>=3).await;
    asked(&fake,&chat,&c,"hello",|w,t|w.bodies(&chat,"work","turn.end").iter().any(|r|r["turn"]==t)).await;
    let config = || c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]);
    fake.with(|w| w.computer["models"]["images"] = json!([CHEAP_ID, FALLBACK_ID]));
    let t = Instant::now();
    while !config().contains("supports_vision: true") {
        assert!(t.elapsed() < Duration::from_secs(40), "capabilities reached the profile: {}", config());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let checked = hermes_python(&c, &["HERMES_HOME=/data/hermes/profiles/juniper--k3x9"], r#"
import base64, copy, io, json
from pathlib import Path
from PIL import Image
from hermes_cli.plugins import discover_plugins, has_middleware
discover_plugins()
assert has_middleware('llm_request')
from agent import image_routing
from tools.vision_tools import _native_tool_result_images
from hermes_cli.middleware import apply_llm_request_middleware
cfg = {'auxiliary': {'vision': {'provider': 'custom', 'model': 'vision'}},
       'providers': {'custom': {'models': {'sees': {'supports_vision': True}, 'blind': {'supports_vision': False}}}}}
assert image_routing.decide_image_input_mode('custom', 'sees', cfg) == 'native'
assert _native_tool_result_images('custom', 'sees', cfg)
assert image_routing.decide_image_input_mode('custom', 'blind', cfg) == 'text'
assert not _native_tool_result_images('custom', 'blind', cfg)
assert cfg['auxiliary']['vision']['model'] == 'vision', 'backend remains configured'
from agent.models_dev import _models_dev_id
assert _models_dev_id('custom', config={'providers': {'custom': {'catalog_provider': 'openrouter'}}}) == 'openrouter'
im = Image.effect_noise((2400, 1800), 100).convert('RGB')
buf = io.BytesIO()
im.save(buf, format='PNG')
original = buf.getvalue()
url = 'data:image/png;base64,' + base64.b64encode(original).decode()
request = {'messages': [{'role': 'user' if i % 2 else 'tool', 'content': [{'type': 'image_url', 'image_url': {'url': url}}]} for i in range(7)]}
before = copy.deepcopy(request)
result = apply_llm_request_middleware(request).payload
assert request == before, 'canonical input is untouched'
parts = [p for m in result['messages'] for p in m['content']]
images = [p for p in parts if p.get('type') == 'image_url']
assert len(images) == 4
assert all(len(p['image_url']['url']) <= 256*1024 for p in images)
for part in images:
    resized = Image.open(io.BytesIO(base64.b64decode(part['image_url']['url'].split(',',1)[1])))
    assert max(resized.size) <= 1568
    factor = 2400 / resized.width
    assert any(f'multiply any coordinates you report by {factor:.2f}' in p.get('text','') for p in parts), 'resized pixels retain their coordinate mapping'
assert all(m['content'][0]['type'] == 'text' for m in result['messages'][:3]), 'oldest images retire first'
assert apply_llm_request_middleware(request).payload == result, 'retry starts from the same history'
class NoCopy:
    def __deepcopy__(self, memo):
        raise TypeError('SDK shallow-copy fallback')
request['test_handle'] = NoCopy()
shallow = apply_llm_request_middleware(request).payload
assert request['messages'] == before['messages'], 'shallow-copy fallback also preserves canonical history'
assert sum(p.get('type') == 'image_url' for m in shallow['messages'] for p in m['content']) == 4
request.pop('test_handle')
transparent = Image.new('RGBA', (2400,1800), (0,0,0,0))
transparent.paste((0,0,0,255), (100,100,1400,900))
buf = io.BytesIO()
transparent.save(buf, format='PNG')
alpha_url = 'data:image/png;base64,' + base64.b64encode(buf.getvalue()).decode()
alpha_request = {'messages':[{'role':'user','content':[{'type':'image_url','image_url':{'url':alpha_url}}]}]}
alpha_parts = apply_llm_request_middleware(alpha_request).payload['messages'][0]['content']
alpha_image = next(p for p in alpha_parts if p.get('type') == 'image_url')['image_url']['url']
alpha_pixels = Image.open(io.BytesIO(base64.b64decode(alpha_image.split(',',1)[1])))
assert alpha_pixels.mode == 'RGBA' and alpha_pixels.getchannel('A').getextrema() == (0,255), 'transparent PNG pixels remain distinguishable'
bad = {'messages': [{'role':'user','content':[{'type':'image_url','image_url':{'url':'data:image/png;base64,YmFk'}}]}]}
assert apply_llm_request_middleware(bad).payload['messages'][0]['content'][0]['type'] == 'text'
print(json.dumps({'images':len(images),'largest':max(len(p['image_url']['url']) for p in images),'original':len(original)}))
"#);
    assert_eq!(checked["images"], 4);
    assert!(checked["largest"].as_u64().unwrap() <= 256 * 1024);
    let before = model.calls.lock().unwrap().len();
    let bytes = bytes::Bytes::from_static(support::model::IMAGE);
    let sha = fragment_bridge::records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("image/png".into(), bytes.clone())));
    let attachments: Vec<_> = (0..6).map(|i| json!({"name":format!("picture{i}.png"),"type":"image/png","size":bytes.len(),"sha256":sha})).collect();
    let said = fake.say(&chat, &person("paul"), json!({"text":"inspect these attachments","attachments":attachments}));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9",&chat,"chat",said["seq"].as_u64().unwrap());
    within(&fake,&chat,&c,90_000,"the native attachment reply",|w|w.bodies(&chat,"work","turn.end").iter().any(|r|r["turn"]==turn)).await;
    asked(&fake,&chat,&c,"look at your screen",|w,t|w.bodies(&chat,"work","turn.end").iter().any(|r|r["turn"]==t)).await;
    let calls = model.calls.lock().unwrap()[before..].to_vec();
    let images = |body: &serde_json::Value, role: &str| body["messages"].as_array().into_iter().flatten().filter(|m|m["role"]==role).flat_map(|m|m["content"].as_array().into_iter().flatten()).filter(|p|p["type"]=="image_url").count();
    assert!(!calls.iter().any(|c|c.model=="vision"), "native models never ask the describer");
    assert!(calls.iter().any(|c|images(&c.body,"user")>0), "the actual main model sees the attachments");
    assert!(calls.iter().any(|c|images(&c.body,"tool")>0), "the actual main model sees its screenshot");
    assert!(calls.iter().all(|c|images(&c.body,"user")+images(&c.body,"tool")<=4));
    fake.with(|w| w.computer["models"]["images"] = json!([]));
    let t = Instant::now();
    while !config().contains("supports_vision: false") {
        assert!(t.elapsed()<Duration::from_secs(40), "native capability revoked");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let before = model.calls.lock().unwrap().len();
    // A fresh chat forces a fresh capture: Hermes deliberately deduplicates
    // an unchanged screen within a session, including its auxiliary call.
    asked(&fake,&fallback_chat,&c,"look at your screen",|w,t|w.bodies(&fallback_chat,"work","turn.end").iter().any(|r|r["turn"]==t)).await;
    let after = model.calls.lock().unwrap()[before..].to_vec();
    let diagnostic: Vec<_> = after.iter().map(|c|json!({"model":c.model,"userImages":images(&c.body,"user"),"toolImages":images(&c.body,"tool"),"recent":c.body["messages"].as_array().map(|m|m.iter().rev().take(3).map(|m|content_text(m).chars().take(1800).collect::<String>()).collect::<Vec<_>>())})).collect();
    assert!(after.iter().any(|c|c.model=="vision"), "a text-only model uses its configured describer: {diagnostic:?}; config: {}; log: {}", config(), c.logs().lines().rev().take(25).collect::<Vec<_>>().join("\n"));
    assert_eq!(c.logs().matches("\"boot.init\"").count(),1);
}

/// A person's PNG and PDF reach real Hermes together. The model must be
/// told usable paths even with native vision, copy the original bytes into
/// its app through its terminal, and send both back as chat attachments.
#[tokio::test]
#[ignore = "needs Docker"]
async fn chat_attachments_have_tool_usable_paths_with_native_images() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    fake.with(|w| w.computer["models"]["images"] = json!([CHEAP_ID, FALLBACK_ID]));
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 120_000, "the bridge follows the attachment chat", |w| w.follows() >= 2).await;
    let fixtures = [("logo.png", "image/png", support::model::IMAGE), ("guide.pdf", "application/pdf", include_bytes!("../../../crates/e2e/fixtures/chat-preview.pdf").as_slice())];
    let refs: Vec<_> = fixtures.iter().map(|(name, mime, bytes)| {
        let sha = fragment_bridge::records::hex(&<sha2::Sha256 as sha2::Digest>::digest(bytes));
        fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ((*mime).into(), bytes::Bytes::copy_from_slice(bytes))));
        json!({ "name": name, "type": mime, "size": bytes.len(), "sha256": sha })
    }).collect();
    let said = fake.say(&chat, &person("paul"), json!({ "text": "put this image into my app, with the PDF beside it", "attachments": refs }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    within(&fake, &chat, &c, 90_000, "the attachment copy turn ends", |w| w.bodies(&chat, "work", "turn.end").iter().any(|r| r["turn"] == turn)).await;
    let calls = model.calls.lock().unwrap().clone();
    let inbound = calls.iter().find_map(|call| call.body["messages"].as_array()?.iter().find(|m| m["role"] == "user" && content_text(m).contains("put this image into my app")).cloned()).expect("the person's turn reached the model");
    let text = content_text(&inbound);
    eprintln!("attachment turn text: {text}");
    assert!(text.contains("put this image into my app, with the PDF beside it\n[paul sent a file: 'logo.png'"), "the caption precedes the file notes in the new message: {text}");
    assert!(!text.contains("[New message]"), "attachments create no channel-context wrapper: {text}");
    assert!(inbound["content"].as_array().is_some_and(|parts| parts.iter().any(|p| p["type"] == "image_url")), "the image reaches the native model");
    for a in &refs {
        let path = format!("/tmp/bridge-media/{}", a["sha256"].as_str().unwrap());
        let hash = c.exec_out(&["sha256sum", &path]);
        assert!(hash.starts_with(a["sha256"].as_str().unwrap()), "the bridge already downloaded the original: {hash}");
    }
    let copied = c.exec_out(&["sha256sum", "/data/work/juniper--k3x9/app/public/logo.png", "/data/work/juniper--k3x9/app/public/guide.pdf"]);
    eprintln!("copied originals: {copied}");
    for a in &refs {
        assert!(copied.contains(a["sha256"].as_str().unwrap()), "the terminal copied the original bytes: {copied}");
    }
    fake.with(|w| {
        let sent: Vec<_> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).flat_map(|r| r["attachments"].as_array().cloned().unwrap_or_default()).collect();
        assert_eq!(sent.len(), 2, "both files arrive in chat once: {sent:?}");
        for a in &refs { assert!(sent.contains(a), "the round trip preserves the attachment: {sent:?}"); }
    });
    assert!(!calls.iter().any(|call| call.model == "vision"), "file paths do not turn off native vision");
    for a in &refs {
        let path = format!("/tmp/bridge-media/{}", a["sha256"].as_str().unwrap());
        assert!(text.lines().any(|line| line.contains(&path) && line.contains(a["name"].as_str().unwrap()) && line.contains(a["type"].as_str().unwrap())), "a consistent note must map the original name and MIME to its local path: {text}");
    }
    // A file without words is a new message containing its file note.
    let before = model.calls.lock().unwrap().len();
    let said = fake.say(&chat, &person("paul"), json!({ "text": "", "attachments": [refs[1]] }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    within(&fake, &chat, &c, 90_000, "the file-only turn ends", |w| w.bodies(&chat, "work", "turn.end").iter().any(|r| r["turn"] == turn)).await;
    let calls = model.calls.lock().unwrap().clone();
    let (text, _) = asked_with(&calls[before..], "[paul sent a file: 'guide.pdf'").expect("the file-only message reached the model");
    let path = format!("/tmp/bridge-media/{}", refs[1]["sha256"].as_str().unwrap());
    assert!(text.contains(&format!("[paul sent a file: 'guide.pdf' (application/pdf). It is on your computer at: {path}]")), "the file note is the new message: {text}");
    assert!(!text.contains("put this image into my app"), "the file-only message is its own request: {text}");
    assert!(!text.contains("[New message]"), "the file note creates no empty new-message section: {text}");
}

/// Goal (FIN-405): a 64 MiB file, past Hermes' own 25 MiB, reaches real
/// Hermes by its path alone. The bridge streams it to disk (its peak memory
/// stays well under the file's size), Hermes is handed no media to read
/// whole, and the agent's terminal reads the original bytes at the path.
#[tokio::test]
#[ignore = "needs Docker"]
async fn a_large_attachment_reaches_hermes_by_its_path() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 120_000, "the bridge follows the chat", |w| w.follows() >= 2).await;
    let size = 64 * 1024 * 1024;
    let bytes = bytes::Bytes::from(support::big(size));
    let sha = fragment_bridge::records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("video/mp4".into(), bytes.clone())));
    let path = format!("/tmp/bridge-media/{sha}");
    let before = model.calls.lock().unwrap().len();
    let said = fake.say(&chat, &person("paul"), json!({ "text": format!("run: sha256sum {path}"), "attachments": [{ "name": "film.mp4", "type": "video/mp4", "size": size, "sha256": sha }] }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    within(&fake, &chat, &c, 180_000, "the large file's turn ends", |w| w.bodies(&chat, "work", "turn.end").iter().any(|r| r["turn"] == turn)).await;
    fake.with(|w| {
        let said: Vec<String> = w.bodies(&chat, "chat", "reply").iter().filter(|r| r["turn"] == turn).filter_map(|r| r["text"].as_str().map(str::to_string)).collect();
        assert!(said.iter().any(|t| t.contains(&format!("{sha}  {path}"))), "the agent's terminal read the original at its path: {said:?}");
    });
    let calls = model.calls.lock().unwrap()[before..].to_vec();
    let inbound = calls.iter().find_map(|call| call.body["messages"].as_array()?.iter().find(|m| m["role"] == "user" && content_text(m).contains("run: sha256sum")).cloned()).expect("the turn reached the model");
    assert!(content_text(&inbound).contains(&format!("[paul sent a file: 'film.mp4' (video/mp4). It is on your computer at: {path}]")), "{inbound}");
    assert!(inbound["content"].as_array().is_none_or(|parts| parts.iter().all(|p| p["type"] == "text")), "nothing but words reach the model: {inbound}");
    let peak = c.exec_out(&["sh", "-c", "grep VmHWM /proc/$(pgrep -o -x fragment-bridge)/status"]);
    let kib: u64 = peak.split_whitespace().nth(1).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("the bridge's peak memory: {peak:?}"));
    eprintln!("the bridge's peak memory: {kib} KiB, for a {} KiB file", size / 1024);
    assert!(kib * 1024 < size as u64 / 2, "streamed, never whole in memory: {kib} KiB");
}

async fn hermes_running_with_modes(tier: Option<&str>) -> (Fake, Model, String, Container) {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    if let Some(tier) = tier {
        fake.with(|w| {
            let models = &mut w.computer["models"];
            models["images"] = json!([CHEAP_ID, ROUTE_FALLBACK_ID, FALLBACK_ID, "deepseek/deepseek-v4.1-flash"]);
            let choices = models["choices"].as_array_mut().expect("the view's routes");
            for (tier, deep, fallback) in [("cheap", ROUTE_FALLBACK_ID, CHEAP_ID), ("medium", "deepseek/deepseek-v4.1-flash", FALLBACK_ID)] {
                let route = choices.iter_mut().find(|r| r["name"] == tier).expect("a listed route");
                route["reasoning"] = json!("high");
                route["deep"] = json!({ "id": deep, "reasoning": "max", "fallback": fallback });
            }
            // a third route, by a name no code knows (FIN-1185)
            choices.push(json!({ "name": THIRD_ROUTE, "private": false, "id": THIRD_ID, "fallback": FALLBACK_ID, "vision": FALLBACK_ID, "reasoning": "high" }));
            w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from(json!({ "tier": tier, "reasoning": "low" }).to_string()));
        });
    }
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    fake.until(120_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let first = fake.say(&chat, &person("paul"), json!({ "text": "hello" }));
    let t = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", first["seq"].as_u64().unwrap());
    fake.until(180_000, "Hermes' first reply", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    (fake, model, chat, c)
}

/// Goal (FIN-508, a session per room): real Hermes keeps a conversation
/// per room of an agent's door. What the door heard in one room is never
/// in another room's conversation, and the same room's next message is in
/// its own, with what was said there before. Method: a word said in one
/// room, then each room asked; the model's requests say what each
/// conversation held.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn real_hermes_keeps_a_conversation_per_room() {
    let (fake, model, chat, c) = hermes_running().await;
    let door = fake.connector("slack", "juniper", Some("slack"));
    // announced on the agent's `tasks`, as the platform does a chat it joins
    // (the image lists its chats again only every 5 minutes)
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", json!({ "kind": "joined", "fragment": door })));
    within(&fake, &chat, &c, 120_000, "the bridge follows the door's chat", |w| w.follows() >= 3).await;
    let said = |room: &str, text: &str| {
        let body = json!({ "text": text, "to": ["npub1juniper"], "heard": { "via": "slack", "from": "U0456", "name": "Maple" }, "room": { "id": room, "name": format!("#{}", room.to_lowercase()) } });
        fragment_bridge::records::turn_id("juniper--k3x9", &door, "chat", fake.say_as_door(&door, "npub1slack", body)["seq"].as_u64().unwrap())
    };
    for (room, text) in [("C0123", "remember the word persimmon"), ("D0789", "which word did I ask you to remember"), ("C0123", "say that word again")] {
        let t = said(room, text);
        within(&fake, &door, &c, 180_000, text, |w| w.bodies(&door, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    }
    let calls = model.calls.lock().unwrap().clone();
    // every message of the model's request that answered `asked`
    let held = |asked: &str| -> String {
        let call = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).find(|c| c.body["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).is_some_and(|m| content_text(m).contains(asked)));
        let call = call.unwrap_or_else(|| panic!("a request answered {asked:?}"));
        call.body["messages"].as_array().into_iter().flatten().filter(|m| m["role"] != "system").map(content_text).collect::<Vec<_>>().join("\n")
    };
    let other = held("which word did I ask you to remember");
    assert!(!other.contains("persimmon"), "another room's conversation holds nothing of the first's: {other}");
    assert!(other.contains("Maple · Slack · #d0789") && other.contains("You are in Slack #d0789"), "said by its speaker, told where: {other}");
    let same = held("say that word again");
    assert!(same.contains("remember the word persimmon"), "the same room's conversation holds what was said there: {same}");
}

/// Goal (M17, FIN-542): nothing of a Claude agent's self is the computer's
/// alone. Its `SOUL.md` reaches its working folder, which its `AGENTS.md`
/// imports, and what it writes of itself (Claude Code's auto memory, its
/// own `CLAUDE.md`) is committed to its agent fragment, the memory as
/// `memories/claude/`. Restart on a new computer, `/data` empty: before
/// the bridge runs its first turn, all of it is back, the agent's own (the
/// user Claude Code runs as). No model call, and no Claude Code: the boot
/// syncs the folders Claude Code keeps them in.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_claude_agents_self_outlasts_its_computer() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &[]).await;
    fake.add_agent_with("rowan", r#"{"tier":"cheap","runtime":"claude"}"#);
    fake.with(|w| w.fragments.get_mut("rowan--k3x9").unwrap().files.insert("SOUL.md".into(), bytes::Bytes::from_static(b"You are Rowan, a builder.\n")));
    let model = Model::start("0.0.0.0:0").await;
    let (work, memory) = ("/data/work/rowan--k3x9", "/data/hermes/.claude/projects/-data-work-rowan--k3x9/memory");
    let run = || Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_SYNC_MS", "2000")]);
    let ready = |c: &Container| c.exec_out(&["cat", "/var/lib/fragment-run/agents.json"]).contains(r#""rowan--k3x9":"claude""#);
    let owner = |c: &Container, p: &str| c.exec_out(&["stat", "-c", "%U", p]).trim().to_string();

    let c = run();
    let t = Instant::now();
    while !ready(&c) {
        assert!(t.elapsed() < Duration::from_secs(120), "the ready file never named rowan");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(c.exec_out(&["cat", &format!("{work}/SOUL.md")]), "You are Rowan, a builder.\n", "its soul in its folder before its first turn");
    assert!(!c.exec(&["test", "-d", "/data/hermes/profiles/rowan--k3x9"]), "no Hermes profile");
    // Claude Code writes a memory, and the agent its own notes, as the agents' user
    let wrote = format!("mkdir -p {memory} && printf -- '- [Tomatoes](tomatoes.md)\\n' > {memory}/MEMORY.md && printf 'Paul likes tomatoes.\\n' > {memory}/tomatoes.md && printf '@AGENTS.md\\nMy own notes.\\n' > {work}/CLAUDE.md");
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", &wrote]));
    let main = |path: &str| fake.with(|w| w.fragments["rowan--k3x9"].files.get(path).map(|b| String::from_utf8_lossy(b).into_owned()));
    let t = Instant::now();
    while main("memories/claude/tomatoes.md").is_none() || main("CLAUDE.md").is_none() {
        assert!(t.elapsed() < Duration::from_secs(60), "never committed: {}", c.logs().lines().filter(|l| l.contains("\"sync.")).collect::<Vec<_>>().join("\n"));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(main("memories/claude/MEMORY.md").as_deref(), Some("- [Tomatoes](tomatoes.md)\n"));
    assert_eq!(main("CLAUDE.md").as_deref(), Some("@AGENTS.md\nMy own notes.\n"));
    assert!(main("memories/MEMORY.md").is_none(), "its own folder, not Hermes' index");
    drop(c);

    // a new computer, its /data empty
    let c = run();
    let t = Instant::now();
    while !ready(&c) {
        assert!(t.elapsed() < Duration::from_secs(120), "the ready file never named rowan again");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(c.exec_out(&["cat", &format!("{memory}/MEMORY.md")]), "- [Tomatoes](tomatoes.md)\n", "its memory back before its first turn");
    assert_eq!(c.exec_out(&["cat", &format!("{memory}/tomatoes.md")]), "Paul likes tomatoes.\n");
    assert_eq!(c.exec_out(&["cat", &format!("{work}/CLAUDE.md")]), "@AGENTS.md\nMy own notes.\n");
    assert_eq!(c.exec_out(&["cat", &format!("{work}/SOUL.md")]), "You are Rowan, a builder.\n");
    for p in [format!("{memory}/MEMORY.md"), memory.into(), "/data/hermes/.claude".into(), format!("{work}/CLAUDE.md"), work.into()] {
        assert_eq!(owner(&c, &p), "hermes", "the agents' own, as Claude Code runs: {p}");
    }
    // another Claude agent assigned while it runs: its soul is in its
    // folder by the time the ready file names it
    fake.add_agent_with("hazel", r#"{"tier":"cheap","runtime":"claude"}"#);
    fake.with(|w| w.fragments.get_mut("hazel--k3x9").unwrap().files.insert("SOUL.md".into(), bytes::Bytes::from_static(b"You are Hazel.\n")));
    let t = Instant::now();
    while !c.exec_out(&["cat", "/var/lib/fragment-run/agents.json"]).contains(r#""hazel--k3x9":"claude""#) {
        assert!(t.elapsed() < Duration::from_secs(60), "the ready file never named hazel");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(c.exec_out(&["cat", "/data/work/hazel--k3x9/SOUL.md"]), "You are Hazel.\n", "its soul before the bridge runs it");
    let kept: Vec<String> = fake.with(|w| w.fragments["rowan--k3x9"].files.keys().cloned().collect());
    assert_eq!(kept, ["CLAUDE.md", "SOUL.md", "agent.json", "memories/claude/MEMORY.md", "memories/claude/tomatoes.md"], "main whole: nothing deleted by the empty disk");
}

/// Goal (FIN-1224): a Codex agent on our Hermes image, as a Claude agent
/// is (`a_working_folder_agents_self_outlasts_its_computer`).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_codex_agents_self_outlasts_its_computer() {
    a_working_folder_agents_self_outlasts_its_computer("codex", fragment_bridge::runtime::codex::INSTALL_ASK).await;
}

/// Goal (FIN-1225): an Antigravity agent on our Hermes image, as a Codex
/// agent is (`a_working_folder_agents_self_outlasts_its_computer`).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_antigravity_agents_self_outlasts_its_computer() {
    a_working_folder_agents_self_outlasts_its_computer("antigravity", fragment_bridge::runtime::antigravity::INSTALL_ASK).await;
}

/// An agent on `runtime`, a CLI that reads `AGENTS.md` in its working
/// folder (Codex, Antigravity), on our Hermes image, as a Claude agent is:
/// its `SOUL.md` reaches its working folder before its first turn, and the
/// notes it writes there (`NOTES.md`) are committed to its agent fragment.
/// Its first turn runs the person's CLI, which isn't installed here: it
/// asks on a card to install it, in its words (`install_ask`). Restart on a
/// new computer, `/data` empty: its soul and notes are back before the
/// bridge runs it, the agents' own. No model call, and no CLI.
async fn a_working_folder_agents_self_outlasts_its_computer(runtime: &str, install_ask: &str) {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &[]).await;
    let chat = fake.chat("garden", &["ash"]);
    fake.add_agent_with("ash", &format!(r#"{{"runtime":"{runtime}"}}"#));
    fake.with(|w| w.fragments.get_mut("ash--k3x9").unwrap().files.insert("SOUL.md".into(), bytes::Bytes::from_static(b"You are Ash, a gardener.\n")));
    let model = Model::start("0.0.0.0:0").await;
    let work = "/data/work/ash--k3x9";
    let run = || Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_SYNC_MS", "2000")]);
    let named = format!(r#""ash--k3x9":"{runtime}""#);
    let ready = |c: &Container| c.exec_out(&["cat", "/var/lib/fragment-run/agents.json"]).contains(&named);

    let c = run();
    let t = Instant::now();
    while !ready(&c) {
        assert!(t.elapsed() < Duration::from_secs(120), "the ready file never named ash");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(c.exec_out(&["cat", &format!("{work}/SOUL.md")]), "You are Ash, a gardener.\n", "its soul in its folder before its first turn");
    assert!(!c.exec(&["test", "-d", "/data/hermes/profiles/ash--k3x9"]), "no Hermes profile");
    // its first turn: the person's CLI, not installed, asked for on a card
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "plan my beds" }));
    let turn = fragment_bridge::records::turn_id("ash--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    let t = Instant::now();
    let card = loop {
        if let Some(p) = fake.with(|w| w.bodies(&chat, "work", "turn.prompt").into_iter().find(|p| p["turn"] == turn.as_str() && p["prompt"] == "install")) {
            break p;
        }
        assert!(t.elapsed() < Duration::from_secs(120), "ash's {runtime} turn never came: {}", c.logs().lines().filter(|l| l.contains(runtime) || l.contains("runtime")).collect::<Vec<_>>().join("\n"));
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(card["text"], install_ask);
    // the agent writes its own notes, as the agents' user
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", &format!("printf 'Beds face south.\\n' > {work}/NOTES.md")]));
    let main = |path: &str| fake.with(|w| w.fragments["ash--k3x9"].files.get(path).map(|b| String::from_utf8_lossy(b).into_owned()));
    let t = Instant::now();
    while main("NOTES.md").is_none() {
        assert!(t.elapsed() < Duration::from_secs(60), "never committed: {}", c.logs().lines().filter(|l| l.contains("\"sync.")).collect::<Vec<_>>().join("\n"));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(main("NOTES.md").as_deref(), Some("Beds face south.\n"));
    assert!(main("AGENTS.md").is_none(), "what the computer writes stays the computer's");
    drop(c);

    // a new computer, its /data empty
    let c = run();
    let t = Instant::now();
    while !ready(&c) {
        assert!(t.elapsed() < Duration::from_secs(120), "the ready file never named ash again");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(c.exec_out(&["cat", &format!("{work}/NOTES.md")]), "Beds face south.\n", "its notes back before its first turn");
    assert_eq!(c.exec_out(&["cat", &format!("{work}/SOUL.md")]), "You are Ash, a gardener.\n");
    for p in [format!("{work}/NOTES.md"), work.into()] {
        assert_eq!(c.exec_out(&["stat", "-c", "%U", &p]).trim(), "hermes", "the agents' own, as its CLI runs: {p}");
    }
    let kept: Vec<String> = fake.with(|w| w.fragments["ash--k3x9"].files.keys().cloned().collect());
    assert_eq!(kept, ["NOTES.md", "SOUL.md", "agent.json"], "main whole: nothing deleted by the empty disk");
}

/// `turn`'s first Claude turn (Claude Code's install card, none being
/// installed here): by then `label`'s soul is in its folder.
async fn claude_turn_after_its_soul(fake: &Fake, c: &Container, chat: &str, turn: &str, label: &str) {
    let t = Instant::now();
    while !fake.with(|w| w.bodies(chat, "work", "turn.prompt").iter().any(|p| p["turn"] == turn && p["prompt"] == "install")) {
        assert!(t.elapsed() < Duration::from_secs(120), "{label}'s Claude turn never came");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(c.exec(&["test", "-f", &format!("/data/work/{label}--k3x9/SOUL.md")]), "a Claude turn of {label}'s ran before its files were restored");
}

/// Goal: a restore never counts on the boot having made `/data`. The image
/// has none (a directory of an image layer cannot be swapped for a restored
/// one), and a started image's pre-init makes it only as it runs, so the
/// platform's restore makes it, as `Container::restore` does: a restore that
/// counted on the boot raced the start (master's images run 44766391835,
/// `teammates_ask_each_other`: `destination "…:/data" must be a
/// directory`). Method: the window held open, a container whose pre-init
/// never runs, restored into.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_restore_never_counts_on_the_boot_making_data() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let c = Container::idle(&hermes_tag());
    assert!(!c.exec(&["test", "-e", "/data"]), "the image has no /data: only its pre-init makes one");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("restore-makes-data");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/hermes")).unwrap();
    std::fs::write(dir.join("data/hermes/probe"), "restored\n").unwrap();
    let save = dir.join("save.tar");
    assert!(Command::new("tar").args(["-C", &dir.join("data").display().to_string(), "-cf", &save.display().to_string(), "."]).status().expect("tar runs").success());
    c.restore(&save);
    assert_eq!(c.exec_out(&["cat", "/data/hermes/probe"]), "restored\n");
}

/// Goal (FIN-542): a Claude agent's first turn waits for its own files:
/// the ready file says it is ready for Claude only once a sync restored
/// them, and until then the bridge holds its turns, never dropping them.
/// Invalid, then restart: its files' listing failing at a start keeps its
/// turn waiting, the sync tried again until it answers; the same for one
/// assigned while the computer runs. Valid: a Hermes agent switched to
/// Claude while its files cannot be read gets no Claude turn until its
/// soul is in its folder. A Claude turn here is Claude Code's install card.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_claude_agent_waits_for_its_files() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let soul = |label: &str, text: &'static str| fake.with(|w| w.fragments.get_mut(&format!("{label}--k3x9")).unwrap().files.insert("SOUL.md".into(), bytes::Bytes::from_static(text.as_bytes())));
    let ask = |chat: &str, label: &str| {
        let asked = fake.say(chat, &person("paul"), json!({ "text": format!("hello {label}") }));
        fragment_bridge::records::turn_id(&format!("{label}--k3x9"), chat, "chat", asked["seq"].as_u64().unwrap())
    };
    let workshop = fake.chat("workshop", &["rowan"]);
    fake.add_agent_with("rowan", r#"{"tier":"cheap","runtime":"claude"}"#);
    soul("rowan", "You are Rowan.\n");
    soul("juniper", "You are Juniper.\n");
    // rowan's files don't list for its start's sync and the next tries,
    // and a message waits for it
    fake.with(|w| w.fail_files.insert("rowan--k3x9".into(), 3));
    let rowan_turn = ask(&workshop, "rowan");
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    let failed = |c: &Container, label: &str| c.logs().lines().any(|l| l.contains("\"sync.failed\"") && l.contains(&format!("{label}--k3x9")));
    let read_as_claude = |c: &Container| c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|e| e["event"] == "agent.runtime" && e["agent"] == "juniper--k3x9" && e["runtime"] == "claude").count();

    // a start whose first reads of rowan's files fail
    claude_turn_after_its_soul(&fake, &c, &workshop, &rowan_turn, "rowan").await;
    assert!(failed(&c, "rowan"), "its start's sync failed");
    assert_eq!(fake.with(|w| w.fail_files["rowan--k3x9"]), 0, "tried again until it answered");

    // one assigned while the computer runs, its files failing too
    let grove = fake.chat("grove", &["hazel"]);
    fake.with(|w| w.fail_files.insert("hazel--k3x9".into(), 3));
    fake.add_agent_with("hazel", r#"{"tier":"cheap","runtime":"claude"}"#);
    soul("hazel", "You are Hazel.\n");
    let hazel_turn = ask(&grove, "hazel");
    claude_turn_after_its_soul(&fake, &c, &grove, &hazel_turn, "hazel").await;
    assert!(failed(&c, "hazel"), "its first syncs failed");

    // juniper, of Hermes', switched to Claude while its files can't be read:
    // a message to it gets no Claude turn before its soul is in its folder
    assert!(!c.exec(&["test", "-f", "/data/work/juniper--k3x9/SOUL.md"]), "a Hermes agent's soul is in its profile");
    fake.with(|w| {
        w.fail_files.insert("juniper--k3x9".into(), 6);
        w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from_static(br#"{"tier":"cheap","runtime":"claude"}"#));
    });
    // the boot and the bridge each read it as Claude's (the boot's change of
    // the ready file has the bridge read the computer again at once)
    let t = Instant::now();
    while read_as_claude(&c) < 2 {
        assert!(t.elapsed() < Duration::from_secs(120), "juniper never read as Claude's by both: {}", read_as_claude(&c));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let juniper_turn = ask(&chat, "juniper");
    claude_turn_after_its_soul(&fake, &c, &chat, &juniper_turn, "juniper").await;
    assert!(failed(&c, "juniper"), "its first syncs for Claude failed");
}

/// Goal: a Claude agent's first turn after a start waits for none of
/// Hermes' steps (its agents' profiles, its databases' leases and cut
/// turns, its stored prompts): the bridge runs it once its own files are
/// back, and Hermes' agents join the ready file when theirs are done.
/// Method: a Hermes agent's files are listed slowly (held), so its profile
/// can't be written; the Claude agent's waiting message still gets its
/// turn (Claude Code's install card, none being installed here) while the
/// Hermes agent is not ready yet. It is named from the first, ready for no
/// runtime, and its screen not named: a message waiting for it waits, never
/// dropped as an agent's that left (Codex on #1850). Let go, it is ready for
/// Hermes and answers. Before, the turn came only once the boot's listing
/// gave up (`HTTP_TIMEOUT_MS`), the Hermes agent ready with it.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_claude_agents_turn_waits_for_none_of_hermes_steps() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let workshop = fake.chat("workshop", &["rowan"]);
    fake.add_agent_with("rowan", r#"{"tier":"cheap","runtime":"claude"}"#);
    fake.with(|w| w.fragments.get_mut("rowan--k3x9").unwrap().files.insert("SOUL.md".into(), bytes::Bytes::from_static(b"You are Rowan.\n")));
    let asked = fake.say(&workshop, &person("paul"), json!({ "text": "hello rowan" }));
    let turn = fragment_bridge::records::turn_id("rowan--k3x9", &workshop, "chat", asked["seq"].as_u64().unwrap());
    let talk = fake.chat("talk", &["juniper"]);
    let asked = fake.say(&talk, &person("paul"), json!({ "text": "hello juniper" }));
    let juniper_turn = fragment_bridge::records::turn_id("juniper--k3x9", &talk, "chat", asked["seq"].as_u64().unwrap());
    fake.with(|w| w.hold_files_of.insert("juniper--k3x9".into()));
    let model = Model::start("0.0.0.0:0").await;
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    let ready = |c: &Container| c.exec_out(&["cat", "/var/lib/fragment-run/agents.json"]);

    let t = Instant::now();
    while !fake.with(|w| w.bodies(&workshop, "work", "turn.prompt").iter().any(|p| p["turn"] == turn && p["prompt"] == "install")) {
        assert!(t.elapsed() < Duration::from_secs(120), "rowan's Claude turn never came: {}", ready(&c));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let named = ready(&c);
    assert!(named.contains(r#""rowan--k3x9":"claude""#) && !named.contains(r#""juniper--k3x9":"#), "rowan's turn came before juniper's profile was written: {named}");
    assert!(named.contains(r#""juniper--k3x9""#), "juniper named from the first, its turns waiting: {named}");
    assert!(!c.exec_out(&["cat", "/var/lib/fragment-run/screens.json"]).contains("juniper--k3x9"), "no screen before its profile");
    // on a loaded runner the turn may come before the boot asks for
    // juniper's files: the hold taken before it is let go
    fake.until(60_000, "Hermes' steps held at juniper's files", |w| w.files_held > 0).await;

    fake.with(|w| w.hold_files_of.remove("juniper--k3x9"));
    let t = Instant::now();
    while !ready(&c).contains(r#""juniper--k3x9":"hermes""#) {
        assert!(t.elapsed() < Duration::from_secs(120), "juniper never named ready for Hermes: {}", ready(&c));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(c.exec(&["test", "-d", "/data/hermes/profiles/juniper--k3x9"]), "juniper's profile written");
    fake.until(180_000, "juniper's waiting turn answered", |w| w.bodies(&talk, "work", "turn.end").iter().any(|e| e["turn"] == juniper_turn)).await;
    assert!(!c.logs().contains("\"turn.dropped\""), "no turn dropped");
}

/// Goal: a stop while Hermes' steps still run, a Claude agent's turn begun
/// beside them, is the ordered one at once: the bridge told, the disk's
/// final flush, the exit. Invalid before: the boot took SIGTERM only once
/// its steps were done, so a step still waiting (juniper's files, held)
/// held the stop past its bound, the bridge running on.
#[tokio::test]
#[ignore = "needs Docker (privileged: FUSE, loop devices): cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_stop_while_hermes_steps_run_flushes_at_once() {
    if support::platform() != "linux/amd64" {
        eprintln!("disk: skipped on {}: the image's FPAC has no arm64 build (images/hermes/Dockerfile)", support::platform());
        return;
    }
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let workshop = fake.chat("workshop", &["rowan"]);
    fake.add_agent_with("rowan", r#"{"tier":"cheap","runtime":"claude"}"#);
    let asked = fake.say(&workshop, &person("paul"), json!({ "text": "hello rowan" }));
    let turn = fragment_bridge::records::turn_id("rowan--k3x9", &workshop, "chat", asked["seq"].as_u64().unwrap());
    fake.with(|w| w.hold_files_of.insert("juniper--k3x9".into()));
    let model = Model::start("0.0.0.0:0").await;
    let remote = support::fpac::Remote::start(&PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fpac-remote")).await;
    let forwarder = support::fpac::Forwarder::start(&docker(), &hermes_tag(), &remote);
    let route = format!("fpac.fragment.internal:{}", forwarder.ip);
    let c = Container::run_with(Runtime::Hosted, &hermes_tag(), fake.addr.port(), model.addr.port(), &[("FRAGMENT_DISK", "fpac")], &["--privileged", "--add-host", &route]);

    fake.until(180_000, "rowan's Claude turn", |w| w.bodies(&workshop, "work", "turn.prompt").iter().any(|p| p["turn"] == turn && p["prompt"] == "install")).await;
    // on a disk the Claude turn may come before the boot asks for juniper's files
    fake.until(60_000, "Hermes' steps held at juniper's files", |w| w.files_held > 0).await;
    let Some((took, code)) = stopped_within(&c, Duration::from_secs(60)).await else {
        let stuck = still_running(&c);
        let _ = Command::new(docker()).args(["kill", &c.id]).output();
        panic!("no exit within 60 s of its signal; still running:\n{stuck}\nthe container said:\n{}", c.logs());
    };
    let events = events_since(&c.logs(), 0);
    let flushed = events.iter().find(|e| e["event"] == "boot.disk_flushed").unwrap_or_else(|| panic!("no disk_flushed; the container said:\n{}", c.logs()));
    eprintln!("disk: exited {code} {:.1} s after its signal; {flushed}", took.as_secs_f64());
    assert_eq!(code, 0, "{}", c.logs());
    // within its signal's bound (5 s, docs/computers.md), with a runner's
    // slack: before, it waited for the held request to give up (15 s,
    // `HTTP_TIMEOUT_MS`)
    assert!(took < Duration::from_secs(10), "at once, not after Hermes' steps: {took:?}");
    assert_eq!((&flushed["flushed"], &flushed["unmounted"], &flushed["left"]), (&json!(true), &json!(true), &json!([])), "unmounted, nothing left: {flushed}");
    let stopped = events.iter().find(|e| e["event"] == "boot.stopped").unwrap_or_else(|| panic!("no boot.stopped; the container said:\n{}", c.logs()));
    assert_eq!((&stopped["booting"], &stopped["bridgeLeft"]), (&json!(true), &json!(false)), "stopped during the boot, the bridge told and gone first: {stopped}");
    assert!(!events.iter().any(|e| e["event"] == "boot.ready"), "the boot never finished");
}

/// Goal (FIN-258): an agent whose `agent.json` names another runtime
/// (Claude) gets no Hermes profile and no desktop, and the bridge's ready
/// file names it at once: its turns go to the runtime it names, Claude
/// Code, which its person has not installed here, so they end saying how. Valid: an agent switched
/// to Claude while the computer runs loses its screen at once, its profile
/// retired at the next start, as an unassigned agent's is; switched back,
/// its profile is written again and it answers as Hermes. Restart: the
/// Claude agent is still profile-less after it, and a Hermes agent whose
/// runtime the start fails to read at first keeps its profile, its session
/// in it (Alex on #887): the start reads it again before it retires any.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_agent_of_another_runtime_gets_no_hermes_profile() {
    let (fake, _model, chat, c) = hermes_running().await;
    let ready = |c: &Container| c.exec_out(&["cat", "/var/lib/fragment-run/agents.json"]);
    let screens = |c: &Container| c.exec_out(&["cat", "/var/lib/fragment-run/screens.json"]);
    let profile = |c: &Container, label: &str| c.exec(&["test", "-d", &format!("/data/hermes/profiles/{label}--k3x9")]);
    // how often juniper's runtime was read as `runtime`: the boot and the
    // bridge each say so when it changes (driver.rs, `with_runtimes`)
    let read_as = |c: &Container, runtime: &str| c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|e| e["event"] == "agent.runtime" && e["agent"] == "juniper--k3x9" && e["runtime"] == runtime).count();

    // rowan, a Claude agent, assigned while it runs, in its chat already
    // (ready as soon as its runtime is read, no profile to wait for, so its
    // chats are found before a chat made after it would be)
    let workshop = fake.chat("workshop", &["rowan"]);
    fake.add_agent_with("rowan", r#"{"tier":"cheap","runtime":"claude"}"#);
    let t = Instant::now();
    while !ready(&c).contains("rowan--k3x9") {
        assert!(t.elapsed() < Duration::from_secs(30), "the ready file never named rowan: {}", ready(&c));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(!profile(&c, "rowan") && !screens(&c).contains("rowan--k3x9"), "no profile, no desktop: {}", screens(&c));
    let asked = fake.say(&workshop, &person("paul"), json!({ "text": "hello rowan" }));
    let tr = fragment_bridge::records::turn_id("rowan--k3x9", &workshop, "chat", asked["seq"].as_u64().unwrap());
    // its runtime's turn asks its person to install Claude Code (#901);
    // declined, it ends, so nothing waits on it below
    fake.until(90_000, "rowan's install card", |w| w.bodies(&workshop, "work", "turn.prompt").iter().any(|p| p["turn"] == tr && p["prompt"] == "install")).await;
    fake.with(|w| {
        let card = w.bodies(&workshop, "work", "turn.prompt").into_iter().find(|p| p["turn"] == tr).unwrap();
        assert_eq!(card["text"], json!(fragment_bridge::runtime::claude::INSTALL_ASK), "its runtime's turn, asking to install it: {card}");
    });
    fake.say(&workshop, &person("paul"), json!({ "kind": "prompt_response", "prompt": "install", "option": "not-now", "agent": "npub1rowan", "turn": tr }));
    fake.until(90_000, "rowan's turn to end", |w| w.bodies(&workshop, "work", "turn.end").iter().any(|e| e["turn"] == tr && e["outcome"] == "idle")).await;

    // maple, of Hermes', and oak, unassigned before the restart
    fake.add_agent("maple");
    fake.add_agent("oak");
    let t = Instant::now();
    while !(profile(&c, "maple") && profile(&c, "oak") && ready(&c).contains("maple--k3x9")) {
        assert!(t.elapsed() < Duration::from_secs(60), "maple's and oak's profiles: {}", ready(&c));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", "echo kept > /data/hermes/profiles/maple--k3x9/fragment-test-marker"]));

    // juniper switched to Claude: its screen goes at once, its profile at the next start
    fake.with(|w| w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from_static(br#"{"tier":"cheap","runtime":"claude"}"#)));
    let t = Instant::now();
    while screens(&c).contains("juniper--k3x9") {
        assert!(t.elapsed() < Duration::from_secs(40), "juniper's screen stayed: {}", screens(&c));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(ready(&c).contains("juniper--k3x9") && profile(&c, "juniper"), "still run, its profile kept until the next start");
    fake.remove_agent("oak");
    // the restart, its start's first read of every agent.json failed
    let unread_before = c.logs().matches("\"boot.runtimes_unread\"").count();
    c.sigterm();
    // Hermes' steps held at maple's files (its profile, then the
    // retirements): the bridge's first ready file names every agent
    // before them, maple with no runtime yet (the last life's file named
    // it Hermes')
    fake.with(|w| {
        w.fail_agent_json = 3;
        w.hold_files_of.insert("maple--k3x9".into());
    });
    c.start();
    let t = Instant::now();
    while !(ready(&c).contains(r#""juniper--k3x9":"claude""#) && ready(&c).contains(r#""rowan--k3x9":"claude""#) && ready(&c).contains("maple--k3x9") && !ready(&c).contains(r#""maple--k3x9":"#)) {
        assert!(t.elapsed() < Duration::from_secs(120), "the bridge's first ready file after the restart: {}", ready(&c));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // maple ready for Hermes once its steps are done, the retirements among them
    fake.with(|w| w.hold_files_of.remove("maple--k3x9"));
    while !ready(&c).contains(r#""maple--k3x9":"hermes""#) {
        assert!(t.elapsed() < Duration::from_secs(120), "the ready file after the restart: {}", ready(&c));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(c.exec(&["grep", "-q", "kept", "/data/hermes/profiles/maple--k3x9/fragment-test-marker"]), "maple's profile kept whole, its runtime read again");
    assert!(!c.exec(&["sh", "-c", "ls -d /data/hermes-retired/maple--k3x9-*"]), "maple's never retired");
    assert!(!profile(&c, "juniper") && !profile(&c, "rowan"), "juniper's profile retired, rowan still has none");
    assert!(c.exec(&["sh", "-c", "ls -d /data/hermes-retired/juniper--k3x9-*"]), "moved aside, never deleted");
    assert!(!profile(&c, "oak") && c.exec(&["sh", "-c", "ls -d /data/hermes-retired/oak--k3x9-*"]), "oak, unassigned, retired");
    assert!(c.logs().matches("\"boot.runtimes_unread\"").count() > unread_before, "the start's first reads failed, and were read again");

    // back to Hermes: its profile again, and once the bridge has read it so
    // too (within its minute), it answers as Hermes
    let before = read_as(&c, "hermes");
    assert_eq!(before, 2, "the boot and the bridge read it as Hermes' once, in the first life");
    fake.with(|w| w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from_static(br#"{"tier":"cheap"}"#)));
    let t = Instant::now();
    while !(profile(&c, "juniper") && screens(&c).contains("juniper--k3x9") && read_as(&c, "hermes") == before + 2) {
        assert!(t.elapsed() < Duration::from_secs(90), "juniper never came back to Hermes: {} {}", screens(&c), read_as(&c, "hermes"));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let back = fake.say(&chat, &person("paul"), json!({ "text": "hello again" }));
    let tb = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", back["seq"].as_u64().unwrap());
    fake.until(180_000, "juniper's reply as Hermes", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] == tb)).await;
    assert!(!profile(&c, "rowan"), "rowan never had one");
}

/// Decision 65's image gate: a real Hermes background delegate finishes
/// after its parent's reply, its result comes back through the bridge
/// once, and the computer remains held while the child is still working.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_background_delegate_delivers_and_keeps_the_computer_awake() {
    background_delegate_gate(false, None, false).await;
}

#[tokio::test]
#[ignore = "needs Docker"]
async fn a_background_delegate_delivers_a_file() {
    let (fake, _model, chat, c) = hermes_running().await;
    asked(&fake, &chat, &c, "delegate the gate work", |w, t| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    within(&fake, &chat, &c, 90_000, "the checked background result", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains("checked the delegated result")))).await;
    within(&fake, &chat, &c, 10_000, "the background result's explicit MEDIA file", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["attachments"].as_array().is_some_and(|a| a.iter().any(|a| a["name"] == "delegate.txt")))).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| {
        let files: Vec<_> = w.bodies(&chat, "chat", "reply").into_iter().flat_map(|r| r["attachments"].as_array().cloned().unwrap_or_default()).filter(|a| a["name"] == "delegate.txt").collect();
        assert_eq!(files.len(), 1);
        let sha = files[0]["sha256"].as_str().unwrap();
        assert_eq!(w.fragments[&chat].blobs[sha].1.as_ref(), b"fragment-delegate-complete\n");
    });
}

/// The child is still working while its next model call waits through a
/// deployment longer than Fast's two stale windows (#674 + #654).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_background_delegate_waits_out_deploying_and_keeps_the_computer_awake() {
    background_delegate_gate(true, None, false).await;
}

/// The same gate on both platform tiers: Fast handles chat, Deep the child;
/// the latter keeps its tier identity, Max effort and larger output cap.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn private_fast_delegates_to_private_deep() {
    background_delegate_gate(false, Some("cheap"), false).await;
}

#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn standard_fast_delegates_to_standard_deep() {
    background_delegate_gate(false, Some("medium"), false).await;
}

#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn private_deep_falls_back_to_private_fast() {
    background_delegate_gate(false, Some("cheap"), true).await;
}

#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn standard_deep_falls_back_to_cloudflare() {
    background_delegate_gate(false, Some("medium"), true).await;
}

/// The route a third agent.json picks (`hermes_running_with_modes`): a
/// name no code knows, and its model's id.
const THIRD_ROUTE: &str = "inkling";
const THIRD_ID: &str = "inkling-2-small";

/// Goal: an agent whose agent.json picks a route no code names, a third
/// one its deployment lists (FIN-1185), runs on that route's model by its
/// id, its route said in each call, at the route's effort; its config
/// names both. Failed before FIN-1185: Hermes read two fixed routes, and
/// ran an unknown pick on `cheap`'s.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_agent_on_a_third_route_runs_on_it() {
    let (_fake, model, _chat, c) = hermes_running_with_modes(Some(THIRD_ROUTE)).await;
    let calls: Vec<_> = model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/chat/completions") && c.body.get("tools").is_some()).cloned().collect();
    assert!(!calls.is_empty() && calls.iter().all(|c| c.model == THIRD_ID && c.tier.as_deref() == Some(THIRD_ROUTE) && c.body["reasoning_effort"] == "high"), "its route's model, its route said, at its effort: {calls:?}");
    let config = c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]);
    for want in [format!("  default: \"{THIRD_ID}\"\n"), format!("    x-fragment-tier: \"{THIRD_ROUTE}\"\n")] {
        assert!(config.contains(&want), "its config has {want:?}:\n{config}");
    }
}

async fn background_delegate_gate(deploying: bool, tier: Option<&str>, fallback: bool) {
    let (fake, model, chat, c) = hermes_running_with_modes(tier).await;
    if fallback {
        model.fail_model(if tier == Some("cheap") { ROUTE_FALLBACK_ID } else { "deepseek/deepseek-v4.1-flash" });
    }
    let parent = asked(&fake, &chat, &c, "delegate the gate work", |w, t| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    let started = "/data/work/juniper--k3x9/delegate-started";
    let finished = "/data/work/juniper--k3x9/delegate-finished";
    let mut active = false;
    let mut held = true;
    let mut delivered = vec![];
    let mut deployment = None;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(120) {
        if c.exec(&["test", "-f", started]) && !c.exec(&["test", "-f", finished]) {
            active = true;
            held &= fake.with(|w| w.keepalive_open > 0);
            if deploying && deployment.is_none() {
                let calls = model.calls.lock().unwrap().len();
                model.deploying_for(Duration::from_secs(90));
                deployment = Some((Instant::now(), calls));
            }
        }
        // The terminal tool finishes first; the child then waits for its
        // model's signing preflight. Leave a margin before admission so
        // its eventual stop hook can legitimately release the hold.
        if deployment.as_ref().is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(85)) {
            held &= fake.with(|w| w.keepalive_open > 0);
        }
        delivered = fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["text"].as_str().is_some_and(|s| s.contains("checked the delegated result: fragment-delegate-complete"))).collect::<Vec<_>>());
        if !delivered.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    eprintln!("delegation gate: active after parent ended={active}, held={held}, replies={delivered:?}; {}", told(&fake, &chat, &c));
    assert!(active, "the delegate runs after the parent's turn ends");
    // its child's calls are no steps of its parent's turn, nor of any: they
    // ran after it, in a run of their own
    let tools: Vec<String> = fake.with(|w| w.bodies(&chat, "work", "turn.step").iter().filter(|s| s["turn"] == parent).map(|s| s["tool"].as_str().unwrap_or("").to_string()).collect());
    assert_eq!(tools, ["delegate_task"], "the parent's own call alone");
    assert!(fake.with(|w| !w.bodies(&chat, "work", "turn.step").iter().any(|s| s["args"].as_str().is_some_and(|a| a.contains("delegate-started")))), "no child's call is a step");
    assert_eq!(delivered.len(), 1, "the background result arrives in the chat once");
    assert_ne!(delivered[0]["turn"], parent, "its completion has a turn of its own");
    // the helper as the chat's bar reads it (FIN-432): its chat's set names
    // it as it starts (under the parent's turn, its task in one line), and
    // a later set names none once it finished, after the parent's own end
    within(&fake, &chat, &c, 10_000, "the helper's set, then none", |w| w.bodies(&chat, "work", "turn.helpers").last().is_some_and(|b| b["helpers"] == json!([]))).await;
    let work = fake.with(|w| w.records(&chat, "work"));
    let sets: Vec<&serde_json::Value> = work.iter().map(|r| &r["body"]).filter(|b| b["kind"] == "turn.helpers").collect();
    let named: Vec<&serde_json::Value> = sets.iter().flat_map(|b| b["helpers"].as_array().unwrap().iter()).collect();
    assert!(!named.is_empty() && named.iter().all(|h| h["child"] == named[0]["child"] && h["parent"] == parent), "one helper, under its parent's turn: {sets:?}");
    let goal = named[0]["goal"].as_str().unwrap_or_default();
    assert!(goal.starts_with("run: touch /data/work/juniper--k3x9/delegate-started; sleep 12;") && goal.ends_with('…') && goal.chars().count() == fragment_bridge::limits::CHILD_GOAL_MAX_CHARS, "{sets:?}");
    assert!(sets.iter().all(|b| b.get("turn").is_none() && b["until"].as_u64().is_some()), "{sets:?}");
    let at = |pred: &dyn Fn(&serde_json::Value) -> bool| work.iter().position(|r| pred(&r["body"])).expect("recorded");
    assert!(at(&|b| b["kind"] == "turn.end" && b["turn"] == parent) < at(&|b| b["kind"] == "turn.helpers" && b["helpers"] == json!([])), "it ends after its parent");
    assert!(held, "the computer stays awake throughout the background delegate");
    if let Some(tier) = tier {
        let deep = if tier == "cheap" { ROUTE_FALLBACK_ID } else { "deepseek/deepseek-v4.1-flash" };
        let backup = if tier == "cheap" { CHEAP_ID } else { FALLBACK_ID };
        let calls = model.calls.lock().unwrap().clone();
        let child: Vec<_> = calls.iter().filter(|c| support::model::delegate_goal(&c.body)).collect();
        assert!(!child.is_empty());
        assert!(child.iter().all(|c| (c.model == deep || (fallback && c.model == backup)) && c.tier.as_deref() == Some(tier) && c.agent.as_deref() == Some("juniper--k3x9") && c.body["reasoning_effort"] == (if c.model == deep { "max" } else { "high" }) && c.body["max_tokens"] == 32768), "Deep calls retain their route and limits (Fast fallback restores its High effort): {child:?}");
        assert_eq!(child.iter().any(|c| c.model == backup), fallback, "only its own chain is used: {child:?}");
        assert!(!c.logs().contains("Stream stale for"), "Deep waits past Fast's stale window");
        let main: Vec<_> = calls.iter().filter(|c| c.body.get("tools").is_some() && !support::model::delegate_goal(&c.body)).collect();
        assert!(!main.is_empty() && main.iter().all(|c| c.model == CHEAP_ID && c.tier.as_deref() == Some(tier) && c.body["reasoning_effort"] == "high"), "Fast answers chats at High despite the old Low pick: {main:?}");
        let settings = hermes_python(&c, &[], "import json\nfrom pathlib import Path\nimport hermes_yaml as yaml\ncfg=yaml.safe_load(Path('/data/hermes/profiles/juniper--k3x9/config.yaml').read_text())\nprint(json.dumps({'delegation':cfg['delegation'],'models':cfg['providers']['custom']['models']}))");
        assert_eq!(settings["models"][CHEAP_ID]["stale_timeout_seconds"], 20);
        assert_eq!(settings["models"][deep]["stale_timeout_seconds"], 180);
        assert_eq!(settings["delegation"]["max_concurrent_children"], 3);
        assert_eq!(settings["delegation"]["fallback_providers"][0]["model"], backup);
    }
    if deploying {
        let (at, before) = deployment.expect("the child ran through the deployment window");
        assert!(at.elapsed() >= Duration::from_secs(90));
        assert!(model.refused.load(std::sync::atomic::Ordering::SeqCst) > 2);
        let calls = model.calls.lock().unwrap().clone();
        let dispatched: Vec<_> = calls[before..].iter().filter(|c| support::model::delegate_goal(&c.body)).collect();
        assert_eq!(dispatched.len(), 1, "one admitted child model call: {dispatched:?}");
        assert_eq!(dispatched[0].model, CHEAP_ID, "the deployment caused no fallback");
        assert!(!c.logs().contains("Stream stale for"), "marked preflight kept its own patience budget");
        assert!(!fake.with(|w| w.records(&chat, "chat").iter().any(|r| r.to_string().contains("Provider temporarily unavailable"))));
    }
    within(&fake, &chat, &c, 10_000, "the child's hold to end", |w| w.keepalive_open == 0).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let replies = fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["text"].as_str().is_some_and(|s| s.contains("checked the delegated result: fragment-delegate-complete"))).count());
    assert_eq!(replies, 1, "no duplicate arrives after the completion settles");
}

/// A host server that sends one body of `bytes` at about `per_s` bytes a
/// second, to every request: a slow download for the computer.
async fn slow_download(bytes: usize, per_s: usize) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.expect("it listens");
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        // bounded by the test: it ends with the runtime
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = [0u8; 4096];
                let _ = s.read(&mut head).await;
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {bytes}\r\nconnection: close\r\n\r\n").as_bytes()).await;
                let chunk = vec![7u8; per_s / 10];
                // bounded: the body, a tenth of a second's worth at a time
                for _ in 0..bytes / chunk.len() {
                    if s.write_all(&chunk).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            });
        }
    });
    port
}

/// Goal (the plan to a sandbox per agent, P6; docs/bridge.md, "Work left
/// running"): work an agent leaves running holds its computer while it
/// works, and lets go once it idles, as the computer's own counters show.
/// Invalid: an idle server the agent started, beside idle Hermes and its
/// bridge, never holds it: the keepalive closes after the turn and stays
/// closed for a whole window. Valid: a background command that computes
/// for 50 s, then downloads for 30 s at 200 KB/s (its CPU under the floor,
/// its network over it), holds the computer through both, from the first
/// slice after its turn (its keepalive open within seconds of the hold the
/// bridge decides there); once it idles, still running, it lets go within
/// the window and a slice.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn work_left_running_holds_the_computer_while_it_works() {
    use fragment_bridge::limits::{LOAD_SLICES, LOAD_SLICE_MS};
    let (fake, _model, chat, c) = hermes_running().await;
    let window = LOAD_SLICES as u64 * LOAD_SLICE_MS;
    let open = |w: &support::fake::World| w.keepalive_open > 0;
    // invalid: an idle server left running
    tool_said(&fake, &chat, &c, "start: python3 -m http.server 8123").await;
    within(&fake, &chat, &c, window + 3 * LOAD_SLICE_MS, "the keepalive to close under an idle server", |w| !open(w)).await;
    assert!(c.exec(&["pgrep", "-f", "http.server 8123"]), "the server still runs");
    let t = Instant::now();
    // bounded: a window
    while t.elapsed() < Duration::from_millis(window) {
        assert!(!fake.with(|w| open(w)), "an idle server held the computer after {:?}", t.elapsed());
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // valid: work, then a download, then idle, the process still running
    let port = slow_download(6_000_000, 200_000).await;
    let dir = "/data/work/juniper--k3x9";
    let command = format!("start: sh -c 'timeout 50 python3 -c \"while True: pass\"; touch {dir}/computed; curl -s http://api.fragment.internal:{port}/big -o {dir}/big; touch {dir}/downloaded; sleep 900'");
    let left = |c: &Container| c.logs().lines().filter(|l| l.contains("\"keepalive.left\"")).map(|l| l.contains("\"hold\":true")).collect::<Vec<bool>>();
    let before = left(&c).len();
    tool_said(&fake, &chat, &c, &command).await;
    let started = Instant::now();
    // bounded: the turn's end and the first slice after it
    while left(&c).len() == before {
        assert!(started.elapsed() < Duration::from_millis(3 * LOAD_SLICE_MS), "the work never held the computer");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let first = started.elapsed();
    // The hold is decided, and logged, a moment before its keepalive opens:
    // the socket's handshake with the platform follows the line, by a
    // millisecond in the bridge's own log, by tens while the work's busy
    // loop holds the CPU. Read too soon after the line, the socket was not
    // open yet, and counted as a gap (FIN-1033: three CI runs, each 37 to
    // 56 ms after the hold): held from the keepalive's opening, then.
    let opening = Instant::now();
    // bounded: a handshake's seconds
    while !fake.with(|w| open(w)) {
        assert!(opening.elapsed() < Duration::from_secs(5), "the hold opened no keepalive within 5 s of its decision");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut gaps = vec![];
    // bounded: the work's 80 s and a margin
    while !c.exec(&["test", "-f", &format!("{dir}/downloaded")]) {
        assert!(started.elapsed() < Duration::from_secs(180), "the work did not finish");
        if !fake.with(|w| open(w)) {
            gaps.push((started.elapsed(), c.exec(&["test", "-f", &format!("{dir}/computed")])));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let worked = started.elapsed();
    let downloaded = c.exec_out(&["stat", "-c", "%s", &format!("{dir}/big")]);
    let said = left(&c);
    eprintln!("work left running: held from {first:?}, gaps {gaps:?}, done at {worked:?}, downloaded {downloaded}, said {said:?}");
    assert_eq!(downloaded.trim(), "6000000", "the download finished whole");
    assert_eq!(said[before..], [true], "one hold, from the first slice after its turn: {said:?}");
    assert!(gaps.is_empty(), "held throughout the work, the download's too: {gaps:?}");
    // idle, still running: it lets go within the window and a slice
    within(&fake, &chat, &c, window + 2 * LOAD_SLICE_MS, "the keepalive to close once the work idles", |w| !open(w)).await;
    assert!(c.exec(&["pgrep", "-f", "sleep 900"]), "the idle command still runs");
    assert_eq!(left(&c)[before..], [true, false], "let go once");
    let log = c.logs();
    assert!(log.contains("\"load.counters\"") && log.contains("\"read\":true"), "the container's own cgroup is read");
}

/// Goal (Alex on #1086): a `group` Hermes runs as one completion unit.
/// Two background tasks of one group, independent completions on: both
/// helpers start under the parent's turn; the fast one, finished, stays in
/// its chat's set while its sibling runs, as Hermes stops a group's
/// children only once it joins (no supported hook says one child of a
/// group finished: docs/bridge.md); then the set names none, after the
/// parent's end, and the group reports.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_groups_helpers_end_together() {
    let (fake, _model, chat, c) = hermes_running_with_modes(None).await;
    let parent = asked(&fake, &chat, &c, "delegate the grouped work", |w, t| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    let newest = |w: &support::fake::World| w.bodies(&chat, "work", "turn.helpers").last().map(|b| b["helpers"].as_array().unwrap().len());
    within(&fake, &chat, &c, 60_000, "both helpers started", |w| newest(w) == Some(2)).await;
    let t0 = Instant::now();
    while !c.exec(&["test", "-f", "/data/work/juniper--k3x9/group-fast-done"]) {
        assert!(t0.elapsed() < Duration::from_secs(90), "the fast task ran; {}", told(&fake, &chat, &c));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // the fast one done, its sibling still running: both still in the set
    tokio::time::sleep(Duration::from_secs(2)).await;
    let early = fake.with(|w| newest(w));
    assert!(!c.exec(&["test", "-f", "/data/work/juniper--k3x9/group-slow-done"]), "the slow task still runs");
    assert_eq!(early, Some(2), "a group's helpers end together");
    within(&fake, &chat, &c, 120_000, "both helpers ended", |w| newest(w) == Some(0)).await;
    let work = fake.with(|w| w.records(&chat, "work"));
    let bodies: Vec<&serde_json::Value> = work.iter().map(|r| &r["body"]).collect();
    let sets: Vec<&&serde_json::Value> = bodies.iter().filter(|b| b["kind"] == "turn.helpers").collect();
    let mut named: Vec<&str> = sets.iter().flat_map(|b| b["helpers"].as_array().unwrap().iter()).map(|h| h["child"].as_str().unwrap_or("")).collect();
    named.sort();
    named.dedup();
    assert_eq!(named.len(), 2, "{sets:?}");
    assert!(sets.iter().flat_map(|b| b["helpers"].as_array().unwrap().iter()).all(|h| h["parent"] == parent), "{sets:?}");
    let parent_end = bodies.iter().position(|b| b["kind"] == "turn.end" && b["turn"] == parent).expect("its end");
    let none = bodies.iter().position(|b| b["kind"] == "turn.helpers" && b["helpers"] == json!([])).expect("none working");
    assert!(none > parent_end, "they end after their parent");
    within(&fake, &chat, &c, 60_000, "the group's one report", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains("the group reported")))).await;
    within(&fake, &chat, &c, 10_000, "the hold to end", |w| w.keepalive_open == 0).await;
}

/// A deployment is platform preflight, not provider silence: real Hermes
/// waits beyond Fast's two stale windows without falling back or posting a
/// provider error. The fake refuses before counting a provider dispatch.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn hermes_waits_out_model_preflight_deploying() {
    use std::sync::atomic::Ordering;
    let (fake, model, chat, c) = hermes_running().await;
    let before = model.calls.lock().unwrap().len();
    model.deploying_for(Duration::from_secs(90));
    let started = Instant::now();
    let said = fake.say(&chat, &person("paul"), json!({ "text": "hello after the deployment" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(180_000, "one reply after a 90s deployment", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    let calls = model.calls.lock().unwrap().clone();
    let dispatched: Vec<_> = calls[before..].iter().filter(|c| c.body["messages"].to_string().contains("hello after the deployment")).collect();
    assert!(started.elapsed() >= Duration::from_secs(90), "the deploy window really elapsed");
    assert!(model.refused.load(Ordering::SeqCst) > 2, "multiple marked preflight refusals");
    assert_eq!(dispatched.len(), 1, "one provider dispatch, no stale retry/fallback: {dispatched:?}");
    assert_eq!(dispatched[0].model, CHEAP_ID, "same model throughout");
    fake.with(|w| {
        let replies: Vec<_> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).collect();
        assert_eq!(replies.len(), 1, "one reply: {replies:?}");
        assert!(replies[0]["text"].as_str().unwrap_or("").contains("hello after the deployment"), "{replies:?}");
        assert!(!w.records(&chat, "chat").iter().any(|r| r.to_string().contains("Provider temporarily unavailable")), "no provider recovery message");
    });
    assert!(!c.logs().contains("Stream stale for"), "the deployment never tripped the provider watchdog");

    // Stop while the preflight is refusing. After the gate opens, the
    // abandoned turn must never dispatch a provider request.
    let refused_before = model.refused.load(Ordering::SeqCst);
    model.deploying_for(Duration::from_secs(6));
    let said = fake.say(&chat, &person("paul"), json!({ "text": "cancel this deployment wait" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(20_000, "the cancelled turn's preflight refusal", |_| model.refused.load(Ordering::SeqCst) > refused_before).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    fake.until(30_000, "the cancelled turn ends", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(!model.calls.lock().unwrap()[before..].iter().any(|c| c.body["messages"].to_string().contains("cancel this deployment wait")), "no provider dispatch after cancellation");
}

#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn hermes_deployment_adapter_contract() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let c = Container::idle(&hermes_tag());
    let (code, report) = c.exec_code(&["/opt/hermes/.venv/bin/python", "-c", include_str!("deploy_wait.py")]);
    assert_eq!(code, 0, "{report}");
}

/// A command never stops for an interrupt meant for an ended thread (#776):
/// pinned Hermes' tool worker, on a recycled thread id, takes the ended
/// thread's interrupt as its own; with the image's `tool_threads.py` it
/// starts clean, and its own agent's interrupt still stops it.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn hermes_tool_workers_start_clean() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let c = Container::idle(&hermes_tag());
    let (code, report) = c.exec_code(&["/opt/hermes/.venv/bin/python", "-c", include_str!("tool_threads.py")]);
    assert_eq!(code, 0, "{report}");
}

/// A tool call is never blocked because another session's call has the
/// same provider id (`call_0`) and is still in the same hook: pinned
/// Hermes gates a hook's callback by that id alone, so a delegated group's
/// two children calling at once were one call, and one child's command was
/// blocked (`a_groups_helpers_end_together`'s rare red); with the image's
/// `hook_gate.py` each session's call is its own.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn hermes_hooks_tell_sessions_apart() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let c = Container::idle(&hermes_tag());
    let (code, report) = c.exec_code(&["/opt/hermes/.venv/bin/python", "-c", include_str!("hook_gate.py")]);
    assert_eq!(code, 0, "{report}");
    // and the gateway's preload installs it before Hermes runs
    let preload = c.exec_out(&["cat", "/opt/fragment/preload.py"]);
    assert!(preload.lines().any(|l| l == "hook_gate.install()"), "the gateway's preload installs hook_gate: {preload}");
}

/// Hermes' dashboard waits for a request (FIN-1203): pinned Hermes mounts
/// it as its gateway is READY, as a wake's first turn begins, and its
/// import held Python's lock beside that turn; a computer serves no one
/// its routes are for. With the image's `dashboard_lazy.py` the READY
/// warm-up starts nothing, and the mount waits for a first request.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn hermes_dashboard_waits_for_a_request() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let c = Container::idle(&hermes_tag());
    let (code, report) = c.exec_code(&["/opt/hermes/.venv/bin/python", "-c", include_str!("dashboard_lazy.py")]);
    assert_eq!(code, 0, "{report}");
    // and the gateway's preload installs it before Hermes runs
    let preload = c.exec_out(&["cat", "/opt/fragment/preload.py"]);
    assert!(preload.lines().any(|l| l == "dashboard_lazy.install()"), "the gateway's preload installs dashboard_lazy: {preload}");
}

/// Goal (Paul, 2026-10-09: a time-based fallback "only if time-based
/// fallback is built into hermes"): a tier agent whose model stalls, its
/// call streaming nothing, switches to the route's `fallback` by Hermes'
/// own mechanism, as the image configures it (hermes-boot's
/// `STALE_TIMEOUT_S`, `STREAM_RETRIES`, `api_max_retries` and
/// `fallback_providers`): its stale detector gives up on the call after
/// 20 s, tries it once more, then switches; the fallback's call names the
/// agent; and its next turn is on its tier again. Method: the scripted
/// model holds every tier call about `stall` for `STALL_S` (past the stale
/// timeout) and answers `fallback`'s at once.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_stalled_model_falls_back_to_the_routes_fallback() {
    let (fake, model, chat, c) = hermes_running().await;
    let calls = || model.calls.lock().unwrap().clone();
    let mentions = |call: &support::model::Call, words: &str| call.body["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).is_some_and(|m| m["content"].to_string().contains(words));
    let answered = |w: &support::fake::World, turn: &str| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn);
    let before = calls().len();
    let asked = Instant::now();
    let said = fake.say(&chat, &person("paul"), json!({ "text": "stall, then answer" }));
    let t = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let replied = tokio::time::timeout(Duration::from_secs(240), fake.until(600_000, "the stalled turn's reply", |w| answered(w, &t).is_some()));
    if replied.await.is_err() {
        let tried: Vec<String> = calls()[before..].iter().map(|c| format!("{} stream={}", c.model, c.stream)).collect();
        panic!("no reply to a stalled turn; the model was asked {tried:?}; the container said:\n{}", c.logs().lines().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
    let took = asked.elapsed();
    let made: Vec<support::model::Call> = calls()[before..].iter().filter(|c| c.path.ends_with("/chat/completions") && mentions(c, "stall, then answer")).cloned().collect();
    // its route's fallback (Paul, 2026-10-24: a route falls back within itself), by its id
    let fell = made.iter().position(|c| c.model == ROUTE_FALLBACK_ID);
    eprintln!("hermes: a stalled turn's reply in {} ms; its calls: {:?}", took.as_millis(), made.iter().map(|c| format!("{} stream={}", c.model, c.stream)).collect::<Vec<_>>());
    let fell = fell.unwrap_or_else(|| panic!("the turn never asked the route's fallback: {:?}", made.iter().map(|c| &c.model).collect::<Vec<_>>()));
    let stalled = made[..fell].iter().filter(|c| c.model == CHEAP_ID).count();
    assert!(stalled >= 2, "its tier was asked, and asked once more, before the fallback: {stalled} tries");
    let fallback = &made[fell];
    assert!(
        fallback.agent.as_deref() == Some("juniper--k3x9") || fallback.authorization.as_deref() == Some("Bearer agent:juniper--k3x9"),
        "the fallback's call names its agent, by header or key: {:?} {:?}",
        fallback.agent,
        fallback.authorization
    );
    assert!(took >= Duration::from_secs(38) && took < Duration::from_secs(150), "about two stale timeouts of 20 s, then the fallback's answer: {took:?}");
    fake.with(|w| {
        let reply = answered(w, &t).unwrap();
        let text = reply["text"].as_str().unwrap_or("");
        assert!(text.starts_with("scripted:") && text.contains("stall, then answer"), "the fallback's answer is the reply: {reply}");
    });
    fake.until(30_000, "the stalled turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;

    // the next turn starts on its tier again
    let before = calls().len();
    let said = fake.say(&chat, &person("paul"), json!({ "text": "and now?" }));
    let t2 = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(120_000, "the next turn's reply", |w| answered(w, &t2).is_some()).await;
    let next: Vec<String> = calls()[before..].iter().filter(|c| c.path.ends_with("/chat/completions") && mentions(c, "and now?")).map(|c| c.model.clone()).collect();
    assert_eq!(next.first().map(String::as_str), Some(CHEAP_ID), "the next turn is on its tier: {next:?}");
    assert!(!next.iter().any(|m| m == ROUTE_FALLBACK_ID), "and needs no fallback: {next:?}");
}

/// A turn whose tool writes a SQLite database of its own for about six
/// seconds (a commit every few ms), while Hermes writes its own.
const WRITING: &str = "run: python3 -c \"import sqlite3,time;c=sqlite3.connect('tool.db');c.execute('pragma journal_mode=wal');c.execute('create table if not exists t(x)');[(c.execute('insert into t values(randomblob(8000))'),c.commit(),time.sleep(0.01)) for _ in range(500)];print('wrote')\"";

/// Whether `WRITING`'s tool is running in `c` (a process whose command line
/// names its `randomblob`).
fn writing(c: &Container) -> bool {
    c.exec(&["pgrep", "-f", "randomblob"])
}

/// Whether a reported file is one of Hermes' own databases (its home's
/// `*.db`), or another SQLite file.
fn hermes_db(file: &serde_json::Value) -> bool {
    file["path"].as_str().is_some_and(|p| p.starts_with("/data/hermes/") && p.ends_with(".db"))
}

/// Goal : a save taken under the hold while turns write opens:
/// every one of Hermes' databases in it passes `quick_check`, whatever was
/// writing as it was taken. Method: saves taken many times during turns
/// whose tool writes a database of its own (and Hermes its own), half under
/// the hold (the databases copied by SQLite's online backup, their live
/// files left out) and half hot (no hold: `/data` as it is, the platform's
/// save before the hold), each restored into a fresh container, checked by
/// the image's own check as the platform runs it, then every SQLite file
/// found checked. Asserts the held saves are whole; reports the hot ones'
/// tear rate, and any other SQLite file's (a measure, not an assertion).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_save_taken_while_it_writes_opens() {
    const ROUNDS: u32 = 12;
    let (fake, _model, chat, c) = hermes_running().await;
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("saves");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut saves = vec![];
    for round in 0..ROUNDS {
        let said = fake.say(&chat, &person("paul"), json!({ "text": WRITING }));
        let t = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        // A script run from `-c`, which Hermes flags ("script execution via
        // -e/-c flag"), runs unasked: no card.
        let asked = Instant::now();
        // bounded: a minute
        while !writing(&c) {
            assert!(fake.with(|w| !w.bodies(&chat, "work", "turn.prompt").iter().any(|p| p["turn"] == t)), "round {round}: no card asks its owner");
            assert!(asked.elapsed() < Duration::from_secs(60), "round {round}: its tool never wrote; the container said:\n{}", c.logs());
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // the tool writing for about six seconds: the save is taken in its midst
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let held = round % 2 == 0;
        let t0 = Instant::now();
        let left_out = if held { hold(&c).unwrap_or_else(|| panic!("no answer to the hold; the container said:\n{}", c.logs())) } else { vec![] };
        let answered_ms = t0.elapsed().as_millis();
        let path = dir.join(format!("save-{round}.tar"));
        let bytes = save_data(&c, &left_out, &path);
        let saved_ms = t0.elapsed().as_millis();
        if held {
            unhold(&c);
        }
        eprintln!("save {round}: {} {bytes} bytes, answered in {answered_ms} ms, saved in {saved_ms} ms", if held { "held" } else { "hot" });
        saves.push((held, path));
        fake.until(120_000, "the writing turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    }
    // the seam: the tool wrote in its agent's work directory, not in Hermes' home
    assert!(c.exec(&["test", "-f", "/data/work/juniper--k3x9/tool.db"]), "the tool's database is the agent's work: {}", c.exec_out(&["sh", "-c", "find /data -name tool.db"]));
    let (mut held_torn, mut held_dbs, mut hot_torn, mut hot_dbs, mut other_torn, mut others) = (0, 0, 0, 0, 0, 0);
    for (held, path) in &saves {
        let t = Instant::now();
        let (code, said, files) = restore_and_check(&hermes_tag(), path);
        let torn: Vec<&serde_json::Value> = files.iter().filter(|f| f["ok"] != true).collect();
        eprintln!("{}: check {code} in {} ms ({}); {} SQLite files, torn: {torn:?}", path.display(), t.elapsed().as_millis(), said.trim(), files.len());
        let ours = files.iter().filter(|f| hermes_db(f)).count();
        let ours_torn = torn.iter().filter(|f| hermes_db(f)).count();
        assert!(ours > 0, "a save holds Hermes' databases: {files:?}");
        if *held {
            assert_eq!(code, 0, "the image's check of a held save passes: {said}");
            (held_dbs, held_torn) = (held_dbs + ours, held_torn + ours_torn);
        } else {
            (hot_dbs, hot_torn) = (hot_dbs + ours, hot_torn + ours_torn);
        }
        others += files.len() - ours;
        other_torn += torn.len() - ours_torn;
    }
    eprintln!("tear rate: Hermes' databases held {held_torn}/{held_dbs}, hot {hot_torn}/{hot_dbs}; other SQLite files {other_torn}/{others}");
    assert_eq!(held_torn, 0, "a held save's databases are whole");
}

/// The files under `/data`, each path with its size and time, but those
/// `leave` names (the hold's answer: anchored paths, `/` being `/data`).
fn files(c: &Container, leave: &[String]) -> BTreeMap<String, String> {
    let listed = c.exec_out(&["sh", "-c", "find /data -type f -printf '%s %T@ %p\\n'"]);
    let mut all = BTreeMap::new();
    for line in listed.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(size), Some(time), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if !leave.iter().any(|p| path.strip_prefix("/data") == Some(p.as_str())) {
            all.insert(path.to_string(), format!("{size} {time}"));
        }
    }
    all
}

/// The paths added, removed or changed from `before` to `after`.
fn changed(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let paths: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    paths.into_iter().filter(|p| before.get(*p) != after.get(*p)).cloned().collect()
}

/// What Hermes' gateway writes on its own timers, which the hold cannot
/// quiet (its gateway is not paused: P2), and which the save keeps as it
/// reads it (docs/computers.md, "What changes under the hold"): each
/// file replaced whole (a temp file beside it, fsynced, renamed over it, so
/// a save has the old or the new, never a mix), appended (a log), an empty
/// lock, or a copy only a broken config would read; and those temp files as
/// they are written. Read from Hermes v0.21.5, measured idle:
/// - its home's loop heartbeat (`state/gateway.heartbeat`, every 30 s), its
///   runtime status (`gateway_state.json`, every 60 s) and its channel
///   directory (`channel_directory.json`, every 5 minutes);
/// - in its home and each profile's, its cron ticker's stamps and lock
///   (`cron/ticker_*`, `cron/.tick.lock`, every 60 s, though its cron tool is
///   off), its logs, and its last-known-good copy of the profile's config
///   (`backups/config/config.yaml.good.<time>`): made once, in place, by the
///   first read of a `config.yaml` whose bytes its newest copy lacks (on a
///   first start, the gateway's catalog watcher's tick 30 s after it starts,
///   which reads the config with the catalog off), and read only when that
///   `config.yaml` will not parse, which the boot's never fail to do (each
///   written whole at every start).
fn kept_hot(path: &str) -> bool {
    let Some(rel) = path.strip_prefix("/data/hermes/") else { return false };
    let (home, rel) = match rel.strip_prefix("profiles/") {
        Some(p) => (false, p.split_once('/').map_or("", |(_, r)| r)),
        None => (true, rel),
    };
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let temp = name.starts_with('.') && name.ends_with(".tmp");
    let home_only = home && (matches!(rel, "state/gateway.heartbeat" | "gateway_state.json" | "channel_directory.json") || (temp && matches!(dir, "" | "state")));
    let each_home = matches!(rel, "cron/ticker_heartbeat" | "cron/ticker_last_success" | "cron/ticker_last_error" | "cron/.tick.lock")
        || (temp && dir == "cron")
        || (dir == "logs" && name.contains(".log"))
        || (dir == "backups/config" && name.starts_with("config.yaml.good."));
    home_only || each_home
}

/// What changed under `/data` while held that `kept_hot` does not explain.
fn unexplained(changed: &[String]) -> Vec<&String> {
    changed.iter().filter(|p| !kept_hot(p)).collect()
}

/// Each of `paths` Hermes replaces whole, a state or a stamp, read now:
/// whole, it parses as JSON; a stamp is its epoch, a number, and the
/// cron ticker's heartbeat its writer's pid after it (`<epoch> <pid>`, since
/// Hermes v0.21.6).
fn whole(c: &Container, paths: &[String]) {
    let replaced = |p: &&String| p.ends_with(".json") || ["/gateway.heartbeat", "/ticker_heartbeat", "/ticker_last_success", "/ticker_last_error"].iter().any(|s| p.ends_with(s));
    for p in paths.iter().filter(replaced) {
        let (code, text) = c.exec_code(&["cat", p]);
        if code != 0 {
            continue;
        }
        let stamp = p.ends_with("/ticker_heartbeat") && text.split_once(' ').is_some_and(|(epoch, pid)| epoch.parse::<f64>().is_ok() && pid.trim().parse::<u32>().is_ok());
        assert!(stamp || serde_json::from_str::<serde_json::Value>(&text).is_ok(), "{p} is whole: {text:?}");
    }
}

/// The caches Hermes' model-catalog refresh writes into the gateway's home.
const CATALOG_CACHES: [&str; 4] = ["model_catalog.json", "openrouter_curated_catalog.json", "nous_recommended_cache.json", "reasoning_caps.json"];

/// A hold kept this long, and until Hermes' heartbeat (every 30 s) and its
/// cron ticker (every 60 s, as its status is) have both run inside it, sees
/// each of Hermes' own idle timers but its 5-minute one, and the image's own
/// repo sync (every 60 s) were the hold not to quiet it: every run sees the
/// same. Past `HELD_MAX_MS` without them, the test fails.
const HELD_MS: u64 = 65_000;
const HELD_MAX_MS: u64 = 150_000;
/// Two of Hermes' timers, each seen rewritten inside the hold.
const TIMERS: [&str; 2] = ["/data/hermes/state/gateway.heartbeat", "/data/hermes/cron/ticker_heartbeat"];

/// Goal: once the guest says `held`, no file its save keeps changes
/// but what Hermes' gateway rewrites on its own timers, each whole
/// (`kept_hot`): the bridge claims nothing, the sync, the skills and the
/// agents' reads start no round, and the copy is done before the answer.
/// Hermes' gateway is not paused (P2: it cannot be asked), so the hold comes
/// between turns; what Hermes writes on its own while idle in a database
/// (its kanban dispatcher opens its board's on a timer, making its `-wal`
/// and `-shm`) is in the files its answer names, which the save leaves out
/// (their copies kept). Its model-catalog refresh, which on 2026-10-07
/// rewrote four caches inside this test's hold (then 5 s, landing in it
/// only in a slow run), is off, and Node's compile cache is out of `/data`.
/// Method: an idle Hermes held, a listing of the files under `/data` (each
/// path, size and time) but those the answer names, then another at least
/// `HELD_MS` later, once Hermes' heartbeat and cron ticker have both run:
/// past every one of those timers, so every run sees them inside the hold,
/// whenever it began. Then a message said while it is held is not
/// claimed until the hold goes (its bridge records it, unclaimed: its state
/// file is rewritten, whole).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn held_nothing_under_data_changes() {
    let (fake, _model, chat, c) = hermes_running().await;
    // between turns: once Hermes' start-up writes are done (its lazy
    // packages; its kanban dispatcher makes its board's database some
    // seconds after the gateway starts), two windows of three seconds with
    // no file changed but a database's journal and what Hermes' timers keep
    let journals = |p: &String| [".db-wal", ".db-shm", ".db-journal"].iter().any(|s| p.ends_with(s));
    let settled = |all: BTreeMap<String, String>| all.into_iter().filter(|(p, _)| !journals(p) && !kept_hot(p)).collect::<BTreeMap<_, _>>();
    let quiet = Instant::now();
    // bounded: two minutes
    while !c.exec(&["test", "-f", "/data/hermes/kanban.db"]) {
        assert!(quiet.elapsed() < Duration::from_secs(120), "Hermes never made its kanban board's database");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let mut last = settled(files(&c, &[]));
    let mut still = 0;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let now = settled(files(&c, &[]));
        still = if now == last { still + 1 } else { 0 };
        if still >= 2 {
            break;
        }
        last = now;
    }
    eprintln!("hermes: /data quiet {} ms after its first reply", quiet.elapsed().as_millis());
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; the container said:\n{}", c.logs()));
    // the databases it copied, and the caches a save leaves out: folders,
    // never a file of a person's (held.rs, `caches`)
    let (databases, caches): (Vec<&String>, Vec<&String>) = left_out.iter().partition(|l| l.contains(".db"));
    assert!(databases.iter().any(|l| *l == "/hermes/profiles/juniper--k3x9/state.db") && databases.iter().all(|l| l.starts_with("/hermes/")), "it names exactly the databases it copied: {left_out:?}");
    assert!(caches.iter().any(|l| *l == "/hermes/.cache/pip/") && caches.iter().all(|l| l.ends_with('/')), "the rest it names are cache folders: {caches:?}");
    assert!(c.exec(&["test", "-f", "/data/held-copies/manifest.json"]), "its copies are made before it answers");
    let before = files(&c, &left_out);
    let held = Instant::now();
    // bounded by HELD_MAX_MS
    let seen = loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let seen = changed(&before, &files(&c, &left_out));
        let fired = TIMERS.iter().all(|t| seen.iter().any(|p| p == t));
        if fired && held.elapsed() >= Duration::from_millis(HELD_MS) {
            break seen;
        }
        assert!(held.elapsed() < Duration::from_millis(HELD_MAX_MS), "Hermes' timers ran inside the hold ({TIMERS:?}): {seen:?}");
    };
    eprintln!("hermes: changed in {} ms held: {seen:?}", held.elapsed().as_millis());
    assert!(unexplained(&seen).is_empty(), "a file the save keeps changed while held, not one Hermes' timers rewrite whole: {:?} (all changed: {seen:?})", unexplained(&seen));
    whole(&c, &seen);
    // its catalogs, refreshed 30 s after the gateway started had they been
    // on, are not; Node's compile cache (its `npx --version` probes ran with
    // the first turn) is under /tmp
    for cache in CATALOG_CACHES {
        assert!(!c.exec(&["test", "-e", &format!("/data/hermes/cache/{cache}")]), "no catalog refresh wrote {cache}");
    }
    assert_eq!(c.exec_out(&["find", "/data", "-name", "node-compile-cache"]).trim(), "", "Node's compile cache is not under /data");
    assert!(!c.exec_out(&["find", "/tmp/node-compile-cache", "-type", "f"]).trim().is_empty(), "it is under /tmp, where npm's start put it");
    // a message as it is held: recorded, never claimed while held
    let said = fake.say(&chat, &person("paul"), json!({ "text": "said while held" }));
    let t = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    tokio::time::sleep(Duration::from_secs(5)).await;
    fake.with(|w| assert!(w.bodies(&chat, "work", "turn.start").iter().all(|s| s["turn"] != t), "held, the message is not claimed"));
    unhold(&c);
    fake.until(120_000, "the message answered once the hold goes", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    // the boot sees the hold go on its own poll (every 100 ms), apart from
    // the bridge's: waited for, bounded, not a fixed time
    let gone = Instant::now();
    while c.exec(&["test", "-e", "/data/held-copies"]) {
        assert!(gone.elapsed() < Duration::from_secs(10), "the copies go with the hold");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the agent's desktop looks like from inside the container, as the
/// hermes user: the pointer's position and the windows' titles, read from
/// the X server the profile publishes (`<profile>/bot-desktop/env`).
fn desk(c: &Container, profile: &str) -> serde_json::Value {
    const SCRIPT: &str = r#"import ctypes, json, os, re, subprocess, sys
env = dict(l.split("=", 1) for l in open(sys.argv[1]).read().splitlines() if "=" in l)
os.environ.update(env)
x = ctypes.cdll.LoadLibrary("libX11.so.6")
x.XOpenDisplay.restype, x.XOpenDisplay.argtypes = ctypes.c_void_p, [ctypes.c_char_p]
x.XDefaultRootWindow.restype, x.XDefaultRootWindow.argtypes = ctypes.c_ulong, [ctypes.c_void_p]
x.XQueryPointer.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 7
d = x.XOpenDisplay(env["DISPLAY"].encode())
root = x.XDefaultRootWindow(d)
v = [ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_int(), ctypes.c_int(), ctypes.c_int(), ctypes.c_int(), ctypes.c_uint()]
x.XQueryPointer(d, root, *[ctypes.byref(a) for a in v])
ids = re.findall(r"0x[0-9a-f]+", subprocess.run(["xprop", "-root", "_NET_CLIENT_LIST"], capture_output=True, text=True).stdout)
names = [subprocess.run(["xprop", "-id", w, "_NET_WM_NAME"], capture_output=True, text=True).stdout.split("=", 1)[-1].strip().strip('"') for w in ids]
print(json.dumps({"pointer": [v[2].value, v[3].value], "windows": names}))
"#;
    let env = format!("/data/hermes/profiles/{profile}/bot-desktop/env");
    let out = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", SCRIPT, &env]);
    serde_json::from_str(out.trim().lines().last().unwrap_or("null")).unwrap_or(serde_json::Value::Null)
}

/// Waits until the pointer on `profile`'s desktop is at `at` (looked at every
/// 200 ms, for at most 15 s), as a viewer's move puts it there: through the
/// screen's socket, the bridge and Xvnc, which a loaded runner slows. How
/// long it took.
async fn pointer_at(c: &Container, profile: &str, at: [i64; 2], what: &str) -> Duration {
    let t = Instant::now();
    // bounded: 15 s
    loop {
        let seen = desk(c, profile)["pointer"].clone();
        if seen == json!(at) {
            return t.elapsed();
        }
        assert!(t.elapsed() < Duration::from_secs(15), "{what}: the pointer is at {seen}, not {at:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// How long a move that must not land is given to land before its absence
/// counts: three times what a move that did land took, and at least a
/// second, so a slower runner gives it longer.
fn settle(took: Duration) -> Duration {
    (took * 3).max(Duration::from_secs(1))
}

/// Where the window titled `title` is on the agent's desktop, `[x, y, w,
/// h]`, as its X server has it (`xwininfo`, as the hermes user).
fn window(c: &Container, profile: &str, title: &str) -> Option<[usize; 4]> {
    let env = format!("/data/hermes/profiles/{profile}/bot-desktop/env");
    // By its UTF-8 name (_NET_WM_NAME): browser_exec marks the tab it
    // drives (`🐴 Example Domain - Chromium`), a name WM_NAME, which
    // xwininfo prints, cannot carry
    let script = format!("set -a; . {env}; for w in $(xprop -root _NET_CLIENT_LIST | grep -o '0x[0-9a-f]*'); do case \"$(xprop -id $w _NET_WM_NAME)\" in *\"$1\"*) xwininfo -id $w; break;; esac; done");
    let info = c.exec_out(&["/command/s6-setuidgid", "hermes", "bash", "-c", &script, "window", title]);
    // `Absolute upper-left X:  10`, `… Y:  10`, `Width: 1004`, `Height: 748`
    let field = |name: &str| info.lines().find_map(|l| l.trim().strip_prefix(name)).and_then(|v| v.trim().parse::<usize>().ok());
    Some([field("Absolute upper-left X:")?, field("Absolute upper-left Y:")?, field("Width:")?, field("Height:")?])
}

/// The share of `rect`'s pixels in `frame` (`width` wide) that are
/// example.com's background (`#eee`, or `#222` in a dark scheme): the page
/// drawn where its window is, as a viewer sees it.
fn page_shown(frame: &[u32], width: usize, rect: [usize; 4]) -> f64 {
    let [x, y, w, h] = rect;
    let (mut page, mut all) = (0usize, 0usize);
    for row in y..y + h {
        for col in x..(x + w).min(width) {
            if let Some(&p) = frame.get(row * width + col) {
                all += 1;
                page += usize::from(p == 0x00ee_eeee || p == 0x0022_2222);
            }
        }
    }
    page as f64 / all.max(1) as f64
}

/// The command line of the browser's Chromium (its first process).
fn chromium(c: &Container) -> String {
    c.exec_out(&["sh", "-c", "for p in $(pgrep -f -- '/(chrome(-headless-shell)?|chromium) ' | head -1); do tr '\\0' ' ' < /proc/$p/cmdline; done"])
}

/// The desktop browser on `profile`'s own browser profile, as Hermes'
/// browser_exec finds it to attach (`browser_launcher.running_instance`:
/// the profile's live Chromium and the DevTools endpoint it answers on):
/// `{pid, port, argv}`, or null.
fn desktop_browser(c: &Container, profile: &str) -> serde_json::Value {
    const SCRIPT: &str = r#"import json, os, sys
import psutil
os.chdir('/opt/hermes'); sys.path.insert(0, '/opt/hermes')
from tools.bot_desktop import browser
from tools.browser_launcher import running_instance
found = running_instance(str(browser.profile_dir()))
print(json.dumps({'pid': found[2], 'port': found[0], 'argv': psutil.Process(found[2]).cmdline()} if found else None))
"#;
    let (code, out) = c.exec_code(&["/command/s6-setuidgid", "hermes", "env", &format!("HERMES_HOME=/data/hermes/profiles/{profile}"), "/opt/hermes/.venv/bin/python", "-c", SCRIPT]);
    assert_eq!(code, 0, "the desktop browser's identity: {out}");
    serde_json::from_str(out.trim().lines().last().unwrap_or("null")).expect("the browser identity is JSON")
}

/// Whether `pid` in `c` is still running (neither gone nor a zombie waiting
/// for its parent to reap it).
fn pid_running(c: &Container, pid: u64) -> bool {
    let (code, stat) = c.exec_code(&["cat", &format!("/proc/{pid}/stat")]);
    code == 0 && stat.rsplit_once(") ").is_some_and(|(_, rest)| !matches!(rest.as_bytes().first(), Some(b'Z' | b'X' | b'x')))
}

/// Waits up to 20 s for `profile`'s desktop browser (`pid`) to finish
/// exiting after a direct `hermes computer-use screen stop`. Production's
/// idle stop closes Chromium first and waits for its process to exit
/// (`desktop::close_browser`); a direct `screen stop` pulls Xvnc out from
/// under Chromium, which closes its DevTools port a moment before its
/// process exits, and Hermes' `browser_launcher._alive` checks the process
/// itself (`proc.poll() is None`), so a browse in that gap reuses the dead
/// endpoint (FIN-1033).
async fn wait_for_browser_exit(c: &Container, profile: &str, pid: u64) {
    let t = Instant::now();
    // bounded: Chromium leaves with its display
    while (pid_running(c, pid) || !desktop_browser(c, profile).is_null()) && t.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(!pid_running(c, pid) && desktop_browser(c, profile).is_null(), "desktop stop closes its Chromium (pid {pid})");
}

/// Run the Browser icon through the desktop's own launcher and environment.
fn open_browser_icon(c: &Container, profile: &str) {
    const SCRIPT: &str = r#"import ctypes, os, sys, time
os.chdir('/opt/hermes'); sys.path.insert(0, '/opt/hermes')
from tools.bot_desktop import browser, runtime
from tools.browser_launcher import running_instance
panel = runtime.state_dir() / 'xdg/xfce4/panel'
number = (panel / '.hermes-browser-launcher').read_text().strip()
os.environ.update(runtime.published_env())
# Xfce has GIO's launcher library, without the optional `gio` CLI.
gio = ctypes.CDLL('libgio-2.0.so.0')
gio.g_desktop_app_info_new_from_filename.argtypes = [ctypes.c_char_p]
gio.g_desktop_app_info_new_from_filename.restype = ctypes.c_void_p
gio.g_app_info_launch.argtypes = [ctypes.c_void_p] * 4
gio.g_app_info_launch.restype = ctypes.c_int
icon = gio.g_desktop_app_info_new_from_filename(str(panel / f'launcher-{number}/hermes.desktop').encode())
assert icon and gio.g_app_info_launch(icon, None, None, None), 'the desktop entry launches'
for _ in range(200):
    if running_instance(str(browser.profile_dir())) is not None:
        break
    time.sleep(.1)
else:
    raise AssertionError('the Browser icon did not start Chromium within 20s')
"#;
    let (code, out) = c.exec_code(&["/command/s6-setuidgid", "hermes", "env", &format!("HERMES_HOME=/data/hermes/profiles/{profile}"), "/opt/hermes/.venv/bin/python", "-c", SCRIPT]);
    assert_eq!(code, 0, "the desktop's Browser icon: {out}");
}

/// Waits until `viewer`'s frame shows the browser's page where its window
/// is (within 30 s): where it is, `[x, y, w, h]`.
async fn browser_shown(c: &Container, viewer: &mut support::rfb::Viewer, what: &str) -> [usize; 4] {
    let t = Instant::now();
    loop {
        let at = window(c, "juniper--k3x9", "Example Domain");
        let frame = viewer.frame().await.unwrap_or_else(|e| panic!("{what}: the viewer's frame: {e}"));
        let page = at.map(|r| page_shown(&frame, viewer.width as usize, r));
        if let (Some(rect), Some(p)) = (at, page) {
            if p > 0.4 {
                return rect;
            }
        }
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "{what}: the browser never showed in the viewer's frame: its window at {at:?}, the page {page:?} of it; the desktop {}; chromium {}\n{}",
            desk(c, "juniper--k3x9"),
            chromium(c),
            c.logs().lines().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// An HTTP server that answers every request `{}` and keeps each one's
/// request line and headers: what a vendor's API would be sent.
struct Recorder {
    port: u16,
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Recorder {
    async fn start() -> Recorder {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.expect("the recorder listens");
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = seen.clone();
        tokio::spawn(async move {
            // bounded by the test: it ends with the runtime
            while let Ok((mut s, _)) = listener.accept().await {
                let kept = kept.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut b = [0u8; 4096];
                    // bounded: a request's head is at most 64 KiB
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 65_536 {
                        match s.read(&mut b).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&b[..n]),
                        }
                    }
                    kept.lock().unwrap().push(String::from_utf8_lossy(&head).into_owned());
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}").await;
                });
            }
        });
        Recorder { port, seen }
    }
}

/// The container's memory now, in MiB: its cgroup's anonymous memory (what
/// its processes hold, without the page cache).
fn anon_mib(c: &Container) -> u64 {
    let stat = c.exec_out(&["cat", "/sys/fs/cgroup/memory.stat"]);
    stat.lines().find_map(|l| l.strip_prefix("anon ")).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0) / 1_048_576
}

/// Goal: a person can watch and take over the agent's desktop, and the
/// agent operates it (docs/computers.md, Ports; Paul, 2026-10-05): before
/// any agent's call the screen's page, its control socket and its RFB
/// stream answer, the first agent's desktop started for its first viewer;
/// a viewer who takes over moves the pointer, and one who has not cannot;
/// the agent's `computer_use` is among its tools and captures the screen;
/// its browser opens on that desktop, in the frame of the viewer that has
/// watched since before it started; and the desktop restarted under its
/// viewers, a viewer that opens the screen again (the page does, on its
/// own) sees the browser on the new one. All run as Containers runs the
/// image (`Runtime::Hosted`: no `/dev/shm`, no Docker marker; p5,
/// 2026-10-05).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn the_hermes_desktop() {
    use fragment_bridge::net::Base;
    use support::rfb::{colours, Control, Viewer};
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    // its owner connected Google: the agent's placeholder, as the platform makes one
    let google = "fcx_google_0123456789abcdef0123456789abcdef";
    fake.with(|w| {
        w.computer["agents"][0]["credentials"] = json!([{ "provider": "google", "kind": "connection", "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"], "placeholder": google, "hosts": ["www.googleapis.com"] }]);
        w.computer["credentialEnv"] = json!(["GOOGLE_OAUTH_ACCESS_TOKEN"]);
    });
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("desk", &["juniper"]);
    let c = Container::run_on(Runtime::Hosted, &tag, fake.addr.port(), model.addr.port(), &[]);
    assert!(!c.exec(&["test", "-e", "/dev/shm"]) && !c.exec(&["test", "-e", "/.dockerenv"]), "run as Containers runs it: no /dev/shm, no Docker marker");
    fake.until(180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let base = Base::parse(&format!("http://127.0.0.1:{}", c.port(6080))).unwrap();
    let before = anon_mib(&c);
    eprintln!("desktop: the container holds {before} MiB before any screen");

    // before any agent's call: the page, the control socket, the RFB stream
    assert!(c.exec_out(&["curl", "-sf", "http://127.0.0.1:6080/"]).contains("Take over"));
    let mut watching = Control::open(&base, "watcher", "juniper--k3x9").await.unwrap_or_else(|e| panic!("the control socket: {e}"));
    assert_eq!(watching.next().await.unwrap(), json!({ "type": "control", "agent": "juniper--k3x9", "holder": null }), "a viewer hears whose screen it is, and who holds control");
    let t = Instant::now();
    let opened = Viewer::open(&base, "watcher", "juniper--k3x9", Duration::from_secs(60)).await;
    let mut watcher = opened.unwrap_or_else(|e| panic!("the screen's RFB stream: {e}\n{}\nlauncher: {}", c.logs(), c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/bot-desktop/launcher.log"])));
    eprintln!("desktop: first viewer to the RFB greeting {} ms; {}x{} {:?}", t.elapsed().as_millis(), watcher.width, watcher.height, watcher.name);
    // the desktop drawn: its wallpaper and panel, not one colour
    let t = Instant::now();
    let mut frame = watcher.frame().await.unwrap();
    while colours(&frame) <= 16 && t.elapsed() < Duration::from_secs(30) {
        tokio::time::sleep(Duration::from_millis(500)).await;
        frame = watcher.frame().await.unwrap();
    }
    let after = anon_mib(&c);
    eprintln!("desktop: a frame of {} colours {} ms on; the container holds {after} MiB with the desktop (+{})", colours(&frame), t.elapsed().as_millis(), after.saturating_sub(before));
    assert!(colours(&frame) > 16, "the desktop shows something: {} colours\n{}", colours(&frame), c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/bot-desktop/launcher.log"]));

    // Take over: the holder's pointer moves the screen's; a watcher's does not
    let mut driving = Control::open(&base, "driver", "juniper--k3x9").await.unwrap();
    assert_eq!(driving.next().await.unwrap()["holder"], json!(null));
    let mut driver = Viewer::open(&base, "driver", "juniper--k3x9", Duration::from_secs(30)).await.unwrap();
    assert!(driver.clipboard_caps, "Xvnc offers its extended clipboard, and the viewer answers it as noVNC does (a ClientCutText of negative length)");
    driving.say("take").await.unwrap();
    assert_eq!(driving.next().await.unwrap()["holder"], "driver");
    assert_eq!(watching.next().await.unwrap()["holder"], "driver", "every viewer hears who took over");
    driver.pointer(101, 57, 0).await.unwrap();
    let took = pointer_at(&c, "juniper--k3x9", [101, 57], "the holder moves the pointer").await;
    watcher.pointer(301, 257, 0).await.unwrap();
    tokio::time::sleep(settle(took)).await;
    assert_eq!(desk(&c, "juniper--k3x9")["pointer"], json!([101, 57]), "a watcher does not (given {:?}, the holder's move having taken {took:?})", settle(took));
    driving.say("give").await.unwrap();
    assert_eq!(driving.next().await.unwrap()["holder"], json!(null));

    // the agent's computer_use: among its tools, and it captures the screen
    let reply = |w: &support::fake::World, turn: &str| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn).and_then(|r| r["text"].as_str().map(str::to_string));
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "look at your screen" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(240_000, "the capture's reply", |w| reply(w, &turn).is_some()).await;
    let offered = model.calls.lock().unwrap().iter().find(|c| c.path.ends_with("/chat/completions") && c.body["messages"].to_string().contains("look at your screen")).map(|c| c.body["tools"].clone()).unwrap_or_default();
    let tools: Vec<&str> = offered.as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str()).collect();
    let search = offered.as_array().into_iter().flatten().find(|t| t["function"]["name"] == "tool_search").and_then(|t| t["function"]["description"].as_str()).unwrap_or("");
    let listed = search.find("computer_use").map(|i| search[i..].chars().take(160).collect::<String>());
    eprintln!("desktop: the agent's tools: {tools:?}; computer_use in tool_search's listing: {listed:?}");
    let captured = fake.with(|w| reply(w, &turn)).unwrap_or_default();
    eprintln!("desktop: the capture's reply: {}", captured.chars().take(600).collect::<String>());
    assert!(tools.contains(&"computer_use") || listed.is_some(), "computer_use is the agent's, directly or through tool_search: {tools:?}");
    // the screenshot is described by the route's vision model (the profile's
    // `auxiliary.vision`), as the agent, its image in the call
    let looked: Vec<(String, Option<String>, bool)> = model
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.body["messages"].to_string().contains("\"image_url\""))
        .map(|c| (c.model.clone(), c.agent.clone(), c.path.ends_with("/v1/chat/completions") && c.body["messages"].to_string().contains("data:image/")))
        .collect();
    eprintln!("desktop: the calls shown an image (model, agent, a data: image on /v1/chat/completions): {looked:?}");
    assert!(
        !looked.is_empty() && looked.iter().all(|(m, a, ok)| m == "vision" && a.as_deref() == Some("juniper--k3x9") && *ok),
        "the capture's screenshot goes to the route's vision model, as the agent: {looked:?}"
    );
    let exec_listed = search.contains("browser_exec");
    assert!((tools.contains(&"browser_exec") || exec_listed) && !tools.contains(&"browser_navigate"), "Hermes' browser_exec, directly or through tool_search, and no built-in browser_* tools: {tools:?}");

    // its browser, on its desktop, seen by the viewer that has watched
    // since before the desktop started
    let browse = |fake: &Fake| {
        let asked = fake.say(&chat, &person("paul"), json!({ "text": "browse: https://example.com" }));
        fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap())
    };
    let turn = browse(&fake);
    fake.until(240_000, "the browser's reply", |w| reply(w, &turn).is_some()).await;
    eprintln!("desktop: the browser's reply: {:?}", fake.with(|w| reply(w, &turn)));
    let rect = browser_shown(&c, &mut watcher, "the first browse").await;
    let started = chromium(&c);
    let before_pid = desktop_browser(&c, "juniper--k3x9")["pid"].as_u64().expect("the first browse's browser pid");
    eprintln!("desktop: the browser's window at {rect:?} in the watcher's frame; chromium {started}; the container holds {} MiB", anon_mib(&c));
    assert!(started.contains(" --no-sandbox --disable-dev-shm-usage "), "the image's Chromium, with the flags a container needs: {started}");
    // and the desktop's Browser icon, a person's after Take over, starts the
    // same Chromium on the same profile (Hermes' own `dock_argv`)
    let panel = "/data/hermes/profiles/juniper--k3x9/bot-desktop/xdg/xfce4/panel";
    let icon = c.exec_out(&["sh", "-c", &format!("cat {panel}/launcher-$(cat {panel}/.hermes-browser-launcher)/hermes.desktop")]);
    assert!(icon.lines().any(|l| l.starts_with("Exec=\"/opt/fragment/bin/chromium\" \"--user-data-dir=/data/hermes/profiles/juniper--k3x9/bot-desktop/browser-profile\" ")), "the Browser icon starts the shared desktop Chromium: {icon}");

    // The desktop restarts under its viewers (stopped as `hermes
    // computer-use screen stop` stops it): each viewer's stream ends with
    // its display, so a viewer knows to open it again (the screen's page
    // does, on its own); the one it opens starts the display at once, and
    // shows the browser on it at the agent's next call.
    let stopped = c.exec_code(&["env", "HOME=/data/hermes", "HERMES_HOME=/data/hermes", "/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/hermes", "-p", "juniper--k3x9", "computer-use", "screen", "stop"]);
    eprintln!("desktop: stopped: {stopped:?}");
    let ended = tokio::time::timeout(Duration::from_secs(15), watcher.frame()).await.map(|r| r.map(|f| f.len()));
    assert!(matches!(ended, Ok(Err(_))), "the watcher's stream ends with its display: {ended:?}");
    wait_for_browser_exit(&c, "juniper--k3x9", before_pid).await;
    let t = Instant::now();
    let mut again = Viewer::open(&base, "watcher", "juniper--k3x9", Duration::from_secs(30)).await.unwrap_or_else(|e| panic!("the watcher, back: {e}\n{}", c.logs()));
    eprintln!("desktop: the watcher back on a desktop started for it in {} ms", t.elapsed().as_millis());
    let turn = browse(&fake);
    fake.until(240_000, "the browser's reply after the restart", |w| reply(w, &turn).is_some()).await;
    eprintln!("desktop: the browser's reply after the restart: {:?}", fake.with(|w| reply(w, &turn)));
    let rect = browser_shown(&c, &mut again, "after the desktop's restart").await;
    eprintln!("desktop: the browser's window at {rect:?} after the restart; chromium {}", chromium(&c));

    // gws, Google's Workspace CLI: in the image, and run in the agent's
    // terminal it sends the agent's Google placeholder as its bearer token
    // (the computer's egress swaps it on Google's hosts). Its Drive API is
    // pointed at a recorder (a discovery document in its cache) to see it.
    let version = c.exec_out(&["gws", "--version"]);
    assert!(version.contains("0.22.5"), "gws is pinned: {version}");
    let api = Recorder::start().await;
    let doc = json!({
        "name": "drive", "version": "v3", "rootUrl": format!("http://api.fragment.internal:{}/", api.port), "servicePath": "drive/v3/",
        "resources": { "files": { "methods": { "list": { "id": "drive.files.list", "httpMethod": "GET", "path": "files", "scopes": ["https://www.googleapis.com/auth/drive"] } } } },
    });
    let planted = format!("mkdir -p /tmp/gws/cache && printf '%s' '{doc}' > /tmp/gws/cache/drive_v3.json");
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", &planted]));
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "run: GOOGLE_WORKSPACE_CLI_CONFIG_DIR=/tmp/gws gws drive files list" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(240_000, "gws's reply", |w| reply(w, &turn).is_some()).await;
    let seen = api.seen.lock().unwrap().clone();
    eprintln!("desktop: gws in the agent's terminal said {:?}; its API saw {seen:?}", fake.with(|w| reply(w, &turn)));
    assert!(
        seen.iter().any(|r| r.starts_with("GET /drive/v3/files") && r.to_ascii_lowercase().contains(&format!("authorization: bearer {google}"))),
        "gws sends the agent's placeholder as its bearer token: {seen:?}; it said {:?}",
        fake.with(|w| reply(w, &turn))
    );
}

/// Goal: the agent's first browser_exec starts regular Chromium on its own
/// screen, and the page sees `navigator.webdriver` false; each page it
/// opens comes to the front of that screen; the Browser icon
/// shares that process and its cookies. A turn's end leaves it up;
/// stopping its desktop closes it and keeps its cookies. A person's
/// Browser icon first (`navigator.webdriver` false there too), a browser
/// crash and a whole computer restart reuse the same jar.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_regular_browser_is_shared_by_the_desktop_and_tools() {
    use support::rfb::Viewer;
    let (fake, _model, chat, c) = hermes_running().await;
    let profile = "juniper--k3x9";
    assert!(!desktop_up(&c, profile), "no desktop or browser starts at boot");
    let navigate = tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    let first = desktop_browser(&c, profile);
    assert!(first.is_object(), "browser_exec starts its desktop browser: {navigate}");
    let argv: Vec<&str> = first["argv"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(argv[0].ends_with("/chromium"), "regular Chromium, not the testing bundle: {argv:?}");
    for wanted in ["--test-type", "--no-sandbox", "--disable-dev-shm-usage", "--disable-blink-features=AutomationControlled", "--user-data-dir=/data/hermes/profiles/juniper--k3x9/bot-desktop/browser-profile"] {
        assert!(argv.contains(&wanted), "{wanted}: {argv:?}");
    }
    assert!(first["port"].as_u64().is_some_and(|p| p > 0), "a live DevTools endpoint: {first}");
    for unwanted in ["--enable-automation", "--remote-debugging-pipe", "--headless"] {
        assert!(!argv.iter().any(|arg| arg.starts_with(unwanted)), "no {unwanted}: {argv:?}");
    }
    // Hermes' janitor leaves the browser it started to the desktop's idle
    // stop: the managed overlay's day, read as the gateway reads it
    let idle = hermes_python(&c, &[], "import json\nfrom tools.browser_session import BROWSER_SESSION_INACTIVITY_TIMEOUT as t\nprint(json.dumps({'idle': t}))");
    assert_eq!(idle["idle"], json!(86_400), "the janitor's bound is the overlay's day (hermes-boot's BROWSER_IDLE_S): {idle}");
    let webdriver = "inspect browser: navigator.webdriver === false ? 'ordinary-browser' : 'automation-enabled'";
    let ordinary = tool_said(&fake, &chat, &c, webdriver).await;
    assert!(ordinary.contains("ordinary-browser"), "the page sees webdriver false: {ordinary}");
    let cookie = tool_said(&fake, &chat, &c, "inspect browser: document.cookie = 'fragment_browser_probe=kept; Max-Age=3600; SameSite=Lax'; document.cookie").await;
    assert!(cookie.contains("fragment_browser_probe=kept"), "a real persistent cookie: {cookie}");
    // A second page opens in a tab of its own (browser_exec's `new_tab`),
    // which comes to the front: its screen shows what the agent works on,
    // and a file input it clicks there opens the desktop's file dialog.
    tool_said(&fake, &chat, &c, "browse: https://example.com/?second").await;
    let shown = tool_said(&fake, &chat, &c, "inspect browser: document.visibilityState + ' ' + location.search").await;
    assert!(shown.contains("visible ?second"), "the agent's tab is the one its screen shows: {shown}");

    let base = fragment_bridge::net::Base::parse(&format!("http://127.0.0.1:{}", c.port(6080))).unwrap();
    let _viewer = Viewer::open(&base, "watcher", profile, Duration::from_secs(30)).await.unwrap();
    open_browser_icon(&c, profile);
    assert_eq!(desktop_browser(&c, profile)["pid"], first["pid"], "the icon reuses the tool's browser, which outlived the turns that used it");

    // This stop is Hermes' own, at once, which ends the browser with its
    // display: it waits for Chromium to write the cookie (every 30 s). The
    // boot's idle stop closes the browser first and needs no wait
    // (`the_agents_browser_lives_as_long_as_its_desktop`).
    cookie_on_disk(&c, profile, "fragment_browser_probe").await;
    let stopped = c.exec_code(&["env", "HERMES_HOME=/data/hermes", "/command/s6-setuidgid", "hermes", "hermes", "-p", profile, "computer-use", "screen", "stop"]);
    assert_eq!(stopped.0, 0, "desktop stop: {stopped:?}");
    let first_pid = first["pid"].as_u64().expect("the first browser's pid");
    wait_for_browser_exit(&c, profile, first_pid).await;
    let _back = Viewer::open(&base, "watcher", profile, Duration::from_secs(30)).await.unwrap();
    open_browser_icon(&c, profile); // A person starts this browser before any tool.
    let human_first = desktop_browser(&c, profile);
    assert_ne!(human_first["pid"], first["pid"], "a fresh browser after the stop");
    let read_cookie = "inspect browser: document.cookie.includes('fragment_browser_probe=kept') ? 'cookie-kept' : 'cookie-missing'";
    tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    let cookie = tool_said(&fake, &chat, &c, read_cookie).await;
    assert!(cookie.contains("cookie-kept"), "the tools attach to the person's browser with its cookie: {cookie}");
    assert_eq!(desktop_browser(&c, profile)["pid"], human_first["pid"]);
    let ordinary = tool_said(&fake, &chat, &c, webdriver).await;
    assert!(ordinary.contains("ordinary-browser"), "a browser a person started shows webdriver false too: {ordinary}");

    assert!(c.exec(&["kill", "-KILL", &human_first["pid"].to_string()]));
    tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    let after = desktop_browser(&c, profile);
    assert!(after.is_object() && after["pid"] != human_first["pid"], "a crash starts a new browser, not the stale endpoint: {after}");
    c.restart();
    let navigated = tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    let cookie = tool_said(&fake, &chat, &c, read_cookie).await;
    assert!(cookie.contains("cookie-kept"), "the cookie survives a computer restart: {cookie}; {navigated}");
}

/// Goal (FIN-1054): a browser lock saved with the agent's profile never
/// keeps its browser from starting in the next life. A computer saved with
/// its browser up (a sleep within its desktop's idle bound, or a stop cut
/// short) wakes in another container, another host, its profile carrying
/// Chromium's `SingletonLock` with the last host's name and pid. Before the
/// boot removed it (`desktop::unlock_saved`), that wake's first browse
/// failed (Hermes' launcher: "in use by a Chromium in another
/// environment"), and so did every browse after it, until the agent deleted
/// the lock itself. Method: a browse, then the platform's hold and save
/// with the browser up, the container killed, and a new one woken from the
/// save, whose first browse is asked of it (also timed: the first
/// navigation of a life, FIN-1054's second half).
/// (`FRAGMENT_DOCKER_SKIP_BUILD=1 FRAGMENT_DOCKER_HERMES_TAG=<an image>`
/// runs this against another image.)
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_saved_browser_lock_never_keeps_the_next_lifes_browser_from_starting() {
    let (fake, model, chat, c) = hermes_running().await;
    let profile = "juniper--k3x9";
    let t = Instant::now();
    let navigated = tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    eprintln!("lock: the first life's first browse (its browser started) took {} ms: {navigated}", t.elapsed().as_millis());
    let lock = format!("/data/work/{profile}/browser-profile/SingletonLock");
    let held = c.exec_out(&["readlink", &lock]).trim().to_string();
    let host = c.exec_out(&["hostname"]).trim().to_string();
    assert!(desktop_browser(&c, profile).is_object() && held.starts_with(&format!("{host}-")), "its browser up, its lock naming this host: {held:?} ({host}); {navigated}");

    // its sleep with the browser up: held, saved, then the container gone
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(&fake, &chat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("browser-lock");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("asleep.tar");
    save_data(&c, &left_out, &save);
    assert!(Command::new(docker()).args(["kill", "--signal", "KILL", &c.id]).output().expect("docker runs").status.success());
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;

    // the next life: another container, another host, woken from the save
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    assert_eq!(c.exec_out(&["readlink", &lock]).trim(), held, "the save carries the last life's lock");
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {said}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat again", |w| w.follows() >= 2).await;
    let t = Instant::now();
    let navigated = tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    eprintln!("lock: the next life's first browse took {} ms: {navigated}", t.elapsed().as_millis());
    let browser = desktop_browser(&c, profile);
    assert!(browser.is_object() && navigated.contains("\"success\": true") && navigated.contains("Example Domain"), "the next life's first browse starts its browser and opens the page: {browser}; {navigated}\n{}", told(&fake, &chat, &c));
    let now = c.exec_out(&["readlink", &lock]).trim().to_string();
    assert!(now != held && now.starts_with(&format!("{}-", c.exec_out(&["hostname"]).trim())), "this life's browser holds the profile: {now:?}");
    let unlocked: Vec<serde_json::Value> = events_since(&c.logs(), 0).into_iter().filter(|e| e["event"].as_str().is_some_and(|n| n.starts_with("boot.browser_unlock"))).collect();
    assert_eq!(unlocked, vec![json!({ "at": unlocked[0]["at"], "event": "boot.browser_unlocked", "profile": format!("/work/{profile}/browser-profile"), "lock": held })], "the boot removed the last life's lock, and only that");
}

/// A page server on the computer (127.0.0.1:8770): `/set?v=<v>` sets the
/// cookie `fresh=<v>` (an hour), and `/get` names the cookie it was sent in
/// its title.
const COOKIE_SERVER: &str = r#"from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        if self.path.startswith('/set?v='):
            v = self.path.split('=', 1)[1]
            body, cookie = f'<title>set {v}</title>set'.encode(), f'fresh={v}; Max-Age=3600; Path=/'
        else:
            body, cookie = f"<title>cookie {self.headers.get('cookie') or 'none'}</title>".encode(), None
        self.send_response(200)
        if cookie:
            self.send_header('set-cookie', cookie)
        self.send_header('content-type', 'text/html'); self.send_header('content-length', str(len(body))); self.end_headers(); self.wfile.write(body)
ThreadingHTTPServer(('127.0.0.1', 8770), H).serve_forever()
"#;

/// Goal: the agent's browser lives exactly as long as its desktop. Unwatched,
/// the desktop stops at its idle bound (here 15 s) and its browser is closed
/// first as a person would close it, so a cookie a page set moments before
/// is kept: Chromium writes its cookies every 30 s, and a desktop stopped
/// under it lost them (a site that rotates its sign-in cookie signs the
/// agent out). Watched (a viewer, no Take over), the desktop stays up past
/// its bound, and so does the browser browser_exec started: Hermes' own
/// janitor counts only its tool's calls and a Take over, never a viewer.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn the_agents_browser_lives_as_long_as_its_desktop() {
    use support::rfb::Viewer;
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("browser-life", &["juniper"]);
    let c = Container::run_on(Runtime::Hosted, &tag, fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_SCREEN_IDLE_MS", "15000")]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let profile = "juniper--k3x9";
    // the idle stop is the boot's alone: Hermes' own watchers, its gateway's
    // and its desktop launcher's, which stop it with no close, are off
    let hermes_idle = hermes_python(&c, &["HERMES_HOME=/data/hermes/profiles/juniper--k3x9"], "import json\nfrom tools.bot_desktop import runtime\nprint(json.dumps({'idle': runtime.idle_stop_seconds()}))");
    assert_eq!(hermes_idle["idle"], json!(0.0), "Hermes' idle stop is off: {hermes_idle}");
    assert!(c.exec(&["sh", "-c", &format!("cat > /tmp/cookie_server.py <<'SERVER'\n{COOKIE_SERVER}SERVER\nsetsid python3 /tmp/cookie_server.py > /tmp/cookie_server.log 2>&1 < /dev/null &")]));
    async fn gone(c: &Container, profile: &str, what: &str) {
        let t = Instant::now();
        // bounded: its idle bound, a look every 3.75 s, and Hermes' own stop
        while desktop_up(c, profile) && t.elapsed() < Duration::from_secs(90) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert!(!desktop_up(c, profile), "{what}: the unwatched desktop stops: {}", c.logs().lines().filter(|l| l.contains("screen.")).collect::<Vec<_>>().join("\n"));
        assert!(desktop_browser(c, profile).is_null(), "{what}: and its browser with it");
    }

    // unwatched: a cookie set, then the desktop's idle stop at once
    let set = tool_said(&fake, &chat, &c, "browse: http://127.0.0.1:8770/set?v=fresh-1").await;
    assert!(set.contains("set fresh-1"), "the page set its cookie: {set}");
    gone(&c, profile, "after the cookie").await;
    let read = tool_said(&fake, &chat, &c, "browse: http://127.0.0.1:8770/get").await;
    assert!(read.contains("cookie fresh=fresh-1"), "a cookie set moments before the idle stop is kept: {read}");

    // watched: the agent's browser outlives its idle bound and Hermes' janitor's tick
    let base = fragment_bridge::net::Base::parse(&format!("http://127.0.0.1:{}", c.port(6080))).unwrap();
    let mut viewer = Viewer::open(&base, "watcher", profile, Duration::from_secs(60)).await.unwrap_or_else(|e| panic!("the screen: {e}\n{}", c.logs()));
    tool_said(&fake, &chat, &c, "browse: http://127.0.0.1:8770/get").await;
    let first = desktop_browser(&c, profile);
    assert!(first.is_object(), "browser_exec's browser, watched: {first}");
    let t = Instant::now();
    // bounded: 75 s, past the idle bound and two of the janitor's 30 s ticks
    while t.elapsed() < Duration::from_secs(75) {
        let _ = tokio::time::timeout(Duration::from_secs(2), viewer.frame()).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert!(desktop_up(&c, profile), "a watched desktop stays up");
    assert_eq!(desktop_browser(&c, profile)["pid"], first["pid"], "and the browser the agent left on it, while a person watches");
    drop(viewer);
    gone(&c, profile, "once no one watches").await;
}

/// Waits (at most 60 s) until `profile`'s desktop browser has written its
/// cookie `name` to its profile on disk, read without its lock
/// (`immutable`), as a running Chromium holds it.
async fn cookie_on_disk(c: &Container, profile: &str, name: &str) {
    let jar = format!("/data/work/{profile}/browser-profile/Default");
    let count = format!("for f in {jar}/Network/Cookies {jar}/Cookies; do [ -f \"$f\" ] && sqlite3 \"file:$f?immutable=1\" \"select count(*) from cookies where name = '{name}'\"; done");
    let t = Instant::now();
    // bounded: two of Chromium's commits
    loop {
        let found = c.exec_out(&["/command/s6-setuidgid", "hermes", "sh", "-c", &count]);
        if found.lines().any(|l| l.trim().parse::<u32>().is_ok_and(|n| n > 0)) {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "{name} never reached {jar}'s cookies: {found:?}");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Hermes' own reading of `profile`'s Bot Desktop lease, as its
/// computer_use reads it before every action: `{holder, viewer_id, epoch,
/// refused}`, `refused` being what `assert_agent_may_act` raised (its
/// `human_has_control`), or null.
fn hermes_lease(c: &Container, profile: &str) -> serde_json::Value {
    const SCRIPT: &str = r#"import json, os, sys
os.chdir('/opt/hermes'); sys.path.insert(0, '/opt/hermes')
from tools.bot_desktop import lease
home = sys.argv[1]
l = lease.get(home)
try:
    lease.assert_agent_may_act(home); refused = None
except lease.HumanHasControl as e:
    refused = str(e)
print(json.dumps({"holder": l.holder, "viewer_id": l.viewer_id, "epoch": l.epoch, "refused": refused}))
"#;
    let home = format!("/data/hermes/profiles/{profile}");
    let out = c.exec_out(&["env", "HERMES_HOME=/data/hermes", "/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", SCRIPT, &home]);
    serde_json::from_str(out.trim().lines().last().unwrap_or("null")).unwrap_or(serde_json::Value::Null)
}

/// Whether `profile`'s desktop is up: its launcher's published environment.
fn desktop_up(c: &Container, profile: &str) -> bool {
    c.exec(&["test", "-e", &format!("/data/hermes/profiles/{profile}/bot-desktop/env")])
}

/// The environment of `profile`'s desktop session (its panel's, which opens
/// its terminals and links), read as hermes: a process's environment is its
/// own user's to read.
async fn desktop_session(c: &Container, profile: &str) -> serde_json::Value {
    const SESSION_ENV: &str = r#"import json, os, sys
for pid in filter(str.isdigit, os.listdir("/proc")):
    try:
        cmd = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")[0].decode(errors="replace")
        env = dict(e.split("=", 1) for e in open(f"/proc/{pid}/environ", "rb").read().decode(errors="replace").split("\0") if "=" in e)
    except Exception:
        continue
    if cmd.endswith("xfce4-panel") and env.get("HERMES_BD_PROFILE") == sys.argv[1]:
        print(json.dumps(env))
        break
"#;
    let t = Instant::now();
    // bounded: 90 s for the desktop to start
    loop {
        let out = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", SESSION_ENV, profile]);
        if let Ok(env) = serde_json::from_str::<serde_json::Value>(out.trim()) {
            return env;
        }
        assert!(t.elapsed() < Duration::from_secs(90), "no panel on {profile}'s desktop: {out}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// `cmd` run by `sh` as hermes in a desktop session's environment, as a
/// terminal there runs it: its exit code and what it printed.
fn in_session(c: &Container, session: &serde_json::Value, cmd: &str) -> (i32, String) {
    const RUN: &str = r#"import json, subprocess, sys
env = json.loads(sys.argv[1])
sys.exit(subprocess.run([env.get("SHELL", "/bin/sh"), "-c", sys.argv[2]], env=env, cwd=env["HOME"]).returncode)
"#;
    c.exec_code(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", RUN, &session.to_string(), cmd])
}

/// The pages open in the browser holding `user_data_dir` (by its real path:
/// a profile names its jar through a link), its tabs' URLs read over its
/// DevTools port, and its process: none if none holds it.
fn browser_pages(c: &Container, user_data_dir: &str) -> Option<(u32, Vec<String>)> {
    const PAGES: &str = r#"import json, os, sys, urllib.request
import psutil
jar = os.path.realpath(sys.argv[1])
for p in psutil.process_iter(["pid", "cmdline"]):
    argv = p.info["cmdline"] or []
    held = next((a.split("=", 1)[1] for a in argv if a.startswith("--user-data-dir=")), None)
    if held and os.path.realpath(held) == jar and not any(a.startswith("--type=") for a in argv):
        # Hermes' launches ask for DevTools port 0; Chromium names its port here
        try:
            port = open(os.path.join(jar, "DevToolsActivePort")).readline().strip()
        except OSError:
            port = None
        if port:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            pages = json.load(opener.open(f"http://127.0.0.1:{port}/json/list", timeout=5))
            print(json.dumps({"pid": p.info["pid"], "urls": [t["url"] for t in pages if t.get("type") == "page"]}))
            break
"#;
    let out = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", PAGES, user_data_dir]);
    let v: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    Some((v["pid"].as_u64()? as u32, v["urls"].as_array()?.iter().filter_map(|u| u.as_str().map(str::to_string)).collect()))
}

/// The process of the browser holding `jar` once it shows `url`.
async fn showing(c: &Container, profile: &str, jar: &str, url: &str) -> u32 {
    let t = Instant::now();
    // bounded: 60 s for the browser to start and show it
    loop {
        if let Some((pid, urls)) = browser_pages(c, jar) {
            if urls.iter().any(|u| u == url) {
                return pid;
            }
        }
        assert!(t.elapsed() < Duration::from_secs(60), "{url} never showed in its browser: {:?}; windows {}; browsers' jars:\n{}", browser_pages(c, jar), desk(c, profile)["windows"], c.exec_out(&["sh", "-c", "ps -eo args | grep -o -- '--user-data-dir=[^ ]*' | sort | uniq -c"]));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Goal (FIN-351): a link opened on an agent's desktop (a terminal's
/// `claude auth login` sign-in, xdg-open) opens in that agent's own
/// Chromium, started for it, and no window asks its person which browser
/// to use. Replay: a second link goes to the same browser. Invalid: opened
/// outside a desktop, it fails saying so, starting nothing.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_link_opened_on_the_desktop_opens_in_its_own_browser() {
    let (_fake, _model, _chat, c) = hermes_running().await;
    let profile = "juniper--k3x9";
    let jar = "/data/work/juniper--k3x9/browser-profile";
    let (code, said) = c.exec_code(&["/opt/fragment/bin/hermes-boot", "screen-start", profile]);
    assert_eq!(code, 0, "the desktop starts: {said}");
    let session = desktop_session(&c, profile).await;
    assert!(browser_pages(&c, jar).is_none(), "no browser before a link");

    let opened = |c: &Container, url: &str| {
        let (code, said) = in_session(c, &session, &format!("xdg-open '{url}'"));
        assert_eq!(code, 0, "xdg-open {url}: {said}");
    };
    let first = "http://127.0.0.1:9/fragment-link-one";
    opened(&c, first);
    let pid = showing(&c, profile, jar, first).await;
    let windows = desk(&c, profile)["windows"].to_string();
    assert!(!windows.contains("Choose Preferred Application") && !windows.contains("Preferred"), "no one asked which browser: {windows}");

    // replay: a second link, the same browser
    let second = "http://127.0.0.1:9/fragment-link-two";
    opened(&c, second);
    assert_eq!(showing(&c, profile, jar, second).await, pid, "the same browser");
    eprintln!("desktop link: both links in juniper's own browser (pid {pid}): {:?}; windows {windows}", browser_pages(&c, jar).map(|(_, u)| u));

    // invalid: outside the desktop, no browser to open it in
    let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "/opt/fragment/bin/desktop-browser", "http://127.0.0.1:9/nowhere"]);
    assert!(code != 0 && said.contains("desktop is not running"), "{code}: {said}");
}

/// Goal: two agents on one computer, two desktops (Hermes gives each
/// profile its own), each its own screen: a socket naming juniper is
/// juniper's desktop and one naming fred is fred's, each started for its
/// own first viewer; an agent not on the computer, or no name, refused.
/// Take over of juniper's screen is juniper's Bot Desktop lease, as Hermes
/// reads it (`human`, the viewer, `human_has_control`), and juniper's
/// computer_use refuses while it holds, fred's working on its own desktop;
/// Give back is juniper's again, and its computer_use works. A desktop no
/// one watches or uses stops after the idle bound (here 30 s), one watched
/// does not, and the next viewer starts it again, the browser's profile
/// (in the agent's work) kept. As Containers runs the image.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn two_agents_two_desktops() {
    use fragment_bridge::net::Base;
    use support::rfb::{Control, Viewer};
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let fake = Fake::start("0.0.0.0:0", &["juniper", "fred"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let (jchat, fchat) = (fake.chat("juniper-desk", &["juniper"]), fake.chat("fred-desk", &["fred"]));
    let c = Container::run_on(Runtime::Hosted, &tag, fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_SCREEN_IDLE_MS", "30000")]);
    fake.until(180_000, "Hermes' bridge to follow both agents' chats", |w| w.follows() >= 4).await;
    let base = Base::parse(&format!("http://127.0.0.1:{}", c.port(6080))).unwrap();
    let screens: serde_json::Value = serde_json::from_str(&c.exec_out(&["cat", "/var/lib/fragment-run/screens.json"])).unwrap_or_default();
    eprintln!("two desktops: the screens file {screens}");
    assert!(!c.exec(&["test", "-e", "/var/lib/fragment-run/screen.sock"]), "no one screen for every agent");

    // each agent's own screen, refusals included
    let mut jc = Control::open(&base, "watcher", "juniper--k3x9").await.unwrap();
    assert_eq!(jc.next().await.unwrap(), json!({ "type": "control", "agent": "juniper--k3x9", "holder": null }));
    let mut fc = Control::open(&base, "watcher", "fred--k3x9").await.unwrap();
    assert_eq!(fc.next().await.unwrap(), json!({ "type": "control", "agent": "fred--k3x9", "holder": null }));
    let nobody = fragment_bridge::net::connect_ws(&base, "/websockify?viewer=w&agent=nobody--k3x9", &[]).await.err().unwrap_or_default();
    assert!(nobody.contains("404"), "an agent not on this computer: {nobody}");
    let unnamed = fragment_bridge::net::connect_ws(&base, "/websockify?viewer=w&agent=../fred--k3x9", &[]).await.err().unwrap_or_default();
    assert!(unnamed.contains("400"), "no agent's name: {unnamed}");
    let t = Instant::now();
    let jv = Viewer::open(&base, "watcher", "juniper--k3x9", Duration::from_secs(60)).await.unwrap_or_else(|e| panic!("juniper's screen: {e}\n{}", c.logs()));
    let mut fv = Viewer::open(&base, "watcher", "fred--k3x9", Duration::from_secs(60)).await.unwrap_or_else(|e| panic!("fred's screen: {e}\n{}", c.logs()));
    eprintln!("two desktops: both up for their viewers in {} ms; the container holds {} MiB", t.elapsed().as_millis(), anon_mib(&c));
    assert_eq!((jv.name.as_str(), fv.name.as_str()), ("hermes:juniper--k3x9", "hermes:fred--k3x9"), "each socket shows its own agent's desktop");
    let xvnc = c.exec_out(&["sh", "-c", "pgrep -x Xvnc | wc -l"]);
    assert_eq!(xvnc.trim(), "2", "two desktops, two X servers");
    // Both icons start a browser, each on its own agent's profile.
    open_browser_icon(&c, "juniper--k3x9");
    open_browser_icon(&c, "fred--k3x9");
    let (jb, fb) = (desktop_browser(&c, "juniper--k3x9"), desktop_browser(&c, "fred--k3x9"));
    assert_ne!(jb["port"], fb["port"], "two agents never share a CDP port");
    assert_ne!(jb["pid"], fb["pid"], "two browser processes");

    // Take over of juniper's screen is juniper's lease
    let mut driving = Control::open(&base, "driver", "juniper--k3x9").await.unwrap();
    assert_eq!(driving.next().await.unwrap()["holder"], json!(null));
    let mut driver = Viewer::open(&base, "driver", "juniper--k3x9", Duration::from_secs(30)).await.unwrap();
    driving.say("take").await.unwrap();
    assert_eq!(driving.next().await.unwrap()["holder"], "driver");
    assert_eq!(jc.next().await.unwrap()["holder"], "driver", "juniper's watcher hears it");
    let (jl, fl) = (hermes_lease(&c, "juniper--k3x9"), hermes_lease(&c, "fred--k3x9"));
    eprintln!("two desktops: juniper's lease as Hermes reads it {jl}; fred's {fl}");
    assert!(jl["holder"] == "human" && jl["viewer_id"] == "driver" && jl["refused"].is_string(), "juniper's lease is the person's, and Hermes refuses juniper's screen actions: {jl}");
    assert!(fl["holder"] == "agent" && fl["refused"].is_null(), "fred's is fred's: {fl}");
    driver.pointer(101, 57, 0).await.unwrap();
    pointer_at(&c, "juniper--k3x9", [101, 57], "the person drives juniper's desktop").await;
    assert_ne!(desk(&c, "fred--k3x9")["pointer"], json!([101, 57]), "and not fred's");

    // each agent's computer_use, as the lease has it
    let look = |chat: &str, agent: &str| {
        let said = fake.say(chat, &person("paul"), json!({ "text": "look at your screen" }));
        fragment_bridge::records::turn_id(agent, chat, "chat", said["seq"].as_u64().unwrap())
    };
    let reply = |w: &support::fake::World, chat: &str, turn: &str| w.bodies(chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn).and_then(|r| r["text"].as_str().map(str::to_string));
    let jturn = look(&jchat, "juniper--k3x9");
    within(&fake, &jchat, &c, 240_000, "juniper's look while a person holds its screen", |w| reply(w, &jchat, &jturn).is_some()).await;
    let jsaid = fake.with(|w| reply(w, &jchat, &jturn)).unwrap_or_default();
    eprintln!("two desktops: juniper, held: {}", jsaid.chars().take(400).collect::<String>());
    assert!(jsaid.contains("human_has_control"), "juniper's computer_use refuses while a person holds its screen: {jsaid}");
    let refused = tool_said(&fake, &jchat, &c, "inspect browser: document.title").await;
    assert!(refused.to_lowercase().contains("human has taken over"), "browser_exec keeps the desktop's lease fence: {refused}");
    let fturn = look(&fchat, "fred--k3x9");
    within(&fake, &fchat, &c, 240_000, "fred's look", |w| reply(w, &fchat, &fturn).is_some()).await;
    let fsaid = fake.with(|w| reply(w, &fchat, &fturn)).unwrap_or_default();
    eprintln!("two desktops: fred, meanwhile: {}", fsaid.chars().take(400).collect::<String>());
    assert!(!fsaid.contains("human_has_control") && !fsaid.contains("no computer_use"), "fred's computer_use works on its own desktop: {fsaid}");
    let fred_looked = model.calls.lock().unwrap().iter().any(|m| m.agent.as_deref() == Some("fred--k3x9") && m.body["messages"].to_string().contains("\"image_url\""));
    assert!(fred_looked, "fred's capture went to the vision model, as fred");

    // Give back: juniper's lease again, and its computer_use works
    driving.say("give").await.unwrap();
    assert_eq!(driving.next().await.unwrap()["holder"], json!(null));
    let jl = hermes_lease(&c, "juniper--k3x9");
    assert!(jl["holder"] == "agent" && jl["refused"].is_null() && jl["epoch"].as_u64() >= Some(2), "given back: {jl}");
    let jturn = look(&jchat, "juniper--k3x9");
    within(&fake, &jchat, &c, 240_000, "juniper's look, given back", |w| reply(w, &jchat, &jturn).is_some()).await;
    let jsaid = fake.with(|w| reply(w, &jchat, &jturn)).unwrap_or_default();
    assert!(!jsaid.contains("human_has_control"), "given back, juniper's computer_use works: {jsaid}");
    let unheld = tool_said(&fake, &jchat, &c, "browse: https://example.com").await;
    assert_eq!(desktop_browser(&c, "juniper--k3x9")["pid"], jb["pid"], "browser_exec attaches after Give back: {unheld}");

    // idle: juniper's desktop, unwatched and unused, stops; fred's, watched, does not
    let marker = "/data/work/juniper--k3x9/browser-profile/fragment-marker";
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", &format!("echo kept > {marker}")]));
    drop((jc, driving, jv, driver));
    let t = Instant::now();
    // bounded: the 30 s bound, a look every 7.5 s, and Hermes' own stop
    while desktop_up(&c, "juniper--k3x9") && t.elapsed() < Duration::from_secs(120) {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let _ = fv.frame().await;
    }
    eprintln!("two desktops: juniper's stopped {} ms after its last viewer left", t.elapsed().as_millis());
    assert!(!desktop_up(&c, "juniper--k3x9"), "an unwatched, unused desktop stops: {}", c.logs().lines().filter(|l| l.contains("screen.")).collect::<Vec<_>>().join("\n"));
    assert!(desktop_browser(&c, "juniper--k3x9").is_null(), "idle stop closes the browser too");
    assert_eq!(desktop_browser(&c, "fred--k3x9")["pid"], fb["pid"], "stopping one agent spares the other's browser");
    assert!(desktop_up(&c, "fred--k3x9"), "one watched does not");
    let stopped = c.logs().lines().filter(|l| l.contains("\"screen.idle_stopped\"") && l.contains("juniper--k3x9")).map(str::to_string).collect::<Vec<_>>();
    assert!(!stopped.is_empty() && stopped.iter().all(|l| l.contains("\"code\":0")), "Hermes' own stop: {stopped:?}");
    assert_eq!(c.exec_out(&["sh", "-c", "pgrep -x Xvnc | wc -l"]).trim(), "1", "its X server gone");
    drop((fc, fv));
    let t = Instant::now();
    while desktop_up(&c, "fred--k3x9") && t.elapsed() < Duration::from_secs(120) {
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert!(!desktop_up(&c, "fred--k3x9"), "fred's too, once no one watches it");

    // and starts again on demand, its browser's profile kept
    let back = Viewer::open(&base, "watcher", "juniper--k3x9", Duration::from_secs(60)).await.unwrap_or_else(|e| panic!("juniper's screen again: {e}\n{}", c.logs()));
    assert_eq!(back.name, "hermes:juniper--k3x9");
    assert_eq!(c.exec_out(&["cat", marker]).trim(), "kept", "its browser's profile, in its work, kept");
    assert_eq!(c.exec_out(&["readlink", "/data/hermes/profiles/juniper--k3x9/bot-desktop/browser-profile"]).trim(), "/data/work/juniper--k3x9/browser-profile");
}

// ---- what Hermes would decide by guessing it runs in a container (its
// `is_container()`: Docker's marker `/.dockerenv`, which Containers has
// not; images/hermes/boot/src/hermes.rs, `RUNTIME_ENV`) ----

/// What one runtime shows of an agent's home.
#[derive(Debug)]
struct Homes {
    /// Whether Hermes takes the runtime for a container.
    container: bool,
    /// The agent's terminal's `HOME`, and where it leads.
    terminal: String,
    terminal_real: String,
    /// Where Hermes' write_file put `~/fragment-home.txt`, as it said, and
    /// where that leads.
    written: String,
    written_real: String,
    /// The modes of Hermes' home and its directories (`<mode> <path>`).
    modes: String,
}

/// The value after `name=` in what a tool said, up to a space or a quote.
fn said(text: &str, name: &str) -> String {
    let pat = format!("{name}=");
    text.split_once(&pat).map(|(_, rest)| rest.chars().take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\\' | ',')).collect()).unwrap_or_default()
}

/// The Hermes image on `runtime`: juniper's terminal says its `HOME`, and
/// its write_file writes under `~`.
async fn homes(runtime: Runtime) -> Homes {
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("home", &["juniper"]);
    let c = Container::run_on(runtime, &hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let guess = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", "import os; os.chdir('/opt/hermes'); from hermes_platform.host.runtime import is_container; print(is_container())"]);
    let ask = |text: &str| {
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap())
    };
    let reply = |turn: &str| fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn)).map(|r| r["text"].as_str().unwrap_or("").to_string());
    let turn = ask("run: echo home=$HOME real=$HERMES_REAL_HOME path=$PATH");
    within(&fake, &chat, &c, 240_000, "the terminal's reply", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] == turn)).await;
    let terminal = reply(&turn).unwrap_or_default();
    eprintln!("home: on {runtime:?} the terminal said {terminal:?}");
    let turn = ask("write: ~/fragment-home.txt");
    within(&fake, &chat, &c, 240_000, "write_file's reply", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] == turn)).await;
    let wrote = reply(&turn).unwrap_or_default();
    // the absolute path it wrote, of those it names
    let written = wrote.match_indices("fragment-home.txt").filter_map(|(at, _)| wrote[..at].rsplit(['"', ' ', '\'']).next()).find(|dir| dir.starts_with('/')).map(|dir| format!("{dir}fragment-home.txt")).unwrap_or_default();
    eprintln!("home: on {runtime:?} write_file said {wrote:?}");
    if !written.is_empty() {
        assert_eq!(c.exec_out(&["cat", &written]), support::model::WRITTEN, "write_file wrote where it said");
    }
    let dirs = ["/data/hermes", "/data/hermes/sessions", "/data/hermes/logs", "/data/hermes/memories", "/data/hermes/cron", "/data/hermes/cache/scratch", "/data/hermes/profiles/juniper--k3x9", "/data/hermes/profiles/juniper--k3x9/sessions", "/data/work/juniper--k3x9/tmp", "/data/work/juniper--k3x9/home"];
    let modes = c.exec_out(&["sh", "-c", &format!("stat -c '%a %n' {} 2>/dev/null", dirs.join(" "))]);
    let real = |p: &str| if p.is_empty() { String::new() } else { c.exec_out(&["realpath", p]).trim().to_string() };
    let terminal = said(&terminal, "home");
    Homes { container: guess.trim() == "True", terminal_real: real(&terminal), terminal, written_real: real(&written), written, modes }
}

/// Goal: an agent's home is the same on Docker and on Containers, though
/// Hermes takes only Docker for a container: its terminal's `HOME` and its
/// file tools' `~` are its profile's own `home` (each agent its own, as
/// Hermes gives a container), a link to its home in its work, and Hermes
/// leaves its home's modes as the image makes them. Pinned by the image
/// (`RUNTIME_ENV`), not guessed.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_agents_home_is_the_same_on_either_runtime() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let (docker, hosted) = tokio::join!(homes(Runtime::Docker), homes(Runtime::Hosted));
    eprintln!("home: Docker {docker:#?}\nhome: Containers' way {hosted:#?}");
    assert!(docker.container && !hosted.container, "Hermes takes Docker for a container and the hosted rung for none (else this proves nothing): {docker:?} {hosted:?}");
    let (profile_home, home) = ("/data/hermes/profiles/juniper--k3x9/home", "/data/work/juniper--k3x9/home");
    for (on, h) in [("Docker", &docker), ("Containers' way", &hosted)] {
        assert_eq!(h.terminal, profile_home, "on {on}, the agent's terminal's HOME is its profile's: {h:#?}");
        assert_eq!(h.terminal_real, home, "on {on}, which is its home in its work: {h:#?}");
        assert!(h.written.ends_with("/fragment-home.txt"), "on {on}, write_file said where it wrote: {h:#?}");
        assert_eq!(h.written_real, format!("{home}/fragment-home.txt"), "on {on}, its file tools' `~` is the same home: {h:#?}");
    }
    assert_eq!(docker.modes, hosted.modes, "Hermes leaves its home's modes alike on both");
}

/// Goal: an agent's terminal's `HOME` is its profile's own `home` where
/// Hermes takes the computer for no container, as on Cloudflare Containers,
/// production's runtime, and in a container alike. Since v0.23 Hermes reads
/// a served profile's home mode from that profile's own terminal policy,
/// which takes nothing from the environment (its `tools/terminal_scope.py`:
/// an omitted key is its default, `auto`), so the image's environment pin
/// (`hermes::RUNTIME_ENV`) reached no agent's turn: there, every agent's
/// commands ran with the gateway's `HOME`, `/data/hermes`, one shared by
/// all (master's CI, 2026-11-17). Method: Hermes' own decision for a turn
/// of the profile's, its scope bound as the gateway binds it, with its
/// container guess forced each way. Forced, because this box's Docker
/// marks every container (the containerd snapshotter names the root
/// mount), so its hosted rung shows only the container's way
/// (`an_agents_home_is_the_same_on_either_runtime` shows both on a runner).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_agents_terminal_home_is_its_own_where_hermes_sees_no_container() {
    let (_fake, _model, _chat, c) = hermes_running().await;
    const SCRIPT: &str = r#"import json
from hermes_platform.host import runtime as host
from agent.runtime_scope import bind_profile_scope
from hermes_constants import get_subprocess_home
profile = '/data/hermes/profiles/juniper--k3x9'
homes = {}
for container in (True, False):
    host._container_detected = container
    with bind_profile_scope(profile, hydrate_secrets=False):
        homes['container' if container else 'none'] = get_subprocess_home({'HERMES_HOME': profile, 'HOME': '/data/hermes'})
print(json.dumps(homes))
"#;
    let homes = hermes_python(&c, &[], SCRIPT);
    eprintln!("terminal home: {homes}");
    for runtime in ["container", "none"] {
        assert_eq!(homes[runtime], "/data/hermes/profiles/juniper--k3x9/home", "where Hermes sees {runtime}, an agent's terminal's HOME is its profile's own home, never the gateway's: {homes}");
    }
}

/// The image's last `held` event: what its last hold copied, and kept hot.
fn held_event(c: &Container) -> Option<serde_json::Value> {
    c.logs().lines().rev().filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok()).find(|v| v["event"] == "held")
}

/// Goal (Paul, 2026-10-07: an agent's `~` is its work): a Chromium the
/// agent runs from its terminal, headless with no profile named, the full
/// one as its desktop runs it, keeps its databases out of Hermes' home, so
/// a hold while it runs keeps none of them hot (`locked` empty), and none
/// is under Hermes' home for a restore's check to find. Before, its profile
/// was under Hermes' home (on Containers `/data/hermes/.config/…`; with the
/// home pinned, the profile's `home/.config/…`), and its
/// `declarative_performance_observer.db` was held locked. Chrome 153 (Hermes
/// v0.21.5's image) kept that temporary profile under `~`, in its work;
/// Chrome 145 (Hermes v0.21.6) keeps it in `TMPDIR`, which Hermes points at
/// its profile's scratch (a link into its work, saved with it), so the
/// image's Chromium gives it the container's `/tmp` (hermes.rs,
/// `CHROMIUM_TMP`).
/// The agent starts it as Hermes' background process (`start:`).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_browser_the_agent_runs_keeps_its_databases_in_its_work() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("browse", &["juniper"]);
    let c = Container::run_on(Runtime::Hosted, &hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "start: DISPLAY=:99 /opt/fragment/bin/chromium --headless=new about:blank" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    within(&fake, &chat, &c, 240_000, "the terminal's reply", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] == turn)).await;
    let dbs = |under: &str| c.exec_out(&["sh", "-c", &format!("find {under} \\( -name '*.db' -o -name History -o -name Cookies \\) -path '*chrom*' 2>/dev/null")]);
    let t = Instant::now();
    while dbs("/data/ /tmp/").trim().is_empty() {
        assert!(t.elapsed() < Duration::from_secs(60), "the agent's Chromium made no databases; the terminal said {:?}", fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn)));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(c.exec(&["pgrep", "-f", "/usr/lib/chromium/chromium"]), "the agent's regular Chromium runs into the hold");
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; the container said:\n{}", c.logs()));
    let held = held_event(&c).unwrap_or_else(|| panic!("no held event; the container said:\n{}", c.logs()));
    eprintln!("browse: held {held}; left out {left_out:?}\nbrowse: its Chromium's databases:\n{}", dbs("/data/ /tmp/"));
    assert!(c.exec(&["pgrep", "-f", "/usr/lib/chromium/chromium"]), "and through it");
    assert_eq!(held["locked"], json!([]), "no database kept hot for being locked: {held}");
    assert_eq!(dbs("/data/hermes/").trim(), "", "none of its databases is under Hermes' home");
    assert!(!dbs("/tmp/").trim().is_empty(), "the regular browser's headless throwaway profile stays in the container's /tmp");
    assert!(dbs("/data/work/juniper--k3x9/home/").trim().is_empty(), "a headless throwaway profile is not saved as the agent's work");
    unhold(&c);
}

// ---- a disk (docs/computers.md, "A disk") ----

/// SIGTERM, as a disk's sleep sends it once drained (cell `stop_disk`),
/// then its exit waited for at most `bound`: how long it took and its
/// code, or `None` while it still runs (`docker wait` would wait for ever
/// on the container `a_disk_computer_that_browsed_exits_at_its_signal`
/// pins).
async fn stopped_within(c: &Container, bound: Duration) -> Option<(Duration, i64)> {
    let t = Instant::now();
    assert!(Command::new(docker()).args(["kill", "--signal", "TERM", &c.id]).output().expect("docker runs").status.success());
    // bounded by `bound`
    while t.elapsed() < bound {
        let out = Command::new(docker()).args(["inspect", "-f", "{{.State.Running}} {{.State.ExitCode}}", &c.id]).output().expect("docker runs");
        if let Some(code) = String::from_utf8_lossy(&out.stdout).trim().strip_prefix("false ") {
            return Some((t.elapsed(), code.parse().unwrap_or(-1)));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

/// Each process `c` still runs, by its host pid: its state and what it
/// waits in.
fn still_running(c: &Container) -> String {
    let out = Command::new(docker()).args(["top", &c.id, "-eo", "pid,stat,wchan:32,args"]).output().expect("docker runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A container that cannot exit for a process stuck writing to its frozen
/// `/data` (what the lane below pins): that file system thawed from inside
/// its mount namespace, so the write fails, the process ends, and the
/// container can go (otherwise not even `docker rm -f` removes it).
fn thaw_data(c: &Container) {
    let out = Command::new(docker()).args(["top", &c.id, "-eo", "pid"]).output().expect("docker runs");
    let Some(pid) = String::from_utf8_lossy(&out.stdout).lines().nth(1).map(|l| l.trim().to_string()) else { return };
    let thawed = Command::new(docker()).args(["run", "--rm", "--privileged", "--pid=host", "--entrypoint", "nsenter", &hermes_tag(), "-t", &pid, "-m", "fsfreeze", "-u", "/data"]).output().expect("docker runs");
    eprintln!("disk: thawed /data of {} by its process {pid}: {}", &c.id[..12], String::from_utf8_lossy(&thawed.stderr).trim());
}

/// Goal (FIN-1175; preview, 2026-12-08: a computer on a disk whose agent
/// had opened a page in its browser never exited at its sleep's signal,
/// and every Restart or sleep then waited out the unsaved bound, 30
/// minutes): a disk's guest whose agent browsed exits promptly at its
/// signal, its disk unmounted (not frozen), its life's head clean, and its
/// next life mounts what it shipped with nothing to replay. Before, Hermes'
/// browser (started in a session of its own, its profile on `/data`)
/// outlived the boot's stop of the gateway: FPAC's unmount found `/data`
/// busy and froze it, the browser's write at s6's SIGTERM then waited
/// uninterruptibly, and the container's init could not exit. Method: the
/// real image and FPAC's daemon, privileged (FUSE, a loop device), on a
/// folder standing in for the platform's route (`support::fpac`); the
/// owner's ask as on preview, the agent's `browser_exec`; held, then
/// signalled, as a disk's sleep does.
#[tokio::test]
#[ignore = "needs Docker (privileged: FUSE, loop devices): cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_disk_computer_that_browsed_exits_at_its_signal() {
    if support::platform() != "linux/amd64" {
        eprintln!("disk: skipped on {}: the image's FPAC has no arm64 build (images/hermes/Dockerfile)", support::platform());
        return;
    }
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("disk", &["juniper"]);
    let remote = support::fpac::Remote::start(&PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fpac-remote")).await;
    let forwarder = support::fpac::Forwarder::start(&docker(), &hermes_tag(), &remote);
    let route = format!("fpac.fragment.internal:{}", forwarder.ip);
    let on_disk = || Container::run_with(Runtime::Hosted, &hermes_tag(), fake.addr.port(), model.addr.port(), &[("FRAGMENT_DISK", "fpac")], &["--privileged", "--add-host", &route]);

    let c = on_disk();
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    assert!(c.exec_out(&["cat", "/proc/mounts"]).lines().any(|l| l.contains(" /data ext4 ")), "/data is its disk: {}", c.exec_out(&["cat", "/run/fpac/log"]));
    let browsed = tool_said(&fake, &chat, &c, "browse: https://example.com").await;
    assert!(desktop_browser(&c, "juniper--k3x9").is_object(), "its browser runs: {browsed}");
    // the last write before its stop, which its next life reads back exactly
    let written = format!("written {} ms before its stop", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
    assert!(c.exec(&["sh", "-c", &format!("printf %s '{written}' > /data/hermes/last-write")]));
    assert!(hold(&c).is_some(), "held, as its sleep holds it first; the container said:\n{}", c.logs());
    let Some((took, code)) = stopped_within(&c, Duration::from_secs(60)).await else {
        let stuck = still_running(&c);
        thaw_data(&c);
        panic!("no exit within 60 s of its signal; still running:\n{stuck}\nthe container said:\n{}", c.logs());
    };
    let flushed = events_since(&c.logs(), 0).into_iter().find(|e| e["event"] == "boot.disk_flushed").unwrap_or_else(|| panic!("no disk_flushed; the container said:\n{}", c.logs()));
    eprintln!("disk: exited {code} {:.1} s after its signal; {flushed}", took.as_secs_f64());
    assert_eq!(code, 0, "{}", c.logs());
    assert!(took < Duration::from_secs(30), "promptly: {took:?}");
    assert_eq!((&flushed["flushed"], &flushed["unmounted"], &flushed["left"]), (&json!(true), &json!(true), &json!([])), "unmounted, nothing left: {flushed}");
    assert!(flushed["termed"].as_u64().is_some_and(|n| n > 0), "its browser, among others, ended before its daemon's signal: {flushed}");
    let head = remote.head().expect("its life posted a head");
    assert!(head.starts_with("1 ") && head.ends_with(" clean"), "its life's head, clean: {head}");
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.notices_open == 0).await;

    // its next life mounts what that one shipped, nothing to replay
    remote.life(2);
    let c = on_disk();
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat again", |w| w.follows() >= 2).await;
    let opened = c.exec_out(&["sh", "-c", "grep '\"fpac\":\"opened\"' /run/fpac/log"]);
    let opened: serde_json::Value = serde_json::from_str(opened.trim()).unwrap_or_else(|e| panic!("its daemon's open: {e}: {opened:?}"));
    assert_eq!((&opened["new"], &opened["replayed"]), (&json!(false), &json!(0)), "the disk as its last life left it, clean: {opened}");
    assert_eq!(c.exec_out(&["cat", "/data/hermes/last-write"]), written, "its last write before its stop, shipped");
    assert!(c.exec(&["test", "-d", "/data/hermes/profiles/juniper--k3x9/bot-desktop/browser-profile/Default"]), "its browser's profile came back on its disk");
}

/// A move's run (`move_on_its_disk`): each step's line, how long it took,
/// and the room its container's disk had before it and at its least.
struct MoveRun {
    free: u64,
    copy: serde_json::Value,
    copy_ms: u128,
    copy_least: u64,
    check: serde_json::Value,
    check_ms: u128,
    check_least: u64,
    /// Its copy's daemon's word at its open (its unshipped budget).
    opened: serde_json::Value,
}

/// A container of the Hermes image that runs nothing of its own, its
/// disk's route carried by `forwarder`: privileged, as FPAC needs (FUSE, a
/// loop device), so it can also mount a disk of its own (`move_on_its_disk`).
fn mover(forwarder: &support::fpac::Forwarder) -> Container {
    let route = format!("fpac.fragment.internal:{}", forwarder.ip);
    let out = Command::new(docker()).args(["run", "-d", "--platform", support::platform(), "--privileged", "--add-host", &route, "--entrypoint", "sleep", &hermes_tag(), "infinity"]).output().expect("docker runs");
    assert!(out.status.success(), "docker run: {}", String::from_utf8_lossy(&out.stderr));
    Container { id: String::from_utf8_lossy(&out.stdout).trim().to_string() }
}

/// A move as the platform runs it at a sleep (docs/computers.md, "A move
/// onto a disk"): `computer-move copy`, then, once it copied, `check` as
/// the life after it, each as root, `remote` its disk's route. The
/// container's disk is an ext4 of `disk` bytes, a loop device under
/// `/data`, the move's caches (`/var/lib/fpac-move`) and its state
/// (`/run/fpac-move`), holding a `/data` of `data` bytes that do not
/// compress and, with `free`, a file beside it that leaves that much free
/// (what its image takes): a restored `/data` on a computer's 20 GB disk,
/// made smaller. Its disk's room is read every 200 ms as each step runs.
fn move_on_its_disk(c: &Container, remote: &support::fpac::Remote, disk: u64, data: u64, free: Option<u64>) -> MoveRun {
    let made = format!(
        "set -e; truncate -s {disk} /c.img; mkfs.ext4 -q -F -m 0 /c.img; mkdir -p /c; mount -o loop /c.img /c; \
         mkdir -p /c/data /c/caches /c/run /data /var/lib/fpac-move /run/fpac-move /run/computer; \
         mount --bind /c/data /data; mount --bind /c/caches /var/lib/fpac-move; mount --bind /c/run /run/fpac-move; : > /run/computer/held; \
         mkdir -p /data/hermes /data/work/agent/repo /data/work/big; printf 'model: x\\n' > /data/hermes/config.yaml; \
         for n in $(seq 1 200); do printf 'file %s\\n' $n > /data/work/agent/repo/f$n.txt; done; \
         left={data}; i=0; while [ $left -gt 0 ]; do n=$left; [ $n -gt 268435456 ] && n=268435456; head -c $n /dev/urandom > /data/work/big/$i; left=$((left - n)); i=$((i + 1)); done; sync"
    );
    let (code, said) = c.exec_code(&["sh", "-c", &made]);
    assert_eq!(code, 0, "its disk and its /data: {said}");
    let avail = || c.exec_out(&["sh", "-c", "df -B1 --output=avail /c | tail -1"]).trim().parse::<u64>().expect("df's room");
    if let Some(free) = free {
        let crowd = avail().checked_sub(free).unwrap_or_else(|| panic!("a disk of {disk} bytes holds {data} with {free} free"));
        assert!(c.exec(&["fallocate", "-l", &crowd.to_string(), "/c/image"]), "the image's share");
    }
    let free = avail();
    assert!(c.exec(&["sh", "-c", "(while :; do df -B1 --output=avail /c | tail -1 >> /run/move-free; sleep 0.2; done) > /dev/null 2>&1 &"]), "its room read as it runs");
    let step = |name: &str| {
        assert!(c.exec(&["sh", "-c", ": > /run/move-free"]));
        let t0 = Instant::now();
        let out = c.exec_out(&["/usr/local/bin/computer-move", name, "--ms", "3600000"]);
        let took = t0.elapsed().as_millis();
        let line = out.lines().rev().find(|l| l.starts_with('{')).unwrap_or_default();
        let said: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("its {name}'s line: {e}: {out}"));
        let least = c.exec_out(&["cat", "/run/move-free"]).lines().filter_map(|l| l.trim().parse::<u64>().ok()).min().unwrap_or(free);
        (said, took, least)
    };
    let (copy, copy_ms, copy_least) = step("copy");
    let opened = c.exec_out(&["sh", "-c", "grep '\"fpac\":\"opened\"' /run/fpac-move/copy-log || true"]);
    let opened = serde_json::from_str(opened.trim()).unwrap_or(serde_json::Value::Null);
    let (check, check_ms, check_least) = if copy["move"] == "copied" {
        remote.life(2);
        step("check")
    } else {
        (serde_json::Value::Null, 0, free)
    };
    MoveRun { free, copy, copy_ms, copy_least, check, check_ms, check_least, opened }
}

/// Goal (FIN-1204; the audit of FIN-1203, 2026-12-09): a computer whose
/// restored `/data` was past about 10 GB moves onto a disk. Its move's
/// copy mounted the new disk with FPAC's own unshipped budget (4 GiB), so
/// it asked its container's disk for 6.75 GiB free, which such a computer
/// never had: it waited at every sleep, no try spent, and restored its
/// whole save at every wake for good. With one cut's budget
/// (`--unshipped-max`, FPAC v0.1.4) it asks 3 GiB, its writes waiting for
/// shipping past it. Method: the real image, FPAC and `computer-move`,
/// privileged (FUSE, a loop device), on a container's disk made smaller
/// with the room a 12.9 GB `/data` leaves under Hermes' image (4.5 GiB of
/// 17.4 GB), its route the folder standing in for the bucket. Valid: it
/// copies, its daemon's budget one cut, and its check reads every file
/// back. `FRAGMENT_MOVE_BENCH=1,10,15` (GB of `/data`) measures instead,
/// on a disk with room for either budget and the bucket's link at 50 MB/s
/// out and 64 MB/s in, as a container's is: each move's time, and the
/// most room it took.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker (privileged: FUSE, loop devices): cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_data_past_ten_gb_moves_onto_a_disk() {
    if support::platform() != "linux/amd64" {
        eprintln!("move: skipped on {}: the image's FPAC has no arm64 build (images/hermes/Dockerfile)", support::platform());
        return;
    }
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let gib = 1u64 << 30;
    let bench: Vec<u64> = std::env::var("FRAGMENT_MOVE_BENCH").unwrap_or_default().split(',').filter_map(|g| g.trim().parse::<u64>().ok()).map(|g| g * 1_000_000_000).collect();
    // (its disk, its /data, the room left beside them)
    let runs: Vec<(u64, u64, Option<u64>)> = match bench.is_empty() {
        true => vec![(7 * gib, gib, Some(9 * gib / 2))],
        false => bench.iter().map(|data| (data + 12 * gib, *data, None)).collect(),
    };
    for (disk, data, room) in runs {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fpac-move-remote");
        let remote = support::fpac::Remote::start(&root).await;
        if room.is_none() {
            remote.pace(50_000_000, 64_000_000);
        }
        let forwarder = support::fpac::Forwarder::start(&docker(), &hermes_tag(), &remote);
        let c = mover(&forwarder);
        let m = move_on_its_disk(&c, &remote, disk, data, room);
        let line = json!({
            "data": data, "free": m.free, "unshippedMax": m.opened["unshipped_max_bytes"],
            "copy": { "said": m.copy["move"], "ms": m.copy_ms, "copyMs": m.copy["copyMs"], "flushMs": m.copy["flushMs"], "took": m.free.saturating_sub(m.copy_least), "why": m.copy["why"] },
            "check": { "said": m.check["move"], "ms": m.check_ms, "took": m.free.saturating_sub(m.check_least) },
        });
        eprintln!("move: {line}");
        assert_eq!(m.copy["move"], "copied", "it copies: {line}");
        assert_eq!(m.check["move"], "checked", "its check reads it all back: {line}");
        assert!(m.copy["bytes"].as_u64().is_some_and(|b| b >= data), "every byte of its /data: {}", m.copy);
        if room.is_some() {
            assert_eq!(m.opened["unshipped_max_bytes"], 256u64 << 20, "its daemon's budget, one cut: {}", m.opened);
            assert!(m.copy_least > gib, "it never filled the room it found: {line}");
        }
        drop(c);
        drop(forwarder);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Starts distro Chromium in `c` as the hermes user with Hermes' home,
/// headless, no profile named, by `how` (`chromium`, from `PATH`; or the
/// browser itself, past Debian's launcher), waits for its three databases
/// under `under` and kills it, as a tool's timeout does.
fn headless_killed(c: &Container, how: &str, under: &str) {
    let script = format!(
        "export HOME=/data/hermes; {how} --headless --no-sandbox --disable-dev-shm-usage --remote-debugging-port=0 about:blank >/dev/null 2>&1 & pid=$!; i=0; until [ \"$(find {under} -name '*.db' 2>/dev/null | wc -l)\" -ge 3 ] || [ $i -ge 300 ]; do sleep 0.1; i=$((i+1)); done; kill -KILL $pid; sleep 1; find {under} -name '*.db' | wc -l"
    );
    let made = c.exec_out(&["/command/s6-setuidgid", "hermes", "sh", "-c", &script]);
    assert!(made.trim().parse::<u32>().is_ok_and(|n| n >= 3), "{how} made its three databases under {under}: {made:?}");
}

/// Goal (a teammate's computer, 2026-12-08: from 04:50 every hold failed,
/// "more than 128 databases", each save then unheld, its agents stalled
/// 20 s at each): throwaway browser profiles never fail a hold, never ride
/// in a save, and never outlive a start. Distro Chromium started headless
/// with no profile named keeps one (`scoped_dir*`, three SQLite databases)
/// in its caller's `~/.config/chromium-headless`, removed only on a clean
/// exit; Hermes' launcher keeps its own of each life. That computer's
/// holds found 33 and 9 of them, 104 of the 128 databases a hold copies at
/// most. Method: /data as that computer had it, leaked profiles made by
/// the browser itself and copied past the bound; the hold answers (an
/// image before this failed here, as that computer did), copying none of
/// them, and the save leaves them out; `chromium` from `PATH`, killed,
/// leaves nothing more in Hermes' home (the image's hook); a wake from a
/// save that still has them (an older image's) passes its check and its
/// start removes them.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn throwaway_browser_profiles_never_fail_a_hold() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("throwaway", &["juniper"]);
    let c = Container::run_on(Runtime::Hosted, &hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let leaked = "/data/hermes/.config/chromium-headless /data/hermes/.cache/chromium-headless /data/hermes/profiles/juniper--k3x9/cache/browser/chromium";
    let profiles = |c: &Container| c.exec_out(&["sh", "-c", &format!("find {leaked} -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort")]);

    // as an image before this left them: the browser itself, past the
    // launcher, killed; copies of it past the hold's bound, and one in
    // Hermes' own throwaway profiles
    headless_killed(&c, "/usr/lib/chromium/chromium", "/data/hermes/.config/chromium-headless");
    let copies = "cd /data/hermes/.config/chromium-headless && src=$(ls -d scoped_dir* | head -1) && for i in $(seq 0 44); do cp -a \"$src\" scoped_dirleak$i; done && mkdir -p -m 700 /data/hermes/profiles/juniper--k3x9/cache/browser/chromium && cp -a \"$src\" /data/hermes/profiles/juniper--k3x9/cache/browser/chromium/0a1b2c3d4e5f6a7b-41-90210-n0123456789ab";
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", copies]), "the leaked profiles copied");
    let before: Vec<String> = profiles(&c).lines().map(str::to_string).collect();
    let dbs = c.exec_out(&["sh", "-c", &format!("find {leaked} -name '*.db' | wc -l")]).trim().parse::<usize>().unwrap();
    assert!(dbs > 128, "past the hold's bound with them: {dbs} databases in {} profiles", before.len());

    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold: {:?}; {}", c.exec_out(&["cat", "/run/computer/unheld"]), told(&fake, &chat, &c)));
    let held = held_event(&c).unwrap_or_else(|| panic!("no held event; the container said:\n{}", c.logs()));
    let manifest: serde_json::Value = serde_json::from_str(&c.exec_out(&["cat", "/data/held-copies/manifest.json"])).expect("the hold's manifest");
    let copied: Vec<&str> = manifest["copies"].as_array().unwrap().iter().filter_map(|c| c["path"].as_str()).collect();
    eprintln!("throwaway: {} profiles, {dbs} databases in them; held {held}", before.len());
    assert!(!copied.is_empty() && copied.iter().all(|p| !p.contains("chromium-headless") && !p.contains("/cache/browser/chromium/")), "none of them copied: {copied:?}");
    for pattern in ["/hermes/.config/chromium-headless/scoped_dir*/", "/hermes/.cache/chromium-headless/scoped_dir*/", "/hermes/profiles/*/cache/browser/chromium/*/"] {
        assert!(left_out.iter().any(|l| l == pattern), "the save leaves out {pattern}: {left_out:?}");
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("throwaway");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let held_save = dir.join("held.tar");
    // tar's --exclude never matches a pattern ending in `/` (gitignore's
    // "a directory"): these name directories alone, so without it
    let whole: Vec<String> = left_out.iter().map(|l| l.trim_end_matches('/').to_string()).collect();
    save_data(&c, &whole, &held_save);
    let listed = Command::new("tar").arg("-tf").arg(&held_save).output().expect("tar runs");
    let listed = String::from_utf8_lossy(&listed.stdout);
    // Hermes' databases ride as the hold's copies, the live files left out
    assert!(listed.lines().any(|l| l == "./held-copies/manifest.json") && !listed.lines().any(|l| l.contains("chromium-headless/scoped_dir") || l.contains("cache/browser/chromium/0a1b")), "the save has the hold's copies and none of them");
    // the save as an image before this took it: them in it, hot
    let older: Vec<String> = left_out.iter().filter(|l| !l.contains("chromium-headless") && !l.contains("cache/browser/chromium")).cloned().collect();
    let save = dir.join("older.tar");
    save_data(&c, &older, &save);
    unhold(&c);

    // `chromium` as an agent's script names it, killed: its profile in /tmp
    headless_killed(&c, "chromium", "/tmp/fragment-chromium-*/");
    assert_eq!(profiles(&c).lines().map(str::to_string).collect::<Vec<_>>(), before, "nothing more in Hermes' home");
    let tmp = c.exec_out(&["sh", "-c", "find /tmp/fragment-chromium-*/config/chromium-headless -maxdepth 1 -name 'scoped_dir*' | wc -l"]);
    assert_eq!(tmp.trim(), "1", "its throwaway profile went to /tmp");
    assert!(Command::new(docker()).args(["kill", "--signal", "KILL", &c.id]).output().expect("docker runs").status.success());
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;

    // the next life, woken from that save: its check passes, its start
    // removes them before anything runs, and Hermes follows its chat
    let c = Container::run_on(Runtime::Hosted, &hermes_tag(), fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    assert_eq!(profiles(&c).lines().map(str::to_string).collect::<Vec<_>>(), before, "the save carries them");
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {said}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat again", |w| w.follows() >= 2).await;
    assert_eq!(profiles(&c).trim(), "", "the start removed them");
    let removed: Vec<serde_json::Value> = events_since(&c.logs(), 0).into_iter().filter(|e| e["event"].as_str().is_some_and(|n| n.starts_with("boot.throwaway"))).collect();
    assert_eq!(removed.len(), 1, "{removed:?}");
    assert_eq!((removed[0]["event"].as_str(), removed[0]["profiles"].as_u64()), (Some("boot.throwaway_removed"), Some(before.len() as u64)), "{removed:?}");
    eprintln!("throwaway: the start removed {} profiles in {} ms", before.len(), removed[0]["ms"]);
    assert!(hold(&c).is_some(), "and the next hold answers");
    unhold(&c);
}

/// Says `text` and waits until `done` holds of its turn, which asks its
/// owner nothing: the turn.
async fn asked(fake: &Fake, chat: &str, c: &Container, text: &str, done: impl Fn(&support::fake::World, &str) -> bool) -> String {
    let said = fake.say(chat, &person("paul"), json!({ "text": text }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", chat, "chat", said["seq"].as_u64().unwrap());
    let t = Instant::now();
    // bounded: four minutes
    loop {
        if fake.with(|w| done(w, &turn)) {
            return turn;
        }
        assert!(fake.with(|w| !w.bodies(chat, "work", "turn.prompt").iter().any(|p| p["turn"] == turn)), "{text:?} asks its owner nothing; {}", told(fake, chat, c));
        assert!(t.elapsed() < Duration::from_secs(240), "{text:?} not done in 240 s; {}", told(fake, chat, c));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// What the tool of `text`'s turn said, as the scripted model quotes it
/// (`scripted: the tool said: …`).
async fn tool_said(fake: &Fake, chat: &str, c: &Container, text: &str) -> String {
    let reply = |w: &support::fake::World, turn: &str| w.bodies(chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn);
    let turn = asked(fake, chat, c, text, |w, turn| reply(w, turn).is_some()).await;
    fake.with(|w| reply(w, &turn)).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default()
}

/// Goal (the seam: docs/computers.md, "Data and the restore gate"): a temp file an
/// agent's tools make is its work (`/data/work/<profile>/tmp`), saved with
/// it, never Hermes' home. Hermes points every child's `TMPDIR` at its
/// home's `cache/scratch` (`hermes_constants.apply_scratch_tmp_env`), for an
/// agent's the profile's, which until 2026-10-07 was a directory under
/// Hermes' home (`/data/hermes/profiles/juniper--k3x9/cache/scratch`); the
/// image makes it a link into the work (`hermes::tmp_dir`). Each way a tool
/// runs is given its environment its own way, so each is asked: its
/// terminal (`mktemp`), a background process it starts (`mktemp`, its path
/// written to a file), and execute_code (Python's `tempfile`), whose
/// scripts Hermes gives the gateway's own temp directory instead
/// (docs/technical-debt-ledger.md, "An agent's execute_code makes its temp
/// files in Hermes' home"): pinned here, so the day Hermes fixes it this
/// fails and the entry goes. Then Hermes' own use of the scratch: a file
/// made there and named in the reply's `MEDIA:` tag, as Hermes' prompts
/// suggest, is still sent, read through the link.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_tools_temp_files_are_its_work() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("temp", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let (work, real) = ("/data/work/juniper--k3x9/tmp", |p: &str| c.exec_out(&["realpath", "-e", p]).trim().to_string());
    let terminal = tool_said(&fake, &chat, &c, "run: echo tmpdir=$TMPDIR made=$(mktemp)").await;
    let started = "/data/work/juniper--k3x9/started-temp.txt";
    let background = tool_said(&fake, &chat, &c, &format!("start: echo made=$(mktemp) > {started}")).await;
    let t = Instant::now();
    // bounded: a minute
    while !c.exec(&["test", "-s", started]) {
        assert!(t.elapsed() < Duration::from_secs(60), "the background process wrote nothing; the terminal said {background:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let background = c.exec_out(&["cat", started]);
    let code = tool_said(&fake, &chat, &c, "code: import tempfile; print('made=' + tempfile.mkstemp()[1])").await;
    let made: Vec<(&str, String, String)> = [("its terminal", &terminal), ("a background process", &background), ("execute_code", &code)].into_iter().map(|(tool, text)| (tool, said(text, "made"), text.clone())).collect();
    for (tool, path, _) in &made {
        eprintln!("temp: {tool} made {path:?}, in {:?}", real(path));
    }
    eprintln!("temp: the gateway's own scratch holds {:?}", c.exec_out(&["ls", "-A", "/data/hermes/cache/scratch"]));
    let tmpdir = said(&terminal, "tmpdir");
    assert_eq!(real(&tmpdir), work, "its terminal's TMPDIR ({tmpdir:?}) is its work's: {terminal}");
    for (tool, path, text) in &made {
        assert!(path.starts_with('/'), "{tool} said where it made its temp file: {text:?}");
        let in_fact = real(path);
        if *tool == "execute_code" {
            assert!(
                in_fact.starts_with("/data/hermes/cache/scratch/"),
                "execute_code's temp file is no longer the gateway's own but {in_fact:?}: Hermes now keeps its scratch marker for execute_code's scripts, so drop the ledger's entry (\"An agent's execute_code makes its temp files in Hermes' home\") and hold it to its work with the rest"
            );
        } else {
            assert!(in_fact.starts_with(&format!("{work}/")), "{tool}'s temp file {path:?} is in its work, not {in_fact:?}");
        }
    }
    let attached = |w: &support::fake::World, turn: &str| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn && r.get("attachments").is_some());
    let turn = asked(&fake, &chat, &c, "send: f=$(mktemp --suffix=.txt) && echo temp-sent > $f && echo made=$f", |w, turn| attached(w, turn).is_some()).await;
    fake.with(|w| {
        let reply = attached(w, &turn).unwrap();
        let sha = reply["attachments"][0]["sha256"].as_str().unwrap_or("");
        let sent = w.fragments[&chat].blobs.get(sha).map(|(_, b)| b.clone());
        assert_eq!(sent.as_deref(), Some(&b"temp-sent\n"[..]), "the temp file Hermes sent is the one in its work: {reply}");
    });
}

/// Goal (Paul on preview, 2026-10-16: asked its version, an agent read
/// "0.0.0" from Hermes' package metadata, and found `hermes` only by its
/// full path): an agent runs Hermes' own CLI by name, each way its tools
/// run a command. Its terminal and a background process it starts run in
/// a login shell (`bash -l`, `bash -lic`), where Debian's `/etc/profile`
/// sets PATH anew, without the image's `/opt/hermes/bin`; the image puts
/// `hermes` in `/usr/local/bin` (images/hermes/Dockerfile). Pinned that
/// it is the image's that the terminal finds, so the day Hermes' login
/// shell keeps the image's PATH this fails and that file goes. Invalid
/// (Paul, 2026-10-20: an agent asked to check something hourly had no
/// scheduler that lasted): `hermes cron` in its terminal is refused (exit
/// 2), saying to add a schedule (`fragment schedule add`) instead.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_agent_runs_hermes_by_name() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("by-name", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    // what Hermes says it is, by its full path: `Hermes Agent v0.21.7`
    let full = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/bin/hermes", "--version"]);
    let version = full.lines().next().and_then(|l| l.split(" (").next()).unwrap_or("").to_string();
    assert!(version.starts_with("Hermes Agent v"), "Hermes says its version by its full path: {full:?}");
    let terminal = tool_said(&fake, &chat, &c, "run: echo found=$(command -v hermes) && hermes --version").await;
    let started = "/data/work/juniper--k3x9/started-hermes.txt";
    let background = tool_said(&fake, &chat, &c, &format!("start: hermes --version > {started} 2>&1")).await;
    let t = Instant::now();
    // bounded: a minute
    while !c.exec(&["test", "-s", started]) {
        assert!(t.elapsed() < Duration::from_secs(60), "the background process wrote nothing; the terminal said {background:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let background = c.exec_out(&["cat", started]);
    let code = tool_said(&fake, &chat, &c, "code: import subprocess; print(subprocess.run(['hermes', '--version'], capture_output=True, text=True).stdout)").await;
    let ran = [("its terminal", &terminal), ("a background process", &background), ("execute_code", &code)];
    for (tool, text) in ran {
        eprintln!("by name: {tool} said {text:?}");
    }
    for (tool, text) in ran {
        assert!(text.contains(&version), "{tool} runs `hermes` by name, as {version:?}: {text:?}");
    }
    let found = said(&terminal, "found");
    assert_eq!(found, "/usr/local/bin/hermes", "its terminal found Hermes' CLI at {found:?}: at /opt/hermes/bin/hermes, Hermes' login shell keeps the image's PATH now, and /usr/local/bin/hermes (images/hermes/Dockerfile) can go");
    // Hermes' own scheduler is off (decision 38): in its terminal, `hermes
    // cron` is refused, pointing at the platform's routines; `--version`
    // passed through above
    let cron = tool_said(&fake, &chat, &c, "run: hermes cron list 2>&1; echo cron-exit=$?").await;
    eprintln!("by name: hermes cron said {cron:?}");
    assert_eq!(said(&cron, "cron-exit"), "2", "the image's hermes refuses `hermes cron`: {cron:?}");
    assert!(cron.contains("fragment schedule add --routine"), "and says to add a schedule instead: {cron:?}");
}

/// Goal (FIN-980): tunnels are not allowed on a computer, and the image
/// ships none. Run by name in an agent's terminal, as an agent following a
/// skill would, `cloudflared tunnel --url …` and `ngrok http …` start
/// nothing: each is the image's stand-in (images/hermes/no-tunnel), which
/// exits 1 saying tunnels and port forwarding are not allowed, why, and to
/// publish with `fragment deploy` instead.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_tunnel_by_name_says_to_deploy_instead() {
    let (fake, _model, chat, c) = hermes_running().await;
    for (name, run) in [("cloudflared", "cloudflared tunnel --url http://localhost:8080"), ("ngrok", "ngrok http 8080")] {
        let out = tool_said(&fake, &chat, &c, &format!("run: echo found=$(command -v {name}); {run} 2>&1; echo tunnel-exit=$?")).await;
        eprintln!("tunnels: {run} said {out:?}");
        assert_eq!(said(&out, "found"), format!("/usr/local/bin/{name}"), "the image's stand-in, by name: {out:?}");
        assert_eq!(said(&out, "tunnel-exit"), "1", "{run} starts nothing: {out:?}");
        for says in [&format!("{name} is not available on this computer"), "tunnels and port forwarding are not allowed here", "your owner's accounts and credit", "fragment deploy"] {
            assert!(out.contains(says), "{run} says {says:?}: {out:?}");
        }
    }
}

/// Goal (Paul on p5, 2026-10-09: "'other' type your answer for questions
/// doesn't work very well"): real Hermes' clarify with choices is a card
/// showing its question, its "Other" answered in words; answered so on the
/// card, the words reach the clarify as its answer (the bridge sends them
/// right after the answer, and Hermes waits on words as it takes it), and
/// the turn's one reply quotes them: nothing asks "Type your answer:".
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn other_answered_in_words_on_its_card() {
    let (fake, _model, chat, c) = hermes_running().await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "clarify: Which color? | red | blue" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let card = |w: &support::fake::World| w.bodies(&chat, "work", "turn.prompt").into_iter().find(|p| p["turn"] == turn);
    within(&fake, &chat, &c, 120_000, "the clarify's card", |w| card(w).is_some()).await;
    let p = fake.with(|w| card(w).unwrap());
    let words: Vec<(String, bool)> = p["options"].as_array().unwrap().iter().map(|o| (o["id"].as_str().unwrap_or("").to_string(), o["words"] == true)).collect();
    // its question without the glyph (v0.21.6 adds a line on "skip")
    assert!(p["text"].as_str().is_some_and(|t| t.starts_with("Which color?")), "{p}");
    assert_eq!(words, vec![("c0".to_string(), false), ("c1".to_string(), false), ("other".to_string(), true)], "{p}");
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other", "text": "purple" }));
    within(&fake, &chat, &c, 120_000, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    fake.with(|w| {
        let replies: Vec<String> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(replies.len() == 1 && replies[0].contains("purple"), "its one reply quotes the words, nothing asks for them: {replies:?}");
        let closed = w.bodies(&chat, "work", "turn.prompt.closed").into_iter().find(|x| x["turn"] == turn).unwrap();
        assert_eq!((&closed["option"], &closed["text"]), (&json!("other"), &json!("purple")), "{closed}");
        let end = w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == turn).unwrap();
        assert_eq!(end["outcome"], "idle", "{end}");
    });
}

/// Goal (the review of #1936, 2026-12-21: a voice message sent as the
/// reply to an open card of choices closed it with `voice.ogg`, and Hermes
/// never got the recording): real Hermes' clarify card answered by a voice
/// memo alone is answered with what the memo says, transcribed once
/// through the route, its card saying a voice message answered it, and the
/// answer starts no turn of its own. Method: the card, then a memo (a WAV
/// that says its words, as the scripted model reads them) said as a
/// message in the chat; the route's transcriptions, and the turn's reply,
/// which quotes the clarify's answer.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_card_answered_by_a_voice_memo_is_answered_with_its_words() {
    use sha2::Digest;
    let (fake, model, chat, c) = hermes_running().await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "clarify: Which color? | red | blue" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let card = |w: &support::fake::World| w.bodies(&chat, "work", "turn.prompt").into_iter().find(|p| p["turn"] == turn);
    within(&fake, &chat, &c, 120_000, "the clarify's card", |w| card(w).is_some()).await;
    let words = "purple like a plum";
    let audio = support::model::memo(words);
    let sha = fragment_bridge::records::hex(&sha2::Sha256::digest(&audio));
    fake.with(|w| w.fragments.get_mut(&chat).expect("the chat").blobs.insert(sha.clone(), ("audio/wav".into(), bytes::Bytes::from(audio.clone()))));
    let heard_before = model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/audio/transcriptions")).count();
    fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": audio.len(), "type": "audio/wav", "name": "voice.wav" }] }));
    within(&fake, &chat, &c, 120_000, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    let heard = model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/audio/transcriptions")).count() - heard_before;
    fake.with(|w| {
        let replies: Vec<String> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(replies.last().is_some_and(|r| r.contains(words) && !r.contains("voice.wav")), "the memo's words answered the clarify, not its file: {replies:?}");
        let closed = w.bodies(&chat, "work", "turn.prompt.closed").into_iter().find(|x| x["turn"] == turn).unwrap();
        assert_eq!((&closed["option"], &closed["text"]), (&json!("other"), &json!("Voice message")), "{closed}");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 2, "the answer started no turn of its own (hello, then this one)");
    });
    assert_eq!(heard, 1, "the memo transcribed once, through the route");
}

/// Goal (the owner's commands, docs/chat-records.md; Hermes v0.21.6's
/// manifest, relay/menu.rs): real Hermes takes a `{kind: "command"}` the
/// bridge says as it is, as its own command, never as words for its model:
/// `/usage` is answered with the session's usage, no model call; `/steer`
/// lands in the running turn (its words in the model's next request,
/// after the tool), and Hermes' word on it is a message of its own; a
/// message quoting the agent's reply reaches the model as Hermes' quoted
/// reply (`[Replying to your previous message: "…"]`); `/new` starts a new
/// session for the chat, so the next message's request holds none of the
/// chat before; `/model … --global` is refused, its end saying why, and
/// Hermes never hears it.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn commands_and_quotes_reach_hermes() {
    let (fake, model, chat, c) = hermes_running().await;
    let calls = || model.calls.lock().unwrap().clone();
    let turn = |said: &serde_json::Value| fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let reply =|t: &str| fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["turn"] == t)).map(|r| r["text"].as_str().unwrap_or("").to_string());
    let command = |name: &str, args: &str| fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": name, "args": args }));

    // /usage: Hermes' own answer, no model call
    let before = calls().len();
    let usage = turn(&command("usage", ""));
    within(&fake, &chat, &c, 120_000, "/usage's end", ended_turn(&chat, &usage)).await;
    let said = reply(&usage).unwrap_or_default();
    eprintln!("commands: /usage said {said:?}");
    assert!(said.to_lowercase().contains("token") || said.to_lowercase().contains("usage"), "Hermes' usage, not the model's words: {said:?}; {}", told(&fake, &chat, &c));
    assert!(!said.starts_with("scripted:"), "{said:?}");
    assert!(calls()[before..].iter().all(|x| !x.body["messages"].to_string().contains("/usage")), "no model call for it");

    // a quote of the agent's first reply
    let first = fake.with(|w| w.records(&chat, "chat").into_iter().find(|r| r["body"]["turn"].is_string()).unwrap());
    let quoted = first["body"]["text"].as_str().unwrap_or("").to_string();
    let q = turn(&fake.say(&chat, &person("paul"), json!({ "text": "what did you mean", "reply_to": first["seq"] })));
    within(&fake, &chat, &c, 120_000, "the quoting message's end", ended_turn(&chat, &q)).await;
    let (asked, _) = asked_with(&calls(), "what did you mean").unwrap_or_else(|| panic!("a request for the quoting message; {}", told(&fake, &chat, &c)));
    eprintln!("commands: the quote as the model saw it: {asked:?}");
    assert!(asked.contains(&format!("[Replying to your previous message: \"{quoted}\"]")), "Hermes' quoted reply, its own: {asked:?}");

    // /steer while a turn runs its tool: into that turn
    let slow = turn(&fake.say(&chat, &person("paul"), json!({ "text": "use the terminal slowly" })));
    within(&fake, &chat, &c, 120_000, "the slow tool is running", |_| c.exec(&["pgrep", "-f", "^sleep 8$"])).await;
    let steer = command("steer", "and say blue");
    within(&fake, &chat, &c, 120_000, "the slow turn's end", ended_turn(&chat, &slow)).await;
    let steered = calls().iter().any(|x| x.body["messages"].to_string().contains("and say blue"));
    let word = fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().find(|r| r["text"].as_str().is_some_and(|t| t.starts_with('⏩'))));
    eprintln!("commands: steer's word {word:?}");
    assert!(steered, "the steer is in a request of the running turn's; {}", told(&fake, &chat, &c));
    fake.with(|w| {
        assert!(w.bodies(&chat, "work", "turn.start").iter().all(|s| s["cause"]["seq"] != steer["seq"]), "the steer is no turn of its own");
        let word = word.as_ref().expect("Hermes' word on the steer");
        assert_ne!(word["turn"], slow.as_str(), "a message of its own, not the running turn's: {word}");
    });

    // /new: a new session for the chat
    let fresh = turn(&command("new", ""));
    within(&fake, &chat, &c, 120_000, "/new's end", ended_turn(&chat, &fresh)).await;
    eprintln!("commands: /new said {:?}", reply(&fresh));
    let after = turn(&fake.say(&chat, &person("paul"), json!({ "text": "a fresh start" })));
    within(&fake, &chat, &c, 120_000, "the next message's end", ended_turn(&chat, &after)).await;
    let request = calls().into_iter().find(|x| x.path.ends_with("/chat/completions") && asked_with(std::slice::from_ref(x), "a fresh start").is_some()).expect("a request for the next message");
    let history = request.body["messages"].to_string();
    for earlier in ["what did you mean", "use the terminal slowly", "[paul] hello"] {
        assert!(!history.contains(earlier), "the new session holds none of the chat before ({earlier:?}): {history}");
    }

    // /model: the model its tier runs, by its id, and the ids the route takes
    let before = calls().len();
    let shown = model_shown(&fake, &chat, &c).await;
    eprintln!("commands: /model said {shown:?}");
    assert!(shown.contains(CHEAP_ID) && !shown.starts_with("scripted:"), "Hermes' /model names the real model: {shown:?}; {}", told(&fake, &chat, &c));
    assert!(calls()[before..].iter().all(|x| !x.body["messages"].to_string().contains("/model")), "no model call for it");

    // refused: never said to Hermes
    let global = turn(&command("model", "glm --global"));
    within(&fake, &chat, &c, 30_000, "the refused command's end", ended_turn(&chat, &global)).await;
    fake.with(|w| {
        let end = w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == global.as_str()).unwrap();
        assert_eq!(end["outcome"], "error", "{end}");
        assert!(end["error"].as_str().is_some_and(|e| e.contains("this chat's session alone")), "{end}");
    });
    assert!(!c.logs().lines().any(|l| l.contains("\"relay.inbound\"") && l.contains(&global)), "never handed to Hermes");
}

/// Whether the turn `t` of `chat` has ended.
fn ended_turn<'a>(chat: &'a str, t: &'a str) -> impl Fn(&support::fake::World) -> bool + 'a {
    move |w| w.bodies(chat, "work", "turn.end").iter().any(|e| e["turn"] == t)
}

/// Match the full lane's short narration and instant command: one final
/// reply, with pre-tool words retaining their non-final semantics.
#[tokio::test]
#[ignore = "needs Docker"]
async fn short_narration_keeps_its_interim_semantics() {
    let (fake, _model, chat, c) = hermes_running().await;
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    for _ in 0..6 {
        let turn = asked(&fake, &chat, &c, "brief narration\nnarrate: echo narrated-ran", ended).await;
        let replies = fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).collect::<Vec<_>>());
        assert_eq!(replies.len(), 2, "{replies:?}");
        assert_eq!(replies[0], json!({"turn":turn,"text":"Let me check that.","interim":true}));
        assert!(replies[1].get("interim").is_none(), "{replies:?}");
        assert!(replies[1]["text"].as_str().unwrap().contains("narrated-ran"));
    }
}

/// Goal (the finite-mono parity audit, 2026-10-09: an image an agent made
/// with FAL's image generation showed as a bare link): real Hermes sends a
/// reply's image link by its URL (`send_media`), and the bridge fetches it:
/// the reply carries the image as the chat's blob, its bytes the
/// provider's, and no link as text. Method: the scripted model answers
/// `image: <url>` with that image as markdown, as a model whose tool made
/// one does, and its own server is the provider's CDN; it is on this host,
/// a local address, so the bridge is told it may fetch from one
/// (`BRIDGE_MEDIA_LOCAL=allow`, a test's: refused otherwise, tests/relay.rs).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_image_sent_by_url_is_the_replys_file() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("BRIDGE_MEDIA_LOCAL", "allow")]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let url = format!("http://model.fragment.internal:{}/generated/cat.png", model.addr.port());
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let turn = asked(&fake, &chat, &c, &format!("image: {url}"), ended).await;
    fake.with(|w| {
        let said: Vec<serde_json::Value> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).collect();
        eprintln!("image: the turn said {said:?}");
        let file = said.iter().find(|r| r.get("attachments").is_some()).unwrap_or_else(|| panic!("a reply with the image: {said:?}"));
        assert_eq!(file["attachments"][0]["type"], "image/png", "{file}");
        let sha = file["attachments"][0]["sha256"].as_str().unwrap_or("");
        assert_eq!(w.fragments[&chat].blobs.get(sha).map(|(_, b)| b.to_vec()), Some(support::model::IMAGE.to_vec()), "the chat's blob is the provider's image");
        assert!(!said.iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains(&url))), "no link as text: {said:?}");
    });
}

/// Goal (Skyler's agent on production, 2026-10-26: its routine every 15
/// minutes, which had nothing to tell, posted "⚠️ The model returned only a
/// silence marker for a message that needed a reply" at each fire): on the
/// real Hermes, a routine whose model answers exactly `[SILENT]` says
/// nothing in its chat (no reply, no notice) and ends idle, as Hermes' own
/// cron delivers nothing for it. A person's message answered so gets
/// Hermes' warning, its reply, in the words the bridge knows it by
/// (`wire::UNEXPECTED_SILENCE`: a Hermes that says it otherwise fails here);
/// a routine with something to say says it. Method: the scripted model
/// answers `[SILENT]` to a message telling it to end its turn with exactly
/// that.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_routine_may_say_nothing() {
    let (fake, _model, chat, c) = hermes_running().await;
    let routine = |text: &str| {
        let fired = fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": text, "chat": chat })));
        fragment_bridge::records::turn_id("juniper--k3x9", "juniper--k3x9", "tasks", fired["seq"].as_u64().unwrap())
    };
    let said = |w: &support::fake::World, turn: &str| w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).filter_map(|r| r["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    let end = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == turn);

    let t0 = Instant::now();
    let quiet = routine("check the shelf; if it has not changed, end this turn with exactly [SILENT]");
    within(&fake, &chat, &c, 180_000, "the silent routine's end", |w| end(w, &quiet).is_some()).await;
    eprintln!("silent: a routine with nothing to tell ended in {} ms", t0.elapsed().as_millis());
    let theirs = asked(&fake, &chat, &c, "end this turn with exactly [SILENT]", |w, turn| end(w, turn).is_some()).await;
    let tells = routine("water the plants");
    within(&fake, &chat, &c, 180_000, "the routine's reply", |w| end(w, &tells).is_some()).await;
    // what Hermes would say after a turn's end (a notice, a late reply), said by now
    tokio::time::sleep(Duration::from_secs(5)).await;
    let detail = told(&fake, &chat, &c);
    fake.with(|w| {
        assert_eq!(end(w, &quiet).unwrap()["outcome"], "idle", "{detail}");
        assert!(said(w, &quiet).is_empty(), "the silent routine says nothing: {detail}");
        assert!(!w.bodies(&chat, "work", "turn.notice").iter().any(|n| n["turn"] == quiet.as_str()), "nor a notice: {detail}");
        assert_eq!(said(w, &theirs), vec![fragment_bridge::runtime::relay::wire::UNEXPECTED_SILENCE.to_string()], "a person's message answered with silence gets Hermes' warning, in these words: {detail}");
        assert_eq!(end(w, &theirs).unwrap()["outcome"], "idle");
        let reply = said(w, &tells);
        assert!(reply.len() == 1 && reply[0].starts_with("scripted:") && reply[0].contains("water the plants"), "the routine with something to tell says it: {detail}");
    });
    let logs = c.logs();
    let ops: Vec<&str> = logs.lines().filter(|l| l.contains(&quiet) && (l.contains("\"relay.op\"") || l.contains("\"relay.silent\""))).collect();
    eprintln!("silent: what Hermes sent for the routine {ops:#?}");
    assert!(ops.iter().any(|l| l.contains("\"relay.silent\"")), "the bridge said why it said nothing: {ops:?}");
}

/// Goal (the finite-mono parity audit, 2026-10-09: a question in words left
/// the page saying "Juniper is working"): real Hermes' open clarify (no
/// choices: `❓ <question>`) is the turn's reply, then a `turn.asked` naming
/// its asker, once; the asker's next message is its answer, and the turn's
/// reply after quotes it.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_question_in_words_says_whose_answer_it_waits_for() {
    let (fake, _model, chat, c) = hermes_running().await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "clarify: What should I call the plant?" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let asked = |w: &support::fake::World| w.bodies(&chat, "work", "turn.asked").into_iter().filter(|a| a["turn"] == turn).collect::<Vec<_>>();
    within(&fake, &chat, &c, 120_000, "the question, and whose answer it waits for", |w| !asked(w).is_empty()).await;
    fake.with(|w| {
        assert_eq!(asked(w), vec![json!({ "kind": "turn.asked", "turn": turn, "asks": person("paul") })]);
        let replies: Vec<String> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(replies.len() == 1 && replies[0].starts_with("What should I call the plant?"), "the question is its reply, before: {replies:?}");
    });
    fake.say(&chat, &person("paul"), json!({ "text": "Fernando" }));
    within(&fake, &chat, &c, 120_000, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    fake.with(|w| {
        let replies: Vec<String> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(replies.last().is_some_and(|r| r.contains("Fernando")), "the answer reached the clarify: {replies:?}");
        assert_eq!(asked(w).len(), 1, "asked once");
        let started = w.bodies(&chat, "work", "turn.start").len();
        assert_eq!(started, 2, "the answer started no turn of its own (hello, then this one)");
    });
}

/// Goal (Austin, 2026-11-17: a voice memo sent as the answer to a question
/// in words was never transcribed, so the agent transcribed it itself):
/// real Hermes' open clarify answered with a voice memo is answered with
/// what the memo says, transcribed once through the route, and the answer
/// starts no turn of its own. Method: the question, then a memo (a WAV that
/// says its words, as the scripted model reads them) said as the answer;
/// the route's transcriptions, and the turn's reply after, which quotes
/// the clarify's answer.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_question_in_words_is_answered_by_a_voice_memo() {
    use sha2::Digest;
    let (fake, model, chat, c) = hermes_running().await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "clarify: What should I call the plant?" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let asked = |w: &support::fake::World| w.bodies(&chat, "work", "turn.asked").into_iter().filter(|a| a["turn"] == turn).collect::<Vec<_>>();
    within(&fake, &chat, &c, 120_000, "the question, and whose answer it waits for", |w| !asked(w).is_empty()).await;
    let words = "call it fernando the fern";
    let audio = support::model::memo(words);
    let sha = fragment_bridge::records::hex(&sha2::Sha256::digest(&audio));
    fake.with(|w| w.fragments.get_mut(&chat).expect("the chat").blobs.insert(sha.clone(), ("audio/wav".into(), bytes::Bytes::from(audio.clone()))));
    let heard_before = model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/audio/transcriptions")).count();
    fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": audio.len(), "type": "audio/wav", "name": "voice-memo.wav" }] }));
    within(&fake, &chat, &c, 120_000, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    let heard = model.calls.lock().unwrap().iter().filter(|c| c.path.ends_with("/audio/transcriptions")).count() - heard_before;
    assert_eq!(heard, 1, "the memo transcribed once, through the route");
    fake.with(|w| {
        let replies: Vec<String> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(replies.last().is_some_and(|r| r.contains(words)), "the memo's words answered the clarify: {replies:?}");
        assert_eq!(asked(w).len(), 1, "asked once");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 2, "the answer started no turn of its own (hello, then this one)");
    });
}

/// Goal (the council on this change, 2026-11-17): a voice memo Hermes hears
/// no words in leaves its clarify open, and says nothing, so the bridge
/// keeps the question open too: the asker's retry, in words, answers it,
/// and no turn of its own is started. Method: the question, a memo that
/// says nothing (the scripted model hears it so), then the words; the
/// turn's reply quotes the clarify's answer.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_voice_memo_heard_as_nothing_leaves_the_question_to_answer_again() {
    use sha2::Digest;
    let (fake, _model, chat, c) = hermes_running().await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "clarify: What should I call the plant?" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let asked = |w: &support::fake::World| w.bodies(&chat, "work", "turn.asked").into_iter().filter(|a| a["turn"] == turn).collect::<Vec<_>>();
    within(&fake, &chat, &c, 120_000, "the question, and whose answer it waits for", |w| !asked(w).is_empty()).await;
    let audio = support::model::memo("");
    let sha = fragment_bridge::records::hex(&sha2::Sha256::digest(&audio));
    fake.with(|w| w.fragments.get_mut(&chat).expect("the chat").blobs.insert(sha.clone(), ("audio/wav".into(), bytes::Bytes::from(audio.clone()))));
    fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": audio.len(), "type": "audio/wav", "name": "voice-memo.wav" }] }));
    // Hermes heard it as nothing, and keeps its clarify
    let t = Instant::now();
    while !c.logs().contains("voice transcription produced no usable text") && !c.exec_out(&["sh", "-c", "grep -rl 'voice transcription produced no usable text' /data/hermes/logs /data/hermes/profiles/*/logs 2>/dev/null | head -1"]).contains("log") {
        assert!(t.elapsed() < Duration::from_secs(90), "Hermes never kept its clarify for a memo with no words");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    fake.say(&chat, &person("paul"), json!({ "text": "Fernando" }));
    within(&fake, &chat, &c, 120_000, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    fake.with(|w| {
        let replies: Vec<String> = w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(replies.last().is_some_and(|r| r.contains("Fernando")), "the retry answered the clarify: {replies:?}");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 2, "the retry started no turn of its own (hello, then this one)");
    });
}

/// Goal (the finite-mono parity audit, 2026-10-09: a step read as its raw
/// tool name and its arguments cut at 40 characters): real Hermes' steps
/// say what they do. Its terminal, write_file and execute_code calls are
/// each their tool, their category, and Hermes' own preview of the call
/// whole up to the bridge's 140 (the image's plugin asks for that), not
/// Hermes' 40.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn steps_say_what_they_do() {
    let (fake, _model, chat, c) = hermes_running().await;
    let steps = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.step").into_iter().filter(|s| s["turn"] == turn).map(|s| (s["tool"].as_str().unwrap_or("").to_string(), s["category"].as_str().unwrap_or("").to_string(), s["args"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>();
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    // each past Hermes' default preview of 40
    let command = "echo a-command-that-runs-well-past-forty-characters-0123456789";
    let path = "/data/work/juniper--k3x9/a-file-whose-path-runs-past-forty-characters.txt";
    let code = "print('a script whose one line runs well past forty characters')";
    // phase 4: each step's call was recorded as asked for before it, by
    // Hermes' post_api_request, under the response its step names (its own
    // id, or Hermes' rename of it: `call_0_d2`), with its tool and preview
    let recorded_before = |turn: &str, said: &str| {
        fake.with(|w| {
            let work: Vec<serde_json::Value> = w.records(&chat, "work").into_iter().filter(|r| r["body"]["turn"] == turn).collect();
            for (i, step) in work.iter().enumerate().filter(|(_, r)| r["body"]["kind"] == "turn.step") {
                let response = &step["body"]["response"];
                assert!(response.is_string(), "{said:?}: the image's step names its response: {step}");
                let call = work[..i].iter().find(|r| r["body"]["kind"] == "turn.call" && r["body"]["response"] == *response && r["body"]["tool"] == step["body"]["tool"] && r["body"]["args"] == step["body"]["args"]);
                assert!(call.is_some(), "{said:?}: the call of step {step} recorded before it, under its response; work: {work:#?}");
            }
        })
    };
    for (said, want) in [(format!("run: {command}"), ("terminal", "shell", command)), (format!("write: {path}"), ("write_file", "write", path)), (format!("code: {code}"), ("execute_code", "shell", code))] {
        let turn = asked(&fake, &chat, &c, &said, ended).await;
        let got = fake.with(|w| steps(w, &turn));
        eprintln!("steps: {said:?} is {got:?}");
        assert!(got.iter().any(|(tool, category, args)| (tool.as_str(), category.as_str(), args.as_str()) == want), "{said:?}: a step {want:?}, its preview whole; got {got:?}");
        recorded_before(&turn, &said);
    }
    // phase 4 (Alex on #823): three responses of one turn each name their
    // call `call_0`, the last two the same command: each is a call of its
    // own, recorded under its response, which its step names
    let said = "reuse: echo first-of-three | echo again-of-three | echo again-of-three";
    let turn = asked(&fake, &chat, &c, said, ended).await;
    recorded_before(&turn, said);
    fake.with(|w| {
        let calls: Vec<serde_json::Value> = w.bodies(&chat, "work", "turn.call").into_iter().filter(|b| b["turn"] == turn).collect();
        let shown: Vec<(&str, &str)> = calls.iter().map(|c| (c["tool_call_id"].as_str().unwrap_or(""), c["args"].as_str().unwrap_or(""))).collect();
        assert_eq!(shown, [("call_0", "echo first-of-three"), ("call_0", "echo again-of-three"), ("call_0", "echo again-of-three")], "each call its own record: {calls:#?}");
        let responses: std::collections::HashSet<&str> = calls.iter().filter_map(|c| c["response"].as_str()).collect();
        assert_eq!(responses.len(), 3, "each its own response's: {calls:#?}");
    });
}

/// Goal (Paul on production, 2026-10-24: an agent's words mid-turn were
/// cut to a step's 300 characters and folded into its steps, "I can't read
/// it all"; everything the agent says is a reply in the chat): real
/// Hermes' words before a tool call, said in the response that calls it,
/// are a reply of their own, whole, posted before the step and marked
/// `interim`; the step carries no words; the turn's answer is a reply after
/// it. Two full replies, one step. Method: the scripted model says a long
/// answer before its instant terminal call (`narrate:`). The companion
/// short-narration test also covers a result overtaking the first Relay send.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn words_before_a_tool_call_are_a_reply() {
    let (fake, _model, chat, c) = hermes_running().await;
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let turn = asked(&fake, &chat, &c, "narrate: echo narrated-ran", ended).await;
    fake.with(|w| {
        let replies: Vec<serde_json::Value> = w.records(&chat, "chat").into_iter().filter(|r| r["body"]["turn"] == turn).collect();
        let steps: Vec<serde_json::Value> = w.records(&chat, "work").into_iter().filter(|r| r["body"]["turn"] == turn && r["body"]["kind"] == "turn.step").collect();
        let said: Vec<serde_json::Value> = replies.iter().map(|r| r["body"].clone()).collect();
        eprintln!("words: replies {said:?}; steps {:?}", steps.iter().map(|s| s["body"].clone()).collect::<Vec<_>>());
        assert_eq!(said.len(), 2, "its words and its answer: {said:?}");
        let words = support::model::narrated();
        assert!(words.chars().count() > 1000);
        assert_eq!(said[0], json!({ "text": words, "turn": turn, "interim": true }), "the words before the call, whole (never cut to 300), interim");
        assert!(said[1]["text"].as_str().is_some_and(|t| t.contains("narrated-ran")) && said[1].get("interim").is_none(), "the answer after: {said:?}");
        assert_eq!(steps.len(), 1, "one step: {steps:?}");
        assert_eq!((&steps[0]["body"]["tool"], &steps[0]["body"]["category"]), (&json!("terminal"), &json!("shell")));
        assert!(steps[0]["body"].get("text").is_none(), "the step carries no words: {steps:?}");
        let at = |r: &serde_json::Value| r["at"].as_i64().expect("a record's time");
        assert!(at(&replies[0]) < at(&steps[0]) && at(&steps[0]) < at(&replies[1]), "the words, the step, then the answer");
    });
}

/// Goal (the finite-mono parity audit, 2026-10-09: Hermes' notices read as
/// steps, `💾 Self-improvement review: Memory updated` one named
/// "Self-improvement"; Paul keeps these): real Hermes' review of its memory,
/// which it runs after every tenth turn of a session (its
/// `memory.nudge_interval`) and announces once the turn is done, is a
/// `turn.notice` of the turn it reviewed (`memory`), never a step nor a
/// reply. Nor is its review's memory call a step (the review of #664: it
/// was, when it ended before its turn did): Hermes runs the review as a
/// fork sharing the turn's session and context, whose calls the image's
/// plugin tells from the turn's own. Since v0.23 Hermes holds a review's
/// message until its turn's response has landed (its gateway's
/// `_make_bg_review_callbacks`), so the notice may follow that turn's end,
/// and is that turn's either way. Method: short turns until one is reviewed, the
/// scripted model saving one thing when asked to review; each answer shows
/// an image its provider serves slowly, so the review saves while its turn
/// is still delivering.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_memory_review_is_a_notice() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("BRIDGE_MEDIA_LOCAL", "allow")]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let reviewed = |w: &support::fake::World| w.bodies(&chat, "work", "turn.notice").into_iter().find(|n| n["category"] == "memory");
    let reviews = || model.calls.lock().unwrap().iter().filter(|call| content_text(call.body["messages"].as_array().and_then(|m| m.last()).unwrap_or(&json!(null))).starts_with("Review the conversation")).count();
    let mut turns = Vec::new();
    // bounded: the nudge's ten turns, and a few more. Once the model is
    // asked to review, nothing more is said: Hermes cancels a review a live
    // turn of its session meets (`cancel_background_review_for_live_turn`)
    for n in 0..14 {
        let image = format!("http://model.fragment.internal:{}/generated/slow-{n}.png", model.addr.port());
        turns.push(asked(&fake, &chat, &c, &format!("remember this: fact number {n}\nimage: {image}"), ended).await);
        let t = Instant::now();
        // bounded: four seconds
        while reviews() == 0 && t.elapsed() < Duration::from_secs(4) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        if reviews() > 0 {
            break;
        }
    }
    if tokio::time::timeout(Duration::from_secs(60), fake.until(120_000, "the review's notice", |w| reviewed(w).is_some())).await.is_err() {
        let logs = c.exec_out(&["sh", "-c", "grep -rhi 'review' /data/hermes/logs /data/hermes/profiles/juniper--k3x9/logs 2>/dev/null | tail -30"]);
        panic!("no review's notice after {} turns; the model was asked to review {} times; Hermes logged:\n{logs}\n{}", turns.len(), reviews(), told(&fake, &chat, &c));
    }
    fake.with(|w| {
        let n = reviewed(w).unwrap();
        eprintln!("review: {n} after {} turns; work: {:?}", turns.len(), w.records(&chat, "work").iter().rev().take(6).map(|r| r["body"]["kind"].clone()).collect::<Vec<_>>());
        assert_eq!(n["text"], "Self-improvement review: Memory updated", "{n}");
        assert!(turns.iter().any(|t| n["turn"] == t.as_str()), "the notice is a turn's it reviewed: {n}");
        let work: Vec<serde_json::Value> = w.records(&chat, "work").into_iter().map(|r| r["body"].clone()).collect();
        let at = |kind: &str| work.iter().position(|b| b["kind"] == kind && b["turn"] == n["turn"]);
        assert!(at("turn.notice").is_some() && at("turn.end").is_some(), "the reviewed turn ended, and its notice was told: {work:?}");
        let steps = w.bodies(&chat, "work", "turn.step");
        assert!(steps.is_empty(), "no step: its turns call nothing, and the review's call is none of theirs: {steps:?}");
        let said = w.bodies(&chat, "chat", "reply");
        assert!(!said.iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains("Self-improvement"))), "no reply: {said:?}");
    });
}

// ---- a card nobody answers (Paul on p5, 2026-10-05: "I missed the 1hr
// window and now it's not responding to chats") ----

/// How long Hermes waits on a card in the expiry tests, and with it the
/// card's life (`HERMES_BOOT_CARD_TIMEOUT_S`: the image gives the bridge the
/// same).
const CARD_S: u64 = 20;

/// A question Hermes asks as a card, with choices (its `clarify`): what a
/// card is now that nothing technical asks.
const CARD_ASKED: &str = "clarify: Which pot should the basil go in? | clay | plastic";

/// What the chat and its `work` hold, and the container's last lines: a
/// failure's detail.
fn told(fake: &Fake, chat: &str, c: &Container) -> String {
    let records = fake.with(|w| format!("chat: {:?}\nwork: {:?}", w.records(chat, "chat").iter().map(|r| r["body"].clone()).collect::<Vec<_>>(), w.records(chat, "work").iter().map(|r| r["body"].clone()).collect::<Vec<_>>()));
    let logs = c.logs();
    let _ = std::fs::write(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("expired-{}.log", &c.id[..12.min(c.id.len())])), &logs);
    format!("the fake holds\n{records}\nthe container said:\n{}", logs.lines().rev().take(80).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"))
}

/// Waits up to `ms` for `cond`, failing with what the chat and the
/// container say.
async fn within(fake: &Fake, chat: &str, c: &Container, ms: u64, what: &str, cond: impl Fn(&support::fake::World) -> bool) {
    if tokio::time::timeout(Duration::from_millis(ms), fake.until(ms + 60_000, what, &cond)).await.is_err() {
        panic!("waited {ms} ms for {what}; {}", told(fake, chat, c));
    }
}

/// A chat with Hermes on the line: the image with a short card, its
/// agent's first reply given.
struct Expiry {
    fake: Fake,
    model: Model,
    chat: String,
}

impl Expiry {
    async fn start() -> (Expiry, Container) {
        build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
        let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
        let model = Model::start("0.0.0.0:0").await;
        let chat = fake.chat("talk", &["juniper"]);
        let x = Expiry { fake, model, chat };
        let c = x.container(&[]);
        within(&x.fake, &x.chat, &c, 120_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
        let first = x.say("hello");
        within(&x.fake, &x.chat, &c, 180_000, "Hermes' first reply", |w| !x.ends(w, &first).is_empty()).await;
        (x, c)
    }

    fn container(&self, extra: &[(&str, &str)]) -> Container {
        let card = CARD_S.to_string();
        let mut env = vec![("HERMES_BOOT_CARD_TIMEOUT_S", card.as_str())];
        env.extend_from_slice(extra);
        Container::run(&hermes_tag(), self.fake.addr.port(), self.model.addr.port(), &env)
    }

    /// Paul says `text`: its turn.
    fn say(&self, text: &str) -> String {
        let said = self.fake.say(&self.chat, &person("paul"), json!({ "text": text }));
        fragment_bridge::records::turn_id("juniper--k3x9", &self.chat, "chat", said["seq"].as_u64().unwrap())
    }

    fn ends(&self, w: &support::fake::World, turn: &str) -> Vec<serde_json::Value> {
        w.bodies(&self.chat, "work", "turn.end").into_iter().filter(|e| e["turn"] == turn).collect()
    }

    fn cards(&self, w: &support::fake::World, turn: &str) -> Vec<serde_json::Value> {
        w.bodies(&self.chat, "work", "turn.prompt").into_iter().filter(|p| p["turn"] == turn).collect()
    }

    fn closed(&self, w: &support::fake::World, turn: &str) -> Vec<serde_json::Value> {
        w.bodies(&self.chat, "work", "turn.prompt.closed").into_iter().filter(|p| p["turn"] == turn).collect()
    }

    fn reply(&self, w: &support::fake::World, turn: &str) -> Option<serde_json::Value> {
        w.bodies(&self.chat, "chat", "reply").into_iter().find(|r| r["turn"] == turn)
    }

    /// The model's calls since `from`: each one's last few messages (role,
    /// and the start of its text or its tool calls).
    fn model_saw(&self, from: usize) -> Vec<Vec<String>> {
        let calls = self.model.calls.lock().unwrap();
        calls[from.min(calls.len())..]
            .iter()
            .filter(|c| c.path.ends_with("/chat/completions"))
            .map(|c| {
                let messages = c.body["messages"].as_array().cloned().unwrap_or_default();
                messages[messages.len().saturating_sub(5)..].iter().map(|m| format!("{}: {} {}", m["role"], m["content"].to_string().chars().take(140).collect::<String>(), m["tool_calls"].to_string().chars().take(140).collect::<String>())).collect()
            })
            .collect()
    }
}


/// Goal (Paul on p5, 2026-10-05: "the agent asked me for permission for
/// something but I missed the 1hr window and now it's not responding to
/// chats"), with real Hermes: a card nobody answers is closed `expired` once
/// its `expiresAt` passes, its turn ends once, as Hermes ends it (its wait
/// on the card times out with it), and the chat's next message is claimed
/// and answered, not met by the card asked again; and its owner's message
/// said while a card that takes words is open answers it, its turn going on
/// with the words (Paul on production, 2026-10-22).
///
/// Method: the image with a 20 s card (`HERMES_BOOT_CARD_TIMEOUT_S`: Hermes'
/// clarify waits as long as the bridge's card lives), the scripted model
/// asking a question with choices (`CARD_ASKED`, a card), and the Computer
/// DO's idle rule in a test's time (crates/core/src/computer.rs, `IDLE_MS`:
/// a computer with no keepalive open sleeps 20 minutes after its last
/// record; here, at once): if the bridge lets its keepalive go under the
/// card, the computer is put to sleep as the DO does it (the hold, a save of
/// `/data`, SIGTERM) and woken from that save by the next message, after
/// the card's `expiresAt`; otherwise it stays awake through the expiry.
/// Before the keepalive was held under a card it was let go (decision 42),
/// and the woken Hermes folded the next message into the cut request (its
/// model was given `[paul] do the risky thing\n\n[paul] good morning`), so
/// the next message asked the cut card again.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_expired_card_ends_its_turn() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());

    // 1. a card nobody answers; then the next message
    let risky = x.say(CARD_ASKED);
    within(fake, chat, &c, 120_000, "the card", |w| !x.cards(w, &risky).is_empty()).await;
    let asked = fake.with(|w| x.cards(w, &risky)[0].clone());
    let expires_at = asked["expiresAt"].as_u64().unwrap();
    assert!(expires_at.saturating_sub(fragment_bridge::log::now_ms()) <= CARD_S * 1000 + 2_000, "the card lives as long as Hermes waits: {asked}");
    // the DO's idle rule: what the keepalive does while the card waits
    tokio::time::sleep(Duration::from_secs(1)).await;
    let let_go = fake.with(|w| w.keepalive_open == 0);
    let calls_before = x.model.calls.lock().unwrap().len();
    let (c, next) = if let_go {
        let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(fake, chat, &c)));
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("expired");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let save = dir.join("asleep.tar");
        save_data(&c, &left_out, &save);
        let (took, _) = c.sigterm();
        eprintln!("expired: the keepalive let go under the card; held, saved and stopped ({} ms to exit)", took.as_millis());
        let _ = told(fake, chat, &c);
        drop(c);
        fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
        // bounded: the card's life
        while fragment_bridge::log::now_ms() < expires_at + 3_000 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // the next message wakes it from the save
        let next = x.say("good morning");
        let c = x.container(&[("RESTORE_PENDING", "1")]);
        c.restore(&save);
        let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
        assert_eq!(code, 0, "the save checks: {said}");
        assert!(c.exec(&["touch", "/run/computer/restored"]));
        (c, next)
    } else {
        within(fake, chat, &c, CARD_S * 1000 + 60_000, "the card expired, awake, and its turn's end", |w| x.closed(w, &risky).iter().any(|p| p["outcome"] == "expired") && !x.ends(w, &risky).is_empty()).await;
        fake.with(|w| eprintln!("expired, awake: its end {:?}, its reply {:?}", x.ends(w, &risky), x.reply(w, &risky)));
        (c, x.say("good morning"))
    };
    within(fake, chat, &c, 240_000, "the next message's turn to end", |w| !x.ends(w, &next).is_empty()).await;
    let saw = x.model_saw(calls_before);
    fake.with(|w| {
        let asked_again = x.cards(w, &next);
        assert!(asked_again.is_empty(), "the next message asks nothing again (the keepalive let go under the card: {let_go}); the model saw {saw:#?}; it asked {asked_again:?}");
        assert!(x.reply(w, &next).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("good morning")), "the next message is answered: {:?}; the model saw {saw:#?}", x.reply(w, &next));
        assert_eq!((x.ends(w, &risky).len(), x.closed(w, &risky).len()), (1, 1), "the card's turn ends once, its card closed once");
        assert_eq!(x.closed(w, &risky)[0]["outcome"], "expired");
        assert_eq!(x.ends(w, &risky)[0]["outcome"], if let_go { "error" } else { "idle" }, "sleep cuts the old turn; a live runtime ends it itself");
    });
    assert!(let_go, "the unanswered card permits idle sleep");

    // 2. its owner's message while the card (a clarify's, which takes words)
    // is open answers it (Paul on production, 2026-10-22: his typed answer
    // stayed queued, the card open): the card closes with their words,
    // Hermes' clarify takes them (as "Other" with those words), its turn
    // replies once with them, and the message starts no turn of its own
    let risky2 = x.say(&format!("{CARD_ASKED} | none"));
    within(fake, chat, &c, 120_000, "the second card", |w| !x.cards(w, &risky2).is_empty()).await;
    let meanwhile = x.say("a terracotta one");
    within(fake, chat, &c, 120_000, "the card answered by the message, and its turn's end", |w| x.closed(w, &risky2).iter().any(|p| p["outcome"] == "answered") && !x.ends(w, &risky2).is_empty()).await;
    fake.with(|w| {
        let closed = x.closed(w, &risky2);
        assert_eq!((closed.len(), closed[0]["option"].as_str(), closed[0]["text"].as_str(), closed[0]["by"].as_str()), (1, Some("other"), Some("a terracotta one"), Some("npub1paul")), "closed once, with their words: {closed:?}");
        assert_eq!(x.ends(w, &risky2).len(), 1, "its turn ends once");
        assert!(x.reply(w, &risky2).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("a terracotta one")), "Hermes' clarify had their words: {:?}", x.reply(w, &risky2));
        assert!(x.ends(w, &meanwhile).is_empty() && x.reply(w, &meanwhile).is_none(), "the message started no turn of its own");
    });
}

/// Goal (Paul, 2026-10-14: "hermes asking for approvals for stuff like
/// 'can I make this site public?' would make sense, but for technical
/// command line things it can't be asking"; on p5, 2026-10-09: "asking me
/// for permission for silly things like changing focus in computer use and
/// scrolling"): nothing technical asks the agent's owner, with real Hermes,
/// and no guardian model is called in a person's place; the agent is told,
/// in its system prompt, to ask only about outcomes, in plain words.
///
/// Method: the image with a 20 s card, so a step that asked would end its
/// turn `BLOCKED` within it. Each a turn of its own, none a card nor
/// refused: on its own desktop (after a capture that starts it), a focus
/// change raising the window (its `bring_to_front` scope too), then a
/// scroll and a click in the foreground (on X11 Hermes' driver delivers a
/// scroll only so); in its terminal a recursive delete Hermes flags
/// (`risky`: `rm -rf`); an execute_code script; and Hermes' file tools'
/// writes to a project's `AGENTS.md` (a protected instruction file, which
/// Hermes asks about even under `/yolo` unless told otherwise) and to its
/// SSH config.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn nothing_technical_asks_its_owner() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    let look = x.say("look at your screen");
    within(fake, chat, &c, 240_000, "its look", |w| x.reply(w, &look).is_some()).await;
    let agents_md = "/data/work/juniper--k3x9/garden/AGENTS.md";
    let desk = |args: serde_json::Value| format!("desk: {args}");
    for said in [
        desk(json!({ "action": "focus_app", "app": "xfce4-panel", "raise_window": true })),
        desk(json!({ "action": "scroll", "direction": "down", "amount": 3, "coordinate": [400, 300], "delivery_mode": "foreground" })),
        desk(json!({ "action": "click", "coordinate": [400, 300], "delivery_mode": "foreground" })),
        "do the risky thing".to_string(),
        "code: import shutil; shutil.rmtree('/tmp/fragment-gone', ignore_errors=True); print('code-ran')".to_string(),
        format!("write: {agents_md}"),
        "write: ~/.ssh/config".to_string(),
    ] {
        let turn = x.say(&said);
        within(fake, chat, &c, CARD_S * 1000 + 60_000, &format!("{said} to end"), |w| x.reply(w, &turn).is_some() && !x.ends(w, &turn).is_empty()).await;
        fake.with(|w| {
            let reply = x.reply(w, &turn).unwrap()["text"].as_str().unwrap_or("").to_string();
            eprintln!("nothing technical asks: {said} said {}", reply.chars().take(300).collect::<String>());
            assert!(x.cards(w, &turn).is_empty(), "{said} asks no one: {:?}", x.cards(w, &turn));
            assert!(reply.starts_with("scripted: the tool said:") || reply.contains("the tool ran"), "{said}: the tool ran: {reply}");
            assert!(!reply.contains("BLOCKED") && !reply.contains("requires approval") && !reply.contains("denied"), "{said} is not refused: {reply}");
        });
    }
    assert_eq!(c.exec_out(&["cat", agents_md]), support::model::WRITTEN, "the protected file was written");
    let calls = x.model.calls.lock().unwrap();
    assert!(!calls.iter().any(|m| m.body["messages"].to_string().contains("APPROVE, DENY, or ESCALATE")), "no guardian");
    let told = calls.iter().filter(|m| m.path.ends_with("/chat/completions")).filter(|m| m.body["messages"][0]["role"] == "system").map(|m| m.body["messages"][0]["content"].to_string()).find(|s| s.contains("Never ask them to approve a command, a file, a path or code"));
    assert!(told.as_ref().is_some_and(|s| s.contains("already on your computer") && s.contains("upload_file(selector, full path)") && s.contains("file dialog with computer_use")), "and that a file attached in the chat is on its computer, and how to upload it (hermes::FILES)");
    assert!(told.as_ref().is_some_and(|s| s.contains("put MEDIA: and its absolute path on a line of its own")), "and how it attaches a file in the chat (hermes::SENDING)");
    assert!(told.is_some_and(|s| s.contains("with the clarify tool and its choices")), "every turn's system prompt says how to ask (the image's platform_hints.relay)");
}

/// Goal (the hermes e2e lane, 2026-10-14: a Stop on a turn waiting on a
/// clarify's card closed the card, but the turn ran on until the clarify's
/// hour was out): with real Hermes, its asker's Stop while a clarify's card
/// of choices waits ends the turn stopped, its card closed `stopped`, no
/// choice made for its owner; the bridge's answer to the clarify (`skip`:
/// Hermes' clarify never reads an interrupt) starts no turn of its own; and
/// the chat's next message is answered, at once and after a restart.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_stop_lets_its_clarify_go() {
    let (fake, _model, chat, c) = hermes_running().await;
    let turn_of = |said: serde_json::Value| fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let of = |w: &support::fake::World, turn: &str, kind: &str| w.bodies(&chat, "work", kind).into_iter().filter(|b| b["turn"] == turn).collect::<Vec<_>>();
    let turn = turn_of(fake.say(&chat, &person("paul"), json!({ "text": CARD_ASKED })));
    within(&fake, &chat, &c, 120_000, "the clarify's card", |w| !of(w, &turn, "turn.prompt").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    // well inside the card's hour
    within(&fake, &chat, &c, 60_000, "the stopped turn's end", |w| !of(w, &turn, "turn.end").is_empty()).await;
    // and the chat answers on at once, no restart between (the hermes e2e
    // lane, 2026-11-16: a Stop that also bumped Hermes' run generation left
    // the chat waiting behind its stopped turn)
    let after = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "and after the stop" })));
    within(&fake, &chat, &c, 120_000, "the message after the stop", |w| !of(w, &after, "turn.end").is_empty()).await;
    let card = fake.with(|w| of(w, &turn, "turn.prompt")[0].clone());
    c.restart();
    // A stopped card cannot lend its answer to a fresh turn after restart.
    fake.say(&chat, &person("paul"), json!({ "kind":"prompt_response", "agent":"npub1juniper", "turn":turn, "prompt":card["prompt"], "option":card["options"][0]["id"] }));
    let next = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "good morning" })));
    within(&fake, &chat, &c, 120_000, "the next message's end", |w| !of(w, &next, "turn.end").is_empty()).await;
    fake.with(|w| {
        assert_eq!(of(w, &turn, "turn.end")[0]["outcome"], "stopped");
        assert_eq!(of(w, &turn, "turn.prompt.closed")[0]["outcome"], "stopped");
        let replies = |t: &str| w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == t).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
        // Hermes may answer once more, its model told the question was
        // skipped: never a choice made for the person
        assert!(replies(&turn).iter().all(|r| r.contains("\"status\": \"skipped\"") && !r.contains("\"user_response\": \"")), "no choice made: {:?}", replies(&turn));
        assert!(replies(&after).iter().any(|r| r.contains("and after the stop")), "answered after the Stop: {:?}", replies(&after));
        assert!(replies(&next).iter().any(|r| r.contains("good morning")), "{:?}", replies(&next));
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 4, "hello, the stopped one, the one after it and good morning: `skip` is no turn");
    });
}

// ---- a turn a restart cuts, then the next message (P5; F10) ----

/// The text of a model message (its content, or its parts' text).
fn content_text(m: &serde_json::Value) -> String {
    match &m["content"] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// Of the first model request whose last user message says `said`: that
/// message's text, and the message before it (its role and text).
fn asked_with(calls: &[support::model::Call], said: &str) -> Option<(String, (String, String))> {
    calls.iter().filter(|c| c.path.ends_with("/chat/completions")).find_map(|c| {
        let messages = c.body["messages"].as_array()?;
        let at = messages.iter().rposition(|m| m["role"] == "user")?;
        let last = content_text(&messages[at]);
        if !last.contains(said) {
            return None;
        }
        let before = at.checked_sub(1).map(|i| (messages[i]["role"].as_str().unwrap_or("").to_string(), content_text(&messages[i]))).unwrap_or_default();
        Some((last, before))
    })
}

/// Goal (P5; F10, with real Hermes v0.21.5): a turn a restart cuts while its
/// card waits (here an owner's sleep: the hold, a save of `/data`, SIGTERM)
/// is never redone by the chat's next message. Woken from that save, the
/// image's boot closes the cut turn in Hermes' session with Hermes' own
/// failed-turn boundary, and the bridge tells the next turn what was cut,
/// from the journal. So the model's request for "good morning" ends with a
/// user message of its own (the note as its channel context, then the
/// message) after an assistant message (the boundary), never joined to the
/// cut request; no request after the wake has the model ask the cut
/// question again, no card is shown again, "good morning" is answered, and
/// the message after it is told nothing.
///
/// Method: the image with a 20 s card, the scripted model asking a question
/// with choices (`CARD_ASKED`, a card), and the DO's owner's sleep under the
/// card, taken as the expiry test above takes an idle one; then a wake from
/// that save. Before P5 (no closing at boot, no note) Hermes joined the
/// next message to the cut request (its model was given `[paul] do the
/// risky thing\n\n[paul] good morning`), the scripted model did the cut
/// request again, and its card was shown again
/// (`FRAGMENT_DOCKER_SKIP_BUILD=1 FRAGMENT_DOCKER_HERMES_TAG=<an image>`
/// runs this against another image).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_turn_cut_by_a_restart_is_closed_and_told() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    let risky = x.say(CARD_ASKED);
    within(fake, chat, &c, 120_000, "the card", |w| !x.cards(w, &risky).is_empty()).await;
    // the owner's sleep under the card: held, saved, stopped
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(fake, chat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cut-told");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("asleep.tar");
    save_data(&c, &left_out, &save);
    let (took, _) = c.sigterm();
    eprintln!("cut: held, saved and stopped under the card ({} ms to exit)", took.as_millis());
    let _ = told(fake, chat, &c);
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let calls_before = x.model.calls.lock().unwrap().len();

    // the next message wakes it from the save
    let next = x.say("good morning");
    let c = x.container(&[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {said}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    // its end, or the cut card shown again (before P5: the fold)
    within(fake, chat, &c, 240_000, "the next message's turn to end", |w| !x.ends(w, &next).is_empty() || !x.cards(w, &next).is_empty()).await;
    let again = fake.with(|w| x.cards(w, &next));
    assert!(again.is_empty(), "the cut card is not shown again: {again:?}; the model saw {:#?}", x.model_saw(calls_before));
    let after = x.say("and after that");
    within(fake, chat, &c, 120_000, "the turn after's end", |w| !x.ends(w, &after).is_empty()).await;

    let calls: Vec<support::model::Call> = x.model.calls.lock().unwrap()[calls_before..].to_vec();
    let redone: Vec<String> = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).filter_map(|c| support::model::answer(&c.body).1).map(|call| call.to_string()).filter(|call| call.contains("clarify")).collect();
    let logs = c.logs();
    let closed = logs.lines().find(|l| l.contains("boot.cut_turns_settled") || l.contains("boot.cut_turns_failed")).unwrap_or("no word from the boot's closer").to_string();
    let saw = x.model_saw(calls_before);
    fake.with(|w| {
        assert_eq!(x.ends(w, &risky).len(), 1, "the cut turn ends once");
        assert_eq!(x.ends(w, &risky)[0]["error"], "lost when the computer restarted");
        assert!(redone.is_empty(), "no request after the wake has the model ask the cut question again: {redone:?}; the model saw {saw:#?}");
        assert!(x.cards(w, &next).is_empty() && x.cards(w, &after).is_empty(), "no card shown again: {:?}; the model saw {saw:#?}", x.cards(w, &next));
        assert!(x.reply(w, &next).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("good morning")), "good morning is answered: {:?}; the model saw {saw:#?}", x.reply(w, &next));
    });
    let (asked, (before_role, before)) = asked_with(&calls, "good morning").unwrap_or_else(|| panic!("a model request for good morning; it saw {saw:#?}"));
    assert!(asked.starts_with("[Recent channel messages]\n"), "the note first, nothing joined before it: {asked:?}");
    let answering = format!("It was answering: “{CARD_ASKED}”");
    for said in ["Your previous turn in this chat was cut short: your computer restarted before it finished.", "Check what it already did before you do any of it again", &answering, "[New message]\n[paul] good morning"] {
        assert!(asked.contains(said), "{said:?} in the model's request: {asked:?}");
    }
    assert!(!asked.contains(&format!("[paul] {CARD_ASKED}")), "the cut request is never joined to it: {asked:?}");
    // phase 4: the call it was cut in (its clarify, asked for and never
    // ended) is named first, as one that may or may not have run
    assert!(asked.contains("It had started these and never heard back, so each may or may not have run") && asked.contains("clarify"), "the cut call named: {asked:?}");
    assert_eq!(before_role, "assistant", "the cut turn is closed before it (Hermes' failed-turn boundary; {closed}): {before:?}");
    let (asked_after, _) = asked_with(&calls, "and after that").expect("a request for the message after");
    assert!(!asked_after.contains("cut short"), "the turn after is told nothing: {asked_after:?}");
    eprintln!("cut: {closed}\ncut: the boundary the model saw: {before:?}\ncut: the message: {asked:?}");
}

/// Goal (never break agents; Hermes v0.22's durable admissions): a turn cut
/// by a crash (SIGKILL: no hold, nothing saved) or by a stop and start (a
/// deploy's SIGTERM, the same `/data`) never wedges its chat, and nothing of
/// it runs again. Left alone, Hermes pauses a chat behind a turn a restart
/// cut until its sender sends `/discard`, and answers each message with a
/// notice saying so; the boot settles that turn as `/discard` does
/// (`hermes::SETTLE_CUT_TURNS`). Method: the scripted model runs a long
/// command, cut while it runs; then the chat's next message is answered,
/// with no pause notice, the cut turn ends lost once, its command never
/// runs again and the model never calls it again. A departed agent's
/// profile whose database no longer opens (sorted before the agent's own)
/// holds up nothing: the sweep is the agents' own databases.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_turn_cut_by_a_crash_or_a_deploy_never_wedges_its_chat() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    for (how, signal, broken) in [("crash", "KILL", false), ("deploy", "TERM", false), ("departed", "KILL", true)] {
        let cut = x.say(&format!("run: sleep 300 # {how}"));
        within(fake, chat, &c, 120_000, "the long command runs", |_| c.exec(&["pgrep", "-f", "^sleep 300$"])).await;
        let calls_before = x.model.calls.lock().unwrap().len();
        assert!(Command::new(docker()).args(["kill", "--signal", signal, &c.id]).output().expect("docker runs").status.success());
        let _ = Command::new(docker()).args(["wait", &c.id]).output();
        fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
        if broken {
            // a profile the last life left of an agent since gone, its
            // database not one: the sweep meets it before juniper's
            let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("departed-{}", &c.id[..12]));
            let profile = dir.join("aaa--k3x9");
            std::fs::create_dir_all(&profile).unwrap();
            std::fs::write(profile.join(".fragment-agent"), "aaa--k3x9").unwrap();
            std::fs::write(profile.join("state.db"), "not a database").unwrap();
            let cp = Command::new(docker()).args(["cp", &profile.display().to_string(), &format!("{}:/data/hermes/profiles/", c.id)]).output().expect("docker runs");
            assert!(cp.status.success(), "{}", String::from_utf8_lossy(&cp.stderr));
        }
        c.start();
        let next = x.say(&format!("good morning after the {how}"));
        within(fake, chat, &c, 240_000, "the next message's turn to end", |w| !x.ends(w, &next).is_empty()).await;
        let after = x.say(&format!("and after the {how}"));
        within(fake, chat, &c, 120_000, "the turn after's end", |w| !x.ends(w, &after).is_empty()).await;
        let calls: Vec<support::model::Call> = x.model.calls.lock().unwrap()[calls_before..].to_vec();
        let redone: Vec<String> = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).filter_map(|c| support::model::answer(&c.body).1).map(|call| call.to_string()).filter(|call| call.contains("sleep 300")).collect();
        let saw = x.model_saw(calls_before);
        let logs = c.logs();
        let settled = logs.lines().rev().find(|l| l.contains("boot.cut_turns_settled") || l.contains("boot.cut_turns_failed")).unwrap_or("no word from the boot's settler").to_string();
        eprintln!("{how}: {settled}");
        assert!(settled.contains("boot.cut_turns_settled"), "{how}: the boot settled its cut turns: {settled}");
        assert!(!c.exec(&["pgrep", "-f", "^sleep 300$"]), "{how}: the cut command does not run again");
        fake.with(|w| {
            assert_eq!(x.ends(w, &cut).len(), 1, "{how}: the cut turn ends once");
            assert_eq!(x.ends(w, &cut)[0]["error"], "lost when the computer restarted", "{how}");
            assert!(redone.is_empty(), "{how}: the model never runs the cut command again: {redone:?}; it saw {saw:#?}");
            let said: Vec<String> = w.bodies(chat, "chat", "reply").iter().map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
            assert!(!said.iter().any(|t| t.contains("paused") || t.contains("/discard")), "{how}: no pause notice: {said:?}");
            for turn in [&next, &after] {
                assert!(x.reply(w, turn).is_some_and(|r| r["text"].as_str().unwrap_or("").contains(how)), "{how}: answered: {:?}; it saw {saw:#?}", x.reply(w, turn));
            }
        });
        let (asked, (before_role, before)) = asked_with(&calls, &format!("good morning after the {how}")).unwrap_or_else(|| panic!("{how}: a model request for the next message; it saw {saw:#?}"));
        assert!(!asked.contains(&format!("[paul] run: sleep 300 # {how}\n")), "{how}: the cut request is never joined to it: {asked:?}");
        assert_eq!(before_role, "assistant", "{how}: the cut turn is closed before it: {before:?}");
    }
}

/// Goal (durability phase 4): a turn cut by a restart while its tool runs
/// is continued once, with real Hermes, so nobody types "continue": woken
/// from the save taken while it ran, the bridge ends the cut turn lost and
/// starts its continuation, shown in the chat. Hermes is told by the
/// computer (never as its owner's words), with the cut turn's note, and
/// the cut command is never run again.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_turn_cut_while_its_tool_runs_is_continued_once() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    let command = "sleep 40";
    let cut = x.say(&format!("run: {command}"));
    within(fake, chat, &c, 120_000, "the turn's start", |w| w.bodies(chat, "work", "turn.start").iter().any(|s| s["turn"] == cut)).await;
    let started = Instant::now();
    // bounded: its tool starts within the model's first answer
    while !c.exec(&["pgrep", "-f", command]) {
        assert!(started.elapsed() < Duration::from_secs(60), "the tool never ran; {}", told(fake, chat, &c));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // held, saved and stopped while it runs
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(fake, chat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("continued");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("running.tar");
    save_data(&c, &left_out, &save);
    let _ = c.sigterm();
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let calls_before = x.model.calls.lock().unwrap().len();

    // woken from that save, nothing said
    let c = x.container(&[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {said}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    let cont = fragment_bridge::records::continuation_id(&cut);
    within(fake, chat, &c, 240_000, "the continuation's end", |w| !x.ends(w, &cont).is_empty()).await;

    let calls: Vec<support::model::Call> = x.model.calls.lock().unwrap()[calls_before..].to_vec();
    let saw = x.model_saw(calls_before);
    let again: usize = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).filter_map(|c| support::model::answer(&c.body).1).filter(|call| call.to_string().contains(command)).count();
    fake.with(|w| {
        assert_eq!(x.ends(w, &cut).len(), 1, "the cut turn ends once");
        assert_eq!(x.ends(w, &cut)[0]["error"], "lost when the computer restarted");
        assert_eq!(x.ends(w, &cont)[0]["outcome"], "idle", "its continuation answers: the model saw {saw:#?}");
        let shown = w.bodies(chat, "work", "turn.notice").into_iter().filter(|n| n["turn"] == cont.as_str()).collect::<Vec<_>>();
        assert_eq!(shown.len(), 1, "shown as it starts: {shown:?}");
        assert_eq!(shown[0]["text"], fragment_bridge::engine::CONTINUE_NOTICE);
        assert_eq!(w.bodies(chat, "work", "turn.start").iter().filter(|s| s["turn"] == cont.as_str()).count(), 1, "continued once");
    });
    assert_eq!(again, 0, "the cut command is never run again: the model saw {saw:#?}");
    let (asked, _) = asked_with(&calls, "I restarted while you were working").unwrap_or_else(|| panic!("a model request for the continuation; it saw {saw:#?}"));
    assert!(asked.starts_with("[Recent channel messages]\n"), "its note first: {asked:?}");
    // the cut command, asked for and never ended (its intent, phase 4's
    // first half), named as one that may or may not have run
    let unended = format!("check before running any again: terminal {command}");
    for said in ["Your previous turn in this chat was cut short", &format!("It was answering: “run: {command}”"), &unended, "[New message]\n[your computer] I restarted while you were working"] {
        assert!(asked.contains(said), "{said:?} in the model's request: {asked:?}");
    }
}

/// Goal (M17, Paul 2026-11-18: an agent whose computer is blown away is
/// still that agent, and carries on the work), with real Hermes: a
/// computer that comes back with nothing of its `/data` (the agent's Hermes
/// profile and its sessions gone, and the bridge's state: a lost disk, or
/// the agent on a computer that never ran it) tells the agent's next turn
/// in the chat the chat it forgot, once. A fake model cannot judge an
/// answer, so this asserts what Hermes sends it for a question only the
/// chat's earlier turns answer: the chat, both sides, with the tool a turn
/// used, as the relay's channel context before the new message, and no
/// message of a session of its own holding any of it. Before M17 that
/// turn was told the newest four of its turns, each cut to 200 characters,
/// with no tool (`FRAGMENT_DOCKER_SKIP_BUILD=1
/// FRAGMENT_DOCKER_HERMES_TAG=<an image>` runs this against another image).
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_computer_blown_away_tells_its_agent_the_chat() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    let code = x.say("remember the codeword: zebra-42");
    within(fake, chat, &c, 180_000, "the codeword's turn to end", |w| !x.ends(w, &code).is_empty()).await;
    let tool = x.say("run: echo m17-tool-ran");
    within(fake, chat, &c, 180_000, "the tool's turn to end", |w| !x.ends(w, &tool).is_empty()).await;
    assert!(c.exec(&["test", "-d", "/data/hermes/profiles/juniper--k3x9"]), "its profile is on the disk; {}", told(fake, chat, &c));
    // blown away: the computer goes, and one with an empty disk takes its place
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let calls_before = x.model.calls.lock().unwrap().len();
    let c = x.container(&[]);
    within(fake, chat, &c, 120_000, "the new computer's bridge to follow its chat", |w| w.follows() >= 2).await;
    let asked = x.say("what was the codeword?");
    within(fake, chat, &c, 240_000, "the question's turn to end", |w| !x.ends(w, &asked).is_empty()).await;
    let after = x.say("and after that?");
    within(fake, chat, &c, 120_000, "the turn after's end", |w| !x.ends(w, &after).is_empty()).await;

    let calls: Vec<support::model::Call> = x.model.calls.lock().unwrap()[calls_before..].to_vec();
    let saw = x.model_saw(calls_before);
    fake.with(|w| {
        for turn in [&code, &tool] {
            assert_eq!(w.bodies(chat, "work", "turn.start").iter().filter(|s| s["turn"] == turn.as_str()).count(), 1, "{turn}: started once, never run again");
        }
        assert_eq!(x.ends(w, &asked)[0]["outcome"], "idle", "the question is answered: the model saw {saw:#?}");
    });
    let request = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).find(|c| c.body["messages"].as_array().is_some_and(|m| m.iter().rev().find(|m| m["role"] == "user").is_some_and(|m| content_text(m).contains("what was the codeword?")))).unwrap_or_else(|| panic!("a model request for the question; it saw {saw:#?}"));
    let messages = request.body["messages"].as_array().cloned().unwrap_or_default();
    let at = messages.iter().rposition(|m| m["role"] == "user").expect("a user message");
    let last = content_text(&messages[at]);
    assert!(last.starts_with("[Recent channel messages]\nYour memory of this chat is behind"), "the chat first, as its channel context: {last:?}");
    for said in ["\nYour owner: hello\nYou: ", "\nYour owner: remember the codeword: zebra-42\nYou: ", "\nYour owner: run: echo m17-tool-ran\nYour tools: terminal", "m17-tool-ran (ok)\nYou: ", "\n\n[New message]\n[paul] what was the codeword?"] {
        assert!(last.contains(said), "{said:?} in the model's request: {last:?}");
    }
    // its profile is new: no message of a session of Hermes' own holds it
    let remembered: Vec<String> = messages[..at].iter().filter(|m| m["role"] != "system").map(content_text).filter(|t| t.contains("zebra-42")).collect();
    assert!(remembered.is_empty(), "only the note tells it: {remembered:?}");
    // told once: the turn after is told nothing, its session holding the note
    let (asked_after, _) = asked_with(&calls, "and after that?").expect("a request for the message after");
    assert!(!asked_after.contains("[Recent channel messages]"), "the turn after is told nothing: {asked_after:?}");
    eprintln!("blown away: the model was sent {} bytes: {last}", last.len());
}

/// What Hermes sent the model for `said` (the request whose last user
/// message holds it): told the chat (`[Recent channel messages]` with the
/// recap's head, holding each of `chat`), or told nothing.
fn told_chat(calls: &[support::model::Call], said: &str, chat: &[&str]) -> Result<(), String> {
    let (last, _) = asked_with(calls, said).ok_or_else(|| format!("no model request for {said:?}"))?;
    let told = last.starts_with("[Recent channel messages]\nYour memory of this chat is behind") && chat.iter().all(|s| last.contains(s));
    if told { Ok(()) } else { Err(last) }
}

/// Goal (FIN-543), with real Hermes: an agent's profile lost alone (its
/// `state.db` with it), the bridge's state kept, is noticed at the next
/// start. The marker of what Hermes was handed in each chat is beside the
/// profile (the bridge's seen.rs), and went with it: the agent's next turn
/// in the chat is told the chat, and the turn after is told nothing.
/// Before, nothing noticed (no claim of the bridge's was refused), and
/// Hermes answered from a new profile with no word of the chat.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_profile_lost_alone_is_told_the_chat() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    let code = x.say("remember the codeword: zebra-42");
    within(fake, chat, &c, 180_000, "the codeword's turn to end", |w| !x.ends(w, &code).is_empty()).await;
    // its profile lost alone (its sessions with it), then a start
    assert!(c.exec(&["rm", "-rf", "/data/hermes/profiles/juniper--k3x9"]));
    assert!(c.exec(&["test", "-s", "/data/bridge/state.json"]) || c.exec(&["test", "-s", "/data/bridge/state.log"]), "the bridge's state is kept");
    c.restart();
    let calls_before = x.model.calls.lock().unwrap().len();
    let asked = x.say("what was the codeword?");
    within(fake, chat, &c, 240_000, "the question's turn to end", |w| !x.ends(w, &asked).is_empty()).await;
    let after = x.say("and after that?");
    within(fake, chat, &c, 120_000, "the turn after's end", |w| !x.ends(w, &after).is_empty()).await;
    let calls: Vec<support::model::Call> = x.model.calls.lock().unwrap()[calls_before..].to_vec();
    told_chat(&calls, "what was the codeword?", &["\nYour owner: remember the codeword: zebra-42\nYou: ", "\n\n[New message]\n[paul] what was the codeword?"]).unwrap_or_else(|last| panic!("the chat is told: {last:?}"));
    let (asked_after, _) = asked_with(&calls, "and after that?").expect("a request for the message after");
    assert!(!asked_after.contains("[Recent channel messages]"), "the turn after is told nothing: {asked_after:?}");
    fake.with(|w| assert_eq!(w.bodies(chat, "work", "turn.start").iter().filter(|s| s["turn"] == code.as_str()).count(), 1, "the codeword's turn ran once"));
    assert_eq!(c.exec_out(&["cat", &format!("/data/hermes/profiles/juniper--k3x9/fragment-seen/{chat}")]).trim(), after, "the marker beside the profile names the turn Hermes was handed last");
}

/// Goal (FIN-530), with real Hermes: a computer that comes back with
/// nothing of its `/data` reads every chat again, and a chat no one writes
/// in before it sleeps is still told at its next turn, a life later: what
/// Hermes was handed there is a marker on the disk (none, here), not a
/// mark in the life that read the chat. Before, that mark was lost with
/// the life, and the turn was told nothing.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_chat_read_again_is_told_after_a_sleep() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let other = fake.chat("other", &["juniper"]);
    let x = Expiry { fake, model, chat };
    let (fake, chat) = (&x.fake, x.chat.as_str());
    let c = x.container(&[]);
    within(fake, chat, &c, 120_000, "Hermes' bridge to follow both chats", |w| w.follows() >= 3).await;
    let hello = x.say("hello");
    within(fake, chat, &c, 180_000, "Hermes' first reply", |w| !x.ends(w, &hello).is_empty()).await;
    let say_other = |text: &str| fragment_bridge::records::turn_id("juniper--k3x9", &other, "chat", fake.say(&other, &person("paul"), json!({ "text": text }))["seq"].as_u64().unwrap());
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&other, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let colour = say_other("remember the colour: teal-7");
    within(fake, chat, &c, 180_000, "the other chat's turn to end", |w| ended(w, &colour)).await;
    // blown away: a computer with an empty disk reads both chats again
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let c = x.container(&[]);
    let calls_before = x.model.calls.lock().unwrap().len();
    let here = x.say("what did I say first here?");
    within(fake, chat, &c, 240_000, "this chat's turn to end", |w| !x.ends(w, &here).is_empty()).await;
    // and it sleeps before anyone writes in the other chat
    c.restart();
    let asked = say_other("what was the colour?");
    within(fake, chat, &c, 240_000, "the other chat's question to end", |w| ended(w, &asked)).await;
    let calls: Vec<support::model::Call> = x.model.calls.lock().unwrap()[calls_before..].to_vec();
    told_chat(&calls, "what did I say first here?", &["\nYour owner: hello\nYou: "]).unwrap_or_else(|last| panic!("the chat written to first is told: {last:?}"));
    told_chat(&calls, "what was the colour?", &["\nYour owner: remember the colour: teal-7\nYou: "]).unwrap_or_else(|last| panic!("a sleep later, the other chat is told too: {last:?}"));
    fake.with(|w| assert_eq!(w.bodies(&other, "work", "turn.start").iter().filter(|s| s["turn"] == colour.as_str()).count(), 1, "the colour's turn ran once"));
}

/// Goal (Codex on #1305): a chat Hermes compressed answers on after a
/// turn a crash cut, never paused. A compressed chat's admissions are its
/// compression lineage's root's, while Hermes lists its newest session,
/// the lineage's tip: the boot settles the root's lost turn
/// (`hermes::SETTLE_CUT_TURNS`). Every chat v0.21 compressed is such a
/// lineage. Method: a few turns, `/compress` rotating (its new session the
/// old one's compression child, as v0.21 compressed), then a long command
/// cut by a SIGKILL and a start; the next message is answered with no pause
/// notice.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_compressed_chat_answers_on_after_a_cut_turn() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    // long turns, so Hermes' summary is shorter than what it replaces
    let filler = "the garden's beds, their soil and what grows in each, noted at length; ".repeat(60);
    for n in 0..3 {
        let t = x.say(&format!("a fact to keep, number {n}: {filler}"));
        within(fake, chat, &c, 120_000, "a turn before the compression", |w| !x.ends(w, &t).is_empty()).await;
    }
    // compressed as Hermes before v0.23 always did, and still does unless
    // `compression.in_place`: into a child session, the old one its root
    assert!(c.exec(&["/command/s6-setuidgid", "hermes", "sh", "-c", "printf 'compression:\\n  in_place: false\\n' >> /data/hermes/profiles/juniper--k3x9/config.yaml"]));
    let said = fake.say(chat, &person("paul"), json!({ "kind": "command", "command": "compress", "args": "" }));
    let compress = fragment_bridge::records::turn_id("juniper--k3x9", chat, "chat", said["seq"].as_u64().unwrap());
    within(fake, chat, &c, 180_000, "/compress's end", |w| !x.ends(w, &compress).is_empty()).await;
    let children = || c.exec_out(&["/opt/hermes/.venv/bin/python", "-c", "import sqlite3; c = sqlite3.connect('file:/data/hermes/profiles/juniper--k3x9/state.db?mode=ro', uri=True); print(c.execute(\"SELECT COUNT(*) FROM sessions WHERE parent_session_id IS NOT NULL\").fetchone()[0])"]).trim().parse::<u64>().unwrap_or(0);
    let rows = c.exec_out(&["/opt/hermes/.venv/bin/python", "-c", "import sqlite3; c = sqlite3.connect('file:/data/hermes/profiles/juniper--k3x9/state.db?mode=ro', uri=True); print(c.execute('SELECT id, parent_session_id, end_reason, session_key FROM sessions').fetchall())"]);
    assert!(children() >= 1, "Hermes compressed the chat into a child session (else this proves nothing): {rows}");
    let cut = x.say("run: sleep 300 # compressed");
    within(fake, chat, &c, 120_000, "the long command runs", |_| c.exec(&["pgrep", "-f", "^sleep 300$"])).await;
    assert!(Command::new(docker()).args(["kill", "--signal", "KILL", &c.id]).output().expect("docker runs").status.success());
    let _ = Command::new(docker()).args(["wait", &c.id]).output();
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    c.start();
    let next = x.say("good morning after the compression");
    within(fake, chat, &c, 240_000, "the next message's turn to end", |w| !x.ends(w, &next).is_empty()).await;
    let logs = c.logs();
    let settled = logs.lines().rev().find(|l| l.contains("boot.cut_turns_settled") || l.contains("boot.cut_turns_failed")).unwrap_or("no word from the boot's settler").to_string();
    eprintln!("compressed: {settled}");
    assert!(settled.contains("boot.cut_turns_settled") && settled.contains("\"lost\":1"), "the boot settled the root's lost turn: {settled}");
    fake.with(|w| {
        assert_eq!(x.ends(w, &cut).len(), 1, "the cut turn ends once");
        let said: Vec<String> = w.bodies(chat, "chat", "reply").iter().map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert!(!said.iter().any(|t| t.contains("paused") || t.contains("/discard")), "no pause notice: {said:?}");
        assert!(x.reply(w, &next).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("good morning after the compression")), "answered: {:?}", x.reply(w, &next));
    });
}

/// The id of `card`'s option labelled `label` (Hermes may add "
/// (Recommended)").
fn option(card: &serde_json::Value, label: &str) -> serde_json::Value {
    card["options"].as_array().into_iter().flatten().find(|o| o["label"].as_str().is_some_and(|l| l.starts_with(label))).unwrap_or_else(|| panic!("{label:?} among the card's options: {card}"))["id"].clone()
}

/// The model's calls that asked for the approvals proof's effect
/// (`support::model::APPROVAL_EFFECT`): counted where a rolled-back `/data`
/// cannot forget them.
fn effects_asked(model: &Model) -> usize {
    let calls = model.calls.lock().unwrap();
    calls.iter().filter(|c| c.path.ends_with("/chat/completions")).filter(|c| support::model::answer(&c.body).1.is_some_and(|t| t["id"] == support::model::APPROVAL_EFFECT)).count()
}

/// Goal (P6): a card outlives its turn and its computer, with real Hermes.
/// A turn as a real one runs (six tool calls, each with its words, then a
/// long plan) asks its card; waiting on its owner alone lets the computer
/// sleep; woken from that save, the owner's answer, read while the platform
/// answers its first journal reads 503 as a deploy does, starts one fresh
/// turn that does what was chosen once, never asking again: its message
/// the answer alone, the card's turn its read-only context. The answer
/// again and another restart repeat nothing; a later card answered "Keep
/// private" across a restart does nothing.
#[tokio::test]
#[ignore = "needs Docker"]
async fn a_card_answered_after_a_sleep_starts_one_fresh_turn() {
    let (fake, model, chat, c) = hermes_running().await;
    let x = Expiry { fake, model, chat };
    let effects = "/data/work/juniper--k3x9/approval-effects";
    let asked = x.say("prepare the approvals proof, then ask me");
    within(&x.fake, &x.chat, &c, 180_000, "the card after its steps", |w| !x.cards(w, &asked).is_empty()).await;
    x.fake.with(|w| {
        let steps = w.bodies(&x.chat, "work", "turn.step").into_iter().filter(|s| s["turn"] == asked).count();
        // Hermes may send a quick tool's step late or not at all: most of
        // them, then
        assert!(steps >= support::model::PREPARE_STEPS / 2, "a real turn's steps before its card: {steps}; the model saw {:#?}", x.model_saw(0));
        assert!(w.bodies(&x.chat, "chat", "reply").iter().any(|r| r["turn"] == asked && r["text"].as_str().is_some_and(|t| t.len() > 1000)), "and its long plan");
    });
    let card = x.fake.with(|w| x.cards(w, &asked)[0].clone());
    let publish = option(&card, "Publish");
    let private = option(&card, "Keep private");
    within(&x.fake, &x.chat, &c, 10_000, "waiting on its owner lets the computer go", |w| w.keepalive_open == 0).await;
    let left_out = hold(&c).expect("held for sleep");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("approvals-restart");
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("asleep.tar");
    save_data(&c, &left_out, &save);
    c.sigterm();
    drop(c);
    x.fake.until(30_000, "sleep sockets closed", |w| w.follows() == 0).await;
    // its owner answers while it sleeps; the wake meets a deploy
    let response = json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": asked, "prompt": card["prompt"], "option": publish });
    let answer = x.fake.say(&x.chat, &person("paul"), response.clone());
    let fresh = fragment_bridge::records::turn_id("juniper--k3x9", &x.chat, "chat", answer["seq"].as_u64().unwrap());
    x.fake.with(|w| w.fail_history_reads = 2);
    let c = x.container(&[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    within(&x.fake, &x.chat, &c, 180_000, "the fresh turn's end", |w| !x.ends(w, &fresh).is_empty()).await;
    x.fake.with(|w| {
        assert_eq!(w.fail_history_reads, 0, "the deploy's 503s were read again");
        assert_eq!(x.ends(w, &asked).len(), 1, "the cut turn ended once");
        let closed = x.closed(w, &asked);
        assert_eq!((closed.len(), closed[0]["outcome"].as_str(), closed[0]["answerSeq"].as_u64()), (1, Some("answered"), answer["seq"].as_u64()), "{closed:?}");
        assert!(x.cards(w, &fresh).is_empty(), "no question asked again");
        assert!(x.reply(w, &fresh).is_some_and(|r| r["text"] == "scripted: published the approvals proof"), "{:?}", x.reply(w, &fresh));
    });
    assert_eq!(c.exec_out(&["cat", effects]).trim(), "published", "the chosen action, once");
    {
        let calls = x.model.calls.lock().unwrap();
        let (said, _) = asked_with(&calls, "Answer to your earlier question “Publish the approvals proof?").expect("the fresh turn's model request");
        assert!(said.contains("”: Publish"), "the chosen option: {said}");
        let (context, message) = said.rsplit_once("[New message]").unwrap_or_else(|| panic!("the note as Hermes' context: {said}"));
        for told in ["is not resumed", "It was answering", "prepare the approvals proof, then ask me", "Its steps, as recorded: terminal", "It had replied: “scripted: here is what I found so far"] {
            assert!(context.contains(told), "{told:?} in the context: {context}");
        }
        assert!(!message.contains("Its steps") && !message.contains("It was answering"), "the message is the owner's answer alone: {message}");
    }
    x.fake.say(&x.chat, &person("paul"), response.clone());
    c.restart();
    x.fake.say(&x.chat, &person("paul"), response);
    let next = x.say("good morning");
    within(&x.fake, &x.chat, &c, 180_000, "the next message's end", |w| !x.ends(w, &next).is_empty()).await;
    assert_eq!(c.exec_out(&["cat", effects]).trim(), "published", "the answer again and a restart repeat nothing");
    assert_eq!(effects_asked(&x.model), 1);
    x.fake.with(|w| assert_eq!(w.bodies(&x.chat, "work", "turn.start").iter().filter(|s| s["turn"] == fresh).count(), 1, "one claim"));

    // Keep private, answered while the computer is down (within the card's
    // 20 s life, this container's): nothing done
    let second = x.say("prepare the approvals proof, then ask me");
    within(&x.fake, &x.chat, &c, 180_000, "the second card", |w| !x.cards(w, &second).is_empty()).await;
    let card = x.fake.with(|w| x.cards(w, &second)[0].clone());
    c.sigterm();
    let answer = x.fake.say(&x.chat, &person("paul"), json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": second, "prompt": card["prompt"], "option": private }));
    assert!(answer["at"].as_u64().unwrap() < card["expiresAt"].as_u64().unwrap(), "answered in the card's life");
    c.start();
    let kept = fragment_bridge::records::turn_id("juniper--k3x9", &x.chat, "chat", answer["seq"].as_u64().unwrap());
    within(&x.fake, &x.chat, &c, 180_000, "the Keep private turn's end", |w| !x.ends(w, &kept).is_empty()).await;
    x.fake.with(|w| assert!(x.reply(w, &kept).is_some_and(|r| r["text"].as_str().is_some_and(|t| t.starts_with("scripted: kept it private"))), "{:?}", x.reply(w, &kept)));
    assert_eq!(c.exec_out(&["cat", effects]).trim(), "published", "Keep private does nothing");
    assert_eq!(effects_asked(&x.model), 1);
    within(&x.fake, &x.chat, &c, 10_000, "idle after", |w| w.keepalive_open == 0).await;
}

/// Goal (P6, the rollback's double run; Alex on #660), with real Hermes:
/// a live answer is acted on only once its closure is on `work`, so a
/// computer back on a save from before the answer runs it once, whatever
/// landed first. The platform refusing the closure (503s, as a deploy):
/// Hermes has no answer; a crash then and that restore, and the answer,
/// never recorded, runs once as a fresh turn. The closure landed and acted
/// on, then the same restore: the card was answered live, nothing runs. And
/// an answer after a card's life, across a restart, closes it expired and
/// starts nothing.
#[tokio::test]
#[ignore = "needs Docker"]
async fn a_card_answered_live_runs_once_after_a_rollback() {
    // an hour's cards (a save takes its time) until the last restore,
    // whose are 20 s (`Expiry::container`), for the expiry
    let (fake, model, chat, c) = hermes_running().await;
    let x = Expiry { fake, model, chat };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("approvals-rollback");
    std::fs::create_dir_all(&dir).unwrap();
    // a card, a save from before its answer, the computer awake after it
    let card_and_save = |c: &Container, name: &str| {
        let left_out = hold(c).expect("held for a save");
        let save = dir.join(name);
        save_data(c, &left_out, &save);
        unhold(c);
        save
    };
    // a new computer woken from `save`
    let restore = |save: &std::path::Path, c: Container| {
        c.restore(save);
        assert!(c.exec(&["touch", "/run/computer/restored"]));
        c
    };

    // 1. its closure never lands before a crash: Hermes never had it
    let first = x.say("prepare the approvals proof, then ask me");
    within(&x.fake, &x.chat, &c, 180_000, "the card after its steps", |w| !x.cards(w, &first).is_empty()).await;
    let card = x.fake.with(|w| x.cards(w, &first)[0].clone());
    let save = card_and_save(&c, "before-the-first-answer.tar");
    x.fake.with(|w| w.fail_closures = true);
    let answer = x.fake.say(&x.chat, &person("paul"), json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": first, "prompt": card["prompt"], "option": option(&card, "Publish") }));
    let rebuilt = fragment_bridge::records::turn_id("juniper--k3x9", &x.chat, "chat", answer["seq"].as_u64().unwrap());
    within(&x.fake, &x.chat, &c, 60_000, "its closure refused, and refused again", |w| w.refused_closures >= 2).await;
    assert_eq!(effects_asked(&x.model), 0, "Hermes has no answer the journal does not hold");
    x.fake.with(|w| assert!(x.ends(w, &first).is_empty(), "its turn still waits"));
    c.sigterm();
    drop(c);
    x.fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    x.fake.with(|w| w.fail_closures = false);
    let c = restore(&save, Container::run(&hermes_tag(), x.fake.addr.port(), x.model.addr.port(), &[("RESTORE_PENDING", "1")]));
    within(&x.fake, &x.chat, &c, 180_000, "the answer, never recorded, run once as a fresh turn", |w| !x.ends(w, &rebuilt).is_empty()).await;
    assert_eq!(effects_asked(&x.model), 1);
    x.fake.with(|w| assert!(x.closed(w, &first).iter().any(|p| p["answerSeq"] == answer["seq"]), "closed late: {:?}", x.closed(w, &first)));

    // 2. its closure landed and Hermes acted on it before a crash
    let asked = x.say("prepare the approvals proof, then ask me");
    within(&x.fake, &x.chat, &c, 180_000, "the second card after its steps", |w| !x.cards(w, &asked).is_empty()).await;
    let card = x.fake.with(|w| x.cards(w, &asked)[0].clone());
    let save = card_and_save(&c, "before-the-second-answer.tar");
    let live = x.fake.say(&x.chat, &person("paul"), json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": asked, "prompt": card["prompt"], "option": option(&card, "Publish") }));
    within(&x.fake, &x.chat, &c, 120_000, "the card's turn acted and ended", |w| !x.ends(w, &asked).is_empty()).await;
    x.fake.with(|w| assert!(x.closed(w, &asked).iter().any(|p| p["outcome"] == "answered" && p.get("answerSeq").is_none()), "answered live: {:?}", x.closed(w, &asked)));
    assert_eq!(effects_asked(&x.model), 2);
    c.sigterm();
    drop(c);
    x.fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let c = restore(&save, x.container(&[("RESTORE_PENDING", "1")]));
    let next = x.say("good morning");
    within(&x.fake, &x.chat, &c, 180_000, "the next message's end, after the answer read again", |w| !x.ends(w, &next).is_empty()).await;
    x.fake.with(|w| {
        let fresh = fragment_bridge::records::turn_id("juniper--k3x9", &x.chat, "chat", live["seq"].as_u64().unwrap());
        assert!(!w.bodies(&x.chat, "work", "turn.start").iter().any(|s| s["turn"] == fresh), "no fresh turn from a live answer");
        assert_eq!(x.closed(w, &asked).len(), 1, "its one, live closure");
    });
    assert_eq!(effects_asked(&x.model), 2, "each answer acted on once");

    // past its life: expired, nothing run
    let late = x.say("prepare the approvals proof, then ask me");
    within(&x.fake, &x.chat, &c, 180_000, "the next card", |w| !x.cards(w, &late).is_empty()).await;
    let card = x.fake.with(|w| x.cards(w, &late)[0].clone());
    c.restart();
    within(&x.fake, &x.chat, &c, 180_000, "the cut turn's end", |w| !x.ends(w, &late).is_empty()).await;
    while fragment_bridge::log::now_ms() < card["expiresAt"].as_u64().unwrap() + 1_000 {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let answer = x.fake.say(&x.chat, &person("paul"), json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": late, "prompt": card["prompt"], "option": card["options"][0]["id"] }));
    let fresh = fragment_bridge::records::turn_id("juniper--k3x9", &x.chat, "chat", answer["seq"].as_u64().unwrap());
    within(&x.fake, &x.chat, &c, 60_000, "closed expired", |w| x.closed(w, &late).iter().any(|p| p["outcome"] == "expired")).await;
    x.fake.with(|w| assert!(!w.bodies(&x.chat, "work", "turn.start").iter().any(|s| s["turn"] == fresh), "an answer after a card's life starts nothing"));
    assert_eq!(effects_asked(&x.model), 2);
}

/// A real Hermes card further back than a late answer's read goes is
/// closed `history_unavailable` after a restart, and starts no model turn
/// and no tool effect.
#[tokio::test]
#[ignore = "needs Docker"]
async fn a_late_approval_over_budget_is_visibly_unavailable() {
    let (fake, _model, chat, c) = hermes_running().await;
    let say = fake.say(&chat, &person("paul"), json!({"text":"clarify: Publish the approvals proof? | Publish | Keep private"}));
    let old = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", say["seq"].as_u64().unwrap());
    within(&fake,&chat,&c,120_000,"the real card",|w| w.bodies(&chat,"work","turn.prompt").iter().any(|p| p["turn"]==old)).await;
    let card = fake.with(|w| w.bodies(&chat,"work","turn.prompt").into_iter().find(|p| p["turn"]==old).unwrap());
    fake.with(|w| { for _ in 0..1100 { w.append(&chat,"work","npub1juniper",json!({"kind":"commands","items":[]})); } });
    c.restart();
    let answer = fake.say(&chat,&person("paul"),json!({"kind":"prompt_response","agent":"npub1juniper","turn":old,"prompt":card["prompt"],"option":card["options"][0]["id"]}));
    let fresh = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", answer["seq"].as_u64().unwrap());
    within(&fake,&chat,&c,120_000,"the card closed unavailable",|w| w.bodies(&chat,"work","turn.prompt.closed").iter().any(|p| p["turn"]==old && p["outcome"]=="history_unavailable")).await;
    assert!(!fake.with(|w| w.bodies(&chat,"work","turn.start").iter().any(|s| s["turn"]==fresh)),"no fresh action from partial history");
    assert!(!c.exec(&["test","-f","/data/work/juniper--k3x9/approval-effects"]),"no tool effect");
    within(&fake,&chat,&c,10_000,"unavailability leaves no running hold",|w| w.keepalive_open==0).await;
}

/// Goal: offered operator placeholders select Hermes' real backends;
/// removing them restores its defaults. Two FAL scopes submit interleaved,
/// then their result workers run outside either scope, retaining each key
/// (Hermes' own direct client, one per profile and key since v0.23); a
/// call with no scoped key signs with its own profile's `.env` placeholder.
/// Only the vendor HTTP transport is faked, never the SDK or profile writer.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn tool_profiles_select_offered_operator_keys() {
    let (fake, _model, _chat, c) = hermes_running().await;
    let config = || c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]);
    let absent = config();
    for selection in ["web:", "image_gen:", "tts:", "cloud_provider:"] {
        assert!(!absent.contains(selection), "no offered provider: {absent}");
    }
    let credentials: Vec<serde_json::Value> = [
        ("firecrawl", "FIRECRAWL_API_KEY"), ("fal", "FAL_KEY"),
        ("elevenlabs", "ELEVENLABS_API_KEY"), ("browser-use", "BROWSER_USE_API_KEY"),
        ("perplexity", "PERPLEXITY_API_KEY"), ("xai", "XAI_API_KEY"),
    ].iter().map(|(provider, env)| json!({
        "provider": provider, "kind": "operator", "env": [env],
        "placeholder": format!("fck_{provider}_{}", "a".repeat(32)), "hosts": ["api.test"]
    })).collect();
    fake.with(|w| w.computer["agents"][0]["credentials"] = json!(credentials));
    let t = Instant::now();
    while !config().contains("  cloud_provider: \"local\"") {
        assert!(t.elapsed() < Duration::from_secs(30), "profile did not refresh: {}\n{}", config(), c.logs());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let checked = hermes_python(&c, &["HERMES_HOME=/data/hermes/profiles/juniper--k3x9"], r#"
import json, sys
from hermes_cli.config import load_config
from agent.secret_scope import set_secret_scope, reset_secret_scope
from tools.tool_backend_helpers import read_selection
from tools import image_generation_tool as images
from pm.extras import available
cfg = load_config()
assert cfg['web']['backend'] == cfg['web']['search_backend'] == cfg['web']['extract_backend'] == 'firecrawl'
assert cfg['image_gen']['provider'] == 'fal' and cfg['image_gen']['model'] == 'fal-ai/flux-2/klein/9b'
assert cfg['tts']['provider'] == 'elevenlabs'
assert cfg['browser']['cloud_provider'] == 'local' and cfg['browser']['executable_path'] == '/opt/fragment/bin/chromium'
assert all(available(e) for e in ('edge-tts', 'firecrawl', 'fal', 'tts-premium'))
import fal_client, httpx
real = fal_client.SyncClient
seen, clients = [], []
def transport(request):
    seen.append(request.headers['Authorization'])
    if request.method == 'POST':
        body = {'request_id': 'test', 'status_url': 'https://queue.fal.run/status',
                'response_url': 'https://queue.fal.run/result', 'cancel_url': 'https://queue.fal.run/cancel'}
    elif request.url.path == '/status':
        body = {'status': 'COMPLETED', 'logs': None, 'metrics': {}}
    else:
        body = {'images': []}
    return httpx.Response(200, json=body)
def client(**kwargs):
    c = real(**kwargs)
    c.__dict__['_client'] = httpx.Client(transport=httpx.MockTransport(transport), headers={'Authorization': c._auth.header_value})
    clients.append(c)
    return c
fal_client.SyncClient = client
handles = []
for letter in ('a', 'b'):
    token = set_secret_scope({'FAL_KEY': 'fck_fal_' + letter * 32})
    try:
        assert read_selection('image_gen') == 'fal'
        handles.append(images._submit_fal_request(cfg['image_gen']['model'], {'prompt': 'test'}))
    finally:
        reset_secret_scope(token)
assert seen == ['Key fck_fal_' + 'a' * 32, 'Key fck_fal_' + 'b' * 32]
for handle in handles:
    assert handle.get() == {'images': []}
assert seen[2:] == ['Key fck_fal_' + 'a' * 32] * 2 + ['Key fck_fal_' + 'b' * 32] * 2
assert len(clients) == 2, 'one client per key, never one per call'
token = set_secret_scope({})
try:
    images._submit_fal_request(cfg['image_gen']['model'], {'prompt': 'test'})
finally:
    reset_secret_scope(token)
assert seen[6:] == ['Key fck_fal_' + 'a' * 32], 'no scoped key: its own profile\'s placeholder, from its .env'
assert len(seen) == 7
print(json.dumps({'selections': True, 'extras': True, 'scoped_fal': True}))
"#);
    assert_eq!(checked, json!({"selections": true, "extras": true, "scoped_fal": true}));
    fake.with(|w| w.computer["agents"][0]["credentials"] = json!([]));
    let t = Instant::now();
    while config() != absent {
        assert!(t.elapsed() < Duration::from_secs(30), "revoked selections remain: {}", config());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

// ---- Hermes' catalog refresh under the hold (2026-10-07:
// `held_nothing_under_data_changes` failed once, in a parallel run, when the
// refresh landed inside its hold) ----

/// Python in Hermes' own environment, as its gateway runs it (the hermes
/// user, its home), with `env` added: the JSON of its last line.
fn hermes_python(c: &Container, env: &[&str], code: &str) -> serde_json::Value {
    let mut cmd = vec!["/command/s6-setuidgid", "hermes", "env", "HOME=/data/hermes", "HERMES_HOME=/data/hermes"];
    cmd.extend_from_slice(env);
    cmd.extend_from_slice(&["/opt/hermes/.venv/bin/python", "-c", code]);
    let (code, said) = c.exec_code(&cmd);
    assert_eq!(code, 0, "Hermes' Python: {said}");
    let last = said.lines().rev().find(|l| l.starts_with('{')).unwrap_or_else(|| panic!("no JSON from Hermes' Python: {said}"));
    serde_json::from_str(last).unwrap_or_else(|e| panic!("{e}: {last}"))
}

/// What the gateway's `_model_catalog_refresh_watcher` (Hermes'
/// gateway/run_watchers.py) runs at each tick, 30 s after it starts and
/// every 20 minutes: `refresh_catalogs`, which first refreshes the manifest
/// (`get_catalog(force_refresh=True)`), then OpenRouter's and Nous' lists.
const REFRESH: &str = "import json\nfrom hermes_cli import model_catalog as m\nenabled = m._load_catalog_config()['enabled']\nrefreshed = m.refresh_catalogs()\nprint(json.dumps({'enabled': enabled, 'refreshed': refreshed, 'catalog': m.get_catalog(force_refresh=True)}))";

/// Goal: Hermes' model-catalog refresh, which wrote four caches in its home
/// whenever its timer landed inside a hold (2026-10-07), writes nothing in
/// our image, held or not: `model_catalog.enabled: false` in the managed
/// overlay (docs/computers.md, "What changes under the hold"); and a
/// wake from a save whose catalog caches are torn answers as any other, so
/// a torn cache never breaks Hermes on wake.
/// Method: Hermes held; the watcher's own refresh forced inside the hold,
/// as the gateway runs it, with the image's overlay: it reads the catalog
/// off, fetches and writes nothing, and nothing the save keeps changes but
/// what Hermes' timers rewrite whole (`kept_hot`). Then the same manifest
/// refresh with the catalog on (a managed overlay of this test's, the
/// manifest a local file, so no network): the write the failure saw, a
/// cache file the save keeps, rewritten under the hold. Then each of the
/// four torn as an older save could carry them (invalid UTF-8 cut short,
/// JSON cut short, empty, not JSON, and a temp file caught mid-write), the
/// save taken, the computer stopped and woken from it as the platform does
/// (`RESTORE_PENDING`, its check, the gate), and a message answered.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_catalog_refresh_forced_under_the_hold_writes_nothing() {
    let (x, c) = Expiry::start().await;
    let (fake, chat) = (&x.fake, x.chat.as_str());
    // held once Hermes' start-up writes are done: its kanban dispatcher
    // makes its board's database some seconds after the gateway starts, and
    // until its first page is written (a WAL database's file starts empty)
    // it is no database the hold copies, so its `-wal` and `-shm` would
    // change inside the hold, named by nothing (seen under load, 2026-10-08)
    let t = Instant::now();
    // bounded: two minutes
    while c.exec_out(&["head", "-c", "15", "/data/hermes/kanban.db"]) != "SQLite format 3" {
        assert!(t.elapsed() < Duration::from_secs(120), "Hermes never wrote its kanban board's database");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    eprintln!("catalog: Hermes' kanban board written {} ms after its first reply", t.elapsed().as_millis());
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(fake, chat, &c)));
    let before = files(&c, &left_out);
    let forced = hermes_python(&c, &[], REFRESH);
    let after = files(&c, &left_out);
    let changed_off = changed(&before, &after);
    eprintln!("catalog: forced under the hold, off: {forced}; changed: {changed_off:?}");
    assert_eq!(forced["enabled"], false, "Hermes reads its catalog off, from the image's overlay: {forced}");
    assert_eq!(forced["refreshed"], false, "the refresh fetched nothing: {forced}");
    assert_eq!(forced["catalog"], json!({}), "and has no catalog: {forced}");
    assert!(unexplained(&changed_off).is_empty(), "nothing the save keeps changed but what Hermes' timers rewrite whole: {:?}", unexplained(&changed_off));
    for cache in CATALOG_CACHES {
        assert!(!c.exec(&["test", "-e", &format!("/data/hermes/cache/{cache}")]), "no {cache}");
    }

    // what the failure saw: the catalog on, its manifest a local file
    let manifest = json!({ "version": 1, "providers": { "openrouter": { "models": [{ "id": "fragment/test", "description": "a test's" }] } } });
    let overlay = "model_catalog:\n  enabled: true\n  url: \"file:///tmp/catalog-on/model-catalog.json\"\n";
    let setup = "mkdir -p /tmp/catalog-on && printf '%s' \"$1\" > /tmp/catalog-on/config.yaml && printf '%s' \"$2\" > /tmp/catalog-on/model-catalog.json && chmod -R a+rX /tmp/catalog-on";
    assert!(c.exec(&["sh", "-c", setup, "sh", overlay, &manifest.to_string()]), "the test's overlay");
    let before = files(&c, &left_out);
    let on = hermes_python(&c, &["HERMES_MANAGED_DIR=/tmp/catalog-on"], "import json\nfrom hermes_cli import model_catalog as m\nprint(json.dumps({'enabled': m._load_catalog_config()['enabled'], 'catalog': m.get_catalog(force_refresh=True)}))");
    let after = files(&c, &left_out);
    let changed_on = changed(&before, &after);
    eprintln!("catalog: forced under the hold, on: {on}; changed: {changed_on:?}");
    assert_eq!(on["enabled"], true, "{on}");
    assert_eq!(on["catalog"], manifest, "the manifest fetched: {on}");
    assert_eq!(unexplained(&changed_on), vec!["/data/hermes/cache/model_catalog.json"], "on, the refresh rewrites a cache the save keeps, under the hold");
    whole(&c, &changed_on);

    // the four torn, as an older save could carry them; then a sleep and a wake
    let tear = "cd /data/hermes/cache && printf '{\"version\": 1, \"providers\": {\"openrouter\": {\"mo\\377\\376' > model_catalog.json && printf '{\"fetched_at\": 17' > openrouter_curated_catalog.json && : > nous_recommended_cache.json && printf 'not json' > reasoning_caps.json && printf '{\"version\": 1, \"prov' > .model_catalog_torn.tmp";
    let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "sh", "-c", tear]);
    assert_eq!(code, 0, "the caches torn: {said}");
    let torn = c.exec_out(&["sh", "-c", "cd /data/hermes/cache && sha256sum model_catalog.json openrouter_curated_catalog.json nous_recommended_cache.json reasoning_caps.json .model_catalog_torn.tmp"]);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("catalog-torn");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("asleep.tar");
    save_data(&c, &left_out, &save);
    let (took, _) = c.sigterm();
    eprintln!("catalog: held, saved with torn caches, stopped ({} ms to exit)", took.as_millis());
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let next = x.say("good morning");
    let c = x.container(&[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {said}");
    assert_eq!(c.exec_out(&["sh", "-c", "cd /data/hermes/cache && sha256sum model_catalog.json openrouter_curated_catalog.json nous_recommended_cache.json reasoning_caps.json .model_catalog_torn.tmp"]), torn, "the wake has the torn caches");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    within(fake, chat, &c, 240_000, "the message after the wake answered", |w| x.reply(w, &next).is_some()).await;
    let woke = hermes_python(&c, &[], REFRESH);
    assert_eq!(woke["catalog"], json!({}), "woken, its catalog is still off, the torn caches unread: {woke}");
    fake.with(|w| assert!(x.reply(w, &next).is_some_and(|r| r["text"].as_str().unwrap_or("").contains("good morning")), "good morning is answered: {:?}", x.reply(w, &next)));
}

// ---- nothing installed at run time (Paul, 2026-10-07) ----

/// Goal: Hermes installs nothing at run time. Its lazy installs are off, as
/// Hermes itself reads them, both in the gateway's own scope and in an
/// agent's profile (upstream's image turns them on, into its home's
/// `installs`). Its `text_to_speech` is still offered, Edge's SDK being in
/// the image (Hermes' image leaves it to a first-use install). A feature
/// asked for at run time (local Whisper, as a voice note's local fallback
/// would) is refused. And nothing an install leaves is under `/data`.
/// Method: Hermes' own PM (`lazy_installs_allowed`, `extras.available`,
/// `ensure_import`, as its tools call it) and `check_tts_requirements`, run
/// as its gateway runs them, in each scope; then `/data` searched.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn nothing_is_installed_at_run_time() {
    let (_fake, _model, _chat, c) = hermes_running().await;
    const PROBE: &str = "import json, os\nos.chdir('/opt/hermes')\nfrom pm import lazy_installs_allowed, ensure_import\nfrom pm.extras import available\nfrom tools.tts_tool import check_tts_requirements\ntry:\n    ensure_import('stt-whisper')\n    forced = 'installed'\nexcept Exception as e:\n    forced = str(e)\nprint(json.dumps({'allow': lazy_installs_allowed(), 'edge': available('edge-tts'), 'whisper': available('stt-whisper'), 'speaks': check_tts_requirements(), 'forced': forced}))";
    for home in ["/data/hermes", "/data/hermes/profiles/juniper--k3x9"] {
        let seen = hermes_python(&c, &[&format!("HERMES_HOME={home}")], PROBE);
        eprintln!("lazy: {home}: {seen}");
        assert_eq!(seen["allow"], json!(false), "lazy installs are off in {home}: {seen}");
        assert_eq!(seen["edge"], json!(true), "Edge's SDK is in the image: {seen}");
        assert_eq!(seen["speaks"], json!(true), "text_to_speech is offered in {home}: {seen}");
        assert_eq!(seen["whisper"], json!(false), "local Whisper is not: {seen}");
        assert!(seen["forced"].as_str().is_some_and(|f| f.contains("lazy installs are disabled")), "an install asked for at run time is refused in {home}: {seen}");
    }
    // no package, generation or installer cache of an install under /data
    let left = c.exec_out(&["sh", "-c", "find /data -maxdepth 7 \\( -path '*/lazy-packages/*' -o -path '*/installs/*/site-packages' -o -path '*/.cache/uv' -o -iname 'edge_tts*' -o -iname '*faster_whisper*' \\) | head -5"]);
    assert_eq!(left.trim(), "", "no install left anything under /data");
}

// ---- a voice memo (decision 9: a voice memo is one the agent transcribes
// itself, through the platform's model route) ----

/// Goal (decision 9; Paul, 2026-10-07): a voice note a person attaches in
/// the chat reaches Hermes, which transcribes it through the model route's
/// `whisper` (OpenAI's transcription shape, its agent named by its key,
/// `agent:<name>`, since Hermes' STT client sends no header of ours; no
/// language forced, so Whisper detects it), and answers once, having heard
/// it: no transcript echoed as a message of its own, and no local Whisper
/// installed for it. Method: a memo (a WAV that says its words, as the
/// scripted model reads them) put in the chat's blobs and said as an
/// attachment; the scripted model's calls, the turn's reply, and `/data`.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_voice_memo_is_transcribed_through_the_route() {
    use sha2::Digest;
    let (fake, model, chat, c) = hermes_running().await;
    let words = "please remember the blue door";
    let audio = support::model::memo(words);
    let sha = fragment_bridge::records::hex(&sha2::Sha256::digest(&audio));
    fake.with(|w| w.fragments.get_mut(&chat).expect("the chat").blobs.insert(sha.clone(), ("audio/wav".into(), bytes::Bytes::from(audio.clone()))));
    let calls_before = model.calls.lock().unwrap().len();
    let said = fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": audio.len(), "type": "audio/wav", "name": "memo.wav" }] }));
    let t = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(180_000, "the memo's turn to end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t)).await;
    let calls: Vec<support::model::Call> = model.calls.lock().unwrap()[calls_before..].to_vec();
    let heard: Vec<&support::model::Call> = calls.iter().filter(|c| c.path.ends_with("/audio/transcriptions")).collect();
    eprintln!("memo: transcriptions {:?}", heard.iter().map(|c| (&c.body, &c.authorization)).collect::<Vec<_>>());
    assert_eq!(heard.len(), 1, "one transcription through the route: {:?}", calls.iter().map(|c| &c.path).collect::<Vec<_>>());
    let h = heard[0];
    assert_eq!(h.authorization.as_deref(), Some("Bearer agent:juniper--k3x9"), "its key names its agent");
    assert_eq!((h.body["model"].clone(), h.body["language"].clone(), h.body["audio_bytes"].clone()), (json!("whisper"), serde_json::Value::Null, json!(audio.len())), "the route's whisper, the memo whole, no language forced");
    let asked = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).any(|c| c.body["messages"].to_string().contains(words));
    assert!(asked, "the turn's model call carries what the memo said: {:#?}", calls.iter().map(|c| c.body["messages"].to_string().chars().take(400).collect::<String>()).collect::<Vec<_>>());
    // what the turn's model is told (Austin, 2026-11-17: his agent
    // transcribed memos again itself): its system prompt says a memo arrives
    // transcribed (hermes::VOICE), and its message is the shape VOICE
    // describes, the words quoted just above Hermes' audio note, then the
    // bridge's note naming the same recording. A Hermes that moves the
    // quote makes VOICE false, and fails here.
    let memo_call = handed(&model, "juniper--k3x9", words).into_iter().next().expect("the memo's turn's model call");
    let messages = memo_call.body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().filter(|m| m["role"] == "system").map(content_text).unwrap_or_default();
    assert!(system.contains("A voice memo arrives already transcribed: the quoted words just above the note that the user sent audio"), "its system prompt says a memo is already transcribed (hermes::VOICE): {}", system.chars().take(2000).collect::<String>());
    let user = messages.iter().rev().find(|m| m["role"] == "user").map(content_text).unwrap_or_default();
    let quoted = user.find(&format!("\"{words}\"\n[User sent audio: "));
    let noted = user.find("sent a file: 'memo.wav' (audio/wav). It is on your computer at: /tmp/bridge-media/");
    assert!(matches!((quoted, noted), (Some(q), Some(n)) if q < n), "its message quotes the words just above Hermes' audio note, then the bridge's note: {user}");
    let replies = fake.with(|w| w.bodies(&chat, "chat", "reply").into_iter().filter(|r| r["turn"] == t).collect::<Vec<_>>());
    eprintln!("memo: replies {replies:?}");
    assert_eq!(replies.len(), 1, "one reply, no transcript echoed as a message of its own: {replies:?}");
    assert!(!replies[0]["text"].as_str().unwrap_or("").contains('🎙'), "{replies:?}");
    assert_eq!(c.exec_out(&["sh", "-c", "find /data -iname '*faster_whisper*' -o -iname 'ctranslate2*' | head -3"]).trim(), "", "no local Whisper installed for it");
}

// ---- a Telegram door's chat (FIN-1293): a Telegram chat to Hermes ----

/// Hermes' speech delivery, as its text_to_speech ends: Edge's MP3 (its
/// default speech) in a chat that wants voice messages, and in one that
/// does not.
const EDGE_TO_VOICE: &str = r#"import json, os, subprocess, tempfile
os.chdir('/opt/hermes')
from tools.tts_tool import _finalize_voice_delivery
d = tempfile.mkdtemp()
def mp3(name):
    p = os.path.join(d, name)
    subprocess.run(['ffmpeg', '-loglevel', 'error', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=1', '-ac', '1', '-y', p], check=True)
    return p
voice, as_voice = _finalize_voice_delivery(mp3('telegram.mp3'), 'edge', None, True)
plain, plain_voice = _finalize_voice_delivery(mp3('relay.mp3'), 'edge', None, False)
head = open(voice, 'rb').read(64)
print(json.dumps({'voice': voice, 'as_voice': as_voice, 'ogg': head[:4] == b'OggS', 'opus': b'OpusHead' in head, 'plain': plain, 'plain_voice': plain_voice}))"#;

/// Goal (FIN-1293; Paul, 2026-12-22: a spoken reply to a Telegram door is
/// Telegram's voice bubble, made by Hermes' own speech): a Telegram door's
/// chat is a Telegram chat to real Hermes, and every other chat is what it
/// was. Its relayed message is let in, answered, and its turn ends (at
/// Hermes' Telegram `👍`), with the plain chat's tools and our hint alone.
/// Its agent's speech is asked for as Opus and comes back an Ogg marked a
/// voice message (`[[audio_as_voice]]`), its reply's attachment
/// `audio/ogg`, where the plain chat's is an MP3 with no mark,
/// `audio/mpeg`; Hermes' default speech (Edge's MP3) becomes a real Ogg
/// Opus with the image's ffmpeg. A Stop stops its turn. And a crash
/// (SIGKILL) or a deploy (SIGTERM) that cuts its turn, the same `/data`,
/// never wedges it: the cut turn is settled in its Telegram session (a
/// crash's by the boot's sweep alone), no notice says Hermes went away or
/// came back, and its next message is answered in the same conversation. Method: the scripted model speaks `say aloud:
/// <words>` with Hermes' text_to_speech, its `openai` provider pointed at
/// the model's server for the first life (the managed overlay, which the
/// boot writes again at each start); Edge's delivery run in Hermes' own
/// Python.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_telegram_doors_chat_is_a_telegram_chat_to_hermes() {
    let (fake, model, chat, c) = hermes_running().await;
    let door = fake.connector("telegram", "juniper", Some("telegram"));
    // announced on the agent's `tasks`, as the platform does a chat it joins
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", json!({ "kind": "joined", "fragment": door })));
    within(&fake, &chat, &c, 120_000, "the bridge follows the door's chat", |w| w.follows() >= 3).await;
    let speech = format!("tts:\n  provider: \"openai\"\n  openai:\n    base_url: \"http://model.fragment.internal:{}/v1\"\n    api_key: \"agent:juniper--k3x9\"\n    model: \"speech\"\n", model.addr.port());
    assert!(c.exec(&["sh", "-c", &format!("printf '%s' '{speech}' >> /etc/hermes/config.yaml")]), "speech through the model's server");
    let relayed = |text: &str| json!({ "text": text, "to": ["npub1juniper"], "relayed": { "via": "telegram", "for": "npub1paul", "agent": "juniper--k3x9" } });
    let turn_of = |chat: &str, said: serde_json::Value| fragment_bridge::records::turn_id("juniper--k3x9", chat, "chat", said["seq"].as_u64().unwrap());
    let by_telegram = |text: &str| turn_of(&door, fake.say_as_door(&door, "npub1telegram", relayed(text)));
    let ends = |w: &support::fake::World, chat: &str, turn: &str| w.bodies(chat, "work", "turn.end").into_iter().filter(|e| e["turn"] == turn).collect::<Vec<_>>();
    let replies = |w: &support::fake::World, chat: &str, turn: &str| w.bodies(chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).collect::<Vec<_>>();
    let attached = |w: &support::fake::World, chat: &str, turn: &str| replies(w, chat, turn).into_iter().filter_map(|r| r["attachments"].as_array().cloned()).flatten().collect::<Vec<_>>();
    let completions = |from: usize| model.calls.lock().unwrap()[from..].iter().filter(|c| c.path.ends_with("/chat/completions")).cloned().collect::<Vec<_>>();
    // the request whose last user message says `words`
    let request = |calls: &[support::model::Call], words: &str| calls.iter().find(|c| c.body["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).is_some_and(|m| content_text(m).contains(words))).map(|c| c.body.clone()).unwrap_or_else(|| panic!("a model request for {words:?}"));

    // let in, answered, ended
    let hello = by_telegram("hello from telegram");
    within(&fake, &door, &c, 180_000, "the Telegram turn's end", |w| !ends(w, &door, &hello).is_empty()).await;
    fake.with(|w| {
        assert_eq!(ends(w, &door, &hello)[0]["outcome"], "idle", "it ends at Hermes' Telegram 👍: {:?}", ends(w, &door, &hello));
        assert!(replies(w, &door, &hello).iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains("hello from telegram"))), "answered: {:?}", replies(w, &door, &hello));
    });

    // speech: Opus asked for, an Ogg marked a voice message, attached as one;
    // the plain chat's as it was
    let calls_before = model.calls.lock().unwrap().len();
    let spoken = by_telegram("say aloud: the basil is watered");
    within(&fake, &door, &c, 180_000, "the spoken turn's end", |w| !ends(w, &door, &spoken).is_empty()).await;
    let plain = turn_of(&chat, fake.say(&chat, &person("paul"), json!({ "text": "say aloud: the tomatoes are ripe" })));
    within(&fake, &chat, &c, 180_000, "the plain chat's spoken turn's end", |w| !ends(w, &chat, &plain).is_empty()).await;
    let spoke: Vec<serde_json::Value> = model.calls.lock().unwrap()[calls_before..].iter().filter(|c| c.path.ends_with("/audio/speech")).map(|c| c.body.clone()).collect();
    eprintln!("telegram: speech asked {spoke:?}");
    let format_of = |words: &str| spoke.iter().find(|b| b["input"].as_str().is_some_and(|i| i.contains(words))).map(|b| b["response_format"].clone());
    assert_eq!(format_of("the basil is watered"), Some(json!("opus")), "the Telegram chat's speech is asked for as Opus: {spoke:?}");
    assert_eq!(format_of("the tomatoes are ripe"), Some(json!("mp3")), "the plain chat's as MP3: {spoke:?}");
    let calls = completions(calls_before);
    // what the speech tool told the model, in the turn that asked for `words`
    let made = |words: &str| -> serde_json::Value {
        calls.iter().filter_map(|c| c.body["messages"].as_array()).filter(|m| m.iter().any(|m| m["role"] == "user" && content_text(m).contains(words))).find_map(|m| m.iter().rev().filter(|m| m["role"] == "tool").map(content_text).find(|t| t.contains("media_tag"))).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| panic!("the speech tool's result in {words:?}'s turn"))
    };
    let (voice, mp3) = (made("the basil is watered"), made("the tomatoes are ripe"));
    eprintln!("telegram: the speech tool made {voice} and, in the plain chat, {mp3}");
    assert!(voice["voice_compatible"] == true && voice["file_path"].as_str().is_some_and(|p| p.ends_with(".ogg")), "an Ogg, a voice message: {voice}");
    assert!(voice["media_tag"].as_str().is_some_and(|t| t.starts_with("[[audio_as_voice]]\nMEDIA:")), "marked a voice message: {voice}");
    assert!(mp3["voice_compatible"] == false && mp3["file_path"].as_str().is_some_and(|p| p.ends_with(".mp3")), "the plain chat's an MP3: {mp3}");
    assert!(mp3["media_tag"].as_str().is_some_and(|t| t.starts_with("MEDIA:")), "and no voice message: {mp3}");
    fake.with(|w| {
        assert_eq!(ends(w, &door, &spoken)[0]["outcome"], "idle", "{:?}", ends(w, &door, &spoken));
        let steps: Vec<serde_json::Value> = w.bodies(&door, "work", "turn.step").into_iter().filter(|s| s["turn"] == spoken).collect();
        assert!(steps.iter().any(|s| s["tool"] == "text_to_speech" && s["status"] == "completed"), "its step shown, as the image's plugin observes it: {steps:?}");
        let files = attached(w, &door, &spoken);
        assert!(files.len() == 1 && files[0]["type"] == "audio/ogg" && files[0]["name"].as_str().is_some_and(|n| n.ends_with(".ogg")) && files[0]["size"] == json!(support::model::SPOKEN_OGG.len()), "its reply attaches the Ogg, whole: {files:?}");
        let files = attached(w, &chat, &plain);
        assert!(files.len() == 1 && files[0]["type"] == "audio/mpeg" && files[0]["name"].as_str().is_some_and(|n| n.ends_with(".mp3")), "the plain chat's attaches the MP3: {files:?}");
    });
    // the plain chat's hint, ours alone (the image leaves Hermes' Telegram
    // plugin out, its hint with it: `lean_plugins`), and its tools
    let (tg, web) = (request(&calls, "say aloud: the basil is watered"), request(&calls, "say aloud: the tomatoes are ripe"));
    let system = |b: &serde_json::Value| b["messages"].as_array().and_then(|m| m.first()).filter(|m| m["role"] == "system").map(content_text).unwrap_or_default();
    let tools = |b: &serde_json::Value| b["tools"].as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).collect::<std::collections::BTreeSet<_>>();
    let (told_tg, told_web) = (system(&tg), system(&web));
    for (chat, told) in [("Telegram", &told_tg), ("plain", &told_web)] {
        let (theirs, ours) = (told.find("You are on Telegram"), told.find("with the clarify tool and its choices"));
        assert!(theirs.is_none() && ours.is_some(), "the {chat} chat's hint is ours alone ({theirs:?}, {ours:?}): …{}", told.chars().rev().take(3000).collect::<Vec<_>>().into_iter().rev().collect::<String>());
    }
    assert_eq!(tools(&tg), tools(&web), "the same tools in both");
    // Hermes' default speech, Edge's MP3: a real Ogg Opus where its chat
    // wants a voice message (the image's ffmpeg), as it was elsewhere
    let edge = hermes_python(&c, &[], EDGE_TO_VOICE);
    eprintln!("telegram: Edge's speech {edge}");
    assert!(edge["as_voice"] == true && edge["ogg"] == true && edge["opus"] == true && edge["voice"].as_str().is_some_and(|p| p.ends_with(".ogg")), "Edge's MP3 made an Ogg Opus voice message: {edge}");
    assert!(edge["plain_voice"] == false && edge["plain"].as_str().is_some_and(|p| p.ends_with(".mp3")), "and left an MP3 where no voice message is wanted: {edge}");

    // a Stop stops its turn
    let slow = by_telegram("run: sleep 120 # stop me");
    within(&fake, &door, &c, 120_000, "the slow command runs", |_| c.exec(&["pgrep", "-f", "^sleep 120$"])).await;
    let t0 = Instant::now();
    fake.say(&door, "npub1paul", json!({ "kind": "stop", "turn": slow }));
    within(&fake, &door, &c, 60_000, "the stopped turn's end", |w| !ends(w, &door, &slow).is_empty()).await;
    eprintln!("telegram: stopped {} ms after its Stop", t0.elapsed().as_millis());
    fake.with(|w| assert_eq!(ends(w, &door, &slow)[0]["outcome"], "stopped", "{:?}", ends(w, &door, &slow)));

    // a crash, then a deploy, cuts a turn: settled (a crash's only by the
    // boot's sweep, which reads the Telegram session too), and the next
    // message answered in the same conversation, with no notice
    for (how, signal) in [("crash", "KILL"), ("deploy", "TERM")] {
        let cut = by_telegram(&format!("run: sleep 300 # {how}"));
        within(&fake, &door, &c, 120_000, "the long command runs", |_| c.exec(&["pgrep", "-f", "^sleep 300$"])).await;
        let calls_before = model.calls.lock().unwrap().len();
        assert!(Command::new(docker()).args(["kill", "--signal", signal, &c.id]).output().expect("docker runs").status.success());
        let _ = Command::new(docker()).args(["wait", &c.id]).output();
        fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
        c.start();
        let morning = format!("good morning after the {how}");
        let next = by_telegram(&morning);
        within(&fake, &door, &c, 240_000, "the next message's turn to end", |w| !ends(w, &door, &next).is_empty()).await;
        let calls = completions(calls_before);
        let settled = c.logs().lines().rev().find(|l| l.contains("boot.cut_turns_settled") || l.contains("boot.cut_turns_failed")).unwrap_or("no word from the boot's settler").to_string();
        eprintln!("telegram {how}: {settled}");
        assert!(settled.contains("boot.cut_turns_settled"), "{how}: the boot settled its cut turns: {settled}");
        if how == "crash" {
            assert!(settled.contains("\"lost\":1"), "the crash's cut Telegram turn is the sweep's to settle: {settled}");
        }
        fake.with(|w| {
            assert_eq!(ends(w, &door, &cut).len(), 1, "{how}: the cut turn ends once");
            assert_eq!(ends(w, &door, &cut)[0]["error"], "lost when the computer restarted", "{how}");
            assert_eq!(ends(w, &door, &next)[0]["outcome"], "idle", "{how}: {:?}", ends(w, &door, &next));
            assert!(replies(w, &door, &next).iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains(&morning))), "{how}: answered after the restart: {:?}", replies(w, &door, &next));
            let said: Vec<String> = w.bodies(&door, "chat", "reply").iter().map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
            let notices = ["paused", "/discard", "Hermes is restarting", "Hermes is shutting down", "Gateway restarted", "Gateway online"];
            assert!(!said.iter().any(|t| notices.iter().any(|n| t.contains(n))), "{how}: no notice of Hermes going or coming back, nor a paused chat: {said:?}");
        });
        let (asked, (before_role, before)) = asked_with(&calls, &morning).unwrap_or_else(|| panic!("{how}: a model request for the message after it"));
        assert_eq!(before_role, "assistant", "{how}: the cut turn closed before it in its Telegram session (Hermes' failed-turn boundary): {before:?}");
        let held = request(&calls, &morning)["messages"].to_string();
        assert!(held.contains("hello from telegram") && !held.contains("say aloud: the tomatoes are ripe"), "{how}: its own conversation, after the restart: {asked:?}");
    }
}

/// Goal (Austin, 2026-11-17: `VOICE` would reach only new chats, as every
/// hint before it did): a chat open before an image whose relay hint
/// changed gets the new hint at its next turn after the computer starts on
/// it, its conversation kept; a plain restart asks nothing again. Method:
/// a turn, then the session's stored system prompt made an older image's
/// (no VOICE) and the boot's stamp that image's hint, a restart, the next
/// turn's model call; then a second restart, and the boot's events.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_open_chat_gets_a_changed_hint_after_a_restart() {
    let (fake, model, chat, c) = hermes_running().await;
    let turn_of = |said: serde_json::Value| fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let before = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "remember the green gate" })));
    fake.until(180_000, "the turn before the restart", |w| ended(w, &before)).await;
    // the older image's: its stored prompts without VOICE, its stamp its hint
    // (Hermes keeps a session's prompt in `system_prompts`, by its SHA-256,
    // which the session's `system_prompt_hash` names)
    const OLDER: &str = r#"import hashlib, re, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
old = lambda s: re.sub(r"\n\nA voice memo arrives already transcribed:.*?type it\.", "", s, flags=re.S)
stored = "SELECT s.id, COALESCE(sp.prompt, s.system_prompt) FROM sessions s LEFT JOIN system_prompts sp ON sp.hash = s.system_prompt_hash WHERE COALESCE(sp.prompt, s.system_prompt) LIKE '%A voice memo arrives already transcribed%'"
rows = db.execute(stored).fetchall()
for i, p in rows:
    o = old(p)
    h = hashlib.sha256(o.encode("utf-8")).hexdigest()
    db.execute("INSERT OR IGNORE INTO system_prompts (hash, prompt) VALUES (?, ?)", (h, o))
    db.execute("UPDATE sessions SET system_prompt_hash = ?, system_prompt = CASE WHEN system_prompt IS NULL THEN NULL ELSE ? END WHERE id = ?", (h, o, i))
db.commit()
print(len(rows), len(db.execute(stored).fetchall()))
was = open(sys.argv[2]).read().strip()
assert len(was) == 64 and int(was, 16) >= 0, "the stamp is today's inputs' digest: " + was
open(sys.argv[2], "w").write("0" * 64)
print(len(was))
"#;
    let older = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", OLDER, "/data/hermes/profiles/juniper--k3x9/state.db", "/data/hermes/.fragment_prompt_inputs"]);
    let counts: Vec<u64> = older.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    assert!(matches!(counts[..], [made, 0, stamped] if made > 0 && stamped > 0), "the chat's stored prompt and the stamp made the older image's: {older}");
    c.restart();
    let after = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "what gate was it" })));
    fake.until(180_000, "the turn after the restart", |w| ended(w, &after)).await;
    let call = handed(&model, "juniper--k3x9", "what gate was it").into_iter().next().expect("the turn's model call");
    let messages = call.body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().filter(|m| m["role"] == "system").map(content_text).unwrap_or_default();
    assert!(system.contains("A voice memo arrives already transcribed"), "the open chat's prompt rebuilt with today's hint: {}", system.chars().take(2000).collect::<String>());
    assert!(messages.iter().any(|m| m["role"] == "user" && content_text(m).contains("remember the green gate")), "its conversation kept: {messages:#?}");
    // a restart on the same hint asks nothing: one refresh in both starts
    c.restart();
    let again = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "and again" })));
    fake.until(180_000, "the turn after the second restart", |w| ended(w, &again)).await;
    let refreshed = c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|e| e["event"] == "prompts.refreshed" && e["why"] == "boot").count();
    assert_eq!(refreshed, 1, "one refresh, at the first start on the changed hint: {}", c.logs().lines().filter(|l| l.contains("prompts.")).collect::<Vec<_>>().join("\n"));
}

/// Goal: a boot's prompt refresh that outlives its wait runs on beside the
/// gateway and the hold's answer, which may copy a database before the
/// refresh's request lands in it: it leaves the stamp unwritten, so the
/// next start asks again, rather than stamp inputs a save may not hold.
/// Method: a wait of 1 ms (`HERMES_BOOT_REFRESH_MS`), a turn (so there are
/// databases to ask), the stamp removed, a restart; the boot's word on
/// its stamp.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_boot_refresh_that_outlives_its_wait_leaves_its_stamp() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_REFRESH_MS", "1")]);
    let said = fake.say(&chat, &person("paul"), json!({ "text": "hello" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(180_000, "the first turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn)).await;
    let stamp = "/data/hermes/.fragment_prompt_inputs";
    assert!(c.exec(&["rm", "-f", stamp]), "the stamp removed: the next start's inputs read as changed");
    let from = fragment_bridge::log::now_ms();
    c.restart();
    // the boot's own word on its stamp (a skills round may stamp too: its own)
    let said = |what: &str| c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).any(|e| e["at"].as_u64().is_some_and(|at| at >= from) && e["event"] == what && e["why"] == "boot");
    let t = Instant::now();
    // bounded: the boot's refresh ends within a minute of the restart
    while !(said("prompts.stamp_deferred") || said("prompts.stamped")) {
        assert!(t.elapsed() < Duration::from_secs(60), "the boot's refresh never ended: {}", c.logs().lines().filter(|l| l.contains("prompts.")).collect::<Vec<_>>().join("\n"));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let words = c.logs().lines().filter(|l| l.contains("prompts.")).collect::<Vec<_>>().join("\n");
    assert!(said("prompts.stamp_deferred") && !said("prompts.stamped"), "a refresh past its wait leaves the stamp: {words}");
}

/// Goal (Austin, 2026-11-17: a skill's change, as a hint's, would reach
/// only new chats): a managed skill added to its owner's set while a chat
/// is open is in that chat's prompt at its next turn, no restart, its
/// conversation kept; the turn before it had none. Method: an owner's
/// skills fragment with one skill, installed every 2 s; a turn; a second
/// skill added to the fragment; its install, then the refresh it asks for
/// (`prompts.refreshed`, why `skills`); the next turn's model call.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_open_chat_lists_a_managed_skill_added_while_it_runs() {
    const GARDEN: &str = "---\nname: garden-log\ndescription: Keep the garden's daily log of what was sown and watered.\n---\n# Garden log\n";
    const SEEDS: &str = "---\nname: seed-swap\ndescription: Trade spare seeds with the neighbours' garden club each spring.\n---\n# Seed swap\n";
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let skills = fake.skills("skills", &[("skills/notes/garden-log/SKILL.md", GARDEN)]);
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_SKILLS_MS", "2000")]);
    fake.until(120_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let installed = |path: &str| c.exec(&["test", "-f", &format!("/data/hermes/managed-skills/{path}")]);
    let t = Instant::now();
    while !installed("notes/garden-log/SKILL.md") {
        assert!(t.elapsed() < Duration::from_secs(60), "the first skill never installed:\n{}", c.logs());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let turn_of = |said: serde_json::Value| fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let before = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "remember the green gate" })));
    fake.until(180_000, "the turn before the new skill", |w| ended(w, &before)).await;
    let system_of = |said: &str| {
        let call = handed(&model, "juniper--k3x9", said).into_iter().next().unwrap_or_else(|| panic!("the turn's model call for {said}"));
        call.body["messages"].as_array().and_then(|m| m.first().filter(|m| m["role"] == "system").map(content_text)).unwrap_or_default()
    };
    let first = system_of("remember the green gate");
    assert!(first.contains("garden-log") && !first.contains("seed-swap"), "the chat's prompt lists the set it began with: {}", first.chars().take(4000).collect::<String>());
    // the owner's set gains a skill while the chat is open (the first
    // install's own refresh, if the gateway had a database by then, is
    // counted before it)
    let refreshed = |c: &Container| c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|e| e["event"] == "prompts.refreshed" && e["why"] == "skills").count();
    let base = refreshed(&c);
    fake.with(|w| w.fragments.get_mut(&skills).expect("the skills fragment").files.insert("skills/notes/seed-swap/SKILL.md".into(), bytes::Bytes::from_static(SEEDS.as_bytes())));
    let t = Instant::now();
    while !(installed("notes/seed-swap/SKILL.md") && refreshed(&c) > base) {
        assert!(t.elapsed() < Duration::from_secs(60), "the new skill's install never asked a refresh:\n{}", c.logs().lines().filter(|l| l.contains("skills.") || l.contains("prompts.")).collect::<Vec<_>>().join("\n"));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let after = turn_of(fake.say(&chat, &person("paul"), json!({ "text": "what gate was it" })));
    fake.until(180_000, "the turn after the new skill", |w| ended(w, &after)).await;
    let call = handed(&model, "juniper--k3x9", "what gate was it").into_iter().next().expect("the turn's model call");
    let messages = call.body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().filter(|m| m["role"] == "system").map(content_text).unwrap_or_default();
    assert!(system.contains("seed-swap"), "the open chat's prompt lists the new skill: {}", system.chars().take(4000).collect::<String>());
    assert!(messages.iter().any(|m| m["role"] == "user" && content_text(m).contains("remember the green gate")), "its conversation kept: {messages:#?}");
    // and an install that changes nothing asks nothing more
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(refreshed(&c), base + 1, "one refresh for the one change: {}", c.logs().lines().filter(|l| l.contains("prompts.")).collect::<Vec<_>>().join("\n"));
}

// ---- teammates asking each other (route A: images/hermes/plugins/fragment-ask) ----

/// The model calls made as `agent` whose messages hold `text`.
fn calls_of(model: &Model, agent: &str, text: &str) -> Vec<support::model::Call> {
    model.calls.lock().unwrap().iter().filter(|m| m.agent.as_deref() == Some(agent) && m.body["messages"].to_string().contains(text)).cloned().collect()
}

/// The model calls made as `agent` whose last user message holds `text`:
/// the turns it was handed (each of their calls; never Hermes' title for a
/// new chat, an auxiliary call of its own, with no tools).
fn handed(model: &Model, agent: &str, text: &str) -> Vec<support::model::Call> {
    calls_of(model, agent, text).into_iter().filter(|m| m.body.get("tools").is_some() && m.body["messages"].as_array().and_then(|ms| ms.iter().rev().find(|x| x["role"] == "user")).is_some_and(|u| u.to_string().contains(text))).collect()
}

/// The answers on juniper's or maple's own `tasks` that hold `text`.
fn answers_of(w: &support::fake::World, agent: &str, text: &str) -> Vec<serde_json::Value> {
    w.records(&format!("{agent}--k3x9"), "tasks").into_iter().filter(|r| r["body"]["kind"] == "answer" && r["body"].to_string().contains(text)).collect()
}

/// The turn an answer (a record of `agent`'s `tasks`) woke.
fn woke(agent: &str, answer: &serde_json::Value) -> String {
    let fragment = format!("{agent}--k3x9");
    fragment_bridge::records::turn_id(&fragment, &fragment, "tasks", answer["seq"].as_u64().expect("its seq"))
}

/// Goal (route A, docs/chat-records.md "An ask"; in place of Hermes' Bot
/// Mode, its `message_agent`, mailbox and keeper): Bot Mode's protocol is
/// off, each agent is told its teammates at every turn and has the image's
/// `fragment_ask`. Asked in its own chat, juniper asks maple in their chat
/// (made the first time, maple added), maple answers there as a turn of the
/// bridge's, and the answer comes back to juniper's own chat as a turn of
/// her own, which says it on: what `bots_message_each_other` proved, with
/// no mailbox, keeper or waiter. Then, on the real Hermes: a name two
/// agents answer to asks no one; two agents asking each other at once are
/// each answered once; a slow answer comes after the asking turn and its
/// CLI are gone; a restart that cuts the answering turn answers it lost and
/// never runs it again; and a rollback to a save from before an answer
/// runs neither turn again. Besides: each agent's name, its routes after a
/// restart, and `/new`.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn teammates_ask_each_other() {
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let fake = Fake::start("0.0.0.0:0", &["juniper", "maple", "fern"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let (jchat, mchat) = (fake.chat_named("juniper-chat--h6j7", &["juniper"]), fake.chat_named("maple-chat--z8w6", &["maple"]));
    let (jchat2, garden) = (fake.chat_named("juniper-chat-2--m4q8", &["juniper"]), fake.chat_named("garden--r2d5", &["fern"]));
    let c = Container::run(&tag, fake.addr.port(), model.addr.port(), &[]);
    fake.until(180_000, "Hermes' bridge to follow the agents' chats", |w| w.follows() >= 7).await;
    let yaml = c.exec_out(&["cat", "/data/hermes/profiles/maple--k3x9/profile.yaml"]);
    assert!(yaml.contains("display_name: \"Maple\"\n") && !yaml.contains("hermes-bots"), "maple is named by her fragment's title, and no Bot Mode bot: {yaml}");
    assert!(c.exec_out(&["cat", "/etc/hermes/config.yaml"]).contains("\n  bot_mode_protocol: false\n"), "Bot Mode's protocol is off");
    assert!(!c.exec_out(&["ps", "-eo", "args"]).contains("botmode.py") && !c.logs().contains("\"botmode."), "no keeper runs");
    // renamed while it runs, an agent's teammates are told its new name
    // within seconds, nothing restarted
    fake.with(|w| w.fragments.get_mut("fern--k3x9").expect("fern's fragment").title = "Fernando".into());
    let jconfig = || c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]);
    let t = Instant::now();
    while !jconfig().contains("Fernando (fern--k3x9)") {
        assert!(t.elapsed() < Duration::from_secs(40), "juniper is told fern's new name: {}", jconfig());
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(c.logs().matches("\"boot.init\"").count(), 1, "nothing restarted for it");

    let say = |chat: &str, agent: &str, text: &str| -> String {
        let said = fake.say(chat, &person("paul"), json!({ "text": text }));
        fragment_bridge::records::turn_id(&format!("{agent}--k3x9"), chat, "chat", said["seq"].as_u64().unwrap())
    };
    let ended = |w: &support::fake::World, chat: &str, turn: &str| w.bodies(chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let reply = |w: &support::fake::World, chat: &str, turn: &str| w.bodies(chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).filter_map(|r| r["text"].as_str().map(str::to_string)).collect::<Vec<_>>().join("\n");
    for (chat, agent) in [(&jchat, "juniper"), (&mchat, "maple")] {
        let turn = say(chat, agent, "hello");
        within(&fake, chat, &c, 180_000, "a first reply", |w| ended(w, chat, &turn)).await;
    }
    // each turn told its teammates (never itself), with fragment_ask, and
    // nothing of Bot Mode
    let first = calls_of(&model, "juniper--k3x9", "hello").into_iter().next().expect("juniper's first turn");
    let system = content_text(&first.body["messages"][0]);
    assert!(system.contains("Your teammates, your owner's other agents: ") && system.contains("Maple (maple--k3x9)") && system.contains("Fernando (fern--k3x9)") && !system.contains("(juniper--k3x9)"), "{system}");
    assert!(!system.contains("## Messaging other agents"), "no Bot Mode roster: {system}");
    let offered = first.body["tools"].to_string();
    assert!(offered.contains("fragment_ask") && !offered.contains("message_agent"), "fragment_ask offered (Hermes defers a plugin's tool behind tool_search), message_agent not: {offered}");

    // juniper, asked in her own chat, asks maple
    let jturn = say(&jchat, "juniper", "ask: maple: ping from juniper");
    within(&fake, &jchat, &c, 180_000, "juniper's asking turn", |w| ended(w, &jchat, &jturn)).await;
    let ack = fake.with(|w| reply(w, &jchat, &jturn));
    assert!(ack.contains("status") && ack.contains("asked"), "fragment_ask asked, at once: {ack}");
    let pair = fake.with(|w| w.made.first().cloned()).expect("their chat, made for them");
    assert!(pair.starts_with("juniper-maple-"), "{pair}");
    let question = |w: &support::fake::World, says: &str| w.records(&pair, "chat").into_iter().find(|r| r["principal"] == "npub1juniper" && r["body"]["text"].as_str().is_some_and(|t| t.contains(says)));
    let q = fake.with(|w| question(w, "ping from juniper")).expect("juniper's question in their chat");
    assert_eq!((&q["body"]["to"], &q["body"]["return_to"]), (&json!(["npub1maple"]), &json!(jchat)), "for maple, to come back to juniper's chat: {q}");
    let mturn = fragment_bridge::records::turn_id("maple--k3x9", &pair, "chat", q["seq"].as_u64().unwrap());
    within(&fake, &jchat, &c, 180_000, "maple's answer said on in juniper's chat", |w| answers_of(w, "juniper", "ping from juniper").first().is_some_and(|a| ended(w, &jchat, &woke("juniper", a)))).await;
    // maple's reply goes to their chat in its own lane, her answer to
    // juniper's tasks in juniper's: neither waits for the other
    within(&fake, &pair, &c, 30_000, "maple's reply in their chat", |w| !reply(w, &pair, &mturn).is_empty()).await;
    let (manswer, a) =fake.with(|w| (reply(w, &pair, &mturn), answers_of(w, "juniper", "ping from juniper")[0].clone()));
    assert!(manswer.contains("ping from juniper"), "maple answered in their chat: {manswer}");
    assert_eq!((&a["principal"], &a["body"]["name"], &a["body"]["outcome"], &a["body"]["turn"]), (&json!("npub1juniper"), &json!("Maple"), &json!("idle"), &json!(mturn)));
    let woken = fake.with(|w| w.bodies(&jchat, "work", "turn.start").into_iter().find(|b| b["turn"] == woke("juniper", &a).as_str())).expect("its start");
    assert_eq!(woken["asker"], "npub1maple", "asked as the agent that answered");
    let told_as = handed(&model, "juniper--k3x9", "Maple answered your question").first().map(|m| m.body["messages"].as_array().and_then(|ms| ms.iter().rev().find(|x| x["role"] == "user")).map(content_text).unwrap_or_default()).unwrap_or_default();
    assert!(told_as.starts_with("[Maple]"), "Hermes is told it is from Maple: {told_as}");
    let said = fake.with(|w| reply(w, &jchat, &woke("juniper", &a)));
    eprintln!("teammates: juniper said on: {said}");
    assert!(said.contains("passed on: Maple answered your question in") && said.contains(&manswer), "juniper says maple's answer in her own chat: {said}");
    assert_eq!(handed(&model, "maple--k3x9", "ping from juniper").len(), 1, "one turn of maple's answered it");
    assert_eq!(handed(&model, "juniper--k3x9", "Maple answered your question").len(), 1, "one turn of juniper's was woken by it");

    // a name two agents answer to (fern, renamed Maple) asks no one
    fake.with(|w| w.fragments.get_mut("fern--k3x9").unwrap().title = "Maple".into());
    let asked_before = fake.with(|w| w.records(&pair, "chat").len());
    let which = say(&jchat, "juniper", "ask: maple: which of you");
    within(&fake, &jchat, &c, 180_000, "the ask refused", |w| ended(w, &jchat, &which)).await;
    let refused = fake.with(|w| reply(w, &jchat, &which));
    assert!(refused.contains("names 2 agents") && refused.contains("fern--k3x9") && refused.contains("maple--k3x9"), "never a guess, the two named by their fragments: {refused}");
    assert_eq!(fake.with(|w| (w.records(&pair, "chat").len(), w.made.len())), (asked_before, 1), "nothing asked, no chat made");
    fake.with(|w| w.fragments.get_mut("fern--k3x9").unwrap().title = "Fernando".into());

    // an ask whose answering turn clarifies, its owner pressing Other with
    // no words: Hermes asks for words, which no agent can give, so the
    // bridge tells it no answer is coming; it goes on, and answers back
    let clar = say(&jchat, "juniper", "ask: maple: clarify: Which color? | red | blue");
    within(&fake, &jchat, &c, 180_000, "juniper's asking turn", |w| ended(w, &jchat, &clar)).await;
    let card = |w: &support::fake::World| w.bodies(&pair, "work", "turn.prompt").into_iter().find(|p| p["text"].as_str().is_some_and(|t| t.contains("Which color?")));
    within(&fake, &pair, &c, 180_000, "maple's clarify card", |w| card(w).is_some()).await;
    let p = fake.with(|w| card(w)).unwrap();
    fake.say(&pair, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    within(&fake, &jchat, &c, 180_000, "maple's answer, gone on", |w| answers_of(w, "juniper", "Which color?").first().is_some_and(|a| ended(w, &jchat, &woke("juniper", a)))).await;
    fake.with(|w| {
        let a = &answers_of(w, "juniper", "Which color?")[0]["body"];
        assert_eq!(a["outcome"], "idle", "maple's turn went on and ended: {a}");
        assert!(a["text"].as_str().is_some_and(|t| t.contains("No answer is coming")), "Hermes' clarify took the bridge's words: {a}");
        assert!(w.bodies(&pair, "work", "turn.asked").iter().all(|q| q["turn"] != a["turn"]), "waiting for no one");
    });

    // two asking each other at once: each answered once, in its own chat
    let (ja, mb) = (say(&jchat, "juniper", "ask: maple: one at once"), say(&mchat, "maple", "ask: juniper: two at once"));
    let both = |w: &support::fake::World| {
        let (j, m) = (answers_of(w, "juniper", "one at once"), answers_of(w, "maple", "two at once"));
        j.len() == 1 && m.len() == 1 && ended(w, &jchat, &woke("juniper", &j[0])) && ended(w, &mchat, &woke("maple", &m[0]))
    };
    within(&fake, &jchat, &c, 240_000, "both answered", both).await;
    fake.with(|w| {
        assert!(ended(w, &jchat, &ja) && ended(w, &mchat, &mb));
        assert_eq!(w.made.len(), 1, "one chat of the two, whoever asked first");
        let passed = |chat: &str, says: &str| w.bodies(chat, "chat", "reply").iter().filter(|r| r["text"].as_str().is_some_and(|t| t.contains("passed on:") && t.contains(says))).count();
        assert_eq!((passed(&jchat, "one at once"), passed(&mchat, "two at once")), (1, 1), "each says its answer once");
    });

    // a slow answer: juniper's turn, and the CLI it ran, are gone long
    // before it comes; nothing waits for it
    let slow = say(&jchat, "juniper", "ask: maple: run: sleep 25 && echo slow-answer");
    within(&fake, &jchat, &c, 180_000, "juniper's asking turn", |w| ended(w, &jchat, &slow)).await;
    // a step is posted as its call ends (docs/chat-records.md, `turn.step`): its process, while it runs
    within(&fake, &pair, &c, 120_000, "maple at work on it", |_| c.exec(&["pgrep", "-f", "^sleep 25$"])).await;
    let running = c.exec_out(&["ps", "-eo", "args"]);
    assert!(!running.contains("/usr/local/bin/fragment"), "no CLI left waiting for it: {running}");
    within(&fake, &jchat, &c, 180_000, "the slow answer said on", |w| answers_of(w, "juniper", "slow-answer").first().is_some_and(|a| ended(w, &jchat, &woke("juniper", a)))).await;

    // each agent is told its name at every turn (hermes.rs, `told_name`),
    // in its own chat and any other; and a session in another chat, made
    // before the restart below
    let system_of = |agent: &str, said: &str| calls_of(&model, agent, said).into_iter().next().map(|m| content_text(&m.body["messages"][0])).unwrap_or_default();
    assert!(system_of("juniper--k3x9", "hello").contains("Your name is Juniper: your agent fragment's title"));
    for (chat, agent) in [(&jchat2, "juniper"), (&garden, "fern")] {
        let turn = say(chat, agent, "hello in another chat");
        within(&fake, chat, &c, 180_000, "a first reply in another chat", |w| ended(w, chat, &turn)).await;
    }
    assert!(system_of("fern--k3x9", "hello in another chat").contains("Your name is Fernando: "), "fern is told the name she was given");

    // a restart that cuts maple's answering turn: answered lost, never
    // run again, and juniper told so in her own chat
    let cut = say(&jchat, "juniper", "ask: maple: run: sleep 90 && echo cut-answer");
    within(&fake, &jchat, &c, 180_000, "juniper's asking turn", |w| ended(w, &jchat, &cut)).await;
    // a step is posted as its call ends (docs/chat-records.md, `turn.step`): its process, while it runs
    within(&fake, &pair, &c, 120_000, "maple at work on it", |_| c.exec(&["pgrep", "-f", "^sleep 90$"])).await;
    c.restart();
    within(&fake, &jchat, &c, 240_000, "the cut answer said on", |w| answers_of(w, "juniper", "cut-answer").first().is_some_and(|a| ended(w, &jchat, &woke("juniper", a)))).await;
    let (a, said) = fake.with(|w| {
        let a = answers_of(w, "juniper", "cut-answer")[0].clone();
        let said = reply(w, &jchat, &woke("juniper", &a));
        (a, said)
    });
    assert_eq!((&a["body"]["outcome"], &a["body"]["error"]), (&json!("error"), &json!(fragment_bridge::engine::LOST)));
    assert!(said.contains("could not answer") && said.contains("lost when the computer restarted"), "{said}");
    assert_eq!(handed(&model, "maple--k3x9", "sleep 90 && echo cut-answer").len(), 1, "maple's cut turn never ran again");
    // after the restart, a job's completion in another chat comes back, a
    // turn of its own there: each profile is routed (bots.rs,
    // `profile_routes`), so Hermes reaches sessions it read back from disk
    let completed = |w: &support::fake::World, chat: &str| w.bodies(chat, "chat", "reply").iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains("[IMPORTANT: Background process")));
    for (chat, agent) in [(&jchat2, "juniper"), (&garden, "fern")] {
        say(chat, agent, "notify: sleep 2 && echo the-job-ran");
        within(&fake, chat, &c, 120_000, &format!("{agent}'s job's completion after a restart"), |w| completed(w, chat)).await;
    }

    // `/new` in juniper's chat: a new session, whose first turn is told
    // its teammates again, and holds none of the chat before
    let fresh = fake.say(&jchat, &person("paul"), json!({ "kind": "command", "command": "new" }));
    let tnew = fragment_bridge::records::turn_id("juniper--k3x9", &jchat, "chat", fresh["seq"].as_u64().unwrap());
    within(&fake, &jchat, &c, 120_000, "/new's end", |w| ended(w, &jchat, &tnew)).await;
    let after_new = say(&jchat, "juniper", "a fresh start, juniper");
    within(&fake, &jchat, &c, 180_000, "the first turn after /new", |w| ended(w, &jchat, &after_new)).await;
    let first = calls_of(&model, "juniper--k3x9", "a fresh start, juniper").into_iter().next().expect("the first turn after /new");
    assert!(content_text(&first.body["messages"][0]).contains("Maple (maple--k3x9)") && first.body["tools"].to_string().contains("fragment_ask"), "told its teammates, with fragment_ask");
    assert!(!first.body["messages"].to_string().contains("ping from juniper"), "a new session: none of the chat before");

    // a rollback: a save taken while maple answers, the answer then given
    // and said on, and `/data` put back to that save in a new container:
    // the next life reads both again (another life's claims) and runs
    // neither, posting no second answer
    let rolled = say(&jchat, "juniper", "ask: maple: run: sleep 15 && echo rolled-answer");
    within(&fake, &jchat, &c, 180_000, "juniper's asking turn", |w| ended(w, &jchat, &rolled)).await;
    // a step is posted as its call ends (docs/chat-records.md, `turn.step`): its process, while it runs
    within(&fake, &pair, &c, 120_000, "maple at work on it", |_| c.exec(&["pgrep", "-f", "^sleep 15$"])).await;
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(&fake, &jchat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("teammates-rollback");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("mid-answer.tar");
    save_data(&c, &left_out, &save);
    unhold(&c);
    within(&fake, &jchat, &c, 180_000, "the answer said on before the rollback", |w| answers_of(w, "juniper", "rolled-answer").first().is_some_and(|a| ended(w, &jchat, &woke("juniper", a)))).await;
    let calls_before = model.calls.lock().unwrap().len();
    c.sigterm();
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let c = Container::run(&tag, fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, checked) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {checked}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    let t = Instant::now();
    // bounded: three minutes; juniper's woken turn read again, another life's
    while !c.logs().contains("\"turn.lost\"") {
        assert!(t.elapsed() < Duration::from_secs(180), "the answer read again: {}", told(&fake, &jchat, &c));
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    let again: Vec<String> = model.calls.lock().unwrap()[calls_before..].iter().filter(|m| m.body["messages"].to_string().contains("rolled-answer")).map(|m| format!("{:?}", m.agent)).collect();
    assert!(again.is_empty(), "neither maple's turn nor juniper's woken one ran again: {again:?}");
    fake.with(|w| assert_eq!(answers_of(w, "juniper", "rolled-answer").len(), 1, "one answer"));
}

/// Goal (route A's migration; docs/computers.md, "Teammates in our Hermes
/// image"): an agent's Bot Chat made by an image before route A, its prompt
/// stored with Bot Mode's roster and protocol, is rebuilt at its next turn
/// on this image without them, its history kept: that turn is told its
/// teammates and offered fragment_ask, not message_agent. Method: the
/// older image (`FRAGMENT_DOCKER_OLD_HERMES_TAG`: master's before route A;
/// skipped without it) makes juniper's Bot Chat; its `/data` is saved and
/// restored into this image, as a deploy's wake from a save does.
#[tokio::test]
#[ignore = "needs Docker and an older image: FRAGMENT_DOCKER_OLD_HERMES_TAG=<tag> cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_old_bot_chat_is_rebuilt_without_bot_mode() {
    let Ok(old) = std::env::var("FRAGMENT_DOCKER_OLD_HERMES_TAG") else {
        eprintln!("skip: no FRAGMENT_DOCKER_OLD_HERMES_TAG (an image before route A) to migrate from");
        return;
    };
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let fake = Fake::start("0.0.0.0:0", &["juniper", "maple"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let jchat = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    fake.chat_named("maple-chat--z8w6", &["maple"]);
    let say = |text: &str| -> String {
        let said = fake.say(&jchat, &person("paul"), json!({ "text": text }));
        fragment_bridge::records::turn_id("juniper--k3x9", &jchat, "chat", said["seq"].as_u64().unwrap())
    };
    let ended = |w: &support::fake::World, turn: &str| w.bodies(&jchat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let turn_call = |said: &str| calls_of(&model, "juniper--k3x9", said).into_iter().find(|m| m.body.get("tools").is_some()).unwrap_or_else(|| panic!("juniper's turn of {said:?}"));

    // the older image: juniper's own chat is her Bot Chat, its prompt Bot Mode's
    let c = Container::run(&old, fake.addr.port(), model.addr.port(), &[]);
    fake.until(180_000, "the older image's bridge to follow", |w| w.followed_either() >= 4).await;
    let before = say("hello from before");
    within(&fake, &jchat, &c, 180_000, "the turn before", |w| ended(w, &before)).await;
    let old_call = turn_call("hello from before");
    assert!(content_text(&old_call.body["messages"][0]).contains("## Messaging other agents") && old_call.body["tools"].to_string().contains("message_agent"), "the older image ran Bot Mode");
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(&fake, &jchat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bot-chat-migration");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("before.tar");
    save_data(&c, &left_out, &save);
    c.sigterm();
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.followed_either() == 0).await;

    // this image, from that save
    let c = Container::run(&tag, fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, checked) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {checked}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    let after = say("hello after the upgrade");
    within(&fake, &jchat, &c, 240_000, "the turn after", |w| ended(w, &after)).await;
    let call = turn_call("hello after the upgrade");
    let system = content_text(&call.body["messages"][0]);
    eprintln!("migration: the prompt after: {}", system.chars().take(600).collect::<String>());
    assert!(!system.contains("## Messaging other agents"), "Bot Mode's protocol gone from the stored prompt: {system}");
    assert!(system.contains("Your teammates, your owner's other agents: Maple (maple--k3x9)"), "told its teammates: {system}");
    let tools = call.body["tools"].to_string();
    assert!(tools.contains("fragment_ask") && !tools.contains("message_agent"), "fragment_ask, not message_agent: {tools}");
    assert!(call.body["messages"].to_string().contains("hello from before"), "its history kept");
    assert!(!c.exec(&["test", "-L", "/data/hermes/profiles/juniper--k3x9/hooks/fragment-bot-chat"]), "the older image's Bot Mode hook link is gone");
}

/// Every session and message in a computer's Hermes databases, read as root
/// (Hermes keeps them owner-only).
fn hermes_rows(c: &Container) -> (u64, u64) {
    let out = c.exec_out(&["/opt/hermes/.venv/bin/python", "-c", "import glob, sqlite3\ns = m = 0\nfor p in glob.glob('/data/hermes/state.db') + glob.glob('/data/hermes/profiles/*/state.db'):\n    c = sqlite3.connect('file:' + p + '?mode=ro', uri=True)\n    s += c.execute('SELECT COUNT(*) FROM sessions').fetchone()[0]\n    m += c.execute('SELECT COUNT(*) FROM messages').fetchone()[0]\nprint(s, m)"]);
    let mut n = out.split_whitespace().filter_map(|w| w.parse().ok());
    (n.next().unwrap_or(0), n.next().unwrap_or(0))
}

/// Goal (never break agents: a computer upgrades in place, Hermes and
/// all): a computer an older image ran (`FRAGMENT_DOCKER_OLD_HERMES_TAG`:
/// production's, its Hermes older; skipped without it) wakes on this image
/// from a save taken under a deploy, one of juniper's commands still
/// running, and goes on. Its `/data` checks; every session and message is
/// kept (Hermes migrates its `state.db` forward, and an older Hermes may
/// refuse it after: no rollback, docs/technical-debt-ledger.md); its
/// agents' work is kept; the cut turn ends lost once, is closed before the
/// next message (an older Hermes had no admissions: its open tail is
/// closed all the same) and never runs again; and each agent answers on in
/// its chat with its history, with no pause notice. Method: juniper runs a
/// command that writes into her work and maple answers, on the older image;
/// then juniper's long command runs while the computer is held and saved,
/// and this image wakes from that save.
#[tokio::test]
#[ignore = "needs Docker and an older image: FRAGMENT_DOCKER_OLD_HERMES_TAG=<tag> cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_computer_upgrades_hermes_in_place() {
    let Ok(old) = std::env::var("FRAGMENT_DOCKER_OLD_HERMES_TAG") else {
        eprintln!("skip: no FRAGMENT_DOCKER_OLD_HERMES_TAG (an older image) to upgrade from");
        return;
    };
    let tag = hermes_tag();
    build(&repo_dir(), "images/hermes/Dockerfile", &tag);
    let fake = Fake::start("0.0.0.0:0", &["juniper", "maple"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let jchat = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    let mchat = fake.chat_named("maple-chat--z8w6", &["maple"]);
    let say = |chat: &str, agent: &str, text: &str| -> String {
        let said = fake.say(chat, &person("paul"), json!({ "text": text }));
        fragment_bridge::records::turn_id(&format!("{agent}--k3x9"), chat, "chat", said["seq"].as_u64().unwrap())
    };
    let ends = |w: &support::fake::World, chat: &str, turn: &str| -> Vec<serde_json::Value> { w.bodies(chat, "work", "turn.end").into_iter().filter(|e| e["turn"] == turn).collect() };
    let reply = |w: &support::fake::World, chat: &str, turn: &str| -> String { w.bodies(chat, "chat", "reply").into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("\n") };

    // the older image: a turn of each agent's, juniper's writing into her work
    let c = Container::run(&old, fake.addr.port(), model.addr.port(), &[]);
    fake.until(180_000, "the older image's bridge to follow", |w| w.followed_either() >= 4).await;
    let wrote = say(&jchat, "juniper", "run: echo kept-before > /data/work/juniper--k3x9/before.txt && echo wrote-before");
    within(&fake, &jchat, &c, 180_000, "juniper's turn before", |w| !ends(w, &jchat, &wrote).is_empty()).await;
    let hello = say(&mchat, "maple", "hello maple from before");
    within(&fake, &mchat, &c, 180_000, "maple's turn before", |w| !ends(w, &mchat, &hello).is_empty()).await;
    let cut = say(&jchat, "juniper", "run: sleep 300 # the upgrade");
    within(&fake, &jchat, &c, 120_000, "the long command runs", |_| c.exec(&["pgrep", "-f", "^sleep 300$"])).await;
    let (sessions_before, messages_before) = hermes_rows(&c);
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(&fake, &jchat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hermes-upgrade");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("deploy.tar");
    save_data(&c, &left_out, &save);
    c.sigterm();
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.followed_either() == 0).await;

    // this image, from that save
    let c = Container::run(&tag, fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, checked) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks on this image: {checked}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    let calls_before = model.calls.lock().unwrap().len();
    let jnext = say(&jchat, "juniper", "hello juniper after the upgrade");
    within(&fake, &jchat, &c, 240_000, "juniper's turn after", |w| !ends(w, &jchat, &jnext).is_empty()).await;
    let mnext = say(&mchat, "maple", "hello maple after the upgrade");
    within(&fake, &mchat, &c, 240_000, "maple's turn after", |w| !ends(w, &mchat, &mnext).is_empty()).await;

    let logs = c.logs();
    let settled = logs.lines().rev().find(|l| l.contains("boot.cut_turns_settled") || l.contains("boot.cut_turns_failed")).unwrap_or("no word from the boot's settler").to_string();
    eprintln!("upgrade: {settled}");
    assert!(settled.contains("boot.cut_turns_settled"), "the boot settled the cut turns: {settled}");
    let calls: Vec<support::model::Call> = model.calls.lock().unwrap()[calls_before..].to_vec();
    let redone: Vec<String> = calls.iter().filter(|c| c.path.ends_with("/chat/completions")).filter_map(|c| support::model::answer(&c.body).1).map(|call| call.to_string()).filter(|call| call.contains("sleep 300")).collect();
    assert!(redone.is_empty(), "the cut command is never called again: {redone:?}");
    assert!(!c.exec(&["pgrep", "-f", "^sleep 300$"]), "nor run");
    fake.with(|w| {
        assert_eq!(ends(w, &jchat, &cut).len(), 1, "the cut turn ends once");
        assert_eq!(ends(w, &jchat, &cut)[0]["error"], "lost when the computer restarted");
        for (chat, turn) in [(&jchat, &jnext), (&mchat, &mnext)] {
            let said = reply(w, chat, turn);
            assert!(said.contains("after the upgrade") && !said.contains("paused") && !said.contains("/discard"), "answered, never paused: {said:?}");
        }
    });
    let (asked, (before_role, before)) = asked_with(&calls, "hello juniper after the upgrade").expect("juniper's request after");
    assert_eq!(before_role, "assistant", "the cut turn is closed before the next message: {before:?}");
    assert!(!asked.contains("[paul] run: sleep 300 # the upgrade\n"), "the cut request is never joined to it: {asked:?}");
    let juniper = calls_of(&model, "juniper--k3x9", "hello juniper after the upgrade").into_iter().find(|m| m.body.get("tools").is_some()).expect("juniper's turn after");
    assert!(juniper.body["messages"].to_string().contains("wrote-before"), "juniper's history kept");
    let maple = calls_of(&model, "maple--k3x9", "hello maple after the upgrade").into_iter().find(|m| m.body.get("tools").is_some()).expect("maple's turn after");
    assert!(maple.body["messages"].to_string().contains("hello maple from before"), "maple's history kept");
    assert_eq!(c.exec_out(&["cat", "/data/work/juniper--k3x9/before.txt"]).trim(), "kept-before", "juniper's work kept");
    let (sessions, messages) = hermes_rows(&c);
    assert!(sessions >= sessions_before && messages > messages_before, "every session and message kept: {sessions_before} sessions and {messages_before} messages before, {sessions} and {messages} after");
}

/// `turn`'s `n`th sign-in card in `chat` (claude.rs, `SIGN_IN_CARD`), once
/// it asks it.
async fn signing_in(fake: &Fake, chat: &str, c: &Container, turn: &str, n: usize) -> serde_json::Value {
    let id = format!("{}-{n}", fragment_bridge::runtime::claude::SIGN_IN_CARD);
    let card = |w: &support::fake::World| w.bodies(chat, "work", "turn.prompt").into_iter().find(|p| p["turn"] == turn && p["prompt"] == id.as_str());
    within(fake, chat, c, 180_000, "the sign-in card", |w| card(w).is_some()).await;
    fake.with(|w| card(w).expect("found"))
}

/// `code` on rowan's sign-in `card`, posted to its computer's `/answer` as
/// the shell's unseen frame posts it: what it said, then its status.
fn sign_in_code(c: &Container, card: &serde_json::Value, code: &str) -> String {
    let body = json!({ "turn": card["turn"], "prompt": card["prompt"], "option": "code", "value": code }).to_string();
    c.exec_out(&["curl", "-s", "-w", " %{http_code}", "-H", "content-type: application/json", "-d", &body, "http://127.0.0.1:6080/answer?agent=rowan--k3x9"])
}

/// A Stop of `turn`, waiting on its sign-in card, and its end, stopped.
async fn stop_signing_in(fake: &Fake, chat: &str, c: &Container, turn: &str) {
    fake.say(chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    let end = |w: &support::fake::World| w.bodies(chat, "work", "turn.end").into_iter().find(|e| e["turn"] == turn);
    within(fake, chat, c, 60_000, "the stopped sign-in's end", |w| end(w).is_some()).await;
    assert_eq!(fake.with(|w| end(w).expect("ended")["outcome"].clone()), "stopped");
    // `[a]` so the pattern never matches this shell's own command line
    let left = c.exec_out(&["sh", "-c", "pgrep -fa '[a]uth login' || true"]);
    assert_eq!(left.trim(), "", "its login ends with it");
}

/// The error `turn`'s end in `chat` says, once it ends.
async fn ended_saying(fake: &Fake, chat: &str, c: &Container, turn: &str, what: &str) -> String {
    let end = |w: &support::fake::World| w.bodies(chat, "work", "turn.end").into_iter().find(|e| e["turn"] == turn);
    within(fake, chat, c, 180_000, what, |w| end(w).is_some()).await;
    fake.with(|w| end(w).expect("ended")["error"].as_str().unwrap_or_default().to_string())
}

/// Goal (FIN-258; Paul on FIN-233: "The install will survive restarts
/// right?"): Claude Code, installed by its person with Anthropic's own
/// installer in a terminal of an agent's desktop, lands in /data and
/// outlasts a restart and an image update, the same on disk each time, and
/// an agent naming `claude` runs it: before the install its turn asks to
/// install it, after it (no one signed in) its turn asks its person to sign
/// in (FIN-353), on a card linking Anthropic's sign-in as the real `claude
/// auth login` says it, which calls a code that is not one invalid.
/// Method: the real installer (the network; skipped without
/// `FRAGMENT_DOCKER_REAL_CLAUDE=1`, so CI never downloads it), run as
/// hermes in the environment of juniper's desktop's panel, which opens its
/// terminals, in the shell a terminal there starts (its user's, not a
/// login shell, so the desktop's PATH holds); the update is this image's /data saved and restored into
/// another image (this one and a layer), as a deploy's wake from a save is.
/// No model is called: nothing signs in (no real code is ever used).
#[tokio::test]
#[ignore = "needs Docker and the network: FRAGMENT_DOCKER_REAL_CLAUDE=1 cargo test -p fragment-bridge --test docker -- --ignored --exact a_persons_claude_code_outlasts_restarts_and_updates"]
async fn a_persons_claude_code_outlasts_restarts_and_updates() {
    if std::env::var("FRAGMENT_DOCKER_REAL_CLAUDE").is_err() {
        eprintln!("skip: FRAGMENT_DOCKER_REAL_CLAUDE=1 runs Anthropic's installer, from the network");
        return;
    }
    const SESSION_ENV: &str = r#"import json, os, sys
for pid in filter(str.isdigit, os.listdir("/proc")):
    try:
        cmd = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")[0].decode(errors="replace")
        env = dict(e.split("=", 1) for e in open(f"/proc/{pid}/environ", "rb").read().decode(errors="replace").split("\0") if "=" in e)
    except Exception:
        continue
    if cmd.endswith("xfce4-panel") and env.get("HERMES_BD_PROFILE") == sys.argv[1]:
        print(json.dumps(env))
        break
"#;
    const IN_SESSION: &str = r#"import json, os, subprocess, sys
env = json.loads(sys.argv[1])
sys.exit(subprocess.run([env.get("SHELL", "/bin/sh"), "-c", sys.argv[2]], env=env, cwd=env["HOME"]).returncode)
"#;
    let (fake, model, _chat, c) = hermes_running().await;
    let workshop = fake.chat("workshop", &["rowan"]);
    fake.add_agent_with("rowan", r#"{"tier":"cheap","runtime":"claude"}"#);
    let ask_rowan = |text: &str| -> String {
        let said = fake.say(&workshop, &person("paul"), json!({ "text": text }));
        fragment_bridge::records::turn_id("rowan--k3x9", &workshop, "chat", said["seq"].as_u64().unwrap())
    };

    // before the install: rowan's turn asks to install it (#901); its
    // person installs it from the desktop instead, so declines here
    let before = ask_rowan("hello before");
    let asked = |w: &support::fake::World| w.bodies(&workshop, "work", "turn.prompt").into_iter().find(|p| p["turn"] == before.as_str() && p["prompt"] == "install");
    within(&fake, &workshop, &c, 180_000, "rowan's install card", |w| asked(w).is_some()).await;
    assert_eq!(fake.with(|w| asked(w).expect("found")["text"].clone()), json!(fragment_bridge::runtime::claude::INSTALL_ASK));
    fake.say(&workshop, &person("paul"), json!({ "kind": "prompt_response", "prompt": "install", "option": "not-now", "agent": "npub1rowan", "turn": before }));
    assert_eq!(ended_saying(&fake, &workshop, &c, &before, "rowan's declined turn").await, "", "declined, it ends idle");

    // juniper's desktop, and its terminals' environment: home is Hermes'
    let (code, started) = c.exec_code(&["/opt/fragment/bin/hermes-boot", "screen-start", "juniper--k3x9"]);
    assert_eq!(code, 0, "the desktop starts: {started}");
    let t = Instant::now();
    let session = loop {
        // as hermes: a process's environment is its own user's to read
        let out = c.exec_out(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", SESSION_ENV, "juniper--k3x9"]);
        if let Ok(env) = serde_json::from_str::<serde_json::Value>(out.trim()) {
            break env;
        }
        assert!(
            t.elapsed() < Duration::from_secs(180),
            "no panel on juniper's desktop: {out}\nscreen-start said: {started}\nthe panel's environment:\n{}\nprocesses:\n{}\nits launcher:\n{}",
            c.exec_out(&["/command/s6-setuidgid", "hermes", "sh", "-c", "for p in $(pgrep -x xfce4-panel); do tr '\\0' '\\n' < /proc/$p/environ | grep -E '^(HOME|HERMES_BD_PROFILE|PATH)='; done"]),
            c.exec_out(&["ps", "-eo", "pid,user,args"]),
            c.exec_out(&["sh", "-c", "tail -40 /data/hermes/profiles/juniper--k3x9/bot-desktop/launcher.log"])
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    eprintln!("claude install: the desktop's HOME {} and PATH {}", session["HOME"], session["PATH"]);
    assert_eq!(session["HOME"], "/data/hermes", "the desktop's home is Hermes', in /data");
    assert_eq!(session["XDG_DATA_HOME"], "/data/hermes/.local/share", "its data in that home, not its profile");
    let in_session = |cmd: &str| c.exec_code(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", IN_SESSION, &session.to_string(), cmd]);

    // the install, as its person types it there
    let t = Instant::now();
    let (code, out) = in_session("curl -fsSL https://claude.ai/install.sh | bash");
    eprintln!("claude install: {} s\n{out}", t.elapsed().as_secs());
    assert_eq!(code, 0, "the installer: {out}");
    let (code, found) = in_session("command -v claude && claude --version");
    assert_eq!(code, 0, "{found}");
    assert!(found.starts_with("/data/hermes/.local/bin/claude\n"), "on the desktop's PATH, in /data: {found}");
    let version = found.lines().nth(1).unwrap_or_default().to_string();
    let on_disk = |c: &Container| c.exec_out(&["sh", "-c", "readlink -f /data/hermes/.local/bin/claude && ls /data/hermes/.local/share/claude/versions && stat -c '%U' /data/hermes/.local/bin/claude"]);
    let installed = on_disk(&c);
    eprintln!("claude install: {version}; on disk:\n{installed}");
    assert!(installed.contains("/data/hermes/.local/share/claude/versions/") && installed.trim_end().ends_with("hermes"), "Anthropic's layout, the person's (hermes'): {installed}");
    // an agent's Claude settings become these flags (`claude.model`,
    // `claude.effort`): the installed Claude Code takes both, unwarned
    // (signed out, it calls no model)
    let (_, took) = in_session("claude -p --model haiku --effort low hi </dev/null 2>&1");
    assert!(took.contains("Not logged in") && !took.contains("Warning") && !took.contains("unknown option"), "the installed Claude Code takes --model and --effort: {took}");

    // the agent runs it: no one signed in, its turn asks its person to sign
    // in; a code that is not one is called invalid and asked again
    let after = ask_rowan("hello after the install");
    let card = signing_in(&fake, &workshop, &c, &after, 1).await;
    eprintln!("claude install: rowan's sign-in card: {}", card["text"]);
    assert!(card["text"].as_str().is_some_and(|t| t.contains("[Open the sign-in](https://")), "a link to Anthropic's sign-in: {card}");
    let said = sign_in_code(&c, &card, "not-a-real-code");
    assert!(said.ends_with(" 200"), "taken: {said}");
    let again = signing_in(&fake, &workshop, &c, &after, 2).await;
    assert!(again["text"].as_str().is_some_and(|t| t.starts_with("That code didn't work.")), "Claude Code's login called it invalid: {again}");
    stop_signing_in(&fake, &workshop, &c, &after).await;

    // a restart
    c.restart();
    fake.until(180_000, "the bridge back after the restart", |w| w.follows() >= 3).await;
    assert_eq!(on_disk(&c), installed, "the same install after the restart");
    let restarted = ask_rowan("hello after the restart");
    signing_in(&fake, &workshop, &c, &restarted, 1).await;
    stop_signing_in(&fake, &workshop, &c, &restarted).await;

    // an image update: /data saved, and restored into another image
    let next = format!("{}-next", hermes_tag());
    let mut build = Command::new(docker()).args(["build", "--load", "-t", &next, "-"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn().expect("docker runs");
    {
        use std::io::Write;
        build.stdin.take().expect("its stdin").write_all(format!("FROM {}\nRUN echo next > /opt/fragment/next-image\n", hermes_tag()).as_bytes()).expect("its Dockerfile");
    }
    let built = build.wait_with_output().expect("docker build");
    assert!(built.status.success(), "the next image: {}", String::from_utf8_lossy(&built.stderr));
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold"));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("claude-install-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("data.tar");
    let bytes = save_data(&c, &left_out, &save);
    eprintln!("claude install: the save is {} MB", bytes / 1_000_000);
    c.sigterm();
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let c = Container::run(&next, fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, checked) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {checked}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    assert!(c.exec(&["test", "-e", "/opt/fragment/next-image"]), "the next image");
    fake.until(180_000, "the next image's bridge", |w| w.follows() >= 3).await;
    assert_eq!(on_disk(&c), installed, "the same install after the update");
    let updated = ask_rowan("hello after the update");
    signing_in(&fake, &workshop, &c, &updated, 1).await;
    stop_signing_in(&fake, &workshop, &c, &updated).await;
}

/// Goal (docs/computers.md, "An agent's own model"; Paul, 2026-10-08): an
/// agent whose owner connected a provider that serves models, and picked
/// one of them for it in settings (its `agent.json`'s `model`), runs its
/// next turn on that model, at the provider's base URL the platform names,
/// its key the provider's placeholder (the swap adds the person's key on
/// the way out; the guest never holds it), with nothing restarted; and
/// once its owner disconnects, its next turn is its tier's again, through
/// the route. Method: the Hermes image, its owner's credential and choice
/// set on the fake API while it runs; the scripted model answers both the
/// route (`/v1`) and the provider (`/own/api/v1`), and records each call's
/// path, model and key.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn an_agent_runs_on_its_owners_model() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("HERMES_BOOT_MODEL_MS", "1000")]);
    fake.until(120_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    let replied = |w: &support::fake::World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let calls_of = |since: usize| model.calls.lock().unwrap()[since..].iter().filter(|c| c.path.ends_with("/chat/completions")).cloned().collect::<Vec<_>>();
    let config = || c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]);

    // its tier, through the route
    let before = model.calls.lock().unwrap().len();
    asked(&fake, &chat, &c, "hello on the route", replied).await;
    let calls = calls_of(before);
    assert!(!calls.is_empty() && calls.iter().all(|c| c.path == "/v1/chat/completions" && c.model == CHEAP_ID), "its tier, through the route: {calls:?}");

    // Decision 65: platform Fast uses High even with an old Low setting.
    // (the turn's own calls: with its tools, its last user message its
    // message; Hermes' title for the chat, an auxiliary call of its own
    // with no tools, asks for no reasoning, `none`, which the route takes
    // as `low`)
    let efforts = |calls: &[support::model::Call], said: &str| -> Vec<serde_json::Value> {
        let turns = calls.iter().filter(|c| c.body.get("tools").is_some() && c.body["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).is_some_and(|m| m["content"].to_string().contains(said)));
        turns.map(|c| c.body["reasoning_effort"].clone()).collect()
    };
    let high = efforts(&calls, "hello on the route");
    assert!(!high.is_empty() && high.iter().all(|e| e == "high"), "it thinks hard by default: {high:?}");
    fake.with(|w| {
        w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from_static(br#"{"tier":"cheap","reasoning":"low"}"#));
    });
    let before = model.calls.lock().unwrap().len();
    asked(&fake, &chat, &c, "hello thinking less", replied).await;
    let low = efforts(&calls_of(before), "hello thinking less");
    assert!(!low.is_empty() && low.iter().all(|e| e == "high"), "Fast's effort comes from the route: {low:?}");

    // its owner connects the provider and picks one of its models
    let placeholder = format!("fck_openrouter_{}", "0123456789abcdef0123456789abcdef");
    let base = format!("http://model.fragment.internal:{}/own/api/v1", model.addr.port());
    let id = "anthropic/claude-sonnet-5.5";
    let deep_id = "deepseek/deepseek-v4.1-flash";
    fake.with(|w| {
        w.computer["agents"][0]["credentials"] = json!([{ "provider": "openrouter", "kind": "own", "env": ["OPENROUTER_API_KEY"], "placeholder": placeholder, "hosts": ["openrouter.ai"], "modelBase": base }]);
        let agent_json = json!({"tier":"cheap","model":{"provider":"openrouter","id":id,"deep":{"provider":"openrouter","id":deep_id,"reasoning":"max"}},"reasoning":"low","color":"blue"}).to_string();
        w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from(agent_json));
    });
    let t = Instant::now();
    while !config().contains(&format!("  default: \"{id}\"\n")) {
        assert!(t.elapsed() < Duration::from_secs(30), "the profile never named its own model; its config:\n{}\nthe container said:\n{}", config(), c.logs());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let before = model.calls.lock().unwrap().len();
    asked(&fake, &chat, &c, "hello on my own model", replied).await;
    let calls = calls_of(before);
    let main: Vec<_> = calls.iter().filter(|c| c.body["messages"].to_string().contains("hello on my own model")).collect();
    assert!(!main.is_empty(), "the turn's model call: {calls:?}");
    let own_effort = efforts(&calls, "hello on my own model");
    assert!(!own_effort.is_empty() && own_effort.iter().all(|e| e == "low"), "BYO retains the owner's reasoning pick: {own_effort:?}");
    assert!(
        main.iter().all(|c| c.path == "/own/api/v1/chat/completions" && c.model == id && c.authorization.as_deref() == Some(format!("Bearer {placeholder}").as_str())),
        "its own model, at its provider, the placeholder its key: {main:?}"
    );
    assert!(!c.exec_out(&["cat", "/data/hermes/profiles/juniper--k3x9/config.yaml"]).contains("sk-or-"), "no key of the person's anywhere in its config");
    // `/model` shows the model it runs: its owner's, by its id
    let shown = model_shown(&fake, &chat, &c).await;
    assert!(shown.contains(id), "/model shows its own model: {shown:?}");

    // Its separate Deep selection is used by native background delegates.
    // The result's file still reaches the chat after the parent ended.
    let before = model.calls.lock().unwrap().len();
    let parent = asked(&fake, &chat, &c, "delegate the gate work", replied).await;
    within(&fake, &chat, &c, 90_000, "BYO Deep's background result and file", |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] != parent && r["attachments"].as_array().is_some_and(|a| a.iter().any(|a| a["name"] == "delegate.txt")))).await;
    let calls = calls_of(before);
    let child: Vec<_> = calls.iter().filter(|c| support::model::delegate_goal(&c.body)).collect();
    assert!(!child.is_empty(), "a real native delegate ran");
    assert!(child.iter().all(|c| c.path == "/own/api/v1/chat/completions" && c.model == deep_id && c.authorization.as_deref() == Some(format!("Bearer {placeholder}").as_str()) && c.tier.is_none() && c.body["reasoning_effort"] == "max" && c.body["max_tokens"] == 32768), "Deep uses its owner's model, credential, effort and output cap: {child:?}");
    let main: Vec<_> = calls.iter().filter(|c| c.body.get("tools").is_some() && !support::model::delegate_goal(&c.body)).collect();
    assert!(!main.is_empty() && main.iter().all(|c| c.model == id && c.body["reasoning_effort"] == "low"), "Fast keeps its own selection: {main:?}");
    assert!(config().contains("  fallback_providers: []\n"), "BYO never inherits platform Deep fallbacks");
    assert_eq!(c.logs().matches("\"boot.init\"").count(), 1, "both choices took effect without restarting");

    // disconnected: its tier again, through the route
    fake.with(|w| w.computer["agents"][0]["credentials"] = json!([]));
    let t = Instant::now();
    while !config().contains(&format!("  default: \"{CHEAP_ID}\"\n")) {
        assert!(t.elapsed() < Duration::from_secs(30), "the profile never went back to its tier; its config:\n{}", config());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let before = model.calls.lock().unwrap().len();
    asked(&fake, &chat, &c, "hello on the route again", replied).await;
    let calls = calls_of(before);
    assert!(!calls.is_empty() && calls.iter().all(|c| c.path == "/v1/chat/completions" && c.model == CHEAP_ID), "its tier again: {calls:?}");

    // the deployment's models change while it runs (a release): its view
    // names the new id, and the next turn's calls name it, nothing restarted
    let next = "z-ai/glm-5.4-flash";
    fake.with(|w| w.computer["models"]["choices"][0]["id"] = json!(next));
    let t = Instant::now();
    while !config().contains(&format!("  default: \"{next}\"\n")) {
        assert!(t.elapsed() < Duration::from_secs(30), "the profile never named the new id; its config:\n{}", config());
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let before = model.calls.lock().unwrap().len();
    asked(&fake, &chat, &c, "hello on the new model", replied).await;
    let calls = calls_of(before);
    assert!(!calls.is_empty() && calls.iter().all(|c| c.model == next), "the new id, read from its view: {calls:?}");
}

/// What `/model` (no model named) answers in the chat, its owner's command:
/// Hermes' own reply, no model call.
async fn model_shown(fake: &Fake, chat: &str, c: &Container) -> String {
    let said = fake.say(chat, &person("paul"), json!({ "kind": "command", "command": "model", "args": "" }));
    let t = fragment_bridge::records::turn_id("juniper--k3x9", chat, "chat", said["seq"].as_u64().unwrap());
    within(fake, chat, c, 120_000, "/model's end", ended_turn(chat, &t)).await;
    fake.with(|w| w.bodies(chat, "chat", "reply").into_iter().find(|r| r["turn"] == t.as_str())).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default()
}

// ---- SimpleX on our Hermes image (docs/bridge.md, "SimpleX") ----

/// What `c`'s screen port answers `method path` (with `body`, JSON) with:
/// its status and JSON.
fn screen_call(c: &Container, method: &str, path: &str, body: Option<&serde_json::Value>) -> (u16, serde_json::Value) {
    let (url, sent) = (format!("http://127.0.0.1:{}{path}", c.port(6080)), body.map(|b| b.to_string()).unwrap_or_default());
    let mut args = vec!["-s", "-X", method, "-w", "\n%{http_code}", url.as_str()];
    if body.is_some() {
        args.extend(["-H", "content-type: application/json", "--data-binary", sent.as_str()]);
    }
    let out = Command::new("curl").args(&args).output().expect("curl runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", "0"));
    (code.trim().parse().unwrap_or(0), serde_json::from_str(body).unwrap_or(serde_json::Value::Null))
}

/// `c`'s SimpleX link, as the page of `session` (its link ticket's nonce)
/// sees it, once `done` holds.
async fn simplex_until(c: &Container, session: &str, ms: u64, what: &str, done: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let t = Instant::now();
    // bounded by `ms`
    loop {
        let (code, v) = screen_call(c, "GET", &format!("/simplex/state?agent=juniper--k3x9&s={session}"), None);
        if code == 200 && done(&v) {
            return v;
        }
        assert!(t.elapsed() < Duration::from_millis(ms), "{what}: not within {ms} ms; last {code} {v}\n{}", c.logs().lines().filter(|l| l.contains("simplex")).collect::<Vec<_>>().join("\n"));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// How many SimpleX cores run in `c`.
fn simplex_cores(c: &Container) -> usize {
    c.exec_out(&["sh", "-c", "for p in /proc/[0-9]*/comm; do cat $p 2>/dev/null; done"]).lines().filter(|l| l.trim() == "simplex-chat").count()
}

/// Goal (SimpleX, decision 32, Paul's "work well across restarts and
/// updates"; a chat of its own since 2026-10-26): our Hermes image, always
/// on, links its agent to a person's SimpleX app from its screen port, by
/// its name as its title says it now (renamed before the link, and again
/// after it: the person's app follows), and makes its SimpleX chat for its
/// owner; the person's message lands there,
/// a turn of Hermes' asked as its owner, its session told the chat is their
/// phone, answered on SimpleX; words typed in that chat on the web, and a
/// routine with no chat while their home is that chat, are answered on
/// SimpleX too (one with nothing to tell, its `[SILENT]`, sends nothing),
/// and a reply in the agent's own chat is not; a voice note is
/// transcribed through the route and answered; a hold stops the core before
/// the image answers it and its copies name none of the core's databases;
/// a restart keeps the link; and a wake from a save older than the life
/// before it (a crash) heals the link with the forced sync, without an announcement,
/// and both ways work. Method: a lab (a local SMP and XFTP server, and the
/// person's simplex-chat) on a Docker network the image joins; the fake API
/// and the scripted model as every case here.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn simplex_on_the_hermes_image() {
    use support::simplex::{received, recovered, say, tag, Lab};
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let mut lab = Lab::up_with("hermes", true);
    let mut person = lab.start("person", false).await;
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let own = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    fake.with(|w| {
        w.computer["alwaysOn"] = json!(true);
        w.computer["generation"] = json!(1);
    });
    let net = format!("{}-net", lab.prefix);
    let xftp = lab.xftp.clone().expect("a lab with files");
    let servers = [("BRIDGE_SIMPLEX_SMP", lab.server.as_str()), ("BRIDGE_SIMPLEX_XFTP", xftp.as_str())];
    let c = Container::run_with(Runtime::Docker, &hermes_tag(), fake.addr.port(), model.addr.port(), &servers, &["--network", &net]);
    fake.until(180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    // its bridge's reads say the image does SimpleX (so its owner's Settings offer it)
    assert!(fake.with(|w| w.simplex_said) >= 1, "the bridge's read of its computer says SimpleX");
    simplex_until(&c, "", 60_000, "its SimpleX, off", |v| v["phase"] == "off").await;
    assert_eq!(simplex_cores(&c), 0, "nothing linked, no core");
    assert!(fake.with(|w| w.made.is_empty()), "nothing linked, no SimpleX chat");

    // linked from its screen port, as its owner's pane does: by the ticket
    // their Settings were given (none, no link: Hermes' tools reach this
    // port, and hold none)
    let (code, _) = screen_call(&c, "POST", "/simplex/link?agent=juniper--k3x9", None);
    assert_eq!(code, 403, "no ticket, no link");
    // renamed while its bridge runs, before it is linked (Paul's, 2026-10-26:
    // his app showed the name it had when its bridge started)
    let rename = |title: &str| fake.with(|w| w.fragments.get_mut("juniper--k3x9").expect("its fragment").title = title.into());
    rename("Basil");
    let ticket = fake.ticket("juniper", "link");
    let session = ticket["nonce"].as_str().expect("a nonce").to_string();
    let (code, _) = screen_call(&c, "POST", "/simplex/link?agent=juniper--k3x9", Some(&ticket));
    assert_eq!(code, 200, "its owner's ticket links it");
    let v = simplex_until(&c, &session, 60_000, "an invitation", |v| v["phase"] == "inviting").await;
    let hidden = simplex_until(&c, "", 1_000, "another page's view", |v| v["phase"] == "inviting").await;
    assert!(hidden.get("link").is_none() && hidden["hidden"] == true, "the invitation is the page's that asked alone: {hidden}");
    person.cmd(&format!("/connect {}", v["link"].as_str().expect("its link"))).await;
    simplex_until(&c, "", 90_000, "linked", |v| v["phase"] == "linked").await;
    assert!(fake.with(|w| w.doors.contains_key("juniper--k3x9")), "its door's key registered with the ticket");
    let met = person.wait(Duration::from_secs(60), |e| tag(e) == "contactConnected").await;
    let at_person = met["contact"]["contactId"].as_i64().expect("the agent, at the person's");
    // its name in the person's app: its title now, as it connected or just after
    let renamed = |name: &'static str| move |e: &serde_json::Value| tag(e) == "contactUpdated" && e["toContact"]["profile"]["displayName"] == name;
    if met["contact"]["profile"]["displayName"] != "Basil" {
        person.wait(Duration::from_secs(30), renamed("Basil")).await;
    }
    received(&mut person, Duration::from_secs(30), |got| got.iter().any(|t| t.contains("Hi, it's Basil. You're linked"))).await;
    // renamed while linked: its profile follows, within its read (10 s)
    let t0 = Instant::now();
    rename("Waffle. Bot");
    person.wait(Duration::from_secs(30), renamed("Waffle Bot")).await;
    eprintln!("simplex: a rename in the person's app {} ms after it", t0.elapsed().as_millis());
    // its SimpleX chat, made for its owner as it is linked
    fake.until(30_000, "its SimpleX chat made", |w| w.made.len() == 1).await;
    let chat = fake.with(|w| w.made[0].clone());
    assert!(chat.starts_with("juniper-simplex--") && fake.with(|w| w.fragments[&chat].title == "SimpleX"), "{chat}");

    // a message: in its SimpleX chat, Hermes' turn as its owner, answered on SimpleX
    let t0 = Instant::now();
    say(&mut person, at_person, "hello from SimpleX").await;
    let got = received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.starts_with("scripted:") && t.contains("hello from SimpleX"))).await;
    eprintln!("simplex: a message to Hermes' reply on SimpleX: {} ms ({got:?})", t0.elapsed().as_millis());
    assert!(fake.with(|w| w.records(&chat, "chat").iter().any(|r| r["body"]["relayed"]["via"] == "simplex")), "its message in its SimpleX chat");
    let asked = model.calls.lock().unwrap().iter().filter(|m| m.agent.as_deref() == Some("juniper--k3x9")).map(|m| m.body["messages"].to_string()).find(|m| m.contains("[paul] hello from SimpleX"));
    let asked = asked.expect("the model was asked as juniper, the message its owner's ([paul])");
    for said in [fragment_bridge::runtime::relay::wire::SIMPLEX_TOPIC, "never install, run or set up SimpleX", "Your owner's home is your chat juniper-chat"] {
        assert!(asked.contains(said), "its session says the chat is its owner's phone, its prompt never to set SimpleX up and where home is: {said}");
    }
    // words typed in its SimpleX chat on the web: answered on the phone too
    fake.say(&chat, "npub1paul", json!({ "text": "typed on the web" }));
    received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.starts_with("scripted:") && t.contains("typed on the web"))).await;
    // its home that chat (agent.json, as Settings writes it): a routine with no chat answered on the phone, the agent told so
    fake.with(|w| w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from(r#"{"tier":"cheap","home":"simplex"}"#)));
    let told = |m: &support::model::Call| m.body["messages"].to_string().contains("Your owner's home is their SimpleX, your chat juniper-simplex");
    let t0 = Instant::now();
    // (its prompt rewritten from agent.json within its 10 s read, then a fire)
    tokio::time::sleep(Duration::from_secs(12)).await;
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": "remind me to water the basil" })));
    received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.starts_with("scripted:") && t.contains("remind me to water the basil"))).await;
    eprintln!("simplex: a routine at home to its answer on SimpleX: {} ms", t0.elapsed().as_millis());
    assert!(model.calls.lock().unwrap().iter().rev().find(|m| m.agent.as_deref() == Some("juniper--k3x9")).is_some_and(told), "its prompt says its owner's home is their SimpleX");
    // a routine at home with nothing to tell, its answer `[SILENT]`: nothing
    // in its SimpleX chat, so nothing on the phone (below, with what it heard)
    let fired = fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": "check the basil; if it is fine, end this turn with exactly [SILENT]" })));
    let quiet = fragment_bridge::records::turn_id("juniper--k3x9", "juniper--k3x9", "tasks", fired["seq"].as_u64().expect("its seq"));
    fake.until(180_000, "the silent routine's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == quiet)).await;
    assert!(fake.with(|w| !w.bodies(&chat, "chat", "reply").iter().any(|r| r["turn"] == quiet)), "the silent routine says nothing in its SimpleX chat");
    // words typed in its own chat: answered there alone
    fake.say(&own, "npub1paul", json!({ "text": "typed in its own chat" }));
    fake.until(180_000, "its own chat's reply", |w| w.bodies(&own, "chat", "reply").iter().any(|b| b["text"].as_str().is_some_and(|t| t.contains("typed in its own chat")))).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    person.drain(Duration::from_millis(500)).await;
    let heard = received(&mut person, Duration::from_secs(1), |_| true).await;
    assert!(!heard.iter().any(|t| t.contains("typed in its own chat")), "a reply in its own chat stays there: {heard:?}");
    assert!(!heard.iter().any(|t| t.contains("silence marker") || t.contains("SILENT") || t.contains("check the basil")), "nor did the silent routine send the phone anything: {heard:?}");
    // the agent's own user finds no SimpleX core to run, and reads none of
    // the bridge's SimpleX state (its keys, its door's key, its databases)
    let as_agent = |cmd: &str| c.exec_code(&["/command/s6-setuidgid", "hermes", "bash", "-lc", cmd]);
    let (code, said) = as_agent("command -v simplex-chat");
    assert_ne!(code, 0, "simplex-chat is on no PATH of the agent's: {said}");
    let (code, said) = as_agent("/opt/fragment/bin/simplex-chat --version");
    assert_ne!(code, 0, "nor runs as the agent: {said}");
    for path in ["/data/simplex", "/data/simplex/juniper--k3x9/door.key", "/data/simplex/juniper--k3x9/sx_chat.db"] {
        let (code, said) = as_agent(&format!("ls {path} || cat {path}"));
        assert!(code != 0 && said.contains("Permission denied"), "{path} is the bridge's alone: {said}");
    }
    assert!(simplex_cores(&c) >= 1, "while the bridge's own core runs");

    // a voice note: transcribed through the route, its words the turn's, answered there
    let words = "please water the basil";
    let memo = lab.db_dir("person").join("files").join("memo.wav");
    std::fs::write(&memo, support::model::memo(words)).expect("the memo");
    let body = json!([{ "filePath": "/data/files/memo.wav", "msgContent": { "type": "voice", "text": "", "duration": 3 } }]);
    assert_eq!(tag(&person.cmd(&format!("/_send @{at_person} json {body}")).await), "newChatItems");
    let t0 = Instant::now();
    received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.starts_with("scripted:") && t.contains(words))).await;
    eprintln!("simplex: a voice note to its answer on SimpleX: {} ms", t0.elapsed().as_millis());
    let heard = model.calls.lock().unwrap().iter().filter(|m| m.path.ends_with("/audio/transcriptions")).count();
    assert!(heard >= 1, "transcribed through the route");

    // a reply's files, which Hermes attaches (MEDIA:): an MP3 a real encoder
    // made, in the person's app as a voice message of its length, and a PNG
    // as an image, each the chat's own attachment, whole
    let files = lab.db_dir("person").join("files");
    let attached = |w: &support::fake::World, file: &str| w.bodies(&chat, "chat", "reply").into_iter().filter_map(|r| r["attachments"].as_array().cloned()).flatten().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(file)));
    for (asked, kind, file) in [
        ("send: ffmpeg -loglevel error -f lavfi -i sine=frequency=440:duration=2 -ac 1 -y /tmp/hello.mp3 && echo made=/tmp/hello.mp3", "voice", "hello.mp3"),
        ("send: echo iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg== | base64 -d > /tmp/dot.png && echo made=/tmp/dot.png", "image", "dot.png"),
    ] {
        let t0 = Instant::now();
        say(&mut person, at_person, asked).await;
        let (content, got) = support::simplex::received_file(&mut person, &files, kind, Duration::from_secs(180)).await;
        eprintln!("simplex: {file} as {content} in the person's app {} ms after it was asked", t0.elapsed().as_millis());
        let a = fake.with(|w| attached(w, file)).unwrap_or_else(|| panic!("{file} is the chat's reply's attachment"));
        assert_eq!(a["sha256"].as_str(), Some(support::simplex::sha256_of(&got).as_str()), "{file}, whole");
        if kind == "voice" {
            assert_eq!(content["duration"], json!(2), "its length, as the encoder made it: {content}");
        }
    }
    let t0 = Instant::now();
    // bounded: a minute, the uploads' ends having come already
    while !c.exec_out(&["sh", "-c", "ls -A /data/simplex/juniper--k3x9/out"]).trim().is_empty() {
        assert!(t0.elapsed() < Duration::from_secs(60), "their copies let go once uploaded");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // the hold: the core stopped before the image answers, none of its databases copied
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold\n{}", c.logs().lines().filter(|l| l.contains("simplex") || l.contains("held")).collect::<Vec<_>>().join("\n")));
    assert_eq!(simplex_cores(&c), 0, "no core under the hold");
    assert!(!left_out.iter().any(|l| l.contains("simplex")), "its copies name none of the core's databases: {left_out:?}");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("simplex-hermes");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("save.tar");
    save_data(&c, &left_out, &save);
    unhold(&c);
    simplex_until(&c, "", 30_000, "its core again", |v| v["running"] == true).await;

    // after the save: an exchange the save does not hold
    say(&mut person, at_person, "said after the save").await;
    received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.contains("said after the save"))).await;

    // a restart, its disk kept: linked still, and answering
    c.restart();
    simplex_until(&c, "", 180_000, "linked and running after a restart", |v| v["phase"] == "linked" && v["running"] == true).await;
    say(&mut person, at_person, "after the restart").await;
    received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.contains("after the restart"))).await;

    // a crash: the next start wakes from the save before the exchange
    let (took, _) = c.sigterm();
    eprintln!("simplex: stopped ({} ms)", took.as_millis());
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    fake.with(|w| {
        w.computer["generation"] = json!(3);
        w.computer["restored"] = json!({ "generation": 3, "rollback": true, "from": "backup", "at": 1 });
    });
    let c = Container::run_with(Runtime::Docker, &hermes_tag(), fake.addr.port(), model.addr.port(), &[servers[0], servers[1], ("RESTORE_PENDING", "1")], &["--network", &net]);
    c.restore(&save);
    let (code, said) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {said}");
    let t0 = Instant::now();
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    recovered(&mut person, at_person, Duration::from_secs(240), || {
        c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).any(|e| e["event"] == "simplex.told" && e["agent"] == "juniper--k3x9" && e["notice"] == "Resynced")
    }).await;
    eprintln!("simplex: woken from an older save, both ends synchronized {} ms after the gate", t0.elapsed().as_millis());
    say(&mut person, at_person, "after the rollback").await;
    let replies = received(&mut person, Duration::from_secs(180), |got| got.iter().any(|t| t.starts_with("scripted:") && t.contains("after the rollback"))).await;
    assert_eq!(replies.len(), 1, "only the requested reply, with no restart announcement: {replies:?}");
    let relayed = fake.with(|w| w.records(&chat, "chat").iter().filter(|r| r["body"]["relayed"]["via"] == "simplex").count());
    eprintln!("simplex: {relayed} relayed records on its SimpleX chat");
    assert!(fake.with(|w| w.made.as_slice() == std::slice::from_ref(&chat)), "its SimpleX chat found again after the restarts, never made twice");
}

/// Goal (#627; the review of #664): a step says how its call ended, as
/// real Hermes observed it (its `post_tool_call`; its progress text is
/// off): done, or failed with its exit code, blocked before it ran, past
/// its time (the terminal's own timeout, its exit code 124: since v0.23
/// Hermes' generic tool deadline never cuts a terminal call short of the
/// terminal's own), stopped by its owner; each with Hermes' preview of the
/// call, never its output. Method: a command each, the timed-out one given
/// 4 s (the call's `timeout`); a call carrying Hermes' context-compression
/// marker is one it refuses to run. And the
/// image's plugin keeps a turn's steps however many runs start after it,
/// while it calls tools.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn a_step_says_how_its_call_ended() {
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("talk", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 120_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    // the plugin's memory of the person's turns keeps one still calling
    // tools past many newer runs (tests/activity_turns.py)
    let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "env", "HOME=/data/hermes", "HERMES_HOME=/data/hermes", "/opt/hermes/.venv/bin/python", "-c", include_str!("activity_turns.py")]);
    assert_eq!(code, 0, "a busy turn keeps its steps: {said}");
    let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "/opt/hermes/.venv/bin/python", "-c", include_str!("checkout.py")]);
    assert_eq!(code, 0, "local edits reach both agents: {said}");
    let ended = |w: &support::fake::World, t: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t);
    let steps = |t: &str| fake.with(|w| w.bodies(&chat, "work", "turn.step").into_iter().filter(|s| s["turn"] == t).collect::<Vec<_>>());
    let check = |preview: &str, got: &[serde_json::Value], status: &str, excerpt: &str| {
        eprintln!("{preview}: {got:?}");
        assert_eq!(got.len(), 1, "{preview}: one step, its end's: {}", told(&fake, &chat, &c));
        let s = &got[0];
        assert_eq!((&s["tool"], &s["args"], &s["status"], &s["ok"], &s["excerpt"]), (&json!("terminal"), &json!(preview), &json!(status), &json!(status == "completed"), &json!(excerpt)), "{preview}: {s}");
        assert!(s["tool_call_id"].as_str().is_some_and(|id| !id.is_empty()) && s["duration_ms"].is_u64(), "{s}");
        assert!(!s.to_string().contains("-42"), "never its output: {s}");
    };
    let marked = "echo ⟪HERMES-CONTEXT-COMPRESSION: 12 of 40 chars";
    // Hermes' preview of a command of two: its first, and how many more
    for (asked_as, preview, status, excerpt) in [("run: echo done-$((40+2))", "echo done-$((40+2))", "completed", "Exit code: 0"), ("run: echo failed-$((40+2)); exit 7", "echo failed-$((40+2)) + 1 command", "failed", "Exit code: 7"), (&format!("run: {marked}"), marked, "blocked", ""), ("run within 4s: sleep 9", "sleep 9", "failed", "Exit code: 124")] {
        let turn = asked(&fake, &chat, &c, asked_as, ended).await;
        check(preview, &steps(&turn), status, excerpt);
    }
    // its owner's Stop while the first of two runs: that one is killed (as
    // Hermes says it, a command that failed with 130); the second never
    // starts, and Hermes says nothing of it (v0.21.7 says `cancelled` only
    // of a call it abandons or skips before any starts): no step
    let said = fake.say(&chat, &person("paul"), json!({ "text": "both: sleep 3 | echo never-ran" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    within(&fake, &chat, &c, 60_000, "the command running", |_| c.exec(&["pgrep", "-f", "^sleep 3$"])).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    within(&fake, &chat, &c, 60_000, "the stopped turn's end", |w| ended(w, &turn)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    check("sleep 3", &steps(&turn), "failed", "Exit code: 130");
}

/// Builds wheels of a package each (`<name>`, its `OK` being `<name>-ok`)
/// in `/tmp/wheels`, with the image's Python: an install's input that
/// needs no index.
const TEST_WHEELS: &str = r#"import base64, hashlib, os, sys, zipfile
os.makedirs('/tmp/wheels', exist_ok=True)
for name in sys.argv[1:]:
    info = f'{name}-1.0.dist-info'
    files = {f'{name}/__init__.py': f'OK = "{name}-ok"\n', f'{info}/METADATA': f'Metadata-Version: 2.1\nName: {name}\nVersion: 1.0\n', f'{info}/WHEEL': 'Wheel-Version: 1.0\nGenerator: fragment-test\nRoot-Is-Purelib: true\nTag: py3-none-any\n'}
    digest = lambda text: base64.urlsafe_b64encode(hashlib.sha256(text.encode()).digest()).rstrip(b'=').decode()
    files[f'{info}/RECORD'] = ''.join(f'{p},sha256={digest(t)},{len(t.encode())}\n' for p, t in files.items()) + f'{info}/RECORD,,\n'
    with zipfile.ZipFile(f'/tmp/wheels/{name}-1.0-py3-none-any.whl', 'w') as z:
        for p, t in files.items():
            z.writestr(p, t)
"#;

/// The boot's `python.env` events so far, in order.
fn python_envs(c: &Container) -> Vec<serde_json::Value> {
    c.logs().lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).filter(|e| e["event"] == "python.env" || e["event"] == "python.failed").collect()
}

/// Waits (bounded) until the boot has said `n` things of its Python
/// environment; the last.
async fn python_env_said(c: &Container, n: usize) -> serde_json::Value {
    let t = Instant::now();
    loop {
        let said = python_envs(c);
        if said.len() >= n {
            return said[n - 1].clone();
        }
        assert!(t.elapsed() < Duration::from_secs(60), "the boot said nothing of its Python environment: {said:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Goal (Paul's prod agent, 2026-11-02: no `pip`, `uv` only inside Hermes'
/// tool store, the image's Python read-only): an agent's terminal has `uv`
/// and the computer's Python environment, so `pip install` and `uv pip
/// install` work, and what they install is kept across a restart and a
/// sleep (a save restored into a fresh container, as every wake and image
/// update starts) (docs/computers.md, "Python in our Hermes image").
/// Valid: both installs import in the terminal, beside the image's own
/// document libraries, by `python` and `python3`. Restart and wake: they
/// still import, the boot keeping the environment, and so after an image
/// update whose Python is the same minor release at another path (Codex on
/// #989), the old path kept or gone, and one bound to that old path
/// rebound to the stable name. Invalid: one made for another Python is set aside, its packages
/// listed for `pip install -r`, and a new one with pip made. Replay: the
/// start after keeps that one.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn the_computers_python_keeps_what_its_agents_install() {
    let (fake, model, chat, c) = hermes_running().await;
    let made = python_env_said(&c, 1).await;
    assert_eq!(made["event"], "python.env", "{made}");
    assert_eq!(made["plan"], "Make", "a first start makes it: {made}");
    // its Python by the name every image links it at, which uv keeps
    let (link, cfg) = (c.exec_out(&["readlink", "/data/work/python/bin/python"]), c.exec_out(&["cat", "/data/work/python/pyvenv.cfg"]));
    eprintln!("python env: bin/python -> {}pyvenv.cfg:\n{cfg}", link);
    assert_eq!(link.trim(), "/usr/local/bin/python3");
    assert!(cfg.lines().any(|l| l == "home = /usr/local/bin"), "{cfg}");
    let wheels = c.exec_code(&["/command/s6-setuidgid", "hermes", "/usr/local/bin/python3", "-c", TEST_WHEELS, "by_pip", "by_uv"]);
    assert_eq!(wheels.0, 0, "the test's wheels: {}", wheels.1);

    // what each prints is computed, never in the command: a failing
    // command's traceback quotes its source
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp && which python python3 pip uv && echo \"venv=$VIRTUAL_ENV\" && pip install --no-index /tmp/wheels/by_pip-1.0-py3-none-any.whl && uv pip install --offline /tmp/wheels/by_uv-1.0-py3-none-any.whl && python -c 'import by_pip, by_uv; print(by_pip.OK, by_uv.OK)' && python -c 'import reportlab, pypdf, pdfplumber, pypdfium2, pymupdf; print(\"pdf\", 6 * 7)' && python3 -c 'import docx, pptx, openpyxl; print(\"office\", 6 * 7)'").await;
    for seen in ["/data/work/python/bin/python\\n", "/data/work/python/bin/python3\\n", "/data/work/python/bin/pip", "/usr/local/bin/uv", "venv=/data/work/python\\n", "by_pip-ok by_uv-ok", "pdf 42", "office 42"] {
        assert!(said.contains(seen), "{seen:?} in what the terminal said: {said}");
    }
    let imported = "run: cd /tmp && python -c 'import by_pip, by_uv; print(by_pip.__file__, by_uv.OK)'";

    // restart: the boot keeps it, and what was installed imports
    c.restart();
    assert_eq!(python_env_said(&c, 2).await["plan"], "Keep");
    let said = tool_said(&fake, &chat, &c, imported).await;
    assert!(said.contains("/data/work/python/lib/python3.14/site-packages/by_pip/__init__.py by_uv-ok"), "after a restart: {said}");

    // a sleep: held, saved, stopped; a fresh container wakes from the save
    let left_out = hold(&c).unwrap_or_else(|| panic!("no answer to the hold; {}", told(&fake, &chat, &c)));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("python-env");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("asleep.tar");
    save_data(&c, &left_out, &save);
    c.sigterm();
    drop(c);
    fake.until(30_000, "its sockets closed", |w| w.follows() == 0).await;
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[("RESTORE_PENDING", "1")]);
    c.restore(&save);
    let (code, checked) = c.exec_code(&["/usr/local/bin/computer-check"]);
    assert_eq!(code, 0, "the save checks: {checked}");
    assert!(c.exec(&["touch", "/run/computer/restored"]));
    assert_eq!(python_env_said(&c, 1).await["plan"], "Keep", "a wake keeps it");
    let said = tool_said(&fake, &chat, &c, imported).await;
    assert!(said.contains("by_uv-ok"), "after a sleep: {said}");

    // an image update whose Python is the same minor release at another
    // path (upstream's store names each release by its own): the
    // environment runs the Python the image links, and keeps what it holds
    let linked = c.exec_out(&["readlink", "/usr/local/bin/python3"]);
    let old = linked.trim().strip_suffix("/bin/python3").unwrap_or_else(|| panic!("the image links its Python: {linked:?}")).to_string();
    let next = format!("{old}-next");
    assert!(c.exec(&["cp", "-a", &old, &next]) && c.exec(&["ln", "-sfn", &format!("{next}/bin/python3"), "/usr/local/bin/python3"]));
    c.restart();
    assert_eq!(python_env_said(&c, 2).await["plan"], "Keep", "a Python of the same minor release at another path keeps it");
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp && python -c 'import sys, by_uv; print(\"base\", sys.base_prefix, by_uv.OK)'").await;
    // the path's end: what the terminal says masks a run of digits in it
    assert!(said.contains("-next by_uv-ok") && said.contains("base /opt/hermes/tools/python-"), "it runs the newly linked Python ({next}), its packages kept: {said}");

    // one bound to the store's own path (as another uv may bind it), and
    // that path gone, as an update of the same minor release leaves it:
    // the start rebinds it to the stable name, and keeps it
    let real = c.exec_out(&["readlink", "-f", &format!("{old}/bin/python3")]);
    assert!(c.exec(&["sh", "-c", &format!("ln -sfn '{}' /data/work/python/bin/python && sed -i 's|^home = .*|home = {old}/bin|' /data/work/python/pyvenv.cfg", real.trim())]));
    assert!(c.exec(&["mv", &old, &format!("{old}.gone")]));
    c.restart();
    assert_eq!(python_env_said(&c, 3).await["plan"], "Keep", "rebound, then kept");
    assert!(c.logs().contains("\"event\":\"python.rebound\""), "it said it rebound");
    assert_eq!(c.exec_out(&["readlink", "/data/work/python/bin/python"]).trim(), "/usr/local/bin/python3");
    assert!(c.exec_out(&["cat", "/data/work/python/pyvenv.cfg"]).lines().any(|l| l == "home = /usr/local/bin"));
    let ran = c.exec_out(&["/command/s6-setuidgid", "hermes", "/data/work/python/bin/python", "-c", "import sys, by_uv; print(sys.base_prefix, by_uv.OK)"]);
    assert_eq!(ran.trim(), format!("{next} by_uv-ok"), "the old path gone, it runs the linked Python, packages kept");
    assert!(c.exec(&["mv", &format!("{old}.gone"), &old]));

    // one made for another Python: set aside, listed, and made again
    assert!(c.exec(&["sed", "-i", "s/^version_info = .*/version_info = 3.13.5/", "/data/work/python/pyvenv.cfg"]));
    assert!(c.exec(&["mv", "/data/work/python/lib/python3.14", "/data/work/python/lib/python3.13"]));
    c.restart();
    let remade = python_env_said(&c, 4).await;
    assert_eq!((remade["plan"].as_str(), remade["set_aside"].as_str()), (Some("SetAside(Some(\"3.13\"))"), Some("/data/work/python.3.13")), "{remade}");
    assert_eq!(c.exec_out(&["cat", "/data/work/python.3.13/requirements.txt"]), "by_pip==1.0\nby_uv==1.0\n");
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp && pip --version && python -c 'import by_pip' || echo by_pip-gone").await;
    assert!(said.contains("/data/work/python/lib/python3.14/site-packages/pip") && said.contains("by_pip-gone"), "a new one, with pip and without the old packages: {said}");
    c.restart();
    assert_eq!(python_env_said(&c, 5).await["plan"], "Keep", "the start after keeps the new one");
    assert_eq!(c.exec_out(&["ls", "/data/work"]).lines().filter(|l| l.starts_with("python")).collect::<Vec<_>>(), ["python", "python.3.13"], "set aside once");
}

/// An agent's own Playwright, Python's: a screenshot and a PDF of a page,
/// with a plain `chromium.launch()`.
const PLAYWRIGHT_PY: &str = r#"from playwright.sync_api import sync_playwright
with sync_playwright() as p:
    b = p.chromium.launch()
    page = b.new_page()
    page.set_content("<h1>hello from python</h1>")
    page.screenshot(path="/tmp/pw/py.png")
    page.pdf(path="/tmp/pw/py.pdf")
    print("python-chromium", b.version)
    # a page's video, through the FFmpeg Playwright finds
    context = b.new_context(record_video_dir="/tmp/pw/video")
    context.new_page().set_content("<h1>a video</h1>")
    context.close()
    import pathlib
    print("videos", sum(1 for v in pathlib.Path("/tmp/pw/video").glob("*.webm") if v.stat().st_size > 0))
    b.close()
"#;

/// The same, Node's.
const PLAYWRIGHT_JS: &str = r#"const { chromium } = require('playwright');
chromium.launch().then(async b => {
  const page = await b.newPage();
  await page.setContent('<h1>hello from node</h1>');
  await page.screenshot({ path: '/tmp/pw/js.png' });
  await page.pdf({ path: '/tmp/pw/js.pdf' });
  console.log('node-chromium', b.version());
  await b.close();
}).catch(e => { console.error(e); process.exit(1); });
"#;

/// Goal (Paul, 2026-11-02): an agent's own Python and Node code run
/// Playwright with a plain `chromium.launch()` on the system Chromium, the
/// desktop's (Chrome for Testing fails Cloudflare's bot check where it
/// passes), with no browser downloaded; and unzip, zip, jq and sqlite3
/// run. Method: through the agent's terminal, a Python script (in the
/// computer's Python environment) and a Node script each take a screenshot
/// and print a PDF, saying their browser's version, which is the system
/// Chromium's; each tool does its work; and no browser was downloaded.
/// Invalid: `playwright install`, by either runtime as the agent's user,
/// answers at once, never waiting on its lock in a directory of root's.
#[tokio::test]
#[ignore = "needs Docker: cargo test -p fragment-bridge --test docker -- --ignored"]
async fn playwright_runs_the_system_chromium_and_the_small_tools_run() {
    let (fake, _model, chat, c) = hermes_running().await;
    python_env_said(&c, 1).await;
    let system = c.exec_out(&["/usr/bin/chromium", "--version"]);
    let version = system.split_whitespace().nth(1).unwrap_or_else(|| panic!("the system Chromium's version: {system:?}")).to_string();
    for (path, text) in [("/tmp/pw/pw.py", PLAYWRIGHT_PY), ("/tmp/pw/pw.js", PLAYWRIGHT_JS)] {
        let (code, said) = c.exec_code(&["/command/s6-setuidgid", "hermes", "sh", "-c", "mkdir -p /tmp/pw && printf '%s' \"$1\" > \"$2\"", "sh", text, path]);
        assert_eq!(code, 0, "{path}: {said}");
    }
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp/pw && python pw.py && node pw.js && python -c 'import sys; [print(f, open(f, \"rb\").read(5)) for f in sys.argv[1:]]' py.png py.pdf js.png js.pdf").await;
    for seen in [format!("python-chromium {version}"), format!("node-chromium {version}"), "videos 1".into(), r"py.png b'\\x89PNG\\r'".into(), "py.pdf b'%PDF-'".into(), r"js.png b'\\x89PNG\\r'".into(), "js.pdf b'%PDF-'".into()] {
        assert!(said.contains(&seen), "{seen:?} in what the terminal said: {said}");
    }
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp/pw && zip -q t.zip pw.py && unzip -l t.zip | grep -c pw.py && echo '{\"n\": 42}' | jq .n && sqlite3 :memory: 'select 6 * 7' && playwright --version").await;
    let lines: Vec<&str> = said.split("\\n").map(str::trim).collect();
    let pinned = include_str!("../../hermes/playwright-requirements.txt").lines().find_map(|l| l.strip_prefix("playwright==")).and_then(|v| v.split_whitespace().next()).expect("the lock pins playwright");
    let release = format!("Version {pinned}");
    for seen in ["1", "42", release.as_str()] {
        assert!(lines.iter().any(|l| l.contains(seen)), "{seen:?} in what the terminal said: {said}");
    }
    assert!(said.contains("\"exit_code\": 0"), "each ran: {said}");
    // `playwright install`, as the agent's user, answers at once (Codex on
    // #991: Playwright's own waits ten minutes on a lock in a directory of
    // root's): Chromium, or no browser named, is installed already; another
    // is root's
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp && s=$(date +%s) && timeout 60 playwright install && timeout 60 playwright install chromium && timeout 60 python -m playwright install --with-deps chromium && { timeout 60 playwright install firefox; echo \"firefox=$?\"; } && echo \"took=$(( $(date +%s) - s ))\"").await;
    assert_eq!(said.matches("Playwright's Chromium is installed already").count(), 3, "each install of Chromium says so: {said}");
    assert!(said.contains("firefox=1") && said.contains("firefox can only be installed as root here (sudo playwright install firefox)"), "another browser is root's: {said}");
    let took: u64 = said.split("took=").nth(1).and_then(|r| r.split(|ch: char| !ch.is_ascii_digit()).next()).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("how long: {said}"));
    assert!(took < 10, "at once, not after Playwright's lock: {took} s");
    // what it suggests (Codex on #991): `sudo playwright install chromium`
    // fetches nothing, and a browser `sudo` installs goes where the agent's
    // own launch looks (sudo keeps PLAYWRIGHT_BROWSERS_PATH): its dry run's
    // place is the one the agent's Playwright resolves
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp/pw && sudo playwright install chromium && echo \"sudo-chromium=$?\" && at=$(sudo playwright install --dry-run firefox | sed -n 's|^ *Install location: *\\(.*/firefox-[0-9]*\\)$|\\1|p') && [ -n \"$at\" ] && mine=$(python -c 'from playwright.sync_api import sync_playwright; p = sync_playwright().start(); print(p.firefox.executable_path); p.stop()') && case \"$mine\" in \"$at\"/*) echo \"firefox-where-$((6 * 7))\" ;; *) echo \"sudo $at, the agent $mine\" ;; esac").await;
    assert!(said.contains("sudo-chromium=0") && !said.contains("MiB") && !said.contains("downloaded to"), "sudo installs no Chromium, nor its FFmpeg: {said}");
    assert!(!said.contains("Removing unused browser"), "nor collects Hermes' tools: {said}");
    // an install location was read (empty, `"$at"/*` is `/*`, which any
    // absolute path matches: Codex on #991)
    assert!(said.contains("firefox-where-42"), "a browser sudo installs is where the agent looks: {said}");
    // `uninstall`, which collects regardless, is refused in Hermes' store
    let said = tool_said(&fake, &chat, &c, "run: cd /tmp/pw && { sudo playwright uninstall --all; echo \"uninstall=$?\"; } && { timeout 60 playwright uninstall; echo \"mine=$?\"; }").await;
    assert!(said.contains("uninstall=1") && said.contains("mine=1") && said.contains("would remove Hermes' own tools"), "{said}");
    let store = c.exec_out(&["ls", "/opt/hermes/tools"]);
    assert!(store.lines().any(|l| l.starts_with("ffmpeg-9")), "Hermes' FFmpeg is kept: {store}");
    let browsers = c.exec_out(&["sh", "-c", "ls /opt/hermes/tools | grep chromium"]);
    assert_eq!(browsers.lines().count(), 2, "Playwright's two names for the system Chromium, no Chrome for Testing; none downloaded: {browsers}");
}

/// Goal: a deck builds in an agent's own terminal on the Hermes image as
/// the slides skill says (templates/skills/skills/creative/slides-finite),
/// with the environment Hermes gives that terminal (its `HOME` and its
/// `TMPDIR`, both its work under `/data/work`), and its build is the one the
/// e2e serves. Method: juniper's terminal (the scripted model's `run:`), in
/// a deck folder in its work whose `site/` is the e2e's prebuilt starter
/// deck (crates/e2e/fixtures/slides-site): `node scripts/build.mjs --check`
/// installs the locked toolchain (`npm ci`, through the image's npm and its
/// 14-day release cooldown) where the skill says it is kept,
/// `~/.local/share/open-slide/<lock hash>` (Paul: kept on purpose, so the
/// next build needs no install), links it, builds the deck aside, and finds
/// `site/` that build byte for byte; npm's download cache is gone, and
/// nothing of the install is in `TMPDIR`; then a build, of another deck in
/// the work, installs nothing and writes its page. Invalid: a fixture its
/// inputs no longer make, a toolchain in `TMPDIR` or not where the skill
/// says, a cache left behind, a lock the cooldown refuses, a second
/// install. It needs npm's registry, so it runs by name only, never in the
/// queue's Docker lane: skipped without `FRAGMENT_DOCKER_SLIDES=1`.
#[tokio::test]
#[ignore = "needs Docker and npm's registry: FRAGMENT_DOCKER_SLIDES=1 cargo test -p fragment-bridge --test docker -- --ignored --exact a_slides_deck_builds_in_an_agents_terminal"]
async fn a_slides_deck_builds_in_an_agents_terminal() {
    if std::env::var("FRAGMENT_DOCKER_SLIDES").is_err() {
        eprintln!("skip: FRAGMENT_DOCKER_SLIDES=1 installs open-slide from npm's registry");
        return;
    }
    build(&repo_dir(), "images/hermes/Dockerfile", &hermes_tag());
    let fake = Fake::start("0.0.0.0:0", &["juniper"]).await;
    let model = Model::start("0.0.0.0:0").await;
    let chat = fake.chat("slides", &["juniper"]);
    let c = Container::run(&hermes_tag(), fake.addr.port(), model.addr.port(), &[]);
    within(&fake, &chat, &c, 180_000, "Hermes' bridge to follow its chat", |w| w.follows() >= 2).await;
    // two decks in its work, as `fragment new` puts them there, the first's
    // site the e2e's prebuilt deck
    let work = "/data/work/juniper--k3x9";
    for (from, to) in [("templates/slides", "/tmp/deck-src"), ("crates/e2e/fixtures/slides-site", "/tmp/site-src")] {
        let cp = Command::new(docker()).args(["cp", &format!("{}/.", repo_dir().join(from).display()), &format!("{}:{to}", c.id)]).output().expect("docker runs");
        assert!(cp.status.success(), "docker cp {from}: {}", String::from_utf8_lossy(&cp.stderr));
    }
    let setup = format!("cp -r /tmp/deck-src {work}/deck && rm -rf {work}/deck/site && cp -r /tmp/site-src {work}/deck/site && cp -r /tmp/deck-src {work}/second && chown -R hermes {work}/deck {work}/second");
    let (code, out) = c.exec_code(&["sh", "-c", &setup]);
    assert_eq!(code, 0, "the decks in its work: {out}");
    let checked = tool_said(&fake, &chat, &c, &format!("run: echo tmpdir=$TMPDIR home=$HOME; cd {work}/deck && node scripts/build.mjs --check > check.log 2>&1; echo exit=$?")).await;
    let log = c.exec_out(&["cat", &format!("{work}/deck/check.log")]);
    let (tmpdir, home) = (said(&checked, "tmpdir"), said(&checked, "home"));
    let real = |p: &str| c.exec_out(&["realpath", "-e", p]).trim().to_string();
    assert_eq!((real(&tmpdir), real(&home)), (format!("{work}/tmp"), format!("{work}/home")), "the terminal's own TMPDIR and HOME, as Hermes gives them: {checked}");
    assert!(said(&checked, "exit") == "0" && log.contains("byte for byte"), "the e2e's prebuilt deck is the template's build, made again in the terminal: {checked} {log}");
    assert!(log.contains("installing open-slide"), "the first build installs: {log}");
    let kept = format!("{work}/home/.local/share/open-slide");
    let link = real(&format!("{work}/deck/node_modules"));
    assert!(link.starts_with(&format!("{kept}/")) && link.ends_with("/node_modules"), "the toolchain is kept where the skill says, {kept}: {link}");
    assert_eq!(c.exec_out(&["ls", "-A", &kept]).split_whitespace().count(), 1, "one version kept, no staging left");
    let caches = c.exec_out(&["sh", "-c", &format!("find {kept} {work}/tmp -name .npm-cache -o -name _cacache | head")]);
    assert!(caches.trim().is_empty(), "npm's download cache is gone: {caches}");
    let in_tmp = c.exec_out(&["sh", "-c", &format!("du -sm {work}/tmp | cut -f1")]).trim().parse::<u64>().unwrap_or(u64::MAX);
    assert!(in_tmp < 10, "nothing of the install is in TMPDIR: {in_tmp} MB");
    let kept_mb = c.exec_out(&["sh", "-c", &format!("du -sm {kept} | cut -f1")]);
    let built = tool_said(&fake, &chat, &c, &format!("run: cd {work}/second && node scripts/build.mjs > build.log 2>&1; echo exit=$?")).await;
    let log = c.exec_out(&["cat", &format!("{work}/second/build.log")]);
    let page = c.exec_out(&["cat", &format!("{work}/second/site/index.html")]);
    assert!(said(&built, "exit") == "0" && !log.contains("installing") && page.contains("/slides-live.js"), "another deck builds with the kept toolchain, installing nothing: {built} {log}");
    eprintln!("slides: kept toolchain {} MB, TMPDIR {in_tmp} MB", kept_mb.trim());
}
