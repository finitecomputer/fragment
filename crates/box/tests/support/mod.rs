//! What the tests that run a box's `stack::run` as a child process share:
//! a stand-in engine that records what it is asked, a release whose celld
//! takes the box's settings, and a box's config.

#![allow(dead_code)]

use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fragment_box::config::Config;
use fragment_box::release::{Manifest, Release, MANIFEST};

/// The name of the engine's container of a computer of the node on
/// `project`, as celld names one (crates/devstack/src/celld.rs `dev_node`
/// and `container_prefix`, after the fork's): what dev's cleanup removes.
pub fn computer_on(project: &Path) -> String {
    use sha2::Digest as _;
    let canonical = fs::canonicalize(project).unwrap();
    let node = format!("dev-{}", &format!("{:x}", sha2::Sha256::digest(canonical.as_os_str().as_encoded_bytes()))[..12]);
    format!("celld-{}-computer-1", &format!("{:x}", sha2::Sha256::digest(node.as_bytes()))[..6])
}

/// A stand-in for the sandcastle engine on `socket`: healthy, holding one
/// computer of the running box's (`computer`) and an image builder of
/// celld's whose celld is gone (its owner's label, as the fork's
/// krun_build.rs writes it, naming a pid past `pid_max`), and recording
/// every request it is sent.
pub fn engine(socket: &Path, computer: String) -> Arc<Mutex<Vec<String>>> {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let listener = UnixListener::bind(socket).unwrap();
    let seen = Arc::clone(&asked);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { return };
            let mut line = String::new();
            {
                // the whole request read before the answer: a socket closed
                // with bytes it never read resets its peer, which then may
                // never see the answer (FIN-1146)
                let mut reader = BufReader::new(&mut conn);
                reader.read_line(&mut line).unwrap_or(0);
                let mut length = 0usize;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':') {
                        if name.trim().eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let _ = reader.read_exact(&mut vec![0; length]);
            }
            let ask = line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
            seen.lock().unwrap().push(ask.clone());
            let (status, body) = match ask.as_str() {
                "GET /v1/health" => (200, "{}".to_string()),
                "GET /v1/containers" => (200, format!(r#"[{{"name":"{computer}"}},{{"name":"celld-builder"}}]"#)),
                "GET /v1/containers/celld-builder" => (200, r#"{"name":"celld-builder","labels":{"celld-builder":"4194305-1"}}"#.to_string()),
                a if a.starts_with("POST /v1/containers/") && a.ends_with("/destroy") => (200, "{}".to_string()),
                _ => (404, "{}".to_string()),
            };
            let _ = write!(conn, "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    asked
}

/// A release at `root`: its manifest, its cell's config, and a celld that
/// takes the box's settings and knows each it relies on (tests/egress.rs).
pub fn release(root: &Path) -> Release {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = root.join("releases/r1");
    fs::create_dir_all(dir.join("bin")).unwrap();
    let celld = dir.join("bin/celld");
    fs::write(
        &celld,
        "#!/bin/sh\n\
         case \"$CELLD_KEEP_CONTAINERS\" in \"\"|0|1) ;; *) echo \"CELLD_KEEP_CONTAINERS must be 0 or 1\" >&2; exit 1;; esac\n\
         case \"$CELLD_MEMORY_MB\" in \"\") ;; *[!0-9]*) echo \"CELLD_MEMORY_MB: bad\" >&2; exit 1;; esac\n\
         case \"$CELLD_EGRESS_SERVICES\" in *:*) echo celld;; \"\") echo celld;; *) echo \"CELLD_EGRESS_SERVICES: bad\" >&2; exit 1;; esac\n",
    )
    .unwrap();
    fs::set_permissions(&celld, fs::Permissions::from_mode(0o755)).unwrap();
    // its cell's config, as a box release's: no doors' class
    // (`stack::runs_doors`, which a start reads before its door)
    fs::create_dir_all(dir.join("cell")).unwrap();
    fs::write(dir.join("cell/wrangler.jsonc"), r#"{ "containers": [] }"#).unwrap();
    let manifest = Manifest { version: "r1".into(), commit: "c".repeat(40), arch: "x86_64".into(), schema: "s".into(), celld: "celld".into(), computer_image: Some(format!("ghcr.io/finitecomputer/fragment-hermes@sha256:{}", "b".repeat(64))), trusted_images: vec![], cli: None, files: Default::default() };
    fs::write(dir.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
    Release::at(&dir).unwrap()
}

/// The box's config at `root`: its state, the stand-in engine, and its
/// identity door on `door_port`; every secret file it names, owner-only.
pub fn config(root: &Path, door_port: u16) -> Config {
    use std::os::unix::fs::PermissionsExt as _;
    for (f, value) in [("provider-secret", "s3cret".to_string()), ("model-key", "s3cret".to_string()), ("codestore-key.pem", fragment_fakes::codestorage::generate_org_key_pem())] {
        fs::write(root.join(f), value).unwrap();
        fs::set_permissions(root.join(f), fs::Permissions::from_mode(0o600)).unwrap();
    }
    // two ports free at once: each held until both are read, so never one twice
    let held = [std::net::TcpListener::bind("127.0.0.1:0").unwrap(), std::net::TcpListener::bind("127.0.0.1:0").unwrap()];
    let [platform, openbao] = held.each_ref().map(|l| l.local_addr().unwrap().port());
    drop(held);
    let r = root.display();
    let model = r#"{ "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "m", "price": { "input": 0, "output": 0 } }"#;
    let text = format!(
        r#"{{
          "state_dir": "{r}/state",
          "platform_url": "https://chat.example.net",
          "fragments": "apps.example.net",
          "door": {{ "public_url": "https://door.example.net",
                     "provider": {{ "issuer": "https://idp.example.ts.net", "client_id": "c", "client_secret_file": "{r}/provider-secret" }},
                     "vouched_domains": ["example.com"] }},
          "engine": "{r}/engine.sock",
          "models": {{ "cheap": {model}, "medium": {model}, "fallback": {model}, "vision": {model} }},
          "model_keys": {{ "box-model-key": "{r}/model-key" }},
          "codestore": {{ "url": "http://127.0.0.1:8792", "org": "fragment-box", "key_file": "{r}/codestore-key.pem" }},
          "ports": {{ "platform": {platform}, "door": {door_port}, "openbao": {openbao} }}
        }}"#
    );
    Config::parse(&text).unwrap()
}

/// A fresh root for one test, canonical.
pub fn root(prefix: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("{prefix}-{}", fragment_devstack::random_hex(6)));
    fs::create_dir_all(&root).unwrap();
    fs::canonicalize(root).unwrap()
}

/// Runs this test again as a child (`--exact test`), with `env` set to
/// `root`, for a minute at most, and answers what it printed.
pub fn child(test: &str, env: &str, root: &Path) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(env, root)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        out
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    // bounded: a minute
    while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    reader.join().unwrap()
}

/// The child's work: the box at `root` (its config, with the door on the
/// port in `root/door-port`, and its release) run once, its end printed.
pub fn run_box(root: &Path) {
    let door_port: u16 = fs::read_to_string(root.join("door-port")).unwrap().trim().parse().unwrap();
    let config = config(root, door_port);
    let release = release(root);
    println!("ready; running");
    match fragment_box::stack::run(&config, &release) {
        Ok(()) => println!("run: ended"),
        Err(e) => println!("run: refused: {e:#}"),
    }
}
