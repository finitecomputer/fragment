//! Every fake of crates/fakes on a free port of its own, for
//! ../compare.py: the Rust half of devstack/programs/stand.blood, the same
//! levers under the same names (one JSON list a line on stdin, one JSON
//! line back). `cargo run -- KEY.pem`, the key an org key as
//! `codestorage::generate_org_key_pem` makes one.
use fragment_fakes::*;
use serde_json::{json, Value};
use std::io::BufRead;
fn gate(s: &str) -> workos::Gate {
    match s {
        "exchange" => workos::Gate::Exchange,
        "import" => workos::Gate::Import,
        code => workos::Gate::ExchangeOf(code.into()),
    }
}

fn spoil(s: &str) -> oidc::Spoil {
    use oidc::Spoil::*;
    [WrongAudience, WrongIssuer, Expired, WrongNonce, Replay, BadSignature, AlgNone, Hs256, UnpublishedKey, ForeignKey].into_iter().find(|x| format!("{x:?}") == s).expect("a spoil")
}

/// A lever's files: `[[path, text or null], …]`.
fn files(v: &Value) -> Vec<(String, Option<Vec<u8>>)> {
    v.as_array().unwrap().iter().map(|f| (f[0].as_str().unwrap().into(), f[1].as_str().map(|t| t.as_bytes().to_vec()))).collect()
}

