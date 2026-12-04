//! The box's check that its celld takes the box's egress settings
//! (`stack::takes_egress_services`), which runs a stand-in celld.
//!
//! It lives in a test binary of its own. A process a test starts holds a
//! copy of every file the test process has open until its exec, among them
//! another test's lock on a release prefix (release.rs `Prefix::lock`).
//! A `try_lock` there then finds the lock held, and its switch is refused
//! (FIN-1061). Tests that start a process belong here, not beside the
//! release tests.

use std::fs;
use std::path::{Path, PathBuf};

use fragment_box::stack::{takes_egress_services, PUBLIC_ONLY_VAR, SERVICES_VAR};

/// A stand-in celld at `dir`: `--version` answers, and with `knows` it
/// refuses a malformed services setting as celld does.
fn fake_celld(dir: &Path, name: &str, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Goal: a celld that knows the services setting is taken; one from before
/// it (which would run public-only and refuse the door) and one that
/// refuses the box's settings are refused, saying why. A box never runs
/// with its egress open.
#[test]
fn a_celld_without_egress_services_is_refused() {
    let root = std::env::temp_dir().join(format!("box-egress-{}", fragment_devstack::random_hex(6)));
    fs::create_dir_all(&root).unwrap();
    let settings = vec![(PUBLIC_ONLY_VAR.to_string(), "1".to_string()), (SERVICES_VAR.to_string(), "door.example.net:443".to_string())];
    let knows = fake_celld(&root, "knows", r#"case "$CELLD_EGRESS_SERVICES" in *:*) echo "celld 0.6.3";; "") echo "celld 0.6.3";; *) echo "Error: CELLD_EGRESS_SERVICES: \"$CELLD_EGRESS_SERVICES\" is no host:port" >&2; exit 1;; esac"#);
    takes_egress_services(&knows, &settings).unwrap();
    let old = fake_celld(&root, "old", r#"echo "celld 0.6.3""#);
    assert!(takes_egress_services(&old, &settings).unwrap_err().to_string().contains("predates CELLD_EGRESS_SERVICES"));
    let refuses = fake_celld(&root, "refuses", r#"echo "Error: CELLD_EGRESS_PUBLIC_ONLY must be 0 or 1" >&2; exit 1"#);
    assert!(takes_egress_services(&refuses, &settings).unwrap_err().to_string().contains("refuses the box's egress"));
    fs::remove_dir_all(&root).unwrap();
}
