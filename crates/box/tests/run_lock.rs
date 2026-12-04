//! A second `fragment-box run` on a running box's state (FIN-1069): it is
//! refused before it touches anything, so its cleanup never removes the
//! running box's computers from the engine.
//!
//! It runs `stack::run` itself, which arms process-wide signal handlers and
//! starts processes, so the run is this test again as a child of its own
//! (as devstack's signals tests do), in a test binary of its own
//! (tests/egress.rs says why: a lock another test holds).

use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fragment_box::config::Config;
use fragment_box::release::{Manifest, Release, MANIFEST};

/// The child's work: the root to run the box from.
const CHILD: &str = "FRAGMENT_BOX_RUN_LOCK_CHILD";
const TEST: &str = "a_second_run_on_a_running_box_touches_nothing";

/// The name of the engine's container of a computer of the node on
/// `project`, as celld names one (crates/devstack/src/celld.rs `dev_node`
/// and `container_prefix`, after the fork's): what a run's cleanup removes.
fn computer_on(project: &Path) -> String {
    use sha2::Digest as _;
    let canonical = fs::canonicalize(project).unwrap();
    let node = format!("dev-{}", &format!("{:x}", sha2::Sha256::digest(canonical.as_os_str().as_encoded_bytes()))[..12]);
    format!("celld-{}-computer-1", &format!("{:x}", sha2::Sha256::digest(node.as_bytes()))[..6])
}

/// A stand-in for the sandcastle engine on `socket`: healthy, holding one
/// computer of the running box's (`computer`), and recording every request
/// it is sent.
fn engine(socket: &Path, computer: String) -> Arc<Mutex<Vec<String>>> {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let listener = UnixListener::bind(socket).unwrap();
    let seen = Arc::clone(&asked);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { return };
            let mut line = String::new();
            BufReader::new(&mut conn).read_line(&mut line).unwrap_or(0);
            let ask = line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
            seen.lock().unwrap().push(ask.clone());
            let (status, body) = match ask.as_str() {
                "GET /v1/health" => (200, "{}".to_string()),
                "GET /v1/containers" => (200, format!(r#"[{{"name":"{computer}"}}]"#)),
                a if a.starts_with("POST /v1/containers/") && a.ends_with("/destroy") => (200, "{}".to_string()),
                _ => (404, "{}".to_string()),
            };
            let _ = write!(conn, "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    asked
}

/// A release at `root`: its manifest, and a celld that takes the box's
/// egress settings (tests/egress.rs).
fn release(root: &Path) -> Release {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = root.join("releases/r1");
    fs::create_dir_all(dir.join("bin")).unwrap();
    let celld = dir.join("bin/celld");
    fs::write(&celld, "#!/bin/sh\ncase \"$CELLD_EGRESS_SERVICES\" in *:*) echo celld;; \"\") echo celld;; *) echo \"CELLD_EGRESS_SERVICES: bad\" >&2; exit 1;; esac\n").unwrap();
    fs::set_permissions(&celld, fs::Permissions::from_mode(0o755)).unwrap();
    let manifest = Manifest { version: "r1".into(), commit: "c".repeat(40), arch: "x86_64".into(), schema: "s".into(), celld: "celld".into(), computer_image: Some(format!("ghcr.io/finitecomputer/fragment-hermes@sha256:{}", "b".repeat(64))), trusted_images: vec![], cli: None, files: Default::default() };
    fs::write(dir.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
    Release::at(&dir).unwrap()
}

/// The box's config at `root`: its state, the stand-in engine, and its
/// identity door on `door_port`; every secret file it names, owner-only.
fn config(root: &Path, door_port: u16) -> Config {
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

/// Goal: a second `run` beside a running box is refused before it does
/// anything, its reason said, and the engine is never asked, so the
/// running box's computers stay. Method: the running box stood in for by
/// what it holds (its run's lock, and its identity door's port), the
/// second run this test again as a child, the engine a stand-in recording
/// what it is asked. Before the lock, the second run failed at the door's
/// port and its cleanup destroyed the running box's computer.
#[test]
fn a_second_run_on_a_running_box_touches_nothing() {
    if let Some(root) = std::env::var_os(CHILD) {
        // the second run: the running box holds its door's port
        let root = PathBuf::from(root);
        let door_port: u16 = fs::read_to_string(root.join("door-port")).unwrap().trim().parse().unwrap();
        let config = config(&root, door_port);
        let release = release(&root);
        println!("ready; running");
        match fragment_box::stack::run(&config, &release) {
            Ok(()) => println!("run: ended"),
            Err(e) => println!("run: refused: {e:#}"),
        }
        return;
    }
    let root = std::env::temp_dir().join(format!("box-run-lock-{}", fragment_devstack::random_hex(6)));
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    // the running box: its state, its computer on the engine, its door's
    // port and its run's lock
    let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(root.join("door-port"), door.local_addr().unwrap().port().to_string()).unwrap();
    let running = fragment_box::stack::State { root: root.join("state") };
    running.prepare(&release(&root)).unwrap();
    let asked = engine(&root.join("engine.sock"), computer_on(&running.node()));
    let _held = running.hold_run().unwrap();
    // the second run
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
        .env(CHILD, &root)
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
    let out = reader.join().unwrap();
    let asked = asked.lock().unwrap().clone();
    assert!(!asked.iter().any(|a| a.ends_with("/destroy")), "the running box's computer was destroyed: {asked:?}\n{out}");
    assert!(asked.is_empty(), "the engine was asked: {asked:?}\n{out}");
    assert!(out.contains("run: refused") && out.contains("another fragment-box runs"), "{out}");
    // the running box's stop lets a run go on again
    drop(_held);
    let again = running.hold_run();
    assert!(again.is_ok(), "{:?}", again.err());
    drop(again);
    fs::remove_dir_all(&root).unwrap();
}
