//! The box's check that its celld takes the box's settings and knows each
//! it relies on (`stack::takes_box_settings`), which runs a stand-in celld.
//!
//! It lives in a test binary of its own. A process a test starts holds a
//! copy of every file the test process has open until its exec, among them
//! another test's lock on a release prefix (release.rs `Prefix::lock`).
//! A `try_lock` there then finds the lock held, and its switch is refused
//! (FIN-1061). Tests that start a process belong here, not beside the
//! release tests.

use std::fs;
use std::path::{Path, PathBuf};

use fragment_box::stack::{takes_box_settings, KEEP_VAR, MEMORY_VAR, PUBLIC_ONLY_VAR, SERVICES_VAR};

/// A stand-in celld at `dir`: `--version` answers, and with `knows` it
/// refuses a malformed services setting as celld does.
fn fake_celld(dir: &Path, name: &str, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// What a celld that knows the services setting says to it.
const KNOWS_SERVICES: &str = r#"case "$CELLD_EGRESS_SERVICES" in *:*) ;; "") ;; *) echo "Error: CELLD_EGRESS_SERVICES: \"$CELLD_EGRESS_SERVICES\" is no host:port" >&2; exit 1;; esac"#;
/// What a celld that knows the setting keeping its containers says to it.
const KNOWS_KEEP: &str = r#"case "$CELLD_KEEP_CONTAINERS" in ""|0|1) ;; *) echo "Error: CELLD_KEEP_CONTAINERS must be 0 or 1, not \"$CELLD_KEEP_CONTAINERS\"" >&2; exit 1;; esac"#;
/// What a celld that knows the node's memory setting says to it.
const KNOWS_MEMORY: &str = r#"case "$CELLD_MEMORY_MB" in "") ;; *[!0-9]*) echo "Error: CELLD_MEMORY_MB has invalid value \"$CELLD_MEMORY_MB\"" >&2; exit 1;; esac"#;

/// Goal: a celld that knows every setting the box relies on is taken; one
/// from before the services setting (which would run public-only and
/// refuse the door), one from before the setting that keeps the agents'
/// computers (which would destroy them at each restart), and one that
/// refuses the box's settings are refused, saying why; and one from
/// before the node's memory setting, which would count the computers'
/// memory as its own and refuse chats while they are busy (FIN-1237). A
/// box never runs with its egress open, nor with computers its restart
/// destroys.
#[test]
fn a_celld_without_the_box_settings_is_refused() {
    let root = std::env::temp_dir().join(format!("box-egress-{}", fragment_devstack::random_hex(6)));
    fs::create_dir_all(&root).unwrap();
    let settings = vec![(PUBLIC_ONLY_VAR.to_string(), "1".to_string()), (SERVICES_VAR.to_string(), "door.example.net:443".to_string()), (KEEP_VAR.to_string(), "1".to_string()), (MEMORY_VAR.to_string(), "5771".to_string())];
    let knows = fake_celld(&root, "knows", &format!("{KNOWS_SERVICES}\n{KNOWS_KEEP}\n{KNOWS_MEMORY}\necho \"celld 0.6.3\""));
    takes_box_settings(&knows, &settings).unwrap();
    let old = fake_celld(&root, "old", r#"echo "celld 0.6.3""#);
    assert!(takes_box_settings(&old, &settings).unwrap_err().to_string().contains("predates CELLD_EGRESS_SERVICES"));
    let no_keep = fake_celld(&root, "no-keep", &format!("{KNOWS_SERVICES}\necho \"celld 0.6.3\""));
    let e = takes_box_settings(&no_keep, &settings).unwrap_err().to_string();
    assert!(e.contains("predates CELLD_KEEP_CONTAINERS") && e.contains("destroy every agent's computer"), "{e}");
    let no_memory = fake_celld(&root, "no-memory", &format!("{KNOWS_SERVICES}\n{KNOWS_KEEP}\necho \"celld 0.6.3\""));
    let e = takes_box_settings(&no_memory, &settings).unwrap_err().to_string();
    assert!(e.contains("predates CELLD_MEMORY_MB") && e.contains("refuse every chat and page"), "{e}");
    let refuses = fake_celld(&root, "refuses", r#"echo "Error: CELLD_EGRESS_PUBLIC_ONLY must be 0 or 1" >&2; exit 1"#);
    assert!(takes_box_settings(&refuses, &settings).unwrap_err().to_string().contains("refuses the box's settings"));
    fs::remove_dir_all(&root).unwrap();
}