fn main() -> anyhow::Result<()> {
    let pem = std::fs::read_to_string(std::env::args().nth(1).unwrap())?;
    let w = workos::WorkOs::start("client_1", "sk_test_1")?;
    let s = stripe::Stripe::start(0, "sk_test_1")?;
    let o = openrouter::OpenRouter::start()?;
    let a = workers_ai::WorkersAi::start(0)?;
    let t = telegram::Telegram::start("123:abc")?;
    let k = slack::Slack::start("xoxb-1")?;
    let c = codestorage::CodeStorage::start(codestorage::Options { org_key_pem: Some(pem), page_size: 3, host_routes: true, ..Default::default() })?;
    let m = mail::Mailer::start(0, false)?;
    let p = push::PushService::start()?;
    let d = oidc::Oidc::start("client-1", "secret-1")?;
    let b = observability::Observability::start("acc1", "key1")?;
    let u = upstream::Upstream::start()?;
    for (n, url) in [("workos", &w.url), ("stripe", &s.url), ("openrouter", &o.url), ("workersai", &a.url), ("telegram", &t.url), ("slack", &k.url), ("codestorage", &c.url), ("mail", &m.url), ("push", &p.url), ("oidc", &d.url), ("observability", &b.url), ("upstream", &u.url)] {
        println!("{n} {url}");
    }
    println!("ready");
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let v: Value = serde_json::from_str(&line)?;
        let x = |i: usize| v[i].as_str().unwrap_or("").to_string();
        let n = |i: usize| v[i].as_i64().unwrap_or(0);
        let yes = |r: Result<(), String>| r.map_or_else(|e| json!({ "error": e }), |()| json!("ok"));
        let out = match x(0).as_str() {
            "complete" => yes(s.complete(&x(1))),
            "status" => yes(s.set_status(&x(1), &x(2))),
            "quantity" => yes(s.set_quantity(&x(1), &x(2), n(3) as u64)),
            "trial_end" => yes(s.set_trial_end(&x(1), n(2))),
            "cancel_at_end" => yes(s.set_cancel_at_end(&x(1), n(2) == 1)),
            "endpoint" => { s.set_endpoint(&x(1), &x(2)); json!("ok") }
            "signed" => { let (body, sig) = s.signed_event(&x(1), v[2].clone(), Some(n(3))); json!([String::from_utf8(body)?, sig]) }
            "delivered" => json!(s.delivered()),
            "user" => json!(w.user(&x(1)).id),
            "connect" => { w.connect(&x(1), &x(2), n(3) == 1); json!("ok") }
            "add_account" => json!(w.add_account(&x(1), &x(2), &x(3), &x(4))),
            "grant" => { w.grant(&x(1), &x(2), &["a", "b"]); json!("ok") }
            "workos_fail" => { w.fail_next(&x(1)); json!("ok") }
            "oauths" => json!([w.connection_oauth(), w.installing_connection_oauth(), w.basic_connection_oauth(), w.slack_connection_oauth(), w.one_access_connection_oauth(), o.oauth()]),
            "token" => json!(c.token(&x(1), &v[2].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect::<Vec<_>>())),
            "seed" => { c.seed_repo(&x(1), &[("a.txt", b"one\n"), ("dir/b.txt", b"two\n"), ("dir/c.bin", &[0, 159, 146, 150]), ("z/é.txt", "héllo".as_bytes())]); json!(c.branch(&x(1), "main")) }
            "commit" => json!(c.external_commit(&x(1), &x(2), &[("a.txt", Some(b"three\n")), ("dir/b.txt", None)], &x(3))),
            "describe" => { c.describe(&x(1), &x(2), &x(3)); json!("ok") }
            "enable_search" => { c.enable_search(&x(1)); json!("ok") }
            "keep_blobs" => { c.keep_blobs(); json!("ok") }
            "stage" => { c.seed_stage(&x(1), x(2).into_bytes()); json!("ok") }
            "person" => { k.person(&x(1), &x(2)); json!("ok") }
            "channel" => { k.channel(&x(1), &x(2), v[3].as_array().unwrap().clone()); json!("ok") }
            "slack" => json!([k.sent(), k.reactions()]),
            "file" => { t.file(&x(1), &x(2), x(3).as_bytes()); json!("ok") }
            "too_big" => { t.too_big(&x(1)); json!("ok") }
            "telegram" => json!([t.sent(), t.actions(), t.answers(), t.commands(), t.allowed(), t.webhook(), t.unbuttoned()]),
            "updates" => json!([telegram::Telegram::message(5, 7, "Ann", "hi"), telegram::Telegram::edited(6, 7, "Ann", 3, "ho"), telegram::Telegram::tap(8, 7, "Ann", 3, "d"), telegram::Telegram::media(9, 7, "Ann", json!({"photo": []}), Some("cap"))]),
            "subscribe" => { let r = p.subscribe(&x(1), n(2) as u8); json!([r.p256dh, r.auth]) }
            "pushed" => json!([p.received(&x(1)), p.refused(), p.notified()]),
            "push_fail" => { p.fail(&x(1), n(2) as u32); json!("ok") }
            "forget" => { p.forget(&x(1)); json!("ok") }
            "say" => { a.say_next(&[&x(1)]); json!("ok") }
            "break" => { a.break_next(); json!("ok") }
            "ai_fail" => { a.fail_next(&[n(1) as u16]); json!("ok") }
            "decide" => { a.decide_next(&[v[1].clone()]); json!("ok") }
            "transcripts" => { a.transcripts(n(1) == 1); json!("ok") }
            "accept" => { a.accept_key(&x(1)); json!("ok") }
            "chats" => json!(a.chats()),
            "keys" => json!(o.keys()),
            "log" => { b.log(n(1), v[2].clone()); json!("ok") }
            "logs_fail" => { b.fail_next(n(1) as u16, &x(2)); json!("ok") }
            "asked" => json!(b.asked()),
            "seen" => json!(u.seen()),
            "mail_fail" => { m.fail_next(&x(1)); json!("ok") }
            "mails" => json!(m.sent().iter().map(|s| format!("{s:?}")).collect::<Vec<_>>()),
            "oidc_user" => json!(d.user(&x(1)).id),
            // more, begin: the rest of the levers, as programs/levers.blood has them
            "c.fail_repo_deletes" => { c.fail_repo_deletes(n(1) as u32); json!("ok") },
            "c.refuse_repo_deletes" => { c.refuse_repo_deletes(n(1) == 1); json!("ok") },
            "c.repo_named_deleted" => json!(c.repo_named_deleted(&x(1))),
            "c.file_at" => json!(c.file_at(&x(1), &x(2), &x(3)).map(|b| String::from_utf8_lossy(&b).into_owned())),
            "c.paths" => json!(c.paths(&x(1), &x(2))),
            "c.set_branch" => { c.set_branch(&x(1), &x(2), &x(3)); json!("ok") },
            "c.delete_branch" => { c.delete_branch(&x(1), &x(2)); json!("ok") },
            "c.fail_all" => { c.fail_all(n(1) == 1); json!("ok") },
            "c.fail_file_reads" => { c.fail_file_reads(n(1) == 1); json!("ok") },
            "c.fail_file_read" => { c.fail_file_read(v[1].as_str()); json!("ok") },
            "c.sabotage_commit_packs" => { c.sabotage_commit_packs(n(1) as u32); json!("ok") },
            "c.sabotage_commit_packs_after" => { c.sabotage_commit_packs_after(n(1) as u32, n(2) as u32); json!("ok") },
            "c.sabotage_commit_packs_with" => { c.sabotage_commit_packs_with(n(1) as u32, files(&v[2])); json!("ok") },
            "c.land_before_next_commit" => { c.land_before_next_commit(files(&v[1])); json!("ok") },
            "c.fail_commit_packs" => { c.fail_commit_packs(n(1) == 1); json!("ok") },
            "c.view_only" => { c.view_only(&x(1), n(2) == 1); json!("ok") },
            "c.drop_commit_answers" => { c.drop_commit_answers(&x(1), n(2) as u32); json!("ok") },
            "c.fail_read_after_lost_answer" => { c.fail_read_after_lost_answer(&x(1)); json!("ok") },
            "c.commit_pack_count" => json!(c.commit_pack_count()),
            "c.repo_requests" => json!(c.repo_requests(&x(1))),
            "c.requests" => json!(c.requests(&x(1), &x(2))),
            "c.refresh_count" => json!(c.refresh_count()),
            "c.advertise_upload_max" => { c.advertise_upload_max(v[1].as_u64().map(|n| n as u64)); json!("ok") },
            "c.omit_store_part_bytes" => { c.omit_store_part_bytes(n(1) == 1); json!("ok") },
            "c.blob" => json!(c.blob(&x(1), &x(2)).map(|b| String::from_utf8_lossy(&b).into_owned())),
            "c.fail_blob_puts" => { c.fail_blob_puts(n(1) as u32); json!("ok") },
            "c.corrupt_blob" => { c.corrupt_blob(&x(1), n(2) == 1); json!("ok") },
            "c.stage_reads" => json!(c.stage_reads()),
            "c.fail_stage_copies" => { c.fail_stage_copies(n(1) as u32, n(2) as u32); json!("ok") },
            "c.stage_copies" => json!(c.stage_copies()),
            "c.listing_lags" => { c.listing_lags(&x(1), n(2) == 1); json!("ok") },
            "s.hold_events" => { s.hold_events(n(1) == 1); json!("ok") },
            "s.release_events" => { s.release_events(n(1) == 1); json!("ok") },
            "s.customers" => json!(s.customers()),
            "s.pending_items" => json!(s.pending_items(&x(1))),
            "s.drop_held" => { s.drop_held(&x(1)); json!("ok") },
            "s.subscription_json" => json!(s.subscription_json(&x(1))),
            "s.endpoints" => json!(s.endpoints()),
            "s.fail" => { s.fail(&x(1), &x(2), n(3) == 1); json!("ok") },
            "s.refuse" => { s.refuse(&x(1), &x(2), v[3].as_u64().map(|n| n as u16)); json!("ok") },
            "w.omit_next_id_token" => { w.omit_next_id_token(); json!("ok") },
            "w.refresh_tokens_of" => json!(w.refresh_tokens_of(&x(1))),
            "w.defer_next_import" => { w.defer_next_import(); json!("ok") },
            "w.land_deferred_import" => json!(w.land_deferred_import()),
            "w.fail_next_revoke" => { w.fail_next_revoke(); json!("ok") },
            "w.deleted" => json!(w.deleted()),
            "w.fail_next_delete" => { w.fail_next_delete(); json!("ok") },
            "w.fail_list_after" => { w.fail_list_after(n(1) as usize); json!("ok") },
            "w.authorize_account" => { w.authorize_account(&x(1), &x(2), &x(3), n(4) == 1); json!("ok") },
            "w.connection_counts" => json!(w.connection_counts()),
            "w.imported_accounts" => json!(w.imported_accounts()),
            "w.fail_next_import" => { w.fail_next_import(); json!("ok") },
            "w.import_attempts" => json!(w.import_attempts()),
            "w.set_verified" => { w.set_verified(&x(1), n(2) == 1); json!("ok") },
            "w.label" => { w.label(&x(1), &x(2), &x(3)); json!("ok") },
            "w.scopes" => json!(w.scopes(&x(1), &x(2))),
            "w.states_read" => json!(w.states_read()),
            "w.tokens" => json!(w.tokens(&x(1))),
            "w.hold" => json!(w.hold(&x(1), n(2) as i64)),
            "w.held" => json!(w.held()),
            "a.clear_script" => { a.clear_script(); json!("ok") },
            "a.redirect_next" => { a.redirect_next(&x(1)); json!("ok") },
            "a.pass_next" => { a.pass_next(n(1) as usize); json!("ok") },
            "a.accept_key_for" => { a.accept_key_for(&x(1), &x(2)); json!("ok") },
            "d.set_verified" => { d.set_verified(&x(1), n(2) == 1); json!("ok") },
            "d.like_tsidp" => { d.like_tsidp(n(1) == 1); json!("ok") },
            "d.rotate_keys" => { d.rotate_keys(); json!("ok") },
            "d.jwks_fetches" => json!(d.jwks_fetches()),
            "d.token_auth" => json!(d.token_auth()),
            "d.prompts" => json!(d.prompts()),
            "t.as_before" => { t.as_before(v[1].clone()); json!("ok") },
            "t.file_asks" => json!(t.file_asks(&x(1))),
            "t.downloads" => json!(t.downloads(&x(1))),
            "o.decline_next" => { o.decline_next(); json!("ok") },
            "b.fail_next_events" => { b.fail_next_events(n(1) as u16, &x(2)); json!("ok") },
            "w.pause" => { w.pause(gate(&x(1))); json!("ok") },
            "w.paused" => json!(w.paused(gate(&x(1)))),
            "w.resume" => { w.resume(gate(&x(1))); json!("ok") },
            "d.spoil_next" => { d.spoil_next(spoil(&x(1))); json!("ok") },
            "d.sign_with" => { d.sign_with(if x(1) == "es" { oidc::Alg::Es256 } else { oidc::Alg::Rs256 }); json!("ok") },
            "a.tools" => { a.reply_next(&[workers_ai::Reply::Tools(vec![(x(1), v[2].clone())])]); json!("ok") },
            "a.narrated" => { a.reply_next(&[workers_ai::Reply::Narrated(x(3), vec![(x(1), v[2].clone()), ("second".into(), json!({}))])]); json!("ok") },
            "a.set_usage" => { a.set_usage(&[workers_ai::Used { prompt: n(1) as u64, cached: n(2) as u64, completion: n(3) as u64 }]); json!("ok") },
            "a.delay_next" => { a.delay_next(&[n(1) as u64]); json!("ok") },
            "a.image_size" => json!(workers_ai::image_size(&x(1))),
            "a.icon_subject" => json!(workers_ai::icon_subject(&v[1])),
            "a.embedding" => json!(workers_ai::embedding(&x(1), n(2) as usize)),
            "s.subscription" => json!(s.subscription(&x(1)).map(|u| json!([u.id, u.customer, u.status, u.items, u.metadata, u.trial_end, u.period_end, u.cancel_at_period_end]))),
            "s.requests" => json!(s.requests().iter().map(|r| json!([r.method, r.path, r.form])).collect::<Vec<_>>()),
            "s.deliver_raw" => json!(s.deliver_raw(x(1).as_bytes(), v[2].as_str()).map_or_else(|e| e, |n| n.to_string())),
            "s.delay" => { s.delay(&x(1), &x(2), v[3].as_u64().map(std::time::Duration::from_millis)); json!("ok") },
            "o.authorizations" => json!(o.authorizations().into_iter().map(|m| m.into_iter().collect::<std::collections::BTreeMap<_, _>>()).collect::<Vec<_>>()),
            "o.exchanges" => json!(o.exchanges()),
            "k.shapes" => json!([slack::Slack::event(v[1].clone()), slack::Slack::dm("U1", "hé", "1.2"), slack::Slack::mention("C1", "U1", "hé", "1.2"), slack::Slack::url_check("c")]),
            "c.search_index" => json!(c.search_index(&x(1), |i| json!([i.written, i.unchanged, i.sources.keys().collect::<Vec<_>>()]))),
            "c.search_levers" => json!(c.search_index(&x(1), |i| { i.chunks_max = v[2].as_u64().map(|n| n as usize); i.rate_limited.extend(v[3].as_u64()); })),
            // more, end
            other => json!({ "unknown": other }),
        };
        println!("{out}");
    }
    Ok(())
}
