//! cell/side/fk's fakes and signer, and WorkOS' Pipes by hand: started on
//! free ports, said as one JSON line (the catalog's rows of the stand-in
//! provider with it); then one JSON command a line.
use base64::Engine;
use fragment_fakes::{codestorage, openrouter, push, workers_ai, workos};
use fragment_nip98::Keys;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn row(name: &str, oauth: Value, more: Value) -> Value {
    let mut r = json!({ "name": name, "kind": "connection", "hosts": [format!("{name}.test")], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [format!("{}_TOKEN", name.to_uppercase())], "connection_oauth": oauth });
    r.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    r
}

fn main() -> anyhow::Result<()> {
    let assets = std::env::args().nth(1).expect("the assets' folder");
    fragment_templates::write_assets(std::path::Path::new(&assets))?;
    let key = codestorage::generate_org_key_pem();
    let cs = codestorage::CodeStorage::start(codestorage::Options { org: "fragment-e2e".into(), org_key_pem: Some(key.clone()), ..Default::default() })?;
    let ai = workers_ai::WorkersAi::start(0)?;
    let push = push::PushService::start()?;
    let w = workos::WorkOs::start("client_fragment_e2e", "sk_test_fragment_e2e")?;
    let router = openrouter::OpenRouter::start()?;
    let rows = json!([
        row("one", w.installing_connection_oauth(), json!({ "note": "Its provider still reviews this app.", "scope_names": { "mail.read": "Read your mail" } })),
        row("several", w.one_access_connection_oauth(), json!({ "accounts_max": 3 })),
        row("org", w.connection_oauth(), json!({ "account_host": { "metadata": "instance_url", "under": workos::ACCOUNT_HOSTS_UNDER } })),
        row("basic", w.basic_connection_oauth(), json!({ "client_auth": "basic" })),
        row("slack", w.slack_connection_oauth(), json!({})),
        { "name": "search", "kind": "operator", "hosts": ["api.search.test"], "placements": [{ "header": "x-key", "format": "{}" }], "env": ["SEARCH_KEY"], "price": { "micros": 5000, "per": 1 } },
        { "name": "mail", "kind": "own", "hosts": ["api.mail.test"], "placements": [{ "basic": "password" }], "env": ["MAIL_KEY"] },
        { "name": "openrouter", "kind": "own", "hosts": ["openrouter.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["OPENROUTER_API_KEY"], "oauth": router.oauth() }
    ]);
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut out = std::io::stdout();
    writeln!(out, "{}", json!({ "codestorage": cs.url, "ai": ai.url, "push": push.url, "workos": w.url, "orgKey": key, "basicSecret": workos::BASIC_CLIENT.1, "rows": rows }))?;
    for line in std::io::stdin().lock().lines() {
        let c: Value = serde_json::from_str(&line?)?;
        let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
        let keys = || Keys::from_secret_hex(&s("secret")).expect("a secret");
        let (email, provider) = (s("email"), s("provider"));
        let answer = match c["do"].as_str().unwrap_or("") {
            "key" => {
                let k = Keys::generate();
                json!({ "secret": k.secret_hex(), "pubkey": k.pubkey_hex() })
            }
            "sign" => json!(keys().header(&s("method"), &s("url"), &b64.decode(s("body"))?, now_s())),
            "proof" => json!(keys().proof(&s("method"), &s("url"), &s("signer"), now_s())),
            "form" => json!(fragment_core::form::issue(&s("session"), &s("purpose"), now_s() * 1000 - fragment_core::form::DELAY_MS - 50)),
            "add" => json!(w.add_account(&email, &provider, &s("identifier"), &s("label"))),
            "connect" => { w.connect(&email, &provider, c["authorized"] == true); Value::Null }
            "authorize" => { w.authorize_account(&email, &provider, &s("id"), c["authorized"] == true); Value::Null }
            "label" => { w.label(&email, &provider, &s("label")); Value::Null }
            "metadata" => { w.keep_metadata(&email, &provider, c["metadata"].clone()); Value::Null }
            "grant" => {
                let scopes: Vec<&str> = c["scopes"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
                w.grant(&email, &provider, &scopes);
                Value::Null
            }
            "held" => json!({ "holds": w.holds(&email, &provider), "scopes": w.scopes(&email, &provider), "metadata": w.metadata(&email, &provider), "counts": w.connection_counts(), "revoked": w.revoked().len(), "deleted": w.deleted().len(), "imports": w.import_attempts() }),
            "omit_id_token" => { w.omit_next_id_token(); Value::Null }
            "omit_expires_in" => { w.omit_next_expires_in(); Value::Null }
            "fail_revoke" => { w.fail_next_revoke(); Value::Null }
            "fail_delete" => { w.fail_next_delete(); Value::Null }
            "fail_import" => { w.fail_next_import(); Value::Null }
            "defer_import" => { w.defer_next_import(); Value::Null }
            "land_import" => json!(w.land_deferred_import()),
            "fail_list_after" => { w.fail_list_after(c["reads"].as_u64().unwrap_or(0) as usize); Value::Null }
            "refuse_more" => { w.refuse_additional_accounts(c["on"] == true); Value::Null }
            "limit" => { w.limit_accounts(c["n"].as_u64().map(|n| n as usize)); Value::Null }
            "cs_fail_all" => { cs.fail_all(c["on"] == true); Value::Null }
            "cs_requests" => json!(cs.repo_requests(&s("repo"))),
            other => json!({ "unknown": other }),
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}
