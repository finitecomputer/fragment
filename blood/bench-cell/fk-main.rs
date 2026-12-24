//! The Rust fakes and the Rust signer, for a hand-driven Blood cell: started
//! on free ports, said as one JSON line; then one JSON command a line.
use base64::Engine;
mod shapes;
use fragment_fakes::{codestorage, push, workers_ai, workos};
use fragment_nip98::Keys;
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn main() -> anyhow::Result<()> {
    let assets = std::env::args().nth(1).expect("the assets' folder");
    let wrote = fragment_templates::write_assets(std::path::Path::new(&assets))?;
    let key = codestorage::generate_org_key_pem();
    let cs = codestorage::CodeStorage::start(codestorage::Options { org: "fragment-e2e".into(), org_key_pem: Some(key.clone()), ..Default::default() })?;
    let ai = workers_ai::WorkersAi::start(0)?;
    ai.accept_key("sk_openrouter_e2e");
    for m in [workers_ai::TINFOIL_FLASH] { ai.accept_key_for(m, "sk_tinfoil_e2e"); }
    ai.accept_key_for(workers_ai::OPENAI_TRANSCRIBE_MODEL, "sk_ears_e2e");
    let push = push::PushService::start()?;
    let wos = workos::WorkOs::start("client_fragment_e2e", "sk_test_fragment_e2e")?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut out = std::io::stdout();
    writeln!(out, "{}", json!({ "codestorage": cs.url, "ai": ai.url, "push": push.url, "workos": wos.url, "orgKey": key, "plainModels": shapes::plain_models(), "privateModels": shapes::private_tier_models(&ai.url), "assets": format!("{wrote:?}") }))?;
    for line in std::io::stdin().lock().lines() {
        let c: Value = serde_json::from_str(&line?)?;
        let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
        let keys = || Keys::from_secret_hex(&s("secret")).expect("a secret");
        let answer = match c["do"].as_str().unwrap_or("") {
            "key" => {
                let k = Keys::generate();
                json!({ "secret": k.secret_hex(), "pubkey": k.pubkey_hex() })
            }
            "sign" => json!(keys().header(&s("method"), &s("url"), &b64.decode(s("body"))?, now_s())),
            "signs" => {
                let k = keys();
                let (m, u, b) = (s("method"), s("url"), b64.decode(s("body"))?);
                json!((0..c["n"].as_u64().unwrap_or(1)).map(|_| k.header(&m, &u, &b, now_s())).collect::<Vec<_>>())
            }
            "proof" => json!(keys().proof(&s("method"), &s("url"), &s("signer"), now_s())),
            "form" => json!(fragment_core::form::issue(&s("session"), &s("purpose"), now_s() * 1000 - fragment_core::form::DELAY_MS - 50)),
            "subscribe" => {
                let p = push.subscribe(&s("id"), c["seed"].as_u64().unwrap_or(7) as u8);
                json!({ "endpoint": p.endpoint, "keys": { "p256dh": p.p256dh, "auth": p.auth } })
            }
            "received" => json!(push.received(&s("id"))),
            "push_refused" => json!(push.refused()),
            "push_forget" => { push.forget(&s("id")); Value::Null }
            "push_fail" => { push.fail(&s("id"), c["times"].as_u64().unwrap_or(1) as u32); Value::Null }
            "file" => json!(cs.file_at(&s("repo"), &s("branch"), &s("path")).map(|b| String::from_utf8_lossy(&b).into_owned())),
            "paths" => json!(cs.paths(&s("repo"), &s("branch"))),
            "branch" => json!(cs.branch(&s("repo"), &s("branch"))),
            "commit" => {
                let files: Vec<(String, Option<Vec<u8>>)> = c["files"].as_object().unwrap().iter().map(|(p, t)| (p.clone(), t.as_str().map(|t| t.as_bytes().to_vec()))).collect();
                let changes: Vec<(&str, Option<&[u8]>)> = files.iter().map(|(p, b)| (p.as_str(), b.as_deref())).collect();
                json!(cs.external_commit(&s("repo"), &s("branch"), &changes, &s("message")))
            }
            "cs_fail_all" => { cs.fail_all(c["on"] == true); Value::Null }
            "cs_drop_commit_answers" => { cs.drop_commit_answers(&s("repo"), c["n"].as_u64().unwrap_or(1) as u32); Value::Null }
            "cs_land_before_next_commit" => {
                cs.land_before_next_commit(c["files"].as_object().unwrap().iter().map(|(p, t)| (p.clone(), t.as_str().map(|t| t.as_bytes().to_vec()))).collect());
                Value::Null
            }
            "cs_requests" => json!(cs.repo_requests(&s("repo"))),
            "ai_fail" => { ai.fail_next(&c["n"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u16).collect::<Vec<_>>()); Value::Null }
            "ai_pass" => { ai.pass_next(c["n"].as_u64().unwrap() as usize); Value::Null }
            "ai_say" => { ai.say_next(&c["n"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect::<Vec<_>>()); Value::Null }
            "ai_tools" => { ai.reply_next(&[workers_ai::Reply::Narrated(s("text"), c["n"].as_array().unwrap().iter().map(|t| (t[0].as_str().unwrap().to_string(), t[1].clone())).collect())]); Value::Null }
            "ai_usage" => { ai.set_usage(&c["n"].as_array().unwrap().iter().map(|u| workers_ai::Used { prompt: u[0].as_u64().unwrap(), cached: u[1].as_u64().unwrap(), completion: u[2].as_u64().unwrap() }).collect::<Vec<_>>()); Value::Null }
            "ai_decide" => { ai.decide_next(c["n"].as_array().unwrap()); Value::Null }
            "ai_break" => { ai.break_next(); Value::Null }
            "ai_delay" => { ai.delay_next(&c["n"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect::<Vec<_>>()); Value::Null }
            "ai_pace" => { ai.pace_next(&[workers_ai::Pace { every_ms: c["every"].as_u64().unwrap_or(0), thinking: c["thinking"].as_u64().unwrap_or(0) as usize, hold_ms: c["hold"].as_u64().unwrap_or(0) }]); Value::Null }
            "ai_hold" => { ai.hold_streams(); Value::Null }
            "ai_release" => { ai.release_streams(); Value::Null }
            "ai_down" => { ai.down(&c["n"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect::<Vec<_>>()); Value::Null }
            "ai_clear" => { ai.clear_script(); Value::Null }
            "ai_calls" => json!(ai.calls().iter().skip(c["from"].as_u64().unwrap_or(0) as usize).map(|a| json!({ "face": format!("{:?}", a.face), "model": a.model, "body": a.body, "metadata": a.metadata, "affinity": a.affinity, "authorization": a.authorization })).collect::<Vec<_>>()),
            "wav" => json!(b64.encode(workers_ai::spoken_wav(&s("words"), c["seconds"].as_u64().unwrap_or(1) as u32))),
            other => json!({ "unknown": other }),
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}
