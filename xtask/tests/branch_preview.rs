//! Run the actual CLI without an account token, a browser or a Calendar template.
use serde_json::{json, Value};
use std::{fs, process::Command};

#[test]
fn a_bare_checkout_can_plan_and_reach_deployment_without_creating_a_scenario() {
    let dir = std::env::temp_dir().join(fragment_devstack::random_hex(12));
    let root = dir.join("checkout");
    fs::create_dir_all(root.join("crates/devstack")).unwrap();
    fs::write(root.join("crates/devstack/Cargo.toml"), "").unwrap();
    let config = dir.join("dev.json");
    let mut d = json!({
        "account_id":"local-account", "zone":"dev.example", "host_secret":"private-host-name",
        "workos":{"client_id":"private-client","api_key":"private-key"},
        "codestorage":{"org":"org","private_key":"private-git-key"},
        "connectors":[], "ai_gateway":"gateway", "platform_agents":true,
        "providers":[{
            "name":"google","kind":"connection","hosts":["www.googleapis.com"],
            "placements":[{"header":"authorization","format":"Bearer {}"}],"env":["GOOGLE_OAUTH_ACCESS_TOKEN"]
        }]
    });
    let run = |args: &[&str]| {
        Command::new(std::env::var_os("CARGO_BIN_EXE_xtask").unwrap())
            .env("HOME", &dir)
            .env("CARGO_MANIFEST_DIR", &root)
            .env_remove("CLOUDFLARE_API_TOKEN")
            .env_remove("CHROME_BIN")
            .args(args)
            .arg("--config")
            .arg(&config)
            .output()
            .unwrap()
    };
    fs::write(&config, d.to_string()).unwrap();
    let plan = run(&["preview", "plan"]);
    assert!(plan.status.success(), "{}", String::from_utf8_lossy(&plan.stderr));
    let output = String::from_utf8(plan.stdout).unwrap();
    assert!(!output.contains("private-"));
    let result: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(result["configured"]["connections"], json!([]));
    assert_eq!(result["configured"]["connections_without_oauth"], json!(["google"]));
    assert_eq!(result["configured"]["connectors"], json!([]));
    assert_eq!(result["configured"]["computers"], false);
    assert_eq!(result["configured"]["models"], true);
    assert_eq!(result["configured"]["platform_agents"], true);
    assert_eq!(result["verified"], false);
    assert!(!dir.join(".local").exists());

    let refuses = |args: &[&str], reason: &str| {
        let out = run(args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && error.contains(reason), "{args:?}: {error}");
    };
    refuses(&["preview", "up"], "CLOUDFLARE_API_TOKEN is not set");
    refuses(&["scenario", "up", "calendar"], "lacks Calendar");
    refuses(&["scenario", "up", "world"], "CLOUDFLARE_API_TOKEN is not set");
    assert!(!root.join("target").exists());
    d["dns_token_file"] = json!("do-not-read");
    fs::write(&config, d.to_string()).unwrap();
    refuses(&["preview", "plan"], "dedicated dev config");
    fs::remove_dir_all(dir).unwrap();
}
